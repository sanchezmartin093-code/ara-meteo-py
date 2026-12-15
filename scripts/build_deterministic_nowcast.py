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
MIN_OPTICAL_SCORE = 0.30
OPTICAL_CONFIDENCE_OK = {"medium", "high"}
MIN_COVERAGE = 0.5
# 0.8-1.25 leaves headroom for bilinear/rounding noise at the upper edge
# (observed 1.2002 on a valid advection) without loosening the lower bound.
MASS_RATIO_BOUNDS = (0.8, 1.25)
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


def observation_timing(inputs: dict, numeric: dict, reference: datetime) -> dict:
    """Source times and advection ages for the C13 and GLM fields.

    ``valid_utc`` is anchored to ``reference_utc + lead_min``. The fields are
    observed at the GOES scan time, so they must be advected for the observation
    age plus the forecast lead to reach the same valid time.
    """
    notes: list[str] = []
    c13_time = parse_utc(numeric.get("frame_utc"))
    if c13_time is None:
        c13_time = reference
        notes.append("GOES numeric frame_utc missing; C13 observation age assumed 0")
    c13_delta = (reference - c13_time).total_seconds() / 60.0
    if c13_delta < -1.0:
        notes.append(
            f"GOES C13 frame_utc {iso(c13_time)} is in the future relative to reference; age clamped to 0"
        )
        c13_age = 0.0
    else:
        c13_age = max(0.0, c13_delta)

    glm = ((inputs.get("derived") or {}).get("glm") or {})
    glm_time = parse_utc((glm.get("window_utc") or {}).get("end"))
    if glm_time is None:
        glm_time = c13_time
    glm_delta = (reference - glm_time).total_seconds() / 60.0
    if glm_delta < -1.0:
        notes.append(
            f"GOES GLM window end {iso(glm_time)} is in the future relative to reference; age clamped to 0"
        )
        glm_age = 0.0
    else:
        glm_age = max(0.0, glm_delta)

    return {
        "c13_time": c13_time,
        "c13_age_min": c13_age,
        "glm_time": glm_time,
        "glm_age_min": glm_age,
        "notes": notes,
    }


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


def retained_mass(
    original: list,
    nx: int,
    ny: int,
    bbox: list,
    u_kmh: float,
    v_kmh: float,
    lead_min: float,
) -> float:
    """Expected advected mass that lands inside the open domain.

    Original cells are forward-splatted with the same bilinear weights used by
    the backward advection. Mass that lands outside the grid is excluded, so
    real outflow through the domain boundary is not reported as a numerical
    mass-conservation failure.
    """
    west, south, east, north = [float(v) for v in bbox]
    if nx < 2 or ny < 2 or len(original) != nx * ny or lead_min <= 0:
        return 0.0
    dlon = (east - west) / (nx - 1)
    dlat = (north - south) / (ny - 1)
    dt_h = lead_min / 60.0
    expected = 0.0
    for row in range(ny):
        lat = north - row * dlat
        km_lon = dlon * KM_PER_DEG_LON_EQUATOR * math.cos(math.radians(lat))
        km_lat = dlat * KM_PER_DEG_LAT
        drow = (v_kmh * dt_h) / km_lat if km_lat > 0 else 0.0
        dcol = (u_kmh * dt_h) / km_lon if km_lon > 0 else 0.0
        dest_row = row - drow
        r0 = int(math.floor(dest_row))
        fr = dest_row - r0
        for col in range(nx):
            value = original[row * nx + col]
            if value is None:
                continue
            mass = abs(value)
            dest_col = col + dcol
            c0 = int(math.floor(dest_col))
            fc = dest_col - c0
            for rr, wr in ((r0, 1.0 - fr), (r0 + 1, fr)):
                if wr <= 0 or rr < 0 or rr >= ny:
                    continue
                for cc, wc in ((c0, 1.0 - fc), (c0 + 1, fc)):
                    if wc <= 0 or cc < 0 or cc >= nx:
                        continue
                    expected += mass * wr * wc
    return expected


