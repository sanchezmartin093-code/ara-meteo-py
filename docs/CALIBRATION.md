# Threshold calibration — Ára Alert

**Status:** harness only. There is no multi-season verification archive yet, and the
numbers produced from `tests/datos_mock/forecasts_mock.csv` are synthetic.
**Scope:** calibration of the yellow/orange/red probability thresholds and, when the
input has them, gust/rain magnitude thresholds.
**Not in scope:** issuing warnings, changing the frozen SAP, or writing thresholds into
`config.yml`. The script does none of these.

This document describes `scripts/calibrate_thresholds.R`. It must be read together with
`docs/SAP.md` (sections 5, 7–10) and `docs/VERIFICATION_PROTOCOL.md` (contingency table,
block bootstrap, minimum sample size).

---

## 1. Why a separate harness

The SAP defines the alert as a **calibrated probability of exceedance** and requires
thresholds to be calibrated on the training period and frozen before the test period.
The rule engine is transparent, so its thresholds must be reproducible and auditable.
This harness provides one command that:

1. takes the same event-level table used by `scripts/verify_forecasts.R`;
2. grid-searches ordered probability thresholds;
3. validates them by leave-one-event-out (LOEO) and block bootstrap;
4. writes a machine-readable report with an explicit `ok` or `insufficient_data`
   status.

The harness never invents a threshold to satisfy a request. If the data cannot support
the pre-declared constraint, the report says so and returns null thresholds.

---

## 2. Input contract

Required columns (identical to `verify_forecasts.R`):

| Column | Type | Meaning |
|---|---|---|
| `event_id` | string | Independent event identifier. The block unit for LOEO and bootstrap. |
| `regime` | string | `MCS`, `wake_low`, `isolated`, `front`, … (reported, not used to select). |
| `lead_window` | string | `0-30min`, `30-120min`, `2-6h`, `6-18h`. |
| `forecast_prob` | numeric in [0, 1] | Calibrated probability of the event in that row. |
| `observed` | 0/1 | Event observed (1) or not (0). |

Optional magnitude columns:

| Column | Assumed unit | Use |
|---|---|---|
| `forecast_gust` | km/h | Secondary gust-threshold calibration. |
| `forecast_rain` | mm/h | Secondary rain-threshold calibration. |

Rows with a missing optional magnitude are excluded from that magnitude block only.
The probability block always uses every row. The optional columns are **not** a
replacement for the probability calibration; they are a diagnostic/secondary output.

The CSV must be RFC 4180 style: comma separator, dot decimal, UTF-8 without BOM.
Malformed input (missing columns, probabilities outside [0, 1], `observed` not 0/1)
stops the script with an error. A well-formed table with too little evidence returns
`insufficient_data` instead.

---

## 3. Calibration rule

### 3.1 Nested levels

For a candidate threshold *t*, an alert is issued when

```text
forecast_prob >= t
```

The three levels are nested:

```text
amarillo  t_y  <=  naranja t_o  <=  rojo t_r
```

Each level is evaluated as a binary alert against the same `observed` column. At this
stage the table has only a binary outcome, so the levels are **probability-language
tiers**, not three independently observed severity classes. That limitation is stated
again in section 9.

### 3.2 Explicit constraint

The constraint is fixed in the script:

| Parameter | Value |
|---|---|
| Objective | maximise CSI |
| Maximum FAR | 0.30 |
| Minimum POD | 0.60 |
| Minimum separation between levels | 0.05 |
| Probability grid | 0.01 to 0.99, step 0.01 |
| Descriptive-only limit | fewer than 30 events |

A candidate is feasible only if both conditions hold:

```text
FAR <= 0.30   and   POD >= 0.60
```

POD, FAR, CSI and Bias follow the contingency table in
`docs/VERIFICATION_PROTOCOL.md`:

```text
POD = H / (H + M)
FAR = F / (H + F)
CSI = H / (H + M + F)
Bias = (H + F) / (H + M)
```

### 3.3 Sequential grid search

Candidates are evaluated in ascending order:

1. **Amarillo.** Consider all grid candidates. Keep those with `FAR <= 0.30` and
   `POD >= 0.60`. Choose the one with the highest CSI. On a CSI plateau, choose the
   **lowest** threshold, i.e. the earliest warning that preserves the maximum skill.
2. **Naranja.** Consider candidates at least 0.05 above the yellow threshold. Apply
   the same feasibility test, CSI maximisation and lowest-on-plateau tie-break.
3. **Rojo.** Consider candidates at least 0.05 above the orange threshold. Apply the
   same rule.

The lowest-on-plateau tie-break is deliberate: among thresholds with equal CSI, the
earlier one gives more lead time. The minimum separation prevents the three levels
from collapsing onto the same probability.

If **any** level has no feasible candidate in its admissible range, the whole
probability calibration returns `insufficient_data`. It does not return a partial
triple.

---

## 4. Validation

### 4.1 Leave-one-event-out (LOEO)

For every event *e*:

1. remove all rows of *e*;
2. refit the complete three-level rule on the remaining events;
3. evaluate the held-out event with those thresholds.

