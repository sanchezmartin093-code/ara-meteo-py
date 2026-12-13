# Nowcasting evolution plan — physics-informed, probabilistic and sectoral

**Status:** verified roadmap, not an implementation claim.
**Date:** 2026-12-13.
**Scope:** Asunción and the Central Department first; the national 165×165 display
grid remains.
**Relation to the frozen protocol:** this document does **not** modify the pre-freeze
SAP, the pre-registered verification scales, the operational thresholds, the CAP
contract, `shadow_mode`, or the governance gates. Any change to those is a separate
SAP deviation after the `v0.1-sap-frozen` tag.

This is the repository's verified adaptation of an external evolution proposal
(“Ára Alert towards physics-informed nowcasting, probabilistic forecasting and
MAZU-style sectoral impact”). The original proposal is directionally correct, but
several of its premises do not match what Ára Alert implements or what the free
data can support today. Those points are corrected below and the phases are
re-ordered so that no model is trained before its labels exist.

---

## 1. Verdict in one page

The proposal identifies the right three gaps:

1. the absence of a national radar, which makes a satellite + lightning + pressure
   nowcast necessary;
2. the deterministic output, which does not quantify uncertainty;
3. the generic four-level civil scale, which does not tell a drainage crew, a
   utility or a school what to do.

It is **not** executable as written in Phase 0–1. Four corrections are structural:

- **Cadence.** GOES-19 ABI full-disk C13 over Paraguay is every 10 minutes, not
  1–5 minutes. GLM is every 20 seconds, but it is not an image. A 5-minute
  scheduler is possible; a 5-minute ABI product is not.
- **Geography.** There is no 10 km polygon product. The operational grid is
  165×165 (~6 km), 10 km is the verification cell, and the CAP polygon is a
  coarse department box. Stable `polygon_id`/`subbasin_id` identifiers must be
  built before the sectoral matrix can reference them.
- **Data.** OMBG-UNA is one observatory with an hourly public API and a rolling
  three-month archive, not a barometric network. DMH EMAs publish every 10 minutes
  but have no archive. AIFS publishes no 10 m gusts, no CAPE and no precipitation
  rate, and its open 0.25° stream is 6-hourly. A multi-model BMA cannot be
  calibrated on sources that are not ingested or archived yet.
- **Model timing.** The SAP makes machine learning a Phase 3 option after at
  least two convective seasons. A PINN trained now would have no multi-season
  labels, no radar truth and no independent test set. The honest first step is a
  deterministic, physically constrained nowcast (optical flow + Corfidi +
  wake-low + rules), followed by a learned residual only when the archive exists.

The proposal is therefore adopted as a **Phase 0–4 roadmap**, with the
learned, probabilistic and sectoral components deferred to Phase 2–4. Nothing
in the current runtime is replaced.

---

## 2. Claim-by-claim verification

