#!/usr/bin/env python3
"""Build the multisensor nowcast input state and explicit sensor mask.

Phase 1, Step 4 of the evolution plan: synchronise the latest artefacts,
measure freshness, expose a per-sensor mask and derive the physical features
that the deterministic nowcast needs. This is a **research/operations-prep
artifact**; it does not change alerts, `shadow_mode`, thresholds or the CAP
contract.

Inputs (latest artifacts, all optional):
    datos/archive/goes/goes19_products_latest.json
    datos/archive/goes/goes19_numeric_latest.json
    datos/archive/goes/goes19_motion_latest.json
    datos/archive/nwp/gfs_live_latest.json
    datos/archive/nwp/gefs_live_latest.json
    datos/archive/nwp/wrf_smn_latest.json
    datos/archive/nwp/ecmwf_open_latest.json
    datos/archive/surface/dmh_emas_*.json (two newest snapshots)
    datos/archive/surface/ombg_*.json (optional)

Output:
    datos/outputs/nowcast_inputs.json

Contract: ``ara-alert/nowcast-inputs/v1``. See docs/NOWCAST_INPUTS.md.

Usage:
    python3 scripts/build_nowcast_inputs.py
    python3 scripts/build_nowcast_inputs.py --now-utc 2026-12-13T10:30:00Z
    python3 scripts/build_nowcast_inputs.py --selftest
"""

from __future__ import annotations

import argparse
import json
import math
import re
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/nowcast-inputs/v1"

DEFAULT_GOES_PRODUCTS = ROOT / "datos" / "archive" / "goes" / "goes19_products_latest.json"
DEFAULT_GOES_NUMERIC = ROOT / "datos" / "archive" / "goes" / "goes19_numeric_latest.json"
DEFAULT_GOES_MOTION = ROOT / "datos" / "archive" / "goes" / "goes19_motion_latest.json"
DEFAULT_GFS = ROOT / "datos" / "archive" / "nwp" / "gfs_live_latest.json"
DEFAULT_GEFS = ROOT / "datos" / "archive" / "nwp" / "gefs_live_latest.json"
DEFAULT_WRF = ROOT / "datos" / "archive" / "nwp" / "wrf_smn_latest.json"
DEFAULT_ECMWF = ROOT / "datos" / "archive" / "nwp" / "ecmwf_open_latest.json"
DEFAULT_SURFACE_GLOB = ROOT / "datos" / "archive" / "surface"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "nowcast_inputs.json"

TARGET = {"name": "Asunción", "lat": -25.282, "lon": -57.635}

MAX_AGE_MIN = {
    # ABI scan start timestamps are ~10 min older than the NOAA S3 product
    # availability, and a skipped S3 refresh adds another cadence; 20 min
    # marked the nowcast insufficient_data while the product was healthy.
    "goes_c13": 30.0,
    "goes_glm": 10.0,
    "surface_dmh": 30.0,
    "surface_ombg": 90.0,
    "nwp_gfs": 12 * 60.0,
    "nwp_gefs": 12 * 60.0,
    "nwp_wrf": 6 * 60.0,
    "nwp_ecmwf": 18 * 60.0,
    "optical_flow": 30.0,
}

PRESSURE_MIN_HPA = 850.0
PRESSURE_MAX_HPA = 1050.0
PRESSURE_MAX_ABS_DELTA_HPA = 25.0


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


def iso(dt: datetime | None) -> str | None:
    if dt is None:
        return None
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_utc(value) -> datetime | None:
    if value is None:
        return None
    text = str(value).strip()
    if not text:
        return None
    text = text.replace("Z", "+00:00")
    text = re.sub(r"([+-]\d{2})(\d{2})$", r"\1:\2", text)
    try:
        dt = datetime.fromisoformat(text)
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def age_minutes(now: datetime, then: datetime | None) -> float | None:
    if then is None:
        return None
    return round((now - then).total_seconds() / 60.0, 2)


def load_json_value(path: Path) -> tuple[object | None, str | None]:
    if not path.exists():
        return None, "missing"
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return None, f"invalid: {exc}"
    return value, None


def load_json(path: Path) -> tuple[dict | None, str | None]:
    value, error = load_json_value(path)
    if error:
        return None, error
    if not isinstance(value, dict):
        return None, "invalid: top-level JSON is not an object"
    return value, None


def latest_ombg_row(path: Path) -> tuple[dict | None, str | None, str | None]:
    """Pick the newest Ambient Weather row from an OMBG archive file.

    OMBG files are JSON lists of rows with `dateutc` (epoch ms) and `date`
    (ISO-8601). Older fixtures used a single object with `timestamp_utc`.
    """
    raw, error = load_json_value(path)
    if error:
        return None, error, None
    if isinstance(raw, list):
        best = None
        best_dt = None
        for row in raw:
            if not isinstance(row, dict):
                continue
            row_dt = parse_utc(row.get("date"))
            dateutc = row.get("dateutc")
            if row_dt is None and isinstance(dateutc, (int, float)) and dateutc > 0:
                seconds = dateutc / 1000.0 if dateutc > 1e11 else float(dateutc)
                row_dt = datetime.fromtimestamp(seconds, tz=timezone.utc)
            if row_dt is not None and (best_dt is None or row_dt > best_dt):
                best, best_dt = row, row_dt
        if best is None:
            return None, "invalid: OMBG list has no timestamped rows", None
        return best, None, iso(best_dt)
    if isinstance(raw, dict):
        for key in ("timestamp_utc", "utc", "time", "fecha", "date"):
            if raw.get(key):
                return raw, None, str(raw.get(key))
        return raw, None, None
    return None, "invalid: OMBG top-level JSON must be an object or list", None


