#!/usr/bin/env python3
"""import_raudal_pilot.py — Port the Raudales_AMA_PY pilot layers into Ára Alert.

The Raudales project produced a street-level diagnostic layer for the Mburicaó
basin. This script converts the stable derived tables into GeoJSON assets that
the existing Svelte/MapLibre app can display under the `flash_flood` layer,
without changing the national hazard engine.

Outputs:
  datos/raudal/mburicao_segments.geojson
  datos/raudal/sen_critical_points.geojson
  datos/raudal/critical_facilities.geojson
  datos/raudal/pilot_manifest.json
  web/public/data/raudal_pilot_segments.geojson
  web/public/data/raudal_sen_points.geojson
  web/public/data/raudal_facilities.geojson

Usage:
  python3 scripts/import_raudal_pilot.py
  python3 scripts/import_raudal_pilot.py --source ../../01_manuscritos/Raudales_AMA_PY
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import shutil
import subprocess
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_SOURCE = ROOT.parent.parent / "01_manuscritos" / "Raudales_AMA_PY"
DATA_DIR = ROOT / "datos" / "raudal"
WEB_DIR = ROOT / "web" / "public" / "data"


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_csv(path: Path) -> list[dict]:
    with path.open("r", encoding="utf-8", newline="") as handle:
        return list(csv.DictReader(handle))


def number(value, fallback=None):
    try:
        return float(value)
    except (TypeError, ValueError):
        return fallback


def integer(value, fallback=0):
    try:
        return int(float(value))
    except (TypeError, ValueError):
        return fallback


def segments_geojson(source: Path) -> dict:
    rows = read_csv(source / "datos/processed/segmentos_viales_osm_cn.csv")
    features = []
    for row in rows:
        lon0, lat0 = number(row.get("lon_inicio")), number(row.get("lat_inicio"))
        lon1, lat1 = number(row.get("lon_fin")), number(row.get("lat_fin"))
        if None in (lon0, lat0, lon1, lat1):
            continue
        features.append({
            "type": "Feature",
            "geometry": {
                "type": "LineString",
                "coordinates": [[lon0, lat0], [lon1, lat1]],
            },
            "properties": {
                "edge_id": row.get("edge_id"),
                "basin": row.get("cuenca"),
                "length_m": number(row.get("longitud_m")),
                "population": number(row.get("poblacion_expuesta"), 0),
                "blocks": integer(row.get("n_manzanas")),
                "cn": number(row.get("cn")),
                "hand_m": number(row.get("hand_m")),
                "twi": number(row.get("twi")),
                "schools": integer(row.get("n_escuelas")),
                "health": integer(row.get("n_salud")),
                "substations": integer(row.get("n_subestaciones")),
                "critical_facility": integer(row.get("facilidad_critica")),
                "diagnostic": True,
            },
        })
    return {"type": "FeatureCollection", "features": features}


def sen_points_geojson(source: Path) -> dict:
    rows = read_csv(source / "datos/processed/puntos_criticos_sen_geocodificados.csv")
    features = []
    for row in rows:
        lon, lat = number(row.get("lon")), number(row.get("lat"))
        if lon is None or lat is None:
            continue
        features.append({
            "type": "Feature",
            "geometry": {"type": "Point", "coordinates": [lon, lat]},
            "properties": {
                "id": row.get("punto_id"),
                "name": row.get("interseccion"),
                "municipality": row.get("municipio"),
                "source": row.get("fuente"),
                "report_date": row.get("fecha_reporte"),
                "event_date": row.get("fecha_evento") or None,
                "coordinate_source": row.get("coord_fuente"),
                "precision_m": number(row.get("coord_precision_m")),
                "verified": row.get("verificado"),
                "diagnostic": True,
            },
        })
    return {"type": "FeatureCollection", "features": features}


def facility_point(geometry: dict) -> tuple[float, float] | None:
    if not geometry:
        return None
    if geometry.get("type") == "Point":
        coords = geometry.get("coordinates") or []
        return (float(coords[0]), float(coords[1])) if len(coords) >= 2 else None
    coords = geometry.get("coordinates") or []
    flat = []

    def collect(value):
        if isinstance(value, (list, tuple)) and len(value) == 2 and all(
            isinstance(item, (int, float)) for item in value
        ):
            flat.append((float(value[0]), float(value[1])))
        elif isinstance(value, (list, tuple)):
            for item in value:
                collect(item)

    collect(coords)
    if not flat:
        return None
    return (sum(p[0] for p in flat) / len(flat), sum(p[1] for p in flat) / len(flat))


def facilities_geojson(source: Path) -> dict:
    gpkg = source / "datos/raw/osm/servicios_criticos.gpkg"
    if not gpkg.exists():
        return {"type": "FeatureCollection", "features": []}
    features = []
    seen = set()
    with tempfile.TemporaryDirectory() as tmp:
        for layer in ("servicios_points", "servicios_polygons"):
            out = Path(tmp) / f"{layer}.geojson"
            completed = subprocess.run([
                "ogr2ogr", "-f", "GeoJSON", str(out), str(gpkg), layer,
            ], capture_output=True, text=True)
            if completed.returncode != 0:
                continue
            payload = json.loads(out.read_text(encoding="utf-8"))
            for feature in payload.get("features", []):
                props = feature.get("properties") or {}
                tags = props.get("other_tags") or ""
                amenity = props.get("amenity")
                if not amenity:
                    marker = '"amenity"=>"'
                    if marker in tags:
                        amenity = tags.split(marker, 1)[1].split('"', 1)[0]
                power = None
                marker = '"power"=>"'
                if marker in tags:
                    power = tags.split(marker, 1)[1].split('"', 1)[0]
                category = (
                    "education" if amenity in {"school", "kindergarten", "college", "university"}
                    else "health" if amenity in {"hospital", "clinic", "doctors"}
                    else "energy" if power == "substation"
                    else None
                )
                if not category:
                    continue
                point = facility_point(feature.get("geometry") or {})
                if point is None:
                    continue
                key = (round(point[0], 6), round(point[1], 6), category, props.get("name"))
                if key in seen:
                    continue
                seen.add(key)
                features.append({
                    "type": "Feature",
                    "geometry": {"type": "Point", "coordinates": [point[0], point[1]]},
                    "properties": {
                        "name": props.get("name"),
                        "category": category,
                        "diagnostic": True,
                    },
                })
    return {"type": "FeatureCollection", "features": features}


def crosswalk_csv(source: Path, target: Path) -> int:
    path = source / "datos/processed/eventos_puntos_crosswalk.csv"
    if not path.exists():
        target.write_text("event_id,punto_id,dist_km,barrio_match,match_metodo,confianza\n",
                          encoding="utf-8")
        return 0
    shutil.copyfile(path, target)
    return max(0, len(read_csv(target)))


def write_json(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n",
                   encoding="utf-8")
    tmp.replace(path)


def main() -> int:
    parser = argparse.ArgumentParser(description="Port Raudales pilot layers")
    parser.add_argument("--source", type=Path, default=DEFAULT_SOURCE)
    args = parser.parse_args()
    source = args.source.resolve()
    required = [
        source / "datos/processed/segmentos_viales_osm_cn.csv",
        source / "datos/processed/puntos_criticos_sen_geocodificados.csv",
    ]
    for path in required:
        if not path.exists():
            raise SystemExit(f"Missing source: {path}")

    segments = segments_geojson(source)
    points = sen_points_geojson(source)
    facilities = facilities_geojson(source)
    crosswalk_count = crosswalk_csv(source, DATA_DIR / "sen_event_crosswalk.csv")

    write_json(DATA_DIR / "mburicao_segments.geojson", segments)
    write_json(DATA_DIR / "sen_critical_points.geojson", points)
    write_json(DATA_DIR / "critical_facilities.geojson", facilities)
    write_json(WEB_DIR / "raudal_pilot_segments.geojson", segments)
    write_json(WEB_DIR / "raudal_sen_points.geojson", points)
    write_json(WEB_DIR / "raudal_facilities.geojson", facilities)

    manifest = {
        "product": "raudal_pilot_layers",
        "schema_version": "1.0.0",
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "source_project": "Raudales_AMA_PY",
        "source_path": "../Raudales_AMA_PY (sibling repository)",
        "source_files": {
            "segments": str(required[0].relative_to(source)),
            "segments_sha256": sha256(required[0]),
            "sen_points": str(required[1].relative_to(source)),
            "sen_points_sha256": sha256(required[1]),
        },
        "counts": {
            "segments": len(segments["features"]),
            "sen_points": len(points["features"]),
            "facilities": len(facilities["features"]),
            "event_crosswalk": crosswalk_count,
        },
        "crs": "EPSG:4326",
        "license": "ODbL-1.0 (OSM) and INE public information; derived diagnostic layer",
        "caveat": (
            "Street-level diagnostic layer for the Mburicaó pilot. It is not "
            "used by the national hazard engine and is not a flood warning."
        ),
    }
    write_json(DATA_DIR / "pilot_manifest.json", manifest)
    print(f"  ✓ segments: {manifest['counts']['segments']}")
    print(f"  ✓ SEN points: {manifest['counts']['sen_points']}")
    print(f"  ✓ facilities: {manifest['counts']['facilities']}")
    print(f"  ✓ event crosswalk: {manifest['counts']['event_crosswalk']}")
    print(f"  ✓ {DATA_DIR.relative_to(ROOT)}/pilot_manifest.json")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
