# Continuous station verification (rain, storm, gust, pressure)

**Status:** Phase 1 implementation (2026-12-19). Descriptive only; not a
calibrated probabilistic skill claim and not an alert product.

## What it does

Every 10-minute nowcast refresh (`refresh_nowcast_artifacts.sh`, cron
`nowcast_tick.sh`) runs:

1. `scripts/build_station_verification.py` — pairs archived live snapshots
   (`datos/archive/snapshots/mvp_*.json.gz`) with archived surface observations:
   - DMH EMAs (rain 10-min accumulation, sustained wind, QNH, temperature);
   - OMBG-UNA (10-min rain reconstructed from `dailyrainin`, gust, QNH);
   - METAR/SPECI (wind, gust, QNH, present weather; no rain amount).
2. `scripts/score_station_verification.R` — scores pairs in R by lead window
   and event with contingency tables and descriptive index Brier scores.

The pair connector samples the 165×165 Paraguay grid at each station location
(nearest cell, recording grid-to-station distance), matches the forecast valid
time to the closest observation within ±15 min, and excludes `demo_fallback`
snapshots. Repeated 10-minute snapshots of the same NWP cycle are deduplicated
using the earliest snapshot per cycle so rows are not pseudo-replicated.

Shadow snapshots include `hazard_model_version` plus the hazard indices and two
additional fields sampled at each station: `rain_mmh` (deterministic
multi-model QPF rate, GFS/ECMWF blend) and `rain_torrential` (raw GEFS P30
index). `hazard_model_version` identifies the model era (`qpf-v3-ecmwf-blend`
for the ECMWF blend and deterministic support). Legacy snapshots without it
are kept in `pairs.csv` for audit but **excluded from scoring by default**,
because pre-fix cycles had a broken GEFS APCP ingestion. Pass
`ARA_VERIFY_INCLUDE_LEGACY=1` (or `--include-legacy`) to score them anyway.

## Outputs

```text
datos/outputs/station_verification.json          # API / scorer artifact
datos/outputs/station_verification_summary.csv   # strata table
datos/outputs/station_verification_pairs.csv     # auditable pairs
datos/outputs/station_verification_pairs_meta.json
```

API: `GET /api/nowcast/station-verification` (404 `pending` if no artifact).
Contract: `ara-alert/station-verification/v1`.

## Metrics

Default forecast index cut is 50/100 (`--index-threshold`). Observed events:

- heavy rain: `>= 15 mm/h` (10-min accumulation × 6);
- torrential rain: `>= 30 mm/h` (also used as heavy-rain proxy for
  `flash_flood`; this is not an observed raudal);
- storm: any observed heavy rain, gust `>= 70 km/h`, or TS present weather;
- gust: `>= 70` and `>= 90 km/h`.

Forecast fields per metric:

- `rain_heavy_ge15mmh` / `rain_torrential_ge30mmh`: P15 index `forecast_rain`
  cut at 50/100;
- `rain_heavy_ge15mmh_rate` / `rain_torrential_ge30mmh_rate`: deterministic
  QPF `forecast_rain_mmh` cut at 15 and 30 mm/h;
- `rain_torrential_ge30mmh_p30`: raw GEFS P30 index `forecast_rain_torrential`
  cut at 50/100;
- `storm_observed`: `forecast_storm` index cut at 50/100;
- `raudal_proxy_torrential`: `forecast_flash_flood` index cut at 50/100
  (heavy-rain proxy, not an observed raudal);
- `gust_ge70kmh` / `gust_ge90kmh`: `forecast_wind_gust` cut at 50/100.

Rows include lead windows `0-3h`, `3-6h`, `6-12h`, `12-24h`, `>24h`. Each
stratum reports PI (hits/misses/false alarms/correct negatives), POD, FAR, CSI,
frequency bias, accuracy, Wilson 95% CIs and `brier_index_descriptive`, plus
`threshold` and `threshold_kind` (`index_0_100` or `mm_per_h`).
`sample_sufficient` is true only with `n >= 30`, `>= 30` positives and `>= 30`
negatives; otherwise the row is marked `insufficient_sample`. These are
descriptive scores on uncalibrated hazard indices.

`rain_rate_skill` in the JSON artifact reports continuous QPF diagnostics per
lead window: `forecast_mean_mmh`, `observed_mean_mmh`, `bias_mmh` (forecast
minus observed), `mae_mmh`, `rmse_mmh` and `correlation` for finite paired
`forecast_rain_mmh` / `obs_rain_mmh` rows. `rain_rate_by_station` reports the
same continuous diagnostics grouped by station (`n`, means, bias, MAE, RMSE) as
a descriptive precursor to per-station MOS bias correction; no correction is
applied unless a station reaches a sufficient sample. Both are descriptive, not
a calibrated skill claim.

## Commands

```bash
make station-verify-test   # offline Python + R selftests
make station-verify        # build pairs and score from the local archive
```

Environment: `ARA_ARCHIVE_DIR`, `ARA_OUTPUTS_DIR`,
`ARA_VERIFY_LOOKBACK_HOURS` (default 48), `ARA_VERIFY_TOLERANCE_MIN` (15),
`ARA_VERIFY_INCLUDE_LEGACY` (default 0).
The wrapper stages outputs and moves them atomically; failure keeps the
previous valid artifact.

## Verification integrity rules

- No observation is invented; a pair exists only with an archived observation
  inside the tolerance.
- Future observations are never used when an <= valid-time observation within
  tolerance exists.
- `demo_fallback` snapshots are excluded.
- OMBG 5-min rows are reconstructed into 10-min accumulations; overlapping
  archive snapshots are deduplicated by observation time.
- METAR `RE*` recent-weather tokens are ignored as active phenomena.
- Rain METAR is not treated as a measured amount.
