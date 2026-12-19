# Raudal (urban flash flood) — product chain, limits and verification

**Status:** experimental proxy, implemented in `clima-core::compute_hazard_cell`.
**Date:** 2026-12-12.
**Not official:** DMH-DINAC remains the competent authority. This is a research
diagnostic, not a flood warning.

## 1. What "raudal" means here

In Paraguay, *raudal* is the sudden, short-lived urban flash flood typical of
Asunción and the Central Department: water concentrates in streets, low crossings
and small urban streams (arroyos) after an intense burst, and can sweep vehicles
or cut a neighbourhood for tens of minutes. It is **not** the slow river flood of
the Paraguay/Paraná system, and it is not the same as a persistent areal flood.

That distinction matters for verification: a raudal is a **point/street event**
with a short window (typically 15–120 min), not a 24 h river level.

## 2. Current predictor chain

```
GEFS 31-member APCP
  → 3-hourly member rain rates
  → P(rain ≥ 15 mm/h) and P(rain ≥ 30 mm/h) per cell
GFS 0.25° SOILW (0–10 cm, f000)
  → model antecedent wetness
DMH EMA rolling 24 h rain (nearest station within 60 km)
  → observed antecedent (takes the larger of the two)
static SRTM/WorldCover/OSM susceptibility (Asunción + Gran Asunción, Central; and Ciudad del Este) + six hotspot floor
  = 0.45 built-up + 0.20 flatness + 0.15 low-lying + 0.20 water proximity
  → susceptibility (legacy Gaussian outside these windows)
WRF-SMN 4 km PP (one lead, optional artifact)
  → bounded intensity bonus (max +20%)
                     ↓
flash_flood_risk = P(≥15) × (1 + 0.20 × P(≥30)) × (1 + 0.20 × WRF/30)
                   × (0.60 + 0.40 × wetness) × (0.30 + 0.70 × urban)

Deterministic GFS fallback: when GEFS is absent, the heavy-rain term is the
R/GFS flood intensity proxy (rain rate × PWAT term), not a probability.
```

Constants and their meaning:

| Term | Current value | Meaning |
|---|---|---|
| Heavy-rain probability | GEFS fraction ≥ 15 mm/h | 3-hourly member rate, not a 1 h burst |
| Intense-rain bonus | 1 + 0.20 × P(≥30 mm/h) | Bounded +20%; P30 is a subset of P15, so it never replaces it |
| WRF-SMN bonus | 1 + 0.20 × min(WRF mm/h, 30)/30 | Optional one-lead 4 km prior; missing artifact or lead = no bonus |
| Antecedent wetness | max(GFS `SOILW` 0–10 cm at f000, nearest EMA 24 h rain within 60 km) | Soil is a model state mapped 0.10→0 mm, 0.40→60 mm; the EMA sum is observed but in-memory and assumed to be a 10-min accumulation. Null/masked cells fall back to the other source, never to saturation. |
| Dry-soil floor | 0.60 | Impervious urban basins can flood after an intense burst even when soils are dry; without this floor the live index was structurally capped at 0.35 |
| Urban weight | 0.30 + 0.70 × static weight | SRTM/WorldCover/OSM grid (built-up, slope, low-lying, water proximity) for Asunción and Ciudad del Este, with a 1.0 floor at the six hotspots; legacy Gaussian outside the static windows |

The static grid currently has 70 built-up cells across the Asunción/Gran Asunción
(Central) and Ciudad del Este windows (max susceptibility 0.712); the six known
hotspots keep a 1.0 floor so the coarser built-up fraction cannot lower a
documented crossing. Outside those windows the legacy Gaussian is used. Both
the Nix container and the observed-station assimilation use this tracked grid
(`ARA_RAUDAL_SUSCEPTIBILITY`), so a gauge-confirmed burst on a Gran Asunción
street crossing does not fall back to the coarse national Gaussian.

The output is a 0–100 index, not a calibrated probability of a raudal. The public
legend uses 30/55/75 as precaution/high/critical display cuts. The constants are mirrored
in `config.yml` under `thresholds_draft.raudal`; the Rust implementation is authoritative
and the two must change together.

Worked examples for a fully urban cell (urban weight 1.0):

| Condition | Antecedent mm | Sat factor | P(≥15 mm/h) = 0.8 | P = 1.0 |
|---|---:|---:|---:|---:|
| Dry soil (`SOILW` 0.05) | 0 | 0.60 | 48 | 60 |
| Asunción sample (`SOILW` 0.33) | 46 | 0.91 | 73 | 91 |
| Wet soil (`SOILW` 0.40) | 60 | 1.00 | 80 | 100 |

