#!/usr/bin/env python3
"""Run the zero-budget hindcast pipeline.

Steps:
    1. validate the event catalog and emit station observations;
    2. fetch free GOES/GLM/METAR/GFS metadata (optional, network);
    3. build the verification dataset from archived snapshots;
    4. run the existing verification harness when at least one row exists.

The runner never fabricates a forecast or an observation. If no archived snapshot
matches the catalog, it writes ``status=insufficient_data`` and stops before the
verification step.

Usage:
    python3 scripts/hindcast_run.py
    python3 scripts/hindcast_run.py --skip-fetch
    python3 scripts/hindcast_run.py --selftest

Schema: ara-alert/hindcast-run/v1
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "ara-alert/hindcast-run/v1"


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path: Path) -> str | None:
    if not path.exists():
        return None
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def count_csv_rows(path: Path) -> int:
    if not path.exists():
        return 0
    with path.open("r", encoding="utf-8-sig", newline="") as fh:
        return max(0, sum(1 for _ in csv.DictReader(fh)))


def run_step(cmd: list[str], cwd: Path) -> dict:
    print("+", " ".join(cmd))
    proc = subprocess.run(cmd, cwd=cwd, text=True, capture_output=True)
    if proc.stdout.strip():
        print(proc.stdout.rstrip())
    if proc.returncode != 0:
        if proc.stderr.strip():
            print(proc.stderr.rstrip(), file=sys.stderr)
        raise RuntimeError(f"command failed ({proc.returncode}): {' '.join(cmd)}")
    return {"command": cmd, "returncode": proc.returncode}


def snapshot_for_cycle(
    grib_dir: Path, cycle: str, out: Path, snapshots_dir: Path, steps: list[dict],
    snapshot_fields: str | None = None
) -> None:
    gribs = sorted(grib_dir.glob("gfs_f*_selected.grib2"))
    if not gribs:
        return
    leads = []
    for path in gribs:
        match = re.search(r"_f(\d{3})_", path.name)
        if match:
            leads.append(int(match.group(1)))
    if not leads:
        return
    snapshots_dir.mkdir(parents=True, exist_ok=True)
    cmd = [
        "Rscript",
        str(ROOT / "scripts" / "hindcast_snapshot.R"),
        "--grib-dir",
        str(grib_dir),
        "--cycle-utc",
        cycle,
        "--out",
        str(out),
        "--leads",
        ",".join(str(h) for h in sorted(set(leads))),
    ]
    if snapshot_fields:
        cmd.extend(["--fields", snapshot_fields])
    steps.append(run_step(cmd, ROOT))


def build_gfs_snapshots(
    raw_dir: Path, snapshots_dir: Path, snapshot_fields: str | None = None
) -> list[dict]:
    """Decode downloaded GFS GRIB files into mvp_*.json snapshots.

    Supports both layouts:
      * ``raw/<event>/gfs/gfs_fNNN_selected.grib2`` (single cycle);
      * ``raw/<event>/gfs/<cycle_stamp>/gfs_fNNN_selected.grib2`` (multi-cycle).
    """
    steps: list[dict] = []
    if not raw_dir.exists():
        return steps
    snapshots_dir.mkdir(parents=True, exist_ok=True)
    for event_dir in sorted(p for p in raw_dir.iterdir() if p.is_dir()):
        gfs_dir = event_dir / "gfs"
        if not gfs_dir.exists():
            continue
        manifest_path = event_dir / "manifest.json"
        cycle = None
        if manifest_path.exists():
            try:
                manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
                cycle = (manifest.get("sources", {}).get("gfs", {}) or {}).get("cycle_utc")
            except json.JSONDecodeError:
                cycle = None

        # Single-cycle layout.
        if cycle:
            snapshot_for_cycle(
                gfs_dir,
                cycle,
                snapshots_dir / f"mvp_{event_dir.name}.json",
                snapshots_dir,
                steps,
                snapshot_fields,
            )

        # Multi-cycle layout: one snapshot per cycle directory.
        for sub in sorted(p for p in gfs_dir.iterdir() if p.is_dir()):
            sub_manifest = sub / "manifest.json"
            sub_cycle = None
            if sub_manifest.exists():
                try:
                    sub_cycle = json.loads(
                        sub_manifest.read_text(encoding="utf-8")
                    ).get("cycle_utc")
                except json.JSONDecodeError:
                    sub_cycle = None
            if not sub_cycle:
                try:
                    parsed = datetime.strptime(sub.name, "%Y%m%dT%H%MZ").replace(
                        tzinfo=timezone.utc
                    )
                    sub_cycle = parsed.strftime("%Y-%m-%dT%H:%M:%SZ")
                except ValueError:
                    continue
            snapshot_for_cycle(
                sub,
                sub_cycle,
                snapshots_dir / f"mvp_{event_dir.name}_{sub.name}.json",
                snapshots_dir,
                steps,
                snapshot_fields,
            )
    return steps


def pipeline(
    catalog: Path,
    out_dir: Path,
    snapshots_dir: Path | None,
    field: str,
    threshold: float,
    bootstrap: int,
    skip_fetch: bool,
    dry_run_fetch: bool,
    limit: int,
    build_snapshots: bool = True,
    value_mode: str = "probability_index",
    event_threshold: float = 90.0,
    snapshot_fields: str | None = None,
) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    if snapshots_dir is None:
        snapshots_dir = out_dir / "snapshots"
    observations = out_dir / "observations.csv"
    catalog_audit = out_dir / "catalog_audit.json"
    dataset = out_dir / "verification_dataset.csv"
    dataset_audit = out_dir / "verification_dataset_audit.json"
    report = out_dir / "verification_report.json"
    manifest_path = out_dir / "run_manifest.json"

    steps: list[dict] = []
    manifest = {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "catalog": str(catalog),
        "snapshots_dir": str(snapshots_dir),
        "field": field,
        "value_mode": value_mode,
        "event_threshold": event_threshold,
        "threshold": threshold,
        "bootstrap": bootstrap,
        "status": "running",
        "steps": steps,
        "outputs": {},
        "limitations": [
            "No row is emitted when no archived snapshot matches the observation; absence is not a negative result.",
            "The forecast probability is the MVP/experimental field sampled at the station cell.",
            "Impact levels are curated; missing impact_level is allowed and reported as null.",
            "The hindcast is descriptive until >=30 events and both outcome classes exist (SAP §9).",
        ],
    }

    try:
        steps.append(
            run_step(
                [
                    sys.executable,
                    str(ROOT / "scripts" / "hindcast_catalog.py"),
                    "--catalog",
                    str(catalog),
                    "--out-observations",
                    str(observations),
                    "--out-audit",
                    str(catalog_audit),
                ],
                ROOT,
            )
        )
        manifest["outputs"]["catalog_audit"] = {
            "path": str(catalog_audit),
            "sha256": sha256_file(catalog_audit),
        }
        manifest["outputs"]["observations"] = {
            "path": str(observations),
            "sha256": sha256_file(observations),
            "rows": count_csv_rows(observations),
        }

        if not skip_fetch:
            fetch_cmd = [
                sys.executable,
                str(ROOT / "scripts" / "hindcast_fetch.py"),
                "--catalog",
                str(catalog),
                "--out-dir",
                str(out_dir / "raw"),
            ]
            if dry_run_fetch:
                fetch_cmd.append("--dry-run")
            if limit:
                fetch_cmd.extend(["--limit", str(limit)])
            steps.append(run_step(fetch_cmd, ROOT))

        if build_snapshots:
            steps.extend(build_gfs_snapshots(
                out_dir / "raw", snapshots_dir, snapshot_fields=snapshot_fields
            ))

        steps.append(
            run_step(
                [
                    "Rscript",
                    str(ROOT / "scripts" / "build_verification_dataset.R"),
                    "--snapshots-dir",
                    str(snapshots_dir),
                    "--observations",
                    str(observations),
                    "--field",
                    field,
                    "--value-mode",
                    value_mode,
                    "--event-threshold",
                    str(event_threshold),
                    "--out",
                    str(dataset),
                    "--audit-out",
                    str(dataset_audit),
                ],
                ROOT,
            )
        )
        manifest["outputs"]["dataset"] = {
            "path": str(dataset),
            "sha256": sha256_file(dataset),
            "rows": count_csv_rows(dataset),
        }
        manifest["outputs"]["dataset_audit"] = {
            "path": str(dataset_audit),
            "sha256": sha256_file(dataset_audit),
        }

        if count_csv_rows(dataset) == 0:
            manifest["status"] = "insufficient_data"
            manifest["reason"] = "no_forecast_snapshot_matched"
            manifest_path.write_text(
                json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
            )
            print(
                "hindcast: insufficient_data (no archived snapshot matched the catalog); "
                f"see {dataset_audit}"
            )
            return manifest

        steps.append(
            run_step(
                [
                    "Rscript",
                    str(ROOT / "scripts" / "verify_forecasts.R"),
                    "--input",
                    str(dataset),
                    "--threshold",
                    str(threshold),
                    "--boot",
                    str(bootstrap),
                    "--out",
                    str(report),
                ],
                ROOT,
            )
        )
        manifest["outputs"]["report"] = {
            "path": str(report),
            "sha256": sha256_file(report),
        }
        manifest["status"] = "ok"
    except Exception as exc:
        manifest["status"] = "error"
        manifest["error"] = str(exc)
        manifest_path.write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        raise

    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"hindcast: {manifest['status']} -> {manifest_path}")
    return manifest


def selftest() -> int:
    mock = ROOT / "tests" / "datos_mock" / "hindcast"
    with tempfile.TemporaryDirectory() as tmp:
        result = pipeline(
            catalog=mock / "events.csv",
            out_dir=Path(tmp),
            snapshots_dir=mock / "snapshots",
            field="wind_gust",
            threshold=0.5,
            bootstrap=20,
            skip_fetch=True,
            dry_run_fetch=False,
            limit=0,
        )
        assert result["status"] == "ok", result
        assert result["outputs"]["dataset"]["rows"] == 8, result
        report = Path(result["outputs"]["report"]["path"])
        assert report.exists(), report
        payload = json.loads(report.read_text(encoding="utf-8"))
        assert "overall" in payload, payload.keys()
    print("hindcast run selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Run the zero-budget hindcast pipeline")
    parser.add_argument("--catalog", type=Path, default=ROOT / "datos/hindcast/events.csv")
    parser.add_argument("--out-dir", type=Path, default=ROOT / "datos/hindcast")
    parser.add_argument(
        "--snapshots-dir",
        type=Path,
        default=None,
        help="Snapshot directory (default: <out-dir>/snapshots)",
    )
    parser.add_argument("--field", default="wind_gust")
    parser.add_argument(
        "--value-mode",
        choices=["probability_index", "deterministic_exceedance"],
        default="probability_index",
    )
    parser.add_argument("--event-threshold", type=float, default=90.0)
    parser.add_argument(
        "--snapshot-fields",
        default=None,
        help="Optional comma-separated frame fields to keep in decoded snapshots",
    )
    parser.add_argument("--threshold", type=float, default=0.5)
    parser.add_argument("--boot", type=int, default=1000)
    parser.add_argument("--skip-fetch", action="store_true")
    parser.add_argument("--dry-run-fetch", action="store_true")
    parser.add_argument("--no-build-snapshots", action="store_true")
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        return selftest()
    try:
        pipeline(
            catalog=args.catalog,
            out_dir=args.out_dir,
            snapshots_dir=args.snapshots_dir,
            field=args.field,
            threshold=args.threshold,
            bootstrap=args.boot,
            skip_fetch=args.skip_fetch,
            dry_run_fetch=args.dry_run_fetch,
            limit=args.limit,
            build_snapshots=not args.no_build_snapshots,
            value_mode=args.value_mode,
            event_threshold=args.event_threshold,
            snapshot_fields=args.snapshot_fields,
        )
    except RuntimeError as exc:
        print(f"hindcast failed: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
