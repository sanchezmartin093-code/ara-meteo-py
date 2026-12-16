#!/usr/bin/env python3
"""Fetch compact GFS 0.25-degree environmental fields for W1 hindcast events.

Downloads only 13 selected byte ranges from the NOAA GFS AWS Open Data archive
(nearest hourly lead to each event): surface GUST, MUCAPE/CIN (180-0 mb),
10 m/850/700/500 hPa winds, MSLP and PWAT. The messages are concatenated into
one small GRIB2 per event; GOES/GLM and METAR fetches are intentionally skipped.

Usage:
    python3 scripts/fetch_gfs_env_hindcast.py \\
        --catalog datos/hindcast/events_w1_2021_2026.csv \\
        --out-dir datos/hindcast/gfs_env/raw --workers 12

    python3 scripts/fetch_gfs_env_hindcast.py --selftest
"""

from __future__ import annotations

import argparse
import concurrent.futures
import csv
import hashlib
import json
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "ara-alert/gfs-env-hindcast-archive/v1"
BUCKET = "https://noaa-gfs-bdp-pds.s3.amazonaws.com"
USER_AGENT = "ara-alert-gfs-env-hindcast/0.1 (+https://www.ara-alert.com; experimental)"
# (field, level substring) pairs, matched against the GFS .idx fields/levels.
SELECTED = [
    ("GUST", "surface"),
    ("CAPE", "180-0 mb above ground"),
    ("CIN", "180-0 mb above ground"),
    ("UGRD", "10 m above ground"),
    ("VGRD", "10 m above ground"),
    ("UGRD", "850 mb"),
    ("VGRD", "850 mb"),
    ("UGRD", "700 mb"),
    ("VGRD", "700 mb"),
    ("UGRD", "500 mb"),
    ("VGRD", "500 mb"),
    ("PRMSL", "mean sea level"),
    ("PWAT", "entire atmosphere"),
]


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def http_bytes(url: str, headers: dict | None = None, timeout: int = 45) -> bytes:
    last_error = None
    for attempt in range(4):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, **(headers or {})})
            with urllib.request.urlopen(req, timeout=timeout) as response:
                return response.read()
        except (urllib.error.HTTPError, urllib.error.URLError, TimeoutError, OSError) as exc:
            last_error = exc
            if getattr(exc, "code", None) == 404:
                raise
            if attempt < 3:
                time.sleep(1.5 * (attempt + 1))
                continue
            raise
    if last_error:
        raise last_error
    raise RuntimeError("unreachable")