| # | Claim in the proposal | Verdict | Evidence and correction |
|---|---|---|---|
| 1 | GOES-19 ABI C13 + GLM at 1–5 min | **Partly correct** | ABI full-disk is 10 min; 1-min mesoscale sectors are NWS-tasked and do not cover Paraguay. GLM LCFA is produced every 20 s. The 1–5 min figure is S3 object availability/latency, not scan cadence (`config.yml`; `PRODUCT_PLAN.md`). |
| 2 | A 5-minute operational cycle | **Not supported for ABI** | A scheduler can run every 5 min, but new C13 imagery arrives every 10 min. Use 10-min ABI, 1-min GLM aggregation and event-driven pressure; do not promise 5-min ABI. |
| 3 | 10 km polygons are the canonical external unit | **Not implemented** | The operational grid is 165×165 (~6 km); 10 km is the verification cell (`SAP.md`, `VERIFICATION_PROTOCOL.md`). The CAP polygon is a 0.6° box around the alert's department point (`crates/clima-server/src/feeds.rs`). A stable polygon/subbasin catalogue is a Phase 0 deliverable. |
| 4 | Four civil levels (Informativo, Amarillo, Naranja, Rojo) | **Confirmed** | `config.yml`, `schemas/alert.schema.json` and `data_contract.yml` use the Spanish identifiers. Do not introduce `orange` in the JSON. |
| 5 | JSON, CAP 1.2, OpenAPI and MCP contracts | **Confirmed, with limits** | OpenAPI 3.1, CAP 1.2 XSD tests and a stateless MCP server exist. The MCP server now exposes eleven read-only tools, including nowcast quality, ensemble, sectoral and verification proxies. |
| 6 | Shadow mode | **Confirmed** | `shadow_mode: true`; public feeds are gated and CAP is `<status>Test</status>` until the gates pass. |
| 7 | OMBG-UNA is a barometric network | **Partly correct** | It is a single observatory: hourly public API, rolling three-month archive. A dense PWS/barometer network is planned, not deployed (`config.yml`, `PWS_NETWORK.md`). |
| 8 | DMH-DINAC EMAs every 10 min with no archive | **Confirmed** | `config.yml`; the public endpoint is polled every 10 min, but there is no official history. The server keeps a rolling 120 h rain history for raudal; that is not a substitute for an upstream archive. |
| 9 | The national radar has been out since May 2026 | **Confirmed as documented** | Recorded in the case file and press references. SINARAME images are token-gated and have no public archive. This audit did not independently re-report the outage. |
| 10 | Multi-model NWP GFS/ECMWF/AIFS/ICON/WRF | **Partly implemented** | GFS/GEFS are live; IFS/AIFS are probed; ICON is configured; WRF-SMN is surface-only. AIFS has no `10fg`, `mucape` or `tprate` and is 6-hourly in open data; WRF-SMN has no reflectivity, gusts or pressure levels. |
| 11 | GEFS 31-member ensemble | **Implemented, uncalibrated** | Member fractions for P(≥1), P(≥15) and P(≥30 mm/h) exist; they are honest fractions, not calibrated probabilities. |
| 12 | PINN in Phase 1 | **Rejected for now** | The SAP makes ML a Phase 3 option after two full seasons of archived radar and pressure data. There is no multi-season archive, no radar truth, no confirmed GPU capacity and one motivating event. A satellite-only PINN would need a formal SAP amendment. Deterministic optical flow + physical rules come first; a PINN is a learned residual after the archive and ablation study. |
| 13 | 10–20 member ensemble at 0–60 min | **Deferred** | Feasible as perturbation of the deterministic nowcast, but only after the deterministic baseline and archive exist. No code is added now. |
| 14 | BMA/isotonic calibration at 1–18 h | **Deferred** | Requires a multi-season archive and operational multi-model ingestion. Current calibration is leave-one-event-out on mock/one-event data and is not a calibration claim. |
| 15 | Thresholds 20/40 mm/h and 60/80 km/h | **Conflict** | Current config uses rain 15/30/50 mm/h and gust 70/90/110 km/h for the alert levels. Use the configured thresholds and calibrate them; do not create a second, undocumented set. |
| 16 | Hail proxy, explicitly experimental without radar | **Already implemented** | `hail_proxy` exists in `clima-core`; it is bounded and explicitly not radar-confirmed. Keep the `experimental_no_radar` label. |
| 17 | Map CAP `<certainty>` from probability ranges | **Implemented opt-in** | Default remains confidence-based. `ARA_CAP_PROBABILITY_CERTAINTY=1` enables ≥0.80 Likely / ≥0.50 Possible / else Unlikely; `Observed` is never emitted for a forecast (`docs/CAP_CERTAINTY.md`). |
| 18 | End-to-end latency < 120 s from GOES availability | **Unrealistic as stated** | ABI scan + S3 + ingest already exceeds 120 s; the current budget is 5–15 min satellite-driven. A < 120 s **processing** budget after the last input is achievable and should be reported separately. |
| 19 | Freeze baseline POD/FAR/CSI/lead time before Phase 1 | **Pending** | The case freeze exists and the shadow recorder is running, but the baseline verification report has not been computed. This is a Phase 0 gate, not a completed task. |
| 20 | MAZU and AINPP as reference systems | **Confirmed** | MAZU is CMA's multi-hazard early-warning platform under WMO Early Warnings for All; AINPP is the WMO/WIPPS AI nowcasting pilot with a Shenzhen kick-off. The comparison is a design reference, not an equivalence claim. |
| 21 | Sectoral impact matrix | **Partial** | The IBF matrix (wind, rain, raudal) is implemented and explicitly uncalibrated; power-grid, mobility and outdoor-event layers are not built. Extend IBF; do not replace it with a parallel matrix. |
| 22 | Go/No-Go: net lead-time gain without increasing FAR | **Align with G2** | The repository gate is G2: POD ≥ 0.60, FAR ≤ 0.40 for W1 at 0–60 min with 95% CI, plus the governance gate. A stricter rule can be added, not run in parallel. |
| 23 | MCP tools `get_probabilistic_nowcast`, `get_sectoral_impact`, `get_system_verification_metrics`, `get_live_station_verification` | **Present** | Added after the read-only endpoints existed; they proxy real artifacts and return 404 `pending` when absent, never invented values. |
| 24 | “Physics-informed” constraints reduce convective hallucinations | **Plausible, unproven here** | Physical constraints are a reasonable regulariser, but the anomaly rate cannot be measured without a labelled archive. Define the anomaly metric and evaluate it in shadow mode. |

