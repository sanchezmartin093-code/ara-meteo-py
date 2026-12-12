#!/usr/bin/env python3
"""Fetch one GFS lead from several cycles per hindcast event.

The nearest-lead mode covers only the lead whose valid time matches the event.
This script adds multi-cycle coverage: for each event it selects the last N
00/06/12/18 UTC cycles before the event and the hourly lead closest to it, so
the dataset builder can fill 30–120 min, 2–6 h and 6–18 h windows when the event
time permits.

Usage:
    python3 scripts/hindcast_fetch_cycles.py \
        --catalog datos/hindcast/events.csv \
        --out-dir datos/hindcast/raw \
        --cycles 4 --max-lead-hours 24 --download-gfs

    python3 scripts/hindcast_fetch_cycles.py --selftest

Outputs:
    datos/hindcast/raw/<event_id>/gfs/<cycle_stamp>/gfs_fNNN_selected.grib2
    datos/hindcast/raw/<event_id>/gfs/<cycle_stamp>/manifest.json
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from hindcast_fetch import (  # noqa: E402
    GFS_BUCKET,
    USER_AGENT,
    gfs_index_url_for,
    http_get,
    load_events,
    parse_gfs_idx,
    sha256_file,
)

SCHEMA = "ara-alert/hindcast-gfs-cycle/v1"


def cycles_before(event_dt: datetime, count: int = 4) -> list[datetime]:
    """Last 00/06/12/18 UTC cycles at or before the event."""
    floor_hour = (event_dt.hour // 6) * 6
    cursor = event_dt.replace(hour=floor_hour, minute=0, second=0, microsecond=0)
    if cursor > event_dt:
        cursor -= timedelta(hours=6)
    cycles = []
    for _ in range(count):
        cycles.append(cursor)
        cursor -= timedelta(hours=6)
    return list(reversed(cycles))


def select_cycles(
    event_dt: datetime, count: int = 4, max_lead_hours: int = 24
) -> list[tuple[datetime, int]]:
    out = []
    for cycle in cycles_before(event_dt, count):
        lead = int(round((event_dt - cycle).total_seconds() / 3600.0))
        if 0 <= lead <= max_lead_hours:
            out.append((cycle, lead))
    # De-duplicate by (cycle, lead) and sort by lead then cycle.
    return sorted(set(out), key=lambda x: (x[1], x[0]))


def fetch_lead(cycle: datetime, lead: int, dest_dir: Path, download: bool) -> dict:
    dest_dir.mkdir(parents=True, exist_ok=True)
    url = gfs_index_url_for(cycle, lead)
    entry = {
        "schema": SCHEMA,
        "cycle_utc": cycle.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "lead_hours": lead,
        "index_url": url,
        "status": "planned",
    }
    try:
        text = http_get(url).decode("utf-8", errors="replace")
        records = parse_gfs_idx(text)
        selected = [r for r in records if r["selected"]]
        (dest_dir / "index.txt").write_text(text, encoding="utf-8")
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
        if download:
            grib = dest_dir / f"gfs_f{lead:03d}_selected.grib2"
            with grib.open("wb") as fh:
                for record in selected:
                    if record["length"] is None:
                        continue
                    request = urllib.request.Request(
                        url.rsplit(".idx", 1)[0],
                        headers={
                            "User-Agent": USER_AGENT,
                            "Range": (
                                f'bytes={record["offset"]}-'
                                f'{record["offset"] + record["length"] - 1}'
                            ),
                        },
                    )
                    with urllib.request.urlopen(request, timeout=90) as response:
                        fh.write(response.read())
            entry["grib_path"] = str(grib)
            entry["grib_bytes"] = grib.stat().st_size
            entry["grib_sha256"] = sha256_file(grib)
            entry["status"] = "downloaded_selected_ranges"
    except Exception as exc:
        entry.update({"status": "error", "error": str(exc)})
    (dest_dir / "manifest.json").write_text(
        json.dumps(entry, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return entry


def run(catalog: Path, out_dir: Path, count: int, max_lead: int, download: bool, limit: int) -> int:
    events = load_events(catalog)
    if limit:
        events = events[:limit]
    if not events:
        print("hindcast cycles: no verified events", file=sys.stderr)
        return 1
    errors = 0
    for event in events:
        event_dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
        pairs = select_cycles(event_dt, count, max_lead)
        if not pairs:
            print(f"hindcast cycles: {event['event_id']} -> no cycle within lead window")
            continue
        summary = []
        for cycle, lead in pairs:
            stamp = cycle.strftime("%Y%m%dT%H%MZ")
            dest = out_dir / event["event_id"] / "gfs" / stamp
            entry = fetch_lead(cycle, lead, dest, download)
            summary.append((entry["cycle_utc"], lead, entry["status"]))
            if entry["status"] == "error":
                errors += 1
            time.sleep(0.2)
        print(
            f"hindcast cycles: {event['event_id']} -> "
            + ", ".join(f"{c} f{h:03d} {s}" for c, h, s in summary)
        )
    return 1 if errors else 0


def selftest() -> int:
    t = datetime(2026, 12, 9, 0, 56, tzinfo=timezone.utc)
    pairs = select_cycles(t, count=4, max_lead_hours=24)
    assert (datetime(2026, 12, 9, 0, tzinfo=timezone.utc), 1) in pairs, pairs
    assert (datetime(2026, 12, 8, 18, tzinfo=timezone.utc), 7) in pairs, pairs
    assert (datetime(2026, 12, 8, 12, tzinfo=timezone.utc), 13) in pairs, pairs
    assert (datetime(2026, 12, 8, 6, tzinfo=timezone.utc), 19) in pairs, pairs
    assert all(0 <= lead <= 24 for _, lead in pairs)
    print("hindcast cycles selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch multi-cycle GFS leads per event")
    parser.add_argument("--catalog", type=Path, default=Path("datos/hindcast/events.csv"))
    parser.add_argument("--out-dir", type=Path, default=Path("datos/hindcast/raw"))
    parser.add_argument("--cycles", type=int, default=4)
    parser.add_argument("--max-lead-hours", type=int, default=24)
    parser.add_argument("--download-gfs", action="store_true")
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        return selftest()
    return run(
        args.catalog,
        args.out_dir,
        args.cycles,
        args.max_lead_hours,
        args.download_gfs,
        args.limit,
    )


if __name__ == "__main__":
    raise SystemExit(main())
