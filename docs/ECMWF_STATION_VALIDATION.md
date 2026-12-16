# ECMWF station validation

**Status:** diagnostic only. `scripts/validate_ecmwf_stations.R` compares the
ECMWF Open Data artifact against METAR point observations. It is the
observational counterpart of the model-to-model `--bias` report in
`docs/ECMWF_OPEN_DATA.md` section 6.4. It does **not** feed the alert engine,
does **not** change any alert threshold and is not a skill score.

Last run: **2026-12-16T12:13Z** for the 8-cycle archived pool (**148 matches**,
573 finite comparisons, `status: ok`), and **2026-12-16T11:08Z** for the single
cycle 2026-12-15T18:00Z (**31 matches**, same status). Both use a tidy METAR
table built from the live archive (665 reports, 20 regional airport stations
in the catalog). The earlier 2026-12-12 default run correctly
returned `insufficient_data` (`n_matches: 0`) because the frozen case and the
then-available cycle did not overlap. See section 6 for the descriptive results
and limits.

## 1. Purpose

The existing bias report compares ECMWF IFS against GFS on the shared
165 × 165 grid. Two models can agree and both be wrong, so that report cannot
answer whether the ECMWF fields are close to what a station actually measured.
This script answers a narrower, auditable question:

> When the ECMWF field is sampled at the nearest grid cell of a METAR station
> at the forecast valid time, how far is it from the station report?

The answer is descriptive. With regional airports in one archived cycle it is not a
verification dataset and cannot support POD/FAR/CSI, FSS or calibration.

## 2. Contract

### 2.1 Command line

```bash
# Offline synthetic checks (no network, no real inputs).
Rscript scripts/validate_ecmwf_stations.R --selftest

# Default run (writes datos/outputs/ecmwf_station_validation.json).
Rscript scripts/validate_ecmwf_stations.R

# Explicit inputs and a temporary report.
Rscript scripts/validate_ecmwf_stations.R \
  --ecmwf datos/archive/nwp/ecmwf_open_latest.json \
  --archive-dir datos/archive/nwp/ecmwf_open \
  --metar auditoria/fase0_linea_base/2026-12-08/derivados/metar_tidy.csv \
  --out /tmp/ecmwf_station_validation.json
```

| Option | Default | Meaning |
|---|---|---|
| `--ecmwf` | `datos/archive/nwp/ecmwf_open_latest.json` | ECMWF latest artifact written by `scripts/fetch_nwp_ecmwf_open.R --fetch` |
| `--archive-dir` | `datos/archive/nwp/ecmwf_open/` | immutable per-cycle/lead snapshots; used only to recover leads the latest artifact does not carry |
| `--metar` | `auditoria/fase0_linea_base/2026-12-08/derivados/metar_tidy.csv` | tidy METAR table in the contract written by `scripts/parse_metar.R` |
| `--out` | `datos/outputs/ecmwf_station_validation.json` | report path; a directory (or a path without `.json`) gets the default file name appended |
| `--selftest` | — | synthetic offline checks; cannot be combined with the other options |

Leads are fixed at **0, 3 and 6 h** and the temporal window at **±30 min**;
there are no flags to change them. Exit code is `0` for every completed run,
including `insufficient_data` and missing inputs, `2` for a bad command line
and `1` for an unexpected internal error.

### 2.2 METAR input

The table must contain `icao` and `time_utc`. Optional columns are used when
present:

| Column | Use | Fallback |
|---|---|---|
| `temp_c` (or `temperature_c`, `t2m_c`, `air_temp_c`) | `2t` comparison | none; `2t` is `not_available_in_observations` |
| `qnh_hpa` | `msl` comparison | none |
| `gust_kmh` | `10fg` comparison | `gust_kt` × 1.852 |
| `wind_kmh` | wind speed | `wind_kt` × 1.852 |
| `wind_dir_deg` | wind direction | none |
| `nil` | NIL reports are excluded | treated as false |

Values outside plausible ranges are discarded before matching: temperature
−60…60 °C, QNH 800…1100 hPa, gust and wind 0…350 km/h, direction 0…360°.
The number discarded per column is recorded under
`inputs.metar.invalid_values`; it is never hidden.

