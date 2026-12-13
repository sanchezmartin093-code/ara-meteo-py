#!/usr/bin/env python3
"""Build a conservative, explicitly uncalibrated sectoral impact matrix.

Phase 3, Step 11 first version. It reads an existing MVP snapshot and maps the
hazard fields (rain, storm, wind_gust, hail_proxy, flash_flood) to four sectors:

    urban_flash_flood_raudales
    power_grid
    road_mobility
    outdoor_safety

Important limits:

* the sector rules are a transparent expert mapping, not a validated impact
  model;
* vulnerability comes from static OSM/DEM proxies (`sector_layers.json` and
  `raudal_susceptibility.json`), not from live feeder, traffic or event data;
* `demo_fallback` snapshots fail closed and produce no sector levels;
* it never changes `shadow_mode`, thresholds, CAP or public messages.

Inputs:
    datos/archive/snapshots/mvp_*.json (or --snapshot)
    datos/outputs/nowcast_inputs.json  (optional, for data_quality)

Output:
    datos/outputs/sectoral_impacts.json

Contract: ``ara-alert/sectoral-impacts/v1``.
See docs/SECTORAL_IMPACTS.md.

Usage:
    python3 scripts/build_sectoral_impacts.py
    python3 scripts/build_sectoral_impacts.py --snapshot datos/hindcast/snapshots/mvp_....json
    python3 scripts/build_sectoral_impacts.py --selftest
"""

from __future__ import annotations

import argparse
import gzip
import json
import math
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/sectoral-impacts/v1"
DEFAULT_SNAPSHOT_GLOB = ROOT / "datos" / "archive" / "snapshots"
DEFAULT_INPUTS = ROOT / "datos" / "outputs" / "nowcast_inputs.json"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "sectoral_impacts.json"
DEFAULT_SECTOR_LAYERS = ROOT / "datos" / "static" / "sector_layers.json"
DEFAULT_RAUDAL = ROOT / "datos" / "static" / "raudal_susceptibility.json"

TARGET = {"name": "Asunción", "lat": -25.282, "lon": -57.635}
LEVELS = ["informativo", "amarillo", "naranja", "rojo"]
LEVEL_RANK = {level: i for i, level in enumerate(LEVELS)}
LIFE_RISK_SECTORS = {"urban_flash_flood_raudales", "outdoor_safety"}

VULNERABILITY = {
    "urban_flash_flood_raudales": ("raudal", None),
    "power_grid": ("sector", "power_grid"),
    "road_mobility": ("sector", "road_mobility"),
    "outdoor_safety": ("sector", "outdoor_safety"),
}

SECTORS = [
    {
        "id": "urban_flash_flood_raudales",
        "name": "Drenaje urbano / raudales",
        "fields": ["flash_flood", "rain"],
        "life_risk": True,
    },
    {
        "id": "power_grid",
        "name": "Red eléctrica",
        "fields": ["wind_gust", "storm"],
        "life_risk": False,
    },
    {
        "id": "road_mobility",
        "name": "Movilidad / tránsito",
        "fields": ["rain", "flash_flood", "wind_gust"],
        "life_risk": False,
    },
    {
        "id": "outdoor_safety",
        "name": "Actividades al aire libre",
        "fields": ["storm", "wind_gust", "hail_proxy"],
        "life_risk": True,
    },
]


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


def rel_path(path: Path) -> str:
    try:
        return str(path.resolve().relative_to(ROOT))
    except ValueError:
        return str(path)


def load_json(path: Path) -> tuple[dict | None, str | None]:
    if not path.exists():
        return None, "missing"
    try:
        if path.suffix == ".gz":
            with gzip.open(path, "rt", encoding="utf-8") as handle:
                value = json.load(handle)
        else:
            value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return None, f"invalid: {exc}"
    if not isinstance(value, dict):
        return None, "invalid: top-level JSON is not an object"
    return value, None


def newest_snapshot(directory: Path) -> Path | None:
    if not directory.exists():
        return None
    files = sorted(
        path for path in directory.glob("mvp_*.json*")
        if path.suffix in {".json", ".gz"}
    )
    return files[-1] if files else None