---

## 3. What already exists

| Component in the proposal | Current state | Remaining gap |
|---|---|---|
| Multisensor ingest | GOES-19 C13/GLM, GFS, GEFS, METAR, DMH EMAs, OMBG | No dense pressure network; no operational IFS/ICON ingestion; no radar |
| Quality control and sensor masks | Partial: freshness, station quality flags, graceful fallbacks | Explicit per-sensor mask in the public contract |
| 0–60 min motion nowcast | Optical flow (R) and Corfidi blend at +60 min | Grid assimilation, per-cell propagation and learned residual |
| Wake-low detector | Implemented, S2-corrected, fails closed | Depends on a sparse pressure network |
| Probabilistic output | GEFS member fractions, Brier/CRPS/FSS tooling | Multi-model blend and calibration after a season |
| Impact-based forecasting | IBF matrix for wind/rain/raudal | Sector layers for drainage, power, mobility and outdoor events |
| Civil levels | Four-level scale with two independent triggers | Sector-specific escalation and actionable messages |
| Contracts | JSON Schema, CAP 1.2, OpenAPI 3.1, MCP, agent card | Optional CAP probability mapping exists behind a flag; alert JSON/CAP carry `sectoral_impacts` with static layers |
| Verification | Pre-registered POD/FAR/CSI/Brier/FSS/CRPS | Baseline and shadow-season report are pending |
| Archive | 10-min compact snapshots, case freeze, hashes | Multi-season, event-labelled archive |

---

## 4. Adopted roadmap

The original five phases and fourteen steps are preserved, but the content of
Phase 1–2 is re-ordered. Each step has an explicit gate. “Planned” means no
production code path yet.

### 4.1 Target flow (corrected)

