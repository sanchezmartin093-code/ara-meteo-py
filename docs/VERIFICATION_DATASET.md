# Verification dataset builder — Ára Alert

**Script:** `scripts/build_verification_dataset.R`
**Status:** harness + dataset builder. It does **not** verify the model and it does
**not** produce a skill result.
**Scope:** convert archived forecast snapshots plus station observations into the
event-level CSV consumed by `scripts/verify_forecasts.R`.
**Not in scope:** issuing alerts, changing the frozen SAP, selecting thresholds,
or filling gaps with assumed “no event” values.

Read this together with `docs/SAP.md` (sections 2–3, 7–9), `docs/VERIFICATION_PROTOCOL.md`
(units, lead windows, contingency table, minimum sample size) and `docs/CALIBRATION.md`
(the downstream consumer of the same event table).

---

## 1. Why this file exists

`scripts/verify_forecasts.R` requires one row per event × lead window:

```text
event_id, regime, lead_window, forecast_prob, observed
```

The builder additionally writes `impact_level`, `verification_cell_id` and
`split`. The verification harness ignores the extra columns; they make the input
traceable to the 10 km catalog and to a chronological event-level partition.

The operational archive stores something different: forecast **snapshots**
(`datos/archive/snapshots/mvp_*.json`) with gridded probability fields for several
forecast hours, and station observations with a binary outcome. This script is the
only supported bridge between the two. It exists so that the verification input is
reproducible and auditable instead of being assembled by hand.

The central rule is **no invented truth**:

- a missing snapshot, frame, station cell or probability produces a `skip_reason`,
  never a fabricated `forecast_prob = 0` or `observed = 0`;
- an observation is used only when `observed` is exactly `0` or `1`;
- an empty or one-class dataset is reported as `empty` / `insufficient_data`, not as
  evidence of no skill.

> **Current state of the repository:** there is no curated multi-season station
> observation archive and the snapshot fields are MVP/experimental. Running the
> builder on the operational `datos/archive/snapshots` without a real observation
> archive yields an empty table. The separate hindcast catalogue
> (`datos/hindcast/`) is a descriptive 33-event baseline, not the operational
> archive and not a verification result.

---

## 2. Inputs

### 2.1 Forecast snapshots

Directory given by `--snapshots-dir` (default `datos/archive/snapshots`). Files are
matched as `mvp_*.json`; if none match, any `*.json` is attempted.

Each snapshot must contain:

| Field | Required | Meaning |
|---|---|---|
| `meta.generated_utc` | yes, or parseable filename | Forecast issue time, ISO-8601 UTC. |
| `meta.grid` | yes when `frames` is used | `{bbox: [W, S, E, N], nx, ny}` for the global grid. |
| `frames` | yes | Object keyed by forecast hour; each frame has `storm`, `wind_gust`, `rain`, `hail_proxy`, `flash_flood` arrays. |
| `meta.py_grid` + `py_frames` | optional | National grid (~6 km display/assimilation grid). Used **instead of** `frames` when both are structurally valid. |

Grid convention (from `scripts/generate_mvp_grid.py`): row-major arrays, **row 0 is
north**, `nx` columns west→east, `ny` rows north→south. Array length must be
`nx * ny`. Values are quantised percentages in `[0, 100]`; the builder divides by
100 to obtain a probability in `[0, 1]`.

If `py_frames` exists and `py_grid` is valid, the builder samples `py_frames`. It
falls back to `frames` only when the national structure is absent or structurally
invalid. There is no silent per-station grid switching: a station outside the chosen
grid is skipped as `station_outside_grid` and reported in the audit.

### 2.2 Station observations

CSV given by `--observations`. Minimum columns:

| Column | Type | Meaning |
|---|---|---|
| `station_id` | string | Station identifier (DMH/EMA, METAR, etc.). |
| `observed_at_utc` | ISO-8601 UTC | Truth timestamp. |
| `lat` | numeric | Station latitude, decimal degrees. |
| `lon` | numeric | Station longitude, decimal degrees. |
| `observed` | 0/1 | Event observed (`1`) or not (`0`) for the selected hazard. |
| `regime` | string, optional | `MCS`, `wake_low`, `isolated`, `front`, … Used for stratification and `event_id`. Missing/blank → `--default-regime` (default `unknown`). |
| `quality_flag` | string, optional | If present and non-blank, only `ok` (case-insensitive) is accepted. Other values are skipped as `quality_flag_rejected`. |
| `impact_level` | string, optional | `low`, `moderate`, `high` or `extreme`; carried to the output for impact-stratified verification. Invalid values abort the build. |

