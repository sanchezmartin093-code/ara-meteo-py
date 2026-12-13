#!/usr/bin/env python3
"""Deterministic, physically constrained nowcast from the QC input state.

Phase 1, Step 5 of the evolution plan. This is a **prototype**: it advects the
observed GOES C13 brightness-temperature field and the GLM flash-density proxy
with a selected motion vector and reports physical-consistency checks. It does
not issue alerts and does not modify `shadow_mode`, thresholds or CAP.

The nowcast fails closed:

* if ``nowcast_inputs.json`` says ``insufficient_data``, or the C13 mask is
  false, it returns ``insufficient_data`` and no fields;
* if no usable motion vector exists, it returns ``insufficient_data``;
* if the grid is malformed, it returns ``insufficient_data``.

It never fills a missing field with zero or calm.

Inputs:
    datos/outputs/nowcast_inputs.json
    datos/archive/goes/goes19_numeric_latest.json
    datos/archive/goes/goes19_motion_latest.json

Output:
    datos/outputs/deterministic_nowcast.json

Contract: ``ara-alert/deterministic-nowcast/v1``.
See docs/DETERMINISTIC_NOWCAST.md.

Usage:
    python3 scripts/build_deterministic_nowcast.py
    python3 scripts/build_deterministic_nowcast.py --leads 15,30,45,60
    python3 scripts/build_deterministic_nowcast.py --selftest
"""

from __future__ import annotations

import argparse
import json
import math
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/deterministic-nowcast/v1"

DEFAULT_INPUTS = ROOT / "datos" / "outputs" / "nowcast_inputs.json"
DEFAULT_GOES_NUMERIC = ROOT / "datos" / "archive" / "goes" / "goes19_numeric_latest.json"
DEFAULT_GOES_MOTION = ROOT / "datos" / "archive" / "goes" / "goes19_motion_latest.json"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "deterministic_nowcast.json"

KM_PER_DEG_LAT = 110.57
KM_PER_DEG_LON_EQUATOR = 111.32
COLD_CLOUD_C = -35.0
MAX_ALIGNMENT_DEG = 60.0
MIN_COVERAGE = 0.5
MASS_RATIO_BOUNDS = (0.8, 1.2)
MAX_JUMP_FRACTION = 0.05
JUMP_K = 20.0


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


def iso(dt: datetime | None) -> str | None:
    if dt is None:
        return None
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_utc(value) -> datetime | None:
    if value is None:
        return None
    text = str(value).strip().replace("Z", "+00:00")
    if not text:
        return None
    try:
        dt = datetime.fromisoformat(text)
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def load_json(path: Path) -> tuple[dict | None, str | None]:
    if not path.exists():
        return None, "missing"
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return None, f"invalid: {exc}"
    if not isinstance(value, dict):
        return None, "invalid: top-level JSON is not an object"
    return value, None


def finite(value) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def vector(u, v) -> tuple[float, float] | None:
    uu, vv = finite(u), finite(v)
    if uu is None or vv is None:
        return None
    if math.hypot(uu, vv) < 0.1:
        return None
    return uu, vv


def angle_between(a: tuple[float, float], b: tuple[float, float]) -> float:
    na, nb = math.hypot(*a), math.hypot(*b)
    if na == 0 or nb == 0:
        return 0.0
    dot = (a[0] * b[0] + a[1] * b[1]) / (na * nb)
    return math.degrees(math.acos(max(-1.0, min(1.0, dot))))


def bearing_to_deg(u: float, v: float) -> float:
    return (math.degrees(math.atan2(u, v)) + 360.0) % 360.0


def bilinear(field: list, nx: int, ny: int, row: float, col: float) -> float | None:
    if not field or len(field) != nx * ny:
        return None
    if row < -0.5 or row > ny - 0.5 or col < -0.5 or col > nx - 0.5:
        return None
    r0 = int(math.floor(row))
    c0 = int(math.floor(col))
    fr = row - r0
    fc = col - c0
    r1, c1 = r0 + 1, c0 + 1
    if r0 < 0 or c0 < 0 or r1 >= ny or c1 >= nx:
        # A single edge sample is better than a fabricated zero, but only when
        # the requested point is inside the half-cell edge tolerance.
        rr = min(max(r0, 0), ny - 1)
        cc = min(max(c0, 0), nx - 1)
        return finite(field[rr * nx + cc])
    values = [
        finite(field[r0 * nx + c0]),
        finite(field[r0 * nx + c1]),
        finite(field[r1 * nx + c0]),
        finite(field[r1 * nx + c1]),
    ]
    if any(value is None for value in values):
        return None
    top = values[0] * (1 - fc) + values[1] * fc
    bottom = values[2] * (1 - fc) + values[3] * fc
    return top * (1 - fr) + bottom * fr