```mermaid
flowchart LR
  subgraph I["Ingest"]
    A["GOES-19 ABI C13<br/>10 min"]
    B["GLM<br/>20 s, aggregated to 1 min"]
    C["DMH EMA / METAR<br/>10 min"]
    D["OMBG / PWS<br/>hourly to 1 min"]
    E["GFS/GEFS live<br/>IFS/AIFS/ICON probes"]
  end
  subgraph N["0-60 min deterministic nowcast"]
    F["QC + sensor_mask<br/>derived physical features"]
    G["Optical flow + Corfidi<br/>wake-low + rules"]
  end
  subgraph P["0-18 h probabilistic (after archive)"]
    H["GEFS fractions<br/>multi-model blend"]
    X["10-20 member<br/>nowcast ensemble"]
    J["Calibration<br/>reliability / BSS / CRPS"]
  end
  subgraph S["Sectoral impact (Phase 3)"]
    K["Exposure and<br/>vulnerability layers"]
    L["Risk = P x severity<br/>x vulnerability"]
  end
  M["Contracts<br/>JSON + CAP + OpenAPI + MCP"]

  A --> F
  B --> F
  C --> F
  D --> F
  F --> G
  G --> X
  X --> J
  E --> H
  H --> J
  J --> L
  K --> L
  L --> M
```

A 5-minute scheduler can be added for GLM and pressure, but the ABI box is 10
minutes because that is the only full-disk cadence available over Paraguay. The
current server loop is 10 minutes; the deterministic box is Phase 1, and the
probabilistic and sectoral boxes are Phase 2–3 prototypes, not wired into
alerts.

### Phase 0 — Baseline, grid hierarchy and labelled dataset

**Step 1 — Define the grid hierarchy and stable identifiers.**
Keep the 165×165 (~6 km) display/assimilation grid. Define a 10 km verification
cell centred on each station target. Build a versioned subbasin catalogue for
Asunción and Gran Asunción (Mburicaó, Itay, Lambaré, San Lorenzo, Yukyry and the
other mapped microbasins) from open DEM/hydrography. Publish a GeoPackage/GeoJSON
with `verification_cell_id`, `polygon_id` and `subbasin_id`. Do not reuse a
department code as a polygon identifier.

*Gate:* schema validation, stable identifier hash and licence/provenance record.

**Step 2 — Build the event-labelled historical dataset.**
Consolidate the frozen 8 December case, the hindcast catalogue, METAR/SPECI, DMH
EMAs, OMBG pressure, GLM/C13 features and verified impact reports (raudales, ANDE
outages, tree/roof damage). Split by **event**, never by random minute. Record the
event catalogue, inclusion rules and missingness.

*Gate:* event-level split audit; no future information in any predictor; every
row traceable to a frozen source and hash.

**Step 3 — Freeze the baseline.**
Compute POD, FAR, CSI, lead time, Brier/BSS, FSS 20/40/60 km and reliability for
the current rule engine on the blind test set. Publish the report with data, code
and hashes before any model change.

*Gate:* reproducible baseline report; this is the reference for every later
“improvement” claim.

### Phase 1 — Deterministic, physically constrained nowcast (0–60 min)

**Step 4 — Synchronisation and quality control.**
Use a 5-minute scheduler but a 10-minute ABI cadence. Aggregate GLM to 1-minute
flash density. Treat pressure as event-driven. Carry a per-sensor `sensor_mask`
and never impute a missing station as calm. Derive:

- C13 cloud-top cooling rate, `ΔTb/Δt`;
- GLM flash-density change and a documented lightning-jump proxy (grid-cell
  change is not a storm-cell 2σ jump);
- S2-corrected pressure tendency, `ΔP/15 min`;
- steering flow from the latest NWP cycle.

*Gate:* unit tests for missing/stale/mislabelled sensors; the nowcast must return
a status, not an invented value.

**Step 5 — Deterministic physics nowcast.**
Use optical flow + Corfidi/NWP steering + wake-low + the existing rules. Add
explicit physical constraints: advection consistent with the steering flow,
pressure–convection coherence, mass continuity and temporal smoothness. Keep a
fallback to optical flow + rules if the learned component is unavailable. **Do
not call this a PINN yet.** The first version is a transparent physical model.

*Gate:* ablation against persistence, the fixed NE vector, Corfidi-only and the
current blend; report FSS and lead-time curves. No alert-level change.

