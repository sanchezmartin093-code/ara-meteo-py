# Architecture v1 — Ára Alert

**Status:** historical design note (2026-12-09), kept for provenance. It is **not** the
current capability statement. For what is implemented, tested or shadow-verified see
[`CAPABILITY_MATURITY.md`](CAPABILITY_MATURITY.md).
**Constraints (user, 2026-12-09):** independent researcher; no funding; no institutional
partner; national scope; public service; no access to the DMH CAP archive; AI-assisted
development; wants a fast, non-Python-heavy stack.

These constraints are part of the design, not an afterthought.

## 1. What they imply

| Constraint | Consequence |
|---|---|
| No funding | Free/open data, free tiers, no SMS at scale, no radar purchase |
| No partner | No official alerts; "experimental" label; no CAP archive |
| National scope | Read-only national map is feasible; alerting must be pilot-first |
| No archive | Cannot train ML; start a recorder now; rules first |
| Independent | Legal cover via fiscal sponsor/NGO; disclaimers; no "official" claim |
| AI-assisted | Prefer a small, well-documented stack with large training corpus |

## 2. What exists and what can be obtained

Already documented in `DATA_SOURCES_LICENSES.md` and `CASE_FREEZE_2026-12-08.md`.
Summary:

- **Owned by Paraguay:** one Doppler radar (out of service), EMAs (~10 min, no archive),
  WRF, radiosonde, lightning network, GOES imagery, CAP.
- **Free and obtainable:** GOES-19 ABI/GLM, IFS/AIFS, ICON, GEFS, WRF-SMN, SINARAME
  images, SMN/INMET stations, OMBG, GPM/IMERG, NOAA-20/21, Metop-C, Sentinel-1/3,
  COSMIC-2.
- **Obtainable only with agreements:** DMH EMAs history, DMH CAP archive, SINARAME
  archive, ANDE outages, CML from mobile operators, GNSS-PWV from CORS operators.
- **Not obtainable:** real-time polar direct broadcast without a ground station;
  mesoscale GOES sectors (NWS-tasked); commercial lightning without a licence.

## 3. “Polar” — clarification

There is no meteorological programming language called “polar”.

- **Polars** (Rust dataframe engine): yes, part of the stack.
- **Polar** (Oso policy language): not relevant.
- **Polar-orbiting satellites:** a data source, not a language.
- **Polarimetric radar:** a sensor, not a language.

The design uses **polar-orbiting satellites for environment/QPE/validation** and
**polarimetric radar (when available) for nowcasting**. It does not use polar satellites
for 15-min warnings: revisit is hours, not minutes.

## 4. Architecture

```mermaid
flowchart TB
  subgraph OBS[Observation]
    GEO[GOES-19 ABI + GLM]
    POL[NOAA-20/21, Metop-C, GPM, COSMIC-2]
    RAD[SINARAME + DMH radar]
    SUR[EMAs + METAR + GNSS-PWV + CML]
    BAR[Barometer network]
  end
  subgraph ENV[Environment 2-18 h]
    AI[IFS/AIFS + GraphCast/GenCast/Pangu]
    ENS[GEFS/ICON ensembles]
  end
  OBS --> QC[Quality control + fusion]
  ENV --> QC
  QC --> OBJ[Object detection: cells, lines, shields]
  OBJ --> NOW[Nowcast 0-2 h: advection + ML]
  QC --> WL[Wake-low detector: Δp, wind veer, IR]
  NOW --> PROB[Calibrated probabilistic model]
  WL --> PROB
  PROB --> DEC[Decision: cost-loss + polygon]
  DEC --> CAP[CAP + email/push]
  DEC --> LOG[(Audit + verification)]
```

## 5. Model layers

