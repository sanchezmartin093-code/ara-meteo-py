# Nowcast ablation — C13 cold-cloud advection

**Status:** small-sample advection ablation, **descriptive only**. **Date:** 2026-12-13.
**Contract:** `ara-alert/nowcast-ablation/v1`.
**Code:** [`scripts/evaluate_nowcast_ablation.R`](../scripts/evaluate_nowcast_ablation.R).
**Output:** `datos/outputs/nowcast_ablation.json` (regenerated, gitignored).
**Related:** [`DETERMINISTIC_NOWCAST.md`](DETERMINISTIC_NOWCAST.md),
[`NOWCAST_OPTICAL_FLOW.md`](NOWCAST_OPTICAL_FLOW.md),
[`VERIFICATION_PROTOCOL.md`](VERIFICATION_PROTOCOL.md).

## 1. Design

At the 2026-12-13 evaluation, the archive contained four consecutive 20-minute
apparent C13 frames:

```text
2026-12-12T02:20:20Z → 02:40:20Z → 03:00:20Z → 03:20:20Z
```

This yields two one-step cases:

| Case | Motion estimated from | Forecast applied to | Verified at |
|---|---|---|---|
| 1 | 02:20 → 02:40 | 02:40 | 03:00 |
| 2 | 02:40 → 03:00 | 03:00 | 03:20 |

The optical vector is estimated from the first pair and applied to the second
pair, so it is a **one-step forecast**, not an oracle computed from the
verification pair.

Modes:

- `persistence`: zero motion.
- `fixed_ne`: documented +10/+15 km/h demo vector (not physical).
- `optical`: the estimated optical-flow vector.

Steering and blend are not evaluated here because there is no historical NWP
cycle paired with these frames.

## 2. Metrics

- **MAE** and **bias** of the advected C13 brightness temperature (°C).
- **FSS** of the cold-cloud mask (`BT ≤ −35 °C`) at 20, 40 and 60 km.
- **POD/FAR/CSI** of the cold-cloud mask.
- **Coverage**: fraction of destination cells with a valid source.

The FSS implementation uses approximate rectangular neighbourhoods from the
mean cell size. It is a diagnostic, **not** the frozen SAP implementation. The
pre-registered 20/40/60 km scales are used as labels for orientation only.

## 3. Results

Two cases, 20-minute lead:

| Mode | MAE BT (°C) | Bias BT (°C) | FSS 20 km | FSS 40 km | FSS 60 km |
|---|---:|---:|---:|---:|---:|
| Persistence | 4.28 | +0.20 | 0.968 | 0.987 | 0.993 |
| Fixed NE | 4.55 | +0.26 | 0.963 | 0.985 | 0.992 |
| Optical | **3.69** | +0.35 | **0.975** | **0.989** | **0.994** |

Case-level optical vectors:

| Case | u (km/h) | v (km/h) |
|---|---:|---:|
| 02:40 | 20.7 | −17.0 |
| 03:00 | 12.2 | −20.7 |

## 4. Interpretation

- Optical motion reduces MAE by about 14% relative to persistence
  (4.28 → 3.69 °C) and improves FSS 20 km by about 0.007.
- The improvement is **small and based on two cases**. The cold-cloud shield is
  broad, so persistence already scores high at 40–60 km.
- The fixed NE demo vector is worse than persistence on both MAE and FSS 20 km.
  It should not be used as a forecast method.
- The result does **not** establish alert skill, probability calibration or
  performance at 60 minutes. It is an advection sanity check.

## 5. Why this is not a skill claim

1. Two cases are not a verification sample.
2. The target is the next C13 frame, not a surface impact or a warning outcome.
3. The FSS implementation is approximate and not the frozen SAP harness.
4. Steering/blend are absent; the optical vector is research-only.
5. There is no independent radar or station truth in this test.

## 6. Commands

```bash
make nowcast-ablation-test   # offline synthetic selftest
make nowcast-ablation        # evaluate archived C13 triples

Rscript scripts/evaluate_nowcast_ablation.R \
  --generated-utc 2026-12-13T10:30:00Z \
  --out datos/outputs/nowcast_ablation.json
```

## 7. Next steps

1. Add historical NWP cycles to evaluate steering and blend.
2. Evaluate at more leads and with more archived frames.
3. Replace the approximate FSS with the frozen SAP spatial harness.
4. Pair the cold-cloud mask with station/impact truth before any operational
   claim.
5. Only then consider the learned residual/PINN.
