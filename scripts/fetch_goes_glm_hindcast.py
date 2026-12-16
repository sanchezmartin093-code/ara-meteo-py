#!/usr/bin/env python3
"""Fetch GOES GLM-L2-LCFA files around W1 hindcast events.

Uses GOES-16 before 2025-04-04 and GOES-19 afterwards. For each event the S3
hour listing is scanned and the 20-second LCFA files overlapping
[event_time - window_sec, event_time + window_sec] are downloaded into a
per-event directory with a manifest. Files are compact (~0.3-0.8 MB) and raw
netCDF is kept locally for the feature extractor; nothing is invented when a
file is unavailable.

Usage:
    python3 scripts/fetch_goes_glm_hindcast.py \
        --catalog datos/hindcast/events_w1_2021_2026.csv \
        --out-dir datos/hindcast/goes_glm_run/raw --workers 24 --window-sec 40
    python3 scripts/fetch_goes_glm_hindcast.py --selftest
"""

from __future__ import annotations

import argparse
import concurrent.futures
import csv
import hashlib
import json
import re
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "ara-alert/goes-glm-hindcast-archive/v1"
USER_AGENT = "ara-alert-glm-hindcast/0.1 (+https://www.ara-alert.com; experimental)"
GOES19_DATE = datetime(2025, 4, 4, tzinfo=timezone.utc)
KEY_RE = re.compile(r"_s(\d{14})_e(\d{14})_c\d+\.nc$")


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def http_bytes(url: str, timeout: int = 60) -> bytes:
    last = None
    for attempt in range(4):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return resp.read()
        except (urllib.error.HTTPError, urllib.error.URLError, TimeoutError, OSError) as exc:
            last = exc
            if getattr(exc, "code", None) == 404:
                raise
            if attempt < 3:
                time.sleep(1.2 * (attempt + 1))
                continue
            raise
    if last:
        raise last
    raise RuntimeError("unreachable")


def parse_goes_stamp(text: str) -> datetime:
    """Parse YYYYJJJHHMMSSd (14 digits with tenths of second)."""
    if len(text) != 14 or not text.isdigit():
        raise ValueError(f"invalid GOES stamp: {text!r}")
    year = int(text[0:4])
    doy = int(text[4:7])
    hour = int(text[7:9])
    minute = int(text[9:11])
    second = int(text[11:13])
    tenth = int(text[13])
    return datetime(year, 1, 1, tzinfo=timezone.utc) + timedelta(
        days=doy - 1, hours=hour, minutes=minute, seconds=second,
        milliseconds=tenth * 100,
    )


def rocker_prefix_key(event_dt: datetime) -> tuple[str, str, str]:
    bucket = "noaa-goes19" if event_dt >= GOES19_DATE else "noaa-goes16"
    doy = event_dt.timetuple().tm_yday
    prefix = f"GLM-L2-LCFA/{event_dt:%Y}/{doy:03d}/{event_dt:%H}/"
    return bucket, prefix, f"G19" if bucket == "noaa-goes19" else "G16"


def list_goes_files(bucket: str, prefix: str) -> list[tuple[str, datetime, datetime]]:
    url = f"https://{bucket}.s3.amazonaws.com/?list-type=2&prefix={prefix}&max-keys=1000"
    body = http_bytes(url, timeout=45).decode("utf-8", "replace")
    keys = re.findall(r"<Key>(.*?)</Key>", body)
    out = []
    for key in keys:
        m = KEY_RE.search(key)
        if not m:
            continue
        try:
            start = parse_goes_stamp(m.group(1))
            end = parse_goes_stamp(m.group(2))
        except ValueError:
            continue
        out.append((key, start, end))
    return sorted(out, key=lambda item: item[1])


