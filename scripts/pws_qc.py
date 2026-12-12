#!/usr/bin/env python3
"""Validate the PWS registry and quality-control volunteer readings.

The PWS network is zero-budget: volunteers install a barometer/PWS and send
readings through ``POST /api/stations/contribute`` or a CSV drop. This script is
the gatekeeper: it rejects malformed stations and impossible readings, and flags
suspect values instead of silently feeding them into the hazard engine.

Usage:
    python3 scripts/pws_qc.py \
        --registry datos/pws/stations.csv \
        --readings datos/pws/readings.csv \
        --out datos/pws/readings_qc.csv \
        --audit-out datos/pws/qc_audit.json

    python3 scripts/pws_qc.py --selftest
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

SCHEMA = "ara-alert/pws-qc/v1"
REQUIRED_REGISTRY = ["station_id", "name", "lat", "lon", "dept_id", "status"]
REQUIRED_READING = ["station_id", "observed_at_utc", "pressure_hpa"]
OUT_COLUMNS = [
    "station_id",
    "observed_at_utc",
    "pressure_hpa",
    "wind_kmh",
    "gust_kmh",
    "rain_mm",
    "qc_status",
    "qc_reasons",
]


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_utc(value: str) -> datetime:
    text = value.strip().replace("Z", "+00:00")
    dt = datetime.fromisoformat(text)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def to_float(value):
    if value is None:
        return None
    text = str(value).strip()
    if not text:
        return None
    try:
        return float(text)
    except ValueError:
        return None


def load_registry(path: Path):
    errors, warnings = [], []
    if not path.exists():
        return {}, [{"row": 0, "error": "registry_not_found", "value": str(path)}], warnings
    with path.open(encoding="utf-8-sig", newline="") as fh:
        reader = csv.DictReader(fh)
        header = reader.fieldnames or []
        missing = [c for c in REQUIRED_REGISTRY if c not in header]
        if missing:
            return {}, [{"row": 0, "error": "missing_registry_columns", "value": ",".join(missing)}], warnings
        rows = list(reader)
    registry = {}
    for index, raw in enumerate(rows, start=2):
        row = {k: (v or "").strip() for k, v in raw.items()}
        station_id = row["station_id"]
        if not station_id:
            errors.append({"row": index, "error": "missing_station_id", "value": ""})
            continue
        if station_id in registry:
            errors.append({"row": index, "error": "duplicate_station_id", "value": station_id})
            continue
        try:
            lat = float(row["lat"])
            lon = float(row["lon"])
        except ValueError:
            errors.append({"row": index, "error": "invalid_coordinates", "value": station_id})
            continue
        if not (-90 <= lat <= 90 and -180 <= lon <= 180):
            errors.append({"row": index, "error": "coordinates_out_of_range", "value": station_id})
            continue
        if row["status"] not in {"active", "reference", "example", "inactive"}:
            errors.append({"row": index, "error": "invalid_status", "value": row["status"]})
            continue
        if row["status"] == "example":
            warnings.append({"row": index, "warning": "example_station", "value": station_id})
        registry[station_id] = {**row, "lat": lat, "lon": lon, "_row": index}
    return registry, errors, warnings


def load_readings(path: Path):
    errors = []
    if not path.exists():
        return [], [{"row": 0, "error": "readings_not_found", "value": str(path)}], []
    with path.open(encoding="utf-8-sig", newline="") as fh:
        reader = csv.DictReader(fh)
        header = reader.fieldnames or []
        missing = [c for c in REQUIRED_READING if c not in header]
        if missing:
            return [], [{"row": 0, "error": "missing_reading_columns", "value": ",".join(missing)}], header
        rows = list(reader)
    return rows, errors, header


def qc_readings(registry, readings, reference=None, max_age_min=None, now=None):
    reference = reference or {}
    qc_rows = []
    by_status = {"ok": 0, "suspect": 0, "reject": 0}
    by_reason: dict[str, int] = {}
    seen: set[tuple[str, str]] = set()
    now_dt = now or datetime.now(timezone.utc)

    for raw in readings:
        row = {k: (v or "").strip() for k, v in raw.items()}
        station_id = row.get("station_id", "")
        reasons = []
        status = "ok"
        if station_id not in registry:
            reasons.append("unknown_station")
            status = "reject"
        elif registry[station_id]["status"] == "inactive":
            reasons.append("inactive_station")
            status = "reject"
        elif registry[station_id]["status"] == "example":
            reasons.append("example_station")
            status = "suspect"

        try:
            stamp = parse_utc(row.get("observed_at_utc", ""))
        except ValueError:
            stamp = None
            reasons.append("invalid_timestamp")
            status = "reject"
        key = (station_id, row.get("observed_at_utc", ""))
        if key in seen:
            reasons.append("duplicate_reading")
            status = "reject"
        seen.add(key)

        pressure = to_float(row.get("pressure_hpa"))
        wind = to_float(row.get("wind_kmh"))
        gust = to_float(row.get("gust_kmh"))
        rain = to_float(row.get("rain_mm"))

        if pressure is None:
            reasons.append("missing_pressure")
            status = "reject"
        elif not (850 <= pressure <= 1050):
            reasons.append("pressure_out_of_range")
            status = "reject"

        if wind is not None and not (0 <= wind <= 250):
            reasons.append("wind_out_of_range")
            status = "reject"
        if gust is not None and not (0 <= gust <= 300):
            reasons.append("gust_out_of_range")
            status = "reject"
        if gust is not None and wind is not None and gust + 0.1 < wind:
            reasons.append("gust_below_wind")
            status = "suspect"
        if rain is not None and not (0 <= rain <= 200):
            reasons.append("rain_out_of_range")
            status = "reject"

        if max_age_min is not None and stamp is not None:
            age_min = abs((now_dt - stamp).total_seconds()) / 60.0
            if age_min > max_age_min:
                reasons.append("stale_reading")
                status = "suspect"

        if reference and station_id in reference and stamp is not None:
            ref = reference[station_id]
            bias = pressure - ref["pressure_hpa"] if pressure is not None else None
            if bias is not None and abs(bias) > 3.0:
                reasons.append("pressure_bias_gt_3hpa")
                status = "suspect"
        else:
            bias = None

        by_status[status] += 1
        for reason in reasons:
            by_reason[reason] = by_reason.get(reason, 0) + 1
        qc_rows.append(
            {
                "station_id": station_id,
                "observed_at_utc": row.get("observed_at_utc", ""),
                "pressure_hpa": "" if pressure is None else f"{pressure:.2f}",
                "wind_kmh": "" if wind is None else f"{wind:.1f}",
                "gust_kmh": "" if gust is None else f"{gust:.1f}",
                "rain_mm": "" if rain is None else f"{rain:.1f}",
                "qc_status": status,
                "qc_reasons": ";".join(sorted(set(reasons))),
            }
        )
    return qc_rows, by_status, by_reason


def run(registry_path, readings_path, out_path, audit_path) -> int:
    registry, reg_errors, reg_warnings = load_registry(registry_path)
    readings, read_errors, header = load_readings(readings_path)
    qc_rows, by_status, by_reason = qc_readings(registry, readings)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=OUT_COLUMNS, lineterminator="\n")
        writer.writeheader()
        for row in qc_rows:
            writer.writerow(row)

    errors = reg_errors + read_errors
    audit = {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "registry": str(registry_path),
        "registry_sha256": sha256_file(registry_path) if registry_path.exists() else None,
        "readings": str(readings_path),
        "readings_sha256": sha256_file(readings_path) if readings_path.exists() else None,
        "status": "ok" if not errors else "error",
        "n_registry": len(registry),
        "n_readings": len(qc_rows),
        "by_status": by_status,
        "by_reason": by_reason,
        "errors": errors,
        "warnings": reg_warnings,
        "output_columns": OUT_COLUMNS,
    }
    audit_path.parent.mkdir(parents=True, exist_ok=True)
    audit_path.write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(
        f"pws qc: {len(registry)} stations, {len(qc_rows)} readings "
        f"(ok {by_status['ok']}, suspect {by_status['suspect']}, reject {by_status['reject']})"
    )
    for err in errors[:10]:
        print(f"  error row {err['row']}: {err['error']} ({err['value']})", file=sys.stderr)
    return 1 if errors else 0


def selftest() -> int:
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        registry = root / "stations.csv"
        registry.write_text(
            "station_id,name,lat,lon,dept_id,status\n"
            "PWS1,Test station,-25.3,-57.5,CEN,active\n"
            "REF,Reference,-25.24,-57.52,CEN,reference\n",
            encoding="utf-8",
        )
        readings = root / "readings.csv"
        readings.write_text(
            "station_id,observed_at_utc,pressure_hpa,wind_kmh,gust_kmh,rain_mm\n"
            "PWS1,2026-12-09T00:56:00Z,1005.2,20,35,0\n"
            "PWS1,2026-12-09T00:56:00Z,1005.2,20,35,0\n"
            "PWS1,2026-12-09T01:00:00Z,1200,20,35,0\n"
            "UNKNOWN,2026-12-09T01:00:00Z,1005,10,15,0\n",
            encoding="utf-8",
        )
        reg, errors, warnings = load_registry(registry)
        assert not errors, errors
        rows, read_errors, _ = load_readings(readings)
        assert not read_errors, read_errors
        qc, by_status, by_reason = qc_readings(reg, rows)
        assert len(qc) == 4
        assert by_status["ok"] == 1, by_status
        assert by_status["reject"] >= 2, by_status
        assert "unknown_station" in by_reason
        assert "pressure_out_of_range" in by_reason
        assert "duplicate_reading" in by_reason
    print("pws qc selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate PWS registry and readings")
    parser.add_argument("--registry", type=Path, default=Path("datos/pws/stations.csv"))
    parser.add_argument("--readings", type=Path, default=Path("datos/pws/readings.csv"))
    parser.add_argument("--out", type=Path, default=Path("datos/pws/readings_qc.csv"))
    parser.add_argument("--audit-out", type=Path, default=Path("datos/pws/qc_audit.json"))
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        return selftest()
    return run(args.registry, args.readings, args.out, args.audit_out)


if __name__ == "__main__":
    raise SystemExit(main())