The built-in station catalog now covers **20 regional airports**: 12 in
Paraguay (SGAS, SGES, SGCO, SGEN, SGGR, SGLV, SGME, SGPC, SGPI, SGPJ, SGSJ,
SGSP), 5 in Argentina (SARC, SARE, SARP, SARF, SARI) and 3 in Brazil (SBPP,
SBFI, SBCA). The original five-airport table (SGAS/SGES/SARC/SARE/SARP) is
still the core of the frozen 2026-12-08 case. Coordinates are airport
reference points (about 0.01°, ~1 km, below the
0.25° model resolution). An ICAO absent from the catalog is reported as
`in_catalog: false` and skipped; it is never geolocated by guesswork.

### 2.3 Output

The JSON report is written with `status`, `n_matches` and per-field/per-lead
blocks:

```text
script, mode, status, generated_utc, disclaimer,
inputs (ecmwf/archive_dir/metar paths, existence, METAR rows, NIL rows,
        invalid value counts, time range, stations),
configuration (leads_requested, time_tolerance_minutes, sampling, grid_source),
cycle_utc, leads_used,
grid (W,S,E,N, nx, ny, dlon, dlat),
n_matches, n_comparisons, n_matches_by_lead,
fields (2t, msl, 10fg, wind_speed, wind_direction),
matches (one row per matched station/lead pair),
stations (catalog and bbox membership, report counts, matched pairs),
notes, limitations, errors
```

Every field block has `ecmwf_param`, `observed_column`, `ecmwf_unit`,
`observed_unit`, `conversion`, `status`, `reason`, `n_total` and `by_lead`.
Each per-lead block has `status`, `reason`, `n`, `bias`, `mae`, `rmse`,
`correlation` and `by_station`. `wind_direction` replaces the last four with
`mean_abs_error_deg` and `circular_bias_deg`.

`n_matches` counts matched station/lead pairs. `n_comparisons` counts the
finite pairs actually used by the field statistics, so the two can differ when
a station has no QNH or no gust.

Statuses:

| Status | Meaning |
|---|---|
| `ok` | at least one finite pair was compared |
| `insufficient_data` | no matched pair at all, or no finite pair for that field/lead |
| `not_comparable` | pairs exist but the ECMWF field or unit is unusable |
| `not_available_in_observations` | the METAR table lacks the required column |
| `missing_input` | the artifact or the METAR file does not exist |
| `invalid_input` | a file exists but cannot be parsed |

## 3. Method

### 3.1 Temporal matching

For each lead, the forecast valid time is `cycle_utc + lead_hours`. At each
station the script keeps the report nearest to that time inside ±30 min; ties
are broken by the earlier timestamp. One report per station and lead is used,
so a station cannot contribute twice to the same lead. NIL reports and rows
without a parsable time are excluded. There is no lead interpolation and no
temporal smoothing.

### 3.2 Spatial sampling

The grid geometry is read from the artifact (`bbox` in W,S,E,N order, `nx`,
`ny`), with `config.yml` values as fallback. The artifact is row-major
north-to-south: row 0 is the northern row, column 0 the western one. A station
is mapped to the **nearest cell centre** with a half-cell edge tolerance:

```text
ix_raw = (lon - W) / dlon - 0.5
iy_raw = (N - lat) / dlat - 0.5
```

The nearest integer cell is used. There is **no bilinear interpolation**, no
neighbourhood resampling and no orographic correction. A station outside the
grid is skipped and counted, not clamped to the border.

### 3.3 Compared fields and units

| ECMWF field | Observation | Conversion before comparison | Gate |
|---|---|---|---|
| `2t` | `temp_c` (if present) | none (°C) | ECMWF `unit` must be `degC`/`C` |
| `msl` | `qnh_hpa` | none (hPa) | ECMWF `unit` must be `hPa` |
| `10fg` | `gust_kmh` | ECMWF m/s × 3.6 | ECMWF `unit` must be `m/s` |
| `10u`, `10v` | `wind_kmh` (or kt × 1.852) | vector magnitude m/s × 3.6 | both components `m/s` |
| `10u`, `10v` | `wind_dir_deg` | `(atan2(-u, -v) × 180/π) mod 360` | both components `m/s` |

Bias is always `mean(forecast − observed)` in the observation unit; positive
means the model is higher. MAE and RMSE are computed on the same paired
sample. Pearson correlation is `null` when `n < 2` or either sample has zero
variance. Direction statistics use the wrapped difference in [−180, 180]:
mean absolute error and a circular mean bias. Calm reports (observed speed 0)
and near-calm model cells (speed ≤ 0.5 km/h) are excluded from the direction
statistics because direction is undefined there.