### Layer A — environment (2–18 h)
- Inputs: IFS 0.25/0.1, AIFS, GEFS (31 members), ICON, GraphCast/GenCast/Pangu.
- Features: SALLJ proxy (850 hPa ≥ 12 m/s), MUCAPE, 0–6 km shear, PWAT, mid-level RH.
- Output: probability of organised convection; **member exceedance fraction**, not P90.
- Evidence: Sobash et al. (surrogate severe), Stensrud et al. (warn-on-forecast),
  Lam et al. (GraphCast), Price et al. (GenCast), Bi et al. (Pangu).

### Layer B — mesoscale (2–6 h)
- Inputs: WRF-SMN 4 km (surface only), ICON, GOES IR, radar when available.
- Features: cold-cloud shield growth, cloud-top cooling, bow-echo/RIJ signatures.
- Output: probability of a severe MCS segment; expected window ±45 min.

### Layer C — nowcast (0–2 h)
- Inputs: radar (if available), GOES ABI, GLM, CML, GNSS-PWV, surface.
- Methods: object tracking + optical flow + learned residual (U-Net/ConvLSTM/Transformer).
- Output: 10-min precipitation/wind probability; object polygons.
- Evidence: Ravuri et al. (DGMR), Zhang et al. (NowcastNet), Cintineo et al.
  (ProbSevere), Lagerquist et al. (ML severe wind).

### Layer D — wake-low / downburst (0–60 min)
- Wake low: Δp ≤ −3 hPa/h at ≥ 2 stations, amplitude ≥ 8 hPa, wind veer ≥ 30°,
  cold shield ≤ −60 °C.
- Downburst: radar RIJ/divergence, echo descent, GLM jump (only if radar exists).
- Output: high-specificity flag; requires two independent triggers.
- Evidence: Johnson & Hamilton (1988), Coleman & Knupp (2011), Schultz et al. (2011).

### Decision
- Calibrated probability + cost-loss threshold.
- Levels: amarillo / naranja / rojo; two triggers; hysteresis; rate limit.
- Output: polygon, window, P50/P90, triggers, sources, confidence, CAP.

## 6. Evidence integration

| Evidence | Component | Integration | Conflict / limit |
|---|---|---|---|
| Ravuri et al. 2021, *Nature* | Nowcast ML | Generative residual on radar/IR | Needs radar archive; satellite-only transfer uncertain |
| Zhang et al. 2023, *Nature* | Extreme rain | Extreme-weighted loss | Requires high-resolution radar |
| Cintineo et al. 2014/2020, *WAF* | ProbSevere fusion | Satellite + radar + NWP meta-features | Without radar, replace with CML/GNSS/pressure and recalibrate |
| Lagerquist et al. 2017, *WAF* | Severe wind ML | Storm-scale features | Radar-dependent; pressure branch compensates |
| Stensrud et al. 2009, *BAMS*; Lawson et al. 2021, *WAF* | Warn-on-forecast | Probabilistic 0–6 h | Needs CAM ensemble; use global ensemble + downscaling |
| Sobash et al. 2011, *WAF* | Surrogate severe | Member exceedance | Coarse 25 km; calibrate locally |
| Salio et al. 2007, *MWR* | SALLJ/MCS | Nocturnal regime, stratification | Regional, not local |
| Zipser et al. 2006, *BAMS*; Nesbitt et al. 2021, *BAMS* | Extreme convection | Event definition, field campaigns | SESA, not Asunción-specific |
| Overeem et al. 2013, *PNAS* | CML rainfall | Dense QPE/nowcast | Operator agreement; link metadata |
| Benevides et al. 2015 | GNSS-PWV | Pre-convective trigger | CORS coverage; processing |
| Johnson & Hamilton 1988; Coleman & Knupp 2011 | Wake low | Pressure detector | Radar needed for RIJ confirmation |
| Roberts & Lean 2008; Gneiting & Raftery 2007 | Verification | FSS, CRPS, reliability | Pre-register |
| Lam et al. 2023, *Science*; Price et al. 2025, *Nature*; Bi et al. 2023, *Nature* | AI NWP | 6–18 h environment | Not for 0–2 h; bias correction |