These examples exclude the P30 bonus. With the old live path (hard-coded antecedent 0.0
and a 0.35 floor), the index could never exceed 35. These numbers are illustrative, not
calibrated probabilities.

### 2.1 What changed on 2026-12-12

- The live path previously passed `antecedent_rain_24h_mm = 0.0` unconditionally.
  With the old 0.35 floor, the raudal index could never exceed 35, below the
  public 55/75 bands. The live path now uses GFS top-layer soil moisture converted
  to a 0–60 mm wetness equivalent.
- The dry-soil floor was raised from 0.35 to 0.60 so that a certain heavy-rain
  event in a fully urban cell can reach the "high" display band. This is a
  transparent prior, not a calibration result.
- The floor and weights are **not** calibrated against observed raudales. They are
  a Phase 0.1 correction to remove the structural cap and to stop ignoring soil
  state.
- Soil moisture is fetched once at f000 and reused for every lead. It is the
  antecedent state at forecast initialization, not an evolving soil-water balance;
  future forecast rain does not wet it.
- An optional WRF-SMN 4 km artifact (`make wrf-nwp`, one lead) is loaded by the
  server and adds a bounded +20% intensity bonus at the matching lead **only
  when the WRF and GFS cycles match** (00/12 UTC) and the artifact is fresh. It
  is not downloaded automatically; the data-volume rationale is in `WRF_SMN.md`.
- A rolling in-memory 120 h rain archive now records each DMH EMA `precipitacion`
  value (and the OMBG Ambient Weather interval increments) at its observation
  time, de-duplicates re-polls at any epoch and exposes `rain_24h_mm` per
  station. It requires at least six samples spanning ~45 min before exposing a
  total, so a single stale/cumulative value is not treated as a full-day
  accumulation. The hazard pass takes the larger of the station total (nearest
  station within 60 km) and the soil-moisture equivalent. The archive is persisted
  atomically to `datos/archive/surface/rain_history.json` after every cycle and
  reloaded on startup; samples older than 120 h are pruned on load. The same
  archive exposes `api5_mm`, a 5-day antecedent precipitation index with 0.9
  daily decay, after at least 23.5 h of coverage and 96 samples (so a 5-min
  OMBG feed cannot open the gate after only 12 h). The index is part of
  `/api/stations/live` once the VPS runs the current image; see
  [`DEPLOY_VPS.md`](DEPLOY_VPS.md).
- Live surface assimilation targets the earliest displayed lead after the past
  horizon is trimmed (`+0 h`/`+1 h` from now, not hard-coded keys `0`/`1`). A
  station-observed 10-min accumulation also forces the physical `rain_mmh` rate
  and provides a floor for `flash_flood`; it never replaces a higher NWP value.
- Phase-2 experimental QPF hedge: when GEFS P15/P30 exist, a bounded
  deterministic rate support from GFS/WRF is combined as
  `p_eff = p_ens + (1 - p_ens) * 0.50 * clamp(rain_mmh / threshold)` for P15
  (and P30 clamped to P15). It is uncalibrated and only guards against a
  short-burst miss in the 3-hourly GEFS mean; `shadow_mode` stays true and the
  morphology is not an alert trigger. `rain_torrential` remains raw GEFS P30.
  The weight is mirrored in `config.yml` (`thresholds_draft.raudal`).
- Multi-model deterministic QPF: the live ECMWF IFS blend maps lead 0..18 h
  every 3 h (aligned by valid time to the GFS cycle), de-accumulates `tp` by
  differencing the previous same-cycle 3 h lead (or lead mean as fallback), and
  blends the resulting mm/h 50/50 with GFS `rain_mmh` before heavy-rain support
  and raudal are computed. IFS `tp` param 228 documented as metres -> mm is an
  explicit `unit_assumed` conversion (the Open Data GRIB lacks a unit string).

### 2.2 What changed on 2026-12-19 (persistence, Gran Asunción corridors)

