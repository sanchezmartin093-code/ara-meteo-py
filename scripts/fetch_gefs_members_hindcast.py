#!/usr/bin/env python3
"""Fetch all 31 GEFS members' surface GUST for hindcast events.

NOAA GEFS 0.5-degree ``pgrb2bp5`` archive: control ``gec00`` plus ``gep01``..``gep30``.
For each event the nearest 6-hourly cycle / 3-hourly lead is used; only the
surface GUST byte range is downloaded from each member and concatenated into one
``gefs_members_fNNN.grib2`` per event. This is the real 31-member fraction
input (not the mean/std Gaussian summary).

Usage:
    python3 scripts/fetch_gefs_members_hindcast.py \
        --catalog datos/hindcast/events_w1_2021_2026.csv \
        --out-dir datos/hindcast/gefs_members_run/raw --workers 32
    python3 scripts/fetch_gefs_members_hindcast.py --selftest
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
SCHEMA = "ara-alert/gefs-members-hindcast-archive/v1"
BUCKET = "https://noaa-gefs-pds.s3.amazonaws.com"
USER_AGENT = "ara-alert-gefs-members/0.1 (+https://www.ara-alert.com; experimental)"
MEMBERS = ["gec00"] + [f"gep{i:02d}" for i in range(1, 31)]


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def http_bytes(url: str, headers: dict | None = None, timeout: int = 60) -> bytes:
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
                time.sleep(1.2 * (attempt + 1))
                continue
            raise
    if last_error:
        raise last_error
    raise RuntimeError("unreachable")


def nearest_cycle_lead(event_dt: datetime) -> tuple[datetime, int]:
    cycle_hour = (event_dt.hour // 6) * 6
    cycle = event_dt.replace(hour=cycle_hour, minute=0, second=0, microsecond=0)
    lead = int(round((event_dt - cycle).total_seconds() / 3600.0 / 3.0) * 3)
    if lead > 384:
        cycle += timedelta(hours=6)
        lead -= 6
    return cycle, max(0, lead)


def member_base_url(cycle: datetime, lead: int, member: str) -> str:
    hh = f"{cycle.hour:02d}"
    return (
        f"{BUCKET}/gefs.{cycle:%Y%m%d}/{hh}/atmos/pgrb2bp5/"
        f"{member}.t{hh}z.pgrb2b.0p50.f{lead:03d}"
    )


def gust_range_from_idx(text: str) -> tuple[int, int]:
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    records: list[tuple[int, list[str]]] = []
    for line in lines:
        parts = line.split(":")
        if len(parts) < 5:
            continue
        try:
            offset = int(parts[1])
        except ValueError:
            continue
        records.append((offset, parts))
    for i, (offset, parts) in enumerate(records):
        if parts[3].upper() == "GUST" and "surface" in parts[4].lower():
            if i + 1 >= len(records):
                raise ValueError("GUST is last record")
            end = records[i + 1][0]
            if end <= offset:
                raise ValueError("invalid GUST range")
            return offset, end - offset
    raise ValueError("surface GUST record not found")


def fetch_member(cycle: datetime, lead: int, member: str) -> tuple[str, bytes, int, int]:
    base = member_base_url(cycle, lead, member)
    idx = http_bytes(base + ".idx", timeout=45).decode("utf-8", "replace")
    offset, length = gust_range_from_idx(idx)
    data = http_bytes(base, headers={"Range": f"bytes={offset}-{offset + length - 1}"}, timeout=90)
    if len(data) != length:
        raise ValueError(f"short range for {member}: {len(data)} != {length}")
    return member, data, offset, length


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
        entry = grouped.setdefault(event_id, {
            "event_id": event_id,
            "event_time_utc": (row.get("event_time_utc") or "").strip(),
        })
    return list(grouped.values())


def build_event_manifest(event: dict, out_dir: Path, members_order: list[str], ranges: dict) -> dict:
    event_id = event["event_id"]
    event_dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
    cycle, lead = nearest_cycle_lead(event_dt)
    valid = cycle + timedelta(hours=lead)
    event_dir = out_dir / event_id
    dest = event_dir / f"gefs_members_f{lead:03d}.grib2"
    manifest = {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "event_id": event_id,
        "event_time_utc": event["event_time_utc"],
        "cycle_utc": cycle.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "lead_hours": lead,
        "valid_utc": valid.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "valid_gap_minutes": round((valid - event_dt).total_seconds() / 60.0, 1),
        "product": "GEFS 0.5 deg pgrb2b surface GUST, 31 members",
        "members": MEMBERS,
        "sources": {
            "grib": {
                "path": dest.name,
                "bytes": dest.stat().st_size,
                "sha256": sha256_file(dest),
                "member_ranges": {
                    m: {"offset": ranges[m][0], "length": ranges[m][1]} for m in members_order
                },
                "status": "downloaded",
            }
        },
        "status": "ok",
    }
    (event_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return manifest


def selftest() -> int:
    event_dt = datetime(2025, 11, 16, 18, 41, tzinfo=timezone.utc)
    cycle, lead = nearest_cycle_lead(event_dt)
    assert cycle == datetime(2025, 11, 16, 18, 0, tzinfo=timezone.utc) and lead == 0, (cycle, lead)
    later = datetime(2025, 11, 16, 20, 0, tzinfo=timezone.utc)
    c2, l2 = nearest_cycle_lead(later)
    assert c2 == cycle and l2 == 3, (c2, l2)
    assert "gefs.20251116/18/atmos/pgrb2bp5/gep01.t18z.pgrb2b.0p50.f003" in member_base_url(c2, l2, "gep01")
    idx = "\n".join([
        "1:0:d=2025111600:HGT:10 mb:3 hour fcst:ENS=+1",
        "2:6884004:d=2025111600:GUST:surface:3 hour fcst:ENS=+1",
        "3:7055584:d=2025111600:TMP:2 m above ground:3 hour fcst:ENS=+1",
    ])
    off, length = gust_range_from_idx(idx)
    assert off == 6884004 and length == 171580, (off, length)
    assert len(MEMBERS) == 31 and MEMBERS[0] == "gec00" and MEMBERS[-1] == "gep30"
    print("gefs members fetch selftest: OK")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--catalog", type=Path, default=ROOT / "datos/hindcast/events_w1_2021_2026.csv")
    parser.add_argument("--out-dir", type=Path, default=ROOT / "datos/hindcast/gefs_members_run/raw")
    parser.add_argument("--workers", type=int, default=32)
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
        print("gefs members: no verified events", file=sys.stderr)
        return 1
    args.out_dir.mkdir(parents=True, exist_ok=True)
    by_id = {e["event_id"]: e for e in events}
    plan = []
    for e in events:
        dt = datetime.fromisoformat(e["event_time_utc"].replace("Z", "+00:00"))
        cycle, lead = nearest_cycle_lead(dt)
        for member in MEMBERS:
            plan.append((e["event_id"], cycle, lead, member))
    buffers: dict[str, dict[str, tuple[bytes, int, int]]] = {e["event_id"]: {} for e in events}
    errors: dict[str, str] = {}
    completed_events = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        futures = {
            pool.submit(fetch_member, cycle, lead, member): (event_id, member)
            for event_id, cycle, lead, member in plan
        }
        for future in concurrent.futures.as_completed(futures):
            event_id, member = futures[future]
            try:
                m, data, offset, length = future.result()
                buffers[event_id][m] = (data, offset, length)
            except Exception as exc:
                errors[event_id] = f"{member}: {exc}"
                continue
            if len(buffers[event_id]) == len(MEMBERS) and event_id not in errors:
                event = by_id[event_id]
                dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
                cycle, lead = nearest_cycle_lead(dt)
                event_dir = args.out_dir / event_id
                event_dir.mkdir(parents=True, exist_ok=True)
                dest = event_dir / f"gefs_members_f{lead:03d}.grib2"
                with dest.open("wb") as fh:
                    for m in MEMBERS:
                        fh.write(buffers[event_id][m][0])
                ranges = {m: (buffers[event_id][m][1], buffers[event_id][m][2]) for m in MEMBERS}
                build_event_manifest(event, args.out_dir, MEMBERS, ranges)
                buffers.pop(event_id, None)
                completed_events += 1
                if completed_events % 10 == 0 or completed_events == len(events):
                    print(f"gefs members: {completed_events}/{len(events)} events, {len(errors)} errors")
    if errors:
        for event_id, err in sorted(errors.items()):
            print(f"gefs members: {event_id} ERROR {err}", file=sys.stderr)
    return 1 if errors and args.strict else 0


if __name__ == "__main__":
    raise SystemExit(main())