def rel_path(path: Path | None) -> str | None:
    if path is None:
        return None
    try:
        return str(path.resolve().relative_to(ROOT))
    except ValueError:
        return str(path)


def sensor_from_time(
    sensor_id: str,
    role: str,
    path: Path | None,
    last_utc,
    now: datetime,
    max_age_min: float,
    status_override: str | None = None,
    notes: list[str] | None = None,
) -> dict:
    last = parse_utc(last_utc)
    age = age_minutes(now, last)
    if path is None or not path.exists():
        status = "missing"
    elif status_override in {"invalid", "research"}:
        status = status_override
    elif last is None:
        status = "invalid"
    elif age is not None and age < -1.0:
        status = "invalid"
    elif age is not None and age > max_age_min:
        status = "stale"
    else:
        status = "ok"
    return {
        "id": sensor_id,
        "role": role,
        "path": rel_path(path) if path and path.exists() else None,
        "last_utc": iso(last),
        "age_min": age,
        "max_age_min": max_age_min,
        "status": status,
        "usable_for_alerts": status == "ok",
        "notes": notes or [],
    }


def file_stamp(path: Path) -> datetime | None:
    match = re.search(r"(\d{8})_(\d{6})Z", path.name)
    if not match:
        return None
    try:
        return datetime.strptime(
            match.group(1) + match.group(2), "%Y%m%d%H%M%S"
        ).replace(tzinfo=timezone.utc)
    except ValueError:
        return None


def files_before(directory: Path, pattern: str, now: datetime) -> list[Path]:
    """Only files whose timestamp is not in the future of the reference time.

    This prevents a pinned backtest time from silently reading a later archive
    file. Files without a parseable stamp are retained and let the content
    freshness check decide.
    """
    if not directory.exists():
        return []
    files = sorted(directory.glob(pattern))
    out = []
    for path in files:
        stamp = file_stamp(path)
        if stamp is None or stamp <= now + timedelta(minutes=1):
            out.append(path)
    return out


def latest_file(directory: Path, pattern: str, now: datetime) -> Path | None:
    files = files_before(directory, pattern, now)
    return files[-1] if files else None


def newest_two(
    directory: Path, pattern: str, now: datetime
) -> tuple[Path | None, Path | None]:
    files = files_before(directory, pattern, now)
    if not files:
        return None, None
    if len(files) == 1:
        return files[0], None
    return files[-1], files[-2]


