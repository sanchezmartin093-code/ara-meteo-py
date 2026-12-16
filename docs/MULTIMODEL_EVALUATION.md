# Multi-model W1 evaluation — GEFS, ECMWF and satellite

**Status:** descriptive evaluation, **not a skill claim**. **Date:** 2026-12-16.
**Frozen artifacts:** `auditoria/fase0_linea_base/2026-12-16_multimodel_eval/`.
**Related:** [`W1_HINDCAST_REPORT.md`](W1_HINDCAST_REPORT.md),
[`ECMWF_STATION_VALIDATION.md`](ECMWF_STATION_VALIDATION.md),
[`ENSEMBLE_VERIFICATION.md`](ENSEMBLE_VERIFICATION.md),
[`P2_READINESS.md`](P2_READINESS.md).

## 1. Why this exists

The deterministic GFS 0.25° W1 hindcast had POD 0 at 90 km/h. This evaluation
reuses the same W1 station catalogue, event split, verification harness and
audit rules for the other available models, without changing `shadow_mode`,
thresholds or the public alert contract.

## 2. GEFS ensemble mean/spread summary (5 seasons)

- **Product:** NOAA GEFS 0.25° `geavg` (ensemble mean) and `gespr` (ensemble
  standard deviation) surface `GUST` fields, historical AWS archive.
- **Method:** for each event the nearest 6-hourly cycle / 3-hourly lead is
  sampled at the station grid cell and converted to a Gaussian tail probability
  `P(GUST ≥ 90 km/h)`. This is a parameterisation of the official ensemble
  mean/spread, **not** the 31-member fraction product. Pairing tolerance is
  ±90 min because GEFS leads are 3-hourly.
- **Data:** 151 observations used / 151, 151 rows, 140 event IDs, 31 W1
  positives, 120 negatives, 151/151 with catalog cell, split 88 train / 32
  validation / 31 test.
- **Result:** POD 0.000, CSI 0.000, Brier 0.2053, BSS −0.2583. Maximum
  probability in the dataset is 0.0109 (0.000 on the 31 positive events); the
  Brier decomposition has resolution 0. Reliability is 0.0421 because the
  coarse ensemble mean gust is far below 90 km/h at station scale.
- **Interpretation:** a negative coarse-resolution baseline. It must not be
  presented as the 31-member GEFS probability product; full member fractions
  and/or bias correction are the next step if GEFS is used for W1.

Command: `make hindcast-gefs`.

## 2.1 GEFS 31-member fraction hindcast (5 seasons, actual members)

Scripts: `fetch_gefs_members_hindcast.py`,
`hindcast_snapshot_gefs_members.R`, `hindcast_gefs_members_run.py`
(`make hindcast-gefs-members`). For the same 151 observations it downloaded
the surface GUST field of all **31 GEFS members** (`gec00`, `gep01`..`gep30`,
0.5° `pgrb2bp5`) for the nearest 3-hourly lead and computed the real member
fraction `P(GUST >= 90 km/h)`; 151/151 events downloaded, 0 errors.

| Item | Value |
|---|---:|
| Members | 31 |
| Verification rows / observations used | 151 / 151 |
| Events / positives | 140 / 31 |
| Rows with catalog cell | 151 / 151 |
| Split | 88 train / 32 validation / 31 test |
| Station-cell probability max | 0.000 (all 151 rows) |
| POD / CSI / FAR | 0.000 / 0.000 / undefined |
| Brier / BSS | 0.2053 / −0.2583 |

The member field has nonzero exceedance cells elsewhere in the domain, but
**no member reaches 90 km/h at any matched station cell** in the 151 rows.
Thus the actual 31-member product confirms the negative result of the summary
product at station scale; it is not a calibrated probability and does not
unlock P2. Frozen under
`auditoria/fase0_linea_base/2026-12-16_gefs_members_multicycle/`.

## 3. ECMWF IFS Open Data station validation (archived cycles)

- **Data:** cycle 2026-12-15T18:00Z, leads 0/3/6 h, METAR tidy table built from
  the live archive (665 deduplicated station reports), **20 regional airport
  stations** in the catalog, **31 matched station-lead pairs**, status `ok`.
- **Compared fields:** temperature (`2t`), mean sea level pressure (`msl`) and
  10 m wind speed/direction. `10fg` was not comparable in this window because
  the matched reports carried no gust values.