def advect(
    field: list,
    nx: int,
    ny: int,
    bbox: list,
    u_kmh: float,
    v_kmh: float,
    lead_min: float,
) -> list:
    west, south, east, north = [float(v) for v in bbox]
    dlon = (east - west) / (nx - 1)
    dlat = (north - south) / (ny - 1)
    dt_h = lead_min / 60.0
    out: list[float | None] = []
    for row in range(ny):
        lat = north - row * dlat
        km_lon = dlon * KM_PER_DEG_LON_EQUATOR * math.cos(math.radians(lat))
        km_lat = dlat * KM_PER_DEG_LAT
        drow = (v_kmh * dt_h) / km_lat if km_lat > 0 else 0.0
        dcol = (u_kmh * dt_h) / km_lon if km_lon > 0 else 0.0
        src_row = row + drow
        for col in range(nx):
            src_col = col - dcol
            out.append(bilinear(field, nx, ny, src_row, src_col))
    return out


def summary(field: list, nx: int, ny: int, cold: bool = False) -> dict:
    values = [v for v in field if v is not None]
    if not values:
        return {
            "n_valid": 0,
            "coverage": 0.0,
            "min": None,
            "mean": None,
            "max": None,
            "cold_cloud_fraction": None,
        }
    cold_count = sum(1 for v in values if v <= COLD_CLOUD_C)
    return {
        "n_valid": len(values),
        "coverage": round(len(values) / (nx * ny), 4),
        "min": round(min(values), 2),
        "mean": round(sum(values) / len(values), 2),
        "max": round(max(values), 2),
        "cold_cloud_fraction": round(cold_count / len(values), 4) if cold else None,
    }


def mass_ratio(original: list, advected: list) -> float | None:
    orig = [v for v in original if v is not None]
    adv = [v for v in advected if v is not None]
    if not orig or not adv:
        return None
    denom = sum(abs(v) for v in orig)
    if denom <= 0:
        return None
    return round(sum(abs(v) for v in adv) / denom, 4)


def jump_fraction(field: list, nx: int, ny: int, threshold: float = JUMP_K) -> float:
    pairs = 0
    jumps = 0
    for r in range(ny):
        for c in range(nx):
            value = field[r * nx + c]
            if value is None:
                continue
            if c + 1 < nx:
                right = field[r * nx + c + 1]
                if right is not None:
                    pairs += 1
                    jumps += abs(value - right) > threshold
            if r + 1 < ny:
                down = field[(r + 1) * nx + c]
                if down is not None:
                    pairs += 1
                    jumps += abs(value - down) > threshold
    return round(jumps / pairs, 4) if pairs else 0.0


def choose_motion(inputs: dict, motion: dict | None) -> dict:
    steering = ((inputs.get("derived") or {}).get("steering") or {})
    steer_vec = vector(steering.get("u_kmh"), steering.get("v_kmh"))
    steer_fresh = steering.get("status") == "ok" and bool(steering.get("fresh"))

    optical = ((motion or {}).get("motion") or {})
    optical_vec = vector(optical.get("u_kmh"), optical.get("v_kmh"))
    optical_usable = (motion or {}).get("status") in {
        "ok",
        "research-not-integrated",
    } and optical_vec is not None

    candidates = {
        "persistence": {"u_kmh": 0.0, "v_kmh": 0.0, "usable": True},
        "fixed_ne_demo": {
            "u_kmh": 10.0,
            "v_kmh": 15.0,
            "usable": True,
            "note": "documented demo baseline (NOWCAST_MOTION.md); not a physical forecast",
        },
        "steering": {
            "u_kmh": steer_vec[0] if steer_vec else None,
            "v_kmh": steer_vec[1] if steer_vec else None,
            "usable": steer_vec is not None,
            "fresh": steer_fresh,
        },
        "optical": {
            "u_kmh": optical_vec[0] if optical_vec else None,
            "v_kmh": optical_vec[1] if optical_vec else None,
            "usable": optical_usable,
            "research": True,
        },
        "blend": {"u_kmh": None, "v_kmh": None, "usable": False},
    }

    selected = None
    source = None
    alignment = None
    note = None
    if steer_vec and optical_usable:
        alignment = angle_between(steer_vec, optical_vec)
        if not steer_fresh:
            selected, source = optical_vec, "optical"
            note = "steering is stale; optical vector used without blending"
        elif alignment <= MAX_ALIGNMENT_DEG:
            blend = (
                0.5 * (steer_vec[0] + optical_vec[0]),
                0.5 * (steer_vec[1] + optical_vec[1]),
            )
            candidates["blend"].update(
                {"u_kmh": blend[0], "v_kmh": blend[1], "usable": True}
            )
            selected, source = blend, "blend"
        else:
            selected, source = steer_vec, "steering"
            note = "optical vector rejected: angle to steering > 60 deg"
    elif steer_vec:
        selected, source = steer_vec, "steering"
        if not steer_fresh:
            note = "steering is stale but is the only usable motion vector"
    elif optical_usable:
        selected, source = optical_vec, "optical"
        note = "steering unavailable; optical vector used"

    return {
        "selected": selected,
        "source": source,
        "note": note,
        "alignment_deg": round(alignment, 1) if alignment is not None else None,
        "steering_fresh": steer_fresh,
        "optical_research": optical_usable,
        "candidates": candidates,
    }


