#!/usr/bin/env python3
"""Validate impact labels and optionally apply them to the hindcast catalog.

Impacts are curated separately from station truth. This script enforces a stable
schema, checks that each impact points to a catalog event, and can promote the
maximum impact level into ``events.csv`` without inventing missing quantities.

Usage:
    python3 scripts/hindcast_impacts.py \
        --impacts datos/hindcast/impacts.csv \
        --events datos/hindcast/events.csv \
        --out-audit datos/hindcast/impacts_audit.json \
        --apply

    python3 scripts/hindcast_impacts.py --selftest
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

SCHEMA = "ara-alert/hindcast-impacts/v1"
REQUIRED = [
    "impact_id",
    "event_id",
    "impact_time_utc",
    "impact_type",
    "impact_level",
    "source",
    "confidence",
]
IMPACT_TYPES = {
    "wind_gust",
    "pressure_min",
    "rainfall",
    "fatalities",
    "injuries",
    "power_outage",
    "power_feeders",
    "tree_fall",
    "roof_damage",
    "flash_flood",
    "other",
}
LEVELS = ["low", "moderate", "high", "extreme"]
CONFIDENCE = {"high", "medium", "low"}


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


def load_impacts(path: Path):
    errors: list[dict] = []
    warnings: list[dict] = []
    if not path.exists():
        return [], [{"row": 0, "error": "impacts_not_found", "value": str(path)}], [], []
    with path.open(encoding="utf-8-sig", newline="") as fh:
        reader = csv.DictReader(fh)
        header = reader.fieldnames or []
        missing = [c for c in REQUIRED if c not in header]
        if missing:
            return [], [{"row": 0, "error": "missing_columns", "value": ",".join(missing)}], [], header
        raw_rows = list(reader)

    seen: set[str] = set()
    rows: list[dict] = []
    for index, raw in enumerate(raw_rows, start=2):
        row = {k: (v or "").strip() for k, v in raw.items()}
        if not any(row.values()):
            continue
        impact_id = row["impact_id"]
        if not impact_id:
            errors.append({"row": index, "error": "missing_impact_id", "value": ""})
            continue
        if impact_id in seen:
            errors.append({"row": index, "error": "duplicate_impact_id", "value": impact_id})
            continue
        if not row["event_id"]:
            errors.append({"row": index, "error": "missing_event_id", "value": impact_id})
            continue
        try:
            parse_utc(row["impact_time_utc"])
        except ValueError:
            errors.append(
                {"row": index, "error": "invalid_impact_time_utc", "value": row["impact_time_utc"]}
            )
            continue
        if row["impact_type"] not in IMPACT_TYPES:
            errors.append(
                {"row": index, "error": "invalid_impact_type", "value": row["impact_type"]}
            )
            continue
        if row["impact_level"] not in LEVELS:
            errors.append(
                {"row": index, "error": "invalid_impact_level", "value": row["impact_level"]}
            )
            continue
        if row["confidence"] not in CONFIDENCE:
            errors.append(
                {"row": index, "error": "invalid_confidence", "value": row["confidence"]}
            )
            continue
        if not row["source"]:
            warnings.append({"row": index, "warning": "missing_source", "value": impact_id})
        row["_row"] = index
        rows.append(row)
        seen.add(impact_id)
    return rows, errors, warnings, header


def load_event_ids(path: Path) -> set[str]:
    if not path.exists():
        return set()
    with path.open(encoding="utf-8-sig", newline="") as fh:
        return {(row.get("event_id") or "").strip() for row in csv.DictReader(fh)}


def summarize(rows: list[dict]) -> dict[str, dict]:
    by_event: dict[str, dict] = {}
    for row in rows:
        event_id = row["event_id"]
        entry = by_event.setdefault(
            event_id,
            {"max_level": "low", "types": [], "n": 0, "sources": set()},
        )
        if LEVELS.index(row["impact_level"]) > LEVELS.index(entry["max_level"]):
            entry["max_level"] = row["impact_level"]
        if row["impact_type"] not in entry["types"]:
            entry["types"].append(row["impact_type"])
        entry["n"] += 1
        if row["source"]:
            entry["sources"].add(row["source"])
    for entry in by_event.values():
        entry["sources"] = sorted(entry["sources"])
    return by_event


def apply_to_events(events_path: Path, rows: list[dict], force: bool = False) -> int:
    with events_path.open(encoding="utf-8-sig", newline="") as fh:
        reader = csv.DictReader(fh)
        header = reader.fieldnames or []
        events = list(reader)
    if not header:
        return 0
    by_event = summarize(rows)
    updated = 0
    for event in events:
        event_id = (event.get("event_id") or "").strip()
        entry = by_event.get(event_id)
        if not entry:
            continue
        current = (event.get("impact_level") or "").strip().lower()
        candidate = entry["max_level"]
        if force or not current or LEVELS.index(candidate) > LEVELS.index(current):
            if event.get("impact_level") != candidate:
                event["impact_level"] = candidate
                updated += 1
        if not (event.get("impact_summary") or "").strip():
            summary = ", ".join(entry["types"][:3])
            event["impact_summary"] = f"{summary} ({candidate})"
    with events_path.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=header, lineterminator="\n")
        writer.writeheader()
        for event in events:
            writer.writerow({k: event.get(k, "") for k in header})
    return updated


def run(impacts_path: Path, events_path: Path, audit_path: Path, apply: bool, force: bool) -> int:
    rows, errors, warnings, header = load_impacts(impacts_path)
    event_ids = load_event_ids(events_path)
    for row in rows:
        if row["event_id"] not in event_ids:
            warnings.append(
                {
                    "row": row["_row"],
                    "warning": "event_id_not_in_catalog",
                    "value": row["event_id"],
                }
            )
    updated = apply_to_events(events_path, rows, force=force) if apply and not errors else 0
    audit = {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "impacts": str(impacts_path),
        "impacts_sha256": sha256_file(impacts_path) if impacts_path.exists() else None,
        "events": str(events_path),
        "columns": header,
        "status": "ok" if not errors else "error",
        "n_rows": len(rows),
        "n_events": len({r["event_id"] for r in rows}),
        "applied": bool(apply),
        "updated_events": updated,
        "errors": errors,
        "warnings": warnings,
        "by_event": summarize(rows),
    }
    audit_path.parent.mkdir(parents=True, exist_ok=True)
    audit_path.write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(
        f"hindcast impacts: {audit['n_rows']} rows, {audit['n_events']} events, "
        f"{len(errors)} errors, {len(warnings)} warnings, {updated} events updated"
    )
    for err in errors[:10]:
        print(f"  error row {err['row']}: {err['error']} ({err['value']})", file=sys.stderr)
    return 1 if errors else 0


def selftest() -> int:
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        events = root / "events.csv"
        events.write_text(
            "event_id,event_time_utc,station_id,lat,lon,regime,hazard,observed,impact_level,impact_summary,source,source_url,confidence,status,notes\n"
            "e1,2026-12-09T00:56:00Z,SGAS,-25.24,-57.519,wake_low,wind_gust,1,,,,\n",
            encoding="utf-8",
        )
        impacts = root / "impacts.csv"
        impacts.write_text(
            "impact_id,event_id,impact_time_utc,impact_type,impact_level,quantity,unit,source,source_url,confidence,notes\n"
            "i1,e1,2026-12-09T00:56:00Z,wind_gust,extreme,74.1,km/h,METAR,,high,\n"
            "i2,e1,2026-12-09T00:00:00Z,power_outage,high,700000,users,ANDE,,high,\n",
            encoding="utf-8",
        )
        rows, errors, warnings, _ = load_impacts(impacts)
        assert not errors and not warnings, (errors, warnings)
        assert len(rows) == 2
        updated = apply_to_events(events, rows)
        assert updated == 1
        text = events.read_text(encoding="utf-8")
        assert "extreme" in text, text

        bad = root / "bad.csv"
        bad.write_text(
            "impact_id,event_id,impact_time_utc,impact_type,impact_level,source,confidence\n"
            "i1,e1,not-a-date,wind_gust,extreme,x,high\n",
            encoding="utf-8",
        )
        _, errors, _, _ = load_impacts(bad)
        assert any(e["error"] == "invalid_impact_time_utc" for e in errors)
    print("hindcast impacts selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate and apply hindcast impact labels")
    parser.add_argument("--impacts", type=Path, default=Path("datos/hindcast/impacts.csv"))
    parser.add_argument("--events", type=Path, default=Path("datos/hindcast/events.csv"))
    parser.add_argument(
        "--out-audit", type=Path, default=Path("datos/hindcast/impacts_audit.json")
    )
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--force", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        return selftest()
    return run(args.impacts, args.events, args.out_audit, args.apply, args.force)


if __name__ == "__main__":
    raise SystemExit(main())
