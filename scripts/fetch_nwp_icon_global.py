#!/usr/bin/env python3
"""Fetch DWD ICON Global (0.125 deg, ~13 km) open-data metadata and availability
for Paraguay (-63.5,-28.5,-53.5,-19.0) from opendata.dwd.de.

Usage:
  python3 scripts/fetch_nwp_icon_global.py --selftest
  python3 scripts/fetch_nwp_icon_global.py [out_json]
"""
from __future__ import annotations

import argparse
import json
import sys
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "datos" / "archive" / "nwp" / "icon_global_latest.json"
DWD_BASE = "https://opendata.dwd.de/weather/nwp/icon/grib"
PY_BBOX = [-63.5, -28.5, -53.5, -19.0]


def latest_icon_cycle(now: datetime | None = None) -> tuple[str, str]:
    dt = (now or datetime.now(timezone.utc)) - timedelta(hours=3)
    run_hour = (dt.hour // 6) * 6
    cycle = dt.replace(hour=run_hour, minute=0, second=0, microsecond=0)
    return cycle.strftime("%Y%m%d%H"), f"{run_hour:02d}"


def probe_dwd_icon(cycle_hh: str) -> dict:
    url = f"{DWD_BASE}/{cycle_hh}/tot_prec/"
    req = urllib.request.Request(url, headers={"User-Agent": "ara-alert/0.2"})
    with urllib.request.urlopen(req, timeout=15) as resp:
        html = resp.read().decode("utf-8", errors="replace")
    has_grib = ".grib2.bz2" in html
    return {
        "status": "live" if has_grib else "pending",
        "model": "DWD ICON Global 0.125 deg",
        "resolution_deg": 0.125,
        "bbox": PY_BBOX,
        "index_url": url,
        "fetched_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch DWD ICON Global 0.125 deg status/artifact")
    parser.add_argument("out", nargs="?", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        full, hh = latest_icon_cycle(datetime(2026, 12, 16, 18, 0, tzinfo=timezone.utc))
        assert len(full) == 10 and hh in ("00", "06", "12", "18")
        print("fetch_nwp_icon_global selftest: OK")
        return 0

    full, hh = latest_icon_cycle()
    try:
        payload = probe_dwd_icon(hh)
        payload["cycle"] = full
    except Exception as exc:
        payload = {
            "status": "degraded",
            "model": "DWD ICON Global 0.125 deg",
            "resolution_deg": 0.125,
            "cycle": full,
            "error": str(exc),
            "fetched_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        }

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"ICON Global ({full}): status={payload['status']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