- **RMSE by lead (0/3/6 h):**
  - `2t`: **0.699 / 0.950 / 0.908 °C**; lead-3 correlation 0.947.
  - `msl`: **0.629 / 1.131 / 1.153 hPa**; lead-3 correlation 0.800.
  - `wind_speed`: **4.286 / 5.945 / 3.413 km/h**; direction MAE
    **38.9 / 35.6 / 26.7°**.
- **One-cycle limitation:** the single cycle above is a descriptive
  station-point diagnostic, not W1 POD/FAR/CSI.

### 3.1 Pooled archived cycles (8 cycles)

`validate_ecmwf_stations.R --all-cycles` pools all available archived ECMWF
Open Data cycles that overlap the live METAR archive. On 2026-12-16 this was
**8 cycles** (2026-12-14T06Z through 2026-12-16T00Z), leads 0/3/6 h:
**148 matched station-lead pairs** and **573 finite field comparisons**,
`status: ok` (cycles are overlapping and not independent).

| Field | Lead 0 h | Lead 3 h | Lead 6 h |
|---|---:|---:|---:|
| `2t` n / RMSE (C) / bias | 44 / 1.250 / +0.123 | 55 / 1.876 / +0.333 | 49 / 2.075 / +0.761 |
| `msl` n / RMSE (hPa) / bias | 44 / 1.010 / +0.304 | 55 / 1.130 / −0.144 | 49 / 1.168 / −0.204 |
| `wind_speed` n / RMSE (km/h) / bias | 44 / 9.990 / −3.662 | 55 / 7.151 / −2.425 | 49 / 10.277 / −3.905 |
| `wind_direction` n / MAE (deg) | 38 / 41.43 | 45 / 45.17 | 41 / 48.93 |
| `10fg` finite pairs | 2 | 2 | 1 |

`10fg` has only 5 finite gust pairs across the archive (METAR gust reports are
sparse); the large negative bias is suggestive of the same coarse-resolution
gust under-estimate seen in GFS/GEFS, but the n is far too small to interpret
as a score. ECMWF Open Data remains a rolling archive (~4 days) and cannot
provide a multi-season historical W1 reforecast. The P2 `multimodel_blend`
gate still remains blocked by archive span/coverage (4.13 days < 180,
73.1 % < 90 %), although its station-validation evidence is now 8 cycles /
148 matches (`status=ok`).

## 4. Satellite C13 motion-ensemble verification (production artifact)

The satellite evaluation already runs on archived GOES-19 C13 triples using
non-overlapping triples and leave-one-case-out spread selection:

- **52 non-overlapping triples over 3 distinct UTC days** (production
  2026-12-16).
- Raw CRPS **4.923 → calibrated 4.612**; calibrated Brier **0.0409**.
- **Status `descriptive`**: fewer than 30 independent days and the target is a
  cold-cloud brightness-temperature proxy, not W1 station/impact truth. It does
  not unlock `ensemble_calibration`.

## 5. Exploratory calibrated multi-model blend (GFS env + GEFS summary)

After showing that raw deterministic GFS and GEFS summary fail at the 90 km/h
threshold, we scripted an exploratory **L2-regularised logistic blend** in
`scripts/fit_w1_calibrated_blend.R` using 151 station events and eight
physically motivated features:

- GFS 0.25°: `gfs_gust_kmh`, `gfs_mucape_jkg`, `gfs_cin_jkg`, `gfs_shear_ms`,
  `gfs_sallj_flag`, `gfs_pwat_mm`;
- GEFS 0.25° summary: `gefs_mean_kmh`, `gefs_spread_kmh`.

Features come from the frozen W1 feature table (`make hindcast-w1-blend`);
scaling is fitted on train only; `lambda` is selected on validation only; the
test split is untouched. Splits: **88 train / 32 validation / 31 test**
(positives: 15 / 11 / 5). The final model refits on train+validation (120 rows)
with validation-selected `lambda=50`.

| Metric (test split, n=31, 5 positives) | Value |
|---|---:|
| Brier | 0.1259 |
| BSS vs train prevalence | 0.0902 |
| AUC | 0.8077 |
| Log loss | 0.4153 |
| Probability range | 0.141–0.311 |
| Shared harness BSS vs test prevalence | 0.0696 (95% CI −0.440 to 0.150) |
| 0.5-threshold alerts | 0 (POD 0, FAR undefined) |