Example:

```csv
station_id,observed_at_utc,lat,lon,observed,regime
SGAS,2026-12-12T01:13:08Z,-25.240,-57.519,0,MCS
OMBG,2026-12-12T01:13:08Z,-25.335,-57.516,1,MCS
```

The script does not infer truth from a wind/rain magnitude, a METAR remark or a
snapshot. A magnitude-to-event conversion must happen upstream, under the event
definitions in `docs/SAP.md` §2, and be documented.

Duplicate records with the same `station_id` and `observed_at_utc` are rejected as
`duplicate_observation` after the first occurrence; keeping both would double-count
the same truth in the bootstrap.

### 2.3 Verification catalog

`--catalog` points to the generated 10 km catalog
(`datos/static/verification_catalog/verification_cells.csv` by default). The
builder attaches `verification_cell_id` to every row using:

1. an exact `station:<id>` match in the catalog's `target_ids`;
2. otherwise, the containing 10 km box with the closest centre;
3. otherwise, an empty value.

It never invents an identifier. If the catalog is absent, the build still runs,
but `verification_cell_id` is empty and the audit records
`inputs.catalog.status = not_available`. The catalog and its limitations are
documented in [`VERIFICATION_CATALOG.md`](VERIFICATION_CATALOG.md).

---

## 3. Pairing rule

For each observation, the script considers every snapshot frame whose **valid time**
(`snapshot issue time + forecast hour`) lies within `--max-gap-min` (default `30`) of
`observed_at_utc`. A frame issued after the observation is never used.

For each of the four lead windows it keeps at most one row, choosing the candidate
with:

1. the smallest absolute difference between frame valid time and observation time;
2. then the shortest forecast hour;
3. then the earliest issue time.

This is the only pairing that keeps truth and forecast lead aligned: an observation
at 02:00 is compared with the frame valid at 02:00, whether that frame was issued by
a snapshot at 02:00 (`h = 0`), 01:00 (`h = 1`), 00:00 (`h = 2`) or 20:00 the previous
day (`h = 6`). A single snapshot pair (one observation, one nearest snapshot) cannot
populate the 6–18 h window; the archive must contain the earlier snapshot that was
forecasting that window. If it does not, the row is absent, not zero.

`--max-gap-min` is a matching tolerance, not a lead limit. For nowcast-only
verification the default `30` is appropriate. To verify longer leads, the archive
must contain frames valid at the observation time and the caller may increase the
tolerance; the audit records the value used.

### 3.1 Lead windows

`lead_window` is derived from the selected frame hour, not from the wall-clock gap:

| Frame hour | `lead_window` |
|---|---|
| `0` | `0-30min` |
| `1` | `30-120min` |
| `2`, `3` | `2-6h` |
| `6`, `12`, `18` | `6-18h` |
| `24` | out of scope (skipped, `frame_outside_lead_scope`) |

The boundaries follow the SAP/protocol windows. A frame whose hour falls outside
`[0, 18]` is never emitted.

### 3.2 Grid sampling

The station is mapped to the **nearest cell** (no interpolation):

```text
ix = round((lon - W) / dlon)
iy = round((N - lat) / dlat)
probability = field[iy * nx + ix] / 100
```

A half-cell tolerance is allowed at the grid edge. A station farther than half a
cell outside the grid is skipped. A cell is rejected if it is null/NA, if the field
is absent from the frame, if the array length does not match `nx * ny`, or if the
value is outside `[0, 100]`.

### 3.3 `event_id`

`event_id` groups rows that belong to the same temporal event and regime:

```text
evt_<UTC floor to --event-round-min>_<sanitised regime>
```

Example with the default 60-minute rounding:
`evt_20261212T0100Z_mcs`. All lead windows of the same observation share one
`event_id`, so the block bootstrap in `verify_forecasts.R` resamples events rather
than correlated rows. Two stations observing the same hour and regime also share an
event; that is intentional at this stage and should be revisited if the archive
supports a stricter event clustering.

### 3.4 Event-level chronological split

The builder assigns `split = train|validation|test` by **event time**, not by
row or by random minute:

- distinct event times are sorted;
- the first 60% go to `train`, the next 20% to `validation`, the last 20% to
  `test`;