`tp` is **not** compared. It is an accumulation over the lead window, its
ECMWF unit is still `null`/unverified in the `--fetch` artifact, and the METAR
table carries no like-for-like rain accumulation or rain rate. Comparing it
with an instantaneous station observation would be a category error.

## 4. What the statistics mean

They are descriptive paired differences at a handful of points. They are not
a forecast-error decomposition, not a skill score and not a calibrated
probability. In particular:

- The station is a point and the model cell is an area mean; the difference
  includes representativeness error.
- Airports are spatially clustered and many lie outside Paraguay, so the sample
  is not a dense national spatial sample.
- Observations at the same synoptic hour are correlated, and the same METAR
  report is reused across fields; no effective sample size or significance
  test is applied.
- A near-zero bias does not mean the field is right everywhere; it means the
  sampled points happened to average out.

## 5. Selftest

`--selftest` performs no network access and needs no real files. It creates a
synthetic 5 × 5 artifact, a same-cycle snapshot, a synthetic METAR table and a
temporary directory, then verifies:

- nearest-cell sampling (including the edge cell and a station outside the
  grid),
- the temporal match at lead 0 and lead 3, including a 5-minute offset,
- exclusion of a NIL report and rejection of a report 75 min from the valid
  time,
- the expected bias for `2t`, `msl`, `10fg` and wind speed, and the
  meteorological direction conversion,
- that `tp` never appears in the compared fields,
- JSON round-trip,
- `insufficient_data` with zero matches for a disjoint METAR window,
- `missing_input` for an absent artifact.

The expected console line is:

```text
ecmwf station validation selftest: OK
```

## 6. Current results

### 6.1 Archived live cycle 2026-12-15T18:00Z

The auditable run on 2026-12-16 used the live ECMWF Open Data cycle
`2026-12-15T18:00:00Z` (leads 0/3/6 h) and a tidy METAR table built from the
archived raw surface observations (665 deduplicated reports, 20-station
catalog, 16 stations with matched reports in the window):

```text
status: ok | n_matches: 31
leads used: 0, 3, 6
METAR rows: 665
```

| Field | Lead 0 h | Lead 3 h | Lead 6 h |
|---|---:|---:|---:|
| `2t` RMSE (°C) | 0.699 (n=5) | 0.950 (n=16) | 0.908 (n=10) |
| `msl` RMSE (hPa) | 0.629 (n=5) | 1.131 (n=16) | 1.153 (n=10) |
| `wind_speed` RMSE (km/h) | 4.286 (n=5) | 5.945 (n=16) | 3.413 (n=10) |
| `wind_direction` MAE (°) | 38.9 (n=5) | 35.6 (n=13) | 26.7 (n=8) |

`10fg` is `not_comparable` in this window because the matched METAR reports
carried no gust values. The full per-station breakdown, matches and hashes are
frozen in `auditoria/fase0_linea_base/2026-12-16_multimodel_eval/`.

### 6.2 Pooled archived cycles (8 cycles)

`--all-cycles` pools every archived per-cycle snapshot that overlaps the METAR
archive. On 2026-12-16 that was 8 cycles (2026-12-14T06Z to 2026-12-16T00Z),
leads 0/3/6 h: **148 matched station-lead pairs**, 573 finite comparisons,
`status: ok`. Per-cycle matches ranged from 14 to 20.

| Field | Lead 0 h | Lead 3 h | Lead 6 h |
|---|---:|---:|---:|
| `2t` n / RMSE (C) / bias | 44 / 1.250 / +0.123 | 55 / 1.876 / +0.333 | 49 / 2.075 / +0.761 |
| `msl` n / RMSE (hPa) / bias | 44 / 1.010 / +0.304 | 55 / 1.130 / −0.144 | 49 / 1.168 / −0.204 |
| `wind_speed` n / RMSE (km/h) / bias | 44 / 9.990 / −3.662 | 55 / 7.151 / −2.425 | 49 / 10.277 / −3.905 |
| `wind_direction` n / MAE (deg) | 38 / 41.43 | 45 / 45.17 | 41 / 48.93 |
| `10fg` finite pairs | 2 | 2 | 1 |

Cycles and leads are correlated, so pooled rows are not independent samples;
this remains descriptive. `10fg` has only 5 finite gust pairs (sparse METAR
gust reports), so its very large negative bias is noted but not interpreted as
a score. Frozen in
`auditoria/fase0_linea_base/2026-12-16_gefs_members_multicycle/`.

