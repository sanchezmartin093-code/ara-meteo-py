# Scientific audit — Ára Alert (`ara-meteo-py`)

**Date:** 2026-12-11
**Scope:** `crates/clima-core`, `crates/clima-server`, `scripts/`, `docs/SAP.md`.
**Method:** line-by-line code review, a reproducible GFS/GEFS fetch, unit tests, and
a Crossref DOI check of the 30 references cited in the external audit.

This document records what was verified, what was corrected in the audit itself, and
what was implemented. It is not a substitute for the frozen SAP or the pre-registered
verification protocol.

---

## 1. Verification of the audit findings

| # | Finding | Verdict | Evidence |
|---|---|---|---|
| 1 | `PressureHistory` iterates from the oldest sample and uses poll time | **Confirmed** | `surface.rs` used `for &(t_old, p_old) in q.iter()` and passed `epoch_sec` (poll time). A 4 h buffer diluted 15–30 min falls; repeated polls duplicated the same observation. |
| 2 | `detect_wake_low` ignores S2, wind veer, cloud shield, 60 km radius and `insufficient_data` | **Confirmed** | Thresholds were `-3 hPa/h`, `8 hPa`, `150 km`; no veer/cloud fields; returned `bool`. `MECHANISM_2026-12-08.md` and SAP Layer C specify 60 km and veer ≥ 30°. |
| 3 | GFS live indices omit CIN/shear, use gust as hail proxy, and treat scalar 850 hPa speed as SALLJ | **Confirmed** | `fetch_nwp_gfs.R` requested only PRATE/CAPE/GUST/PRMSL/UGRD/VGRD at 850; `sallj_kmh = sqrt(u850²+v850²)*3.6`. |
| 4 | `analyze_goes.R` uses `lon0=-75` and a non-GOES projection | **Confirmed** | The R function used an EUMETSAT-style ellipsoid term instead of the GOES-R PUG ray geometry; no parallax correction. |
| 5 | `assimilate_grid` shifts every storm +0.25° NE, uses degree distance and only positive updates | **Confirmed** | `shift = 0.25` for +1 h; `hypot(dlon, dlat)`; `max()` only. |
| 6 | Open-Meteo 50/50 blend violates SAP and uses incompatible normalization | **Confirmed** | `refresh_nwp_ecmwf` called `api.open-meteo.com`; SAP line 47 excludes the free tier; ECMWF scaled `(gust-25)/55` vs GFS `(gust-20)/70`. |
| 7 | GOES live path is a PNG plus GLM points, with no FED/MFA/TOE/BTD | **Confirmed** | `fetch_goes_live.R` renders C13 and parses GLM coordinates only. This remains Phase 2. |
| 8 | Verification lacks FSS, CRPS and Brier decomposition | **Confirmed** | `verify_forecasts.R` had POD/FAR/CSI/Bias/Brier/BSS and block bootstrap only. |

### Corrections to the audit text

1. **S2 amplitude.** The audit says the tide can reach −1.0 hPa/h. With a
   peak-to-peak amplitude of 2.5–3.5 hPa (A₂ ≈ 1.25–1.75 hPa) and a 12 h period,
   the maximum derivative is `A₂·2π/12 ≈ 0.65–0.92 hPa/h`. The implemented
   correction uses A₂ = 1.4 hPa, phase = 10:00 local, which is the right order of
   magnitude.
2. **R projection explanation.** The defect is not only that the “Y term is
   divided by b²”. The R code used a different ray construction (missing the
   `cos y` factor in the E–W component and the `a²/b²` scaling); the whole
   GOES-R PUG formula was replaced, not one denominator.
3. **Radius.** `SAP.md` Layer C did not state a radius; `MECHANISM_2026-12-08.md`
   states 60 km. The code was changed to 60 km; 150 km was not a SAP value.
4. **Finding count.** The executive summary says “6 critical findings” while the
   table lists 8 rows. The table is the authoritative list; items 7–8 are Phase 2
   or verification, not immediate physics bugs.
