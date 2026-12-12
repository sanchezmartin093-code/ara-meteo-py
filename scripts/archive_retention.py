#!/usr/bin/env python3
"""Retention planner for the Ára Alert archive.

Raw upstream data is immutable. This tool plans (and optionally applies) retention
for *derived* snapshots/surface files only. It never deletes raw source files.

Usage:
    python3 scripts/archive_retention.py                 # dry run, 365 days
    python3 scripts/archive_retention.py --days 180
    python3 scripts/archive_retention.py --delete        # explicit, backs up the index
    python3 scripts/archive_retention.py --selftest
"""

from __future__ import annotations

import argparse
import json
import shutil
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_INDEX = ROOT / "datos" / "archive" / "archive_index.jsonl"
DEFAULT_ROOT = ROOT / "datos" / "archive"
DEFAULT_SOURCES = ("clima_server", "dmh_emas", "metar")


def parse_ts(value: str) -> datetime:
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def plan(entries: list[dict], cutoff: datetime, sources: set[str]) -> list[dict]:
    out = []
    for entry in entries:
        source = str(entry.get("source", ""))
        if sources and source not in sources:
            continue
        try:
            ts = parse_ts(str(entry["timestamp_utc"]))
        except (KeyError, ValueError):
            continue
        if ts < cutoff:
            out.append(entry)
    return out


def safe_path(root: Path, rel: str) -> Path | None:
    path = (root / rel).resolve()
    try:
        path.relative_to(root.resolve())
    except ValueError:
        return None
    return path


def apply_retention(index: Path, root: Path, entries: list[dict], stale: list[dict]) -> tuple[int, int]:
    stale_paths = {str(e.get("rel_path")) for e in stale}
    backup = index.with_name(index.name + ".bak-" + datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ"))
    shutil.copy2(index, backup)

    deleted = 0
    bytes_freed = 0
    for entry in stale:
        rel = str(entry.get("rel_path", ""))
        path = safe_path(root, rel)
        if path and path.exists():
            bytes_freed += path.stat().st_size
            path.unlink()
            deleted += 1

    kept = [line for line in index.read_text(encoding="utf-8").splitlines()
            if line.strip() and json.loads(line).get("rel_path") not in stale_paths]
    index.write_text("\n".join(kept) + ("\n" if kept else ""), encoding="utf-8")
    return deleted, bytes_freed


def selftest() -> None:
    now = datetime(2026, 12, 12, 1, 0, tzinfo=timezone.utc)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "snapshots").mkdir()
        old = {"timestamp_utc": "2024-01-01T00:00:00Z", "source": "clima_server",
               "rel_path": "snapshots/old.json", "bytes": 2, "status": "ok"}
        new = {"timestamp_utc": "2026-12-01T00:00:00Z", "source": "clima_server",
               "rel_path": "snapshots/new.json", "bytes": 2, "status": "ok"}
        (root / "snapshots" / "old.json").write_text("{}")
        (root / "snapshots" / "new.json").write_text("{}")
        index = root / "archive_index.jsonl"
        index.write_text("\n".join(json.dumps(e) for e in [old, new]) + "\n")
        selected = plan([old, new], now - timedelta(days=365), {"clima_server"})
        assert [e["rel_path"] for e in selected] == ["snapshots/old.json"], selected
        deleted, freed = apply_retention(index, root, [old, new], selected)
        assert deleted == 1 and freed == 2
        assert not (root / "snapshots" / "old.json").exists()
        assert (root / "snapshots" / "new.json").exists()
        remaining = [json.loads(line) for line in index.read_text().splitlines()]
        assert [e["rel_path"] for e in remaining] == ["snapshots/new.json"], remaining
        assert list(root.glob("archive_index.jsonl.bak-*"))
    print("archive retention selftest: OK")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--index", default=str(DEFAULT_INDEX))
    parser.add_argument("--root", default=str(DEFAULT_ROOT))
    parser.add_argument("--days", type=int, default=365)
    parser.add_argument("--source", action="append", default=[])
    parser.add_argument("--all-sources", action="store_true")
    parser.add_argument("--delete", action="store_true")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        selftest()
        return 0

    index = Path(args.index)
    if not index.exists():
        print(f"archive retention: index not found ({index}); nothing to do")
        return 0
    entries = [json.loads(line) for line in index.read_text(encoding="utf-8").splitlines() if line.strip()]
    sources = set() if args.all_sources else set(args.source or DEFAULT_SOURCES)
    cutoff = datetime.now(timezone.utc) - timedelta(days=args.days)
    stale = plan(entries, cutoff, sources)
    bytes_freed = sum(int(e.get("bytes", 0)) for e in stale)
    result = {
        "cutoff_utc": cutoff.isoformat(),
        "sources": sorted(sources),
        "selected": len(stale),
        "bytes": bytes_freed,
        "paths": [e.get("rel_path") for e in stale],
        "deleted": 0,
        "applied": False,
    }
    if args.delete and stale:
        deleted, freed = apply_retention(index, Path(args.root), entries, stale)
        result.update({"deleted": deleted, "bytes_deleted": freed, "applied": True})
    if args.json:
        print(json.dumps(result, indent=2, ensure_ascii=False))
    else:
        print(f"archive retention: {len(stale)} file(s), {bytes_freed/1024/1024:.2f} MiB older than {args.days} days")
        for path in result["paths"][:50]:
            print(f"  - {path}")
        if args.delete:
            print(f"applied: {result.get('deleted', 0)} deleted; index backed up")
        else:
            print("dry run: use --delete to apply (index is backed up first)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