def nearest_value(frame: dict, grid: dict, field: str, lat: float, lon: float) -> int | None:
    values = frame.get(field)
    if not isinstance(values, list):
        return None
    try:
        west, south, east, north = [float(v) for v in grid["bbox"]]
        nx, ny = int(grid["nx"]), int(grid["ny"])
    except (KeyError, TypeError, ValueError):
        return None
    dlon = (east - west) / (nx - 1) if nx > 1 else 0
    dlat = (north - south) / (ny - 1) if ny > 1 else 0
    if dlon <= 0 or dlat <= 0:
        return None
    col = min(max(int(round((lon - west) / dlon)), 0), nx - 1)
    row = min(max(int(round((north - lat) / dlat)), 0), ny - 1)
    idx = row * nx + col
    if idx < 0 or idx >= len(values):
        return None
    try:
        value = float(values[idx])
    except (TypeError, ValueError):
        return None
    if not math.isfinite(value):
        return None
    return int(round(max(0.0, min(100.0, value))))


def level_for(index: int | None) -> str:
    if index is None:
        return "informativo"
    if index >= 75:
        return "rojo"
    if index >= 55:
        return "naranja"
    if index >= 30:
        return "amarillo"
    return "informativo"


def nearest_weight(values, data: dict, lat: float, lon: float) -> float | None:
    if not isinstance(values, list):
        return None
    try:
        west, south, east, north = [float(v) for v in data["bbox"]]
        nx, ny = int(data["nx"]), int(data["ny"])
    except (KeyError, TypeError, ValueError):
        return None
    dlon = (east - west) / (nx - 1) if nx > 1 else 0
    dlat = (north - south) / (ny - 1) if ny > 1 else 0
    if dlon <= 0 or dlat <= 0:
        return None
    col = min(max(int(round((lon - west) / dlon)), 0), nx - 1)
    row = min(max(int(round((north - lat) / dlat)), 0), ny - 1)
    idx = row * nx + col
    if idx < 0 or idx >= len(values):
        return None
    try:
        value = float(values[idx])
    except (TypeError, ValueError):
        return None
    return value if math.isfinite(value) else None


def layer_weight(path: Path | None, layer: str | None, lat: float, lon: float) -> tuple[float | None, str | None]:
    if path is None:
        return None, None
    data, _ = load_json(path)
    if data is None:
        return None, None
    values = data.get("layers", {}).get(layer) if layer else data.get("weight")
    weight = nearest_weight(values, data, lat, lon)
    if weight is None:
        return None, None
    return max(0.0, min(1.0, weight)), rel_path(path) + (f"#{layer}" if layer else "")


def sector_eval(sector: dict, frame: dict, grid: dict, target: dict,
                vulnerability: float | None = None,
                vulnerability_layer: str | None = None) -> dict:
    sampled = {
        field: nearest_value(frame, grid, field, target["lat"], target["lon"])
        for field in sector["fields"]
    }
    available = [v for v in sampled.values() if v is not None]
    hazard_index = max(available) if available else None
    risk_index = (
        int(round(hazard_index * vulnerability))
        if hazard_index is not None and vulnerability is not None
        else None
    )
    level_index = risk_index if risk_index is not None else hazard_index
    level = level_for(level_index)
    if hazard_index is None:
        driver = "Sin campos de peligro disponibles para este sector."
    else:
        parts = [f"{field} {value}/100" for field, value in sampled.items() if value is not None]
        if vulnerability is not None:
            parts.append(f"vulnerabilidad {vulnerability:.2f}")
        driver = "; ".join(parts)
    return {
        "sector_id": sector["id"],
        "name": sector["name"],
        "level": level,
        "hazard_index": hazard_index,
        "vulnerability": round(vulnerability, 3) if vulnerability is not None else None,
        "risk_index": risk_index,
        "index": risk_index if risk_index is not None else hazard_index,
        "life_risk": sector["life_risk"],
        "driver": driver,
        "basis": "expert_defined_phase0_uncalibrated",
        "calibrated": False,
        "vulnerability_layer": vulnerability_layer,
        "vulnerability_status": "static_open_data" if vulnerability is not None else "not_available",
        "sampled_fields": sampled,
    }


def overall_level(sectors: dict) -> str:
    best = "informativo"
    for sector in sectors.values():
        if LEVEL_RANK[sector["level"]] > LEVEL_RANK[best]:
            best = sector["level"]
    return best


def insufficient(reason: str, snapshot_path: Path | None = None) -> dict:
    return {
        "schema": SCHEMA,
        "generated_utc": iso(utc_now()),
        "status": "insufficient_data",
        "reason": reason,
        "source": {"snapshot": rel_path(snapshot_path) if snapshot_path else None},
        "is_alert": False,
        "is_calibrated": False,
        "basis": "expert_defined_phase0_uncalibrated",
        "vulnerability_layer": None,
        "leads": [],
        "limitations": [
            "No sector levels were produced because the snapshot was demo/missing or had no frames.",
            "The matrix is uncalibrated and has no vulnerability layers.",
        ],
    }


