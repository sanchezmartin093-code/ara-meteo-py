# Statistical Analysis Plan (SAP) — Ára Alert

**Version:** 0.1 (draft, pre-freeze)
**Revision:** 2026-12-12 (Phase-1 audit corrections + exploratory R2a–R2c raudal tiers; still pre-freeze)
**Scope:** national nowcasting and verification for the 17 departments of Paraguay plus
Asunción. DMH/DINAC remains the competent authority.
**Not in scope:** issuing official warnings. DMH/DINAC remains the competent authority.

This SAP must be frozen (signed Git tag `v0.1-sap-frozen`) **before** the evaluation
period is examined. Deviations are recorded in section 12.

## 1. Decision and estimand

The product answers one operational question:

> Given the data available at time *t*, what is the probability that a damaging gust
> (≥ 90 km/h) or torrential rain (≥ 30 mm/h) will affect a 10 km cell **anywhere in
> Paraguay** during the next 18 hours, and with what lead time?

The estimand is the **calibrated probability of exceedance** for a defined space-time
window, not a deterministic gust value. Deterministic magnitudes are reported only as
P50/P90 with explicit uncertainty. The operational national grid is 165×165 (~6 km);
verification is aggregated to 10 km cells to match station representativeness. GFS/GEFS
remain ~25 km, so the fine grid is a display/assimilation grid, not effective NWP
resolution.

## 2. Event definitions

| ID | Hazard | Definition | Primary/secondary |
|---|---|---|---|
| W1 | Severe wind | Gust ≥ 90 km/h at a quality-controlled station, or a damage report consistent with ≥ 90 km/h within the polygon | **primary** |
| W2 | Extreme wind | Gust ≥ 110 km/h | secondary |
| R1 | Torrential rain | ≥ 30 mm/h at a station, or ≥ 60 mm/6 h over a 10 km cell | **primary** |
| R2a | Minor street flooding | Water on the street, still passable; no vehicle damage | exploratory |
| R2b | Impassable raudal crossing | Water depth ≥ 30 cm, crossing closed, or a vehicle stalled | exploratory |
| R2c | Life-threatening raudal | Vehicle swept, rescue, evacuation or injury | exploratory |
| C1 | Compound | W1 and R1 in the same 10 km cell and 3 h window | secondary |

A "hit" requires the event to occur inside the forecast polygon and inside the valid
window. Areal verification uses a neighbourhood (fractions skill score) to avoid
double-penalising displacement. R2a–R2c are exploratory raudal severity tiers; they are
reported separately and never replace the W1/R1 primary endpoint. The full raudal chain
and its 3-hourly GEFS limitation are in `docs/RAUDAL.md`.

## 3. Data

| Layer | Source | Role | Latency | Archive |
|---|---|---|---|---|
| Surface | DMH EMAs, METAR, SMN, INMET, OMBG | truth + nowcast | 10 min | **to build** |
| Pressure | dense barometer network (to deploy) | wake-low detector | 1 min | **to build** |
| Satellite | GOES-19 ABI C13, GLM | cloud-top, lightning | 1–10 min | NOAA S3 |
| Radar | SINARAME + repaired DMH radar | RIJ, bow echo, QPE | 5–10 min | **to build** |
| NWP | IFS 0.25/0.1, AIFS, ICON, GEFS, WRF-SMN | environment | 1–10 h | vendor |
| Impact | ANDE, SEN, municipalities | covariates + post-event | days | request |

**Excluded:** Blitzortung (terms prohibit storm-warning use), Open-Meteo free tier
(non-commercial), and any source without a stable archive or licence.

### 3.1 Missing data

- Station dropout is **informative** (power/telemetry failures cluster around the event).
  Missingness is modelled explicitly; a station that is down is never imputed as "calm".
- If > 30% of the pressure network is missing, the wake-low detector returns
  `insufficient_data`, not "no alert".
- Satellite L2 DSI/TPW are clear-sky only and are not used at night under cloud.

## 4. Predictors (v0 rule engine)

### Layer A — environment (6–18 h)
- SALLJ proxy: 850 hPa wind ≥ 12 m/s **from the north** (`v850 < 0`), and a
  850–700 hPa speed maximum ≥ 6 m/s. A south-westerly post-frontal jet does not
  qualify. IFS/ICON/GEFS agreement is required for the orange/red levels.
- MUCAPE ≥ 1500 J/kg; **CIN is reported, not hidden**: high CAPE with a strong cap
  is not a storm trigger. 0–6 km shear ≥ 18 m/s.
- PWAT ≥ 50 mm; mid-level RH (700–500 hPa) for the wind/rain branch.
- Ensemble exceedance: fraction of GEFS members (31, public domain) with gust
  proxy ≥ threshold (not the raw P90 of a 25 km gust field). The deterministic GFS
  member is only a fallback and is labelled as such.

### Layer B — mesoscale (2–6 h)
- WRF-SMN 4 km: 10 m wind, precipitation, hourly evolution. **No reflectivity, no
  gusts, no pressure levels** — these are not available in the open dataset.