**Step 6 — Learned residual / PINN, only after the archive.**
When the SAP Phase 3 archive condition is met — two full seasons of archived
radar and pressure data — or a formally amended SAP authorises a satellite-only
variant, train a compact ConvGRU/U-Net or temporal transformer as a **residual**
on top of the deterministic nowcast. Use
physical regularisation terms (advection, pressure coupling, continuity,
smoothness). Export to ONNX; no `.pkl`. Run the ablation:

1. optical flow only;
2. learned model without physical terms;
3. learned model with physical terms.

*Gate:* measurable CSI/FSS gain at +30 and +60 min without increasing FAR, and
< 30 s inference per cycle on CPU. If the gain is not there, keep the
deterministic model.

### Phase 2 — Probabilistic engine (0–18 h)

**Step 7 — Short-range ensemble (0–60 min).**
Perturb advection vectors, growth/decay and structured dropout around the
deterministic nowcast to produce 10–20 members. Emit p50, p90 and
P(exceedance) per verification cell and horizon (+15, +30, +45, +60 min). Label
the ensemble as uncalibrated until the reliability diagram is computed.

*Gate:* CRPS and reliability improve over the deterministic single value;
member spread is not fabricated when the input is missing.

**Step 8 — Multi-model blend (1–18 h).**
Ingest and archive GEFS first (already live), then IFS/AIFS/ICON when the
operational path exists. Account for AIFS gaps (no gusts/CAPE/precipitation
rate; 6-hourly) and WRF-SMN’s surface-only fields. Use member fractions and a
transparent weighted blend; add BMA/isotonic calibration only after enough
events. Blend the 0–60 min nowcast into the 1–3 h NWP smoothly.

*Gate:* BSS/CRPS versus GEFS-only, IFS-only and climatology; no undocumented
weight changes.

**Step 9 — Operational thresholds and calibration.**
Use the configured thresholds (`rain_mm_h: 15/30/50`, `gust_kmh: 70/90/110`) and
calibrate them on the training period. Publish reliability diagrams, sharpness
and the calibration date. Do not write a second threshold set in the narrative.

*Gate:* BSS > 0 against climatology; reliability slope near 1; thresholds frozen
before the test period.

### Phase 3 — Sectoral impact (MAZU-style)

**Step 10 — Exposure and vulnerability layers.**
Build static/semi-static, versioned layers from open sources (OSM, Copernicus DEM,
SRTM, mapped hydrography, public critical-point lists):

1. urban drainage / raudales: flow accumulation, slope, imperviousness, historic
   critical crossings;
2. power grid: exposed feeders and tree corridors where public data exist;
3. mobility: main arteries, underpasses and flood-prone crossings;
4. outdoor safety: exposure to GLM lightning and sudden gusts.

*Gate:* every layer has a licence, provenance, date and a reproducible build
script. No proprietary or personal data.

**Step 11 — Sectoral risk matrix.**
Extend the existing IBF matrix rather than creating a parallel one. For each
verification cell/subbasin and sector, combine calibrated hazard probability,
expected severity (p90 and duration) and local vulnerability, including
antecedent rain over 3–6 h. Keep the basis token
`expert_defined_phase0_uncalibrated` until impact verification exists.

*Gate:* monotonicity of impact frequency across bands; an impact-specific
verification plan; no claim of calibrated sectoral probability.

**Step 12 — Escalation and the four civil levels.**
Map each sector to `informativo|amarillo|naranja|rojo` with short, actionable
messages. The polygon-level civil level is a transparent rule (for example, the
maximum sector level weighted by life risk). Preserve the full sector breakdown
for technical users and authorities. Ára Alert still does not declare a
civil-protection action; it publishes a hazard and impact assessment.

*Gate:* consistency tests between sector levels and the polygon level; message
templates reviewed in Spanish and Guaraní.

### Phase 4 — Contracts and shadow evaluation

**Step 13 — Retrocompatible contract extension.**
Keep every current field. Add optional blocks only when data exists:
`probabilistic_forecast`, `sectoral_impacts` and `data_quality`. Use the existing
Spanish level identifiers and the existing `low|medium|high` confidence enum.
Include `radar_available: false` and `hail_method: "experimental_proxy"`.

