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
static urban-basin weight (metro Gaussian + six known hotspots)
  → susceptibility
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
| Urban weight | 0.30 + 0.70 × static weight | Asunción metro Gaussian (0.45° radius, 0.90 weight) plus six 0.10° hotspot anchors; not a drainage/DEM layer |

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
- A rolling in-memory 72 h rain archive now records each DMH EMA `precipitacion`
  value at its observation time, de-duplicates re-polls and exposes `rain_24h_mm`
  per station. It requires at least six 10-min samples (~1 h) before exposing a
  total, so a single stale/cumulative value is not treated as a full-day
  accumulation. The hazard pass takes the larger of the station total (nearest
  station within 60 km) and the soil-moisture equivalent. The archive is persisted
  atomically to `datos/archive/surface/rain_history.json` after every cycle and
  reloaded on startup; samples older than 72 h are pruned on load.

## 3. What the current chain does not see

1. **Sub-3-hourly intensity.** GEFS `APCP` is accumulated over 3 h and the current
   probability is a 3-hourly mean rate. A 20 mm burst in 30 min and 60 mm spread over
   3 h are not equivalent for a raudal. WRF-SMN 4 km hourly precipitation and
   GOES-19 cloud-top cooling are the obvious next inputs.
2. **Drainage and terrain.** There is no DEM, imperviousness, sewer capacity or
   flow-accumulation layer. The urban weight is a smooth Gaussian around city
   centres, not a basin model.
3. **Local hotspots.** The six Asunción hotspots from `web/src/lib/geo.js` are now
   also encoded in `clima-core::urban_basin_weight`, but they are still point
   anchors, not a drainage/DEM layer. A 6 km cell can contain a dangerous crossing
   and a safe street; the grid cannot resolve that.
4. **Antecedent rain history.** A rolling EMA archive now provides persisted
   `rain_24h_mm`, but it still assumes `precipitacion` is a 10-min accumulation.
   Validating that unit against a gauge and exposing a 72 h total are pending.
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

## 5. Roadmap (ordered by return on effort)

1. **P30 added.** `P(rain ≥ 30 mm/h)` is now emitted by GEFS and adds a bounded
   +20% intensity bonus to the raudal index. P15 remains the primary term.
2. **WRF-SMN 4 km precipitation.** One lead (f003) is implemented as an optional
   artifact with a bounded raudal bonus; the source, probe and full 0–6 h cost
   are documented in [`WRF_SMN.md`](WRF_SMN.md). Expanding to all leads still
   requires a subset service or a lower-cadence design.
3. **Validate the EMA `precipitacion` unit** against a gauge and expose a 72 h
   total; the archive itself is now persisted and pruned on load.
4. **Add a static susceptibility layer** (DEM slope + flow accumulation +
   imperviousness + drainage) instead of the metro Gaussian + hotspot anchors.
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
