#!/usr/bin/env python3
"""Build the versioned 10 km verification-cell and subbasin-anchor catalog.

The catalog is derived from sources that already exist in the repository:

* the national 165 x 165 grid in ``config.yml``;
* department and district targets in ``web/src/lib/departments.js``;
* the public raudal anchors in ``web/src/lib/geo.js``;
* reference stations in ``datos/pws/stations.csv``;
* station coordinates in the tracked ``datos/hindcast/events.csv`` catalogue.

It never invents a hydrological polygon or a station. The raudal entries are
explicitly anchor points, not subbasin boundaries. A real subbasin polygon layer
must come from DEM/hydrography processing and a separate versioned release.

A verification cell is a 10 km x 10 km box centred on a target (the SAP
verification unit). The forecast value is sampled at the nearest cell of the
operational 165 x 165 (~6 km) grid; the box is not a display grid cell.

Usage:
    python3 scripts/build_verification_catalog.py
    python3 scripts/build_verification_catalog.py --out-dir /tmp/catalog
    python3 scripts/build_verification_catalog.py --selftest

Outputs (default ``datos/static/verification_catalog``):
    verification_cells.csv
    verification_cells.geojson
    subbasin_anchors.csv
    subbasin_anchors.geojson
    catalog_manifest.json

Contract: ``ara-alert/verification-catalog/v1``. See
``docs/VERIFICATION_CATALOG.md``.
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import math
import re
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/verification-catalog/v1"
CATALOG_ID = "ara-alert-verification-catalog-v1"

DEFAULT_OUT_DIR = ROOT / "datos" / "static" / "verification_catalog"
DEFAULT_CONFIG = ROOT / "config.yml"
DEFAULT_DEPARTMENTS_JS = ROOT / "web" / "src" / "lib" / "departments.js"
DEFAULT_GEO_JS = ROOT / "web" / "src" / "lib" / "geo.js"
DEFAULT_PWS = ROOT / "datos" / "pws" / "stations.csv"
DEFAULT_EVENTS = ROOT / "datos" / "hindcast" / "events.csv"

KM_PER_DEG_LAT = 110.57
KM_PER_DEG_LON_EQUATOR = 111.32
CELL_SIZE_KM = 10.0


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


def parse_grid_text(text: str) -> dict:
    bbox_match = re.search(r"^\s*bbox:\s*\[([^\]]+)\]", text, re.MULTILINE)
    grid_match = re.search(
        r"grid:\s*\{\s*nx:\s*(\d+)\s*,\s*ny:\s*(\d+)\s*\}", text
    )
    if not bbox_match or not grid_match:
        raise ValueError("config.yml must contain a bbox and a grid {nx, ny}")
    try:
        bbox = [float(part.strip()) for part in bbox_match.group(1).split(",")]
    except ValueError as exc:
        raise ValueError(f"invalid bbox in config.yml: {bbox_match.group(1)}") from exc
    if len(bbox) != 4:
        raise ValueError(f"bbox must have four values, got {len(bbox)}")
    west, south, east, north = bbox
    nx, ny = int(grid_match.group(1)), int(grid_match.group(2))
    if nx < 2 or ny < 2:
        raise ValueError("grid nx/ny must be >= 2")
    if not (east > west and north > south):
        raise ValueError("bbox must satisfy east > west and north > south")
    return {
        "bbox": [west, south, east, north],
        "west": west,
        "south": south,
        "east": east,
        "north": north,
        "nx": nx,
        "ny": ny,
        "dlon": (east - west) / (nx - 1),
        "dlat": (north - south) / (ny - 1),
    }


def parse_grid(path: Path) -> dict:
    return parse_grid_text(path.read_text(encoding="utf-8"))


def verification_cell_id(lat: float, lon: float) -> str:
    """Stable human-readable ID at 3 decimals (~100 m), hemisphere encoded."""
    ns = "S" if lat < 0 else "N"
    ew = "W" if lon < 0 else "E"
    return f"vc10km_{ns}{abs(lat):.3f}_{ew}{abs(lon):.3f}"


def _js_const_block(text: str, const: str) -> str:
    match = re.search(
        rf"export\s+const\s+{re.escape(const)}\s*=\s*\[(.*?)\];",
        text,
        re.DOTALL,
    )
    if not match:
        raise ValueError(f"could not find `export const {const}`")
    return match.group(1)


def parse_js_objects(block: str) -> list[dict]:
    """Parse the simple `{ key: "value", lat: -25.2 }` literals used by the web app."""
    objects = []
    for body in re.findall(r"\{([^{}]*)\}", block, re.DOTALL):
        strings = dict(re.findall(r"(\w+)\s*:\s*\"([^\"]*)\"", body))
        numbers = dict(
            (key, float(value))
            for key, value in re.findall(
                r"(\w+)\s*:\s*(-?\d+(?:\.\d+)?)", body
            )
        )
        if "id" not in strings:
            continue
        merged = {**strings, **numbers}
        objects.append(merged)
    return objects


def parse_js_targets(
    path: Path,
    const: str,
    prefix: str,
    role: str,
    name_key: str = "name",
) -> list[dict]:
    text = path.read_text(encoding="utf-8")
    objects = parse_js_objects(_js_const_block(text, const))
    targets = []
    for obj in objects:
        lat = obj.get("lat")
        lon = obj.get("lon")
        if lat is None or lon is None:
            continue
        targets.append(
            {
                "target_id": f"{prefix}:{obj['id']}",
                "name": obj.get(name_key, obj["id"]),
                "lat": float(lat),
                "lon": float(lon),
                "role": role,
                "source": rel(path),
            }
        )
    return targets


def parse_pws(path: Path) -> list[dict]:
    if not path.exists():
        return []
    targets = []
    with path.open("r", encoding="utf-8-sig", newline="") as fh:
        for row in csv.DictReader(fh):
            station_id = (row.get("station_id") or "").strip()
            if not station_id or station_id.startswith("PWS-EXAMPLE"):
                continue
            if (row.get("status") or "").strip() != "reference":
                continue
            try:
                lat = float(row["lat"])
                lon = float(row["lon"])
            except (KeyError, TypeError, ValueError):
                continue
            targets.append(
                {
                    "target_id": f"station:{station_id}",
                    "name": (row.get("name") or station_id).strip(),
                    "lat": lat,
                    "lon": lon,
                    "role": "station",
                    "source": rel(path),
                }
            )
    return targets


def parse_events(path: Path) -> list[dict]:
    """Use the tracked event catalogue for station coordinates.

    ``datos/hindcast/observations.csv`` is a generated, gitignored artifact. The
    event catalogue is tracked, so the catalog remains reproducible in a fresh
    clone. Only the station identity and coordinates are read; no event outcome
    is used.
    """
    if not path.exists():
        return []
    seen: dict[str, dict] = {}
    with path.open("r", encoding="utf-8-sig", newline="") as fh:
        for row in csv.DictReader(fh):
            station_id = (row.get("station_id") or "").strip()
            if not station_id or station_id in seen:
                continue
            try:
                lat = float(row["lat"])
                lon = float(row["lon"])
            except (KeyError, TypeError, ValueError):
                continue
            seen[station_id] = {
                "target_id": f"station:{station_id}",
                "name": station_id,
                "lat": lat,
                "lon": lon,
                "role": "station",
                "source": rel(path),
            }
    return list(seen.values())


def nearest_grid_cell(grid: dict, lat: float, lon: float) -> dict:
    if not (
        grid["west"] <= lon <= grid["east"]
        and grid["south"] <= lat <= grid["north"]
    ):
        raise ValueError(f"target outside grid bbox: lat={lat}, lon={lon}")
    col = int(round((lon - grid["west"]) / grid["dlon"]))
    row = int(round((grid["north"] - lat) / grid["dlat"]))
    col = min(max(col, 0), grid["nx"] - 1)
    row = min(max(row, 0), grid["ny"] - 1)
    cell_lat = grid["north"] - row * grid["dlat"]
    cell_lon = grid["west"] + col * grid["dlon"]
    km_lon = grid["dlon"] * KM_PER_DEG_LON_EQUATOR * math.cos(math.radians(lat))
    km_lat = grid["dlat"] * KM_PER_DEG_LAT
    return {
        "row": row,
        "col": col,
        "lat": round(cell_lat, 6),
        "lon": round(cell_lon, 6),
        "cell_km_lon": round(km_lon, 3),
        "cell_km_lat": round(km_lat, 3),
    }


def box_around(lat: float, lon: float, size_km: float = CELL_SIZE_KM) -> dict:
    half = size_km / 2.0
    half_lat = half / KM_PER_DEG_LAT
    cos_lat = max(math.cos(math.radians(lat)), 1e-6)
    half_lon = half / (KM_PER_DEG_LON_EQUATOR * cos_lat)
    return {
        "west": round(lon - half_lon, 6),
        "south": round(lat - half_lat, 6),
        "east": round(lon + half_lon, 6),
        "north": round(lat + half_lat, 6),
    }


def merge_targets(targets: list[dict]) -> list[dict]:
    """One row per 10 km cell; nearby named targets share a cell."""
    buckets: dict[str, list[dict]] = {}
    for target in targets:
        cid = verification_cell_id(target["lat"], target["lon"])
        buckets.setdefault(cid, []).append(target)

    cells = []
    for cid in sorted(buckets):
        group = sorted(buckets[cid], key=lambda item: item["target_id"])
        primary = group[0]
        # All targets in a 3-decimal bucket are within ~100 m; the primary
        # coordinate keeps the cell reproducible and easy to audit.
        cells.append(
            {
                "verification_cell_id": cid,
                "primary_target_id": primary["target_id"],
                "target_ids": [item["target_id"] for item in group],
                "names": [item["name"] for item in group],
                "roles": sorted({item["role"] for item in group}),
                "sources": sorted({item["source"] for item in group}),
                "lat": round(primary["lat"], 6),
                "lon": round(primary["lon"], 6),
            }
        )
    return cells


def build_cell_rows(grid: dict, targets: list[dict]) -> list[dict]:
    rows = []
    for cell in merge_targets(targets):
        box = box_around(cell["lat"], cell["lon"])
        nearest = nearest_grid_cell(grid, cell["lat"], cell["lon"])
        rows.append(
            {
                "verification_cell_id": cell["verification_cell_id"],
                "primary_target_id": cell["primary_target_id"],
                "target_ids": ";".join(cell["target_ids"]),
                "names": " | ".join(cell["names"]),
                "roles": ";".join(cell["roles"]),
                "sources": ";".join(cell["sources"]),
                "target_count": len(cell["target_ids"]),
                "lat": f"{cell['lat']:.6f}",
                "lon": f"{cell['lon']:.6f}",
                "box_west": f"{box['west']:.6f}",
                "box_south": f"{box['south']:.6f}",
                "box_east": f"{box['east']:.6f}",
                "box_north": f"{box['north']:.6f}",
                "grid_row": nearest["row"],
                "grid_col": nearest["col"],
                "grid_lat": f"{nearest['lat']:.6f}",
                "grid_lon": f"{nearest['lon']:.6f}",
                "grid_cell_km_lon": f"{nearest['cell_km_lon']:.3f}",
                "grid_cell_km_lat": f"{nearest['cell_km_lat']:.3f}",
            }
        )
    return rows


def cell_feature(row: dict) -> dict:
    west = float(row["box_west"])
    south = float(row["box_south"])
    east = float(row["box_east"])
    north = float(row["box_north"])
    return {
        "type": "Feature",
        "geometry": {
            "type": "Polygon",
            "coordinates": [
                [
                    [west, south],
                    [east, south],
                    [east, north],
                    [west, north],
                    [west, south],
                ]
            ],
        },
        "properties": {
            "verification_cell_id": row["verification_cell_id"],
            "primary_target_id": row["primary_target_id"],
            "target_ids": row["target_ids"].split(";"),
            "names": row["names"].split(" | "),
            "roles": row["roles"].split(";"),
            "lat": float(row["lat"]),
            "lon": float(row["lon"]),
            "grid_row": int(row["grid_row"]),
            "grid_col": int(row["grid_col"]),
        },
    }


def subbasin_sort_key(item: dict) -> tuple[str, int]:
    """Orden natural por ID de ancla (R1, R2, ..., R10, ...), no lexicográfico."""
    subbasin_id = item["target_id"].split(":", 1)[1]
    match = re.match(r"^([A-Za-z]+)(\d+)$", subbasin_id)
    if match:
        return (match.group(1), int(match.group(2)))
    return (subbasin_id, 0)


def subbasin_rows(hotspots: list[dict], cells: list[dict]) -> list[dict]:
    by_target = {}
    for row in cells:
        for target_id in row["target_ids"].split(";"):
            by_target[target_id] = row["verification_cell_id"]
    rows = []
    for hotspot in sorted(hotspots, key=subbasin_sort_key):
        subbasin_id = hotspot["target_id"].split(":", 1)[1]
        rows.append(
            {
                "subbasin_id": subbasin_id,
                "name": hotspot["name"],
                "lon": f"{hotspot['lon']:.6f}",
                "lat": f"{hotspot['lat']:.6f}",
                "verification_cell_id": by_target[hotspot["target_id"]],
                "geometry_type": "anchor_point",
                "status": "provisional_anchor_not_hydrological_polygon",
                "source": hotspot["source"],
                "notes": "Public raudal anchor; replace with a DEM/hydrography polygon before areal subbasin claims.",
            }
        )
    return rows


def write_csv(path: Path, fieldnames: list[str], rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(
            fh, fieldnames=fieldnames, lineterminator="\n", extrasaction="ignore"
        )
        writer.writeheader()
        writer.writerows(rows)


def write_json(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )


def build(
    out_dir: Path = DEFAULT_OUT_DIR,
    config_path: Path = DEFAULT_CONFIG,
    departments_js: Path = DEFAULT_DEPARTMENTS_JS,
    geo_js: Path = DEFAULT_GEO_JS,
    pws_path: Path = DEFAULT_PWS,
    events_path: Path = DEFAULT_EVENTS,
    generated_utc: str | None = None,
) -> dict:
    grid = parse_grid(config_path)
    targets: list[dict] = []
    targets.extend(
        parse_js_targets(
            departments_js, "PY_DEPARTMENTS", "dept", "department", "name"
        )
    )
    targets.extend(
        parse_js_targets(
            departments_js, "PY_DISTRICTS", "district", "district", "label"
        )
    )
    hotspots = parse_js_targets(
        geo_js, "PY_RAUDAL_HOTSPOTS", "subbasin", "subbasin_anchor", "name"
    )
    targets.extend(hotspots)
    targets.extend(parse_pws(pws_path))
    targets.extend(parse_events(events_path))

    # Deduplicate identical target_ids while preserving the first source.
    deduped: dict[str, dict] = {}
    for target in targets:
        deduped.setdefault(target["target_id"], target)
    targets = list(deduped.values())

    cells = build_cell_rows(grid, targets)
    subbasins = subbasin_rows(hotspots, cells)

    cell_csv = out_dir / "verification_cells.csv"
    cell_geojson = out_dir / "verification_cells.geojson"
    sub_csv = out_dir / "subbasin_anchors.csv"
    sub_geojson = out_dir / "subbasin_anchors.geojson"
    manifest_path = out_dir / "catalog_manifest.json"

    cell_fields = [
        "verification_cell_id",
        "primary_target_id",
        "target_ids",
        "names",
        "roles",
        "sources",
        "target_count",
        "lat",
        "lon",
        "box_west",
        "box_south",
        "box_east",
        "box_north",
        "grid_row",
        "grid_col",
        "grid_lat",
        "grid_lon",
        "grid_cell_km_lon",
        "grid_cell_km_lat",
    ]
    sub_fields = [
        "subbasin_id",
        "name",
        "lon",
        "lat",
        "verification_cell_id",
        "geometry_type",
        "status",
        "source",
        "notes",
    ]

    write_csv(cell_csv, cell_fields, cells)
    write_json(
        cell_geojson,
        {
            "type": "FeatureCollection",
            "name": "ara_alert_verification_cells_10km",
            "features": [cell_feature(row) for row in cells],
        },
    )
    write_csv(sub_csv, sub_fields, subbasins)
    write_json(
        sub_geojson,
        {
            "type": "FeatureCollection",
            "name": "ara_alert_subbasin_anchors",
            "features": [
                {
                    "type": "Feature",
                    "geometry": {
                        "type": "Point",
                        "coordinates": [float(row["lon"]), float(row["lat"])],
                    },
                    "properties": {
                        "subbasin_id": row["subbasin_id"],
                        "name": row["name"],
                        "verification_cell_id": row["verification_cell_id"],
                        "geometry_type": row["geometry_type"],
                        "status": row["status"],
                        "source": row["source"],
                    },
                }
                for row in subbasins
            ],
        },
    )

    source_paths = [
        (config_path, "grid and bbox"),
        (departments_js, "department and district targets"),
        (geo_js, "raudal anchors"),
        (pws_path, "reference stations"),
        (events_path, "station coordinates from the event catalogue"),
    ]
    sources = [
        {"path": rel(path), "role": role, "sha256": sha256_file(path)}
        for path, role in source_paths
    ]

    manifest = {
        "schema": SCHEMA,
        "catalog_id": CATALOG_ID,
        "generated_utc": generated_utc or utc_now(),
        "grid": {
            "bbox": grid["bbox"],
            "nx": grid["nx"],
            "ny": grid["ny"],
            "dlon": round(grid["dlon"], 9),
            "dlat": round(grid["dlat"], 9),
            "row_order": "north to south; column order west to east",
            "display_cell_km_lon_at_25S": round(
                grid["dlon"] * KM_PER_DEG_LON_EQUATOR * math.cos(math.radians(-25.0)),
                3,
            ),
            "display_cell_km_lat": round(grid["dlat"] * KM_PER_DEG_LAT, 3),
        },
        "id_rules": {
            "verification_cell": "vc10km_<N|S><abs(lat):.3f>_<E|W><abs(lon):.3f>",
            "subbasin": f"R1..R{len(subbasins)} (public raudal anchors)",
        },
        "sources": sources,
        "counts": {
            "targets": len(targets),
            "verification_cells": len(cells),
            "subbasin_anchors": len(subbasins),
        },
        "outputs": {
            "verification_cells_csv": {
                "path": rel(cell_csv),
                "sha256": sha256_file(cell_csv),
                "rows": len(cells),
            },
            "verification_cells_geojson": {
                "path": rel(cell_geojson),
                "sha256": sha256_file(cell_geojson),
                "features": len(cells),
            },
            "subbasin_anchors_csv": {
                "path": rel(sub_csv),
                "sha256": sha256_file(sub_csv),
                "rows": len(subbasins),
            },
            "subbasin_anchors_geojson": {
                "path": rel(sub_geojson),
                "sha256": sha256_file(sub_geojson),
                "features": len(subbasins),
            },
        },
        "limitations": [
            "A verification cell is a 10 km x 10 km box for scoring, not a storm polygon or a display grid cell.",
            "The forecast sample is the nearest 165 x 165 grid cell (~6 km); the catalog does not interpolate.",
            "The subbasin entries are public raudal anchor points, not hydrological polygons; areal subbasin claims require a DEM/hydrography layer.",
            "Department and district coordinates come from the web target list and are approximate labels, not administrative centroids.",
            "Nearby named targets can share one 10 km cell; target_ids preserves all aliases.",
        ],
    }
    write_json(manifest_path, manifest)
    return manifest


def selftest() -> int:
    checks = 0

    def check(condition: bool, message: str) -> None:
        nonlocal checks
        if not condition:
            raise AssertionError(message)
        checks += 1

    check(verification_cell_id(-25.240, -57.519) == "vc10km_S25.240_W57.519", "cell id")
    check(verification_cell_id(-25.240, -57.519) == verification_cell_id(-25.2404, -57.5194), "cell id tolerance")

    grid = parse_grid_text(
        "scope:\n  bbox: [-63.5, -28.5, -53.5, -19.0]\n  grid: {nx: 165, ny: 165}\n"
    )
    check(grid["nx"] == 165 and grid["ny"] == 165, "grid shape")
    cell = nearest_grid_cell(grid, -25.240, -57.519)
    check(0 <= cell["row"] < 165 and 0 <= cell["col"] < 165, "grid bounds")
    box = box_around(-25.240, -57.519)
    check(box["west"] < -57.519 < box["east"], "box lon contains centre")
    check(box["south"] < -25.240 < box["north"], "box lat contains centre")
    check(abs((box["east"] - box["west"]) * KM_PER_DEG_LON_EQUATOR * math.cos(math.radians(-25.24)) - 10.0) < 0.01, "box width km")
    check(abs((box["north"] - box["south"]) * KM_PER_DEG_LAT - 10.0) < 0.01, "box height km")

    objects = parse_js_objects(
        '{ id: "A", name: "Asunción", lon: -57.635, lat: -25.282 },'
    )
    check(len(objects) == 1 and objects[0]["id"] == "A", "js object parser")
    check(objects[0]["lat"] == -25.282, "js number parser")

    merged = merge_targets(
        [
            {"target_id": "dept:ASU", "name": "Asunción", "lat": -25.282, "lon": -57.635, "role": "department", "source": "x"},
            {"target_id": "subbasin:R4", "name": "Costanera", "lat": -25.271, "lon": -57.612, "role": "subbasin_anchor", "source": "y"},
            {"target_id": "station:SGAS", "name": "SGAS", "lat": -25.240, "lon": -57.519, "role": "station", "source": "z"},
        ]
    )
    check(len(merged) == 3, "distinct cells")
    check(all(len(cell["target_ids"]) == 1 for cell in merged), "single targets")

    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        cfg = out / "config.yml"
        cfg.write_text(
            "scope:\n  bbox: [-63.5, -28.5, -53.5, -19.0]\n  grid: {nx: 165, ny: 165}\n",
            encoding="utf-8",
        )
        deps = out / "departments.js"
        deps.write_text(
            'export const PY_DEPARTMENTS = [\n'
            '  { id: "ASU", name: "Asunción", lon: -57.635, lat: -25.282 },\n'
            '];\n'
            'export const PY_DISTRICTS = [\n'
            '  { id: "ASU-CEN", label: "Centro", lon: -57.640, lat: -25.280 },\n'
            '];\n',
            encoding="utf-8",
        )
        geo = out / "geo.js"
        geo.write_text(
            'export const PY_RAUDAL_HOTSPOTS = [\n'
            '  { id: "R1", name: "Mburicaó", lon: -57.602, lat: -25.286 },\n'
            '];\n',
            encoding="utf-8",
        )
        pws = out / "pws.csv"
        pws.write_text(
            "station_id,name,lat,lon,dept_id,status\n"
            "SGAS,Airport,-25.240,-57.519,CEN,reference\n"
            "PWS-EXAMPLE-01,Example,-25.300,-57.550,CEN,example\n",
            encoding="utf-8",
        )
        events = out / "events.csv"
        events.write_text(
            "event_id,event_time_utc,station_id,lat,lon,regime,hazard,observed\n"
            "evt1,2026-01-01T00:00:00Z,SGES,-25.455,-54.843,convective_wind,wind_gust,0\n",
            encoding="utf-8",
        )
        manifest = build(
            out_dir=out / "catalog",
            config_path=cfg,
            departments_js=deps,
            geo_js=geo,
            pws_path=pws,
            events_path=events,
            generated_utc="2026-12-13T00:00:00Z",
        )
        check(manifest["counts"]["verification_cells"] >= 3, "catalog cells")
        check(manifest["counts"]["subbasin_anchors"] == 1, "subbasin anchors")
        check((out / "catalog" / "verification_cells.csv").exists(), "csv exists")
        check((out / "catalog" / "catalog_manifest.json").exists(), "manifest exists")
        check(
            manifest["outputs"]["verification_cells_csv"]["sha256"]
            == sha256_file(out / "catalog" / "verification_cells.csv"),
            "manifest hash",
        )

    print(f"selftest: OK ({checks} checks)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR)
    parser.add_argument("--config", type=Path, default=DEFAULT_CONFIG)
    parser.add_argument("--departments-js", type=Path, default=DEFAULT_DEPARTMENTS_JS)
    parser.add_argument("--geo-js", type=Path, default=DEFAULT_GEO_JS)
    parser.add_argument("--pws", type=Path, default=DEFAULT_PWS)
    parser.add_argument("--events", type=Path, default=DEFAULT_EVENTS)
    parser.add_argument("--generated-utc", default=None)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest:
        return selftest()

    try:
        manifest = build(
            out_dir=args.out_dir,
            config_path=args.config,
            departments_js=args.departments_js,
            geo_js=args.geo_js,
            pws_path=args.pws,
            events_path=args.events,
            generated_utc=args.generated_utc,
        )
    except (OSError, ValueError) as exc:
        print(f"build_verification_catalog: {exc}", file=sys.stderr)
        return 1

    print(
        "verification catalog: "
        f"{manifest['counts']['verification_cells']} cells, "
        f"{manifest['counts']['subbasin_anchors']} subbasin anchors, "
        f"{manifest['counts']['targets']} targets"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