CAP additions must travel as standard `<parameter>` elements; do not break the
1.2 validators. The current `<certainty>` mapping is confidence-based; changing
it to probability ranges is a separate, versioned decision.

MCP: add read-only tools only after the REST endpoints exist. No demo stubs with
invented probabilities.

*Gate:* JSON Schema tests, CAP XSD tests, contract tests against both the Rust
server and the Cloudflare Pages function, and MCP tool tests.

**Step 14 — Shadow evaluation and Go/No-Go.**
Run the new flow in parallel with the current engine for a full convective season,
or at least 60–90 days with 15–20 severe events. Publish an open verification
report comparing old vs new. Promote only if G2 is met (POD ≥ 0.60, FAR ≤ 0.40
for W1 at 0–60 min with 95% CI) and the governance gate passes. A stricter
“net lead-time gain without a FAR increase” rule may be added, but not used to
bypass G2.

*Gate:* G2 + governance + public report with data, code and hashes.

---

## 5. Contract rules

These rules apply to any future implementation of Step 13.

1. **Do not rename existing fields or enums.** `civil_protection_level` remains
   `informativo|amarillo|naranja|rojo`; `confidence` remains `low|medium|high`.
2. **Do not emit a field before its data exists.** A schema may describe an
   optional block, but the server must not return a fabricated probability.
3. **Separate hazard, impact and action.** The CAP `<severity>` is the hazard;
   the civil level and sector levels are `<parameter>` values.
4. **`certainty` is not a probability.** Keep the confidence mapping until a
   probability mapping is agreed, tested and versioned.
5. **One threshold set.** The values live in `config.yml` and in the Rust
   constants; documentation cites them, it does not duplicate them.
6. **Identifiers are stable and versioned.** `polygon_id` and `subbasin_id`
   exist only after the Phase 0 catalogue; never derive them from a display cell
   index.
7. **Data quality is explicit.** `radar_available`, `hail_method`,
   `active_sensors`, `sensor_mask`, `stale_sensors` and `model_regime` must
   travel with any probabilistic product.

Illustrative shape (not emitted by the current server):

```json
{
  "verification_cell_id": "10km:-25.30:-57.60",
  "issued_at_utc": "2026-12-13T18:30:00Z",
  "horizon_minutes": 40,
  "civil_protection_level": "naranja",
  "confidence": "high",
  "data_quality": {
    "radar_available": false,
    "hail_method": "experimental_proxy",
    "active_sensors": ["GOES19_ABI_C13", "GOES19_GLM", "DMH_EMA", "OMBG_UNA"],
    "model_regime": "deterministic_physics_nowcast"
  },
  "probabilistic_forecast": {
    "wind_gust_gt_70kmh": { "probability": 0.75, "p50_kmh": 68, "p90_kmh": 84 },
    "rain_rate_gt_40mmh": { "probability": 0.68, "p50_mmh": 36, "p90_mmh": 58 },
    "severe_lightning": { "probability": 0.85 },
    "hail_proxy": { "probability": 0.35, "status": "experimental_no_radar" }
  },
  "sectoral_impacts": {
    "urban_flash_flood_raudales": {
      "level": "rojo",
      "confidence": "high",
      "driver": "Lluvia intensa probable sobre suelo saturado en la cuenca"
    }
  }
}
```

The numbers above are illustrative only. They must not be copied into a message,
a test fixture or a verification report as if they were observed.

---

## 6. Gates and metrics

