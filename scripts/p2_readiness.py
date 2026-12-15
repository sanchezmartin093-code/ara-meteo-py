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
    shadow = read_json(outputs / "shadow_status.json")
    raudal = read_json(outputs / "raudal_calibration.json")
    live = read_json(outputs / "live_station_verification.json")
    ensemble = read_json(outputs / "ensemble_verification.json")

    span_days = float(shadow.get("span_days") or 0.0)
    coverage = float(shadow.get("coverage") or 0.0)
    non_live = float(shadow.get("non_live_fraction") or 0.0)
    temporal = live.get("temporal_contingency") if isinstance(live, dict) else {}
    temporal_sample = int((temporal or {}).get("sample_size") or 0)

    if gpu_available is None:
        gpu_available = bool(shutil.which("nvidia-smi")) or env.get("ARA_GPU_AVAILABLE", "") == "1"
    earthdata = bool(env.get("NASA_EARTHDATA_USERNAME") and env.get("NASA_EARTHDATA_PASSWORD"))

    gates: dict[str, dict] = {}
    ml_blockers = []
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
            "shadow_span_days": round(span_days, 2),
            "shadow_coverage": round(coverage, 4),
            "non_live_fraction": round(non_live, 4),
            "earthdata_credentials_present": earthdata,
            "gpu_detected": gpu_available,
        },
        "note": "TUPANN/LightningCast-like models require a multi-season labelled archive, GPU and frozen SAP.",
    }

    calib_blockers = []
    if not raudal.get("calibration_ready"):
        calib_blockers.append(
            f"raudal calibration status={raudal.get('status', 'missing')}; "
            f"matched={raudal.get('n_matched_events', 0)}, negatives={raudal.get('n_negative_controls', 0)}"
        )
    if raudal.get("n_negative_controls", 0) < MIN_NEGATIVE_CONTROLS:
        calib_blockers.append(
            f"negative controls {raudal.get('n_negative_controls', 0)} < {MIN_NEGATIVE_CONTROLS}"
        )
    if temporal_sample < MIN_CALIBRATION_EVENTS:
        calib_blockers.append(
            f"temporal live verification sample {temporal_sample} < {MIN_CALIBRATION_EVENTS}"
        )
    gates["probabilistic_alert_calibration"] = {
        "ready": not calib_blockers,
        "blockers": calib_blockers,
        "evidence": {
            "raudal_events": raudal.get("n_events"),
            "raudal_negative_controls": raudal.get("n_negative_controls"),
            "temporal_sample_size": temporal_sample,
        },
        "note": "Calibrated probability thresholds and cost-loss decisions remain blocked until events/controls are sufficient.",
    }

    ens_blockers = []
    if ensemble.get("n_cases", 0) < MIN_CALIBRATION_EVENTS:
        ens_blockers.append(
            f"ensemble verification cases {ensemble.get('n_cases', 0)} < {MIN_CALIBRATION_EVENTS}"
        )
    if ensemble.get("status") != "calibrated":
        ens_blockers.append(
            f"ensemble status={ensemble.get('status', 'missing')} (provisional in-sample spread inflation)"
        )
    gates["ensemble_calibration"] = {
        "ready": not ens_blockers,
        "blockers": ens_blockers,
        "evidence": {"cases": ensemble.get("n_cases"), "status": ensemble.get("status")},
        "note": "Per-lead reliability calibration needs independent events.",
    }

    blend_blockers = [
        "multi-model BMA/IFS/AIFS/ICON blend requires a verified multi-season archive and ensemble ingestion",
        "AIFS/IFS open data do not provide all severe-wind/rain variables at the same cadence",
    ]
    gates["multimodel_blend"] = {
        "ready": False,
        "blockers": blend_blockers,
        "evidence": {},
        "note": "Kept blocked to avoid an uncalibrated model blend.",
    }

    decision_blockers = [
        "calibrated exceedance probabilities absent (probability_calibrated is null)",
        "no user/stakeholder cost-loss ratio or impact dataset has been collected",
    ]
    gates["cost_loss_alert_decisions"] = {
        "ready": False,
        "blockers": decision_blockers,
        "evidence": {},
        "note": "Alert levels stay expert-defined until calibrated probabilities and cost-loss ratios exist.",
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
        checks += 3

        outputs = root / "datos" / "outputs"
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
            json.dumps({"temporal_contingency": {"sample_size": 40}})
        )
        (outputs / "ensemble_verification.json").write_text(
            json.dumps({"n_cases": 40, "status": "calibrated"})
        )
        ready_ml = evaluate(
            root,
            env={"NASA_EARTHDATA_USERNAME": "x", "NASA_EARTHDATA_PASSWORD": "y"},
            gpu_available=True,
        )
        assert ready_ml["gates"]["ml_satellite_nowcast"]["ready"] is True
        assert ready_ml["gates"]["probabilistic_alert_calibration"]["ready"] is True
        assert ready_ml["gates"]["ensemble_calibration"]["ready"] is True
        assert ready_ml["status"] == "blocked"  # multi-model/cost-loss remain gated
        checks += 4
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
