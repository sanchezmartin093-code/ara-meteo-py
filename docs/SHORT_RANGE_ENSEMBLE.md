# Short-range ensemble — motion perturbation (0–60 min)

**Status:** Phase 2, Step 7 first version. **Uncalibrated** research/operations-prep;
not wired to alerts. **Date:** 2026-12-13.
**Contract:** `ara-alert/short-range-ensemble/v1`.
**Code:** [`scripts/build_short_range_ensemble.py`](../scripts/build_short_range_ensemble.py).
**Output:** `datos/outputs/short_range_ensemble.json` (regenerated, gitignored).
**Related:** [`DETERMINISTIC_NOWCAST.md`](DETERMINISTIC_NOWCAST.md),
[`NOWCAST_INPUTS.md`](NOWCAST_INPUTS.md),
[`NOWCAST_ABLATION.md`](NOWCAST_ABLATION.md).

## 1. What it does

It takes the same QC state and GOES fields as the deterministic nowcast,
perturbs the selected motion vector with `N` members, advects the observed C13
and GLM fields, and writes per-cell quantiles and threshold-exceedance
probabilities.

Member 0 is the unperturbed base. The remaining members use a deterministic
seed and perturb at +60 min:

- motion direction by ±25°;
- speed by a factor of 0.75–1.25.

The perturbation amplitude is scaled per lead by `sqrt(lead_min / 60)` bounded
to 1.0 (for example ±12.5° at +15 min, ±17.7° at +30 min). This is a design
choice to make ensemble spread grow with lead time, **not** a calibrated
uncertainty model. Per-lead effective member vectors and `perturbation_scale`
are exported for audit. No growth/decay, microphysics or observation-error
perturbation is applied yet.

## 2. Gate

The ensemble returns `insufficient_data` and no leads when:

- `nowcast_inputs.status == "insufficient_data"`;
- `sensor_mask.goes_c13` is false;
- the numeric grid or arrays are missing/malformed;
- no usable motion vector exists.

It never fills missing fields with zero or calm.

## 3. Output

For each lead (+15/+30/+45/+60 min) the artifact stores:

| Field | Meaning |
|---|---|
| `bt_p10_c`, `bt_p50_c`, `bt_p90_c` | Ensemble quantiles of C13 brightness temperature |
| `p_cold_cloud` | Fraction of members with `BT ≤ −35 °C` |
| `glm_p90` | Ensemble p90 of the GLM flash-density proxy |
| `p_glm_gt1` | Fraction of members with GLM > 1 flash / 10 min / cell |
| `summary.mean_p_cold` | Mean cold-cloud probability |
| `summary.area_fraction_p_cold_ge_0.5` | Fraction of cells with P(cold) ≥ 0.5 |
| `summary.mean_bt_spread_c` | Mean p90 − p10 BT spread |

The full arrays are row-major, row 0 north, column 0 west.

## 4. Real 2026-12-13 run

After refreshing GOES and GFS, the deterministic nowcast produced fields and
the ensemble ran with 10 members:

| Lead | Mean P(cold) | Area with P(cold) ≥ 0.5 | Mean BT spread |
|---:|---:|---:|---:|
| +15 min | 0.069 | 0.068 | 1.80 °C |
| +30 min | 0.070 | 0.069 | 3.49 °C |
| +45 min | 0.071 | 0.069 | 5.07 °C |
| +60 min | 0.068 | 0.065 | 6.53 °C |

Reference: **11:50Z**, GOES C13 11:30:21Z. Base motion: `blend`,
u = 29.3 km/h, v = 7.6 km/h, speed = 30.2 km/h, bearing 75.5°. Overall
status: `degraded` because the QC state is degraded (WRF stale, DMH degraded,
OMBG missing), not because the ensemble failed. GEFS and ECMWF were refreshed
to their 06Z and 00Z cycles.

These numbers are **ensemble quantiles, not calibrated probabilities**. The
output applies a provisional **spread inflation of 3.0** (`quality.spread_inflation`)
around the ensemble mean. The factor was chosen on the two train cases and
tested on three independent cases; k=4 improved the train cases but worsened
one 60-minute test case, while k=3 improved all three test CRPS values. It is
still in-sample in spirit and **not** a calibration claim. The raw ensemble is
available with `--spread-inflation 1.0`.

The verification harness uses the historical optical base vectors and an
independent R implementation of the same perturbation model. Its 20-minute
spread (7.30 °C over five cases) is therefore not directly comparable to the
+15/+30 minute artifact spreads above; both apply the same k=3 correction.

## 4.1 Valid-time anchoring

Like the deterministic nowcast, ensemble leads are valid at
`reference_utc + lead_min`; members advect the observed C13 and GLM fields for
`lead_min + observation_age_min` from their own scan times. The payload exposes
`source_frame_utc`, `observation_age_min`, `glm_source_utc`,
`glm_observation_age_min` and per-lead `advection` minutes.

## 5. Commands

```bash
make short-range-ensemble-test   # offline selftest
make short-range-ensemble NOW_UTC=2026-12-13T11:50:00Z

python3 scripts/build_short_range_ensemble.py --members 6 --leads 15,30
python3 scripts/build_short_range_ensemble.py --spread-inflation 1.0  # raw
python3 scripts/build_short_range_ensemble.py --selftest
```

`NOW_UTC` pins the QC reference time; without it the current time is used and
the 20-minute C13 gate may fail closed on an archived frame.

The seed is fixed (`20261208`) and the output is deterministic for a fixed input
set. The writer does not download data and does not write to `datos/raw/` or
`auditoria/`.

## 6. Limitations

- Uncalibrated: `quality.uncalibrated = true`; no Brier/reliability claim.
- Spread inflation is a provisional in-sample correction, not a posterior.
- Only motion uncertainty is perturbed; growth/decay and microphysics are absent.
- Low-quality optical flow (`score < 0.30` or `confidence` not medium/high) is
  rejected by the shared motion selector, so the ensemble falls back to NWP
  steering rather than amplifying an unreliable optical vector.
- The optical-flow vector is research-only.
- No truth is read; p50/p90 are ensemble quantiles, not validated forecast
  quantiles.
- It does not change `shadow_mode`, thresholds, CAP, MCP or public messages.
- A future version should perturb the source field, add structured dropout and
  calibrate per horizon with the frozen SAP.

## 7. Next steps

1. Calibrate reliability diagrams per lead after a multi-season archive.
2. Add growth/decay and observation-error perturbations.
3. Evaluate CRPS and rank histograms with the verification harness.
4. Blend with the 1–18 h multi-model ensemble only after both are calibrated.
