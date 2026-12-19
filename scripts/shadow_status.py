#!/usr/bin/env python3
"""Shadow-season coverage audit.

Scans `datos/archive/snapshots/mvp_*.json(.gz)` and reports:
  * number of archived forecast snapshots;
  * first/last issue time and span;
  * expected 10-min slots vs actual coverage;
  * demo/fallback fraction;
  * live NWP modes;
  * gaps longer than 30 min.

The strict mode is intended for the end-of-season gate, not for CI while the
season is still running.

Usage:
  python3 scripts/shadow_status.py --selftest
  python3 scripts/shadow_status.py
  python3 scripts/shadow_status.py --strict --min-days 30 --out datos/outputs/shadow_status.json

Exit codes:
  0  report written (or selftest OK)
  1  strict gate failed
  2  bad command line
"""

from __future__ import annotations

import argparse
import gzip
import json
import re
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

DEFAULT_DIR = "datos/archive/snapshots"
DEFAULT_OUT = "datos/outputs/shadow_status.json"
CADENCE_MIN = 10


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser()
    p.add_argument("--selftest", action="store_true")
    p.add_argument("--dir", default=DEFAULT_DIR)
    p.add_argument("--out", default=DEFAULT_OUT)
    p.add_argument("--strict", action="store_true")
    p.add_argument("--min-days", type=float, default=30.0)
    p.add_argument("--min-coverage", type=float, default=0.90)
    p.add_argument("--max-demo-fraction", type=float, default=0.10)
    return p.parse_args(argv)


def parse_ts(value: str | None) -> datetime | None:
    if not value:
        return None
    try:
        return datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None


FILENAME_TS = re.compile(r"mvp_(\d{8})_(\d{6})Z")


def issue_time_from_name(path: Path) -> datetime | None:
    """Snapshot issue time from the archive filename (mvp_YYYYMMDD_HHMMSSZ).

    The server writes `meta.generated_utc` as the NWP cycle, which can be hours
    older than the snapshot issue time. Coverage and gaps must use the issue
    time, otherwise live snapshots look frozen at the model cycle.
    """
    match = FILENAME_TS.search(path.name)
    if not match:
        return None
    try:
        return datetime.strptime(match.group(1) + match.group(2), "%Y%m%d%H%M%S").replace(
            tzinfo=timezone.utc
        )
    except ValueError:
        return None


def read_snapshot_header(path: Path) -> dict | None:
    """Read only the first bytes needed for shadow-status metadata.

    Snapshots contain 27k-cell grids per forecast hour; decompressing every
    full file every 10 minutes was taking minutes on the production VPS. The
    summary only needs `meta.data_mode`, `meta.nwp_source`, `generated_utc`
    and whether `py_frames` is present, all serialized near the start.
    """
    try:
        if path.suffix == ".gz" or path.name.endswith(".json.gz"):
            with gzip.open(path, "rt", encoding="utf-8", errors="ignore") as handle:
                head = handle.read(16384)
        else:
            with path.open("r", encoding="utf-8", errors="ignore") as handle:
                head = handle.read(16384)
    except (OSError, EOFError):
        return None
    mode_m = re.search(r'"data_mode"\s*:\s*"([^"]*)"', head)
    gen_m = re.search(r'"generated_utc"\s*:\s*"([^"]*)"', head)
    if not mode_m or not gen_m:
        return None
    src_m = re.search(r'"nwp_source"\s*:\s*"((?:[^"\\]|\\.)*)"', head)
    return {
        "meta": {
            "data_mode": mode_m.group(1),
            "generated_utc": gen_m.group(1),
            "nwp_source": src_m.group(1) if src_m else "",
        },
        "has_py_frames": bool(re.search(r'"py_frames"\s*:\s*\{', head)),
    }


