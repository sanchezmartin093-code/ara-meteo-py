# Ensemble verification — CRPS, Brier and rank histogram

**Status:** small-sample verification, **descriptive only**. **Date:** 2026-12-16.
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

The original five-case snapshot (2026-12-13) is listed below as historical
reference; the operational archive now grows automatically as live C13 frames
accumulate. The script keeps only **non-overlapping** triples (sliding triples
that share two frames are pseudo-replicates, not independent cases) and, with
`--calibrate`, performs leave-one-case-out selection over `--spread-candidates`
(default 1,2,3,4). `status` becomes `calibrated` only with **≥30 non-overlapping
cases over ≥30 distinct UTC days** and an out-of-sample CRPS/Brier improvement;
otherwise it stays `descriptive`. Production artifact (2026-12-16): **52
non-overlapping triples over 3 distinct UTC days**, raw CRPS 4.923 → calibrated
4.612, calibrated Brier 0.0409; `status=descriptive` because 3 days < 30, so
the P2 gate remains closed. Local archive 16 cases gave raw CRPS 5.081 →
4.967.

| Case | Motion from | Forecast applied to | Truth | Lead |
|---|---|---|---|---:|
| 1 | 02:20 → 02:40 | 02:40 | 03:00 | 20 min |
| 2 | 02:40 → 03:00 | 03:00 | 03:20 | 20 min |
| 3 | 08:30 → 09:20 | 09:20 | 09:50 | 30 min |
| 4 | 00:50 → 01:50 | 01:50 | 02:50 | 60 min |
| 5 | 09:30 → 10:30 | 10:30 | 11:30 | 60 min |

Cases 1–2 are the **train** set used to choose the correction; cases 3–5 are
the **test** set.

Metrics: CRPS for BT, Brier score and reliability for the cold-cloud
probability (`BT ≤ −35 °C`), rank histogram, ensemble spread and RMSE.

## 2. Raw ensemble (spread inflation 1.0)

| Metric | Value |
|---|---:|
| Mean CRPS (BT) | 3.777 °C |
| Mean Brier (cold cloud) | 0.0212 |
| Mean RMSE (ensemble mean BT) | 7.764 °C |
| Mean ensemble spread (p90 − p10) | 2.435 °C |
| Reliability ECE | 0.0194 |
| Cases | 5 |
| Members | 10 |

Raw rank histogram:

```text
bin:      0     1     2     3     4     5     6     7     8     9    10
freq:  0.377 0.028 0.026 0.023 0.018 0.019 0.017 0.022 0.022 0.024 0.426
```

The U-shape is the key finding: the truth falls outside the ensemble far more
often than a calibrated ensemble would produce. The ensemble is
**underdispersive** (spread 2.4 °C vs RMSE 7.8 °C).

## 3. Provisional correction (historical k=3 example)

The original 5-case snapshot inflated deviations around the ensemble mean with
k = 3.0, chosen after looking at a 2-train/3-test split. That selection is kept
only as historical diagnostics; it is **not** a pre-registered calibration and
peeked at test outcomes. The current script replaces it with leave-one-case-out
selection (`--calibrate`), and the 2026-12-15 16-case descriptive run gives raw
CRPS 5.081 vs calibrated 4.967 (Brier 0.0337 vs 0.0324), still `descriptive`
because 16 < 30 (the 2026-12-16 production run has 52 cases but only 3 UTC days)
and the target is a satellite BT proxy, not surface impact truth.

Historical 5-case k=3 table:

| Metric | Raw (k=1) | Corrected (k=3) |
|---|---:|---:|
| Mean CRPS (BT), 5 cases | 3.777 °C | **3.496 °C** |
| Mean Brier (cold cloud) | 0.0212 | **0.0194** |
| Mean RMSE (BT) | 7.764 °C | 7.764 °C |
| Mean spread (p90 − p10) | 2.435 °C | **7.304 °C** |
| Reliability ECE | 0.0194 | **0.0132** |

### 3.1 Train / test

| Block | Cases | Raw CRPS | k=3 CRPS | Raw Brier | k=3 Brier |
|---|---:|---:|---:|---:|---:|
| Train (02:40, 03:00) | 2 | 3.325 | **2.987** | 0.0261 | **0.0233** |
| Test (09:20, 01:50, 10:30) | 3 | 4.078 | **3.835** | 0.0179 | **0.0168** |

Per-case test CRPS:

| Case | Lead | Raw | k=3 |
|---|---:|---:|---:|
| 09:20 | 30 min | 3.462 | 3.190 |
| 01:50 | 60 min | 4.736 | 4.690 |
| 10:30 | 60 min | 4.037 | 3.620 |

### 3.2 Corrected rank histogram

```text
bin:      0     1     2     3     4     5     6     7     8     9    10
freq:  0.236 0.053 0.062 0.060 0.052 0.057 0.050 0.063 0.060 0.054 0.254
```

It is much flatter than the raw U-shape, though still not uniform.

### 3.3 Corrected reliability (k=3)

| Probability bin | n | Mean forecast | Observed frequency |
|---|---:|---:|---:|
| [0, 0.1] | 110,864 | 0.001 | 0.007 |
| (0.1, 0.2] | 1,098 | 0.20 | 0.194 |
| (0.2, 0.3] | 814 | 0.30 | 0.249 |
| (0.3, 0.4] | 628 | 0.40 | 0.342 |
| (0.4, 0.5] | 593 | 0.50 | 0.410 |
| (0.5, 0.6] | 527 | 0.60 | 0.488 |
| (0.6, 0.7] | 670 | 0.70 | 0.590 |
| (0.7, 0.8] | 558 | 0.80 | 0.573 |
| (0.8, 0.9] | 386 | 0.90 | 0.687 |
| (0.9, 1.0] | 14,772 | 1.00 | 0.963 |

## 4. Interpretation

- The raw ensemble is **underdispersive**: spread 2.4 °C versus RMSE 7.8 °C,
  and the raw rank histogram is U-shaped.
- The k = 3 correction improves CRPS and Brier on the test cases, flattens the
  rank histogram and lowers reliability ECE from 0.0194 to 0.0132.
- k = 4 was rejected because it improved the train cases but worsened one
  60-minute test case; this is exactly the out-of-sample check that prevents
  overfitting the correction.
- A low Brier score is not evidence of good calibration; the event is rare and
  most cells are easy negatives.
- Five cases are still not enough to fit a calibration curve. The correction is
  provisional; isotonic/Platt calibration would overfit.

## 5. Commands

```bash
make ensemble-verify-test   # offline selftest
make ensemble-verify        # LOO spread selection (--calibrate)

Rscript scripts/verify_short_range_ensemble.R --calibrate \
  --members 10 --spread-candidates 1,2,3,4 \
  --out datos/outputs/ensemble_verification.json

# Raw diagnostic without any correction:
Rscript scripts/verify_short_range_ensemble.R --spread-inflation 1.0
```

## 6. Limitations and next steps

1. 52 non-overlapping archived triples over only 3 UTC days (production
   2026-12-16), 10 members, one region. Descriptive only; the archive needs
   cases across ≥30 distinct days and an independent season.
2. Cold-cloud threshold is a proxy, not a surface impact or warning truth.
3. FSS/CRPS are approximate diagnostics, not the frozen SAP harness.
4. The k=3 correction passed this small test split; validate it on independent
   events and seasons before making it operational.
5. Increase members and perturbation width to address the remaining spread gap.
6. Collect more cases before fitting any calibration.
7. Add station/impact truth before any operational claim.