- Motion: GFS Corfidi downshear vector (850–300 hPa simple mean; 300 hPa requested
  explicitly) sampled at each station for `+1 h` and public ETA labels. A GOES C13
  FFT optical-flow vector is available at `/api/goes/motion.json`; blending it with
  Corfidi/NWP is still Phase 2.
- GOES-19: cold-cloud shield area, cloud-top cooling rate, overshooting tops,
  BTD (C08−C13, C13−C15) and GLM FED/MFA/TOE when the quantitative ingestion is
  enabled. Cloud-top positions are corrected for parallax (~10–15 km at 14–16 km
  tops over Asunción) before any 10 km cell verification.
- Radar (when available): bow echo, rear-edge reflectivity gradient, RIJ.

### Layer C — nowcast (10–60 min)
- **Pressure-network wake-low detector** (primary): Δp ≤ −3 hPa/h in a 15–30 min
  window at ≥ 2 stations within 60 km, amplitude ≥ 8 hPa, wind veer ≥ 30°, and a
  cold cloud shield (T_B ≤ −60 °C) over the target. The tendency is corrected for
  the semi-diurnal barometric tide S2 (A₂ ≈ 1.4 hPa, phase ≈ 10:00 local). The
  current cold-cloud flag is areal over the Paraguay window (fraction of pixels
  ≤ −60 °C ≥ 0.5), not a per-station test; per-cell GOES ingestion is Phase 2.
- If more than 30% of the pressure network is missing, the detector returns
  `insufficient_data`, never "no alert".
- GOES IR cooling rate and GLM flash-rate trend (secondary; not sufficient alone).
  The current implementation is a grid-cell density change against the previous
  numeric grid, not a storm-cell tracked 2σ lightning jump. It is a research
  diagnostic with no calibration and does not trigger an alert until the shadow
  season is evaluated.
- Radar extrapolation and RIJ detection (when available).

### Layer D — impact and message
- Exposure (population, schools, hospitals), vulnerability, ANDE feeder map.
- Message template with level, window, P50/P90, actions, and source trace.

## 5. Model v0

A **transparent rule engine with calibrated thresholds**, not a black-box ML model.
Reasons: no multi-season archive yet, legal accountability, and the need to explain
every alert. Thresholds are calibrated on the training period and frozen before test.

Machine learning (gradient boosting / temporal CNN) is a **Phase 3** option, trained
only after ≥ 2 full seasons of archived radar + pressure data, exported as ONNX or
tabular parameters (no `.pkl`).

## 6. Causal rationale

```mermaid
flowchart LR
  SALLJ[SALLJ / moisture] --> MCS[Organised MCS]
  SHEAR[Shear + CAPE] --> MCS
  MCS --> STRAT[Stratiform shield + RIJ]
  STRAT --> WL[Wake low]
  DRY[Mid-level dry air] --> WL
  WL --> GUST[Surface gust]
  MCS --> RAIN[Rain rate]
  GUST --> IMPACT[Impact]
  RAIN --> IMPACT
  EXP[Exposure] --> IMPACT
```

The 8 December case is the motivating example: the gust was a **wake low**, not a
downburst (see `MECHANISM_2026-12-08.md`).

## 7. Validation design

- **Hindcast:** 2018–2026, subject to data availability.
- **Split:** train/calibrate 2018–2024; test 2025–2026. No random K-fold.
- **Temporal blocking:** whole seasons (Oct–Mar) held out; no future information.
- **Spatial buffer:** 50 km between train and test stations to limit leakage.
- **Prospective shadow mode:** one full convective season (2026–27) with no public
  alerts; all decisions logged.
- **Baselines:** DMH CAP warnings, persistence, climatology, and a "SALLJ-only" rule.

## 8. Metrics

Primary: POD, FAR, CSI for W1 and R1 at each lead window, with 95% bootstrap CIs
(block bootstrap by event). Secondary: FSS (neighbourhood 20/40/60 km), Brier score
with its reliability/resolution/uncertainty decomposition, CRPS for ensemble
forecasts, reliability slope, lead-time curve, and message latency.

Full definitions and reporting template: `VERIFICATION_PROTOCOL.md`.

## 9. Sample size

Minimum 30 events per stratum (organised MCS / wake low / isolated) for stable CIs.
If a stratum has < 30 events, results are reported as descriptive only.

## 10. Sensitivity

- Threshold ±10 km/h and ±5 mm/h.
- With/without radar; with/without pressure network.
- Day vs night; urban vs rural stations.
- Excluding the 8 December 2026 case from calibration (leave-one-event-out).

## 11. Pre-registration

- Tag `v0.1-sap-frozen` before opening the 2025–2026 test period.
- Hash of this file recorded in `auditoria/HASHES.sha256`.
- Any change after the freeze is listed in section 12 with date, reason and impact.

## 12. Deviations

| Date | Section | Change | Reason | Impact |
|---|---|---|---|---|
| — | — | — | — | — |

## 13. Governance

- No public alert while `config.shadow_mode = true`.
- Every alert must be explainable by ≥ 2 independent triggers.
- DMH/DINAC co-design and disclaimer are prerequisites for Phase 2.
- Data protection: Ley 7593/2025 (in force Nov 2027) and Constitution art. 33/135;
  see `GOVERNANCE_LEGAL_ETHICS.md`.
