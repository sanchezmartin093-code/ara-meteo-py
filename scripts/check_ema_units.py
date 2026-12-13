#!/usr/bin/env python3
"""Reproducible diagnostic for the DMH EMA `precipitacion` unit.

The live EMA JSON reports `precipitacion.valor` with `unidad_medida`. The rain
archive treats it as a 10-minute accumulation in mm. This script checks that
assumption without changing any data:

  * unit counts;
  * maximum and p95 per poll;
  * how many values exceed 20 mm (a daily total or a rate would show up here);
  * observation age.

It is a diagnostic, not a calibration. A direct gauge comparison is still
required before calling the unit validated.

Usage:
  python3 scripts/check_ema_units.py --selftest
  python3 scripts/check_ema_units.py --fetch
  python3 scripts/check_ema_units.py --fetch --out /tmp/ema_units.json

Exit codes:
  0  diagnostic written
  2  bad command line
  1  unexpected error
"""

from __future__ import annotations

import argparse
import json
import statistics
import sys
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_URL = "https://www.meteorologia.gov.py/emas/data.json"
DEFAULT_OUT = "datos/outputs/ema_units_report.json"


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(add_help=True)
    p.add_argument("--selftest", action="store_true")
    p.add_argument("--fetch", action="store_true")
    p.add_argument("--url", default=DEFAULT_URL)
    p.add_argument("--out", default=DEFAULT_OUT)
    args = p.parse_args(argv)
    if args.selftest and args.fetch:
        p.error("--selftest cannot be combined with --fetch")
    if not args.selftest and not args.fetch:
        p.error("use --selftest or --fetch")
    return args


def parse_iso(value: str | None) -> datetime | None:
    if not value:
        return None
    try:
        return datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None


def summarize(payload: dict, now: datetime | None = None) -> dict:
    stations = payload.get("estaciones") or {}
    units: dict[str, int] = {}
    values: list[float] = []
    oldest: datetime | None = None
    newest: datetime | None = None
    for item in stations.values():
        obs = item.get("ultima_observacion") or {}
        precip = obs.get("precipitacion") or {}
        raw = precip.get("valor")
        unit = precip.get("unidad_medida")
        if raw is None:
            continue
        try:
            value = float(raw)
        except (TypeError, ValueError):
            continue
        if unit not in units:
            units[unit] = 0
        units[unit] += 1
        values.append(value)
        ts = parse_iso((obs.get("fecha") or {}).get("utc"))
        if ts is not None:
            if oldest is None or ts < oldest:
                oldest = ts
            if newest is None or ts > newest:
                newest = ts

    now = now or datetime.now(timezone.utc)
    values_sorted = sorted(values)
    p95 = (
        values_sorted[min(len(values_sorted) - 1, int(0.95 * (len(values_sorted) - 1)))]
        if values_sorted
        else None
    )
    max_value = max(values) if values else None
    old_count = (
        sum(1 for v in values if v > 20.0) if values else 0
    )
    age_hours = None
    if newest is not None:
        age_hours = round((now - newest).total_seconds() / 3600.0, 1)

    unit_set = set(units)
    if not values:
        assessment = "no_precip_values"
    elif unit_set == {"mm"} and max_value is not None and max_value <= 20.0:
        assessment = "consistent_with_10min_accumulation"
    elif any("h" in (u or "").lower() for u in unit_set):
        assessment = "rate_unit_detected"
    else:
        assessment = "needs_review"

    return {
        "schema": "ara-alert/ema-units/v1",
        "generated_utc": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "n_stations": len(stations),
        "n_with_precip": len(values),
        "units": units,
        "max_mm": max_value,
        "p95_mm": p95,
        "values_gt_20mm": old_count,
        "oldest_utc": oldest.isoformat() if oldest else None,
        "newest_utc": newest.isoformat() if newest else None,
        "newest_age_hours": age_hours,
        "assessment": assessment,
        "caveat": (
            "A 10-minute accumulation and a rate can look similar in a single "
            "poll. This diagnostic supports the archive assumption; it does not "
            "replace a direct gauge comparison."
        ),
    }


def fetch(url: str) -> dict:
    req = urllib.request.Request(url, headers={"User-Agent": "ara-alert-ema-units/1.0"})
    with urllib.request.urlopen(req, timeout=30) as response:
        return json.loads(response.read().decode("utf-8"))


def write_json(payload: dict, path: str) -> None:
    out = Path(path)
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_suffix(out.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    tmp.replace(out)


def selftest() -> int:
    mock = {
        "estaciones": {
            "A": {
                "ultima_observacion": {
                    "fecha": {"utc": "2026-12-12T10:00:00+0000"},
                    "precipitacion": {"valor": 0, "unidad_medida": "mm"},
                }
            },
            "B": {
                "ultima_observacion": {
                    "fecha": {"utc": "2026-12-12T09:50:00+0000"},
                    "precipitacion": {"valor": 2.2, "unidad_medida": "mm"},
                }
            },
            "C": {
                "ultima_observacion": {
                    "fecha": {"utc": "2026-12-12T09:40:00+0000"},
                    "precipitacion": {"valor": 1.1, "unidad_medida": "mm"},
                }
            },
            "D": {"ultima_observacion": {}},
        }
    }
    summary = summarize(mock, datetime(2026, 12, 12, 12, 0, tzinfo=timezone.utc))
    assert summary["n_stations"] == 4
    assert summary["n_with_precip"] == 3
    assert summary["units"] == {"mm": 3}
    assert summary["max_mm"] == 2.2
    assert summary["values_gt_20mm"] == 0
    assert summary["assessment"] == "consistent_with_10min_accumulation"
    assert summary["newest_age_hours"] == 2.0

    rate = {
        "estaciones": {
            "A": {
                "ultima_observacion": {
                    "fecha": {"utc": "2026-12-12T10:00:00+0000"},
                    "precipitacion": {"valor": 3.0, "unidad_medida": "mm/h"},
                }
            }
        }
    }
    assert summarize(rate)["assessment"] == "rate_unit_detected"
    print("check_ema_units selftest: OK")
    return 0


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.selftest:
        return selftest()
    payload = fetch(args.url)
    report = summarize(payload)
    report["url"] = args.url
    write_json(report, args.out)
    print(
        f"EMA units: {report['assessment']} | n={report['n_with_precip']} "
        f"units={report['units']} max={report['max_mm']} mm "
        f"gt20={report['values_gt_20mm']} age={report['newest_age_hours']} h"
    )
    print(f"report: {args.out}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001 - CLI boundary
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
