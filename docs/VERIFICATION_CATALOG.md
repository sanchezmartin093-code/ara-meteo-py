# Verification catalog — 10 km cells and subbasin anchors

**Status:** Phase 0 deliverable, generated and unit-tested. **Date:** 2026-12-13.
**Contract:** `ara-alert/verification-catalog/v1`.
**Code:** [`scripts/build_verification_catalog.py`](../scripts/build_verification_catalog.py).
**Outputs:** `datos/static/verification_catalog/`.
**Related:** [`SAP.md`](SAP.md), [`VERIFICATION_PROTOCOL.md`](VERIFICATION_PROTOCOL.md),
[`RAUDAL.md`](RAUDAL.md).

## 1. Why this exists

The SAP verifies forecasts on a **10 km × 10 km cell around a target**, sampled
from the operational 165 × 165 (~6 km) grid. The CAP/JSON alert surface needs
stable identifiers, and the sectoral roadmap needs named subbasin references.
Before this catalog, the repository had no stable `verification_cell_id`, no
`polygon_id` and no `subbasin_id`.

This catalog fixes that gap without pretending that a 6 km display grid is a
10 km polygon product, and without pretending that the public raudal anchors are
hydrological subbasin boundaries.

## 2. What it contains

| File | Content |
|---|---|
| `verification_cells.csv` | One row per unique 10 km verification cell |
| `verification_cells.geojson` | The same cells as 10 km square polygons |
| `subbasin_anchors.csv` | Public raudal anchors with a point geometry |
| `subbasin_anchors.geojson` | The anchors as a Point FeatureCollection |
| `catalog_manifest.json` | Grid, sources, ID rules, counts, hashes and limitations |

The 2026-12-17 build (expanded AMA raudal anchors and current target list)
produced **101 targets → 97 unique verification cells**, plus **14 subbasin
anchors**. The exact counts and hashes are in `catalog_manifest.json`; they
change only when the source target list changes.

## 3. Sources

| Source | Role | What is used |
|---|---|---|
| `config.yml` | Grid | National bbox and 165 × 165 `nx/ny` |
| `web/src/lib/departments.js` | Targets | `PY_DEPARTMENTS` and `PY_DISTRICTS` |
| `web/src/lib/geo.js` | Subbasin anchors | `PY_RAUDAL_HOTSPOTS` (`R1`–`R14`) |
| `datos/pws/stations.csv` | Stations | Reference stations only; the example PWS is excluded |
| `datos/hindcast/events.csv` | Stations | Unique station coordinates from the tracked event catalogue (legacy SGAS, SGES, SARP) |

The script hashes every source into the manifest. It does not download data and
does not read `datos/raw/`.

## 4. Identifier rules

### 4.1 Verification cell

```text
vc10km_<N|S><abs(lat):.3f>_<E|W><abs(lon):.3f>
```

Examples:

```text
vc10km_S25.240_W57.519   # SGAS airport
vc10km_S25.286_W57.602   # Arroyo Mburicaó anchor
```

The 3-decimal coordinate (~100 m) is the stable key. Two named targets within
the same 3-decimal bucket share one cell; `target_ids` keeps all aliases and
`primary_target_id` is the alphabetically first target. Do not derive an ID from
a display grid row/column: the display grid can change; the ID must not.

### 4.2 Subbasin anchor

The IDs are `R1`–`R14` (natural order in the CSV), matching
`web/src/lib/geo.js` and `clima-core::raudal_hotspot_weight`. They are
**anchor points**, not polygons.
A future DEM/hydrography layer can add a `subbasin_polygon_id` without renaming
the anchors.

## 5. Geometry and sampling

- **Verification cell:** 10 km × 10 km square centred on the target. The
  longitude half-width uses `111.32 × cos(lat)`; the latitude half-height uses
  `110.57 km/deg`. At 25° S the cell is about `0.099° × 0.090°`.
- **Forecast sample:** the nearest cell of the operational 165 × 165 grid
  (~6.2 × 6.4 km at 25° S). No interpolation is applied; `grid_row`,
  `grid_col`, `grid_lat` and `grid_lon` are exported so a consumer can audit the
  sample.
- **Row order:** row 0 is the northern edge, column 0 is the western edge. This
  matches the existing GOES/GeoTIFF archive and `web/src/lib/geo.js`.
- **No polygon product claim:** the CAP feed still uses its own department box;
  this catalog does not change `feeds.rs` or the alert contract.

## 6. Commands

```bash
make catalog-test   # offline selftest
make catalog        # rebuild datos/static/verification_catalog/

python3 scripts/build_verification_catalog.py --out-dir /tmp/catalog
python3 scripts/build_verification_catalog.py --selftest
```

The writer is deterministic for a fixed source set and `--generated-utc`.
The CSV is UTF-8 without BOM, comma-delimited and newline-terminated. The
GeoJSON is a standard `FeatureCollection` and the manifest stores SHA-256 hashes
for every output.

## 7. Limitations

- The subbasin entries are **anchors**, not hydrological polygons. They
  cannot support areal subbasin statistics or a drainage model.
- Department and district coordinates are approximate web labels, not
  administrative centroids. They are fit for verification targets, not for
  legal boundaries.
- The catalog does not create a station; it only uses stations that already
  exist in the repository.
- The 10 km cell is a verification unit, not a storm footprint. The current CAP
  polygon remains a coarse department box.
- A future subbasin polygon layer must come from DEM/hydrography processing,
  with its own licence and version. Do not edit the generated CSV/GeoJSON by
  hand.

## 8. What comes next

1. Replace the anchors with a real DEM/hydrography subbasin layer when the
   data and licence are available.
2. **Done:** `scripts/build_verification_dataset.R` now attaches
   `verification_cell_id` (and an event-level `split`) to every row; the audit
   records rows with and without a cell ID.
3. Use the catalog in the sectoral matrix (Phase 3) and in the public
   verification report.
4. Keep the catalog versioned: a source change produces a new manifest hash and
   a documented revision.
