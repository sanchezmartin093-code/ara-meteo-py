# Verification protocol — Ára Alert

This protocol defines how the model is judged. It is written **before** the test period
is opened and is part of the frozen SAP.

## 1. Verification units

- **Point:** a 10 km × 10 km verification cell around a target, sampled from the
  operational 165×165 (~6 km) national grid. The national sample includes at
  least one target per department (Asunción, Central, Alto Paraná, Itapúa, Boquerón,
  Alto Paraguay, Concepción, Amambay, Canindeyú, San Pedro, Caaguazú, Caazapá,
  Guairá, Paraguarí, Cordillera, Misiones, Ñeembucú and Pdte. Hayes), not only the
  metropolitan area.
- **Window:** fixed lead windows: 0–30 min, 30–120 min, 2–6 h, 6–18 h.
- **Truth:** quality-controlled station observation (W1, R1) or a documented impact
  report. METAR-only truth is not accepted for gusts because of the 10-min mean and
  station outages.
- **Independent areal truth (optional):** GPM IMERG Final (0.1°, half-hourly) for
  accumulated rain and SINARAME radar where the beam is usable. IMERG Final lags about
  3.5 months, so it is a post-season verification source, not an operational trigger.
  Radar is only a partial check: the public SINARAME images are token-gated and have no
  archive, and the beam over Asunción is too high for low-level rain. Neither source
  replaces the station primary endpoint.

## 2. Contingency table

For each cell × window × threshold:

| | Event observed | Event not observed |
|---|---|---|
| **Alert issued** | hit (H) | false alarm (F) |
| **No alert** | miss (M) | correct negative (C) |

- POD = H / (H + M)
- FAR = F / (H + F)
- CSI = H / (H + M + F)
- Bias = (H + F) / (H + M)

No "POD/FAR" is reported without the event definition, the window and the sample size.

## 3. Spatial verification

Displacement is the dominant error at 4–25 km. Use the **fractions skill score** (FSS)
with neighbourhoods of 20, 40 and 60 km, and report the 60 km FSS as the headline
spatial metric. A forecast that is right but 30 km off is not a total miss.

The pre-registered scales are 20/40/60 km. The harness also accepts any comma-separated
list (`--fss-km 10,25,50`); 10/25/50 km is a useful sensitivity set for the 165×165
(~6 km) display grid, but it must be labelled **supplementary** and cannot replace the
frozen primary scales.

## 4. Probabilistic verification

- Brier score and Brier skill score against climatology, reported together with the
  **reliability–resolution–uncertainty decomposition**. The decomposition is computed
  on the same probability bins as the reliability table; it approximates the Brier
  score and must converge to it as the bins are refined.
- Reliability diagram and slope (calibration).
- Sharpness (distribution of forecast probabilities).
- **CRPS** for ensemble/quantile forecasts (`ens_1..ens_n` columns plus
  `observed_value`); lower is better.
- Ranked probability score for the four alert levels.

## 4.1 Implementation

`scripts/verify_forecasts.R` computes POD/FAR/CSI/Bias, Brier/BSS, the Brier
decomposition, empirical CRPS when ensemble columns are present, and FSS for
neighbourhoods of 20/40/60 km when `x_km`/`y_km` columns are present. The script
must pass `--selftest` before any result is published.

## 5. Lead-time curve

Plot POD and FAR as a function of lead time (0–30 min to 18 h). Report the **lead time at
which POD ≥ 0.6 with FAR ≤ 0.4**, if any. This is the honest "early warning" number.

## 6. Stratification

Report separately for:
1. Organised MCS / squall line.
2. Wake low (rear-stratiform wind).
3. Isolated summer cells.
4. Synoptic front / SALLJ nocturnal event.

The 8 December case belongs to stratum 2 and must not be used to claim skill in stratum 3.

### 6.1 Impact-stratified verification (IBF)

When the verification dataset carries an optional `impact_level` column
(`low|moderate|high|extreme`, from the matrix in [`IBF.md`](IBF.md)), report POD,
FAR, CSI and Brier **by impact band** in addition to the overall and regime blocks.
`scripts/verify_forecasts.R` emits `by_impact_level` automatically and validates the
allowed values. Bands with fewer than 30 events are descriptive only.

The impact-stratified table answers a different question from the hazard contingency
table: not "did we catch the storm?" but "did the impact we announced materialise?".
Both must be published; neither replaces the frozen primary endpoint.

### 6.2 Raudal-specific verification (R2a–R2c, exploratory)

Raudal is verified against moderated citizen reports, SEN/municipal reports, media and
field evidence, using the tiers in `SAP.md` §2. Report time is matched to the
`flash_flood` field at the nearest 10 km verification cell: ±60 min for R2a/R2b and
±3 h for R2c. Pending reports are not truth. The citizen report contract now carries
optional `water_depth_cm` and `impassable`; a report with depth ≥30 cm or
`impassable=true` can support R2b, but it still requires moderation.

Report POD/FAR/CSI at the 55 and 75 display cuts, FSS at 10/25/50 km as a supplementary
scale, and the Brier/BSS only as a **score** (the index is not calibrated, so it is not a
probability). Stratify by Asunción/Central vs other departments and by
day/overnight. Below 30 R2 events, report descriptive intervals only. The 3-hourly GEFS
rain rate is a known limitation for 30-min bursts; see `docs/RAUDAL.md`.

## 7. Baselines

| Baseline | Definition |
|---|---|
| DMH CAP | official warning polygon and level, mapped to the same windows |
| Persistence | alert continues if the previous 30 min had an alert |
| Climatology | seasonal frequency of W1/R1 |
| SALLJ rule | 850 hPa wind ≥ 12 m/s + PWAT ≥ 50 mm, no mesoscale layer |

Improvement is reported as a paired difference with 95% CI, not as a single ratio.

## 8. Uncertainty

- Block bootstrap by event (1,000 resamples), not by observation.
- Report 95% CI for POD, FAR, CSI, FSS and Brier skill.
- With < 30 events per stratum, report descriptive intervals only and say so.

## 9. Shadow mode

One full season (Oct 2026 – Mar 2027) with:
- no public alerts;
- every decision logged with triggers, sources, latency and outcome;
- weekly review;
- a public post-season report regardless of results.

Only after a satisfactory shadow evaluation can Phase 2 (read-only public web) start.

## 10. Event report template

For every alert (shadow or public):

```
alert_id, issued_at, level, hazard, window, polygon
triggers: [source, value, timestamp]
model: version, thresholds, calibration date
observation: station, value, time, quality flag
outcome: hit / false alarm / miss / correct negative
latency: data -> decision -> delivery (seconds)
notes: what would have changed the decision
```

## 11. Data quality gates

- Station value rejected if `quality_flag != ok`.
- Gust must be ≥ sustained wind.
- Pressure tendency requires ≥ 2 stations and a 10-min cadence.
- Satellite pixel must be inside the valid disk and not at the limb.
- Any source older than its declared latency is flagged `stale` and cannot trigger.

## 12. Reporting

- Internal: weekly during the season.
- Public: annual verification report with contingency tables, lead-time curves and
  a plain-language summary.
- Negative results are published. The system's credibility depends on it.
