#!/usr/bin/env python3
"""Fetch compact GEFS 0.25-degree ensemble mean/std GUST fields for hindcast events.

The NOAA GEFS AWS Open Data bucket publishes ``geavg`` (ensemble mean) and
``gespr`` (ensemble standard deviation) 0.25-degree fields on a 6-hourly cycle
with 3-hourly leads. This script downloads only the surface ``GUST`` byte range
from each file and writes one directory per catalog event with a manifest.

It does not fetch all 31 members; the resulting snapshot is a Gaussian
parameterisation of the official ensemble mean/spread, explicitly labelled in
the snapshot metadata so it cannot be confused with a member-fraction product.

Usage:
    python3 scripts/fetch_gefs_hindcast.py \\
        --catalog datos/hindcast/events_w1_2021_2026.csv \\
        --out-dir datos/hindcast/gefs_run/raw --workers 12

    python3 scripts/fetch_gefs_hindcast.py --selftest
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
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "ara-alert/gefs-hindcast-archive/v1"
BUCKET = "https://noaa-gefs-pds.s3.amazonaws.com"
USER_AGENT = "ara-alert-gefs-hindcast/0.1 (+https://www.ara-alert.com; experimental)"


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
            code = getattr(exc, "code", None)
            if code == 404:
                raise
            if attempt < 3:
                time.sleep(1.5 * (attempt + 1))
                continue
            raise
    if last_error:
        raise last_error
    raise RuntimeError("unreachable")


def nearest_cycle_lead(event_dt: datetime) -> tuple[datetime, int]:
    """Return the nearest 00/06/12/18Z cycle and 3-hourly lead."""
    cycle_hour = (event_dt.hour // 6) * 6
    cycle = event_dt.replace(hour=cycle_hour, minute=0, second=0, microsecond=0)
    lead = int(round((event_dt - cycle).total_seconds() / 3600.0 / 3.0) * 3)
    if lead > 384:
        cycle += timedelta(hours=6)
        lead -= 6
    return cycle, max(0, lead)


def gefs_key_url(cycle: datetime, lead: int, member: str) -> tuple[str, str]:
    hh = f"{cycle.hour:02d}"
    base = (
        f"{BUCKET}/gefs.{cycle:%Y%m%d}/{hh}/atmos/pgrb2sp25/"
        f"{member}.t{hh}z.pgrb2s.0p25.f{lead:03d}"
    )
    return base, base + ".idx"


def gust_range_from_idx(text: str) -> tuple[int, int, str]:
    """Parse a GEFS .idx and return (offset, length, line) for surface GUST."""
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    parsed: list[tuple[int, list[str]]] = []
    for line in lines:
        parts = line.split(":")
        if len(parts) < 5:
            continue
        try:
            offset = int(parts[1])
        except ValueError:
            continue
        parsed.append((offset, parts))
    for i, (offset, parts) in enumerate(parsed):
        field, level = parts[3].upper(), parts[4].lower()
        if field == "GUST" and "surface" in level:
            if i + 1 >= len(parsed):
                raise ValueError("GUST is the last record; cannot infer length")
            end = parsed[i + 1][0]
            if end <= offset:
                raise ValueError(f"invalid GUST byte range {offset}-{end}")
            return offset, end - offset, lines[lines.index(":".join(parts))] if False else ""
    raise ValueError("surface GUST record not found in GEFS index")


def fetch_one(event: dict, out_dir: Path, threshold_kmh: float) -> dict:
    event_id = event["event_id"]
    event_dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
    cycle, lead = nearest_cycle_lead(event_dt)
    valid = cycle + timedelta(hours=lead)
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
        "threshold_kmh": threshold_kmh,
        "product": "GEFS 0.25 deg ensemble mean/std (geavg/gespr), Gaussian summary",
        "sources": {},
        "status": "ok",
    }
    try:
        for member, short in (("geavg", "mean"), ("gespr", "spread")):
            base, idx_url = gefs_key_url(cycle, lead, member)
            idx_text = http_bytes(idx_url).decode("utf-8", "replace")
            offset, length, _ = gust_range_from_idx(idx_text)
            data = http_bytes(
                base,
                headers={"Range": f"bytes={offset}-{offset + length - 1}"},
                timeout=90,
            )
            dest = event_dir / f"gefs_{short}_f{lead:03d}.grib2"
            dest.write_bytes(data)
            manifest["sources"][short] = {
                "member": member,
                "idx_url": idx_url,
                "url": base,
                "offset": offset,
                "length": length,
                "field": "GUST",
                "level": "surface",
                "path": dest.name,
                "bytes": len(data),
                "sha256": sha256_file(dest),
                "status": "downloaded",
            }
    except Exception as exc:  # record per-event failure, do not invent a field
        manifest["status"] = "error"
        manifest["error"] = str(exc)
        manifest["sources"] = {}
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
        entry = grouped.setdefault(
            event_id,
            {"event_id": event_id, "event_time_utc": (row.get("event_time_utc") or "").strip()},
        )
    return list(grouped.values())


def selftest() -> int:
    event_dt = datetime(2025, 11, 16, 18, 41, tzinfo=timezone.utc)
    cycle, lead = nearest_cycle_lead(event_dt)
    assert cycle == datetime(2025, 11, 16, 18, 0, tzinfo=timezone.utc), cycle
    assert lead == 0, lead
    early = datetime(2025, 11, 16, 7, 1, tzinfo=timezone.utc)
    cycle2, lead2 = nearest_cycle_lead(early)
    assert cycle2 == datetime(2025, 11, 16, 6, 0, tzinfo=timezone.utc), cycle2
    assert lead2 == 0, lead2
    later = datetime(2025, 11, 16, 20, 0, tzinfo=timezone.utc)
    cycle3, lead3 = nearest_cycle_lead(later)
    assert cycle3 == datetime(2025, 11, 16, 18, 0, tzinfo=timezone.utc), cycle3
    assert lead3 == 3, lead3
    idx = "\n".join([
        "1:0:d=2025111600:HGT:10 mb:3 hour fcst:ens mean",
        "2:439632:d=2025111600:GUST:surface:3 hour fcst:ens mean",
        "3:927686:d=2025111600:TMP:2 m above ground:3 hour fcst:ens mean",
    ])
    offset, length, _ = gust_range_from_idx(idx)
    assert offset == 439632 and length == 488054, (offset, length)
    base, idx_url = gefs_key_url(cycle3, lead3, "geavg")
    assert "pgrb2sp25/geavg.t18z.pgrb2s.0p25.f003" in base
    assert idx_url == base + ".idx"
    print("gefs hindcast fetch selftest: OK")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--catalog", type=Path, default=ROOT / "datos/hindcast/events_w1_2021_2026.csv")
    parser.add_argument("--out-dir", type=Path, default=ROOT / "datos/hindcast/gefs_run/raw")
    parser.add_argument("--threshold-kmh", type=float, default=90.0)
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
        print("gefs hindcast: no verified events in catalog", file=sys.stderr)
        return 1
    args.out_dir.mkdir(parents=True, exist_ok=True)
    errors = 0
    done = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        futures = {
            pool.submit(fetch_one, event, args.out_dir, args.threshold_kmh): event
            for event in events
        }
        for future in concurrent.futures.as_completed(futures):
            event = futures[future]
            try:
                manifest = future.result()
            except Exception as exc:  # pragma: no cover - worker crash fallback
                manifest = {"event_id": event["event_id"], "status": "error", "error": str(exc)}
            done += 1
            if manifest.get("status") != "ok":
                errors += 1
                print(f"gefs hindcast: {manifest.get('event_id')} ERROR {manifest.get('error')}", file=sys.stderr)
            if done % 25 == 0 or done == len(events):
                print(f"gefs hindcast: {done}/{len(events)} events, {errors} errors")
    return 1 if errors and args.strict else 0


if __name__ == "__main__":
    raise SystemExit(main())