- **90-minute observed-burst persistence in the live engine.** `RainHistory`
  now exposes `recent_burst(id, now, 90 min)`: the peak gauge accumulation in
  the trailing 90 min. The live assimilation reuses that peak when the current
  station value drops, with a linear decay from 1.0 at ≤15 min to 0.5 at 90 min.
  A burst-only station (now normal/dry) forces `rain_mmh` and `flash_flood`
  using the static Asunción/Gran Asunción susceptibility, but never inflates the
  convective (`storm`) or `rain` probability fields. This keeps a gauge-confirmed
  raudal signal from vanishing between polls or model cycles, and is a transparent
  temporal prior — not a calibrated probability.
- **Client-side ghost trail (90 min).** The PWA keeps recent heavy-burst stations
  (≥5 mm/10 min) and moderated citizen `raudal` reports in `localStorage` for up to
  90 min and draws them as a fading halo (`Estela observada 90 min`) on the Raudal
  layer. It updates every minute and survives reloads. The point breakdown reports
  `observed_station` vs `model_forecast`, and the hover readout shows the source and
  valid time on desktop.
- **Gran Asunción priority-street corridors.** `scripts/build_raudal_gran_asuncion.py`
  extracts OSM motorway/trunk/primary/secondary ways for Asunción + Gran Asunción
  (14 municipalities, 4 400 corridor chunks) and feeds them to the same 1D street
  kernel as the Mburicaó pilot. Width, slope and CN are explicitly road-class
  proxies (`data_quality=corridor_class_proxy`).
- **250 m local susceptibility grid for Asunción + Gran Asunción.**
  `scripts/build_raudal_susceptibility_local.R` builds
  `datos/static/raudal_susceptibility_gran_asuncion.json` (180×152 cells, 0.0025°,
  ~250 m, 7 329 built-up cells, max 0.887) from SRTM 30 m slope/elevation, ESA
  WorldCover built-up fraction and OSM waterway distance, using the same
  0.45/0.20/0.15/0.20 weights. The server (`ARA_RAUDAL_SUSCEPTIBILITY_LOCAL`)
  overlays this local grid over the national 165×165 grid and falls back when a
  local cell is null/outside. The street kernel applies a bounded
  `0.70 + 0.30 × susceptibility` factor and exposes `susceptibility` in the
  popup; this is a transparent screening weight, not a hydraulic model.
- **Local hydrology for Gran Asunción corridors.** `scripts/build_raudal_hydro_local.R`
  derives HAND (height above extracted streams), TWI and D8 upstream area from
  a breached 30 m SRTM DEM (WhiteboxTools BreachDepressions/D8/HAND/TWI;
  100-cell stream threshold) into `datos/static/raudal_hydro_gran_asuncion.json`
  (180×152 at ~250 m). Corridor segments sample `hand_m`, `twi`, `upstream_area_ha`
  and a bounded `hydro_factor` area adjustment (cap 10 ha) used by the 1D street
  kernel. This is a terrain diagnostic, not LiDAR or a 2D hydraulic model.
- **Raudal mini panel and quick access.** Selecting Raudal shows the last update
  time, observed/forecast source, 90-min trail signals, latest raudal reports and
  nearest SEN critical points, plus one-tap chips for Asunción, Luque, San Lorenzo,
  Lambaré, Fernando de la Mora, Ñemby, Villa Elisa, Mariano Roque Alonso, Capiatá
  and Itauguá. The legend now uses action labels (Prestá atención / Preparate /
  Resguardate).
- **Calibration status remains gated.** The 31-event media catalog and 4 screening
  crosswalk rows still do not meet the formal R2 event-truth gate
  (`calibration_ready=false`). The 2026-12-18/19 Luque/San Lorenzo replay is a
  regression test of observed assimilation, not a threshold fit.
  `scripts/fit_raudal_calibration.R` now implements the gated logistic (Platt)
  and isotonic harness with leave-one-event-out Brier/log-loss/AUC, but writes
  only `insufficient_event_truth` until ≥30 positive and ≥30 negative verified
  events exist; it never writes operational thresholds.

Static grid commands:

```bash
make raudal-static-test     # 8 offline checks (national)
make raudal-static          # SRTM + WorldCover -> datos/static/raudal_susceptibility.json
make raudal-local-test      # 9 offline checks (250 m local)
make raudal-local           # rebuild 250 m Asunción/Gran Asunción grid
make raudal-hydro-test      # offline selftest for local HAND/TWI grid
make raudal-hydro           # rebuild local HAND/TWI/D8 grid (SRTM + WhiteboxTools)
make raudal-calibrate-model # gated logistic/isotonic calibration report
```

