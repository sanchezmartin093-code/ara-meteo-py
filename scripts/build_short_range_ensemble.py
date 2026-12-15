#!/usr/bin/env python3
"""Short-range motion-perturbation ensemble (0-60 min), uncalibrated.

Phase 2, Step 7 first version. It takes the same inputs as the deterministic
nowcast, perturbs the selected motion vector (angle and speed), advects the
observed C13/GLM fields for N members, and writes per-cell p10/p50/p90 and
threshold-exceedance probabilities.

It is explicitly **uncalibrated** and reads no truth. It fails closed when the
QC state or the deterministic inputs are insufficient.

Inputs:
    datos/outputs/nowcast_inputs.json
    datos/archive/goes/goes19_numeric_latest.json
    datos/archive/goes/goes19_motion_latest.json

Output:
    datos/outputs/short_range_ensemble.json

Contract: ``ara-alert/short-range-ensemble/v1``.
See docs/SHORT_RANGE_ENSEMBLE.md.

Usage:
    python3 scripts/build_short_range_ensemble.py
    python3 scripts/build_short_range_ensemble.py --members 6 --leads 15,30
    python3 scripts/build_short_range_ensemble.py --selftest
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import math
import random
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/short-range-ensemble/v1"


def _load_deterministic():
    path = ROOT / "scripts" / "build_deterministic_nowcast.py"
    spec = importlib.util.spec_from_file_location("ara_deterministic_nowcast", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot import {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


det = _load_deterministic()

DEFAULT_INPUTS = det.DEFAULT_INPUTS
DEFAULT_GOES_NUMERIC = det.DEFAULT_GOES_NUMERIC
DEFAULT_GOES_MOTION = det.DEFAULT_GOES_MOTION
DEFAULT_OUT = ROOT / "datos" / "outputs" / "short_range_ensemble.json"
DEFAULT_SPREAD_INFLATION = 3.0

COLD_C = det.COLD_CLOUD_C


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


def iso(dt: datetime | None) -> str | None:
    return det.iso(dt)


def quantile(values: list[float], q: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    pos = (len(ordered) - 1) * q
    lo = int(math.floor(pos))
    hi = int(math.ceil(pos))
    if lo == hi:
        return ordered[lo]
    weight = pos - lo
    return ordered[lo] * (1 - weight) + ordered[hi] * weight


def perturbed_vectors(base_u: float, base_v: float, members: int, seed: int) -> list[dict]:
    speed = math.hypot(base_u, base_v)
    direction = math.atan2(base_u, base_v)
    rng = random.Random(seed)
    out = [
        {
            "member": 0,
            "angle_deg": 0.0,
            "speed_factor": 1.0,
            "u_kmh": base_u,
            "v_kmh": base_v,
        }
    ]
    for member in range(1, members):
        angle = rng.uniform(-25.0, 25.0)
        factor = rng.uniform(0.75, 1.25)
        rad = direction + math.radians(angle)
        u = speed * factor * math.sin(rad)
        v = speed * factor * math.cos(rad)
        out.append(
            {
                "member": member,
                "angle_deg": round(angle, 2),
                "speed_factor": round(factor, 3),
                "u_kmh": round(u, 2),
                "v_kmh": round(v, 2),
            }
        )
    return out


def perturbation_scale(lead_min: int) -> float:
    """Lead-dependent perturbation scale (design choice, not calibrated)."""
    return round(min(1.0, math.sqrt(max(1, lead_min) / 60.0)), 4)


def vectors_for_lead(base_vectors: list[dict], lead_min: int) -> list[dict]:
    """Scale motion perturbations around the base vector as lead time grows."""
    scale = perturbation_scale(lead_min)
    out = []
    for vector in base_vectors:
        if vector["member"] == 0:
            out.append({**vector, "scale": scale})
            continue
        angle = vector["angle_deg"] * scale
        factor = 1.0 + (vector["speed_factor"] - 1.0) * scale
        speed = math.hypot(vector["u_kmh"], vector["v_kmh"]) / max(
            vector["speed_factor"], 1e-9
        )
        direction = math.atan2(vector["u_kmh"], vector["v_kmh"]) - math.radians(
            vector["angle_deg"]
        )
        rad = direction + math.radians(angle)
        out.append(
            {
                "member": vector["member"],
                "angle_deg": round(angle, 2),
                "speed_factor": round(factor, 3),
                "u_kmh": round(speed * factor * math.sin(rad), 2),
                "v_kmh": round(speed * factor * math.cos(rad), 2),
                "scale": scale,
            }
        )
    return out


def insufficient(reason: str, reference: datetime | None = None) -> dict:
    return {
        "schema": SCHEMA,
        "generated_utc": iso(utc_now()),
        "reference_utc": iso(reference),
        "status": "insufficient_data",
        "reason": reason,
        "members": [],
        "leads": [],
        "limitations": [
            "No ensemble was produced because the deterministic input state was not usable.",
            "This prototype is uncalibrated and reads no truth.",
        ],
    }


def build(
    inputs_path: Path = DEFAULT_INPUTS,
    numeric_path: Path = DEFAULT_GOES_NUMERIC,
    motion_path: Path = DEFAULT_GOES_MOTION,
    out_path: Path = DEFAULT_OUT,
    members: int = 10,
    seed: int = 20261208,
    leads: tuple[int, ...] = (15, 30, 45, 60),
    spread_inflation: float = DEFAULT_SPREAD_INFLATION,
) -> dict:
    inputs, inputs_err = det.load_json(inputs_path)
    if inputs is None:
        payload = insufficient(f"nowcast inputs: {inputs_err}")
        det.write_payload(out_path, payload)
        return payload
    reference = det.parse_utc(inputs.get("reference_utc")) or utc_now()
    mask = inputs.get("sensor_mask") or {}
    if inputs.get("status") == "insufficient_data":
        payload = insufficient("nowcast_inputs.status = insufficient_data", reference)
        det.write_payload(out_path, payload)
        return payload
    if not mask.get("goes_c13", False):
        payload = insufficient("GOES C13 is not usable in sensor_mask", reference)
        det.write_payload(out_path, payload)
        return payload

    numeric, numeric_err = det.load_json(numeric_path)
    if numeric is None:
        payload = insufficient(f"GOES numeric grid: {numeric_err}", reference)
        det.write_payload(out_path, payload)
        return payload
    try:
        nx, ny = int(numeric["nx"]), int(numeric["ny"])
        bbox = [float(v) for v in numeric["bbox"]]
        bt = numeric.get("bt_c13_c")
        glm = numeric.get("glm_flash_density")
    except (KeyError, TypeError, ValueError):
        payload = insufficient("GOES numeric grid metadata is invalid", reference)
        det.write_payload(out_path, payload)
        return payload
    if not isinstance(bt, list) or len(bt) != nx * ny:
        payload = insufficient("bt_c13_c is missing or has the wrong length", reference)
        det.write_payload(out_path, payload)
        return payload
    if glm is not None and (not isinstance(glm, list) or len(glm) != nx * ny):
        payload = insufficient("glm_flash_density has the wrong length", reference)
        det.write_payload(out_path, payload)
        return payload

    timing = det.observation_timing(inputs, numeric, reference)

    motion, motion_err = det.load_json(motion_path)
    choice = det.choose_motion(inputs, motion)
    if choice["selected"] is None:
        payload = insufficient(f"no usable motion vector ({motion_err or 'invalid'})", reference)
        det.write_payload(out_path, payload)
        return payload

    if members < 2 or members > 20:
        raise ValueError("--members must be in 2..20")
    if not math.isfinite(spread_inflation) or spread_inflation <= 0:
        raise ValueError("--spread-inflation must be > 0")
    vectors = perturbed_vectors(choice["selected"][0], choice["selected"][1], members, seed)

    lead_outputs = []
    for lead in leads:
        lead = int(lead)
        if lead <= 0 or lead > 180:
            raise ValueError("leads must be in 1..180 minutes")
        lead_vectors = vectors_for_lead(vectors, lead)
        bt_advection_min = lead + timing["c13_age_min"]
        glm_advection_min = lead + timing["glm_age_min"]
        member_bt = []
        member_glm = []
        for vector in lead_vectors:
            member_bt.append(
                det.advect(
                    bt, nx, ny, bbox, vector["u_kmh"], vector["v_kmh"], bt_advection_min
                )
            )
            member_glm.append(
                det.advect(
                    glm, nx, ny, bbox, vector["u_kmh"], vector["v_kmh"], glm_advection_min
                )
                if isinstance(glm, list)
                else None
            )

        bt_p10 = []
        bt_p50 = []
        bt_p90 = []
        p_cold = []
        glm_p90 = []
        p_glm_gt1 = []
        spread = []
        for idx in range(nx * ny):
            bt_values = [m[idx] for m in member_bt if m[idx] is not None]
            glm_values = [
                m[idx] for m in member_glm if m is not None and m[idx] is not None
            ]
            if bt_values:
                # Provisional spread correction: keep the ensemble mean and
                # inflate deviations. This addresses underdispersion without
                # claiming a calibrated posterior.
                centre = sum(bt_values) / len(bt_values)
                bt_values = [centre + spread_inflation * (v - centre) for v in bt_values]
                p10 = quantile(bt_values, 0.10)
                p50 = quantile(bt_values, 0.50)
                p90 = quantile(bt_values, 0.90)
                bt_p10.append(round(p10, 1))
                bt_p50.append(round(p50, 1))
                bt_p90.append(round(p90, 1))
                p_cold.append(round(sum(1 for v in bt_values if v <= COLD_C) / len(bt_values), 3))
                spread.append(p90 - p10)
            else:
                bt_p10.append(None)
                bt_p50.append(None)
                bt_p90.append(None)
                p_cold.append(None)
            if glm_values:
                glm_p90.append(round(quantile(glm_values, 0.90), 3))
                p_glm_gt1.append(round(sum(1 for v in glm_values if v > 1.0) / len(glm_values), 3))
            else:
                glm_p90.append(None)
                p_glm_gt1.append(None)
        cold_values = [v for v in p_cold if v is not None]
        spread_values = [v for v in spread if v is not None]
        lead_outputs.append(
            {
                "lead_min": lead,
                "valid_utc": iso(reference + timedelta(minutes=lead)),
                "perturbation_scale": perturbation_scale(lead),
                "members": lead_vectors,
                "advection": {
                    "bt_minutes": round(bt_advection_min, 2),
                    "glm_minutes": round(glm_advection_min, 2)
                    if isinstance(glm, list)
                    else None,
                    "source_frame_utc": iso(timing["c13_time"]),
                    "glm_source_utc": iso(timing["glm_time"]),
                },
                "bt_p10_c": bt_p10,
                "bt_p50_c": bt_p50,
                "bt_p90_c": bt_p90,
                "p_cold_cloud": p_cold,
                "glm_p90": glm_p90,
                "p_glm_gt1": p_glm_gt1,
                "summary": {
                    "mean_p_cold": round(sum(cold_values) / len(cold_values), 4)
                    if cold_values
                    else None,
                    "max_p_cold": round(max(cold_values), 3) if cold_values else None,
                    "area_fraction_p_cold_ge_0.5": round(
                        sum(1 for v in cold_values if v >= 0.5) / len(cold_values), 4
                    )
                    if cold_values
                    else None,
                    "mean_bt_spread_c": round(
                        sum(spread_values) / len(spread_values), 2
                    )
                    if spread_values
                    else None,
                },
                "status": "ok",
            }
        )

    payload = {
        "schema": SCHEMA,
        "generated_utc": iso(utc_now()),
        "reference_utc": iso(reference),
        "source_frame_utc": iso(timing["c13_time"]),
        "observation_age_min": round(timing["c13_age_min"], 2),
        "glm_source_utc": iso(timing["glm_time"]),
        "glm_observation_age_min": round(timing["glm_age_min"], 2),
        "valid_time_basis": (
            "valid_utc = reference_utc + lead_min; "
            "advection_min = lead_min + observation_age_min"
        ),
        "target_grid": {"nx": nx, "ny": ny, "bbox": bbox, "row_order": "north to south"},
        "status": "degraded"
        if inputs.get("status") == "degraded" or timing["notes"]
        else "ok",
        "uncalibrated": True,
        "qc_status": inputs.get("status"),
        "motion": {
            "base_source": choice["source"],
            "base_u_kmh": round(choice["selected"][0], 2),
            "base_v_kmh": round(choice["selected"][1], 2),
            "base_speed_kmh": round(math.hypot(*choice["selected"]), 2),
            "base_dir_to_deg": round(det.bearing_to_deg(*choice["selected"]), 1),
            "alignment_to_steering_deg": choice["alignment_deg"],
        },
        "members": vectors,
        "leads": lead_outputs,
        "quality": {
            "uncalibrated": True,
            "members": members,
            "seed": seed,
            "spread_inflation": spread_inflation,
            "perturbation": "motion angle +/-25 deg and speed factor 0.75..1.25 at +60 min, scaled by sqrt(lead/60); member 0 unperturbed",
            "perturbation_growth": "sqrt(lead_min/60) bounded to 1.0; design choice, not calibrated",
            "calibration_note": "Spread inflation is a provisional in-sample correction; it is not a calibration claim.",
            "truth_status": "not_evaluated",
            "timing_notes": timing["notes"],
            "sensor_mask": mask,
        },
        "limitations": [
            "Uncalibrated motion-perturbation ensemble; it does not imply a probability calibration.",
            "No truth is read here; p50/p90 are ensemble quantiles, not validated forecast quantiles.",
            "Only motion uncertainty is perturbed; growth/decay and microphysics are not.",
            "The optical vector is research-only; the ensemble is not an alert product.",
            "It does not change shadow_mode, thresholds, CAP or public messages.",
        ],
    }
    det.write_payload(out_path, payload)
    return payload


def _write_fixture(root: Path, name: str, value: dict) -> Path:
    return det._write_fixture(root, name, value)


def selftest() -> int:
    checks = 0

    def check(condition: bool, message: str) -> None:
        nonlocal checks
        if not condition:
            raise AssertionError(message)
        checks += 1

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        inputs = {
            "schema": "ara-alert/nowcast-inputs/v1",
            "reference_utc": "2026-12-13T10:30:00Z",
            "status": "ok",
            "sensor_mask": {
                "goes_c13": True,
                "goes_glm": True,
                "surface_dmh": True,
                "surface_ombg": True,
                "nwp_gfs": True,
                "nwp_gefs": True,
                "nwp_wrf": True,
                "nwp_ecmwf": True,
                "optical_flow": False,
            },
            "derived": {
                "steering": {"status": "ok", "fresh": True, "u_kmh": 10.0, "v_kmh": 5.0},
                "glm": {
                    "available": True,
                    "fresh": True,
                    "window_utc": {
                        "start": "2026-12-13T10:26:00Z",
                        "end": "2026-12-13T10:28:00Z",
                    },
                },
            },
        }
        numeric = {
            "nx": 3,
            "ny": 3,
            "frame_utc": "2026-12-13T10:20:00Z",
            "bbox": [-60.0, -30.0, -50.0, -20.0],
            "bt_c13_c": [-40, -35, -20, -45, -30, -10, -50, -25, 0],
            "glm_flash_density": [1, 0.5, 0, 2, 0, 0, 3, 0, 0],
        }
        motion = {
            "status": "research-not-integrated",
            "score": 0.9,
            "peak_margin": 0.1,
            "confidence": "high",
            "motion": {"u_kmh": 10.0, "v_kmh": 5.0},
        }
        paths = {}
        for name, value in [
            ("inputs.json", inputs),
            ("numeric.json", numeric),
            ("motion.json", motion),
        ]:
            paths[name] = _write_fixture(root, name, value)

        payload = build(
            inputs_path=paths["inputs.json"],
            numeric_path=paths["numeric.json"],
            motion_path=paths["motion.json"],
            out_path=root / "ensemble.json",
            members=4,
            seed=7,
            leads=(15,),
        )
        check(payload["schema"] == SCHEMA, "schema")
        check(payload["members"] and len(payload["members"]) == 4, "members")
        check(len(payload["leads"]) == 1, "leads")
        lead = payload["leads"][0]
        check(len(lead["members"]) == 4, "lead members")
        check(lead["perturbation_scale"] == 0.5, "lead-dependent perturbation scale")
        check(
            all(abs(m["angle_deg"]) <= 12.5 for m in lead["members"][1:]),
            "15-min angle amplitude scaled by sqrt(15/60)",
        )
        check(len(lead["bt_p50_c"]) == 9, "p50 length")
        check(len(lead["p_cold_cloud"]) == 9, "p cold length")
        check(all(v is None or 0 <= v <= 1 for v in lead["p_cold_cloud"]), "p cold range")
        check(lead["status"] == "ok", "lead status")
        check(payload["uncalibrated"] is True, "uncalibrated")
        check(payload["quality"]["uncalibrated"] is True, "quality uncalibrated")
        check(payload["quality"]["spread_inflation"] == 3.0, "spread inflation")
        check(payload["source_frame_utc"] == "2026-12-13T10:20:00Z", "source frame time")
        check(payload["observation_age_min"] == 10.0, "C13 observation age")
        check(payload["glm_observation_age_min"] == 2.0, "GLM observation age")
        check(lead["valid_utc"] == "2026-12-13T10:45:00Z", "valid time")
        check(lead["advection"]["bt_minutes"] == 25.0, "C13 advection minutes")
        check(lead["advection"]["glm_minutes"] == 17.0, "GLM advection minutes")

        bad_inputs = dict(inputs)
        bad_inputs["status"] = "insufficient_data"
        bad_path = _write_fixture(root, "bad_inputs.json", bad_inputs)
        bad = build(
            inputs_path=bad_path,
            numeric_path=paths["numeric.json"],
            motion_path=paths["motion.json"],
            out_path=root / "bad_ensemble.json",
            members=4,
            seed=7,
            leads=(15,),
        )
        check(bad["status"] == "insufficient_data", "qc gate")
        check(bad["leads"] == [], "qc gate no fields")

    print(f"selftest: OK ({checks} checks)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inputs", type=Path, default=DEFAULT_INPUTS)
    parser.add_argument("--goes-numeric", type=Path, default=DEFAULT_GOES_NUMERIC)
    parser.add_argument("--goes-motion", type=Path, default=DEFAULT_GOES_MOTION)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--members", type=int, default=10)
    parser.add_argument("--seed", type=int, default=20261208)
    parser.add_argument("--spread-inflation", type=float, default=DEFAULT_SPREAD_INFLATION)
    parser.add_argument("--leads", default="15,30,45,60")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        return selftest()

    try:
        leads = tuple(int(part.strip()) for part in args.leads.split(",") if part.strip())
        payload = build(
            inputs_path=args.inputs,
            numeric_path=args.goes_numeric,
            motion_path=args.goes_motion,
            out_path=args.out,
            members=args.members,
            seed=args.seed,
            leads=leads,
            spread_inflation=args.spread_inflation,
        )
    except (OSError, ValueError) as exc:
        print(f"build_short_range_ensemble: {exc}", file=sys.stderr)
        return 1

    print(
        f"short-range ensemble: {payload['status']} | "
        f"{payload['quality']['members'] if payload.get('quality') else 0} members | "
        f"{len(payload['leads'])} leads"
    )
    if payload["status"] == "insufficient_data":
        print(f"reason: {payload.get('reason')}")
    print(f"output: {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
