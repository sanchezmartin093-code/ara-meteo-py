#!/usr/bin/env python3
"""build_raudal_gran_asuncion.py — Priority street corridors for Gran Asunción.

Extends the street-level raudal diagnostic beyond the Mburicaó pilot with the
major-road network (motorway, trunk, primary, secondary) of Asunción and Gran
Asunción from the local OSM Paraguay extract. This is a *corridor proxy*: it
uses OSM geometry plus road-class defaults for width, slope and curve number,
not cadastral/drainage surveys. It is a diagnostic layer, never an official
warning and never consumed by the national `flash_flood` grid.

Outputs:
  datos/raudal/gran_asuncion_segments.geojson
  datos/raudal/gran_asuncion_manifest.json
  web/public/data/raudal_gran_asuncion_segments.geojson

Usage:
  python3 scripts/build_raudal_gran_asuncion.py
  python3 scripts/build_raudal_gran_asuncion.py --pbf /path/to/paraguay.osm.pbf
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import shutil
import subprocess
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT_DATA = ROOT / "datos" / "raudal"
OUT_WEB = ROOT / "web" / "public" / "data"
DEFAULT_PBF = (
    ROOT.parent.parent
    / "01_manuscritos"
    / "Raudales_AMA_PY"
    / "datos"
    / "raw"
    / "osm"
    / "paraguay-261212.osm.pbf"
)
DEFAULT_HYDRO = ROOT / "datos" / "static" / "raudal_hydro_gran_asuncion.json"

# Bounding box covers Asunción and the contiguous Gran Asunción municipalities.
BBOX = (-57.72, -25.47, -57.31, -25.15)
MAX_CHUNK_KM = 0.50
MIN_CHUNK_KM = 0.025
HIGHWAYS = ("motorway", "trunk", "primary", "secondary")

MUNICIPALITIES = [
    ("Asunción", -57.635, -25.282),
    ("Luque", -57.490, -25.240),
    ("San Lorenzo", -57.510, -25.340),
    ("Lambaré", -57.620, -25.340),
    ("Fernando de la Mora", -57.550, -25.320),
    ("Ñemby", -57.535, -25.394),
    ("Villa Elisa", -57.593, -25.367),
    ("Mariano Roque Alonso", -57.532, -25.210),
    ("Capiatá", -57.445, -25.355),
    ("Itauguá", -57.354, -25.388),
    ("Areguá", -57.384, -25.300),
    ("Limpio", -57.470, -25.180),
    ("J. Augusto Saldívar", -57.450, -25.450),
    ("San Antonio", -57.550, -25.420),
]

# Road-class corridor defaults (clearly labelled as proxy in properties).
ROAD_CLASS = {
    "motorway": {"width_m": 16.0, "slope_pct": 1.0, "cn": 84.0, "label": "autopista"},
    "trunk": {"width_m": 13.0, "slope_pct": 1.2, "cn": 83.0, "label": "troncal"},
    "primary": {"width_m": 11.0, "slope_pct": 1.4, "cn": 81.0, "label": "primaria"},
    "secondary": {"width_m": 9.0, "slope_pct": 1.6, "cn": 78.0, "label": "secundaria"},
}


def haversine_km(lon0: float, lat0: float, lon1: float, lat1: float) -> float:
    if lon0 == lon1 and lat0 == lat1:
        return 0.0
    mean_lat = math.radians((lat0 + lat1) / 2.0)
    dx = (lon1 - lon0) * math.cos(mean_lat) * 111.32
    dy = (lat1 - lat0) * 110.57
    return math.hypot(dx, dy)


def polyline_length_km(coords: list[list[float]]) -> float:
    return sum(
        haversine_km(a[0], a[1], b[0], b[1]) for a, b in zip(coords, coords[1:])
    )


def split_polyline(coords: list[list[float]], max_km: float = MAX_CHUNK_KM) -> list[list[list[float]]]:
    """Split a polyline into contiguous chunks no longer than max_km."""
    if len(coords) < 2:
        return []
    chunks: list[list[list[float]]] = []
    current = [coords[0]]
    current_km = 0.0
    for nxt in coords[1:]:
        prev = current[-1]
        seg = haversine_km(prev[0], prev[1], nxt[0], nxt[1])
        if current_km + seg > max_km and len(current) >= 2:
            chunks.append(current)
            current = [prev, nxt]
            current_km = seg
        else:
            current.append(nxt)
            current_km += seg
    if len(current) >= 2:
        chunks.append(current)
    return chunks


def nearest_municipality(lon: float, lat: float) -> str:
    return min(
        MUNICIPALITIES,
        key=lambda item: haversine_km(lon, lat, item[1], item[2]),
    )[0]


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def extract_roads(pbf: Path, tmp: Path) -> dict:
    if not pbf.exists():
        raise SystemExit(f"Missing OSM PBF: {pbf}")
    if not shutil.which("ogr2ogr"):
        raise SystemExit("ogr2ogr is required to read the OSM PBF")
    out = tmp / "gran_asuncion_highways.geojson"
    classes = ",".join(f"'{h}'" for h in HIGHWAYS)
    cmd = [
        "ogr2ogr",
        "-f",
        "GeoJSON",
        str(out),
        str(pbf),
        "lines",
        "-spat",
        str(BBOX[0]),
        str(BBOX[1]),
        str(BBOX[2]),
        str(BBOX[3]),
        "-where",
        f"highway IN ({classes})",
        "-select",
        "osm_id,name,highway",
    ]
    completed = subprocess.run(cmd, capture_output=True, text=True)
    if completed.returncode != 0:
        raise SystemExit(f"ogr2ogr failed: {completed.stderr.strip()}")
    return json.loads(out.read_text(encoding="utf-8"))


def sample_flat_grid(grid: dict | None, field: str, lon: float, lat: float) -> float | None:
    if not grid or field not in grid:
        return None
    try:
        nx = int(grid["nx"])
        ny = int(grid["ny"])
        w, s, e, n = [float(v) for v in grid["bbox"]]
    except (KeyError, TypeError, ValueError):
        return None
    if not (nx > 0 and ny > 0 and w <= lon <= e and s <= lat <= n):
        return None
    ix = min(nx - 1, max(0, int((lon - w) / ((e - w) / nx))))
    iy = min(ny - 1, max(0, int((n - lat) / ((n - s) / ny))))
    values = grid[field]
    if not isinstance(values, list) or iy * nx + ix >= len(values):
        return None
    raw = values[iy * nx + ix]
    if raw is None:
        return None
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return None
    return value if math.isfinite(value) else None


def build_features(roads: dict, hydro: dict | None = None) -> list[dict]:
    features = []
    seen_ids: dict[str, int] = {}
    for feature in roads.get("features", []):
        props = feature.get("properties") or {}
        highway = str(props.get("highway") or "")
        if highway not in ROAD_CLASS:
            continue
        geometry = feature.get("geometry") or {}
        coords = geometry.get("coordinates") or []
        if geometry.get("type") == "MultiLineString":
            parts = coords
        elif geometry.get("type") == "LineString":
            parts = [coords]
        else:
            continue
        osm_id = str(props.get("osm_id") or "")
        if not osm_id:
            continue
        name = str(props.get("name") or "").strip()
        spec = ROAD_CLASS[highway]
        part_idx = 0
        for line in parts:
            for chunk in split_polyline(line):
                length_km = polyline_length_km(chunk)
                if length_km < MIN_CHUNK_KM:
                    continue
                length_m = round(length_km * 1000.0, 1)
                mid_lon = (chunk[0][0] + chunk[-1][0]) / 2.0
                mid_lat = (chunk[0][1] + chunk[-1][1]) / 2.0
                municipality = nearest_municipality(mid_lon, mid_lat)
                # Capture corridor ~6x road width; 1 ha = 10,000 m2.
                width_m = spec["width_m"]
                base_area_ha = max(0.05, length_m * width_m * 6.0 / 10000.0)
                upstream_ha = sample_flat_grid(hydro, "flow_accum_ha", mid_lon, mid_lat)
                hand_m = sample_flat_grid(hydro, "hand_m", mid_lon, mid_lat)
                twi = sample_flat_grid(hydro, "twi", mid_lon, mid_lat)
                if upstream_ha is not None:
                    # Bounded D8 drainage-area factor (0.5..1.0 log scaling)
                    # relative to the road-class corridor proxy area.
                    hydro_factor = 0.5 + 0.5 * min(
                        1.0, max(0.0, math.log1p(max(0.0, upstream_ha)) / math.log1p(100.0))
                    )
                    area_ha = round(min(10.0, max(0.05, base_area_ha * hydro_factor)), 3)
                else:
                    hydro_factor = None
                    area_ha = round(base_area_ha, 3)
                base_id = f"osm_ga_{osm_id}"
                if base_id in seen_ids:
                    seen_ids[base_id] += 1
                    edge_id = f"{base_id}_{part_idx}"
                else:
                    seen_ids[base_id] = 0
                    edge_id = base_id
                part_idx += 1
                features.append(
                    {
                        "type": "Feature",
                        "geometry": {"type": "LineString", "coordinates": chunk},
                        "properties": {
                            "edge_id": edge_id,
                            "osm_id": osm_id,
                            "name": name,
                            "basin": f"Gran Asunción · {municipality} (corredor prioritario)",
                            "municipality": municipality,
                            "highway": highway,
                            "corridor_class": spec["label"],
                            "length_m": length_m,
                            "ancho_m": width_m,
                            "pendiente_pct": spec["slope_pct"],
                            "cn": spec["cn"],
                            "area_aportante_ha": area_ha,
                            "area_class_proxy_ha": round(base_area_ha, 3),
                            "upstream_area_ha": (
                                round(upstream_ha, 2) if upstream_ha is not None else None
                            ),
                            "hand_m": round(hand_m, 2) if hand_m is not None else None,
                            "twi": round(twi, 2) if twi is not None else None,
                            "hydro_factor": (
                                round(hydro_factor, 3) if hydro_factor is not None else None
                            ),
                            "hydro_source": (
                                "whitebox_srtm30_d8_100cell"
                                if hydro is not None
                                else None
                            ),
                            "population": 0,
                            "blocks": 0,
                            "schools": 0,
                            "health": 0,
                            "substations": 0,
                            "critical_facility": 0,
                            "data_quality": "corridor_class_proxy",
                            "diagnostic": True,
                        },
                    }
                )
    # Deterministic ordering by edge_id.
    features.sort(key=lambda item: item["properties"]["edge_id"])
    return features


def main() -> int:
    parser = argparse.ArgumentParser(description="Build Gran Asunción raudal corridors")
    parser.add_argument("--pbf", type=Path, default=DEFAULT_PBF)
    parser.add_argument("--hydro", type=Path, default=DEFAULT_HYDRO)
    args = parser.parse_args()
    pbf = args.pbf.resolve()
    hydro = None
    if args.hydro.exists():
        try:
            hydro = json.loads(args.hydro.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            hydro = None
    with tempfile.TemporaryDirectory() as tmp:
        roads = extract_roads(pbf, Path(tmp))
    features = build_features(roads, hydro)
    if not features:
        raise SystemExit("No Gran Asunción corridor segments were built")
    payload = {
        "type": "FeatureCollection",
        "features": features,
    }
    OUT_DATA.mkdir(parents=True, exist_ok=True)
    OUT_WEB.mkdir(parents=True, exist_ok=True)
    out_path = OUT_DATA / "gran_asuncion_segments.geojson"
    out_path.write_text(json.dumps(payload, ensure_ascii=False) + "\n", encoding="utf-8")
    shutil.copyfile(out_path, OUT_WEB / "raudal_gran_asuncion_segments.geojson")

    municipalities: dict[str, int] = {}
    for item in features:
        key = item["properties"]["municipality"]
        municipalities[key] = municipalities.get(key, 0) + 1
    manifest = {
        "product": "raudal_gran_asuncion_corridors",
        "schema_version": "1.0.0",
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "source": "OpenStreetMap Paraguay extract (Raudales_AMA_PY data)",
        "source_sha256": sha256(pbf),
        "bbox": list(BBOX),
        "highways": list(HIGHWAYS),
        "counts": {
            "segments": len(features),
            "municipalities": municipalities,
            "with_hydro": sum(
                1 for f in features if f["properties"].get("hand_m") is not None
            ),
        },
        "hydro_source": (
            "WhiteboxTools SRTM 30 m BreachDepressions/D8/HAND/TWI via raudal_hydro_gran_asuncion.json"
            if hydro is not None
            else None
        ),
        "crs": "EPSG:4326",
        "license": "ODbL-1.0 (OSM); SRTM public domain",
        "caveat": (
            "Priority-road corridor proxy for the 1D raudal diagnostic. Width, "
            "slope and curve number are road-class defaults; the contributing "
            "area uses a bounded D8 terrain factor, not a drainage cadastre. "
            "Not used by the national flash_flood grid and not a flood warning."
        ),
    }
    (OUT_DATA / "gran_asuncion_manifest.json").write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print(f"  ✓ {out_path.relative_to(ROOT)} ({len(features)} segments)")
    print(f"  ✓ {OUT_DATA / 'gran_asuncion_manifest.json'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
