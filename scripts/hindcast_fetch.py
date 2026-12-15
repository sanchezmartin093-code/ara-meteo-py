#!/usr/bin/env python3
"""Fetch free archives and metadata for hindcast events.

This script is deliberately conservative: it records what it found and what it
could not find, and it never fabricates a forecast or an observation. By default
it lists NOAA GOES/GLM keys, fetches small METAR/SPECI text and reads the GFS
``.idx`` metadata; large NetCDF/GRIB downloads require explicit flags.

Usage:
    python3 scripts/hindcast_fetch.py \
        --catalog datos/hindcast/events.csv \
        --out-dir datos/hindcast/raw

    python3 scripts/hindcast_fetch.py --selftest

Sources:
    * NOAA GOES-19 S3 (public domain)
    * NOAA GFS AWS Open Data (public domain)
    * Iowa Environmental Mesonet ASOS archive (public, attribution)

Schema: ara-alert/hindcast-archive/v1
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from datetime import datetime, timedelta, timezone
from pathlib import Path

SCHEMA = "ara-alert/hindcast-archive/v1"
GOES_BUCKET = "https://noaa-goes19.s3.amazonaws.com"
GFS_BUCKET = "https://noaa-gfs-bdp-pds.s3.amazonaws.com"
ASOS_URL = "https://mesonet.agron.iastate.edu/cgi-bin/request/asos.py"
USER_AGENT = "ara-alert-hindcast/0.1 (+https://www.ara-alert.com; experimental)"
GOES_TIME_RE = re.compile(r"_s(\d{4})(\d{3})(\d{2})(\d{2})(\d{2})")
GFS_FIELDS = re.compile(
    r"(PRATE|CAPE|CIN|GUST|PRMSL|UGRD|VGRD|TMP|HGT|PWAT|RH|SOILW|TCDC|APCP)",
    re.IGNORECASE,
)


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def http_get(url: str, timeout: int = 45) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=timeout) as response:
        return response.read()


def list_s3_keys(prefix: str, max_pages: int = 20) -> list[str]:
    """List keys under an S3 prefix using the public ListObjectsV2 endpoint."""
    keys: list[str] = []
    token = None
    for _ in range(max_pages):
        query = {"list-type": "2", "prefix": prefix, "max-keys": "1000"}
        if token:
            query["continuation-token"] = token
        url = f"{GOES_BUCKET}/?{urllib.parse.urlencode(query)}"
        root = ET.fromstring(http_get(url))
        for elem in root.iter():
            if elem.tag.split("}")[-1] == "Key" and elem.text:
                keys.append(elem.text)
        truncated = any(
            elem.tag.split("}")[-1] == "IsTruncated"
            and (elem.text or "").lower() == "true"
            for elem in root.iter()
        )
        token = None
        for elem in root.iter():
            if elem.tag.split("}")[-1] == "NextContinuationToken":
                token = elem.text
        if not truncated or not token:
            break
    return keys


def parse_goes_time(key: str) -> datetime | None:
    match = GOES_TIME_RE.search(key)
    if not match:
        return None
    year, doy, hour, minute, second = (int(x) for x in match.groups())
    return datetime(year, 1, 1, tzinfo=timezone.utc) + timedelta(
        days=doy - 1, hours=hour, minutes=minute, seconds=second
    )


def nearest_key(
    keys: list[str], event_dt: datetime, max_gap_min: int = 20
) -> tuple[str | None, datetime | None, float | None]:
    best = (None, None, None)
    best_abs = None
    for key in keys:
        ts = parse_goes_time(key)
        if ts is None:
            continue
        gap_min = abs((ts - event_dt).total_seconds()) / 60.0
        if best_abs is None or gap_min < best_abs:
            best_abs = gap_min
            best = (key, ts, gap_min)
    if best_abs is None or best_abs > max_gap_min:
        return None, None, best_abs
    return best


def goes_prefix(product: str, dt: datetime) -> str:
    doy = dt.timetuple().tm_yday
    return f"{product}/{dt:%Y}/{doy:03d}/{dt:%H}/"


def metar_url(station: str, start: datetime, end: datetime) -> str:
    params = [
        ("station", station),
        ("data", "metar"),
        ("year1", start.year),
        ("month1", start.month),
        ("day1", start.day),
        ("hour1", start.hour),
        ("minute1", start.minute),
        ("year2", end.year),
        ("month2", end.month),
        ("day2", end.day),
        ("hour2", end.hour),
        ("minute2", end.minute),
        ("tz", "UTC"),
        ("format", "raw"),
        ("latlon", "no"),
        ("missing", "M"),
        ("trace", "T"),
        ("direct", "no"),
        ("report_type", "3"),
        ("report_type", "4"),
    ]
    return f"{ASOS_URL}?{urllib.parse.urlencode(params)}"


def gfs_cycle(event_dt: datetime) -> tuple[datetime, int]:
    cycle_hour = (event_dt.hour // 6) * 6
    cycle = event_dt.replace(hour=cycle_hour, minute=0, second=0, microsecond=0)
    lead = int(round((event_dt - cycle).total_seconds() / 3600.0 / 3.0) * 3)
    lead = max(0, min(384, lead))
    return cycle, lead


def gfs_index_url_for(cycle: datetime, lead: int) -> str:
    return (
        f"{GFS_BUCKET}/gfs.{cycle:%Y%m%d}/{cycle:%H}/atmos/"
        f"gfs.t{cycle:%H}z.pgrb2.0p25.f{lead:03d}.idx"
    )


def gfs_index_url(event_dt: datetime) -> tuple[str, datetime, int]:
    cycle, lead = gfs_cycle(event_dt)
    return gfs_index_url_for(cycle, lead), cycle, lead


def requested_leads(event_dt: datetime, args) -> tuple[datetime, list[int]]:
    """Return the cycle and the leads to fetch for one event."""
    cycle, _ = gfs_cycle(event_dt)
    if getattr(args, "lead_mode", "list") == "nearest":
        lead = int(round((event_dt - cycle).total_seconds() / 3600.0))
        return cycle, [max(0, min(120, lead))]
    return cycle, list(args.leads)


def is_gfs_field_selected(field: str, level: str, field_set: str = "all") -> bool:
    """Keep the fields the hazard core needs, not every GFS level."""
    f = field.upper()
    lvl = level.lower()
    if field_set == "gust":
        return f == "GUST" and "surface" in lvl
    if f in {"PRATE", "GUST"}:
        return "surface" in lvl
    if f == "PRMSL":
        return "mean sea level" in lvl or "msl" in lvl
    if f in {"CAPE", "CIN"}:
        return "surface" in lvl or "180-0" in lvl or "255-0" in lvl
    if f in {"UGRD", "VGRD"}:
        return "10 m above ground" in lvl or any(
            f"{p} mb" in lvl for p in (850, 700, 500, 300)
        )
    if f == "TMP":
        return "2 m above ground" in lvl or any(
            f"{p} mb" in lvl for p in (850, 700, 500)
        )
    if f == "HGT":
        return any(f"{p} mb" in lvl for p in (850, 700, 500))
    if f == "PWAT":
        return "entire atmosphere" in lvl or "column" in lvl or "atmos" in lvl
    if f == "RH":
        return "2 m above ground" in lvl or any(
            f"{p} mb" in lvl for p in (850, 700, 500)
        )
    if f == "SOILW":
        return "0-0.1" in lvl or "0-0.1 m" in lvl
    return False


def parse_gfs_idx(text: str, field_set: str = "all") -> list[dict]:
    """Parse a GRIB2 .idx file into records with byte ranges."""
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    offsets: list[int] = []
    for line in lines:
        parts = line.split(":")
        if len(parts) < 2:
            offsets.append(0)
            continue
        try:
            offsets.append(int(parts[1]))
        except ValueError:
            offsets.append(0)
    records = []
    for i, line in enumerate(lines):
        parts = line.split(":")
        start = offsets[i]
        end = offsets[i + 1] if i + 1 < len(offsets) else None
        field = parts[3] if len(parts) > 3 else ""
        level = parts[4] if len(parts) > 4 else ""
        records.append(
            {
                "line": line,
                "field": field,
                "level": level,
                "offset": start,
                "length": (end - start) if end is not None else None,
                "selected": bool(GFS_FIELDS.search(f"{field} {level}"))
                and is_gfs_field_selected(field, level, field_set),
            }
        )
    return records


def download(url: str, dest: Path) -> dict:
    dest.parent.mkdir(parents=True, exist_ok=True)
    data = http_get(url)
    dest.write_bytes(data)
    return {"path": str(dest), "bytes": len(data), "sha256": sha256_file(dest)}


def fetch_event(event: dict, out_dir: Path, args) -> dict:
    event_id = event["event_id"]
    event_dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
    event_dir = out_dir / event_id
    event_dir.mkdir(parents=True, exist_ok=True)
    manifest = {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "event_id": event_id,
        "event_time_utc": event["event_time_utc"],
        "stations": sorted(event["stations"]),
        "gfs_only": bool(getattr(args, "gfs_only", False)),
        "field_set": getattr(args, "field_set", "all"),
        "sources": {},
        "limitations": [
            "GOES/GLM entries are key metadata unless --download-goes is set.",
            "GFS .idx is metadata; GRIB decoding is a separate step.",
            "METAR raw text is not converted into observed=0/1 here.",
        ],
    }

    if args.dry_run:
        manifest["sources"]["goes_abi"] = {
            "prefix": goes_prefix("ABI-L2-CMIPF", event_dt),
            "status": "planned",
        }
        manifest["sources"]["goes_glm"] = {
            "prefix": goes_prefix("GLM-L2-LCFA", event_dt),
            "status": "planned",
        }
        cycle, leads = requested_leads(event_dt, args)
        manifest["sources"]["gfs"] = {
            "cycle_utc": cycle.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "leads": [
                {
                    "lead_hours": lead,
                    "index_url": gfs_index_url_for(cycle, lead),
                    "status": "planned",
                }
                for lead in leads
            ],
            "status": "planned",
        }
        (event_dir / "manifest.json").write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        return manifest

    # GOES ABI + GLM: list the hour and pick the nearest scan. Skipped in
    # --gfs-only mode, where only the small GFS gust field is needed.
    if not getattr(args, "gfs_only", False):
        for name, product in (("goes_abi", "ABI-L2-CMIPF"), ("goes_glm", "GLM-L2-LCFA")):
            prefix = goes_prefix(product, event_dt)
            try:
                keys = list_s3_keys(prefix)
                if product == "ABI-L2-CMIPF":
                    # The CMIPF prefix contains every ABI channel; the hazard pipeline
                    # needs the clean IR window (C13), not C01/C02 visible bands.
                    keys = [k for k in keys if "C13" in k]
                key, scan_dt, gap_min = nearest_key(keys, event_dt, args.max_gap_min)
                entry = {
                    "prefix": prefix,
                    "n_keys": len(keys),
                    "status": "not_found",
                }
                if key:
                    entry.update(
                        {
                            "key": key,
                            "url": f"{GOES_BUCKET}/{key}",
                            "scan_utc": scan_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
                            "gap_min": round(gap_min, 2) if gap_min is not None else None,
                            "status": "listed",
                        }
                    )
                    if args.download_goes:
                        entry.update(
                            download(f"{GOES_BUCKET}/{key}", event_dir / "goes" / Path(key).name)
                        )
                        entry["status"] = "downloaded"
                manifest["sources"][name] = entry
            except Exception as exc:  # network or XML failure is recorded, not fatal
                manifest["sources"][name] = {"prefix": prefix, "status": "error", "error": str(exc)}
            time.sleep(0.2)

    # GFS index metadata for every requested lead (small). Byte-range GRIB
    # download is opt-in because one event can be hundreds of MB.
    try:
        cycle, leads = requested_leads(event_dt, args)
        gfs_dir = event_dir / "gfs"
        gfs_dir.mkdir(parents=True, exist_ok=True)
        lead_entries = []
        for lead in leads:
            url = gfs_index_url_for(cycle, lead)
            entry = {"lead_hours": lead, "index_url": url, "status": "planned"}
            try:
                text = http_get(url).decode("utf-8", errors="replace")
                records = parse_gfs_idx(text, getattr(args, "field_set", "all"))
                selected = [r for r in records if r["selected"]]
                entry.update(
                    {
                        "n_records": len(records),
                        "selected_fields": [
                            {
                                "field": r["field"],
                                "level": r["level"],
                                "offset": r["offset"],
                                "length": r["length"],
                            }
                            for r in selected
                        ],
                        "status": "listed",
                    }
                )
                (gfs_dir / f"index_f{lead:03d}.txt").write_text(text, encoding="utf-8")
                if args.download_gfs:
                    grib = gfs_dir / f"gfs_f{lead:03d}_selected.grib2"
                    with grib.open("wb") as fh:
                        for record in selected:
                            if record["length"] is None:
                                continue
                            req = urllib.request.Request(
                                url.rsplit(".idx", 1)[0],
                                headers={
                                    "User-Agent": USER_AGENT,
                                    "Range": (
                                        f'bytes={record["offset"]}-'
                                        f'{record["offset"] + record["length"] - 1}'
                                    ),
                                },
                            )
                            with urllib.request.urlopen(req, timeout=90) as response:
                                fh.write(response.read())
                    entry["grib_path"] = str(grib)
                    entry["grib_sha256"] = sha256_file(grib)
                    entry["status"] = "downloaded_selected_ranges"
            except Exception as exc:
                entry.update({"status": "error", "error": str(exc)})
            lead_entries.append(entry)
            time.sleep(0.2)
        statuses = {e["status"] for e in lead_entries}
        manifest["sources"]["gfs"] = {
            "cycle_utc": cycle.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "leads": lead_entries,
            "status": (
                "error"
                if "error" in statuses
                else ("downloaded_selected_ranges" if args.download_gfs else "listed")
            ),
        }
    except Exception as exc:
        manifest["sources"]["gfs"] = {"status": "error", "error": str(exc)}

    # METAR/SPECI per station, small text. Skipped in --gfs-only mode.
    if not getattr(args, "gfs_only", False):
        start = event_dt - timedelta(minutes=args.window_min)
        end = event_dt + timedelta(minutes=args.window_min)
        manifest["sources"]["metar"] = {}
        for station in manifest["stations"]:
            url = metar_url(station, start, end)
            entry = {"url": url, "status": "planned"}
            try:
                data = http_get(url)
                dest = event_dir / "metar" / f"{station}.raw"
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)
                entry.update(
                    {
                        "path": str(dest),
                        "bytes": len(data),
                        "sha256": sha256_file(dest),
                        "status": "fetched",
                    }
                )
            except Exception as exc:
                entry.update({"status": "error", "error": str(exc)})
            manifest["sources"]["metar"][station] = entry
            time.sleep(0.2)

    (event_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return manifest


def load_events(catalog: Path) -> list[dict]:
    import csv

    with catalog.open("r", encoding="utf-8-sig", newline="") as fh:
        rows = list(csv.DictReader(fh))
    grouped: dict[str, dict] = {}
    for row in rows:
        if (row.get("status") or "").strip().lower() != "verified":
            continue
        event_id = (row.get("event_id") or "").strip()
        if not event_id:
            continue
        entry = grouped.setdefault(
            event_id,
            {
                "event_id": event_id,
                "event_time_utc": (row.get("event_time_utc") or "").strip(),
                "stations": set(),
            },
        )
        entry["stations"].add((row.get("station_id") or "").strip())
    return list(grouped.values())


def run(catalog: Path, out_dir: Path, args) -> int:
    events = load_events(catalog)
    if args.limit:
        events = events[: args.limit]
    if not events:
        print("hindcast fetch: no verified events in catalog", file=sys.stderr)
        return 1
    out_dir.mkdir(parents=True, exist_ok=True)
    errors = 0
    for event in events:
        manifest = fetch_event(event, out_dir, args)
        statuses: list[str] = []
        for value in manifest["sources"].values():
            if isinstance(value, dict) and "status" in value:
                statuses.append(str(value["status"]))
            elif isinstance(value, dict):
                statuses.extend(
                    str(entry.get("status"))
                    for entry in value.values()
                    if isinstance(entry, dict)
                )
        print(
            f"hindcast fetch: {event['event_id']} "
            f"({len(event['stations'])} stations) -> {', '.join(sorted(set(statuses)))}"
        )
        for source, entry in manifest["sources"].items():
            if isinstance(entry, dict) and entry.get("status") == "error":
                errors += 1
                print(f"  {source}: {entry.get('error')}", file=sys.stderr)
    return 1 if errors and args.strict else 0


def selftest() -> int:
    key = (
        "ABI-L2-CMIPF/2026/346/08/"
        "OR_ABI-L2-CMIPF-M6C13_G19_s20263460840210_e20263460849529_c20263460850004.nc"
    )
    ts = parse_goes_time(key)
    assert ts == datetime(2026, 12, 12, 8, 40, 21, tzinfo=timezone.utc), ts
    keys = [key]
    found, scan, gap = nearest_key(keys, datetime(2026, 12, 12, 8, 45, tzinfo=timezone.utc), 20)
    assert found == key and scan is not None and gap is not None and gap < 10
    assert nearest_key(keys, datetime(2026, 12, 12, 9, 30, tzinfo=timezone.utc), 20)[0] is None

    url = metar_url("SGAS", datetime(2026, 12, 8, 21, tzinfo=timezone.utc), datetime(2026, 12, 9, 1, tzinfo=timezone.utc))
    assert "station=SGAS" in url and "data=metar" in url and "report_type=4" in url

    index_url, cycle, lead = gfs_index_url(datetime(2026, 12, 9, 0, 56, tzinfo=timezone.utc))
    assert cycle.hour == 0 and lead == 0 and "gfs.20261209/00" in index_url

    idx = "\n".join(
        [
            "1:0:d=2026120900:PRATE:surface:anl:",
            "2:120:d=2026120900:GUST:surface:anl:",
            "3:240:d=2026120900:UGRD:850 mb:anl:",
            "4:360:d=2026120900:UGRD:80 m above ground:anl:",
        ]
    )
    records = parse_gfs_idx(idx)
    assert records[0]["offset"] == 0 and records[0]["length"] == 120
    assert records[1]["field"] == "GUST" and records[1]["length"] == 120
    assert all(r["selected"] for r in records[:3])
    assert not records[3]["selected"]
    gust_only = parse_gfs_idx(idx, field_set="gust")
    assert [r["field"] for r in gust_only if r["selected"]] == ["GUST"]

    print("hindcast fetch selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch free hindcast archives/metadata")
    parser.add_argument("--catalog", type=Path, default=Path("datos/hindcast/events.csv"))
    parser.add_argument("--out-dir", type=Path, default=Path("datos/hindcast/raw"))
    parser.add_argument("--max-gap-min", type=int, default=20)
    parser.add_argument("--window-min", type=int, default=180)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--download-goes", action="store_true")
    parser.add_argument(
        "--lead-mode",
        choices=["list", "nearest"],
        default="list",
        help="'list' uses --leads; 'nearest' picks the hourly lead closest to the event",
    )
    parser.add_argument(
        "--leads",
        default="0,1,3,6,18",
        help="Comma-separated GFS forecast leads to index/download (default 0,1,3,6,18)",
    )
    parser.add_argument("--download-gfs", action="store_true")
    parser.add_argument(
        "--gfs-only",
        action="store_true",
        help="Skip GOES/S3 and METAR requests (used for GFS-only stationary verification)",
    )
    parser.add_argument(
        "--field-set",
        choices=["all", "gust"],
        default="all",
        help="GFS fields to select: 'all' (hazard core) or 'gust' (surface GUST only)",
    )
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    args.leads = sorted(
        {
            int(part)
            for part in str(args.leads).split(",")
            if part.strip().isdigit() and int(part) >= 0
        }
    )
    if not args.leads:
        parser.error("--leads must contain at least one non-negative integer")
    if args.selftest:
        return selftest()
    return run(args.catalog, args.out_dir, args)


if __name__ == "__main__":
    raise SystemExit(main())