A fold is reported as `insufficient_data` if the training fold lacks both observed
classes or has no feasible threshold. Such a fold is not silently dropped; it is
counted in `loeo$n_folds` and excluded from `loeo$n_feasible_folds`.

The report contains:

- `folds[]`: held-out event, training/test sizes, status, fold thresholds, and
  POD/FAR/CSI/Bias/Brier/BSS on the held-out event;
- `loeo$mean`: mean and finite count for each metric, across feasible folds;
- `loeo$pooled`: pooled out-of-fold contingency counts and metrics (more stable than
  averaging ratios from small folds);
- `loeo$thresholds_median`, `thresholds_min`, `thresholds_max`: stability of the
  selected thresholds across folds.

BSS in a fold uses the **training-fold climatology** as the reference, not the held-out
event. This avoids leaking the test period into the reference.

The final `thresholds` are fitted on **all** available events, as required before a
train/test freeze. The LOEO block is the honest out-of-sample check; the `overall`
block is in-sample and optimistic.

### 4.2 Block bootstrap by event

The bootstrap resamples **events**, not rows, with replacement (`B` from `--boot`,
default 1000). For each resample it recomputes all metrics at the final thresholds.
The report stores the bootstrap mean and a 95 % percentile interval for POD, FAR, CSI,
Bias, Brier and BSS at each level.

The bootstrap is an uncertainty check, not a selection procedure. It can show an
interval that crosses the constraint even when the point estimate satisfies it; that
is a sample-size warning, not a reason to move the threshold.

### 4.3 Brier skill score

For probability calibration, the Brier score uses `forecast_prob` and the reference is
the climatology of the evaluated sample (training-fold climatology in LOEO). For the
optional magnitude blocks, BSS uses the deterministic exceedance indicator as a coarse
0/1 probability; it is reported only for completeness.

---

## 5. `insufficient_data`

`status: "insufficient_data"` is returned, with `thresholds` set to null for
amarillo/naranja/rojo, when any of the following is true:

| Condition | `status_reason` |
|---|---|
| Fewer than two events | `fewer than two events` |
| No `observed = 1` rows | `no observed events (no positives)` |
| No `observed = 0` rows | `no observed non-events (no negatives)` |
| No feasible threshold for a level | `constraint_not_met_at_<level>` |

In this state:

- no threshold is written;
- `overall` metrics are null;
- `folds` and `loeo` still contain diagnostics when the input has both observed
  classes, so the failure can be inspected (they are empty when the input has no
  positives or no negatives);
- `notes` explains that null thresholds are intentional.

This is the same philosophy as the SAP's `insufficient_data` rule for the pressure
network: absence of evidence is not evidence of no event, and it is not a licence to
invent a number.

Malformed input is different: it raises an error and writes no report.

---

## 6. Output

Default path: `datos/outputs/calibration_report.json`.

Top-level fields:

| Field | Meaning |
|---|---|
| `schema` | `ara-alert/calibration-report/v1`. |
| `generated_utc` | ISO-8601 UTC timestamp. Override with `--generated-utc`. |
| `input` | Input path as given. |
| `mock` | `true` when the path contains "mock" or `--mock` is passed. |
| `n_rows`, `n_events` | Input size. |
| `status` | `ok` or `insufficient_data`. |
| `status_reason` | Reason when status is not `ok`. |
| `descriptive_only` | `true` when `n_events < 30` (SAP section 9). |
| `applied_to_sap` | Always `false`; the script never edits the SAP. |
| `constraints` | Objective, FAR/POD limits, separation, grid, ordering, BSS reference. |
| `thresholds` | `{"amarillo": …, "naranja": …, "rojo": …}` or nulls. |
| `overall` | In-sample metrics at the final thresholds. |
| `folds` | One LOEO fold per event. |
| `loeo` | Mean, pooled out-of-fold, and threshold stability. |
| `bootstrap` | `B`, mean and 95 % CI per level and metric. |
| `magnitude_thresholds` | Optional gust/rain blocks, or `null`. |
| `notes` | Human-readable caveats; always includes the no-auto-apply rule. |

Example skeleton:

```json
{
  "schema": "ara-alert/calibration-report/v1",
  "generated_utc": "2026-12-12T00:00:00Z",
  "input": "tests/datos_mock/forecasts_mock.csv",
  "mock": true,
  "n_rows": 48,
  "n_events": 12,
  "status": "ok",
  "status_reason": null,
  "descriptive_only": true,
  "applied_to_sap": false,
  "constraints": {
    "objective": "maximize_csi",
    "max_far": 0.3,
    "min_pod": 0.6,
    "min_separation": 0.05,
    "grid_step": 0.01,
    "levels": ["amarillo", "naranja", "rojo"],
    "ordering": "amarillo <= naranja <= rojo"
  },
  "thresholds": {"amarillo": 0.58, "naranja": 0.63, "rojo": 0.68},
  "overall": {
    "amarillo": {"threshold": 0.58, "pod": 1.0, "far": 0.0, "csi": 1.0, "brier_skill": 0.721}
  },
  "folds": [{"held_out_event": "E01", "status": "ok"}],
  "loeo": {"n_folds": 12, "n_feasible_folds": 12},
  "bootstrap": {"B": 200},
  "magnitude_thresholds": null,
  "notes": ["Synthetic mock input: …", "Thresholds are not applied automatically …"]
}
```