5. **Bibliography.** All 30 DOIs resolve in Crossref with matching title, journal
   and year. The Q1/Q2 label is a journal-level claim, not a per-article metric;
   `Artificial Intelligence for the Earth Systems` is the only Q1/Q2 borderline
   venue in the list and is labelled as such.

---

## 2. Implemented corrections (Phase 1)

### Pressure tendency and wake-low detector

- `PressureHistory` now stores `(obs_epoch, QNH)`, de-duplicates re-polls, inserts
  out-of-order observations chronologically, and computes the tendency from the
  **newest** 15–30 min pair (fallback 10–15 min).
- The S2 tide is removed before differentiating:
  `p_corr = p_QNH − A₂ cos(2π/12 · (t_local − 10 h))`, A₂ = 1.4 hPa, UTC−3.
- `detect_wake_low` returns `WakeLowStatus::{Detected, NotDetected,
  InsufficientData}`. It requires two flagged stations within 60 km, veer ≥ 30°,
  amplitude ≥ 8 hPa and a cold cloud shield; `None` satellite data is neutral.
  Below 70% of the historical network it returns `insufficient_data`.
- `LiveStation` exposes `delta_p_60m_hpa_h` and `wind_veer_deg`;
  `LiveStationsSnapshot` exposes `wake_low_status`, `pressure_network_active` and
  `pressure_network_expected`.

### GOES-19 geometry

- `clima-core::goes_fixed_grid_to_latlon` keeps the GOES-R PUG formula
  (`lon_0 = -75.2`, GRS80, H = 42 164 160 m).
- New `clima-core::parallax_correct` intersects the satellite ray with the
  ellipsoid inflated by the cloud-top height and returns the true sub-cloud
  geodetic position. A 15 km top over Asunción moves ~10–11 km NW of the apparent
  pixel, consistent with the audit.
- `scripts/analyze_goes.R` now uses the same PUG formula, `lon_0 = -75.2`, applies
  a 12 km/8 km moist-adiabat height estimate for cold tops, and writes to
  `datos/outputs/goes19_parallax_2026-12-08/`; the frozen case directory is not
  overwritten.

### Live NWP physics

- `fetch_nwp_gfs.R` now requests MUCAPE/CIN (180–0 mb), 0–6 km shear (10 m → 500
  hPa), 0 °C height (TMP/HGT 850/700/500), PWAT (with a profile-integration
  fallback when NOMADS drops the field), 700–500 hPa lapse rate, and a directional
  SALLJ test: `v850 < 0`, `|V850| ≥ 12 m/s`, `|V850| − |V700| ≥ 6 m/s`.
- `HourlyFrame` gained optional `cin_jkg`, `shear_0_6km_ms`, `freezing_level_m`,
  `lapse_700_500_c_km`, `pwat_mm`, `sallj_flag`, and ensemble fractions.
- `clima-server` recomputes `storm` and `hail_proxy` with
  `clima_core::compute_hazard_cell` from the live physical arrays (including the
  CIN penalty), closing the “core formula not used live” gap. GFS fallback keeps
  its continuous rain/wind proxies; GEFS overwrites them with real ensemble
  fractions.
- `scripts/fetch_nwp_gefs.R` downloads 31 GEFS members (control + 30 perturbed),
  computes `P(rain ≥ 1 mm/h)`, `P(rain ≥ 15 mm/h)` and `P(gust ≥ 70 km/h)`, and
  merges them into the GFS frames. It is public domain and replaces the
  Open-Meteo blend.
- `refresh_nwp_ecmwf` (Open-Meteo) was removed. ECMWF IFS Open Data artifacts are
  now merged into the `py_frames` at leads 0/3/6 (gust, MSLP, MUCAPE) with GEFS
  preserved; AIFS and 0.1° remain pending.

### Assimilation

- `assimilate_grid` now uses a metric distance (`111.32·cos φ`, `110.57 km/deg`),
  a Gaussian in km (120 km SA / 35 km Paraguay), motion from the observed wind
  (0.75 steering factor, no fixed NE shift), and **negative** assimilation: a dry
  `normal` station inside a false NWP cell reduces storm/rain instead of only
  boosting them.

