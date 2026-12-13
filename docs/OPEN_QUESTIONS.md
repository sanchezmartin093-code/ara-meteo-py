# Open questions and decision log

This file records what is decided and what is still open. It is the working agenda for
the next design round. No question here requires code.

## 1. Decided (from the user, 2026-12-09)

| Topic | Decision | Consequence |
|---|---|---|
| Role | Independent researcher | No official authority; needs fiscal sponsor for a public service |
| Funding | None | Free data, free tiers, no SMS at scale, no radar purchase |
| Partner | None | No CAP archive, no EMAs history, no SINARAME archive |
| Scope | National | National read-only map; alerting pilot-first |
| Product | Public service | Legal cover and "experimental" label required |
| Baseline | No DMH CAP archive | Reconstruct from press + start recording now |
| FAR | Use international standard | No single standard; target FAR ≤ 0.30–0.35, POD ≥ 0.70, publish curve |
| Stack | AI-assisted, fast, not Python-heavy | Python + Polars control plane; Rust only if needed |
| "Polar" | Ambiguous | Clarified: Polars / polar satellites / polarimetric radar |
| Liability model | Informational-only (*as-is*, no binding instructions) | Non-binding informational output only, `NO OFICIAL DMH-DINAC` label, link to official DMH-DINAC/SEN warnings, terms & disclaimer at `/privacidad/#descargos` |

## 2. Questions that change the design

### A. Product and legal
1. **Who is the fiscal sponsor?** A university, an NGO, a municipality or a foundation.
   Without one, the service cannot receive grants or sign data agreements.
   *Default: none → "experimental dashboard", no public alerts.*
2. **[RESOLVED 2026-12-13] What is the liability model?**
   Adopted: **informational-only (*as-is*), no binding safety/evacuation/closure instructions**,
   mandatory `NO OFICIAL DMH-DINAC` labelling across UI/API/MCP, and explicit terms of use and
   liability disclaimer in `web/public/privacidad/index.html#descargos` (with non-imperative wording in `AlertsModal.svelte`). Insurance deferred until a fiscal sponsor exists for active public alerting.
3. **Will the service be labelled "experimental" for 1–2 years?**
   *Default: yes.*
4. **Do you want to integrate with DMH CAP or stay separate?**
   *Default: separate read-only, link to official CAP.*

### B. Users and actions
5. **What action must the alert enable?** Shelter, school closure, moving vehicles,
   draining, power-grid switching. The action defines the required lead time.
   *Default: "get to a safe place" (15–30 min).*
6. **What is the cost of a false alarm vs a miss for that action?**
   *Default: cost-loss ratio 1:10 (favour POD).*
7. **Which channels matter?** Web, email, Telegram, PWA push, SMS, radio.
   *Default: web + email + Telegram; SMS only with sponsor.*
8. **Spanish and Guaraní?** Who validates the Guaraní text?
   *Default: Spanish first; Guaraní with a native reviewer.*

### C. Science
9. **Primary metric:** useful lead time at fixed FAR, or cost-loss value?
   *Default: lead time at FAR ≤ 0.30 and POD ≥ 0.70.*
10. **Event definition:** station gust ≥ 90 km/h, damage report, or both?
    *Default: both, with station truth preferred.*
11. **Stratification:** organised MCS / wake low / isolated cells / synoptic.
    *Default: all four; report separately.*
12. **Baseline reconstruction:** press reports + METAR + EMAs + CAP snapshots.
    *Default: documented as "weak baseline"; no overclaiming.*
13. **Will you publish negative results?**
    *Default: yes; otherwise the service loses credibility.*

### D. Data
14. **Do you have access to any CORS/GNSS network?** (IGM, SIRGAS, university)
    *Default: no → skip GNSS-PWV in phase 1.*
15. **Can you get a research agreement with a mobile operator for CML?**
    *Default: no → skip CML; rely on barometers + GOES.*
16. **Can you host 5 barometers?** (roof, school, university, municipality)
    *Default: no → buy none; use existing stations only.*
17. **Can you request DMH data under Ley 5282/2014?**
    *Default: yes, send a formal request; no cost.*
18. **Do you have a contact at SINARAME/SMN for radar access?**
    *Default: no → use public images only, no archive.*

### E. Operations
19. **Who is on call at 2 a.m.?**
    *Default: nobody → no public alerts; fail silent.*
20. **What is the monthly budget for hosting and monitoring?**
    *Default: USD 0–10 → Cloudflare free + one small VPS.*
21. **What happens when a data source fails?**
    *Default: mark degraded, do not alert, publish status.*

### F. Technology
22. **Do you have a GPU?**
    *Default: no → CPU ONNX, small models.*
23. **Do you accept a Python + Polars stack, or insist on Rust?**
    *Default: Python + Polars; Rust only for the ingest hot path.*
24. **Do you want a mobile app or a PWA?**
    *Default: PWA (no app-store cost).*
25. **Do you want to open-source the model and the verification?**
    *Default: yes (MIT/CC BY), except personal data.*

### G. Evolution roadmap (2026-12-13)

These questions come from `docs/NOWCAST_EVOLUTION_PLAN_2026-12-13.md`. None of
them changes the frozen SAP or `shadow_mode`.

26. **Compute for the physics-informed phase:** CPU-only or GPU?
    *Default: CPU/ONNX on the existing VPS; GPU only with a funded research
    partner and a measured bottleneck.*