def summarize(files: list[Path], now: datetime | None = None) -> dict:
    now = now or datetime.now(timezone.utc)
    rows = []
    unreadable = 0
    for path in files:
        data = read_snapshot_header(path)
        if not data or not isinstance(data.get("meta"), dict):
            unreadable += 1
            continue
        meta = data["meta"]
        ts = issue_time_from_name(path) or parse_ts(meta.get("generated_utc"))
        if ts is None:
            unreadable += 1
            continue
        rows.append(
            {
                "file": path.name,
                "generated_utc": ts,
                "data_mode": str(meta.get("data_mode", "unknown")),
                "nwp_source": str(meta.get("nwp_source", "")),
                "has_py_frames": bool(data.get("has_py_frames")),
            }
        )
    rows.sort(key=lambda r: r["generated_utc"])
    if not rows:
        return {
            "schema": "ara-alert/shadow-status/v1",
            "generated_utc": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "status": "empty",
            "n_snapshots": 0,
            "n_unreadable": unreadable,
            "coverage": 0.0,
            "demo_fraction": None,
            "non_live_fraction": None,
            "gaps": [],
        }

    first = rows[0]["generated_utc"]
    last = rows[-1]["generated_utc"]
    span_min = max(0.0, (last - first).total_seconds() / 60.0)
    expected = int(span_min // CADENCE_MIN) + 1 if span_min >= 0 else 1
    coverage = min(1.0, len(rows) / expected) if expected else 0.0
    demo = sum(1 for r in rows if r["data_mode"].startswith("demo"))
    live = sum(1 for r in rows if r["data_mode"].startswith("live_"))
    demo_fraction = demo / len(rows)
    non_live_fraction = (len(rows) - live) / len(rows)
    modes: dict[str, int] = {}
    for r in rows:
        modes[r["data_mode"]] = modes.get(r["data_mode"], 0) + 1

    gaps = []
    for prev, cur in zip(rows, rows[1:]):
        delta = (cur["generated_utc"] - prev["generated_utc"]).total_seconds() / 60.0
        if delta > 30.0:
            gaps.append(
                {
                    "from_utc": prev["generated_utc"].isoformat(),
                    "to_utc": cur["generated_utc"].isoformat(),
                    "minutes": round(delta, 1),
                }
            )

    # Recent 24 h ending at the latest snapshot: separates current recorder
    # health from historical gaps early in the season.
    recent_end = last
    recent_start_limit = recent_end - timedelta(hours=24)
    recent_rows = [r for r in rows if r["generated_utc"] >= recent_start_limit]
    recent_payload: dict = {"n_snapshots": 0, "coverage": 0.0}
    if recent_rows:
        r_first = recent_rows[0]["generated_utc"]
        r_span_min = max(0.0, (recent_end - r_first).total_seconds() / 60.0)
        r_expected = int(r_span_min // CADENCE_MIN) + 1 if r_span_min >= 0 else 1
        r_demo = sum(1 for r in recent_rows if r["data_mode"].startswith("demo"))
        r_live = sum(1 for r in recent_rows if r["data_mode"].startswith("live_"))
        r_modes: dict[str, int] = {}
        for r in recent_rows:
            r_modes[r["data_mode"]] = r_modes.get(r["data_mode"], 0) + 1
        recent_payload = {
            "n_snapshots": len(recent_rows),
            "first_utc": r_first.isoformat(),
            "last_utc": recent_end.isoformat(),
            "span_hours": round(r_span_min / 60.0, 2),
            "coverage": round(min(1.0, len(recent_rows) / r_expected), 4) if r_expected else 0.0,
            "demo_fraction": round(r_demo / len(recent_rows), 4),
            "non_live_fraction": round((len(recent_rows) - r_live) / len(recent_rows), 4),
            "modes": r_modes,
        }

    return {
        "schema": "ara-alert/shadow-status/v1",
        "generated_utc": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "snapshots_dir": str(files[0].parent) if files else None,
        "status": "ok" if len(rows) > 0 else "empty",
        "n_snapshots": len(rows),
        "n_unreadable": unreadable,
        "first_utc": first.isoformat(),
        "last_utc": last.isoformat(),
        "span_days": round(span_min / 1440.0, 2),
        "expected_slots": expected,
        "coverage": round(coverage, 4),
        "demo_fraction": round(demo_fraction, 4),
        "non_live_fraction": round(non_live_fraction, 4),
        "modes": modes,
        "missing_py_frames": sum(1 for r in rows if not r["has_py_frames"]),
        "gaps": gaps,
        "recent_24h": recent_payload,
        "cadence_min": CADENCE_MIN,
    }


def write_json(payload: dict, path: str) -> None:
    out = Path(path)
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_suffix(out.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    tmp.replace(out)


def selftest() -> int:
    with tempfile.TemporaryDirectory() as td:
        root = Path(td)
        base = datetime(2026, 12, 12, 0, 0, tzinfo=timezone.utc)
        for i in range(6):
            # `generated_utc` is the NWP cycle (constant here); the issue time
            # lives in the filename and must drive coverage.
            meta = {
                "generated_utc": base.strftime("%Y-%m-%dT%H:%M:%SZ"),
                "data_mode": "live_gfs_gefs" if i < 5 else "demo_fallback",
                "nwp_source": "test",
            }
            payload = {"meta": meta, "py_frames": {"0": {"rain": [0]}}}
            issue = base + timedelta(minutes=10 * i)
            name = f"mvp_{issue.strftime('%Y%m%d_%H%M%S')}Z.json.gz"
            with gzip.open(root / name, "wt", encoding="utf-8") as fh:
                json.dump(payload, fh)
        files = sorted(root.glob("mvp_*.json.gz"))
        report = summarize(files, base + timedelta(hours=1))
        assert report["n_snapshots"] == 6
        assert report["coverage"] == 1.0
        assert report["demo_fraction"] == round(1 / 6, 4)
        assert report["non_live_fraction"] == round(1 / 6, 4)
        assert report["span_days"] == 0.03 or report["span_days"] == 0.04
        assert report["recent_24h"]["n_snapshots"] == 6, report["recent_24h"]
        assert report["recent_24h"]["coverage"] == 1.0, report["recent_24h"]
        # Add a 60-min gap.
        meta = {
            "generated_utc": base.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "data_mode": "live_gfs_gefs",
            "nwp_source": "test",
        }
        gap_issue = base + timedelta(minutes=110)
        gap_name = f"mvp_{gap_issue.strftime('%Y%m%d_%H%M%S')}Z.json.gz"
        with gzip.open(root / gap_name, "wt", encoding="utf-8") as fh:
            json.dump({"meta": meta, "py_frames": {"0": {}}}, fh)
        report = summarize(sorted(root.glob("mvp_*.json.gz")), base + timedelta(hours=2))
        assert len(report["gaps"]) == 1
        assert report["gaps"][0]["minutes"] == 60.0
    print("shadow_status selftest: OK")
    return 0


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.selftest:
        return selftest()
    root = Path(args.dir)
    files = sorted(root.glob("mvp_*.json*")) if root.exists() else []
    report = summarize(files)
    write_json(report, args.out)
    print(
        f"shadow: {report['n_snapshots']} snapshots | coverage {report['coverage']:.1%} "
        f"| demo {report['demo_fraction']} | non-live {report.get('non_live_fraction')} "
        f"| span {report.get('span_days', 0)} d "
        f"| gaps>30m {len(report['gaps'])}"
    )
    print(f"report: {args.out}")
    if args.strict:
        failures = []
        if report["n_snapshots"] == 0:
            failures.append("no snapshots")
        if report.get("span_days", 0) < args.min_days:
            failures.append(f"span {report.get('span_days', 0)} d < {args.min_days} d")
        if report.get("coverage", 0) < args.min_coverage:
            failures.append(f"coverage {report.get('coverage', 0):.1%} < {args.min_coverage:.0%}")
        if report.get("demo_fraction") is None or report["demo_fraction"] > args.max_demo_fraction:
            failures.append(f"demo fraction {report.get('demo_fraction')} > {args.max_demo_fraction}")
        if (
            report.get("non_live_fraction") is None
            or report["non_live_fraction"] > args.max_demo_fraction
        ):
            failures.append(
                f"non-live fraction {report.get('non_live_fraction')} > {args.max_demo_fraction}"
            )
        if failures:
            print("shadow gate FAILED: " + "; ".join(failures), file=sys.stderr)
            return 1
        print("shadow gate: OK")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001 - CLI boundary
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
