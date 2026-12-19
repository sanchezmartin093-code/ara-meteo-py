# Raudal pilot layers (street-level diagnostic)

**Status:** ported from `Raudales_AMA_PY` on 2026-12-13 and extended to
Gran Asunción priority corridors on 2026-12-19.
**Purpose:** give the Ára Alert map a street-level diagnostic view of the
Mburicaó pilot and Gran Asunción without changing the national hazard engine.
**Not official:** DMH-DINAC remains the competent authority. This is not a flood
warning and is not calibrated.

## 1. What was ported

| Layer | Source | Features | Attributes |
| :--- | :--- | ---: | :--- |
| `mburicao_segments.geojson` | `Raudales_AMA_PY/datos/processed/segmentos_viales_osm_cn.csv` | 3 147 | population, blocks, CN, HAND, TWI, schools, health, substations |
| `gran_asuncion_segments.geojson` | OSM Paraguay extract (motorway/trunk/primary/secondary, Asunción + Gran Asunción) | 4 400 | name, highway class, municipality, length, CN/width/slope class proxy, corridor area |
| `sen_critical_points.geojson` | `Raudales_AMA_PY/datos/processed/puntos_criticos_sen_geocodificados.csv` | 11 | intersection, source, report date, precision, verification |
| `critical_facilities.geojson` | `Raudales_AMA_PY/datos/raw/osm/servicios_criticos.gpkg` | 585 | name, category (education/health/energy) |
| `sen_event_crosswalk.csv` | `Raudales_AMA_PY/datos/processed/eventos_puntos_crosswalk.csv` | 4 | screening barrio-to-SEN links |

The same GeoJSON files are copied to `web/public/data/` for the static PWA:

- `raudal_pilot_segments.geojson` (Mburicaó)
- `raudal_gran_asuncion_segments.geojson` (Gran Asunción priority corridors)
- `raudal_susceptibility_gran_asuncion.json` (250 m local susceptibility overlay)
- `raudal_sen_points.geojson`
- `raudal_facilities.geojson`

## 2. How it appears in the product

The layers are shown only when the active hazard layer is **Raudal**
(`flash_flood`):

- street segments: line colour and width track a **street-level 1D diagnostic**
  computed from observed DMH rain and the 10-minute nowcast; Mburicaó keeps its
  surveyed attributes and Gran Asunción corridors carry a labelled
  road-class proxy (`data_quality=corridor_class_proxy`). Both remain visible
  under the same risk/depth modes;
- observed trail: recent heavy-burst stations (≥5 mm/10 min) and moderated
  raudal reports stay as a fading 90-minute halo (`Estela observada 90 min`),
  persisted in `localStorage`;
- SEN points: red circles;
- facilities: purple (education), pink (health), yellow (energy);
- citizen reports: orange (raudal), violet (hail), blue (wind) when the live
  reports API is available.

The street layer is recomputed when the observed station snapshot or the
10-minute nowcast changes. The nowcast field feeds the street kernel at all
times; the minute timeline only changes which field is drawn on the map raster,
not whether the kernel sees it. The kernel is the Raudales_AMA_PY NRCS + rational +
Manning chain:

```text
IDW of fresh DMH 10-min rain (80 km radius, 60 min max age) × 6 -> mm/h
max(observed, nowcast p_cold × 20 mm/h) -> effective rain
IDW API5 (0.9 daily decay) -> AMC I/II/III -> adjusted CN
NRCS CN runoff -> rational peak -> local street Manning depth/velocity -> h×v
```

It is a **1D screening kernel**, not a 2D hydraulic model. It uses the local
corridor area, so it does not route the full basin through the street.

Street and facility layers use a minimum zoom so the national view stays clean.
Clicking a feature opens the existing point panel with its attributes and a
short “why” explanation.

### 2.1 Dynamic state

The app opens on the **Raudal** layer when the +0 h field has any cell ≥30.
Otherwise it keeps the composite threat view. The timeline exposes the hourly
forecast and, when the nowcast artifacts exist, the 0–90 minute ensemble.

### 2.2 Citizen reports

When the Rust API is available, the app polls
`/api/reports?format=geojson` every 60 seconds and draws recent moderated
reports. Reports are observations, not forecast; they are never used to trigger
an alert in this layer.

## 3. Provenance and caveats

- The street layer is a **diagnostic** product of the Mburicaó pilot and the
  Gran Asunción priority-corridor proxy; it is not used by the national
  `flash_flood` grid.
- Gran Asunción corridors use OSM motorway/trunk/primary/secondary geometry
  with road-class width/slope/CN defaults and a 6× road-width corridor area;
  they are not field-surveyed drainage attributes or a hydraulic simulation.
- The 250 m local susceptibility grid (`raudal_susceptibility_gran_asuncion.json`,
  SRTM + WorldCover + OSM waterways, same weights as the national grid) is
  sampled at each street midpoint by the client kernel. It multiplies the
  diagnostic `h×v` risk by `0.70 + 0.30 × susceptibility` (bounded, not
  calibrated); null cells fall back to the unweighted risk.
- Local hydrology (`raudal_hydro_gran_asuncion.json`) comes from a breached
  30 m SRTM DEM with WhiteboxTools (D8 flow accumulation, extracted streams at
  100 cells, HAND and TWI), sampled at ~250 m. Gran Asunción corridor
  properties carry `hand_m`, `twi`, `upstream_area_ha` and a bounded
  `hydro_factor` applied to the class-proxy corridor area (capped at 10 ha).
  This is a terrain diagnostic, not LiDAR bathymetry or a 2D hydraulic model.
- The dynamic colour comes from a 1D street kernel forced by DMH rain and the
  nowcast probability. It is not a 2D hydraulic simulation and it does not
  calibrate depth/velocity against observations.
- The DMH feed exposes the last station value; the kernel treats it as a 10-min
  accumulation and multiplies by six. Confirm the accumulation interval with DMH.
- Stations older than 60 minutes are excluded from the IDW; the popup shows how
  many stations were used and how many were filtered.
- API5 is exposed only after at least 144 archived 10-min samples (~24 h), i.e.
  about 24 h after the 120 h archive starts on a fresh deployment. Until then the
  kernel uses `rain_24h_mm` as a labelled proxy (`api5_status = "fallback_24h"`)
  or the base CN (`insufficient_history`). The station payload also carries
  `api5_hours`, the span of archive the index covers, so the popup can show how
  mature the index is instead of just “no data”.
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
make raudal-pilot           # re-import Mburicaó/SEN from Raudales_AMA_PY
make raudal-gran-asuncion   # rebuild Gran Asunción corridors from local OSM PBF
make raudal-local           # rebuild 250 m local susceptibility grid
make raudal-hydro           # rebuild local HAND/TWI/D8 flow-accumulation grid
make raudal-pilot-test      # validate the tracked GeoJSON and manifests
```

The import script accepts `--source` if the Raudales repository is elsewhere.
It records source SHA-256 values in `datos/raudal/pilot_manifest.json`; the
Gran Asunción builder records its source hash and municipality counts in
`datos/raudal/gran_asuncion_manifest.json`.