Street-level pilot layers from `Raudales_AMA_PY` are documented in
[`RAUDAL_PILOT_LAYERS.md`](RAUDAL_PILOT_LAYERS.md). They are shown only under the
`flash_flood` map layer and are **not** consumed by the national hazard engine.
The event/segment calibration table and its readiness gate are documented in
[`RAUDAL_CALIBRATION.md`](RAUDAL_CALIBRATION.md).

The build downloads SRTM tiles (~15 MB), two 100 m WorldCover subsets
(~800 KB) and the Geofabrik Paraguay OSM extract (~148 MB) to filter waterways.
It writes a 165×165 grid for Asunción and Ciudad del Este. Use
`--pbf /path/to/paraguay.osm.pbf` to reuse a local extract. The JSON is a derived
static asset, not raw data; it is regenerated by the script.

## 3. What the current chain does not see

1. **Sub-3-hourly intensity.** GEFS `APCP` is accumulated over 3 h and the current
   probability is a 3-hourly mean rate. A 20 mm burst in 30 min and 60 mm spread over
   3 h are not equivalent for a raudal. WRF-SMN 4 km hourly precipitation and
   GOES-19 cloud-top cooling are the obvious next inputs.
2. **Drainage.** The static layer now uses real terrain (SRTM 30 m), built-up
   fraction (ESA WorldCover 10 m) and proximity to mapped OSM waterways, but
   there is still no sewer capacity or flow-accumulation layer. The national
   hazard grid is ~6 km; the street layer now samples a 250 m local
   susceptibility overlay, but neither resolves sewer inlets or a hydraulic depth.
3. **Static coverage.** The national DEM/WorldCover/OSM grid covers the Asunción
   and Ciudad del Este windows; the 250 m local overlay covers Asunción + Gran
   Asunción and falls back to the national grid where a cell is null/outside.
   Outside those windows, the legacy Gaussian and the six hotspot anchors remain
   the fallback.
4. **Antecedent rain history.** A rolling EMA archive now provides persisted
   `rain_24h_mm`. `make ema-units` reproduces the unit diagnostic: 93 stations,
   unit `mm`, max 2.2 mm per poll, zero values >20 mm, assessment
   `consistent_with_10min_accumulation`. A direct gauge comparison and a 72 h
   total are still pending.
5. **Observed raudal truth.** Citizen reports now accept optional
   `water_depth_cm` and `impassable` for raudal, but there is still no hotspot ID
   or systematic municipal archive. The verification dataset remains
   opportunistic.

## 4. Verification definition (R2)

R2 remains **exploratory**, never a primary endpoint. Suggested tiers, to be frozen
before the shadow season if adopted:

| ID | Tier | Operational definition | Minimum evidence |
|---|---|---|---|
| R2a | Minor street flooding | Water on the street, still passable; no vehicle damage | One moderated citizen report or municipal report |
| R2b | Impassable crossing | Water depth ≥ 30 cm, crossing closed, or a vehicle stalled | Two independent reports, or one report plus municipal/SEN confirmation |
| R2c | Life-threatening raudal | Vehicle swept, rescue, evacuation or injury | Municipal/SEN/emergency report or credible media |

Verification rules:

- **Truth source:** moderated citizen reports (`/api/reports`), SEN/municipal
  reports, media, and field evidence. Citizen reports can carry
  `water_depth_cm` and `impassable` for raudal; these map to R2b when depth ≥30 cm
  or the crossing is impassable. A report is not truth until it passes moderation;
  pending reports are excluded.
- **Spatial unit:** the 10 km verification cell around the report, not the exact
  home coordinate. Reports are already rounded to ~1.1 km.
- **Window:** report time ± 60 min for R2a/R2b; ± 3 h for R2c.
- **Metrics:** POD/FAR/CSI for `flash_flood` at the 55 and 75 display cuts;
  FSS at 10/25/50 km as a supplementary scale; Brier/BSS if the index is treated
  as a probability (it is not calibrated, so label it as a score, not a
  probability).
- **Stratification:** Asunción/Central vs other departments; daytime vs overnight;
  with/without antecedent soil moisture.
- **Sample size:** below 30 R2 events, report descriptive intervals only.
- **Calibration:** `scripts/calibrate_thresholds.R` is field-agnostic; a raudal
  event table with `observed=1/0` from R2a–R2c can be calibrated with the same
  leave-one-event-out harness. `make calibrate-raudal-mock` exercises the path
  with `tests/datos_mock/raudal_events_mock.csv`; it is synthetic and **not** an
  operational calibration. Without a real event table, the index stays uncalibrated.