### 6.3 Earlier default run (frozen case)

The original default run on 2026-12-12T03:30Z read the 2026-12-11 18 UTC IFS
artifact and the frozen 2026-12-08 case table; the windows were disjoint and it
correctly returned `insufficient_data` with `n_matches: 0`. That remains a
valid input-coverage demonstration, not negative evidence about ECMWF.

## 7. Limitations

1. **Observation semantics.** METAR is a point 10-minute mean (and a 10-minute
   maximum gust). The ECMWF 0.25° cell is an area mean and the nearest cell is
   sampled without interpolation. Representativeness error is part of every
   difference.
2. **QNH vs MSLP.** QNH is station pressure reduced to sea level with the
   standard atmosphere; the model `msl` is a mean sea level pressure field.
   A small systematic difference is expected and is not a model error.
3. **Gust and wind definitions.** `10fg` is a model gust diagnostic, not the
   same estimator as a 10-minute maximum gust; `10u`/`10v` are instantaneous
   components while the station wind is a 10-minute mean.
4. **Regional airports, not a dense network.** The catalog has 20 airports
   (12 Paraguay, 5 Argentina, 3 Brazil); border points lie outside Paraguay and
   the sample cannot support a dense national spatial verification.
5. **Single cycle, not multi-season.** The 2026-12-16 run covers one archived
   cycle and leads 0/3/6 h. It is far below the 30-events-per-stratum minimum
   in SAP section 9 and says nothing about seasonal or climatological skill.
6. **No radar, satellite or dense network.** There is no radar QPE, no GOES
   cloud-top truth, no GLM lightning and no DMH EMA or barometer network in
   this comparison.
7. **No neighbourhood or uncertainty analysis.** No FSS, no fractions skill
   score, no block bootstrap, no confidence interval and no multiplicity
   correction. Cells and stations are treated as paired points, not as an
   independent sample.
8. **No precipitation comparison.** `tp` is excluded by design (section 3.3).
9. **Fixed leads and window.** Only leads 0/3/6 h of one cycle and ±30 min are
   supported. There is no lead interpolation and no alternative window.
10. **Catalog in code.** Adding a station requires editing the built-in
    catalog; there is no `--stations` file yet.
11. **Governance.** The report does not change any threshold, is not a skill
    score, is not connected to `clima-server` and must not be used in a public
    message while `shadow_mode: true`.

## 8. Reproduce

```bash
Rscript -e 'invisible(parse("scripts/validate_ecmwf_stations.R"))'
Rscript scripts/validate_ecmwf_stations.R --selftest
Rscript scripts/validate_ecmwf_stations.R --out /tmp/ecmwf_station_validation.json
python3 -c "import json;d=json.load(open('/tmp/ecmwf_station_validation.json'));print(d['status'],d['n_matches'],d['cycle_utc'])"
```

On the VPS this is automated daily by `ecmwf_validation_tick.sh` (06:20 host
time) calling `scripts/refresh_ecmwf_validation.sh`; it rebuilds the tidy
METAR table, refreshes both the single-cycle and `--all-cycles` reports, and
refreshes `p2_readiness.json`. Logs stay in `/var/log/ara-ecmwf-validation.log`.

For a manual archived live cycle, generate the tidy METAR table with
`scripts/build_metar_tidy_from_archive.py` and run the validator with
`--ecmwf datos/archive/nwp/ecmwf_open_latest.json --archive-dir
datos/archive/nwp/ecmwf_open --metar datos/outputs/metar_tidy_archive.csv`.
A run over a METAR table that covers the forecast valid times prints `ok` with
a positive `n_matches` (31 on 2026-12-16).

## 9. Change log

- 2026-12-16: station catalog expanded to 20 regional airports; snapshot regex
  accepts the current `ecmwf_open_ifs_0p25_*` snapshot names; archived live run
  `2026-12-15T18Z` matched 31 station-lead pairs with `status=ok`
  (`2t`, `msl`, wind speed/direction; `10fg` not comparable in this window).
- 2026-12-12: script and document created. Point validation of `2t`, `msl`,
  `10fg` and wind (speed/direction) with nearest-cell sampling, ±30 min
  matching, per-station bias and an offline selftest. `tp` excluded. Default
  run is `insufficient_data` because the frozen METAR case and the available
  ECMWF cycle do not overlap. No threshold, alert or `clima-server` change.
