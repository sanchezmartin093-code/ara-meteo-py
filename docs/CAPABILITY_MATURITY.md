# Capability maturity — single source of truth

**Status:** authoritative for implementation claims. **Date:** 2026-12-13.
**Supersedes:** the status line in `ARCHITECTURE_V1.md` and any capability wording in
the README that is not reflected here.

## 1. Why this file exists

The project accumulated three different descriptions of its own state: a design note
that said "nothing built", a README that described live capabilities, and a config
that mixed "live", "implemented_shadow" and "planned". That drift is a credibility
risk with meteorologists, civil protection and reviewers. From now on, **this table is
the only place where maturity is asserted**.

## 2. Definitions

| Column | Meaning |
|---|---|
| **Implemented** | The code path exists and is wired into the running product. |
| **Unit-tested** | An automated test asserts the behaviour (Rust `cargo test`, R/Python test suite). |
| **Shadow-verified** | Measured against observations for at least one convective season and reported with the pre-registered protocol. |
| **Planned** | No production code path, or explicitly disabled. |

A capability is not "operational" until it is shadow-verified **and** the governance
gate in `docs/PLAN_REVIEW.md` is passed. "Implemented" never means "validated".

## 3. Matrix

| Capability | Implemented | Unit-tested | Shadow-verified | Notes |
|---|---|---|---|---|
| Hazard grids (national + 165×165 Paraguay, Rayon) | Yes | Yes | No | Display/interpolation grid, not 10 km physical resolution |
| NOAA GFS 0.25° physical ingest | Yes | Yes | No | Latency measured per cycle; not yet published as an SLO |
| GEFS 31-member ensemble fractions | Yes | Partial | No | P(≥1), P(≥15) and P(≥30 mm/h); member fractions are honest but uncalibrated |
| WRF-SMN 4 km precipitation artifact | Yes | Yes | No | One f003 lead, opt-in download; adds a bounded raudal bonus at the matching lead |
| Static raudal susceptibility (SRTM + WorldCover + OSM) | Yes | Yes | No | Asunción + Ciudad del Este; 70 built-up cells, water proximity, six hotspot floor, legacy fallback outside |
| GOES-19 ABI C13 + GLM | Yes | Yes | No | C13 + GLM points + BTD/cooling; gridded FED/MFA/TOE are unavailable in LCFA; flash-rate change and OT proxies are research diagnostics, not alert triggers |
| Surface assimilation (+0h/+1h) + METAR | Yes | Yes | No | Station network is thin; OMBG single point of failure. Persisted 72 h EMA rain archive exposes `rain_24h_mm` for raudal |
| Wake-low pressure detector (S2-corrected) | Yes | Yes | No | Needs a dense barometer/PWS network to be meaningful |
| Object detection / motion nowcast | Partial | Yes | No | Optical-flow motion exists; radar-dependent ML nowcast is not trainable without archive |
| Physics-informed / learned nowcast (PINN) | No | No | No | Planned after the SAP Phase 3 archive condition; deterministic physics nowcast comes first (`docs/NOWCAST_EVOLUTION_PLAN_2026-12-13.md`) |
| Multi-model probabilistic blend (1–18 h) | Partial | Partial | No | GEFS member fractions exist; IFS/AIFS/ICON are probes, not an operational blend; BMA/calibration planned |
| Sectoral impact matrix (MAZU-style) | Partial | Partial | No | IBF wind/rain/raudal matrix is implemented; drainage, power-grid, mobility and outdoor-event layers are planned |
| Stable 10 km verification-cell / subbasin catalogue | No | No | No | Planned Phase 0 deliverable; no `polygon_id`/`subbasin_id` exists yet |
| Probabilistic/sectoral MCP tools | No | No | n/a | Planned Phase 4; the current MCP server proxies the existing REST surface only |
| Two-layer hazard/action model | Yes | Yes | No | `docs/HAZARD_ACTION_LAYERS.md` |
| Impact-based matrix (wind/rain/raudal) | Yes | Yes | No | Expert-defined, explicitly uncalibrated (`docs/IBF.md`); raudal uses GFS soil moisture + static urban weight and 3-hourly GEFS rain (`docs/RAUDAL.md`) |
| CAP 1.2 feed (JSON+RSS+CAP) | Yes | Yes (XSD) | No | `<status>Test</status>`; action/impact as `ARA:*` parameters |
| PWA (Svelte 5 + MapLibre) | Yes | Manual QA | No | Public site live in shadow mode |
| Web Push (VAPID, RFC 8291/8292) | Yes | Partial | No | Shadow-only; delivery measured per batch |
| Telegram bot/channel | Yes | Yes | No | Shadow chat only |
| Email / SMS / WhatsApp | No | No | No | Planned; SMS requires a sponsor, cell broadcast is policy |
| Citizen reports (`POST/GET /api/reports`) | Yes | Yes | No | HTTP integration tests cover dedup, honeypot, short-note rejection, per-IP rate limit and raudal water-depth/impassable fields |
| Report moderation (`pending/accepted/rejected`) | Yes | Yes | No | HTTP integration test covers 401/400/404, reject, public hiding and admin filter |
| Verification POD/FAR/CSI/Brier | Yes (R) | Yes | No | Shadow season not yet complete |
| FSS / CRPS / reliability decomposition | Yes (R) | Yes | No | `verify_forecasts.R` selftest covers FSS/CRPS/reliability; shadow season pending |
| Zero-budget hindcast (catalog, free archives, verification wiring) | Yes | Yes | No | Catalog + GOES/METAR/GFS fetch + GRIB decode to snapshots + verification; one-event descriptive result, multi-season curation pending |
| MCP / A2A / OpenAPI 3.1 / llms.txt | Yes | Yes | n/a | Live discovery surface; agent consumers are early |
| Immutable archive + SHA-256 manifest | Yes | Yes | n/a | `auditoria/` and case freeze |
| 24/7 operations + published SLO | No | No | No | Best effort; single VPS |
| DMH-DINAC MOU / institutional host | No | n/a | No | Required before any public-alert claim |
| Guaraní public copy + accessibility | Partial | Partial | No | `GUARANI_REVIEW.md`; external native review pending |

## 4. What this means for public claims

- We can say: "implemented", "unit-tested", "open", "shadow mode", "experimental".
- We cannot say: "validated", "operational", "calibrated", "official", or "10 km
  resolution" without the qualifier that it is a display grid.
- Any README or website sentence that implies otherwise must be corrected against this
  table.

## 5. Definition of done for the shadow season

A capability moves to **Shadow-verified** only when:

1. one full convective season (Oct–Mar) has been archived;
2. the pre-registered metrics are computed with the frozen SAP;
3. the verification report is published with data, code and hashes;
4. the result passes the decision rule (useful lead time at a fixed FAR);
5. the governance gate in `docs/PLAN_REVIEW.md` is signed off.

## 6. Review log

| Date | Change |
|---|---|
| 2026-12-12 | First version; fixes the ARCHITECTURE_V1 / README drift |
| 2026-12-13 | Added planned rows for the physics-informed, probabilistic and sectoral evolution; no capability promoted |