27. **Which sectors first:** raudales/mobility, power grid, or all four?
    *Default: raudales + mobility + power grid first; outdoor events after the
    lightning calibration.*
28. **Geographic scope of the subbasin grid:** Asunción/Gran Asunción or national?
    *Default: Asunción and Gran Asunción microbasins first; national display grid
    remains read-only.*
29. **CAP `<certainty>`:** keep the confidence mapping or move to probability
    ranges?
    *Default: keep confidence-based; an optional probability mapping exists behind
    `ARA_CAP_PROBABILITY_CERTAINTY` but stays off until calibration.*
30. **When to train the PINN/learned residual:** now or after the archive?
    *Default: after the SAP Phase 3 archive condition (two full seasons of radar
    and pressure, or a formal amendment) and the ablation plan; deterministic
    physics first.*

## 3. What I need first (priority order)

1. Fiscal sponsor or explicit "experimental, no alerts" decision.
2. Primary metric and acceptable FAR.
3. Five barometer hosts (or a decision to skip them).
4. DMH data request (Ley 5282) for CAP + EMAs history.
5. Confirmation of "Polar" meaning (Polars vs satellites vs radar).

## 4. Decision log

| Date | Question | Decision | By |
|---|---|---|---|
| 2026-12-09 | Role/funding/scope | independent, no funding, national, public service | user |
| 2026-12-09 | Stack | AI-assisted, fast, not Python-heavy | user |
| 2026-12-09 | Baseline | no CAP archive | user |
| 2026-12-11 | Runtime & Infra | Rust (+ minimal C++ FFI: `netcdf` Phase 1) + SQLite WAL + `rstar` + WASM on existing Contabo VPS (`systemd`, built in CI/Nix) + Cloudflare Pages/R2 (USD 0 marginal); R/Quarto kept for scientific exploration | user |
| 2026-12-13 | Evolution roadmap | Adopted as Phase 0–4 roadmap; learned/probabilistic/sectoral components deferred to Phase 2–4; deterministic physics before PINN | agent (pending user) |
| 2026-12-13 | Evolution compute | open (default CPU/ONNX) | — |
| 2026-12-13 | First sectors | open (default raudales + mobility + power grid) | — |
| 2026-12-13 | Subbasin scope | open (default Asunción/Gran Asunción first) | — |
| 2026-12-13 | CAP certainty | open (default keep confidence mapping) | — |
| 2026-12-13 | Phase 0 catalog | Built 73 verification cells + 6 provisional anchors from existing sources; anchors are not polygons | agent |
| 2026-12-13 | Phase 0 dataset | Added verification_cell_id and chronological event split (20 train / 7 validation / 8 test) with leakage checks | agent |
| 2026-12-13 | Phase 0 baseline | Frozen hindcast baseline (35 rows/33 events, POD 0/FAR 1); explicitly not a skill claim | agent |
| 2026-12-13 | Phase 1 inputs | Multisensor QC / sensor_mask artifact; GOES/GLM/NWP/surface freshness explicit, not wired to alerts | agent |
| 2026-12-13 | Phase 1 nowcast | Deterministic C13/GLM advection with steering/optical motion and physical gates; fail-closed, no skill claim | agent |
| 2026-12-13 | Phase 1 ablation | Five-case C13 ablation: optical MAE 4.30 vs persistence 4.85 °C, FSS20 0.949 vs 0.908; descriptive only | agent |
| 2026-12-13 | Phase 2 ensemble | 10-member motion-perturbation ensemble with p10/p50/p90 and cold-cloud exceedance; uncalibrated | agent |
| 2026-12-13 | Ensemble verification | Five-case raw CRPS 3.777 °C, U-shaped rank histogram; underdispersive, no calibration claim | agent |
| 2026-12-13 | Ensemble correction | Provisional k=3: train CRPS 2.987, test CRPS 3.835 (raw 4.078); k=4 rejected on one 60-min test case | agent |
| 2026-12-13 | Nowcast API | Read-only `/api/nowcast/*` endpoints with 404 pending; no alert/CAP change | agent |
| 2026-12-13 | Shadow recorder | Live-only by default; waits 15 min for NWP; `ARA_ARCHIVE_DEMO=1` for diagnostics | agent |
| 2026-12-13 | Sectoral layers | OSM static power/road/outdoor proxies added; still uncalibrated | agent |
| 2026-12-13 | CAP certainty | Optional probability mapping behind `ARA_CAP_PROBABILITY_CERTAINTY`; default confidence mapping | agent |
| 2026-12-13 | Alert sector block | `sectoral_impacts` in alert JSON/CAP uses static layers; hazard-only fallback if absent | agent |
| 2026-12-13 | Live station truth | ASOS connector implemented; first live cycle 30 station-hours, 0 gust events, max 55.6 km/h; descriptive only | agent |
| 2026-12-13 | Shadow audit clock | Fixed: uses filename issue time, not NWP cycle; real coverage 12.1%, non-live 0.93 | agent |
| 2026-12-13 | UI P2-P4 | Sectoral alert cards; ASOS/ensemble/shadow sections; shadow-status endpoint | agent |
| 2026-12-13 | UI P5-P6 | GEFS/motion-ensemble naming; unified demo/pending notes; South America composite | agent |
| — | Fiscal sponsor | open | — |
| — | Primary metric | open | — |
| — | Barometer hosts | open | — |