### Delivery

- The national operational grid is now **165×165 (~6 km)** for display and station
  assimilation, an increase from 110×110. GFS/GEFS remain ~25 km; the fine grid is
  not effective NWP resolution. Verification is still aggregated to 10 km cells.
- The `/api/mvp_hourly.json` payload is served with gzip compression when the
  client advertises `Accept-Encoding: gzip`; the 165×165 national payload compresses
  to ~1.6 MB. Internal physics arrays (`cin`, `shear`, `freezing_level`, `lapse`,
  `pwat`, ensemble fractions) are consumed by `compute_hazard_cell` but are not
  serialized to the public mobile payload.

### Phase-2 assets and integrations

- `scripts/fetch_goes_products.R`: quantitative C08/C13/C15 + GLM ingestion, BTD
  (C08−C13, C13−C15), 10-min cooling rate, parallax-corrected BT and explicit
  FED/MFA/TOE availability. GLM LCFA provides event/group/flash records, not the
  gridded FED/MFA/TOE products; the script records `null` rather than inventing
  them. Offline selftest: 24 checks. The server serves `GET /api/goes/products.json`
  and `GET /api/goes/numeric.json`, uses BT/BTD/cooling in `compute_hazard_cell`,
  and feeds the wake-low cold-cloud flag. Gridded FED/MFA/TOE remain unavailable;
  a flash-density proxy and MFA/TOE proxies from LCFA `flash_area`/`flash_energy`
  are emitted as explicitly labelled proxies.
- `scripts/nowcast_motion.R`: Corfidi downshear vector, displacement-to-motion
  conversion and lead-time blending (1.0/0.5/0.0 at +0/+60/+180 min), with a
  versioned JSON contract. GFS emits 300 hPa/Corfidi fields and the server samples
  the station Corfidi vector for `+1 h`; public ETA vectors use that motion, not the
  fixed NE offset.
- `scripts/nowcast_optical_flow.R`: FFT cross-correlation of consecutive GOES C13
  apparent grids, producing a global observation-derived motion vector at
  `/api/goes/motion.json`. The server blends it 50/50 with Corfidi at +60 min for
  public ETA vectors; it is not yet used for grid assimilation.
- `scripts/fetch_nwp_ecmwf_open.R`: ECMWF Open Data probe plus `--fetch` for
  IFS/AIFS 0.25° (and IFS 0.1° where viable), multi-lead byte-range fields,
  immutable snapshots with retention and a model-to-model GFS bias report. It is
  not a station-truth validation and not an official ECMWF product.
- `scripts/calibrate_thresholds.R`: leave-one-event-out threshold calibration with
  explicit POD/FAR constraints and `insufficient_data` status.
- `scripts/build_verification_dataset.R`: nearest-time join of archived forecast
  snapshots and station observations into the `verify_forecasts.R` CSV contract,
  with skip reasons for missing snapshots/cells.
- `scripts/monitor_sources.py`: external freshness monitor for `/health`,
  `/api/sources`, GOES and ECMWF artifacts, with strict/warning exit codes.

### Verification

- `verify_forecasts.R` adds the Brier decomposition, empirical CRPS (ensemble
  columns), and FSS for 20/40/60 km neighbourhoods (`x_km`/`y_km`), with
  `--selftest` covering perfect, shifted and probabilistic cases.

---

## 3. Tests and reproducible checks

