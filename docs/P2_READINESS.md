# P2 readiness — learned nowcast, multi-model blend and cost-loss decisions

**Status:** gate audit, 2026-12-15. **Code:** `scripts/p2_readiness.py`.
**Contract:** `ara-alert/p2-readiness/v1`.
**Related:** [SAP.md](SAP.md), [VERIFICATION_PROTOCOL.md](VERIFICATION_PROTOCOL.md),
[PUBLIC_ALERT_GATE.md](PUBLIC_ALERT_GATE.md), [NOWCAST_EVOLUTION_PLAN_2026-12-13.md](NOWCAST_EVOLUTION_PLAN_2026-12-13.md).

## 1. What P2 covers

1. **Learned satellite nowcast** (TUPANN/LightningCast-like CNN/transformer) on
   GOES ABI/GLM plus NWP environment, trained only after the SAP archive
   condition is met.
2. **Multi-model probabilistic blend (6–18 h)** using calibrated GEFS/IFS/AIFS/
   ICON members where variables and cadence are compatible.
3. **Cost-loss alert decisions** using calibrated exceedance probabilities
   instead of expert-defined index bands.
4. **Impact-economic evaluation** and object/cell-level probabilistic alerts.

## 2. Gates checked by `make p2-readiness`

`scripts/p2_readiness.py` reads local artifacts and environment **without
network access and without printing secrets**. It returns `status: blocked`
until every gate is ready:

| Gate | Required evidence |
|---|---|
| `ml_satellite_nowcast` | shadow archive span ≥ 180 days, coverage ≥ 0.90, non-live fraction ≤ 0.10, NASA Earthdata credentials for IMERG Final truth, CUDA GPU detected |
| `probabilistic_alert_calibration` | raudal calibration ready (≥30 events and ≥30 negative controls), temporal live-verification sample ≥30 |
| `ensemble_calibration` | ≥30 independent verification cases and calibrated status (not provisional in-sample spread) |
| `multimodel_blend` | verified multi-season archive, ensemble ingestion and compatible variables; currently blocked |
| `cost_loss_alert_decisions` | calibrated exceedance probabilities + user/stakeholder cost-loss ratio and impact dataset; currently blocked |

Run:

```bash
make p2-readiness-test
make p2-readiness
```

The report is written to `datos/outputs/p2_readiness.json` and never changes
`shadow_mode`, thresholds or public warnings.

## 3. Why the gates are closed now (2026-12-15)

- Shadow span is ~3.4 days with ~66 % coverage on production, far below a
  convective season (let alone two seasons).
- Raudal calibration has 4 matched positive segments and 0 negative controls
  against a minimum of 30/30.
- Ensemble verification has 5 opportunistic cases and a provisional in-sample
  k=3 spread inflation, not an independent calibrated ensemble.
- NASA Earthdata credentials for IMERG Final are absent; radar (SINARAME/DMH)
  has no operational archive or usable beam for low-level rain.
- No CUDA GPU on the current VPS; CPU/ONNX is available for inference of small
  models but not for training.
- No user/stakeholder cost-loss ratio or impact dataset exists to set
  cost-loss thresholds honestly.

## 4. What is ready for P2 when gates open

- Stable P1 contracts: sensor masks/freshness, QC-gated nowcast artifacts,
  valid-time anchoring, per-lead ensemble perturbations, alert hazard-index vs
  calibrated-probability split and temporally joined verification.
- `scripts/p2_readiness.py` and `p2_readiness.json` give a machine-readable
  checklist so the first P2 change cannot silently bypass the gates.
- New satellite-motion / ML work must still be exported as ONNX or tabular
  parameters (no `.pkl`/`.joblib`), verified against an independent blind
  period, and pre-registered in a frozen SAP before any public-alert change.

## 5. References for P2 design

- TUPANN: satellite-only physically aligned nowcast, `https://github.com/acataos/tupann`
  and arXiv:2511.05471.
- Global MetNet: satellite + NWP global nowcast, arXiv:2510.13050.
- ProbSevere LightningCast: ABI-based 0–60 min lightning probability
  (Cintineo et al., 2022, *Weather and Forecasting*).
- NOAA PHI / ProbSevere and cost-loss decision theory for probabilistic alerts.
- ECMWF AIFS Single/ENS open data (AIFS-CRPS) for future ensemble blending.
