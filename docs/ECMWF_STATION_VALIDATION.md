# ECMWF station validation

**Status:** diagnostic only. `scripts/validate_ecmwf_stations.R` compares the
ECMWF Open Data artifact against METAR point observations. It is the
observational counterpart of the model-to-model `--bias` report in
`docs/ECMWF_OPEN_DATA.md` section 6.4. It does **not** feed the alert engine,
does **not** change any alert threshold and is not a skill score.

Last run: **2026-12-12T03:30Z**. The default invocation returned
`status: insufficient_data` with `n_matches: 0` because the frozen METAR case
(2026-12-07 12 UTC to 2026-12-09 12 UTC) and the available ECMWF cycle
(2026-12-11 18 UTC, leads 0/3/6 h) do not overlap in time. No row was invented
to force a match. See section 6.

## 1. Purpose

The existing bias report compares ECMWF IFS against GFS on the shared
165 × 165 grid. Two models can agree and both be wrong, so that report cannot
answer whether the ECMWF fields are close to what a station actually measured.
This script answers a narrower, auditable question:

> When the ECMWF field is sampled at the nearest grid cell of a METAR station
> at the forecast valid time, how far is it from the station report?

The answer is descriptive. With five airports in one event it is not a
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

The built-in station catalog covers the five ICAOs of the frozen case:

| ICAO | Place | Latitude | Longitude |
|---|---|---|---|
| SGAS | Silvio Pettirossi, Luque, Paraguay | −25.2398 | −57.5192 |
| SGES | Guaraní, Ciudad del Este, Paraguay | −25.4546 | −54.8436 |
| SARC | Corrientes, Argentina | −27.4455 | −58.7619 |
| SARE | Resistencia, Argentina | −27.4499 | −59.0561 |
| SARP | Posadas, Argentina | −27.3858 | −55.9707 |

Coordinates are airport reference points (about 0.01°, ~1 km, below the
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
- The five stations are spatially clustered and three of them are in
  Argentina, so the sample is not national.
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

### 6.1 Default run (frozen case)

The default run on 2026-12-12T03:30Z read the 2026-12-11 18 UTC IFS artifact
(leads 0/3/6 h) and the frozen 2026-12-08 case table (270 rows, 24 NIL). It
returned:

```text
status: insufficient_data
n_matches: 0
n_comparisons: 0
METAR window:       2026-12-07T12:00Z to 2026-12-09T12:00Z
Forecast valid:     2026-12-11T18:00Z to 2026-12-12T00:00Z
```

The windows are disjoint. This is an input-coverage result, not evidence for
or against ECMWF. A real station validation requires either an ECMWF artifact
from the case window or METAR observations covering the artifact cycle. Until
then the default report is intentionally `insufficient_data`.

The frozen table also has no temperature column, so `2t` is reported as
`not_available_in_observations` even when matches exist. The raw METAR reports
do contain temperature (`25/21`); the gap is in `parse_metar.R`'s tidy output,
not in the model or the archive.

### 6.2 Supplemental live-window spot check (not auditable)

A one-off run against the live METAR capture in `datos/archive/surface/`
(2026-12-11 20 UTC to 2026-12-12 03 UTC, parsed to a temporary tidy table)
produced `status: ok` with **10 matched station/lead pairs** (five stations at
lead 3 h and five at lead 6 h; lead 0 had no report inside ±30 min). Pressure
and temperature were close to the reports, wind speed had a small positive
bias and wind direction a large angular spread, and no station reported a gust
in that window so `10fg` had no finite pairs.

This check is **not** part of the default path: the live capture is a raw text
archive, it is gitignored, and it is not a second event or a multi-season
sample. It only demonstrates that the matching and statistics work on real
observations. The auditable artifact is the JSON written by the command, not
this paragraph.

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
4. **Few stations.** Five airports, two in Paraguay and three in Argentina.
   The sample is not national and cannot support a spatial verification or a
   regional conclusion.
5. **Single case, not multi-season.** The frozen 2026-12-08 case covers about
   48 h of one event. It is far below the 30-events-per-stratum minimum in
   SAP section 9 and says nothing about seasonal or climatological skill.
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

For the default inputs the Python line prints
`insufficient_data 0 2026-12-11T18:00:00Z`. A run over a METAR table that
covers the forecast valid times prints `ok` with a positive `n_matches`.

## 9. Change log

- 2026-12-12: script and document created. Point validation of `2t`, `msl`,
  `10fg` and wind (speed/direction) with nearest-cell sampling, ±30 min
  matching, per-station bias and an offline selftest. `tp` excluded. Default
  run is `insufficient_data` because the frozen METAR case and the available
  ECMWF cycle do not overlap. No threshold, alert or `clima-server` change.
