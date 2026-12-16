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
network access and without printing secrets**. Every gate is evaluated from
evidence (no hardcoded `ready=false` gates). It returns `status: blocked` until
every gate is ready:

| Gate | Required evidence |
|---|---|
| `ml_satellite_nowcast` | SAP frozen (`sap_frozen=true`), shadow archive span ≥ 180 days, coverage ≥ 0.90, non-live fraction ≤ 0.10, NASA Earthdata credentials for IMERG Final truth, CUDA GPU detected |
| `raudal_calibration` | street-level raudal calibration with ≥30 matched events and ≥30 negative controls (reported independently; it no longer masks national alert calibration) |
| `probabilistic_alert_calibration` | temporal live-verification contingency has ≥30 positive events **and** ≥30 negative controls (not just a large all-negative sample) |
| `ensemble_calibration` | ≥30 independent verification cases and `status=calibrated` from leave-one-case-out spread selection that improves out-of-sample CRPS without worsening Brier |
| `multimodel_blend` | verified multi-season archive span/coverage, GFS/GEFS/ECMWF artifacts present, and ECMWF station validation `status=ok` with ≥30 matched pairs |
| `cost_loss_alert_decisions` | calibrated exceedance probabilities ready plus `cost_loss_decision.json` with a ratio in (0,1), stakeholder and explicit cost/loss definitions |

Run:

```bash
make p2-readiness-test
make p2-readiness
```

The report is written to `datos/outputs/p2_readiness.json` and never changes
`shadow_mode`, thresholds or public warnings.

## 3. Why the gates are closed now (2026-12-16)

- SAP is pre-freeze (`sap_frozen=false`) and the shadow span is only a few days
  with partial coverage, far below a convective season (let alone two seasons).
- Raudal calibration has 4 matched positive segments and 0 negative controls
  against a minimum of 30/30.
- Probabilistic alert calibration has many matched negatives (~900) but zero
  positive W1 gust events in the live shadow window; both classes need ≥30.
- Ensemble verification now uses non-overlapping triples and leave-one-case-out
  spread selection instead of choosing k on the test cases. The production
  artifact has 52 non-overlapping cases over only 3 distinct UTC days (raw CRPS
  4.923 → calibrated 4.612, Brier 0.0409); it needs ≥30 days and remains
  `status=descriptive` because the target is a surface-proxy (cold-cloud BT).
- Multimodel blend now has ECMWF-vs-station validation evidence (`status=ok`,
  8 archived cycles / 148 matches; current single-cycle fallback remains 31
  matches) and all live NWP artifacts present, but still lacks the verified
  multi-season archive (4 days < 180 / coverage ~73% < 90%); GFS deterministic,
  GEFS mean/spread summary and actual 31-member GEFS fraction are all negative
  at 90 km/h, and the exploratory GFS+GEFS logistic blends (test n=31, 5
  positives; Brier 0.1259 / 0.1260, AUC 0.8077 / 0.8154, Brier-skill 95% CI
  includes zero) and the cycle-issue GLM satellite variant (test Brier 0.1062,
  2 hits / 3 misses / 0 false alarms, AUC 0.792, BSS CI includes zero) are
  explicitly `exploratory_descriptive_not_p2_ready`, not calibrated operational
  probabilities.
- NASA Earthdata credentials for IMERG Final are absent; radar (SINARAME/DMH)
  has no operational archive or usable beam for low-level rain.
- No CUDA GPU on the current VPS; CPU/ONNX is available for inference of small
  models but not for training.
- No `cost_loss_decision.json` with a stakeholder ratio and cost/loss
  definitions exists to set cost-loss thresholds honestly.

## 4. What is ready for P2 when gates open

- Stable P1 contracts: sensor masks/freshness, QC-gated nowcast artifacts,
  valid-time anchoring, per-lead ensemble perturbations, alert hazard-index vs
  calibrated-probability split and temporally joined verification.
- `scripts/p2_readiness.py` and `p2_readiness.json` give a machine-readable
  checklist so the first P2 change cannot silently bypass the gates.
- `GET /api/nowcast/p2-readiness` serves the refreshed artifact read-only and
  `refresh_nowcast_artifacts.sh` regenerates it every 10 minutes on the VPS.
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