def surface_quality(path: Path | None, now: datetime) -> dict:
    empty = {
        "status": "missing",
        "file_utc": None,
        "file_age_min": None,
        "n_stations": 0,
        "n_with_observation": 0,
        "n_fresh": 0,
        "n_stale": 0,
        "n_missing_time": 0,
        "station_age_p50_min": None,
        "station_age_max_min": None,
        "station_latest_utc": None,
        "station_latest_age_min": None,
    }
    if path is None or not path.exists():
        return empty
    data, error = load_json(path)
    if data is None:
        return {**empty, "status": "invalid", "error": error}

    file_utc = parse_utc((data.get("actualizado") or {}).get("utc"))
    file_age = age_minutes(now, file_utc)
    stations = data.get("estaciones") or {}
    ages = []
    observations = []
    n_with = 0
    n_missing = 0
    for station in stations.values():
        obs = station.get("ultima_observacion") or {}
        t = parse_utc((obs.get("fecha") or {}).get("utc"))
        if t is None:
            n_missing += 1
            continue
        n_with += 1
        observations.append(t)
        ages.append((now - t).total_seconds() / 60.0)

    ages.sort()
    n_fresh = sum(1 for a in ages if a <= MAX_AGE_MIN["surface_dmh"])
    n_stale = sum(1 for a in ages if a > MAX_AGE_MIN["surface_dmh"])
    median_age = ages[len(ages) // 2] if ages else None
    fresh_ratio = (n_fresh / n_with) if n_with else 0.0
    if file_age is not None and file_age < -1.0:
        status = "invalid"
    elif file_age is not None and file_age > MAX_AGE_MIN["surface_dmh"]:
        status = "stale"
    elif n_fresh == 0:
        status = "stale"
    elif n_fresh < 3 or fresh_ratio < 0.5 or (
        median_age is not None and median_age > MAX_AGE_MIN["surface_dmh"]
    ):
        status = "degraded"
    else:
        status = "ok"

    latest_station = max(observations) if observations else None
    return {
        "status": status,
        "file_utc": iso(file_utc),
        "file_age_min": file_age,
        "n_stations": len(stations),
        "n_with_observation": n_with,
        "n_fresh": n_fresh,
        "n_stale": n_stale,
        "n_missing_time": n_missing,
        "station_age_p50_min": round(median_age, 2) if median_age is not None else None,
        "station_age_max_min": round(max(ages), 2) if ages else None,
        "station_latest_utc": iso(latest_station),
        "station_latest_age_min": age_minutes(now, latest_station),
    }


def station_pressure(station: dict) -> float | None:
    obs = station.get("ultima_observacion") or {}
    for key in ("presion_qfe", "presion_qnh", "presion"):
        value = obs.get(key)
        if isinstance(value, dict):
            value = value.get("valor")
        try:
            number = float(value)
        except (TypeError, ValueError):
            continue
        if PRESSURE_MIN_HPA <= number <= PRESSURE_MAX_HPA:
            return number
    return None


def pressure_tendency(latest: Path | None, previous: Path | None, now: datetime) -> dict:
    base = {
        "status": "missing",
        "source": "dmh_emas",
        "method": "station pressure difference between two archived EMA snapshots",
        "s2_corrected": False,
        "n_pairs": 0,
        "max_gap_min": 120.0,
        "note": "Not S2-corrected; the wake-low detector in climate-core remains authoritative.",
    }
    if latest is None or previous is None:
        return {**base, "status": "insufficient_data"}

    latest_data, latest_err = load_json(latest)
    previous_data, previous_err = load_json(previous)
    if latest_data is None or previous_data is None:
        return {
            **base,
            "status": "invalid",
            "error": latest_err or previous_err,
        }

    latest_stations = latest_data.get("estaciones") or {}
    previous_stations = previous_data.get("estaciones") or {}
    pairs = []
    for sid, station in latest_stations.items():
        if sid not in previous_stations:
            continue
        obs_new = station.get("ultima_observacion") or {}
        obs_old = previous_stations[sid].get("ultima_observacion") or {}
        t_new = parse_utc((obs_new.get("fecha") or {}).get("utc"))
        t_old = parse_utc((obs_old.get("fecha") or {}).get("utc"))
        p_new = station_pressure(station)
        p_old = station_pressure(previous_stations[sid])
        if None in (t_new, t_old, p_new, p_old):
            continue
        dt_min = (t_new - t_old).total_seconds() / 60.0
        if dt_min <= 0 or dt_min > base["max_gap_min"]:
            continue
        delta = p_new - p_old
        if abs(delta) > PRESSURE_MAX_ABS_DELTA_HPA:
            continue
        pairs.append(
            {
                "station_id": sid,
                "name": ((station.get("metadatos") or {}).get("nombre") or sid),
                "delta_hpa": round(delta, 2),
                "delta_min": round(dt_min, 2),
                "rate_hpa_per_h": round(delta / (dt_min / 60.0), 2),
                "observed_utc": iso(t_new),
            }
        )

    if not pairs:
        return {**base, "status": "insufficient_data"}

    pairs.sort(key=lambda item: item["rate_hpa_per_h"])
    rates = [item["rate_hpa_per_h"] for item in pairs]
    return {
        **base,
        "status": "ok",
        "n_pairs": len(pairs),
        "min_rate_hpa_per_h": min(rates),
        "max_rate_hpa_per_h": max(rates),
        "largest_falls": pairs[:5],
    }


def nearest_grid_index(grid: dict, lat: float, lon: float) -> tuple[int, int, int, float, float]:
    west, south, east, north = [float(v) for v in grid["bbox"]]
    nx, ny = int(grid["nx"]), int(grid["ny"])
    dlon = (east - west) / (nx - 1)
    dlat = (north - south) / (ny - 1)
    col = min(max(int(round((lon - west) / dlon)), 0), nx - 1)
    row = min(max(int(round((north - lat) / dlat)), 0), ny - 1)
    cell_lat = north - row * dlat
    cell_lon = west + col * dlon
    return row, col, row * nx + col, cell_lat, cell_lon


def steering_feature(gfs: dict | None, target: dict, fresh: bool = True) -> dict:
    base = {
        "status": "missing",
        "source": "gfs_live_latest",
        "lead_h": 1,
        "available": False,
        "fresh": False,
        "u_kmh": None,
        "v_kmh": None,
        "speed_kmh": None,
        "dir_to_deg": None,
        "corfidi_available": None,
        "grid_cell": None,
    }
    if not gfs:
        return base
    grid = gfs.get("py_grid") or gfs.get("grid")
    frames = gfs.get("py_frames") or gfs.get("frames") or {}
    frame = frames.get("1")
    if not grid or not frame:
        return {**base, "status": "invalid"}
    try:
        row, col, idx, cell_lat, cell_lon = nearest_grid_index(
            grid, target["lat"], target["lon"]
        )
    except (KeyError, TypeError, ValueError):
        return {**base, "status": "invalid"}

    def field(name: str):
        values = frame.get(name)
        if not isinstance(values, list) or idx >= len(values):
            return None
        try:
            value = float(values[idx])
        except (TypeError, ValueError):
            return None
        return value if math.isfinite(value) else None

    # GFS writes corfidi_u/corfidi_v in m/s and corfidi_speed_kmh in km/h.
    # The output contract is km/h for both components.
    u_ms = field("corfidi_u")
    v_ms = field("corfidi_v")
    speed = field("corfidi_speed_kmh")
    direction = field("corfidi_dir_to_deg")
    corfidi_available = bool(frame.get("corfidi_available"))
    if u_ms is not None and v_ms is not None:
        u, v = u_ms * 3.6, v_ms * 3.6
        if speed is None:
            speed = math.hypot(u, v)
        if direction is None:
            direction = (math.degrees(math.atan2(u, v)) + 360.0) % 360.0
    else:
        # Fallback to the 850-300 hPa mean wind in m/s, clearly labelled by the
        # source of the components below.
        u, v = None, None
        u_ms = field("u_mean_850_300")
        v_ms = field("v_mean_850_300")
        if u_ms is not None and v_ms is not None:
            u, v = u_ms * 3.6, v_ms * 3.6
            speed = math.hypot(u, v)
            direction = (math.degrees(math.atan2(u, v)) + 360.0) % 360.0
    if u is None or v is None:
        return {
            **base,
            "status": "insufficient_data",
            "grid_cell": {"row": row, "col": col, "lat": round(cell_lat, 6), "lon": round(cell_lon, 6)},
        }
    return {
        "status": "ok",
        "source": "gfs_live_latest",
        "lead_h": 1,
        "available": True,
        "fresh": fresh,
        "u_kmh": round(u, 2),
        "v_kmh": round(v, 2),
        "speed_kmh": round(speed if speed is not None else math.hypot(u, v), 2),
        "dir_to_deg": round(direction, 1) if direction is not None else None,
        "corfidi_available": corfidi_available,
        "grid_cell": {"row": row, "col": col, "lat": round(cell_lat, 6), "lon": round(cell_lon, 6)},
    }


def build(
    now_utc: str | None = None,
    goes_products: Path = DEFAULT_GOES_PRODUCTS,
    goes_numeric: Path = DEFAULT_GOES_NUMERIC,
    goes_motion: Path = DEFAULT_GOES_MOTION,
    gfs_path: Path = DEFAULT_GFS,
    gefs_path: Path = DEFAULT_GEFS,
    wrf_path: Path = DEFAULT_WRF,
    ecmwf_path: Path = DEFAULT_ECMWF,
    surface_dir: Path = DEFAULT_SURFACE_GLOB,
    out_path: Path = DEFAULT_OUT,
) -> dict:
    now = parse_utc(now_utc) if now_utc else utc_now()
    if now is None:
        raise ValueError("--now-utc must be ISO-8601 UTC")

    products, products_err = load_json(goes_products)
    gfs, gfs_err = load_json(gfs_path)
    gefs, gefs_err = load_json(gefs_path)
    wrf, wrf_err = load_json(wrf_path)
    ecmwf, ecmwf_err = load_json(ecmwf_path)
    motion, motion_err = load_json(goes_motion)

    c13_utc = (products or {}).get("frame_utc")
    glm = (products or {}).get("glm") or {}
    glm_utc = (glm.get("window_utc") or {}).get("end")
    gfs_utc = (gfs or {}).get("cycle_utc")
    gefs_utc = (gefs or {}).get("cycle_utc")
    # WRF f006 is fetched after its cycle and is compared by valid time; using
    # cycle_utc marked the freshly fetched operational artifact stale on arrival.
    wrf_utc = (wrf or {}).get("valid_utc") or (wrf or {}).get("cycle_utc") or (wrf or {}).get("generated_utc")
    ecmwf_utc = (ecmwf or {}).get("cycle_utc")
    motion_utc = (motion or {}).get("generated_utc")

    sensors = {
        "goes_c13": sensor_from_time(
            "goes_c13", "satellite_ir", goes_products, c13_utc, now,
            MAX_AGE_MIN["goes_c13"],
            status_override="invalid" if products_err else None,
            notes=["ABI full-disk C13 scan; 10-min cadence over Paraguay."],
        ),
        "goes_glm": sensor_from_time(
            "goes_glm", "satellite_lightning", goes_products, glm_utc, now,
            MAX_AGE_MIN["goes_glm"],
            status_override="invalid" if (products_err or glm.get("flash_read_status") != "ok") else None,
            notes=["GLM-L2-LCFA records only; no gridded FED/MFA/TOE."],
        ),
        "nwp_gfs": sensor_from_time(
            "nwp_gfs", "nwp", gfs_path, gfs_utc, now,
            MAX_AGE_MIN["nwp_gfs"],
            status_override="invalid" if gfs_err else None,
            notes=["Deterministic 0.25 deg cycle."],
        ),
        "nwp_gefs": sensor_from_time(
            "nwp_gefs", "nwp_ensemble", gefs_path, gefs_utc, now,
            MAX_AGE_MIN["nwp_gefs"],
            status_override="invalid" if gefs_err else None,
            notes=["31-member 0.25 deg ensemble."],
        ),
        "nwp_wrf": sensor_from_time(
            "nwp_wrf", "nwp_regional", wrf_path, wrf_utc, now,
            MAX_AGE_MIN["nwp_wrf"],
            status_override="invalid" if wrf_err else None,
            notes=["WRF-SMN 4 km surface-only artifact."],
        ),
        "nwp_ecmwf": sensor_from_time(
            "nwp_ecmwf", "nwp_global", ecmwf_path, ecmwf_utc, now,
            MAX_AGE_MIN["nwp_ecmwf"],
            status_override="invalid" if ecmwf_err else None,
            notes=[
                "ECMWF IFS Open Data deterministic blend (10fg, msl, mucape) is applied by clima-server when valid time matches; it is not an ensemble member."
            ],
        ),
        "optical_flow": sensor_from_time(
            "optical_flow", "motion_research", goes_motion, motion_utc, now,
            MAX_AGE_MIN["optical_flow"],
            status_override="research" if not motion_err else "invalid",
            notes=["Research vector, not an alert trigger."],
        ),
    }

    latest_surface, previous_surface = newest_two(
        surface_dir, "dmh_emas_*.json", now
    )
    surface = surface_quality(latest_surface, now)
    sensors["surface_dmh"] = {
        "id": "surface_dmh",
        "role": "surface_stations",
        "path": rel_path(latest_surface) if latest_surface else None,
        "last_utc": surface.get("station_latest_utc"),
        "age_min": surface.get("station_latest_age_min"),
        "max_age_min": MAX_AGE_MIN["surface_dmh"],
        "status": surface.get("status", "missing"),
        "usable_for_alerts": surface.get("status") == "ok",
        "notes": [
            f"file age {surface.get('file_age_min')} min",
            f"{surface.get('n_fresh', 0)}/{surface.get('n_with_observation', 0)} fresh station observations within 30 min",
            f"median station age {surface.get('station_age_p50_min')} min",
        ],
    }

    if goes_numeric.exists():
        sensors["goes_c13"]["numeric_grid"] = rel_path(goes_numeric)
    else:
        sensors["goes_c13"]["numeric_grid"] = None

    for sensor_id, data in (
        ("nwp_gfs", gfs),
        ("nwp_gefs", gefs),
        ("nwp_ecmwf", ecmwf),
    ):
        if data and data.get("fetched_utc"):
            fetched = parse_utc(data.get("fetched_utc"))
            sensors[sensor_id]["fetched_utc"] = iso(fetched)
            sensors[sensor_id]["fetched_age_min"] = age_minutes(now, fetched)

    ombg = latest_file(surface_dir, "ombg_*.json", now)
    ombg_data, ombg_err, ombg_utc = (
        latest_ombg_row(ombg) if ombg else (None, "missing", None)
    )
    sensors["surface_ombg"] = sensor_from_time(
        "surface_ombg", "pressure_reference", ombg, ombg_utc, now,
        MAX_AGE_MIN["surface_ombg"],
        status_override="invalid" if ombg_err and ombg_err != "missing" else None,
        notes=["Single OMBG observatory, not a pressure network."],
    )

    pressure = pressure_tendency(latest_surface, previous_surface, now)
    steering = steering_feature(
        gfs, TARGET, fresh=sensors["nwp_gfs"]["status"] == "ok"
    )
    cooling = ((products or {}).get("cooling") or {})
    cooling_stats = (((products or {}).get("stats") or {}).get("cooling_rate_k_per_min") or {})
    cooling_available = cooling.get("status") == "ok" and (cooling_stats.get("n_valid") or 0) > 0
    glm_available = glm.get("flash_read_status") == "ok" and glm.get("flash_count_bbox") is not None

    mask = {
        "goes_c13": sensors["goes_c13"]["status"] == "ok",
        "goes_glm": sensors["goes_glm"]["status"] == "ok" and glm_available,
        "surface_dmh": sensors["surface_dmh"]["status"] == "ok",
        "surface_ombg": sensors["surface_ombg"]["status"] == "ok",
        "nwp_gfs": sensors["nwp_gfs"]["status"] == "ok",
        "nwp_gefs": sensors["nwp_gefs"]["status"] == "ok",
        "nwp_wrf": sensors["nwp_wrf"]["status"] == "ok",
        "nwp_ecmwf": sensors["nwp_ecmwf"]["status"] == "ok",
        "optical_flow": False,
    }

    essential = ("goes_c13", "goes_glm", "nwp_gfs")
    # Optical flow is research-only by design; its false mask is reported but it
    # must not make an otherwise fresh operational input state look degraded.
    status_sensors = [key for key in mask if key != "optical_flow"]
    if any(not mask[key] for key in essential):
        overall = "insufficient_data"
    elif not all(mask[key] for key in status_sensors):
        overall = "degraded"
    else:
        overall = "ok"

    flags = []
    for key, value in sensors.items():
        if value["status"] != "ok":
            flags.append(f"{key}_{value['status']}")
    if not cooling_available:
        flags.append("goes_cooling_unavailable")
    if pressure["status"] != "ok":
        flags.append(f"pressure_tendency_{pressure['status']}")
    if not glm_available:
        flags.append("glm_flash_density_unavailable")
    if sensors["surface_dmh"].get("status") == "stale":
        flags.append("surface_dmh_no_fresh_stations")
    if sensors["optical_flow"]["status"] == "research":
        flags.append("optical_flow_research_only")
    # Stable de-duplication: a sensor can be flagged by the generic loop and a
    # specific rule, but the consumer should see each reason once.
    flags = list(dict.fromkeys(flags))

    payload = {
        "schema": SCHEMA,
        "generated_utc": iso(now),
        "reference_utc": iso(now),
        "target": TARGET,
        "status": overall,
        "sensor_mask": mask,
        "sensors": sensors,
        "derived": {
            "cooling_rate": {
                "available": cooling_available,
                "fresh": sensors["goes_c13"]["status"] == "ok",
                "status": cooling.get("status"),
                "previous_frame_utc": cooling.get("previous_frame_utc"),
                "delta_t_minutes": cooling.get("delta_t_minutes"),
                "stats": cooling_stats,
                "source": "goes19_products_latest",
            },
            "glm": {
                "available": glm_available,
                "fresh": sensors["goes_glm"]["status"] == "ok",
                "status": glm.get("status"),
                "flash_read_status": glm.get("flash_read_status"),
                "window_utc": glm.get("window_utc"),
                "window_minutes": glm.get("window_minutes"),
                "time_alignment": glm.get("time_alignment"),
                "flash_count_total": glm.get("flash_count_total"),
                "flash_count_bbox": glm.get("flash_count_bbox"),
                "flash_rate_per_min_bbox": glm.get("flash_rate_per_min_bbox"),
                "gridded_products_available": {
                    "fed": False,
                    "mfa": False,
                    "toe": False,
                },
            },
            "pressure_tendency": pressure,
            "steering": steering,
            "surface_station_quality": surface,
        },
        "quality_flags": flags,
        "data_quality": {
            "status": overall,
            "reference_utc": iso(now),
            "sensor_mask": mask,
            "quality_flags": flags,
            "sufficient_for_nowcast": overall != "insufficient_data",
            "usable_for_alerts": overall == "ok",
        },
        "limitations": [
            "This artifact is not an alert and does not modify shadow_mode or thresholds.",
            "The optical-flow vector is research-only until the shadow evaluation.",
            "DMH EMA pressure differences are not S2-corrected; climate-core remains authoritative for the wake-low detector.",
            "GLM-L2-LCFA is records-only; gridded FED/MFA/TOE are unavailable.",
            "A missing sensor is marked missing; it is never imputed as calm or zero.",
        ],
    }

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(
        json.dumps(payload, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return payload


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
        now = "2026-12-13T10:30:00Z"
        products = {
            "frame_utc": "2026-12-13T10:20:00Z",
            "cooling": {"status": "ok", "previous_frame_utc": "2026-12-13T10:00:00Z", "delta_t_minutes": 20},
            "stats": {"cooling_rate_k_per_min": {"n_valid": 10}},
            "glm": {
                "status": "records_only",
                "flash_read_status": "ok",
                "window_utc": {"start": "2026-12-13T10:18:00Z", "end": "2026-12-13T10:20:00Z"},
                "window_minutes": 2,
                "time_alignment": {"offset_minutes": 10},
                "flash_count_total": 100,
                "flash_count_bbox": 20,
                "flash_rate_per_min_bbox": 10,
            },
        }
        gfs = {
            "cycle_utc": "2026-12-13T06:00:00Z",
            "py_grid": {"bbox": [-63.5, -28.5, -53.5, -19.0], "nx": 165, "ny": 165},
            "py_frames": {
                "1": {
                    "corfidi_available": True,
                    "corfidi_u": [10.0] * 27225,
                    "corfidi_v": [5.0] * 27225,
                    "corfidi_speed_kmh": [40.25] * 27225,
                    "corfidi_dir_to_deg": [63.4] * 27225,
                }
            },
        }
        gefs = {"cycle_utc": "2026-12-13T06:00:00Z"}
        wrf = {"cycle_utc": "2026-12-13T06:00:00Z"}
        ecmwf = {"cycle_utc": "2026-12-13T06:00:00Z"}
        motion = {"generated_utc": "2026-12-13T10:20:00Z", "status": "research-not-integrated"}

        surface = {
            "actualizado": {"utc": "2026-12-13T10:28:00+0000"},
            "estaciones": {
                "A": {
                    "metadatos": {"nombre": "A"},
                    "ultima_observacion": {
                        "fecha": {"utc": "2026-12-13T10:25:00+0000"},
                        "presion_qfe": {"valor": 1000.0},
                    },
                },
                "B": {
                    "metadatos": {"nombre": "B"},
                    "ultima_observacion": {
                        "fecha": {"utc": "2026-12-13T10:20:00+0000"},
                        "presion_qfe": {"valor": 1001.0},
                    },
                },
                "C": {
                    "metadatos": {"nombre": "C"},
                    "ultima_observacion": {
                        "fecha": {"utc": "2026-12-13T10:22:00+0000"},
                        "presion_qfe": {"valor": 1002.0},
                    },
                },
            },
        }
        previous = {
            "actualizado": {"utc": "2026-12-13T10:18:00+0000"},
            "estaciones": {
                "A": {
                    "metadatos": {"nombre": "A"},
                    "ultima_observacion": {
                        "fecha": {"utc": "2026-12-13T10:15:00+0000"},
                        "presion_qfe": {"valor": 1003.0},
                    },
                },
                "B": {
                    "metadatos": {"nombre": "B"},
                    "ultima_observacion": {
                        "fecha": {"utc": "2026-12-13T10:10:00+0000"},
                        "presion_qfe": {"valor": 1001.0},
                    },
                },
            },
        }

        paths = {
            "products": _write_fixture(root, "goes_products.json", products),
            "gfs": _write_fixture(root, "gfs.json", gfs),
            "gefs": _write_fixture(root, "gefs.json", gefs),
            "wrf": _write_fixture(root, "wrf.json", wrf),
            "ecmwf": _write_fixture(root, "ecmwf.json", ecmwf),
            "motion": _write_fixture(root, "motion.json", motion),
        }
        surface_dir = root / "surface"
        surface_dir.mkdir()
        (surface_dir / "dmh_emas_20261213_101800Z.json").write_text(json.dumps(previous), encoding="utf-8")
        (surface_dir / "dmh_emas_20261213_102800Z.json").write_text(json.dumps(surface), encoding="utf-8")
        (surface_dir / "ombg_20261213_102000Z.json").write_text(
            json.dumps(
                [
                    {
                        "dateutc": 1797157200000,
                        "date": "2026-12-13T10:20:00.000Z",
                        "baromrelin": 29.53,
                    }
                ]
            ),
            encoding="utf-8",
        )

        payload = build(
            now_utc=now,
            goes_products=paths["products"],
            goes_numeric=root / "missing_numeric.json",
            goes_motion=paths["motion"],
            gfs_path=paths["gfs"],
            gefs_path=paths["gefs"],
            wrf_path=paths["wrf"],
            ecmwf_path=paths["ecmwf"],
            surface_dir=surface_dir,
            out_path=root / "nowcast_inputs.json",
        )
        check(payload["schema"] == SCHEMA, "schema")
        check(payload["data_quality"]["status"] == payload["status"], "data quality")
        check(payload["sensor_mask"]["goes_c13"] is True, "c13")
        check(payload["sensor_mask"]["goes_glm"] is True, "glm")
        check(payload["sensor_mask"]["nwp_gfs"] is True, "gfs")
        check(payload["sensor_mask"]["surface_ombg"] is True, "ombg")
        check(payload["sensor_mask"]["optical_flow"] is False, "optical research")
        check(payload["derived"]["steering"]["status"] == "ok", "steering")
        check(payload["derived"]["steering"]["u_kmh"] == 36.0, "steering u")
        check(payload["derived"]["steering"]["v_kmh"] == 18.0, "steering v")
        check(payload["derived"]["pressure_tendency"]["status"] == "ok", "pressure")
        check(payload["derived"]["pressure_tendency"]["n_pairs"] == 2, "pressure pairs")
        check(payload["derived"]["cooling_rate"]["available"] is True, "cooling")
        check(payload["status"] == "ok", "fresh overall")

        # WRF f006 arrives after its cycle; freshness must use valid_utc.
        wrf_valid = {
            "cycle_utc": "2026-12-13T03:00:00Z",
            "valid_utc": "2026-12-13T10:00:00Z",
            "generated_utc": "2026-12-13T10:10:00Z",
        }
        wrf_valid_path = _write_fixture(root, "wrf_valid.json", wrf_valid)
        wrf_check = build(
            now_utc=now,
            goes_products=paths["products"],
            goes_numeric=root / "missing_numeric.json",
            goes_motion=paths["motion"],
            gfs_path=paths["gfs"],
            gefs_path=paths["gefs"],
            wrf_path=wrf_valid_path,
            ecmwf_path=paths["ecmwf"],
            surface_dir=surface_dir,
            out_path=root / "wrf_valid_inputs.json",
        )
        check(
            wrf_check["sensors"]["nwp_wrf"]["status"] == "ok",
            "wrf uses valid_utc",
        )
        check(wrf_check["sensor_mask"]["nwp_wrf"] is True, "wrf valid mask")

        # Missing GOES must make the state insufficient, never "calm".
        missing = build(
            now_utc=now,
            goes_products=root / "missing_products.json",
            goes_numeric=root / "missing_numeric.json",
            goes_motion=paths["motion"],
            gfs_path=paths["gfs"],
            gefs_path=paths["gefs"],
            wrf_path=paths["wrf"],
            ecmwf_path=paths["ecmwf"],
            surface_dir=surface_dir,
            out_path=root / "missing_inputs.json",
        )
        check(missing["status"] == "insufficient_data", "missing goes")
        check(missing["sensor_mask"]["goes_c13"] is False, "missing c13 mask")
        check("goes_c13_missing" in missing["quality_flags"], "missing flag")

        # A healthy ABI product picked up after a skipped S3 listing can be
        # 21-29 min behind the scan-start timestamp; it must remain usable.
        delayed_products = dict(products)
        delayed_products["frame_utc"] = "2026-12-13T10:02:00Z"
        delayed_path = _write_fixture(root, "goes_delayed_abi.json", delayed_products)
        delayed = build(
            now_utc=now,
            goes_products=delayed_path,
            goes_numeric=root / "missing_numeric.json",
            goes_motion=paths["motion"],
            gfs_path=paths["gfs"],
            gefs_path=paths["gefs"],
            wrf_path=paths["wrf"],
            ecmwf_path=paths["ecmwf"],
            surface_dir=surface_dir,
            out_path=root / "delayed_inputs.json",
        )
        check(delayed["sensors"]["goes_c13"]["status"] == "ok", "delayed abi fresh")
        check(delayed["sensor_mask"]["goes_c13"] is True, "delayed c13 mask")

        # Stale GLM must be flagged and not usable.
        stale_products = dict(products)
        stale_products["glm"] = dict(products["glm"])
        stale_products["glm"]["window_utc"] = {
            "start": "2026-12-13T09:00:00Z",
            "end": "2026-12-13T09:02:00Z",
        }
        stale_path = _write_fixture(root, "goes_stale.json", stale_products)
        stale = build(
            now_utc=now,
            goes_products=stale_path,
            goes_numeric=root / "missing_numeric.json",
            goes_motion=paths["motion"],
            gfs_path=paths["gfs"],
            gefs_path=paths["gefs"],
            wrf_path=paths["wrf"],
            ecmwf_path=paths["ecmwf"],
            surface_dir=surface_dir,
            out_path=root / "stale_inputs.json",
        )
        check(stale["sensor_mask"]["goes_glm"] is False, "stale glm mask")
        check("goes_glm_stale" in stale["quality_flags"], "stale glm flag")

        # A future timestamp is a labelling error, not a fresh sensor.
        future_products = dict(products)
        future_products["frame_utc"] = "2030-01-01T00:00:00Z"
        future_path = _write_fixture(root, "goes_future.json", future_products)
        future = build(
            now_utc=now,
            goes_products=future_path,
            goes_numeric=root / "missing_numeric.json",
            goes_motion=paths["motion"],
            gfs_path=paths["gfs"],
            gefs_path=paths["gefs"],
            wrf_path=paths["wrf"],
            ecmwf_path=paths["ecmwf"],
            surface_dir=surface_dir,
            out_path=root / "future_inputs.json",
        )
        check(future["sensors"]["goes_c13"]["status"] == "invalid", "future c13")
        check(future["sensor_mask"]["goes_c13"] is False, "future c13 mask")

    print(f"selftest: OK ({checks} checks)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--now-utc", default=None)
    parser.add_argument("--goes-products", type=Path, default=DEFAULT_GOES_PRODUCTS)
    parser.add_argument("--goes-numeric", type=Path, default=DEFAULT_GOES_NUMERIC)
    parser.add_argument("--goes-motion", type=Path, default=DEFAULT_GOES_MOTION)
    parser.add_argument("--gfs", type=Path, default=DEFAULT_GFS)
    parser.add_argument("--gefs", type=Path, default=DEFAULT_GEFS)
    parser.add_argument("--wrf", type=Path, default=DEFAULT_WRF)
    parser.add_argument("--ecmwf", type=Path, default=DEFAULT_ECMWF)
    parser.add_argument("--surface-dir", type=Path, default=DEFAULT_SURFACE_GLOB)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        return selftest()

    try:
        payload = build(
            now_utc=args.now_utc,
            goes_products=args.goes_products,
            goes_numeric=args.goes_numeric,
            goes_motion=args.goes_motion,
            gfs_path=args.gfs,
            gefs_path=args.gefs,
            wrf_path=args.wrf,
            ecmwf_path=args.ecmwf,
            surface_dir=args.surface_dir,
            out_path=args.out,
        )
    except (OSError, ValueError) as exc:
        print(f"build_nowcast_inputs: {exc}", file=sys.stderr)
        return 1

    enabled = [key for key, value in payload["sensor_mask"].items() if value]
    print(
        f"nowcast inputs: {payload['status']} | "
        f"{len(enabled)}/{len(payload['sensor_mask'])} sensors usable | "
        f"target {payload['target']['name']}"
    )
    print(f"output: {args.out}")
    if payload["quality_flags"]:
        print("flags: " + ", ".join(payload["quality_flags"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