Rerunning the same blend with the **actual 31-member GEFS mean/spread
features** (`w1_features_members.csv`) gives nearly identical held-out results:
Brier **0.1260**, BSS vs train prevalence **0.0893**, AUC **0.8154**, log loss
0.4157, probabilities 0.143–0.309, 0 alerts at 0.5; shared-harness BSS 0.0687
with 95 % CI −0.437 to 0.150. The member fraction itself is 0 at all matched
station cells, so it adds a column but no station-level signal in this sample.

This is an **exploratory candidate, not a skill claim or P2 unlock**. The
ranking signal is suggestive (AUC ~0.81), but only five test positives exist,
the Brier-skill confidence interval includes zero, probabilities are
underconfident and no event reaches 0.5. Reliability on the test split is
weak (three probability bins with 11/19/1 rows), so it cannot define operational
thresholds. Status remains `exploratory_descriptive_not_p2_ready`; the summary
artifacts are in `auditoria/fase0_linea_base/2026-12-16_w1_blend/` and the
member-feature rerun in
`auditoria/fase0_linea_base/2026-12-16_gefs_members_multicycle/`. Reproduce
with `make hindcast-w1-blend` and `make hindcast-w1-blend-members`.

### 5.1 Satellite GLM lightning feature (forecast-cycle issue time)

To test the satellite coupling without temporal leakage, GLM-L2-LCFA files from
GOES-16 (before 2025-04-04) and GOES-19 (afterwards) were fetched **around the
forecast cycle issue time** (2 files covering ±20 s around the nearest 6-hourly
cycle), not around the target event time. A concurrent event-time extraction
was tested and explicitly rejected as leakage for a 0–6 h predictor.

- **151/151 events** with `status: ok`, 79,032 flashes total in the downloaded
  2-minute windows; `glm_flash_count_100km` is the number of flashes within
  100 km of the station.
- Positives: n=31, zero in 9, median 12, mean 20.6, max 111.
- Negatives: n=120, zero in 67, median 0, mean 6.2, max 82.

Adding this cycle-issue GLM count as a ninth feature to the same L2 logistic
blend (`make hindcast-w1-blend-glm`, validation-selected lambda 50) gives an
exploratory held-out test result:

| Metric (test n=31, 5 positives) | Value |
|---|---:|
| Brier | 0.1062 |
| BSS vs train prevalence | 0.2320 |
| AUC | 0.7923 |
| Log loss | 0.3736 |
| Probability range | 0.135–0.536 |
| Harness hits / misses / false alarms | 2 / 3 / 0 |
| Harness POD / FAR / CSI | 0.40 / 0.00 / 0.40 |
| Harness BSS (95% CI) | 0.2146 (−0.490 to 0.394) |

The Brier score improves versus the base member blend (0.1260), but AUC is
slightly lower (0.792 vs 0.815), only 5 test positives exist, the BSS CI
includes zero, and the feature set/model variant is exploratory rather than
pre-registered. It is frozen as `exploratory_descriptive_not_p2_ready` in
`auditoria/fase0_linea_base/2026-12-16_w1_blend_glm/`; it does not unlock P2 or
change alerts.

## 6. Joint conclusion

None of the three models or the exploratory blend currently provides a
calibrated W1 probability that would justify changing alert thresholds or
unlocking P2:

1. GFS deterministic, GEFS mean/spread summary and the actual 31-member GEFS
   fraction all fail at 90 km/h at matched station cells due coarse resolution;
   a raw threshold reduction produces unacceptable FAR.
2. ECMWF Open Data gives a useful point diagnostic for temperature, pressure
   and wind over recent cycles, but has no season-long historical W1 archive
   from the open stream.
3. Satellite C13 verification is descriptive over 3 days and targets a proxy,
   not surface W1 truth.
4. The GFS+GEFS logistic blend shows exploratory ranking signal on 31 test
   rows/5 positives, but its uncertainty includes no skill and probabilities
   do not support an alert threshold.
5. Adding a **forecast-cycle-time GLM lightning count** improves the
   exploratory held-out Brier score (0.1062 vs 0.1260) with 2/5 hits and 0 false
   alarms at 0.5, but AUC is slightly lower, only five positives exist and the
   BSS 95% CI still includes zero. It is an exploratory satellite signal, not
   a calibrated operational model.

Actual 31-member GEFS is now evaluated on the same splits and is also negative
at 90 km/h. Remaining scientific steps are: bias-corrected physical features
or higher-resolution convection-allowing models; sustain a multi-season ECMWF
archive (the open rolling stream cannot provide one); couple satellite
features to W1 station/impact labels; and expand the sample before freezing
the SAP or considering any operational threshold.