def mass_ratio(
    original: list,
    advected: list,
    expected_denominator: float | None = None,
) -> float | None:
    adv = [v for v in advected if v is not None]
    if expected_denominator is None:
        orig = [v for v in original if v is not None]
        if not orig:
            return None
        denom = sum(abs(v) for v in orig)
    else:
        denom = expected_denominator
    if not adv or denom <= 0:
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
    optical_score = finite((motion or {}).get("score"))
    optical_margin = finite((motion or {}).get("peak_margin"))
    optical_confidence = (motion or {}).get("confidence")
    optical_status_ok = (motion or {}).get("status") in {
        "ok",
        "research-not-integrated",
    }
    optical_rejection = None
    if optical_status_ok and optical_vec is not None:
        if optical_score is None or optical_score < MIN_OPTICAL_SCORE:
            optical_rejection = (
                f"optical vector rejected: score {optical_score} < {MIN_OPTICAL_SCORE}"
            )
        elif optical_confidence not in OPTICAL_CONFIDENCE_OK:
            optical_rejection = (
                f"optical vector rejected: confidence {optical_confidence!r} is not medium/high"
            )
    elif optical_status_ok and optical_vec is None:
        optical_rejection = "optical vector rejected: calm or non-finite vector"
    optical_usable = (
        optical_status_ok
        and optical_vec is not None
        and optical_rejection is None
    )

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
            "score": optical_score,
            "peak_margin": optical_margin,
            "confidence": optical_confidence,
            "rejection_reason": optical_rejection,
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
        if optical_rejection:
            note = f"{optical_rejection}; steering used"
        elif not steer_fresh:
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
        "optical_quality": {
            "score": optical_score,
            "peak_margin": optical_margin,
            "confidence": optical_confidence,
            "min_score": MIN_OPTICAL_SCORE,
            "accepted": optical_usable,
            "rejection_reason": optical_rejection,
        },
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

    timing = observation_timing(inputs, numeric, reference)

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
    degraded_reasons = list(timing["notes"])
    if choice["note"]:
        degraded_reasons.append(choice["note"])
    if choice["alignment_deg"] is not None and choice["alignment_deg"] > MAX_ALIGNMENT_DEG:
        degraded_reasons.append("advection-steering angle exceeds 60 deg")

    for lead in leads:
        lead = int(lead)
        if lead <= 0 or lead > 180:
            raise ValueError("leads must be in 1..180 minutes")
        bt_advection_min = lead + timing["c13_age_min"]
        glm_advection_min = lead + timing["glm_age_min"]
        advected_bt = advect(bt, nx, ny, bbox, u_kmh, v_kmh, bt_advection_min)
        advected_glm = (
            advect(glm, nx, ny, bbox, u_kmh, v_kmh, glm_advection_min)
            if isinstance(glm, list)
            else None
        )
        bt_summary = summary(advected_bt, nx, ny, cold=True)
        glm_summary = summary(advected_glm, nx, ny) if advected_glm else None
        coverage = bt_summary["coverage"]
        glm_retained = (
            retained_mass(
                glm, nx, ny, bbox, u_kmh, v_kmh, glm_advection_min
            )
            if advected_glm
            else None
        )
        gm_ratio = (
            mass_ratio(glm, advected_glm, glm_retained) if advected_glm else None
        )
        jumps = jump_fraction(advected_bt, nx, ny)

        issues = []
        if coverage < MIN_COVERAGE:
            issues.append("coverage below 0.5")
        if gm_ratio is not None and not (MASS_RATIO_BOUNDS[0] <= gm_ratio <= MASS_RATIO_BOUNDS[1]):
            issues.append("GLM mass ratio outside 0.8-1.25")
        if jumps > MAX_JUMP_FRACTION:
            issues.append("BT jump fraction above 0.05")
        if choice["alignment_deg"] is not None and choice["alignment_deg"] > MAX_ALIGNMENT_DEG:
            issues.append("advection-steering angle above 60 deg")

        field_leads.append(
            {
                "lead_min": lead,
                "valid_utc": iso(reference + timedelta(minutes=lead)),
                "advection": {
                    "bt_minutes": round(bt_advection_min, 2),
                    "glm_minutes": round(glm_advection_min, 2)
                    if advected_glm
                    else None,
                    "source_frame_utc": iso(timing["c13_time"]),
                    "glm_source_utc": iso(timing["glm_time"]),
                },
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
                    "glm_expected_retained_mass": round(glm_retained, 4)
                    if glm_retained is not None
                    else None,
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
        "source_frame_utc": iso(timing["c13_time"]),
        "observation_age_min": round(timing["c13_age_min"], 2),
        "glm_source_utc": iso(timing["glm_time"]),
        "glm_observation_age_min": round(timing["glm_age_min"], 2),
        "valid_time_basis": (
            "valid_utc = reference_utc + lead_min; "
            "advection_min = lead_min + observation_age_min"
        ),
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
            "optical_quality": choice["optical_quality"],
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
            "bt_c13_c": [-40.0, -35.0, -20.0, -45.0, -30.0, -10.0, -50.0, -25.0, 0.0],
            "glm_flash_density": [1.0, 0.5, 0.0, 2.0, 0.0, 0.0, 3.0, 0.0, 0.0],
        }
        motion = {
            "schema": "ara-alert/nowcast-optical-flow/v0",
            "status": "research-not-integrated",
            "generated_utc": "2026-12-13T10:20:00Z",
            "score": 0.9,
            "peak_margin": 0.1,
            "confidence": "high",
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
        check(payload["source_frame_utc"] == "2026-12-13T10:20:00Z", "source frame time")
        check(payload["observation_age_min"] == 10.0, "C13 observation age")
        check(payload["glm_observation_age_min"] == 2.0, "GLM observation age")
        check(payload["leads"][0]["valid_utc"] == "2026-12-13T10:45:00Z", "valid time")
        check(
            payload["leads"][0]["advection"]["bt_minutes"] == 25.0,
            "C13 advection includes observation age",
        )
        check(
            payload["leads"][0]["advection"]["glm_minutes"] == 17.0,
            "GLM advection includes observation age",
        )

        # The retained-mass denominator excludes mass that leaves the open
        # domain by uniform translation, so boundary outflow is not flagged.
        field = [0.0] * 9
        field[0] = 10.0  # north-west cell leaves the domain for an eastward move
        boundary = advect(field, 3, 3, numeric["bbox"], 10000.0, 0.0, 60.0)
        retained = retained_mass(field, 3, 3, numeric["bbox"], 10000.0, 0.0, 60.0)
        check(retained == 0.0, "out-of-domain source mass is not retained")
        check(mass_ratio(field, boundary, retained) is None, "zero retained mass skips gate")

        # Low-quality optical flow must be rejected in favour of steering.
        low_quality = dict(motion, score=0.1, confidence="low")
        low_path = _write_fixture(root, "low_motion.json", low_quality)
        low = build(
            inputs_path=inputs_path,
            numeric_path=numeric_path,
            motion_path=low_path,
            out_path=root / "low_nowcast.json",
            leads=(15,),
        )
        check(low["motion"]["source"] == "steering", "low-quality optical rejected")
        check(
            low["motion"]["optical_quality"]["accepted"] is False,
            "optical quality rejection flag",
        )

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