### 4.1 Real R2 catalog (descriptive, not calibration yet)

`datos/raudal/real_events.csv` now holds **31 media-documented events**
(2019–2026). Selected cases:

| Date | Locality | Level | What happened |
|---|---|---|---|
| 2023-11-02 | Lambaré | extreme | Military truck dragged by a raudal; two soldiers disappeared |
| 2024-04-13 | Santísima Trinidad | extreme | Family escaped through the roof after a raudal hit their house |
| 2024-04-23 | Luque | extreme | Two deaths confirmed after a vehicle was dragged |
| 2026-12-02 | Obrero / Santa Ana | extreme | A 45-year-old man was found dead after being dragged |
| 2026-12-11 | Varadero | extreme | Driver and vehicle swept; rescued by neighbours with a rope |

The catalog spans Asunción, Gran Asunción, Lambaré, Luque, Ñemby, San Lorenzo,
Fernando de la Mora and Ciudad del Este. Most sources give only a day or an
evening, so the rows cannot be joined to a 10-min forecast without an explicit
time estimate, and media reports do not classify MCS vs isolated cells. The 31
events are enough for **descriptive verification**, not for a 30-per-stratum
calibration. `tests/test_raudal_catalog.py` validates the schema and count.

Since 2026-12-19 `datos/raudal/event_daily_rain.csv` enriches each event with
the nearest public DMH station daily accumulated precipitation and occurrence
window (`make raudal-dmh-history`; 31/31 matched, median 34.3 mm, max 152.5 mm).
That is exploratory rainfall context, not a 10-minute burst or impact truth;
see [`RAUDAL_CALIBRATION.md`](RAUDAL_CALIBRATION.md) §6.

### 4.2 A real R2 example (not yet in the calibration table)

On the evening of **11 December 2026**, during the persistent rain after the 8-D
storm, a driver and his vehicle were swept by a raudal in **Varadero, Asunción**;
neighbours rescued him with a rope (Última Hora, 12 Dec 2026). Under the tiers above
this is **R2c** (life-threatening). It is a real impact anchor, but the article gives
no minute-level time, so it cannot be joined to a 10-min forecast without an
estimated timestamp. It is therefore documented as a case, not used as a calibration
row.

## 5. Roadmap (ordered by return on effort)

1. **P30 added.** `P(rain ≥ 30 mm/h)` is now emitted by GEFS and adds a bounded
   +20% intensity bonus to the raudal index. P15 remains the primary term.
2. **WRF-SMN 4 km precipitation.** One operational lead (f006; valid at the
   matching 06/18Z GFS base after trim) is implemented as an optional
   artifact with a bounded raudal bonus; the source, probe and full 0–6 h cost
   are documented in [`WRF_SMN.md`](WRF_SMN.md). Expanding to all leads still
   requires a subset service or a lower-cadence design.
3. **Validate the EMA `precipitacion` unit** against a gauge and expose a 72 h
   total; the archive itself is now persisted and pruned on load.
4. **Static susceptibility layer.** SRTM slope + WorldCover built-up + OSM water
   proximity is implemented for Asunción and Ciudad del Este; the remaining work
   is sewer capacity/flow accumulation and coverage of other urban centres.
5. **Link reports to hotspot IDs**; the optional `water_depth_cm` / `impassable`
   fields are now in the report contract and CSV/GeoJSON exports.
6. **Verify with IMERG Final and SINARAME** where the beam is usable; both are
   post-season sources, not operational triggers.

## 6. What not to claim

- Do not call the index a "probability of raudal" until it is calibrated.
- Do not claim street-level resolution: the display grid is ~6 km and the urban
  weight is smooth.
- Do not compare a 3-hourly GEFS rate with a 1 h gauge burst as if they were the
  same threshold.
- Do not use the raudal layer as a river-flood forecast.

## 7. References

- `docs/IBF.md` — impact matrix and raudal impact anchors.
- `docs/SAP.md` §2 — R1/R2 event definitions.
- `docs/VERIFICATION_PROTOCOL.md` — spatial/probabilistic verification rules.
- `docs/DATA_SOURCES_LICENSES.md` — GEFS, GFS, IMERG and SINARAME caveats.
- `docs/HAZARD_ACTION_LAYERS.md` — antecedent-rain modifier and action layer.