def nearest_cycle_lead(event_dt: datetime) -> tuple[datetime, int]:
    cycle_hour = (event_dt.hour // 6) * 6
    cycle = event_dt.replace(hour=cycle_hour, minute=0, second=0, microsecond=0)
    lead = int(round((event_dt - cycle).total_seconds() / 3600.0))
    if lead > 384:
        cycle += time_resolution_6h()
        lead -= 6
    return cycle, max(0, min(384, lead))


def time_resolution_6h():
    from datetime import timedelta
    return timedelta(hours=6)


def gfs_url(cycle: datetime, lead: int) -> tuple[str, str]:
    base = f"{BUCKET}/gfs.{cycle:%Y%m%d}/{cycle:%H}/atmos/gfs.t{cycle:%H}z.pgrb2.0p25.f{lead:03d}"
    return base, base + ".idx"


def selected_ranges(text: str) -> list[dict]:
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    parsed: list[list] = []
    for line in lines:
        parts = line.split(":")
        if len(parts) < 5:
            continue
        try:
            offset = int(parts[1])
        except ValueError:
            continue
        parsed.append([offset, parts])
    out: list[dict] = []
    used: set[tuple[str, str]] = set()
    for i, (offset, parts) in enumerate(parsed):
        field, level = parts[3].upper(), parts[4]
        key_match = None
        for want_field, want_level in SELECTED:
            if (want_field, want_level) in used:
                continue
            if field == want_field and want_level in level.lower():
                key_match = (want_field, want_level)
                break
        if key_match is None:
            continue
        if i + 1 >= len(parsed):
            continue
        end = parsed[i + 1][0]
        if end <= offset:
            continue
        used.add(key_match)
        out.append({
            "field": field, "level": level, "offset": offset, "length": end - offset,
            "line": ":".join(parts),
        })
    missing = [f"{f}:{l}" for f, l in SELECTED if (f, l) not in used]
    if missing:
        raise ValueError("missing selected GFS fields: " + ", ".join(missing))
    return out


def fetch_one(event: dict, out_dir: Path) -> dict:
    event_id = event["event_id"]
    event_dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
    cycle, lead = nearest_cycle_lead(event_dt)
    valid = cycle + time_resolution_6h() if False else cycle + __import__("datetime").timedelta(hours=lead)
    event_dir = out_dir / event_id
    event_dir.mkdir(parents=True, exist_ok=True)
    manifest = {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "event_id": event_id,
        "event_time_utc": event["event_time_utc"],
        "cycle_utc": cycle.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "lead_hours": lead,
        "valid_utc": valid.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "valid_gap_minutes": round((valid - event_dt).total_seconds() / 60.0, 1),
        "selected_fields": [f"{f}:{l}" for f, l in SELECTED],
        "status": "ok",
        "sources": {},
    }
    try:
        base, idx_url = gfs_url(cycle, lead)
        idx_text = http_bytes(idx_url).decode("utf-8", "replace")
        ranges = selected_ranges(idx_text)
        dest = event_dir / f"gfs_env_f{lead:03d}.grib2"
        with dest.open("wb") as fh:
            for rec in ranges:
                data = http_bytes(
                    base,
                    headers={"Range": f"bytes={rec['offset']}-{rec['offset'] + rec['length'] - 1}"},
                    timeout=90,
                )
                if len(data) != rec["length"]:
                    raise ValueError(
                        f"short range {rec['field']}:{rec['level']} {len(data)} != {rec['length']}"
                    )
                fh.write(data)
        manifest["sources"]["grib"] = {
            "idx_url": idx_url,
            "url": base,
            "path": dest.name,
            "bytes": dest.stat().st_size,
            "sha256": sha256_file(dest),
            "selected_fields": [
                {"field": r["field"], "level": r["level"], "offset": r["offset"],
                 "length": r["length"]} for r in ranges
            ],
            "status": "downloaded",
        }
    except Exception as exc:
        manifest["status"] = "error"
        manifest["error"] = str(exc)
    (event_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return manifest


def load_events(catalog: Path) -> list[dict]:
    with catalog.open("r", encoding="utf-8-sig", newline="") as fh:
        rows = list(csv.DictReader(fh))
    grouped: dict[str, dict] = {}
    for row in rows:
        if (row.get("status") or "").strip().lower() != "verified":
            continue
        event_id = (row.get("event_id") or "").strip()
        if not event_id:
            continue
        grouped.setdefault(event_id, {
            "event_id": event_id,
            "event_time_utc": (row.get("event_time_utc") or "").strip(),
        })
    return list(grouped.values())


def selftest() -> int:
    event_dt = datetime(2025, 11, 16, 18, 41, tzinfo=timezone.utc)
    cycle, lead = nearest_cycle_lead(event_dt)
    assert cycle == datetime(2025, 11, 16, 18, 0, tzinfo=timezone.utc), cycle
    assert lead == 1, lead
    base, idx = gfs_url(cycle, lead)
    assert "gfs.20251116/18/atmos/gfs.t18z.pgrb2.0p25.f001" in base and idx == base + ".idx"
    lines = [
        "1:0:d=2025111618:PRATE:surface:1 hour fcst:",
        "2:100:d=2025111618:GUST:surface:1 hour fcst:",
        "3:200:d=2025111618:CAPE:180-0 mb above ground:1 hour fcst:",
        "4:300:d=2025111618:CIN:180-0 mb above ground:1 hour fcst:",
        "5:400:d=2025111618:UGRD:10 m above ground:1 hour fcst:",
        "6:500:d=2025111618:VGRD:10 m above ground:1 hour fcst:",
        "7:600:d=2025111618:UGRD:850 mb:1 hour fcst:",
        "8:700:d=2025111618:VGRD:850 mb:1 hour fcst:",
        "9:800:d=2025111618:UGRD:700 mb:1 hour fcst:",
        "10:900:d=2025111618:VGRD:700 mb:1 hour fcst:",
        "11:1000:d=2025111618:UGRD:500 mb:1 hour fcst:",
        "12:1100:d=2025111618:VGRD:500 mb:1 hour fcst:",
        "13:1200:d=2025111618:PRMSL:mean sea level:1 hour fcst:",
        "14:1300:d=2025111618:PWAT:entire atmosphere (considered as a single layer):1 hour fcst:",
        "15:1400:d=2025111618:TMP:2 m above ground:1 hour fcst:",
    ]
    recs = selected_ranges("\n".join(lines))
    assert len(recs) == len(SELECTED), len(recs)
    assert all(r["length"] == 100 for r in recs), recs
    print("gfs env hindcast fetch selftest: OK")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--catalog", type=Path, default=ROOT / "datos/hindcast/events_w1_2021_2026.csv")
    parser.add_argument("--out-dir", type=Path, default=ROOT / "datos/hindcast/gfs_env/raw")
    parser.add_argument("--workers", type=int, default=12)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args(argv)
    if args.selftest:
        return selftest()
    events = load_events(args.catalog)
    if args.limit:
        events = events[: args.limit]
    if not events:
        print("gfs env hindcast: no verified events", file=sys.stderr)
        return 1
    args.out_dir.mkdir(parents=True, exist_ok=True)
    errors = 0
    done = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        futures = {pool.submit(fetch_one, e, args.out_dir): e for e in events}
        for future in concurrent.futures.as_completed(futures):
            event = futures[future]
            try:
                manifest = future.result()
            except Exception as exc:
                manifest = {"event_id": event["event_id"], "status": "error", "error": str(exc)}
            done += 1
            if manifest.get("status") != "ok":
                errors += 1
                print(f"gfs env hindcast: {manifest.get('event_id')} ERROR {manifest.get('error')}", file=sys.stderr)
            if done % 25 == 0 or done == len(events):
                print(f"gfs env hindcast: {done}/{len(events)} events, {errors} errors")
    return 1 if errors and args.strict else 0


if __name__ == "__main__":
    raise SystemExit(main())
