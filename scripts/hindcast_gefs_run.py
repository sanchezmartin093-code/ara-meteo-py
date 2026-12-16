#!/usr/bin/env python3
"""Run the GEFS-summary W1 hindcast pipeline using the shared verification harness."""

from __future__ import annotations

import argparse
import concurrent.futures
import csv
import hashlib
import json
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "ara-alert/hindcast-gefs-run/v1"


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


def decode_one(manifest_path: Path, snapshots_dir: Path, threshold_kmh: float) -> tuple[str, str]:
    event_dir = manifest_path.parent
    event_id = event_dir.name
    out = snapshots_dir / f"mvp_{event_id}.json"
    cmd = [
        "Rscript",
        str(ROOT / "scripts" / "hindcast_snapshot_gefs.R"),
        "--event-dir",
        str(event_dir),
        "--out",
        str(out),
        "--threshold-kmh",
        str(threshold_kmh),
    ]
    proc = subprocess.run(cmd, cwd=ROOT, text=True, capture_output=True)
    if proc.returncode != 0:
        return event_id, f"error: {proc.stderr.strip() or proc.stdout.strip()}"
    return event_id, "ok"


def pipeline(
    catalog: Path,
    out_dir: Path,
    skip_fetch: bool,
    workers: int,
    threshold_kmh: float,
    max_gap_min: float,
    bootstrap: int,
) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    raw_dir = out_dir / "raw"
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
        "model": "GEFS 0.25 deg ensemble mean/std (geavg/gespr), Gaussian summary",
        "probability_method": "gaussian_ens_mean_spread",
        "field": "w1_probability",
        "value_mode": "probability",
        "event_threshold_kmh": threshold_kmh,
        "paired_valid_gap_min": max_gap_min,
        "threshold": 0.5,
        "bootstrap": bootstrap,
        "skip_fetch": skip_fetch,
        "status": "running",
        "steps": steps,
        "outputs": {},
    }
    try:
        if not skip_fetch:
            steps.append(
                run_step(
                    [
                        sys.executable,
                        str(ROOT / "scripts" / "fetch_gefs_hindcast.py"),
                        "--catalog",
                        str(catalog),
                        "--out-dir",
                        str(raw_dir),
                        "--threshold-kmh",
                        str(threshold_kmh),
                        "--workers",
                        str(workers),
                    ],
                    ROOT,
                )
            )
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
        manifest["outputs"]["observations"] = {
            "path": str(observations),
            "sha256": sha256_file(observations),
            "rows": count_csv_rows(observations),
        }

        manifest_files = sorted(raw_dir.glob("*/manifest.json"))
        snapshots_dir.mkdir(parents=True, exist_ok=True)
        decoded_ok = 0
        decode_errors: dict[str, str] = {}
        if not manifest_files:
            raise RuntimeError(f"no GEFS manifests under {raw_dir}")
        with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, workers)) as pool:
            futures = {
                pool.submit(decode_one, path, snapshots_dir, threshold_kmh): path
                for path in manifest_files
            }
            for future in concurrent.futures.as_completed(futures):
                event_id, status = future.result()
                if status == "ok":
                    decoded_ok += 1
                else:
                    decode_errors[event_id] = status
                if (decoded_ok + len(decode_errors)) % 25 == 0:
                    print(f"gefs snapshots: {decoded_ok} ok, {len(decode_errors)} errors")
        manifest["decode"] = {
            "events_with_manifest": len(manifest_files),
            "snapshots_ok": decoded_ok,
            "snapshots_error": len(decode_errors),
            "errors": decode_errors,
        }
        if decoded_ok == 0:
            raise RuntimeError("no GEFS snapshots were decoded")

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
                    "w1_probability",
                    "--value-mode",
                    "probability",
                    "--max-gap-min",
                    str(max_gap_min),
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
            manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
            return manifest
        steps.append(
            run_step(
                [
                    "Rscript",
                    str(ROOT / "scripts" / "verify_forecasts.R"),
                    "--input",
                    str(dataset),
                    "--threshold",
                    "0.5",
                    "--boot",
                    str(bootstrap),
                    "--out",
                    str(report),
                ],
                ROOT,
            )
        )
        manifest["outputs"]["report"] = {"path": str(report), "sha256": sha256_file(report)}
        manifest["status"] = "ok"
    except Exception as exc:
        manifest["status"] = "error"
        manifest["error"] = str(exc)
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        raise
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"hindcast GEFS: {manifest['status']} -> {manifest_path}")
    return manifest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--catalog", type=Path, default=ROOT / "datos/hindcast/events_w1_2021_2026.csv")
    parser.add_argument("--out-dir", type=Path, default=ROOT / "datos/hindcast/gefs_run")
    parser.add_argument("--skip-fetch", action="store_true")
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--threshold-kmh", type=float, default=90.0)
    parser.add_argument("--max-gap-min", type=float, default=90.0)
    parser.add_argument("--boot", type=int, default=1000)
    args = parser.parse_args(argv)
    try:
        pipeline(
            args.catalog,
            args.out_dir,
            args.skip_fetch,
            args.workers,
            args.threshold_kmh,
            args.max_gap_min,
            args.boot,
        )
    except Exception as exc:
        print(f"hindcast GEFS failed: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