- rows sharing the same event time always share a split;
- with fewer than three distinct event times, all rows go to `train` and the
  audit reports `insufficient_data`.

The fractions are configurable with `--train-fraction` and
`--validation-fraction`. This is a reproducibility aid, **not** a substitute for
the frozen SAP, prospective shadow mode or a formal pre-registration. The audit
checks that no event or timestamp appears in more than one split and that the
train block strictly precedes validation, which strictly precedes test.

---

## 4. Output

### 4.1 Verification CSV

The harness columns plus the traceability columns, in this order:

```csv
event_id,regime,lead_window,forecast_prob,observed,impact_level,verification_cell_id,split
```

- comma separator, dot decimal, UTF-8 without BOM;
- header unquoted, character fields quoted with doubled quotes when needed;
- `forecast_prob` in `[0, 1]`; `observed` in `{0, 1}`;
- `impact_level` is optional: `low|moderate|high|extreme` or empty;
- `verification_cell_id` is the catalog ID or empty;
- `split` is `train`, `validation`, `test` or empty;
- deterministic row order: observation time, station, lead-window order;
- an empty build writes the header only.

This CSV is an **input** to verification, not a result. `model_version` is not
written by this builder; `verify_forecasts.R` reports it as `null` unless the CSV is
later enriched.

### 4.2 Audit JSON

Written to `--audit-out` (default
`datos/outputs/verification_dataset_audit.json`). Main fields:

| Field | Meaning |
|---|---|
| `schema` | `ara-alert/verification-dataset/v1`. |
| `generated_utc` | Build timestamp (override with `--generated-utc`). |
| `status` | `ok` when rows exist, `empty` otherwise. |
| `sufficiency` | `ok` only with ≥ 30 events and both outcome classes; otherwise `insufficient_data` (SAP §9). |
| `is_verification_result` | Always `false`. |
| `mock` | `true` for `--selftest`, `--mock`, or paths containing `mock`. |
| `inputs.snapshots` | File count, loaded/failed count, per-file SHA-256, issue time, grid source, frames, combined hash. |
| `inputs.observations` | Path, SHA-256, bytes, row count, columns. |
| `inputs.catalog` | Catalog path, SHA-256, row count, `loaded`/`not_available`. |
| `parameters` | Field, gap, rounding, default regime, lead windows, pairing rule, catalog join, split rule. |
| `counts` | Observations, rows, events, positives/negatives, rows with/without a cell ID, rows per window/regime/impact level/split, skip counts. |
| `splits` | Chronological rule, unique event times, per-split rows/events/date range, leakage checks. |
| `skips[]` | Observations that produced **no** row, with reasons. |
| `outputs.csv` | Path, SHA-256, bytes, row count. |
| `provenance` | Script name/SHA-256, R version, platform. |
| `limitations` | Fixed caveats repeated with every build. |

`counts.window_failures_by_reason` counts failed sampling attempts per lead window;
one observation can contribute to several windows while still producing rows for
others. `counts.skips_by_reason` counts reasons for observations with zero rows.

### 4.3 Skip reasons

| Reason | Meaning |
|---|---|
| `invalid_timestamp` | `observed_at_utc` could not be parsed. |
| `missing_station_id` | Blank station identifier. |
| `missing_or_invalid_coordinates` | Missing/non-finite/out-of-range latitude or longitude. |
| `quality_flag_rejected` | Optional `quality_flag` present and not `ok`. |
| `duplicate_observation` | Same station and timestamp already processed. |
| `no_snapshot_within_gap` | No frame valid within `--max-gap-min`. |
| `frame_outside_lead_scope` | Only frames with hour > 18 were close enough. |
| `snapshot_after_observation` | All close candidates were issued after the truth time. |
| `station_outside_grid` | Station is outside the selected grid, including the half-cell edge tolerance. |
| `frame_missing` | The selected frame disappeared while sampling. |
| `field_missing` | The requested hazard field is absent from the frame. |
| `grid_length_mismatch` | Frame array length ≠ `nx * ny`. |
| `cell_missing` | Cell is null/NA. |
| `invalid_probability` | Cell value outside `[0, 100]`. |
| `no_valid_window` | Candidates existed but no window produced a valid sample. |

Snapshot-level failures are recorded in `inputs.snapshots.files[]`:
`unreadable_or_missing_frames`, `missing_issue_time`, `missing_grid_metadata`,
`no_usable_frames`.

---