| Dimension | Metric | Purpose | Pass criterion |
|---|---|---|---|
| Detection | POD | Did we catch the severe events? | ≥ baseline and ≥ 0.60 for W1 at 0–60 min (G2) |
| False alarms | FAR | Avoid alert fatigue | ≤ baseline and ≤ 0.40 (G2) |
| Anticipation | Mean lead time | Useful time before impact | Positive paired gain with 95% CI |
| Calibration | Brier skill score | Are probabilities realistic? | BSS > 0 vs climatology |
| Calibration | Reliability slope | Do 70% forecasts verify ~70%? | Near 1, with uncertainty |
| Spatial | FSS 20/40/60 km | Displacement-tolerant skill | Improvement at the frozen scales |
| Physical consistency | Non-physical anomaly rate | Audit impossible jumps | < 1% of frames, with the metric documented |
| Processing | Latency after last input | Operational usefulness | < 120 s processing; data-to-publication reported separately |
| Archive | Coverage / demo fraction | Evidence quality | ≥ 90% slots, ≤ 10% demo |
| Governance | G3 | Legal and institutional cover | Signed MOU and review |

Spatial scales 10/25/50 km remain a **supplementary** sensitivity set, not a
replacement for the frozen 20/40/60 km scales.

---

## 7. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| No radar for the foreseeable future | Weak storm-internal structure and hail | Keep the `experimental_no_radar` label; use GLM/pressure; leave the tensor ready for radar or IoT gauges |
| Scarce raudal/outage labels | Sectoral matrix cannot be calibrated at first | Start with transparent expert rules; recalibrate with moderated reports and utility data |
| Feed outage (GOES/EMA/OMBG) | Cycle gap or biased model | Explicit masks, fail-closed status, fallback to optical flow + NWP |
| Overfitting to one event | Poor generalisation | Event-level splits, physical constraints, conservative regularisation, negative results published |
| CAP certainty semantics | Aggregators misread urgency | Keep confidence mapping until a probability mapping is tested and versioned |
| Compute budget | Unrealistic model size | CPU/ONNX first; GPU only with a funded partner; latency budget per cycle |
| User confusion | Too many probabilities and sectors | One clear level and action first; probabilistic/sectoral detail expandable or via API |

---

## 8. Pending decisions

These are the decisions that must be answered before Phase 0 work starts. The
recommended default is listed first.

1. **Compute.** CPU-only (existing Contabo VPS + ONNX) is the default. A GPU is
   only justified with a funded research partner and a measured inference
   bottleneck. *Recommendation: CPU-only for Phase 1; revisit after the
   deterministic baseline.*
2. **First sectors.** Start with urban drainage/raudales and mobility, then power
   grid, then outdoor events. *Recommendation: raudales + mobility + power grid in
   the first iteration; outdoor events after the lightning calibration.*
3. **Geographic scope.** Validate Asunción and Gran Asunción microbasins before
   scaling. *Recommendation: Asunción/Central first; national display grid stays
   read-only.*
4. **CAP certainty.** Keep the current confidence-based mapping until the
   probability calibration exists. *Recommendation: no change now.*
5. **ML timing.** Do not train a PINN before the SAP Phase 3 archive condition
   and the ablation plan. *Recommendation: deterministic Phase 1, learned
   residual in Phase 3 only if the archive supports it.*

---

## 9. What was applied, and what was deliberately not

**Applied in this repository:**

- this verified roadmap;
- links from `README.md` and `docs/index.md`;
- the five pending decisions in `docs/OPEN_QUESTIONS.md`;
- planned rows and a review-log entry in `docs/CAPABILITY_MATURITY.md`;
- a pointer from `docs/PRODUCT_PLAN.md` so the two roadmaps do not diverge;
- **Phase 0 Step 1:** a versioned 10 km verification-cell catalogue with
  76 targets → 73 cells and six provisional subbasin anchors
  (`docs/VERIFICATION_CATALOG.md`, `make catalog`);
- **Phase 0 Step 2:** the verification dataset now attaches
  `verification_cell_id` to all 35 hindcast rows and assigns a chronological
  event-level `split` (20 train / 7 validation / 8 test) with explicit leakage
  checks (`docs/VERIFICATION_DATASET.md`);