The values above are from the synthetic fixture only. They demonstrate the mechanics;
they are **not** a calibration result and must not be copied into `config.yml`.

### 6.1 Optional magnitude blocks

When `forecast_gust` or `forecast_rain` is present, the report adds
`magnitude_thresholds.<column>` with its own `status`, ordered thresholds, LOEO folds,
pooled metrics and bootstrap interval. The magnitude grid is built from the observed
range in 100 steps; the minimum separation is 5 % of that range.

Two cautions are built into the report:

- the assumed units are km/h and mm/h;
- rows must already be hazard-specific (gust rows for the gust block, rain rows for the
  rain block). Mixing hazards in one table makes the magnitude threshold diagnostic
  only. The block carries this warning in its `note`.

---

## 7. Reproducibility

The script sets `RNGkind("L'Ecuyer-CMRG")` and `set.seed(20261208)` so the block
bootstrap is deterministic. It uses only base R and `jsonlite` (already required by
`make check-env`).

Self-test (no input files, no output files):

```bash
Rscript scripts/calibrate_thresholds.R --selftest
# calibration selftest: OK
```

Mock run:

```bash
Rscript scripts/calibrate_thresholds.R \
  --input tests/datos_mock/forecasts_mock.csv \
  --boot 200 \
  --out datos/outputs/calibration_report.json
```

Real run, once a training archive exists:

```bash
Rscript scripts/calibrate_thresholds.R \
  --input datos/processed/forecasts_train.csv \
  --boot 1000 \
  --out datos/outputs/calibration_report.json
```

CLI options:

| Option | Default | Meaning |
|---|---|---|
| `--input` | required unless `--selftest` | Verification table. |
| `--out` | `datos/outputs/calibration_report.json` | JSON destination. |
| `--boot` | `1000` | Block-bootstrap resamples; `0` disables. |
| `--selftest` | off | In-memory separable and insufficient cases. |
| `--mock` | auto | Force the mock label. |
| `--generated-utc` | current UTC | Fixed timestamp for reproducible fixtures. |

Quick structural check of the output:

```bash
python3 -m json.tool datos/outputs/calibration_report.json > /dev/null
jq '.status, .thresholds, .n_events, .mock' datos/outputs/calibration_report.json
```

---

## 8. Application and freeze

**The script does not apply thresholds anywhere.** It does not modify `config.yml`,
`docs/SAP.md`, the rule engine or the Makefile. `applied_to_sap` is always `false`.

A threshold becomes operational only after all of the following:

1. Calibration is run on the **training period only** (SAP: 2018–2024), never on the
   2025–2026 test period.
2. The triple is reviewed as a scientific decision, not copied from a single run.
3. The model version, thresholds and calibration date are recorded in the alert audit
   record, as required by `docs/VERIFICATION_PROTOCOL.md` section 10.
4. The SAP is frozen with the signed tag `v0.1-sap-frozen` **before** the test period is
   examined.
5. Any later change is written in the SAP deviations table with date, reason and
   impact.

The operational rule still requires **two independent triggers** for orange and red.
A calibrated probability threshold is necessary but not sufficient for those levels.

---

## 9. Limitations

These limitations are deliberate and must be repeated when the report is cited.

1. **Binary truth only.** The table has one `observed` column. With binary truth, the
   data identify a single alert/non-alert trade-off; they do not independently identify
   three severity tiers. The 0.05 separation is a pre-registered design parameter, not
   an estimated quantity. True severity calibration needs separate outcomes for W1,
   W2, R1, R2 and C1.
2. **Small-sample optimism.** The final thresholds are fitted on all available events;
   `overall` is in-sample. LOEO is the honest check, but it is event-level and does not
   add a spatial buffer or a temporal block beyond the event.
3. **Fold instability is visible, not hidden.** A fold threshold median that differs
   from the final threshold, or a bootstrap interval that crosses the constraint, is a
   warning about sample size. Do not “fix” it by lowering the constraint.
4. **No cost-loss model.** The constraint is a skill constraint, not an economic
   optimum. The SAP's cost asymmetry for red is not encoded here.
5. **No spatial verification.** This harness works on the event table. FSS and
   neighbourhood verification remain in `verify_forecasts.R`.
6. **Magnitude blocks are secondary.** They assume hazard-specific rows and fixed
   units. A mixed wind/rain table cannot support a single magnitude threshold.
7. **Mock data are not evidence.** `tests/datos_mock/forecasts_mock.csv` has 12
   synthetic events. The run is labelled `mock: true` and `descriptive_only: true`.
   Its thresholds are a fixture for the harness, not a scientific result.
8. **Constraint changes are code changes.** The FAR/POD limits and the separation are
   constants in the script so that every report is auditable. A sensitivity analysis
   with different limits must be a documented code/SAP change, not an undocumented
   edit to a JSON file.