**Integration logic.** One meta-learner (logistic regression or gradient boosting) combines
three branches: environment, nowcast, wake-low. Each branch is calibrated separately, then
stacked with out-of-fold predictions. This is how ProbSevere integrates heterogeneous
predictors, adapted to a no-radar setting.

## 7. Stack

Given no funding, one developer and AI assistance, the optimum is **few moving parts**,
not maximum theoretical speed. The bottleneck is data latency, not language.

| Layer | Choice | Why |
|---|---|---|
| Data files | Parquet + Zarr on Cloudflare R2 | free egress, columnar, cloud-native |
| Query | DuckDB + PostGIS | free, fast, SQL |
| Ingest | Python + **Polars** + httpx | Polars is Rust; speed with Python ergonomics |
| Heavy ingest | Rust worker only if needed | S3/GOES decoding at high volume |
| Model | PyTorch/JAX (research) → ONNX Runtime (prod) | portable, CPU-friendly |
| API | FastAPI + Uvicorn | fast to build, enough for thousands of users |
| Web | SvelteKit + MapLibre on Cloudflare Pages | static, cheap, accessible |
| Alerts | Resend (email), Telegram bot, PWA push | free/cheap; SMS only with sponsor |
| Orchestration | systemd timers on a €5 VPS | no Kubernetes |
| CI | GitHub Actions | free |
| Monitoring | Uptime Kuma + Sentry free | enough |

**If you insist on “not Python”:** Rust + Polars + Arrow + Axum + ONNX Runtime. It is
faster at runtime but roughly doubles development time for a solo researcher. The
recommended compromise is Python control plane + Polars/Rust data plane.

**What not to use:** Kubernetes, Kafka, a data lake, a GPU cluster, a custom database.
They add failure modes without improving lead time.

## 8. National vs pilot

A national **alert** service with no radar, no funding and no partner is not viable.
A national **read-only** service is viable.

| Tier | Coverage | Channels | Status |
|---|---|---|---|
| National read-only | all Paraguay | web, email digest | feasible now |
| Asunción/Central pilot | metro + Central | push, email, SMS (sponsor) | needs 5–10 barometers |
| Corridor pilot | Chaco–Central–Alto Paraná | web + email | needs SINARAME archive |

This is the honest scope: national map, pilot alerts.

## 9. Metrics

| Metric | Question | Trade-off |
|---|---|---|
| POD | Did we catch the event? | higher POD usually raises FAR |
| FAR | How many alerts were false? | lower FAR usually lowers POD |
| Lead time | How early? | longer lead = less precision |
| Spatial precision | How close? | tighter polygon = more misses |
| Impact / cost-loss | Did it help? | needs user economics |

**Recommended primary metric:** *useful lead time at a fixed false-alarm budget* —
e.g., minutes of lead at FAR ≤ 0.30 and POD ≥ 0.70 for W1 (≥ 90 km/h) in 0–60 min.
This captures the operational value better than any single POD or FAR.

There is no universal international FAR standard. WMO recommends verification and
cost-loss analysis; operational services accept higher FAR for life-threatening hazards.
For a public service in Paraguay, target FAR ≤ 0.30–0.35 for orange/red, POD ≥ 0.70,
and publish the curve.

## 10. Shadow mode

Run the full pipeline in parallel for one convective season (Oct–Mar) and **do not send
public alerts**. Log every decision, compare with observations, compute POD/FAR/latency,
and publish a report. It protects the public, avoids legal exposure and produces the
evidence needed to justify a public launch. It is not optional.

## 11. Verification

`VERIFICATION_PROTOCOL.md`: contingency tables, FSS 20/40/60 km, Brier/reliability,
lead-time curve, block bootstrap, stratification by mechanism, baselines (DMH CAP,
persistence, climatology, SALLJ-only).

## 12. Risks

- No radar archive → ML nowcast cannot be trained; rules + satellite only.
- No CAP archive → baseline reconstructed from press; weaker.
- No funding → SMS impossible at scale; email/push only.
- No partner → no official status; "experimental" label.
- Solo maintenance → 24/7 impossible; fail silent, monitor.
