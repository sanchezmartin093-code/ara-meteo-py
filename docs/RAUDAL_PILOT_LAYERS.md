# Raudal pilot layers (street-level diagnostic)

**Status:** ported from `Raudales_AMA_PY` on 2026-12-13.
**Purpose:** give the Ára Alert map a street-level diagnostic view of the
Mburicaó pilot without changing the national hazard engine.
**Not official:** DMH-DINAC remains the competent authority. This is not a flood
warning and is not calibrated.

## 1. What was ported

| Layer | Source | Features | Attributes |
| :--- | :--- | ---: | :--- |
| `mburicao_segments.geojson` | `Raudales_AMA_PY/datos/processed/segmentos_viales_osm_cn.csv` | 3 147 | population, blocks, CN, HAND, TWI, schools, health, substations |
| `sen_critical_points.geojson` | `Raudales_AMA_PY/datos/processed/puntos_criticos_sen_geocodificados.csv` | 11 | intersection, source, report date, precision, verification |
| `critical_facilities.geojson` | `Raudales_AMA_PY/datos/raw/osm/servicios_criticos.gpkg` | 585 | name, category (education/health/energy) |
| `sen_event_crosswalk.csv` | `Raudales_AMA_PY/datos/processed/eventos_puntos_crosswalk.csv` | 4 | screening barrio-to-SEN links |

The same GeoJSON files are copied to `web/public/data/` for the static PWA:

- `raudal_pilot_segments.geojson`
- `raudal_sen_points.geojson`
- `raudal_facilities.geojson`

## 2. How it appears in the product

The layers are shown only when the active hazard layer is **Raudal**
(`flash_flood`):

- street segments: line colour and width scale with modelled population;
- SEN points: red circles;
- facilities: purple (education), pink (health), yellow (energy).

Street and facility layers use a minimum zoom so the national view stays clean.
Clicking a feature opens the existing point panel with its attributes.

## 3. Provenance and caveats

- The street layer is a **diagnostic** product of the Mburicaó pilot; it is not
  used by the national `flash_flood` grid.
- Population is a modelled allocation from INE 2022 barrio totals to blocks and
  segments; it is not a census count per segment.
- CN is a building-footprint imperviousness proxy, not a calibrated land-cover
  curve.
- HAND/TWI come from a hydro-conditioned Copernicus GLO-30 DSM (30 m), not LiDAR.
- The SEN list is preventive (published 2026-10-21) and has no single event date.
- OSM facility completeness is uneven; a missing school is not evidence of
  absence.

## 4. Commands

```bash
make raudal-pilot       # re-import from the sibling Raudales_AMA_PY repo
make raudal-pilot-test  # validate the tracked GeoJSON and manifest
```

The import script accepts `--source` if the Raudales repository is elsewhere.
It records source SHA-256 values in `datos/raudal/pilot_manifest.json`.