## 5. CLI

| Option | Default | Meaning |
|---|---|---|
| `--snapshots-dir` | `datos/archive/snapshots` | Directory of `mvp_*.json` snapshots. |
| `--observations` | required unless `--selftest` | Station observation CSV. |
| `--out` | `datos/outputs/verification_dataset.csv` | Verification CSV. |
| `--audit-out` | `datos/outputs/verification_dataset_audit.json` | Audit JSON. |
| `--field` | `storm` | Hazard field sampled from each frame: `storm`, `wind_gust`, `rain`, `hail_proxy`, `flash_flood`. The observation must refer to the same hazard. |
| `--max-gap-min` | `30` | Absolute tolerance between frame valid time and observation time. |
| `--event-round-min` | `60` | Event-time rounding for `event_id`. |
| `--default-regime` | `unknown` | Regime used when the observation CSV omits it. |
| `--catalog` | `datos/static/verification_catalog/verification_cells.csv` | 10 km catalog used to attach `verification_cell_id`. |
| `--train-fraction` | `0.6` | Fraction of distinct event times assigned to `train`. |
| `--validation-fraction` | `0.2` | Fraction assigned to `validation`; the rest is `test`. |
| `--generated-utc` | current UTC | Fixed timestamp for reproducible builds. |
| `--mock` | off | Force `mock: true` in the audit. |
| `--selftest` | off | Build synthetic snapshots/observations in `tempdir()` and assert sampling, gap, future-snapshot, missing-cell, invalid-value, duplicate and CSV/JSON behaviour. |

`--field` selects one hazard per run. The CSV has a single `forecast_prob` and
`observed`; mixing hazards in one table would make both the Brier score and the
threshold calibration meaningless. Build separate tables for W1 and R1 (or use the
stratified outputs separately).

---

## 6. Running

Self-test (no repository files, no data touched):

```bash
Rscript scripts/build_verification_dataset.R --selftest
# verification dataset selftest: OK
```

`make verify-dataset-test` is the Makefile wrapper for the same command.

Real build, once a quality-controlled observation archive exists:

```bash
Rscript scripts/build_verification_dataset.R \
  --snapshots-dir datos/archive/snapshots \
  --observations datos/processed/station_observations.csv \
  --catalog datos/static/verification_catalog/verification_cells.csv \
  --field wind_gust \
  --out datos/outputs/verification_dataset_w1.csv \
  --audit-out datos/outputs/verification_dataset_w1_audit.json
```

Then run the frozen verification harness:

```bash
Rscript scripts/verify_forecasts.R \
  --input datos/outputs/verification_dataset_w1.csv \
  --threshold 0.5 --boot 1000 \
  --out datos/outputs/verification_report_w1.json
```

The audit must be inspected before the report is cited: zero rows, one outcome class,
fewer than 30 events, or a high skip count are substantive limitations, not details.

---

## 7. What this dataset is not

1. **It is not a verification result.** No POD, FAR, CSI, Brier or FSS is computed
   here. `is_verification_result` is always `false`.
2. **It is not a calibrated product.** The sampled `storm`/`wind_gust`/`rain` fields
   are MVP gridded indices; the SAP requires calibrated probabilities and two
   independent triggers for orange/red.
3. **It is not truth over an 18 h window.** Each row pairs one observation with the
   frame valid at that observation time. A future 18 h window needs a truth series
   covering that window; this builder does not extrapolate a single station flag.
4. **It is not complete.** With no archived snapshots or no station observations the
   output is empty. With fewer than 30 events it is descriptive only. This follows
   the SAP `insufficient_data` philosophy: absence of evidence is not evidence of no
   event.
5. **It does not use future information.** Frames issued after the observation are
   discarded. The chronological `split` is a reproducibility aid; the frozen SAP
   and prospective shadow mode still govern which period may be examined.
6. **It does not alter the SAP, thresholds, `config.yml` or the Makefile.** It only
   writes the CSV and audit JSON paths given on the command line.
7. **The 10 km link is a catalog join, not a new grid.** The forecast is still
   sampled at the nearest ~6 km display-grid cell; the catalog supplies the 10 km
   verification identity and geometry. Spatial FSS needs additional `x_km`/`y_km`
   columns, which this builder does not emit.

Once the observation archive and the frozen SAP exist, the audit JSON plus the
verification report form the reproducible chain: snapshots + observations →
`verification_dataset.csv` → `verification_report.json`.
