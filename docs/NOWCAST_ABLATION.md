# Nowcast ablation — C13 cold-cloud advection

**Status:** small-sample advection ablation, **descriptive only**. **Date:** 2026-12-13.
**Contract:** `ara-alert/nowcast-ablation/v1`.
**Code:** [`scripts/evaluate_nowcast_ablation.R`](../scripts/evaluate_nowcast_ablation.R).
**Output:** `datos/outputs/nowcast_ablation.json` (regenerated, gitignored).
**Related:** [`DETERMINISTIC_NOWCAST.md`](DETERMINISTIC_NOWCAST.md),
[`NOWCAST_OPTICAL_FLOW.md`](NOWCAST_OPTICAL_FLOW.md),
[`VERIFICATION_PROTOCOL.md`](VERIFICATION_PROTOCOL.md).

## 1. Design

At the 2026-12-13 evaluation, the archive contained five consecutive C13
triples with gaps between 20 and 60 minutes:

| Case | Motion estimated from | Forecast applied to | Verified at | Lead |
|---|---|---|---|---:|
| 1 | 02:20 → 02:40 | 02:40 | 03:00 | 20 min |
| 2 | 02:40 → 03:00 | 03:00 | 03:20 | 20 min |
| 3 | 08:30 → 09:20 | 09:20 | 09:50 | 30 min |
| 4 | 00:50 → 01:50 | 01:50 | 02:50 | 60 min |
| 5 | 09:30 → 10:30 | 10:30 | 11:30 | 60 min |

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

Five cases, 20–60 minute leads:

| Mode | MAE BT (°C) | Bias BT (°C) | FSS 20 km | FSS 40 km | FSS 60 km |
|---|---:|---:|---:|---:|---:|
| Persistence | 4.85 | −0.28 | 0.908 | 0.934 | 0.945 |
| Fixed NE | 4.99 | −0.40 | 0.903 | 0.930 | 0.941 |
| Optical | **4.30** | **−0.15** | **0.949** | **0.965** | **0.971** |

Case-level optical vs persistence:

| Case | Lead | Persistence MAE | Optical MAE | Persistence FSS20 | Optical FSS20 |
|---|---:|---:|---:|---:|---:|
| 02:40 | 20 min | 4.28 | 3.62 | 0.966 | 0.973 |
| 03:00 | 20 min | 4.27 | 3.75 | 0.971 | 0.977 |
| 09:20 | 30 min | **3.55** | 3.69 | 0.986 | 0.984 |
| 01:50 | 60 min | 7.17 | **5.75** | 0.666 | **0.836** |
| 10:30 | 60 min | 4.98 | **4.70** | 0.954 | **0.972** |

## 4. Interpretation

- Optical motion beats persistence on **4 of 5** cases and improves the
  aggregate MAE (4.85 → 4.30 °C) and FSS 20 km (0.908 → 0.949).
- The largest gain is the 60-minute case with the lowest persistence FSS
  (0.666 → 0.836): motion matters most when the cold shield is moving.
- One 30-minute case is slightly worse for optical MAE (3.55 → 3.69) with
  essentially unchanged FSS; this is a known limitation of a single global
  vector.
- The fixed NE demo vector is worse than persistence on both MAE and FSS; it
  should not be used as a forecast method.
- Five cases still do **not** establish alert skill, probability calibration or
  performance at all leads.

## 5. Why this is not a skill claim

1. Five cases are not a verification sample.
2. The target is the next C13 frame, not a surface impact or a warning outcome.
3. The FSS implementation is approximate and not the frozen SAP harness.
4. Steering/blend are absent; the optical vector is research-only.
5. There is no independent radar or station truth in this test.

## 6. Commands

```bash
make nowcast-ablation-test   # offline synthetic selftest
make nowcast-ablation        # evaluate archived C13 triples

Rscript scripts/evaluate_nowcast_ablation.R \
  --generated-utc 2026-12-13T11:50:00Z \
  --out datos/outputs/nowcast_ablation.json
```

## 7. Next steps

1. Add historical NWP cycles to evaluate steering and blend.
2. Evaluate at more leads and with more archived frames.
3. Replace the approximate FSS with the frozen SAP spatial harness.
4. Pair the cold-cloud mask with station/impact truth before any operational
   claim.
5. Only then consider the learned residual/PINN.
