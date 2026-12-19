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
| WRF-SMN 4 km precipitation artifact | Yes | Yes | No | One f006 lead, opt-in download; adds a bounded raudal bonus at the matching lead |
| Static raudal susceptibility (SRTM + WorldCover + OSM) | Yes | Yes | No | National 165×165 (Asunción + CDE, 70 built-up cells, six hotspot floor, legacy fallback) plus 250 m local grid for Asunción + Gran Asunción (180×152, 7 329 built-up cells, overlaid by server and client street kernel) |
| GOES-19 ABI C13 + GLM | Yes | Yes | No | C13 + GLM points + BTD/cooling; gridded FED/MFA/TOE are unavailable in LCFA; flash-rate change and OT proxies are research diagnostics, not alert triggers |
| Surface assimilation (+0h/+1h) + METAR | Yes | Yes | No | Station network is thin; OMBG single point of failure. Persisted 120 h EMA rain archive exposes `rain_24h_mm` and `api5_mm` for raudal |
| Multisensor QC / sensor mask (nowcast inputs) | Yes | Yes | No | `nowcast_inputs.json` exposes freshness, sensor_mask, data_quality and derived steering/cooling/GLM/pressure; not wired to alerts (`docs/NOWCAST_INPUTS.md`) |
| Read-only nowcast artifact API | Yes | Yes | No | `/api/nowcast/{inputs,deterministic,ensemble,sectoral,live-verification,station-verification,verification,shadow-status}`; 404 pending when absent; no alerts |
| Wake-low pressure detector (S2-corrected) | Yes | Yes | No | Needs a dense barometer/PWS network to be meaningful |
| Object detection / motion nowcast | Partial | Yes | No | Optical-flow motion exists; radar-dependent ML nowcast is not trainable without archive |
| Deterministic advection nowcast (C13/GLM) | Yes | Yes | No | Prototype advects observed fields with steering/optical motion and physical gates; fail-closed, no skill claim (`docs/DETERMINISTIC_NOWCAST.md`) |
| C13 advection ablation (MAE/FSS) | Yes | Yes | No | Five cases, 20–60 min; optical beats persistence on 4/5 and aggregate FSS 20 km 0.949 vs 0.908; descriptive only (`docs/NOWCAST_ABLATION.md`) |
| Short-range motion-perturbation ensemble | Yes | Yes | No | 10 members, p10/p50/p90 and cold-cloud exceedance; uncalibrated, no skill claim (`docs/SHORT_RANGE_ENSEMBLE.md`) |
| Ensemble verification (CRPS/Brier/rank) | Yes | Yes | No | 52 non-overlapping triples over 3 UTC days (production 2026-12-16); LOO spread selection raw CRPS 4.923 → 4.612, Brier 0.0409; still descriptive, no calibration claim (`docs/ENSEMBLE_VERIFICATION.md`) |
| Physics-informed / learned nowcast (PINN) | No | No | No | Planned after the SAP Phase 3 archive condition; deterministic physics nowcast comes first (`docs/NOWCAST_EVOLUTION_PLAN_2026-12-13.md`) |
| Multi-model probabilistic blend (1–18 h) | Partial | Partial | No | GEFS member fractions exist; ECMWF Open Data station validation now `ok` (31 pairs, one cycle) and GEFS-summary/GFS W1 hindcasts are frozen negative baselines; not an operational blend; no BMA/calibration yet |
| Sectoral impact matrix (MAZU-style) | Yes | Yes | No | Alert JSON/CAP and target-cell artifact both apply static OSM exposure proxies; uncalibrated (`docs/SECTORAL_IMPACTS.md`) |
| Stable 10 km verification-cell / subbasin catalogue | Yes | Yes | No | 101 targets produce 97 cells (including 20 regional airports); 14 raudal entries are anchor points, not hydrological polygons (`docs/VERIFICATION_CATALOG.md`) |
| Hindcast descriptive baseline | Yes | Yes | No | 35 rows / 33 events; all rows carry a catalog cell and event-level split; POD 0, FAR 1 at 0.50; explicitly not a skill claim (`docs/BASELINE_REPORT.md`) |
| Probabilistic/sectoral MCP tools | Yes | Yes | n/a | `get_nowcast_quality`, `get_probabilistic_nowcast`, `get_live_station_verification`, `get_sectoral_impact`, `get_system_verification_metrics`; read-only proxies |
| Two-layer hazard/action model | Yes | Yes | No | `docs/HAZARD_ACTION_LAYERS.md` |
| Impact-based matrix (wind/rain/raudal) | Yes | Yes | No | Expert-defined, explicitly uncalibrated (`docs/IBF.md`); raudal uses GFS soil moisture + static urban weight and 3-hourly GEFS rain (`docs/RAUDAL.md`) |
| CAP 1.2 feed (JSON+RSS+CAP) | Yes | Yes (XSD) | No | `<status>Test</status>`; action/impact as `ARA:*` parameters; optional probability certainty behind `ARA_CAP_PROBABILITY_CERTAINTY` |
| PWA (Svelte 5 + MapLibre) | Yes | Manual QA | No | Public site live in shadow mode |
| Web Push (VAPID, RFC 8291/8292) | Yes | Partial | No | Shadow-only; delivery measured per batch |
| Telegram bot/channel | Yes | Yes | No | Shadow chat only |
| Email digest (double opt-in + Resend-compatible API) | Yes | Yes | No | Implemented; requires `ARA_EMAIL_API_KEY`, shadow-mode delivery to test address only |
| SMS / WhatsApp | No | No | No | Planned; SMS requires a sponsor, cell broadcast is policy |
| Citizen reports (`POST/GET /api/reports`) | Yes | Yes | No | HTTP integration tests cover dedup, honeypot, short-note rejection, per-IP rate limit and raudal water-depth/impassable fields |
| Report moderation (`pending/accepted/rejected`) | Yes | Yes | No | HTTP integration test covers 401/400/404, reject, public hiding and admin filter |
| Verification POD/FAR/CSI/Brier | Yes (R) | Yes | No | Shadow season not yet complete |
| Live station truth connector (ASOS) | Yes | Yes | No | Auto-matched gust truth; first cycle is a no-event day, no skill claim (`docs/LIVE_STATION_VERIFICATION.md`) |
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
| 2026-12-13 | Phase 0 catalog and descriptive baseline implemented and unit-tested; baseline is not a skill claim |
| 2026-12-13 | Phase 1 multisensor QC / sensor_mask artifact implemented and unit-tested; not wired to alerts |
| 2026-12-13 | Deterministic advection nowcast prototype implemented and unit-tested; fail-closed, no skill claim |
| 2026-12-13 | C13 advection ablation harness implemented; five-case descriptive result, no skill claim |
| 2026-12-13 | Short-range motion-perturbation ensemble implemented and unit-tested; uncalibrated, no skill claim |
| 2026-12-13 | Ensemble verification implemented; five-case underdispersion, k=3 train/test correction, no calibration claim |
| 2026-12-13 | Read-only nowcast artifact API added; no alert-engine or contract-breaking change |
| 2026-12-13 | Shadow recorder is live-only by default; demo snapshots require ARA_ARCHIVE_DEMO=1 |
| 2026-12-13 | Conservative sectoral matrix and static OSM exposure layers added; uncalibrated |
| 2026-12-13 | Optional CAP probability-certainty mapping added behind an env flag; default unchanged |
| 2026-12-13 | `sectoral_impacts` in alert JSON/CAP now uses the static layers with a hazard-only fallback |
| 2026-12-13 | First live snapshot cycle verified against public ASOS station truth; 30 station-hours, no gust event, no skill claim |
| 2026-12-13 | Shadow audit now uses the snapshot issue time (filename), not the NWP cycle; adds non-live fraction |
| 2026-12-13 | PWA: sectoral cards in alerts, ASOS/ensemble/shadow sections in the science panel, `/api/nowcast/shadow-status` |
| 2026-12-13 | PWA: GEFS vs motion-ensemble labels, unified demo/pending notes, composite follows the active domain (South America) |
| 2026-12-13 | PWA: wind speed (km/h) vs P(≥70 km/h) toggle; storm-vector help card |
| 2026-12-13 | PWA: rain probability vs mm/h, storm probability vs CAPE, raudal risk vs street depth |
| 2026-12-14 | P0/P1: public `rain` = P(≥15 mm/h), separate `rain_any` (≥1) and `rain_torrential` (≥30); alerts require two independent triggers and sample the real department polygon (CAP polygon from boundary); shadow mode withholds public alert/CAP/RSS items; pre-registration wording corrected; compact meta/binary-frame/point endpoints + edge cache + lazy raudal layer; PWA citizen card, default Paraguay view, accessible labels and 3G modal crash fixed |
| 2026-12-15 | P0 fixes: optical flow scheduled and monitored; valid-time anchoring in nowcast; GOES evidence restricted to analysis lead; alert contract exports `hazard_index`/`probability_calibrated`, sources/triggers provenance and distinct hazard channels; GLM mass gate uses forward-splatted retained mass; temporal ASOS/METAR verification accumulates one snapshot per cycle; no capability promoted to shadow-verified |
| 2026-12-15 | P1 fixes: optical quality gate, lead-scaled ensemble perturbations, GEFS ≥90/≥110 km/h fraction fields, provisional 5 % area-support gate, consensus station assimilation; P2 readiness gates added and remain blocked |
| 2026-12-15 | Data coverage: METAR/SPECI ingest and temporal station verification expanded from 5 to 20 airports (12 PY + 5 AR + 3 BR); observatory coverage remains sparse and OMBG upstream is unavailable |
| 2026-12-15 | Science/gates/engineering: W1 station threshold aligned to 90 km/h and 5-season 20-station catalogue added (31 events/120 controls); W1 GFS gust hindcast frozen (POD 0 at 90 km/h, negative deterministic baseline); ensemble verification uses non-overlapping triples and leave-one-case-out spread selection; P2 gates evaluate real artifact evidence (SAP freeze, both outcome classes, NWP/ECMWF validation, cost-loss file); pressure history persisted across restarts; duplicate cron ingest removed; Python CI added; `/api/nowcast/p2-readiness` exposed |
| 2026-12-16 | Production ensemble verification refreshed to 52 non-overlapping triples over 3 UTC days (raw CRPS 4.923 → calibrated 4.612, descriptive); pressure history survives restarts with 41 active stations and wake-low detector executing (`not_detected`); verification catalog expanded to 20 airports (93 targets → 90 cells) |
| 2026-12-16 | Multi-model W1 evaluation: GEFS 0.25° mean/spread Gaussian-summary hindcast over 5 seasons (negative at 90 km/h, Brier 0.2053/BSS −0.2583); ECMWF Open Data station validation over 20 airports/31 pairs/one cycle (`status=ok`); satellite C13 remains descriptive over 3 days. Artifacts frozen under `auditoria/fase0_linea_base/2026-12-16_multimodel_eval/` |
| 2026-12-16 | Exploratory calibrated GFS env + GEFS summary logistic blend: chronological test n=31/5 positives, Brier 0.1259, BSS vs train prevalence 0.0902, AUC 0.8077, harness BSS 95% CI −0.440 to 0.150, 0 alerts at 0.5; status `exploratory_descriptive_not_p2_ready`, frozen under `auditoria/fase0_linea_base/2026-12-16_w1_blend/` |
| 2026-12-16 | Actual 31-member GEFS 0.5° member-fraction hindcast over 151 rows (All 151 station-cell probabilities 0; POD 0, Brier 0.2053, BSS −0.2583); member-feature blend Brier 0.1260/BSS 0.0893/AUC 0.8154; ECMWF multi-cycle validation pooled 8 cycles / 148 matches (`status=ok`, descriptive); frozen under `auditoria/fase0_linea_base/2026-12-16_gefs_members_multicycle/` |
| 2026-12-16 | Operations: removed stale duplicate ingest cron documentation; added daily ECMWF validation refresh cron (`ecmwf_validation_tick.sh` → `refresh_ecmwf_validation.sh`) and verified it refreshes the 8-cycle/148-match report and `p2_readiness.json` in 44 s; attempt to extend W1 catalogue to 2020–21 was rejected because NOAA AWS GFS archive has no 2020–21 data (404) while GEFS does |
| 2026-12-16 | Satellite coupling: fetched GOES-16/19 GLM-L2-LCFA for all 151 W1 events at forecast-cycle issue time (±20 s; event-time concurrent variant rejected as leakage); cycle-issue GLM flash count added to blend, test Brier 0.1062/BSS 0.2320/AUC 0.7923 with 2 hits/3 misses/0 false alarms at 0.5, BSS CI includes zero; exploratory only, frozen under `auditoria/fase0_linea_base/2026-12-16_w1_blend_glm/` |
| 2026-12-17 | Web performance: timeline scrub coalescing/prefetch, typed binary frames, LUT raster cache, lazy C13 satellite image, reduced raster re-renders; public assistant widget with server-side FAQ + active point/hour summary, OpenCode Go `deepseek-v4.1-flash` (non-thinking), 30-day 0600 session history, per-IP/daily rate limits and deterministic FAQ fallback |
| 2026-12-19 | Assistant persistence moved from JSON to private SQLite WAL (`db/assistant_schema.sql`): sessions, messages, usage events, guardrail audit and feedback, with one-time legacy JSON import and 30-day pruning; deterministic input/output guardrails block prompt injection, prompt extraction and official-authority/alert misuse before/after the provider call; `/api/assistant/feedback` added |
| 2026-12-19 | Assistant plain-language layer (`easy_read`) with traffic-light `semaforo`, `No te preocupes / Prestá atención / Preparate / Resguardate` actions, per-topic everyday sentences, future trend and caveat; Guaraní pilot locale (`gn`), `detail` simple/technical toggle, browser read-aloud and in-widget feedback (`¿Se entendió?` + bounded reasons) |
| 2026-12-19 | Mobile UI: station/river hover tooltips, removed live-storm pill, refresh button in top bar, hidden touch hover readout, decision card region/method explanation, satellite opens on latest frame with opt-in play; Raudal: bundled static susceptibility grid in OCI (`ARA_RAUDAL_SUSCEPTIBILITY`), observed-station assimilation uses static Asunción/Gran Asunción susceptibility, regression test replays 2026-12-18/19 Luque/San Lorenzo burst across 14 metro points |
| 2026-12-19 | Raudal phase 2–4: 90-min observed-burst persistence in live assimilation (`RainHistory::recent_burst`, 1.0→0.5 decay, not inflating storm/rain fields), client ghost trail with localStorage, observed/forecast source + valid time in hover/point card, Raudal mini panel (update time, source, latest reports, nearest SEN points, metro quick chips, clearer action legend), Gran Asunción priority-corridor proxy layer (4 400 OSM corridors, 14 municipalities) |
| 2026-12-19 | Raudal phase 5: 250 m Asunción/Gran Asunción susceptibility overlay (SRTM slope/elevation + WorldCover built-up + OSM waterway distance, 180×152, 7 329 built-up cells, bundled as `ARA_RAUDAL_SUSCEPTIBILITY_LOCAL`); street kernel applies bounded `0.70 + 0.30 × susceptibility` factor; gated Platt-logistic/isotonic calibration harness (`fit_raudal_calibration.R`, LOEO Brier/log-loss/AUC) writes explicit `insufficient_event_truth` with no coefficients/thresholds until verified R2 gates pass; `/calibracion/` shows model status |
| 2026-12-19 | Raudal phase 6 + UI cleanup: local hydrology grid (HAND/TWI/D8 flow accumulation from breached 30 m SRTM via WhiteboxTools, 180×152; Gran Asunción corridors now sample HAND/TWI/upstream area with bounded contributing-area factor); removed two sheet notes ("Por qué" and radar-outage fallback), fixed meteogram label overlap and bar width, replaced action-row emojis with SVG icons (star/camera/flood/check/bell/official WhatsApp logo) |
| 2026-12-19 | Raudal public-data phase: added `fetch_dmh_rain_history.py` (public DMH daily precipitation `data.php?fecha=` + station metadata; 98 stations; 31/31 catalog events matched across 29/29 dates, median 34.3 mm/day, max 152.5 mm) as explicitly exploratory rainfall context; prepared Spanish Ley 5282 request note for DMH/SEN/municipalities covering 10-min precipitation and historical radar archive; `/calibracion/` shows public daily rain context and remains `calibration_ready=false` |
