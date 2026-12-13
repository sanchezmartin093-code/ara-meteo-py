#!/usr/bin/env python3
"""Freeze the available hindcast verification report as a descriptive baseline.

This script does not compute a new score. It packages the existing
``datos/hindcast/verification_report.json`` and its 35-row dataset with:

* the exact source hashes;
* the overall and stratified metrics;
* the explicit status ``hindcast_descriptive_baseline``;
* the reason it is **not** a shadow-season skill claim.

The optional freeze directory copies the small dataset and report into
``auditoria/fase0_linea_base/2026-12-13_baseline`` so the baseline remains
auditable even when ``datos/hindcast`` is gitignored.

Usage:
    python3 scripts/build_baseline_report.py
    python3 scripts/build_baseline_report.py --no-freeze
    python3 scripts/build_baseline_report.py --selftest

Contract: ``ara-alert/baseline-report/v1``.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/baseline-report/v1"
FREEZE_SCHEMA = "ara-alert/baseline-freeze/v1"
BASELINE_ID = "hindcast-2026-12-12"

DEFAULT_REPORT = ROOT / "datos" / "hindcast" / "verification_report.json"
DEFAULT_DATASET = ROOT / "datos" / "hindcast" / "verification_dataset.csv"
DEFAULT_DATASET_AUDIT = ROOT / "datos" / "hindcast" / "verification_dataset_audit.json"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "baseline_report.json"
DEFAULT_FREEZE = ROOT / "auditoria" / "fase0_linea_base" / "2026-12-13_baseline"
DEFAULT_CATALOG = ROOT / "datos" / "static" / "verification_catalog" / "catalog_manifest.json"


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path: Path) -> str | None:
    if not path.exists():
        return None
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def rel(path: Path) -> str:
    try:
        return str(path.resolve().relative_to(ROOT))
    except ValueError:
        return str(path)


def load_json(path: Path) -> dict:
    if not path.exists():
        raise FileNotFoundError(f"missing input: {path}")
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        raise ValueError(f"invalid JSON in {path}: {exc}") from exc
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain a JSON object")
    return value


def require_overall(report: dict) -> dict:
    overall = report.get("overall")
    if not isinstance(overall, dict):
        raise ValueError("verification report has no `overall` object")
    required = [
        "hits",
        "false_alarms",
        "misses",
        "correct_negatives",
        "pod",
        "far",
        "csi",
        "bias",
        "brier",
        "brier_skill",
    ]
    missing = [key for key in required if key not in overall]
    if missing:
        raise ValueError(f"`overall` is missing: {', '.join(missing)}")
    return overall


def counts_from_overall(overall: dict) -> dict:
    hits = int(overall["hits"])
    false_alarms = int(overall["false_alarms"])
    misses = int(overall["misses"])
    correct_negatives = int(overall["correct_negatives"])
    return {
        "rows": hits + false_alarms + misses + correct_negatives,
        "hits": hits,
        "false_alarms": false_alarms,
        "misses": misses,
        "correct_negatives": correct_negatives,
        "positives": hits + misses,
        "negatives": false_alarms + correct_negatives,
    }


def build_payload(
    report: dict,
    report_path: Path,
    dataset_path: Path,
    generated_utc: str | None = None,
    catalog_path: Path | None = DEFAULT_CATALOG,
    dataset_audit_path: Path | None = DEFAULT_DATASET_AUDIT,
) -> dict:
    if not dataset_path.exists():
        raise FileNotFoundError(f"missing dataset: {dataset_path}")
    overall = require_overall(report)
    counts = counts_from_overall(overall)
    events = int(report.get("n_events", 0))
    if events <= 0:
        raise ValueError("verification report has no positive `n_events`")
    counts["events"] = events
    if counts["rows"] != int(report.get("n_rows", counts["rows"])):
        raise ValueError(
            "n_rows does not match the contingency table "
            f"({report.get('n_rows')} vs {counts['rows']})"
        )

    metrics = {
        key: overall[key]
        for key in [
            "pod",
            "far",
            "csi",
            "bias",
            "brier",
            "brier_skill",
        ]
    }

    dataset_audit = None
    partition = None
    if dataset_audit_path and dataset_audit_path.exists():
        dataset_audit = load_json(dataset_audit_path)
        audit_splits = dataset_audit.get("splits") or {}
        audit_counts = dataset_audit.get("counts") or {}
        partition = {
            "status": audit_splits.get("status"),
            "rule": audit_splits.get("rule"),
            "by_split": audit_splits.get("by_split"),
            "leakage": audit_splits.get("leakage"),
            "rows_with_verification_cell_id": audit_counts.get(
                "rows_with_verification_cell_id"
            ),
            "rows_without_verification_cell_id": audit_counts.get(
                "rows_without_verification_cell_id"
            ),
            "n_rows": audit_counts.get("n_rows"),
        }

    payload = {
        "schema": SCHEMA,
        "baseline_id": BASELINE_ID,
        "generated_utc": generated_utc or utc_now(),
        "status": "hindcast_descriptive_baseline",
        "is_skill_claim": False,
        "threshold": report.get("threshold"),
        "bootstrap": report.get("bootstrap"),
        "model_version": report.get("model_version"),
        "source": {
            "report": {"path": rel(report_path), "sha256": sha256_file(report_path)},
            "dataset": {"path": rel(dataset_path), "sha256": sha256_file(dataset_path)},
            "dataset_audit": (
                {"path": rel(dataset_audit_path), "sha256": sha256_file(dataset_audit_path)}
                if dataset_audit_path and dataset_audit_path.exists()
                else None
            ),
            "catalog": (
                {"path": rel(catalog_path), "sha256": sha256_file(catalog_path)}
                if catalog_path and catalog_path.exists()
                else None
            ),
        },
        "partition": partition,
        "counts": counts,
        "metrics": metrics,
        "by_regime": report.get("by_regime"),
        "by_lead_window": report.get("by_lead_window"),
        "by_impact_level": report.get("by_impact_level"),
        "reliability": report.get("reliability"),
        "brier_decomposition": report.get("brier_decomposition"),
        "crps": report.get("crps"),
        "fss": report.get("fss"),
        "caveats": [
            "This is a hindcast baseline over the archived event catalogue, not a shadow-season verification.",
            "The forecast field is the archived MVP hazard grid; it is not a claim about the current operational rule engine at alert time.",
            "Truth is opportunistic METAR/ASOS and curated impact evidence; there is no radar truth.",
            "FSS and CRPS are unavailable because the dataset has no spatial or ensemble columns.",
            "The baseline must not be published as a skill claim; it is a reference point for the pre-registered shadow season.",
        ],
        "next_steps": [
            "Freeze the SAP tag before the evaluation period is examined.",
            "Complete a full convective season with the 10-minute archive and >=90% coverage.",
            "Add spatial columns for FSS 20/40/60 km and ensemble columns for CRPS.",
            "Recompute the baseline with the frozen SAP and publish the report with data, code and hashes.",
        ],
    }
    return payload


def write_json(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )


def freeze(
    payload: dict,
    report_path: Path,
    dataset_path: Path,
    freeze_dir: Path,
    generated_utc: str | None = None,
    dataset_audit_path: Path | None = None,
) -> dict:
    freeze_dir.mkdir(parents=True, exist_ok=True)
    frozen_dataset = freeze_dir / "verification_dataset.csv"
    frozen_report = freeze_dir / "verification_report.json"
    shutil.copyfile(dataset_path, frozen_dataset)
    shutil.copyfile(report_path, frozen_report)
    frozen_audit = freeze_dir / "verification_dataset_audit.json"
    if dataset_audit_path and dataset_audit_path.exists():
        shutil.copyfile(dataset_audit_path, frozen_audit)
    else:
        frozen_audit = None
    manifest = {
        "schema": FREEZE_SCHEMA,
        "baseline_id": payload["baseline_id"],
        "generated_utc": payload["generated_utc"],
        "status": payload["status"],
        "is_skill_claim": False,
        "source": payload["source"],
        "copies": {
            "verification_dataset_csv": {
                "path": rel(frozen_dataset),
                "sha256": sha256_file(frozen_dataset),
                "rows": payload["counts"]["rows"],
            },
            "verification_report_json": {
                "path": rel(frozen_report),
                "sha256": sha256_file(frozen_report),
            },
            **(
                {
                    "verification_dataset_audit_json": {
                        "path": rel(frozen_audit),
                        "sha256": sha256_file(frozen_audit),
                    }
                }
                if frozen_audit is not None
                else {}
            ),
        },
        "partition": payload.get("partition"),
        "metrics": payload["metrics"],
        "counts": payload["counts"],
        "caveats": payload["caveats"],
    }
    write_json(freeze_dir / "MANIFEST.json", manifest)
    return manifest


def selftest() -> int:
    checks = 0

    def check(condition: bool, message: str) -> None:
        nonlocal checks
        if not condition:
            raise AssertionError(message)
        checks += 1

    synthetic = {
        "threshold": 0.5,
        "bootstrap": 20,
        "model_version": "selftest",
        "n_rows": 4,
        "n_events": 2,
        "overall": {
            "hits": 1,
            "false_alarms": 1,
            "misses": 1,
            "correct_negatives": 1,
            "pod": 0.5,
            "far": 0.5,
            "csi": 0.3333,
            "bias": 1.0,
            "brier": 0.25,
            "brier_skill": 0.1,
        },
    }
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        report_path = root / "report.json"
        dataset_path = root / "dataset.csv"
        report_path.write_text(json.dumps(synthetic), encoding="utf-8")
        dataset_path.write_text(
            "event_id,regime,lead_window,forecast_prob,observed\n"
            "e1,x,0-30min,0.9,1\n"
            "e1,x,0-30min,0.9,0\n"
            "e2,x,0-30min,0.1,1\n"
            "e2,x,0-30min,0.1,0\n",
            encoding="utf-8",
        )
        audit_path = root / "dataset_audit.json"
        audit_path.write_text(
            json.dumps(
                {
                    "splits": {
                        "status": "ok",
                        "rule": "chronological",
                        "by_split": {"train": {"rows": 2}, "validation": {"rows": 1}, "test": {"rows": 1}},
                        "leakage": {"event_in_multiple_splits": False},
                    },
                    "counts": {
                        "n_rows": 4,
                        "rows_with_verification_cell_id": 4,
                        "rows_without_verification_cell_id": 0,
                    },
                }
            ),
            encoding="utf-8",
        )
        payload = build_payload(
            synthetic,
            report_path,
            dataset_path,
            generated_utc="2026-12-13T00:00:00Z",
            catalog_path=None,
            dataset_audit_path=audit_path,
        )
        check(payload["schema"] == SCHEMA, "schema")
        check(payload["status"] == "hindcast_descriptive_baseline", "status")
        check(payload["is_skill_claim"] is False, "not a skill claim")
        check(payload["counts"]["rows"] == 4, "row count")
        check(payload["counts"]["positives"] == 2, "positives")
        check(payload["metrics"]["pod"] == 0.5, "pod")
        check(payload["source"]["dataset"]["sha256"] == sha256_file(dataset_path), "dataset hash")
        check(payload["partition"]["status"] == "ok", "partition")
        check(payload["partition"]["rows_with_verification_cell_id"] == 4, "cell-id count")

        out = root / "baseline_report.json"
        write_json(out, payload)
        check(json.loads(out.read_text(encoding="utf-8"))["schema"] == SCHEMA, "roundtrip")

        manifest = freeze(
            payload,
            report_path,
            dataset_path,
            root / "freeze",
            generated_utc="2026-12-13T00:00:00Z",
            dataset_audit_path=audit_path,
        )
        check(manifest["schema"] == FREEZE_SCHEMA, "freeze schema")
        check((root / "freeze" / "verification_dataset.csv").exists(), "frozen dataset")
        check((root / "freeze" / "verification_dataset_audit.json").exists(), "frozen audit")
        check((root / "freeze" / "MANIFEST.json").exists(), "freeze manifest")
        check(manifest["partition"]["status"] == "ok", "frozen partition")

        bad = dict(synthetic)
        bad["overall"] = {**synthetic["overall"], "hits": 2}
        try:
            build_payload(
                bad,
                report_path,
                dataset_path,
                catalog_path=None,
                dataset_audit_path=None,
            )
        except ValueError:
            check(True, "mismatch rejected")
        else:
            check(False, "mismatch not rejected")

    print(f"selftest: OK ({checks} checks)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, default=DEFAULT_REPORT)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--dataset-audit", type=Path, default=DEFAULT_DATASET_AUDIT)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--freeze-dir", type=Path, default=DEFAULT_FREEZE)
    parser.add_argument("--catalog", type=Path, default=DEFAULT_CATALOG)
    parser.add_argument("--generated-utc", default=None)
    parser.add_argument("--no-freeze", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        return selftest()

    try:
        report = load_json(args.report)
        payload = build_payload(
            report,
            args.report,
            args.dataset,
            generated_utc=args.generated_utc,
            catalog_path=args.catalog,
            dataset_audit_path=args.dataset_audit,
        )
        write_json(args.out, payload)
        if not args.no_freeze:
            freeze(
                payload,
                args.report,
                args.dataset,
                args.freeze_dir,
                generated_utc=args.generated_utc,
                dataset_audit_path=args.dataset_audit,
            )
    except (OSError, ValueError) as exc:
        print(f"build_baseline_report: {exc}", file=sys.stderr)
        return 1

    print(
        "baseline report: "
        f"{payload['counts']['rows']} rows, "
        f"{payload['counts']['positives']} positives, "
        f"POD={payload['metrics']['pod']}, FAR={payload['metrics']['far']} "
        f"(status={payload['status']})"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