| Check | Result |
|---|---|
| `cargo test --workspace` | 65 server tests + 18 core tests pass |
| `Rscript scripts/verify_forecasts.R --selftest` | OK |
| `Rscript scripts/fetch_nwp_gfs.R /tmp/...` | 8 frames, ~30 MB, physical + Corfidi fields present |
| `make nwp-test` | GFS Corfidi/physics selftest OK |
| `GEFS_MEMBERS=31 GEFS_HOURS=0,3,6,12,18,24 Rscript scripts/fetch_nwp_gefs.R` | 186 member-hours, per-hour probabilities in [0,1] |
| Server smoke test (`/api/mvp_hourly.json`) | HTTP 200, mode `live_gfs_gefs`, `py_grid` 165×165, gzip ~1.6 MB |
| `GET /api/goes/products.json` | HTTP 200, status `ok`, cold-cloud fraction 0.045 |
| `make verify-spatial` | FSS 20/40/60 km and CRPS on spatial/ensemble fixture |
| `make verify-dataset-test` | snapshot/observation join selftest OK |
| `GET /api/goes/numeric.json` | HTTP 200, 165×165 numeric grid, 27,225 cells |
| `make motion-test` | Corfidi/blending selftest OK |
| `make goes-test` | GOES products selftest: 56 checks |
| `make ecmwf-bias` | model-to-model ECMWF/GFS bias report (msl, 10fg, mucape, tp) |
| `make optical-test` | GOES optical-flow selftest: 23 checks |
| `GET /api/goes/motion.json` | HTTP 200, FFT global vector, score 0.957 |
| `GET /api/nwp/ecmwf.json` | HTTP 200, IFS leads 0/3/6, 165×165 artifact |
| `make ecmwf-test` | ECMWF Open Data selftest OK |
| `make ecmwf-station-test` | ECMWF/METAR join selftest OK; real case `insufficient_data` (no temporal overlap) |
| `make calibrate-test` | calibration selftest OK; mock thresholds are synthetic |
| `make monitor-test` | monitor selftest: 13 scenarios, no network |
| `make audit` | OK (unit tests, hashes, SEO/GEO gate, verification selftest) |
| Crossref DOI check | 30/30 resolve, title/journal/year match |

The GFS fetch run also showed that NOMADS intermittently omits PWAT from
multi-variable requests; the script retries with a PWAT-only request and falls
back to a Bolton/profile integration. This is a data-availability issue, not a
model assumption, and the `pwat_estimated` flag records it in the JSON.

---

## 4. Remaining work (Phase 2–3)

1. Quantitative GOES-19 ABI + GLM. BT/BTD/cooling and flash-density/MFA/TOE
   proxies are consumed or emitted; the operational gridded FED/MFA/TOE products
   are not available in the LCFA feed.
2. Optical-flow / Corfidi motion. Both are blended 50/50 for ETA and `+1 h` grid
   assimilation; scale-dependent blending and 850–300 validation remain.
3. FSS/CRPS on a real multi-season archive; the dataset builder, harness and
   spatial fixture are ready but there is no verification archive yet.
4. ECMWF IFS/AIFS Open Data: multi-lead byte-range fetch, IFS 0.1° surface probe,
   AIFS 0.25° (6-hourly), retention, model-to-model GFS bias and a
   METAR/station validation harness exist; the current case has no temporal
   overlap with the frozen event, so real multi-season validation remains.
5. GPU/academic Phase 3: LightningCast/ThunderCast adaptation, CorrDiff/StormCast
   downscaling, generative data assimilation.

---

## 5. References used for the physics decisions

The full 30-item bibliography of the external audit resolves in Crossref. The
decisions above rely specifically on:

- Bruning et al. (2019), *JGR: Atmospheres*, GLM FED/MFA/TOE.
- Kotarba (2026), *AMT*, moist-adiabat cloud-top height and parallax.
- Marion et al. (2019), *GRL*, overshooting-top area.
- Schumacher et al. (2021), *MWR*, RELAMPAGO-CACTI environments (CAPE/CIN/shear).
- Nesbitt et al. (2021), *BAMS*, RELAMPAGO overview.
- Imhoff et al. (2023), *QJRMS*, scale-dependent blending.
- Smith et al. (2024), *NHESS*, pySTEPS optical flow with satellite IR.
- McNicholas & Mass (2021, 2022), *WAF*, PWS pressure QC and mesoscale features.
- Demortier et al. (2024), *NHESS*, PWS pressure assimilation.