- **Phase 0 Step 3:** a frozen, descriptive hindcast baseline
  (`docs/BASELINE_REPORT.md`, `make baseline`) with 35 rows / 33 events,
  POD 0 and FAR 1 at 0.50, explicitly not a skill claim;
- **Phase 1 Step 4:** a multisensor QC / `sensor_mask` artifact
  (`docs/NOWCAST_INPUTS.md`, `make nowcast-inputs`) with explicit freshness,
  degradation flags and derived steering/cooling/GLM/pressure features. It is
  not wired to alerts and does not change `shadow_mode`;
- **Phase 1 Step 5:** a deterministic advection nowcast prototype
  (`docs/DETERMINISTIC_NOWCAST.md`, `make deterministic-nowcast`) that blends
  steering and optical motion, advects C13/GLM fields and fails closed when the
  C13 mask or motion is unusable. A five-case C13 ablation
  (`docs/NOWCAST_ABLATION.md`, `make nowcast-ablation`) shows optical beats
  persistence on 4/5 cases, but it is descriptive and not a skill claim;
- **Phase 3 Step 11 (first version):** a conservative sectoral matrix
  (`docs/SECTORAL_IMPACTS.md`, `make sectoral`) for raudales, power, mobility
  and outdoor safety, explicitly uncalibrated with `vulnerability_layer: null`;
- **Phase 2 Step 7 (first version):** a 10-member motion-perturbation ensemble
  (`docs/SHORT_RANGE_ENSEMBLE.md`, `make short-range-ensemble`) with p10/p50/p90
  and cold-cloud exceedance. It is explicitly uncalibrated and reads no truth.
  A five-case verification (`docs/ENSEMBLE_VERIFICATION.md`,
  `make ensemble-verify`) shows raw CRPS 3.777 °C and a U-shaped rank
  histogram: the ensemble is underdispersive. A provisional k=3 spread
  inflation, chosen on two train cases and tested on three independent cases,
  gives test CRPS 3.835 (vs 4.078 raw) and flattens the rank histogram. It is
  **not** a calibration claim.

**Deliberately not applied:**

- no PINN, ConvGRU/U-Net, ensemble generator or BMA code;
- no change to `shadow_mode`, thresholds, CAP certainty or MCP tools;
- no new fields in `schemas/alert.schema.json` or `data_contract.yml` until the
  data exists and the contract tests are written;
- no new fetchers or dependencies;
- no change to the pre-freeze SAP or the verification protocol.

The reason is not lack of ambition. It is the repository's own rule: a capability
is not “implemented” because a diagram says so. It is implemented when the code
path exists, a test asserts it, and the shadow season measures it.

---

## 10. Sources

- WMO, *AI for Nowcasting Pilot Project (AINPP)*, including the Shenzhen
  kick-off and the WIPPS framework.
- CMA/WMO, MAZU multi-hazard early-warning platform, and WMO’s Early Warnings
  for All material.
- NOAA/NESDIS, GOES-19 ABI and GLM product documentation; ABI full-disk cadence
  and GLM 20-second LCFA.
- ECMWF Open Data, IFS 0.25°/0.1° and AIFS Single 0.25° documentation, including
  the AIFS field gaps and 6-hourly steps.
- Ára Alert repository: `docs/SAP.md`, `docs/VERIFICATION_PROTOCOL.md`,
  `docs/SHADOW_SEASON.md`, `docs/RAUDAL.md`, `docs/IBF.md`,
  `docs/NOWCAST_OPTICAL_FLOW.md`, `docs/ECMWF_OPEN_DATA.md`,
  `docs/EXTERNAL_ROADMAP_AUDIT_2026-12-12.md`.
- Cintineo et al. (2022), ProbSevere LightningCast; Schultz et al. (2009) and
  Gatlin & Goodman (2010), lightning jump; Erdmann (2025), GLM lightning jumps.
- Ravuri et al. (2021), DGMR; Zhang et al. (2023), NowcastNet; Imhoff et al.
  (2023), scale-dependent blending.