def insufficient(reason: str, reference: datetime | None = None) -> dict:
    return {
        "schema": SCHEMA,
        "generated_utc": iso(utc_now()),
        "reference_utc": iso(reference),
        "status": "insufficient_data",
        "reason": reason,
        "motion": None,
        "leads": [],
        "limitations": [
            "No fields were produced because the input state or motion vector was not usable.",
            "A missing sensor is never replaced with a calm or zero forecast.",
        ],
    }


def build(
    inputs_path: Path = DEFAULT_INPUTS,
    numeric_path: Path = DEFAULT_GOES_NUMERIC,
    motion_path: Path = DEFAULT_GOES_MOTION,
    out_path: Path = DEFAULT_OUT,
    leads: tuple[int, ...] = (15, 30, 45, 60),
) -> dict:
    inputs, inputs_err = load_json(inputs_path)
    if inputs is None:
        payload = insufficient(f"nowcast inputs: {inputs_err}")
        write_payload(out_path, payload)
        return payload

    reference = parse_utc(inputs.get("reference_utc")) or utc_now()
    qc_status = inputs.get("status")
    mask = inputs.get("sensor_mask") or {}
    if qc_status == "insufficient_data":
        payload = insufficient("nowcast_inputs.status = insufficient_data", reference)
        write_payload(out_path, payload)
        return payload
    if not mask.get("goes_c13", False):
        payload = insufficient("GOES C13 is not usable in sensor_mask", reference)
        write_payload(out_path, payload)
        return payload

    numeric, numeric_err = load_json(numeric_path)
    if numeric is None:
        payload = insufficient(f"GOES numeric grid: {numeric_err}", reference)
        write_payload(out_path, payload)
        return payload
    try:
        nx, ny = int(numeric["nx"]), int(numeric["ny"])
        bbox = [float(v) for v in numeric["bbox"]]
        bt = numeric.get("bt_c13_c")
        glm = numeric.get("glm_flash_density")
    except (KeyError, TypeError, ValueError):
        payload = insufficient("GOES numeric grid metadata is invalid", reference)
        write_payload(out_path, payload)
        return payload
    if not isinstance(bt, list) or len(bt) != nx * ny:
        payload = insufficient("bt_c13_c is missing or has the wrong length", reference)
        write_payload(out_path, payload)
        return payload
    if glm is not None and (not isinstance(glm, list) or len(glm) != nx * ny):
        payload = insufficient("glm_flash_density has the wrong length", reference)
        write_payload(out_path, payload)
        return payload

    motion, motion_err = load_json(motion_path)
    choice = choose_motion(inputs, motion)
    if choice["selected"] is None:
        payload = insufficient(
            f"no usable motion vector (optical: {motion_err or 'invalid'})",
            reference,
        )
        write_payload(out_path, payload)
        return payload

    u_kmh, v_kmh = choice["selected"]
    field_leads = []
    degraded_reasons = []
    if choice["note"]:
        degraded_reasons.append(choice["note"])
    if choice["alignment_deg"] is not None and choice["alignment_deg"] > MAX_ALIGNMENT_DEG:
        degraded_reasons.append("advection-steering angle exceeds 60 deg")

    for lead in leads:
        lead = int(lead)
        if lead <= 0 or lead > 180:
            raise ValueError("leads must be in 1..180 minutes")
        advected_bt = advect(bt, nx, ny, bbox, u_kmh, v_kmh, lead)
        advected_glm = (
            advect(glm, nx, ny, bbox, u_kmh, v_kmh, lead)
            if isinstance(glm, list)
            else None
        )
        bt_summary = summary(advected_bt, nx, ny, cold=True)
        glm_summary = summary(advected_glm, nx, ny) if advected_glm else None
        coverage = bt_summary["coverage"]
        gm_ratio = mass_ratio(glm, advected_glm) if advected_glm else None
        jumps = jump_fraction(advected_bt, nx, ny)

        issues = []
        if coverage < MIN_COVERAGE:
            issues.append("coverage below 0.5")
        if gm_ratio is not None and not (MASS_RATIO_BOUNDS[0] <= gm_ratio <= MASS_RATIO_BOUNDS[1]):
            issues.append("GLM mass ratio outside 0.8-1.2")
        if jumps > MAX_JUMP_FRACTION:
            issues.append("BT jump fraction above 0.05")
        if choice["alignment_deg"] is not None and choice["alignment_deg"] > MAX_ALIGNMENT_DEG:
            issues.append("advection-steering angle above 60 deg")

        field_leads.append(
            {
                "lead_min": lead,
                "valid_utc": iso(reference + timedelta(minutes=lead)),
                "bt_c13_c": [None if v is None else round(v, 1) for v in advected_bt],
                "glm_flash_density": (
                    [None if v is None else round(v, 3) for v in advected_glm]
                    if advected_glm
                    else None
                ),
                "summary": {
                    "bt_c13_c": bt_summary,
                    "glm_flash_density": glm_summary,
                },
                "physics": {
                    "coverage": coverage,
                    "glm_mass_ratio": gm_ratio,
                    "bt_jump_fraction": jumps,
                    "constraints": {
                        "coverage_ok": coverage >= MIN_COVERAGE,
                        "mass_ok": gm_ratio is None
                        or MASS_RATIO_BOUNDS[0] <= gm_ratio <= MASS_RATIO_BOUNDS[1],
                        "jump_ok": jumps <= MAX_JUMP_FRACTION,
                        "alignment_ok": choice["alignment_deg"] is None
                        or choice["alignment_deg"] <= MAX_ALIGNMENT_DEG,
                    },
                    "issues": issues,
                },
                "status": "degraded" if issues else "ok",
            }
        )
        degraded_reasons.extend(issues)

    overall = "degraded" if degraded_reasons else "ok"
    payload = {
        "schema": SCHEMA,
        "generated_utc": iso(utc_now()),
        "reference_utc": iso(reference),
        "target_grid": {
            "nx": nx,
            "ny": ny,
            "bbox": bbox,
            "row_order": "north to south",
        },
        "status": overall,
        "qc_status": qc_status,
        "motion": {
            "source": choice["source"],
            "u_kmh": round(u_kmh, 2),
            "v_kmh": round(v_kmh, 2),
            "speed_kmh": round(math.hypot(u_kmh, v_kmh), 2),
            "dir_to_deg": round(bearing_to_deg(u_kmh, v_kmh), 1),
            "alignment_to_steering_deg": choice["alignment_deg"],
            "steering_fresh": choice["steering_fresh"],
            "optical_research": choice["optical_research"],
            "note": choice["note"],
            "candidates": choice["candidates"],
        },
        "leads": field_leads,
        "quality": {
            "qc_status": qc_status,
            "sensor_mask": mask,
            "degraded_reasons": list(dict.fromkeys(degraded_reasons)),
            "ablation": {
                "available": True,
                "truth_status": "not_evaluated",
                "note": "Persistence, steering, optical and blend vectors are exposed; FSS/lead-time skill requires the verification harness.",
            },
        },
        "limitations": [
            "Deterministic advection of observed C13/GLM fields, not a trained model.",
            "The optical-flow vector is research-only; a blend is labelled and does not trigger alerts.",
            "Mass continuity is a sum-ratio diagnostic, not a physical mass-conservation solver.",
            "No truth is used here; this artifact is not a skill score.",
            "It does not change shadow_mode, thresholds, CAP or public messages.",
        ],
    }
    write_payload(out_path, payload)
    return payload


