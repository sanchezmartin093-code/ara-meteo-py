#!/usr/bin/env python3
"""P2 readiness audit for Ára Alert.

P2 work (learned satellite nowcast, multi-model probabilistic blend and
cost-loss alert thresholds) is gated by data and infrastructure that do not
exist yet. This script evaluates the gates from local artifacts/environment
without network access and without printing secret values.

Usage:
    python3 scripts/p2_readiness.py
    python3 scripts/p2_readiness.py --out datos/outputs/p2_readiness.json
    python3 scripts/p2_readiness.py --strict
    python3 scripts/p2_readiness.py --selftest
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/p2-readiness/v1"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "p2_readiness.json"
REQUIRED_SHADOW_DAYS = 180.0
MIN_SHADOW_COVERAGE = 0.90
MIN_CALIBRATION_EVENTS = 30
MIN_NEGATIVE_CONTROLS = 30


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def read_json(path: Path) -> dict:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
        return value if isinstance(value, dict) else {}
    except (OSError, json.JSONDecodeError):
        return {}


def has_env(*names: str) -> bool:
    return all(bool(os.environ.get(name, "").strip()) for name in names)


def evaluate(root: Path = ROOT, env: dict | None = None, gpu_available: bool | None = None) -> dict:
    env = os.environ if env is None else env
    outputs = root / "datos" / "outputs"
    archive_nwp = root / "datos" / "archive" / "nwp"
    shadow = read_json(outputs / "shadow_status.json")
    raudal = read_json(outputs / "raudal_calibration.json")
    live = read_json(outputs / "live_station_verification.json")
    ensemble = read_json(outputs / "ensemble_verification.json")
    ecmwf_validation = read_json(outputs / "ecmwf_station_validation_multicycle.json")
    if not ecmwf_validation:
        ecmwf_validation = read_json(outputs / "ecmwf_station_validation.json")
    governance = read_json(root / "docs" / "GOVERNANCE_READINESS.json")
    cost_loss = read_json(outputs / "cost_loss_decision.json")
    if not cost_loss:
        cost_loss = read_json(root / "datos" / "static" / "cost_loss_decision.json")

    span_days = float(shadow.get("span_days") or 0.0)
    coverage = float(shadow.get("coverage") or 0.0)
    non_live = float(shadow.get("non_live_fraction") or 0.0)
    temporal = live.get("temporal_contingency") if isinstance(live, dict) else {}
    temporal = temporal if isinstance(temporal, dict) else {}
    temporal_sample = int(temporal.get("sample_size") or 0)
    temporal_hits = int(temporal.get("hits") or 0)
    temporal_misses = int(temporal.get("misses") or 0)
    temporal_fa = int(temporal.get("false_alarms") or 0)
    temporal_cn = int(temporal.get("correct_negatives") or 0)
    temporal_positives = temporal_hits + temporal_misses
    temporal_negatives = temporal_fa + temporal_cn
    sap_frozen = governance.get("sap_frozen") is True

    if gpu_available is None:
        gpu_available = bool(shutil.which("nvidia-smi")) or env.get("ARA_GPU_AVAILABLE", "") == "1"
    earthdata = bool(env.get("NASA_EARTHDATA_USERNAME") and env.get("NASA_EARTHDATA_PASSWORD"))

    gates: dict[str, dict] = {}
    ml_blockers = []
    if not sap_frozen:
        ml_blockers.append("SAP is not frozen (docs/GOVERNANCE_READINESS.json sap_frozen=false)")
    if span_days < REQUIRED_SHADOW_DAYS:
        ml_blockers.append(
            f"shadow archive span {span_days:.2f} days < {REQUIRED_SHADOW_DAYS:.0f} days"
        )
    if coverage < MIN_SHADOW_COVERAGE:
        ml_blockers.append(
            f"shadow archive coverage {coverage:.3f} < {MIN_SHADOW_COVERAGE:.2f}"
        )
    if non_live > 0.10:
        ml_blockers.append(f"non-live fraction {non_live:.3f} > 0.10")
    if not earthdata:
        ml_blockers.append("NASA Earthdata credentials absent (IMERG Final truth unavailable)")
    if not gpu_available:
        ml_blockers.append(
            "no CUDA GPU detected (CPU/ONNX only; training a satellite CNN/transformer is blocked)"
        )
    gates["ml_satellite_nowcast"] = {
        "ready": not ml_blockers,
        "blockers": ml_blockers,
        "evidence": {
            "sap_frozen": sap_frozen,
            "shadow_span_days": round(span_days, 2),
            "shadow_coverage": round(coverage, 4),
            "non_live_fraction": round(non_live, 4),
            "earthdata_credentials_present": earthdata,
            "gpu_detected": gpu_available,
        },
        "note": "TUPANN/LightningCast-like models require a multi-season labelled archive, GPU, frozen SAP and independent truth.",
    }

    # Raudal calibration is tracked as its own gate: it is an exploratory
    # street-level branch and must not block calibration of the national
    # wind/rain alert probabilities.
    raudal_blockers = []
    if not raudal.get("calibration_ready"):
        raudal_blockers.append(
            f"raudal calibration status={raudal.get('status', 'missing')}; "
            f"matched={raudal.get('n_matched_events', 0)}, negatives={raudal.get('n_negative_controls', 0)}"
        )
    if int(raudal.get("n_negative_controls", 0) or 0) < MIN_NEGATIVE_CONTROLS:
        raudal_blockers.append(
            f"negative controls {raudal.get('n_negative_controls', 0)} < {MIN_NEGATIVE_CONTROLS}"
        )
    gates["raudal_calibration"] = {
        "ready": not raudal_blockers,
        "blockers": raudal_blockers,
        "evidence": {
            "raudal_events": raudal.get("n_events"),
            "matched_events": raudal.get("n_matched_events"),
            "negative_controls": raudal.get("n_negative_controls"),
        },
        "note": "Street-level raudal calibration needs >=30 matched events and >=30 field-verified negative controls.",
    }

    calib_blockers = []
    if temporal_positives < MIN_CALIBRATION_EVENTS:
        calib_blockers.append(
            f"temporal matched positive events {temporal_positives} < {MIN_CALIBRATION_EVENTS}"
        )
    if temporal_negatives < MIN_CALIBRATION_EVENTS:
        calib_blockers.append(
            f"temporal matched negative controls {temporal_negatives} < {MIN_CALIBRATION_EVENTS}"
        )
    if temporal_sample == 0:
        calib_blockers.append("temporal live station verification artifact missing or empty")
    gates["probabilistic_alert_calibration"] = {
        "ready": not calib_blockers,
        "blockers": calib_blockers,
        "evidence": {
            "temporal_sample_size": temporal_sample,
            "temporal_positive_events": temporal_positives,
            "temporal_negative_controls": temporal_negatives,
            "temporal_hits": temporal_hits,
            "temporal_misses": temporal_misses,
            "temporal_false_alarms": temporal_fa,
            "temporal_correct_negatives": temporal_cn,
        },
        "note": "Calibrated probability thresholds and cost-loss decisions need both outcome classes (>=30 each) in an independent sample.",
    }

    ens_blockers = []
    if int(ensemble.get("n_cases", 0) or 0) < MIN_CALIBRATION_EVENTS:
        ens_blockers.append(
            f"ensemble verification cases {ensemble.get('n_cases', 0)} < {MIN_CALIBRATION_EVENTS}"
        )
    ens_days = int(ensemble.get("n_independent_days", 0) or 0)
    if ens_days < MIN_CALIBRATION_EVENTS:
        ens_blockers.append(
            f"ensemble independent days {ens_days} < {MIN_CALIBRATION_EVENTS}"
        )
    if ensemble.get("status") != "calibrated":
        ens_blockers.append(
            f"ensemble status={ensemble.get('status', 'missing')} "
            "(needs out-of-sample calibration with >=30 independent cases/days)"
        )
    gates["ensemble_calibration"] = {
        "ready": not ens_blockers,
        "blockers": ens_blockers,
        "evidence": {
            "cases": ensemble.get("n_cases"),
            "independent_days": ensemble.get("n_independent_days"),
            "status": ensemble.get("status"),
            "is_skill_claim": ensemble.get("is_skill_claim"),
            "calibrated_crps": ensemble.get("summary", {}).get("calibrated_crps")
            if isinstance(ensemble.get("summary"), dict)
            else None,
            "raw_crps": ensemble.get("summary", {}).get("raw_crps")
            if isinstance(ensemble.get("summary"), dict)
            else None,
        },
        "note": "Per-lead reliability calibration needs independent events and an out-of-sample spread calibration.",
    }

    blend_blockers = []
    if span_days < REQUIRED_SHADOW_DAYS:
        blend_blockers.append(
            f"verified multi-season archive span {span_days:.2f} days < {REQUIRED_SHADOW_DAYS:.0f} days"
        )
    if coverage < MIN_SHADOW_COVERAGE:
        blend_blockers.append(
            f"verified multi-season archive coverage {coverage:.3f} < {MIN_SHADOW_COVERAGE:.2f}"
        )
    missing_nwp = [
        name
        for name in ("gfs_live_latest.json", "gefs_live_latest.json", "ecmwf_open_latest.json")
        if not (archive_nwp / name).is_file()
    ]
    if missing_nwp:
        blend_blockers.append("NWP archives missing: " + ", ".join(missing_nwp))
    ecmwf_status = ecmwf_validation.get("status", "missing")
    ecmwf_matches = int(ecmwf_validation.get("n_matches", 0) or 0)
    if ecmwf_status != "ok" or ecmwf_matches < MIN_CALIBRATION_EVENTS:
        blend_blockers.append(
            f"ECMWF station validation status={ecmwf_status}, matches={ecmwf_matches} "
            f"(need ok and >= {MIN_CALIBRATION_EVENTS})"
        )
    gates["multimodel_blend"] = {
        "ready": not blend_blockers,
        "blockers": blend_blockers,
        "evidence": {
            "nwp_archives_missing": missing_nwp,
            "ecmwf_station_validation_status": ecmwf_status,
            "ecmwf_station_matches": ecmwf_matches,
            "ecmwf_station_cycles": ecmwf_validation.get("n_cycles"),
        },
        "note": "Multi-model blend requires compatible archived GFS/GEFS/ECMWF fields and independent station validation.",
    }

    decision_blockers = []
    if not gates["probabilistic_alert_calibration"]["ready"]:
        decision_blockers.append("calibrated exceedance probabilities are not ready (gate above)")
    ratio = cost_loss.get("cost_loss_ratio") if isinstance(cost_loss, dict) else None
    try:
        ratio_value = float(ratio)
    except (TypeError, ValueError):
        ratio_value = None
    if ratio_value is None or not (0.0 < ratio_value < 1.0):
        decision_blockers.append("cost_loss_ratio is absent or not in (0, 1)")
    for field_name in ("stakeholder", "cost_definition", "loss_definition"):
        if not isinstance(cost_loss.get(field_name), str) or not cost_loss.get(field_name, "").strip():
            decision_blockers.append(f"cost-loss decision field missing: {field_name}")
    gates["cost_loss_alert_decisions"] = {
        "ready": not decision_blockers,
        "blockers": decision_blockers,
        "evidence": {
            "cost_loss_ratio": ratio_value,
            "stakeholder": cost_loss.get("stakeholder") if isinstance(cost_loss, dict) else None,
        },
        "note": "Alert levels stay expert-defined until calibrated probabilities and an explicit stakeholder cost-loss ratio exist.",
    }

    ready = all(gate["ready"] for gate in gates.values())
    return {
        "schema": SCHEMA,
        "generated_utc": utc_now(),
        "status": "ready" if ready else "blocked",
        "gates": gates,
        "official_authority": "DMH-DINAC Paraguay (experimental, non-official)",
        "shadow_mode": True,
    }


def selftest() -> int:
    checks = 0
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "datos" / "outputs").mkdir(parents=True)
        blocked = evaluate(root, env={}, gpu_available=False)
        assert blocked["status"] == "blocked"
        assert not blocked["gates"]["ml_satellite_nowcast"]["ready"]
        assert not blocked["gates"]["probabilistic_alert_calibration"]["ready"]
        assert not blocked["gates"]["raudal_calibration"]["ready"]
        assert not blocked["gates"]["multimodel_blend"]["ready"]
        assert not blocked["gates"]["cost_loss_alert_decisions"]["ready"]
        checks += 5

        outputs = root / "datos" / "outputs"
        (root / "docs").mkdir()
        (root / "docs" / "GOVERNANCE_READINESS.json").write_text(
            json.dumps({"sap_frozen": True})
        )
        (root / "datos" / "archive" / "nwp").mkdir(parents=True)
        for name in ("gfs_live_latest.json", "gefs_live_latest.json", "ecmwf_open_latest.json"):
            (root / "datos" / "archive" / "nwp" / name).write_text("{}")
        (outputs / "shadow_status.json").write_text(
            json.dumps({"span_days": 200.0, "coverage": 0.95, "non_live_fraction": 0.01})
        )
        (outputs / "raudal_calibration.json").write_text(
            json.dumps(
                {
                    "calibration_ready": True,
                    "status": "ready",
                    "n_events": 40,
                    "n_matched_events": 35,
                    "n_negative_controls": 35,
                }
            )
        )
        (outputs / "live_station_verification.json").write_text(
            json.dumps(
                {
                    "temporal_contingency": {
                        "sample_size": 100,
                        "hits": 20,
                        "misses": 15,
                        "false_alarms": 10,
                        "correct_negatives": 55,
                    }
                }
            )
        )
        (outputs / "ensemble_verification.json").write_text(
            json.dumps({"n_cases": 40, "n_independent_days": 35, "status": "calibrated", "is_skill_claim": False})
        )
        (outputs / "ecmwf_station_validation.json").write_text(
            json.dumps({"status": "ok", "n_matches": 35})
        )
        (outputs / "cost_loss_decision.json").write_text(
            json.dumps(
                {
                    "cost_loss_ratio": 0.2,
                    "stakeholder": "civil protection",
                    "cost_definition": "shelter activation cost",
                    "loss_definition": "avoidable damage loss",
                }
            )
        )
        ready = evaluate(
            root,
            env={"NASA_EARTHDATA_USERNAME": "x", "NASA_EARTHDATA_PASSWORD": "y"},
            gpu_available=True,
        )
        for name, gate in ready["gates"].items():
            assert gate["ready"] is True, (name, gate)
        assert ready["status"] == "ready", ready
        checks += 7

        # A temporal sample with only negatives must not satisfy calibration.
        (outputs / "live_station_verification.json").write_text(
            json.dumps(
                {
                    "temporal_contingency": {
                        "sample_size": 900,
                        "hits": 0,
                        "misses": 0,
                        "false_alarms": 0,
                        "correct_negatives": 900,
                    }
                }
            )
        )
        no_positives = evaluate(
            root,
            env={"NASA_EARTHDATA_USERNAME": "x", "NASA_EARTHDATA_PASSWORD": "y"},
            gpu_available=True,
        )
        assert not no_positives["gates"]["probabilistic_alert_calibration"]["ready"]
        assert no_positives["status"] == "blocked"
        checks += 2
    print(f"p2 readiness selftest: OK ({checks} checks)")
    return 0

def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args(argv)
    if args.selftest:
        return selftest()
    report = evaluate(ROOT)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"p2 readiness: {report['status']}")
    for name, gate in report["gates"].items():
        state = "READY" if gate["ready"] else "BLOCKED"
        print(f"  {state:7} {name}: {'; '.join(gate['blockers']) or 'ok'}")
    print(f"output: {args.out}")
    if args.strict and report["status"] != "ready":
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
