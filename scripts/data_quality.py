#!/usr/bin/env python3
"""Data-quality gate for the Ara Alert archive index.

Checks schema, timestamps, duplicates, status, file integrity, freshness and gaps.
Exits non-zero on critical findings.

Usage:
    python3 scripts/data_quality.py
    python3 scripts/data_quality.py --strict --json
    python3 scripts/data_quality.py --selftest
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_INDEX = ROOT / "datos" / "archive" / "archive_index.jsonl"
DEFAULT_ROOT = ROOT / "datos" / "archive"
REQUIRED = ("timestamp_utc", "epoch_sec", "source", "rel_path", "bytes", "status")


def parse_ts(value: str) -> datetime:
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def audit(entries: list[dict], root: Path, now: datetime, max_age_hours: float,
          check_files: bool = True) -> dict:
    findings: list[dict] = []
    seen_paths: set[str] = set()
    source_rows: dict[str, list[dict]] = {}
    legacy_without_hash = 0

    def add(level: str, check: str, detail: str) -> None:
        findings.append({"level": level, "check": check, "detail": detail})

    for i, row in enumerate(entries, start=1):
        missing = [k for k in REQUIRED if k not in row]
        if missing:
            add("critical", "missing_keys", f"row {i}: missing {missing}")
            continue
        source = str(row["source"])
        source_rows.setdefault(source, []).append(row)

        if not isinstance(row["bytes"], int) or row["bytes"] < 0:
            add("critical", "bytes", f"{row['rel_path']}: invalid bytes {row['bytes']!r}")
        elif row["bytes"] == 0 and row["status"] == "ok":
            add("warning", "empty_file", f"{row['rel_path']}: 0 bytes with status ok")

        status = str(row["status"]).lower()
        if status in {"error", "failed", "corrupt"}:
            add("critical", "status", f"{row['rel_path']}: status={row['status']!r}")
        elif status in {"degraded", "stale"}:
            add("warning", "status", f"{row['rel_path']}: status={row['status']!r}")
        elif status not in {"ok", "shadow_saved", "archived"}:
            add("warning", "unknown_status", f"{row['rel_path']}: status={row['status']!r}")

        if row["rel_path"] in seen_paths:
            add("critical", "duplicate", f"duplicate rel_path {row['rel_path']}")
        seen_paths.add(str(row["rel_path"]))

        try:
            ts = parse_ts(str(row["timestamp_utc"]))
        except ValueError:
            add("critical", "timestamp", f"{row['rel_path']}: invalid timestamp {row['timestamp_utc']!r}")
            continue
        if abs(int(ts.timestamp()) - int(row["epoch_sec"])) > 1:
            add("warning", "epoch_mismatch", f"{row['rel_path']}: epoch_sec differs from timestamp")

        if check_files:
            path = root / str(row["rel_path"])
            if not path.exists():
                add("critical", "missing_file", f"{row['rel_path']}: file not found")
            else:
                if path.stat().st_size != row["bytes"]:
                    add("warning", "size_mismatch", f"{row['rel_path']}: size {path.stat().st_size} != {row['bytes']}")
                expected = row.get("sha256")
                if expected:
                    digest = hashlib.sha256(path.read_bytes()).hexdigest()
                    if digest != expected:
                        add("critical", "hash_mismatch", f"{row['rel_path']}: sha256 mismatch")
                else:
                    legacy_without_hash += 1

    out_of_order = 0
    last_ts = None
    for row in entries:
        if not all(k in row for k in ("timestamp_utc", "source")):
            continue
        try:
            ts = parse_ts(str(row["timestamp_utc"]))
        except ValueError:
            continue
        if last_ts and ts < last_ts:
            out_of_order += 1
        last_ts = ts
    if out_of_order:
        add("warning", "out_of_order", f"{out_of_order} row(s) out of chronological order")

    sources: dict[str, dict] = {}
    for source, rows in sorted(source_rows.items()):
        timestamps = []
        for row in rows:
            try:
                timestamps.append(parse_ts(str(row["timestamp_utc"])))
            except ValueError:
                pass
        timestamps.sort()
        if not timestamps:
            continue
        gaps = [(b - a).total_seconds() / 60 for a, b in zip(timestamps, timestamps[1:])]
        age_h = (now - timestamps[-1]).total_seconds() / 3600
        sources[source] = {
            "rows": len(rows),
            "first": timestamps[0].isoformat(),
            "last": timestamps[-1].isoformat(),
            "age_hours": round(age_h, 2),
            "max_gap_minutes": round(max(gaps), 1) if gaps else None,
        }
        if age_h > max_age_hours:
            add("warning", "stale_source", f"{source}: last entry {age_h:.1f} h old (> {max_age_hours} h)")

    if not entries:
        add("warning", "empty_archive", "index has no entries")

    critical = sum(1 for f in findings if f["level"] == "critical")
    warnings = sum(1 for f in findings if f["level"] == "warning")
    return {
        "rows": len(entries),
        "sources": sources,
        "critical": critical,
        "warnings": warnings,
        "legacy_without_hash": legacy_without_hash,
        "findings": findings,
        "ok": critical == 0,
    }


def selftest() -> None:
    now = datetime(2026, 12, 12, 1, 0, tzinfo=timezone.utc)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "snapshots").mkdir()
        (root / "snapshots").mkdir(exist_ok=True)
        (root / "snapshots" / "a.json").write_text("{}")
        (root / "old_source").mkdir()
        (root / "old_source" / "old.json").write_text("{}")
        digest = hashlib.sha256(b"{}").hexdigest()
        base = {"timestamp_utc": "2026-12-12T00:30:00Z", "epoch_sec": 1797035400,
                "source": "snapshots", "rel_path": "snapshots/a.json", "bytes": 2, "status": "ok",
                "sha256": digest}
        entries = [
            base,
            {**base},  # duplicate
            {**base, "rel_path": "snapshots/missing.json", "status": "error"},
            {**base, "source": "old_source", "rel_path": "old_source/old.json", "timestamp_utc": "2026-12-01T00:00:00Z"},
        ]
        result = audit(entries, root, now, 6, check_files=True)
        checks = {f["check"] for f in result["findings"]}
        assert "duplicate" in checks, checks
        assert "status" in checks, checks
        assert "missing_file" in checks, checks
        assert "stale_source" in checks, checks
        assert result["critical"] >= 3
        # Tamper with a hashed file and confirm the integrity check fires.
        (root / "snapshots" / "a.json").write_text("x")
        tampered = audit([base], root, now, 6, check_files=True)
        assert "hash_mismatch" in {f["check"] for f in tampered["findings"]}, tampered
    print("data quality selftest: OK")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--index", default=str(DEFAULT_INDEX))
    parser.add_argument("--root", default=str(DEFAULT_ROOT))
    parser.add_argument("--max-age-hours", type=float, default=24.0)
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        selftest()
        return 0

    index = Path(args.index)
    if not index.exists():
        print(f"data quality: index not found ({index}); archive not present, skipping")
        return 0

    entries = []
    for i, line in enumerate(index.read_text(encoding="utf-8").splitlines(), start=1):
        if not line.strip():
            continue
        try:
            entries.append(json.loads(line))
        except json.JSONDecodeError as exc:
            entries.append({"__invalid__": True})
            print(f"data quality: invalid JSON at line {i}: {exc}", file=sys.stderr)

    result = audit(entries, Path(args.root), datetime.now(timezone.utc), args.max_age_hours)
    if args.json:
        print(json.dumps(result, indent=2, ensure_ascii=False))
    else:
        print(f"data quality: {result['rows']} rows, {result['critical']} critical, {result['warnings']} warnings, {result['legacy_without_hash']} legacy without hash")
        for source, data in result["sources"].items():
            print(f"  {source}: {data['rows']} rows · last {data['last']} · age {data['age_hours']} h · max gap {data['max_gap_minutes']} min")
        for finding in result["findings"][:50]:
            print(f"  {finding['level'].upper():8} {finding['check']}: {finding['detail']}")
    if result["critical"] or (args.strict and result["warnings"]):
        return 1
    print("data quality: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
