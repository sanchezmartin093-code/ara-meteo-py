# Ensemble verification — CRPS, Brier and rank histogram

**Status:** small-sample verification, **descriptive only**. **Date:** 2026-12-13.
**Contract:** `ara-alert/ensemble-verification/v1`.
**Code:** [`scripts/verify_short_range_ensemble.R`](../scripts/verify_short_range_ensemble.R).
**Output:** `datos/outputs/ensemble_verification.json` (regenerated, gitignored).
**Related:** [`SHORT_RANGE_ENSEMBLE.md`](SHORT_RANGE_ENSEMBLE.md),
[`NOWCAST_ABLATION.md`](NOWCAST_ABLATION.md),
[`VERIFICATION_PROTOCOL.md`](VERIFICATION_PROTOCOL.md).

## 1. Design

For each archived C13 triple (`t0 → t1 → t2`):

1. estimate the optical motion from `t0 → t1`;
2. perturb it with 10 members (angle ±25°, speed factor 0.75–1.25);
3. advect `t1` to `t2` for each member;
4. compare the ensemble with the observed `t2` BT field.

Two 20-minute cases are available:

| Case | Motion from | Forecast applied to | Truth |
|---|---|---|---|
| 1 | 02:20 → 02:40 | 02:40 | 03:00 |
| 2 | 02:40 → 03:00 | 03:00 | 03:20 |

Metrics: CRPS for BT, Brier score and reliability for the cold-cloud
probability (`BT ≤ −35 °C`), rank histogram, ensemble spread and RMSE.

## 2. Raw ensemble (spread inflation 1.0)

| Metric | Value |
|---|---:|
| Mean CRPS (BT) | 3.325 °C |
| Mean Brier (cold cloud) | 0.0261 |
| Mean RMSE (ensemble mean BT) | 7.322 °C |
| Mean ensemble spread (p90 − p10) | 1.716 °C |
| Cases | 2 |
| Members | 10 |

Case-level:

| Case | CRPS | Brier | RMSE | Spread |
|---|---:|---:|---:|---:|
| 02:40 | 3.242 | 0.0270 | 7.17 | 1.80 |
| 03:00 | 3.407 | 0.0252 | 7.47 | 1.63 |

### 2.1 Rank histogram

```text
bin:      0     1     2     3     4     5     6     7     8     9    10
freq:  0.421 0.027 0.026 0.024 0.018 0.021 0.018 0.021 0.023 0.025 0.378
```

The U-shape is the key finding: the truth falls outside the ensemble far more
often than a calibrated ensemble would produce. The ensemble is
**underdispersive**.

### 2.2 Reliability

| Probability bin | n | Mean forecast | Observed frequency |
|---|---:|---:|---:|
| [0, 0.1] | 45,408 | 0.0002 | 0.017 |
| (0.1, 0.2] | 111 | 0.20 | 0.604 |
| (0.2, 0.3] | 112 | 0.30 | 0.429 |
| (0.3, 0.4] | 75 | 0.40 | 0.520 |
| (0.4, 0.5] | 89 | 0.50 | 0.506 |
| (0.5, 0.6] | 74 | 0.60 | 0.459 |
| (0.6, 0.7] | 95 | 0.70 | 0.611 |
| (0.7, 0.8] | 110 | 0.80 | 0.536 |
| (0.8, 0.9] | 126 | 0.90 | 0.603 |
| (0.9, 1.0] | 7,101 | 1.00 | 0.947 |

The Brier score is low mainly because the cold-cloud event is rare and most
cells are in the lowest bin. The mid-range bins are not reliable, and the
overall pattern is not calibrated.

### 2.3 Provisional correction (spread inflation 4.0)

The raw spread (1.7 °C) is much smaller than the RMSE (7.3 °C). A transparent
inflation of deviations around the ensemble mean, with **k = 4.0**, gives:

| Metric | Raw (k=1) | Corrected (k=4) |
|---|---:|---:|
| Mean CRPS (BT) | 3.325 °C | **2.944 °C** |
| Mean Brier (cold cloud) | 0.0261 | **0.0227** |
| Mean RMSE (BT) | 7.322 °C | 7.322 °C |
| Mean spread (p90 − p10) | 1.716 °C | **6.864 °C** |
| Reliability ECE | 0.0246 | **0.0129** |

Corrected rank histogram:

```text
bin:      0     1     2     3     4     5     6     7     8     9    10
freq:  0.208 0.064 0.080 0.078 0.070 0.078 0.066 0.077 0.076 0.059 0.145
```

The rank histogram is much flatter than the raw U-shape, and the reliability
bins move closer to the diagonal. This is a **provisional in-sample correction**
chosen from the same two cases; it is not a calibrated posterior and must be
validated on independent events.

## 3. Interpretation

- The raw ensemble is **underdispersive**: mean spread 1.7 °C versus RMSE
  7.3 °C, and the rank histogram is U-shaped.
- The k = 4 spread inflation reduces CRPS by about 11%, Brier by about 13%,
  flattens the rank histogram and lowers reliability ECE from 0.0246 to 0.0129.
- A low Brier score is not evidence of good calibration; the event is rare and
  most cells are easy negatives.
- The two cases are not enough to fit a calibration curve. The correction is
  in-sample and provisional; isotonic/Platt calibration would overfit.
- The verification harness turns the “uncalibrated” label into a measurable
  statement and gives a concrete next target.

## 4. Commands

```bash
make ensemble-verify-test   # offline selftest
make ensemble-verify        # evaluate archived C13 triples

Rscript scripts/verify_short_range_ensemble.R \
  --members 10 --spread-inflation 4.0 \
  --generated-utc 2026-12-13T10:50:00Z \
  --out datos/outputs/ensemble_verification.json

# Raw diagnostic without the provisional correction:
Rscript scripts/verify_short_range_ensemble.R --spread-inflation 1.0
```

## 5. Limitations and next steps

1. Two cases, one lead (20 min), one region. Descriptive only.
2. Cold-cloud threshold is a proxy, not a surface impact or warning truth.
3. FSS/CRPS are approximate diagnostics, not the frozen SAP harness.
4. The k=4 inflation is in-sample; validate it on independent events before
   using it as a default correction.
5. Increase members and perturbation width to address the remaining spread gap.
6. Collect more cases before fitting any calibration.
7. Add station/impact truth before any operational claim.