def write_payload(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )


def _write_fixture(root: Path, name: str, value: dict) -> Path:
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value), encoding="utf-8")
    return path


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
                "steering": {
                    "status": "ok",
                    "fresh": True,
                    "u_kmh": 10.0,
                    "v_kmh": 5.0,
                },
                "glm": {"available": True, "fresh": True},
            },
        }
        numeric = {
            "nx": 3,
            "ny": 3,
            "bbox": [-60.0, -30.0, -50.0, -20.0],
            "bt_c13_c": [-40.0, -35.0, -20.0, -45.0, -30.0, -10.0, -50.0, -25.0, 0.0],
            "glm_flash_density": [1.0, 0.5, 0.0, 2.0, 0.0, 0.0, 3.0, 0.0, 0.0],
        }
        motion = {
            "schema": "ara-alert/nowcast-optical-flow/v0",
            "status": "research-not-integrated",
            "generated_utc": "2026-12-13T10:20:00Z",
            "motion": {"u_kmh": 10.0, "v_kmh": 5.0},
        }
        inputs_path = _write_fixture(root, "inputs.json", inputs)
        numeric_path = _write_fixture(root, "numeric.json", numeric)
        motion_path = _write_fixture(root, "motion.json", motion)

        payload = build(
            inputs_path=inputs_path,
            numeric_path=numeric_path,
            motion_path=motion_path,
            out_path=root / "nowcast.json",
            leads=(15, 30),
        )
        check(payload["schema"] == SCHEMA, "schema")
        check(payload["status"] in {"ok", "degraded"}, "status")
        check(payload["motion"]["source"] == "blend", "blend")
        check(len(payload["leads"]) == 2, "leads")
        check(len(payload["leads"][0]["bt_c13_c"]) == 9, "bt length")
        check(payload["leads"][0]["physics"]["coverage"] > 0, "coverage")
        check(payload["leads"][0]["summary"]["bt_c13_c"]["n_valid"] > 0, "summary")

        # QC insufficient => no fields.
        bad_inputs = dict(inputs)
        bad_inputs["status"] = "insufficient_data"
        bad_path = _write_fixture(root, "bad_inputs.json", bad_inputs)
        bad = build(
            inputs_path=bad_path,
            numeric_path=numeric_path,
            motion_path=motion_path,
            out_path=root / "bad_nowcast.json",
            leads=(15,),
        )
        check(bad["status"] == "insufficient_data", "qc gate")
        check(bad["leads"] == [], "qc gate no fields")

        # Missing numeric grid => no fields.
        missing = build(
            inputs_path=inputs_path,
            numeric_path=root / "missing_numeric.json",
            motion_path=motion_path,
            out_path=root / "missing_nowcast.json",
            leads=(15,),
        )
        check(missing["status"] == "insufficient_data", "missing numeric")
        check(missing["leads"] == [], "missing numeric no fields")

        # Wrong array length => no fields.
        malformed = dict(numeric)
        malformed["bt_c13_c"] = numeric["bt_c13_c"][:-1]
        malformed_path = _write_fixture(root, "malformed.json", malformed)
        malformed_out = build(
            inputs_path=inputs_path,
            numeric_path=malformed_path,
            motion_path=motion_path,
            out_path=root / "malformed_nowcast.json",
            leads=(15,),
        )
        check(malformed_out["status"] == "insufficient_data", "malformed grid")
        check(malformed_out["leads"] == [], "malformed grid no fields")

        # No motion => no fields.
        no_motion = {
            "status": "missing",
            "motion": {"u_kmh": None, "v_kmh": None},
        }
        no_motion_path = _write_fixture(root, "no_motion.json", no_motion)
        no_motion_out = build(
            inputs_path=inputs_path,
            numeric_path=numeric_path,
            motion_path=no_motion_path,
            out_path=root / "no_motion_nowcast.json",
            leads=(15,),
        )
        # The steering vector is still available in the synthetic input, so the
        # fallback must produce a steering-only nowcast, not fail.
        check(no_motion_out["status"] in {"ok", "degraded"}, "steering fallback")
        check(no_motion_out["motion"]["source"] == "steering", "steering source")

    print(f"selftest: OK ({checks} checks)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inputs", type=Path, default=DEFAULT_INPUTS)
    parser.add_argument("--goes-numeric", type=Path, default=DEFAULT_GOES_NUMERIC)
    parser.add_argument("--goes-motion", type=Path, default=DEFAULT_GOES_MOTION)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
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
            leads=leads,
        )
    except (OSError, ValueError) as exc:
        print(f"build_deterministic_nowcast: {exc}", file=sys.stderr)
        return 1

    print(
        f"deterministic nowcast: {payload['status']} | "
        f"{len(payload['leads'])} leads | "
        f"motion {payload['motion']['source'] if payload.get('motion') else 'none'}"
    )
    if payload["status"] == "insufficient_data":
        print(f"reason: {payload.get('reason')}")
    print(f"output: {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