def fetch_event(event: dict, out_dir: Path, window_sec: int, listing_cache: dict, lock,
                time_source: str = "event", gfs_raw_dir: Path | None = None) -> dict:
    event_id = event["event_id"]
    event_dt = datetime.fromisoformat(event["event_time_utc"].replace("Z", "+00:00"))
    if time_source == "cycle":
        if gfs_raw_dir is None:
            raise ValueError("--gfs-raw-dir is required for --time-source cycle")
        gfs_manifest = gfs_raw_dir / event_id / "manifest.json"
        if not gfs_manifest.exists():
            raise FileNotFoundError(f"missing GFS env manifest: {gfs_manifest}")
        import json as _json
        gm = _json.loads(gfs_manifest.read_text(encoding="utf-8"))
        if gm.get("status") != "ok" or not gm.get("cycle_utc"):
            raise ValueError(f"GFS env manifest not usable for {event_id}")
        event_dt = datetime.fromisoformat(gm["cycle_utc"].replace("Z", "+00:00"))
    bucket, prefix, sat = rocker_prefix_key(event_dt)
    cache_key = (bucket, prefix)
    try:
        with lock:
            cached = listing_cache.get(cache_key)
        if cached is None:
            listed = list_goes_files(bucket, prefix)
            with lock:
                listing_cache[cache_key] = listed
            cached = listed
        window_start = event_dt - timedelta(seconds=window_sec)
        window_end = event_dt + timedelta(seconds=window_sec)
        selected = [
            item for item in cached
            if item[1] <= window_end and item[2] >= window_start
        ]
        event_dir = out_dir / event_id
        event_dir.mkdir(parents=True, exist_ok=True)
        manifest = {
            "schema": SCHEMA,
            "generated_utc": utc_now(),
            "event_id": event_id,
            "event_time_utc": event["event_time_utc"],
            "reference_time_utc": event_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "time_source": time_source,
            "station_id": event["station_id"],
            "lat": event["lat"],
            "lon": event["lon"],
            "satellite": sat,
            "bucket": bucket,
            "window_sec": window_sec,
            "files": [],
        }
        for key, start, end in selected:
            dest = event_dir / Path(key).name
            data = http_bytes(f"https://{bucket}.s3.amazonaws.com/{key}", timeout=60)
            dest.write_bytes(data)
            manifest["files"].append({
                "key": key,
                "path": dest.name,
                "start_utc": start.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z",
                "end_utc": end.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z",
                "bytes": len(data),
                "sha256": sha256_file(dest),
            })
        manifest["status"] = "ok" if manifest["files"] else "no_files"
        (event_dir / "manifest.json").write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        return manifest
    except Exception as exc:
        event_dir = out_dir / event_id
        event_dir.mkdir(parents=True, exist_ok=True)
        manifest = {
            "schema": SCHEMA, "generated_utc": utc_now(), "event_id": event_id,
            "event_time_utc": event["event_time_utc"],
            "reference_time_utc": event_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "time_source": time_source, "satellite": sat,
            "status": "error", "error": str(exc), "files": [],
        }
        (event_dir / "manifest.json").write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        return manifest


def load_events(catalog: Path) -> list[dict]:
    with catalog.open("r", encoding="utf-8-sig", newline="") as fh:
        rows = list(csv.DictReader(fh))
    out: dict[str, dict] = {}
    for r in rows:
        if (r.get("status") or "").strip().lower() != "verified":
            continue
        eid = (r.get("event_id") or "").strip()
        if eid and eid not in out:
            out[eid] = {
                "event_id": eid,
                "event_time_utc": (r.get("event_time_utc") or "").strip(),
                "station_id": (r.get("station_id") or "").strip(),
                "lat": float(r.get("lat") or "nan"),
                "lon": float(r.get("lon") or "nan"),
            }
    return list(out.values())


def selftest() -> int:
    start = parse_goes_stamp("20243211800000")
    end = parse_goes_stamp("20243211800200")
    assert start == datetime(2024, 11, 16, 18, 0, tzinfo=timezone.utc), start
    assert end == datetime(2024, 11, 16, 18, 0, 20, tzinfo=timezone.utc), end
    assert rocker_prefix_key(start)[2] == "G16"
    later = datetime(2025, 11, 16, 18, 0, tzinfo=timezone.utc)
    assert rocker_prefix_key(later)[2] == "G19"
    assert rocker_prefix_key(later)[1] == "GLM-L2-LCFA/2025/320/18/"
    print("goes glm hindcast fetch selftest: OK")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--catalog", type=Path, default=ROOT / "datos/hindcast/events_w1_2021_2026.csv")
    parser.add_argument("--out-dir", type=Path, default=ROOT / "datos/hindcast/goes_glm_run/raw")
    parser.add_argument("--workers", type=int, default=24)
    parser.add_argument("--window-sec", type=int, default=40)
    parser.add_argument("--time-source", choices=["event", "cycle"], default="event")
    parser.add_argument("--gfs-raw-dir", type=Path, default=ROOT / "datos/hindcast/gfs_env/raw")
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
        print("goes glm hindcast: no verified events", file=sys.stderr)
        return 1
    args.out_dir.mkdir(parents=True, exist_ok=True)
    import threading
    listing_cache: dict = {}
    lock = threading.Lock()
    errors = 0
    done = 0
    statuses: dict[str, int] = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        futures = {
            pool.submit(fetch_event, e, args.out_dir, args.window_sec, listing_cache, lock,
                        args.time_source, args.gfs_raw_dir): e
            for e in events
        }
        for future in concurrent.futures.as_completed(futures):
            e = futures[future]
            manifest = future.result()
            status = str(manifest.get("status"))
            statuses[status] = statuses.get(status, 0) + 1
            if status != "ok":
                errors += 1
                print(f"goes glm hindcast: {e['event_id']} {status} {manifest.get('error','')}", file=sys.stderr)
            done += 1
            if done % 25 == 0 or done == len(events):
                print(f"goes glm hindcast: {done}/{len(events)} events, statuses={statuses}", flush=True)
    return 1 if errors and args.strict else 0


if __name__ == "__main__":
    raise SystemExit(main())