def build(
    snapshot_path: Path | None = None,
    inputs_path: Path = DEFAULT_INPUTS,
    out_path: Path = DEFAULT_OUT,
    lat: float = TARGET["lat"],
    lon: float = TARGET["lon"],
    sector_layers_path: Path | None = DEFAULT_SECTOR_LAYERS,
    raudal_path: Path | None = DEFAULT_RAUDAL,
) -> dict:
    if snapshot_path is None:
        snapshot_path = newest_snapshot(DEFAULT_SNAPSHOT_GLOB)
    if snapshot_path is None:
        payload = insufficient("no MVP snapshot found")
        write_payload(out_path, payload)
        return payload

    snapshot, snap_err = load_json(snapshot_path)
    if snapshot is None:
        payload = insufficient(f"snapshot: {snap_err}", snapshot_path)
        write_payload(out_path, payload)
        return payload

    meta = snapshot.get("meta") or {}
    data_mode = str(meta.get("data_mode") or "unknown")
    if data_mode == "demo_fallback":
        payload = insufficient("snapshot is demo_fallback; sector levels fail closed", snapshot_path)
        write_payload(out_path, payload)
        return payload

    grid = snapshot.get("py_grid") or meta.get("py_grid")
    frames = snapshot.get("py_frames") or snapshot.get("frames")
    if not isinstance(grid, dict) or not isinstance(frames, dict) or not frames:
        payload = insufficient("snapshot has no py_grid/py_frames", snapshot_path)
        write_payload(out_path, payload)
        return payload

    snapshot_time = parse_utc(meta.get("generated_utc"))
    inputs, inputs_err = load_json(inputs_path)
    data_quality = None
    qc_match = False
    if inputs:
        reference = parse_utc(inputs.get("reference_utc"))
        if snapshot_time and reference:
            qc_match = abs((snapshot_time - reference).total_seconds()) <= 3600
        if qc_match:
            data_quality = inputs.get("data_quality") or {
                "status": inputs.get("status"),
                "sensor_mask": inputs.get("sensor_mask"),
                "quality_flags": inputs.get("quality_flags"),
            }

    vulnerability = {}
    vulnerability_refs = {}
    for sector_id, (kind, key) in VULNERABILITY.items():
        path = raudal_path if kind == "raudal" else sector_layers_path
        weight, ref = layer_weight(path, key, lat, lon)
        vulnerability[sector_id] = weight
        if ref:
            vulnerability_refs[sector_id] = ref

    leads = []
    for lead_key in sorted(frames, key=lambda value: float(value)):
        try:
            lead_h = float(lead_key)
        except ValueError:
            continue
        frame = frames[lead_key]
        if not isinstance(frame, dict):
            continue
        sector_map = {
            sector["id"]: sector_eval(
                sector,
                frame,
                grid,
                {"lat": lat, "lon": lon},
                vulnerability.get(sector["id"]),
                vulnerability_refs.get(sector["id"]),
            )
            for sector in SECTORS
        }
        mode = "live" if data_mode.startswith("live") else "hindcast" if data_mode.startswith("hindcast") else "other"
        qc_status = (data_quality or {}).get("status") if data_quality else None
        confidence = "medium" if mode == "live" and qc_status == "ok" else "low"
        for sector in sector_map.values():
            sector["confidence"] = confidence
        leads.append(
            {
                "lead_minutes": int(round(lead_h * 60)),
                "valid_utc": iso(snapshot_time + timedelta(hours=lead_h)) if snapshot_time else None,
                "civil_protection_level": overall_level(sector_map),
                "sectors": sector_map,
            }
        )

    if not leads:
        payload = insufficient("snapshot frames could not be parsed", snapshot_path)
        write_payload(out_path, payload)
        return payload

    mode = "live" if data_mode.startswith("live") else "hindcast" if data_mode.startswith("hindcast") else "other"
    qc_status = (data_quality or {}).get("status") if data_quality else None
    status = "ok" if mode == "live" and qc_status == "ok" else "degraded"
    payload = {
        "schema": SCHEMA,
        "generated_utc": iso(utc_now()),
        "status": status,
        "source": {
            "snapshot": rel_path(snapshot_path),
            "data_mode": data_mode,
            "generated_utc": iso(snapshot_time),
            "mode": mode,
        },
        "target": {"name": TARGET["name"], "lat": lat, "lon": lon},
        "is_alert": False,
        "is_calibrated": False,
        "basis": "expert_defined_phase0_uncalibrated",
        "vulnerability_layer": sorted(set(vulnerability_refs.values())) or None,
        "vulnerability_status": "static_open_data" if vulnerability_refs else "not_available",
        "aggregation": "max_sector_level_weighted_by_life_risk",
        "life_risk_sectors": sorted(LIFE_RISK_SECTORS),
        "data_quality": data_quality,
        "data_quality_match": qc_match,
        "leads": leads,
        "limitations": [
            "Vulnerability is a static open-data proxy (OSM/raudal), not a calibrated impact model.",
            "The sector levels are expert rules, not calibrated impact probabilities.",
            "The matrix uses a single target cell, not an areal polygon product.",
            "It is not an alert and does not change shadow_mode, thresholds, CAP or public messages.",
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

    def snapshot(data_mode: str, values: dict) -> dict:
        return {
            "meta": {"data_mode": data_mode, "generated_utc": "2026-12-13T10:30:00Z"},
            "py_grid": {"bbox": [-60, -30, -50, -20], "nx": 3, "ny": 3},
            "py_frames": {
                "0": values,
                "1": values,
            },
        }

    values = {
        "rain": [10, 20, 30, 40, 50, 60, 70, 80, 90],
        "storm": [0, 10, 20, 30, 40, 50, 60, 70, 80],
        "wind_gust": [0, 0, 0, 0, 80, 0, 0, 0, 0],
        "hail_proxy": [0, 0, 0, 0, 0, 0, 0, 0, 0],
        "flash_flood": [0, 0, 0, 0, 0, 0, 0, 0, 90],
    }
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        live_path = _write_fixture(root, "live.json", snapshot("live_gfs_gefs", values))
        payload = build(
            snapshot_path=live_path,
            inputs_path=root / "missing_inputs.json",
            out_path=root / "out.json",
            lat=-30.0,
            lon=-50.0,
        )
        check(payload["schema"] == SCHEMA, "schema")
        check(payload["status"] == "degraded", "live without qc is degraded")
        check(len(payload["leads"]) == 2, "leads")
        check(payload["leads"][0]["civil_protection_level"] == "rojo", "overall")
        sectors = payload["leads"][0]["sectors"]
        check(sectors["urban_flash_flood_raudales"]["level"] == "rojo", "raudal")
        check(sectors["power_grid"]["index"] == 80, "power")
        check(sectors["outdoor_safety"]["level"] in {"amarillo", "naranja", "rojo"}, "outdoor")
        check(payload["vulnerability_layer"] is None, "vulnerability null")
        check(payload["is_calibrated"] is False, "uncalibrated")

        demo_path = _write_fixture(root, "demo.json", snapshot("demo_fallback", values))
        demo = build(snapshot_path=demo_path, out_path=root / "demo_out.json")
        check(demo["status"] == "insufficient_data", "demo gate")
        check(demo["leads"] == [], "demo no leads")

        bad_path = _write_fixture(root, "bad.json", {"meta": {"data_mode": "live_gfs"}, "py_frames": {}})
        bad = build(snapshot_path=bad_path, out_path=root / "bad_out.json")
        check(bad["status"] == "insufficient_data", "no frames")

    print(f"selftest: OK ({checks} checks)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--snapshot", type=Path, default=None)
    parser.add_argument("--inputs", type=Path, default=DEFAULT_INPUTS)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--lat", type=float, default=TARGET["lat"])
    parser.add_argument("--lon", type=float, default=TARGET["lon"])
    parser.add_argument("--sector-layers", type=Path, default=DEFAULT_SECTOR_LAYERS)
    parser.add_argument("--raudal", type=Path, default=DEFAULT_RAUDAL)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        return selftest()

    try:
        payload = build(
            snapshot_path=args.snapshot,
            inputs_path=args.inputs,
            out_path=args.out,
            lat=args.lat,
            lon=args.lon,
            sector_layers_path=args.sector_layers,
            raudal_path=args.raudal,
        )
    except (OSError, ValueError) as exc:
        print(f"build_sectoral_impacts: {exc}", file=sys.stderr)
        return 1

    print(
        f"sectoral impacts: {payload['status']} | "
        f"{len(payload['leads'])} leads | "
        f"source {payload.get('source', {}).get('data_mode')}"
    )
    if payload["status"] == "insufficient_data":
        print(f"reason: {payload.get('reason')}")
    print(f"output: {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
