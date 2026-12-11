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

## 2. Questions that change the design

### A. Product and legal
1. **Who is the fiscal sponsor?** A university, an NGO, a municipality or a foundation.
   Without one, the service cannot receive grants or sign data agreements.
   *Default: none → "experimental dashboard", no public alerts.*
2. **What is the liability model?** Disclaimer + terms of service + insurance?
   *Default: informational only, no actionable instructions.*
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
| — | Fiscal sponsor | open | — |
| — | Primary metric | open | — |
| — | Barometer hosts | open | — |
