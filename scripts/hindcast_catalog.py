#!/usr/bin/env python3
"""Validate the hindcast event catalog and emit station observations.

The catalog is the human-curated list of events used by the hindcast. This script
never invents truth: it rejects malformed rows, skips candidates, and writes the
observation table consumed by ``scripts/build_verification_dataset.R``.

Usage:
    python3 scripts/hindcast_catalog.py \
        --catalog datos/hindcast/events.csv \
        --out-observations datos/hindcast/observations.csv \
        --out-audit datos/hindcast/catalog_audit.json

    python3 scripts/hindcast_catalog.py --selftest

Schema: ara-alert/hindcast-catalog/v1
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

SCHEMA = "ara-alert/hindcast-catalog/v1"
REQUIRED = [
    "event_id",
    "event_time_utc",
    "station_id",
    "lat",
    "lon",
    "regime",
    "hazard",
    "observed",
    "status",
]
HAZARDS = {"wind_gust", "rain", "storm", "hail_proxy", "flash_flood", "compound"}
STATUSES = {"verified", "candidate"}
IMPACT_LEVELS = {"low", "moderate", "high", "extreme"}
CONFIDENCE = {"high", "medium", "low"}
OBS_COLUMNS = [
    "station_id",
    "observed_at_utc",
    "lat",
    "lon",
    "observed",
    "regime",
    "quality_flag",
    "impact_level",
    "event_id",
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


def load_catalog(path: Path):
    """Return (rows, errors, warnings, header). Rows include raw + parsed fields."""
    errors: list[dict] = []
    warnings: list[dict] = []
    if not path.exists():
        return [], [{"row": 0, "error": "catalog_not_found", "value": str(path)}], [], []

    with path.open("r", encoding="utf-8-sig", newline="") as fh:
        reader = csv.DictReader(fh)
        header = reader.fieldnames or []
        missing = [c for c in REQUIRED if c not in header]
        if missing:
            return [], [{"row": 0, "error": "missing_columns", "value": ",".join(missing)}], [], header
        rows = list(reader)

    seen: dict[tuple[str, str], int] = {}
    event_times: dict[str, set[datetime]] = {}
    parsed: list[dict] = []
    for index, raw in enumerate(rows, start=2):  # header is line 1
        row = {k: (v or "").strip() for k, v in raw.items()}
        if not any(row.values()):
            continue
        status = row["status"].lower()
        hazard = row["hazard"].lower()
        event_id = row["event_id"]
        station = row["station_id"]

        if not event_id:
            errors.append({"row": index, "error": "missing_event_id", "value": ""})
            continue
        if not station:
            errors.append({"row": index, "error": "missing_station_id", "value": ""})
            continue
        if status not in STATUSES:
            errors.append({"row": index, "error": "invalid_status", "value": row["status"]})
            continue
        if hazard not in HAZARDS:
            errors.append({"row": index, "error": "invalid_hazard", "value": row["hazard"]})
            continue
        if not row["regime"]:
            errors.append({"row": index, "error": "missing_regime", "value": ""})
            continue

        try:
            lat = float(row["lat"])
            lon = float(row["lon"])
        except ValueError:
            errors.append({"row": index, "error": "invalid_coordinates", "value": f'{row["lat"]},{row["lon"]}'})
            continue
        if not (-90 <= lat <= 90 and -180 <= lon <= 180):
            errors.append({"row": index, "error": "coordinates_out_of_range", "value": f"{lat},{lon}"})
            continue
        if not (-28.5 <= lat <= -19.0 and -63.5 <= lon <= -53.5):
            warnings.append(
                {
                    "row": index,
                    "warning": "outside_paraguay_bbox",
                    "value": f"{station} {lat},{lon}",
                }
            )

        try:
            event_time = parse_utc(row["event_time_utc"])
        except ValueError:
            errors.append(
                {"row": index, "error": "invalid_event_time_utc", "value": row["event_time_utc"]}
            )
            continue

        observed = row["observed"]
        if status == "verified":
            if observed not in {"0", "1"}:
                errors.append(
                    {
                        "row": index,
                        "error": "observed_must_be_0_or_1_for_verified",
                        "value": observed,
                    }
                )
                continue
        else:
            if observed not in {"", "0", "1"}:
                errors.append({"row": index, "error": "invalid_observed", "value": observed})
                continue

        impact_level = row.get("impact_level", "").lower()
        if impact_level and impact_level not in IMPACT_LEVELS:
            errors.append(
                {"row": index, "error": "invalid_impact_level", "value": impact_level}
            )
            continue

        confidence = row.get("confidence", "").lower()
        if confidence and confidence not in CONFIDENCE:
            errors.append({"row": index, "error": "invalid_confidence", "value": confidence})
            continue

        key = (station, event_time.strftime("%Y-%m-%dT%H:%M:%SZ"))
        if key in seen:
            errors.append(
                {
                    "row": index,
                    "error": "duplicate_station_time",
                    "value": f"{station} {key[1]} (first row {seen[key]})",
                }
            )
            continue
        seen[key] = index
        event_times.setdefault(event_id, set()).add(event_time)

        parsed.append(
            {
                "row": index,
                "event_id": event_id,
                "event_time_utc": event_time.strftime("%Y-%m-%dT%H:%M:%SZ"),
                "station_id": station,
                "lat": lat,
                "lon": lon,
                "regime": row["regime"],
                "hazard": hazard,
                "observed": observed,
                "impact_level": impact_level,
                "impact_summary": row.get("impact_summary", ""),
                "source": row.get("source", ""),
                "source_url": row.get("source_url", ""),
                "confidence": confidence,
                "status": status,
                "notes": row.get("notes", ""),
            }
        )

        if status == "verified" and not row.get("source"):
            warnings.append({"row": index, "warning": "verified_without_source", "value": event_id})
        if status == "verified" and not impact_level:
            warnings.append({"row": index, "warning": "verified_without_impact_level", "value": event_id})

    for event_id, times in event_times.items():
        if len(times) > 1:
            formatted = ", ".join(
                sorted(t.strftime("%Y-%m-%dT%H:%M:%SZ") for t in times)
            )
            warnings.append(
                {
                    "row": 0,
                    "warning": "multiple_times_for_event_id",
                    "value": f"{event_id}: {formatted}",
                }
            )

    return parsed, errors, warnings, header


def observations_from_rows(rows: list[dict]) -> list[dict]:
    out = []
    for row in rows:
        if row["status"] != "verified":
            continue
        out.append(
            {
                "station_id": row["station_id"],
                "observed_at_utc": row["event_time_utc"],
                "lat": f'{row["lat"]:.4f}',
                "lon": f'{row["lon"]:.4f}',
                "observed": row["observed"],
                "regime": row["regime"],
                "quality_flag": "ok",
                "impact_level": row["impact_level"],
                "event_id": row["event_id"],
            }
        )
    return out


def write_observations(rows: list[dict], path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=OBS_COLUMNS, lineterminator="\n")
        writer.writeheader()
        for row in rows:
            writer.writerow(row)


def build_audit(
    catalog: Path,
    rows: list[dict],
    errors: list[dict],
    warnings: list[dict],
    header: list[str],
    observations: list[dict],
) -> dict:
    verified = [r for r in rows if r["status"] == "verified"]
    candidates = [r for r in rows if r["status"] == "candidate"]
    return {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "catalog": str(catalog),
        "catalog_sha256": sha256_file(catalog) if catalog.exists() else None,
        "columns": header,
        "n_rows": len(rows),
        "n_verified": len(verified),
        "n_candidates": len(candidates),
        "n_observations": len(observations),
        "status": "ok" if not errors else "error",
        "errors": errors,
        "warnings": warnings,
        "events": [
            {
                "event_id": r["event_id"],
                "event_time_utc": r["event_time_utc"],
                "station_id": r["station_id"],
                "regime": r["regime"],
                "hazard": r["hazard"],
                "observed": r["observed"],
                "impact_level": r["impact_level"],
                "status": r["status"],
            }
            for r in rows
        ],
    }


def run(catalog: Path, out_observations: Path, out_audit: Path) -> int:
    rows, errors, warnings, header = load_catalog(catalog)
    observations = observations_from_rows(rows)
    write_observations(observations, out_observations)
    audit = build_audit(catalog, rows, errors, warnings, header, observations)
    out_audit.parent.mkdir(parents=True, exist_ok=True)
    out_audit.write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    print(
        f"hindcast catalog: {audit['n_verified']} verified, "
        f"{audit['n_candidates']} candidates, {audit['n_observations']} observations, "
        f"{len(errors)} errors, {len(warnings)} warnings"
    )
    for err in errors[:10]:
        print(f"  error row {err['row']}: {err['error']} ({err['value']})", file=sys.stderr)
    if errors:
        return 1
    return 0


def selftest() -> int:
    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        catalog = tmp_path / "events.csv"
        catalog.write_text(
            "event_id,event_time_utc,station_id,lat,lon,regime,hazard,observed,impact_level,status,source\n"
            "e1,2026-12-09T00:56:00Z,SGAS,-25.24,-57.519,wake_low,wind_gust,1,extreme,verified,case\n"
            "e1,2026-12-09T00:56:00Z,SGES,-25.455,-54.843,wake_low,wind_gust,0,low,verified,case\n"
            "e2,2026-12-09T01:56:00Z,SGES,-25.455,-54.843,wake_low,wind_gust,,moderate,candidate,case\n",
            encoding="utf-8",
        )
        rows, errors, warnings, header = load_catalog(catalog)
        assert not errors, errors
        assert len(rows) == 3
        assert len(observations_from_rows(rows)) == 2
        assert warnings == []

        dup = tmp_path / "dup.csv"
        dup.write_text(
            "event_id,event_time_utc,station_id,lat,lon,regime,hazard,observed,status\n"
            "e1,2026-12-09T00:56:00Z,SGAS,-25.24,-57.519,wake_low,wind_gust,1,verified\n"
            "e2,2026-12-09T00:56:00Z,SGAS,-25.24,-57.519,wake_low,wind_gust,0,verified\n",
            encoding="utf-8",
        )
        _, errors, _, _ = load_catalog(dup)
        assert any(e["error"] == "duplicate_station_time" for e in errors), errors

        bad = tmp_path / "bad.csv"
        bad.write_text(
            "event_id,event_time_utc,station_id,lat,lon,regime,hazard,observed,status\n"
            "e1,not-a-date,SGAS,-25.24,-57.519,wake_low,wind_gust,1,verified\n",
            encoding="utf-8",
        )
        _, errors, _, _ = load_catalog(bad)
        assert any(e["error"] == "invalid_event_time_utc" for e in errors), errors

    print("hindcast catalog selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate hindcast catalog and emit observations")
    parser.add_argument("--catalog", type=Path, default=Path("datos/hindcast/events.csv"))
    parser.add_argument(
        "--out-observations", type=Path, default=Path("datos/hindcast/observations.csv")
    )
    parser.add_argument("--out-audit", type=Path, default=Path("datos/hindcast/catalog_audit.json"))
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        return selftest()
    return run(args.catalog, args.out_observations, args.out_audit)


if __name__ == "__main__":
    raise SystemExit(main())
