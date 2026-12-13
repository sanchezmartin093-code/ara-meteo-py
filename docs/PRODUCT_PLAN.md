# Product plan — Ára Alert

**Product:** `www.ara-alert.com` · **Repository:** `ara-meteo-py` · **Status:** Phase 0.

Ára Alert is a public, map-first nowcasting service for severe wind and torrential rain
in Paraguay, with validation initially focused on Asunción and Central. It shows the current level, the expected window, the physical
evidence behind the call, and sends alerts by push, email and SMS.

It is **decision support**, not an official warning service. The DMH/DINAC remains the
authority.

## 1. Users

| User | Need | Channel |
|---|---|---|
| Households in Asunción/Central | "Do I need to secure the roof now?" | PWA push, SMS |
| Schools, hospitals, shopping centres | lead time for closures | email, dashboard |
| Municipalities / SEN / ANDE | polygon + timing | API, email |
| Journalists | verifiable, sourced call | web |
| DMH forecasters | second opinion / nowcast | internal dashboard |

## 2. Scope

- **Geography:** all 18 departments (national grid, ~7 km); validation initially focused on Asunción and Central.
- **Hazards:** severe wind (wake low, downburst, squall line) and torrential rain.
- **Horizon:** 0–18 h, with emphasis on 0–60 min.
- **Languages:** Spanish and Guaraní (public), English (technical).

## 3. Architecture

```mermaid
flowchart LR
  subgraph Ingest
    G19[GOES-19 ABI/GLM]
    NWP[IFS / AIFS / ICON / GEFS / WRF-SMN]
    RAD[SINARAME + DMH radar]
    SURF[DMH EMAs / METAR / SMN / INMET]
    BARO[Ára barometer network]
  end
  Ingest --> NORM[Normalise + quality gate]
  NORM --> FEAT[Feature store]
  FEAT --> RULES[Rule engine v0]
  RULES --> DEC{Decision}
  DEC -->|shadow| LOG[(Audit log)]
  DEC -->|public| MSG[Message composer es/gn]
  MSG --> CAP[CAP XML]
  MSG --> PUSH[PWA push]
  MSG --> MAIL[Email]
  MSG --> SMS[SMS]
  DEC --> WEB[Web map / status]
  LOG --> VER[Verification]
```

## 4. Latency budget

| Step | Realistic |
|---|---|
| GOES scan → S3 object | 1–5 min |
| GOES L2 product → ingest | +1–3 min |
| Surface station → ingest | 1–10 min |
| Feature + rule engine | < 30 s |
| Message composition + queue | < 30 s |
| Push / email delivery | < 1 min |
| SMS delivery | 1–5 min (carrier dependent) |
| **Total, satellite-driven** | **≈ 5–15 min** |
| **Total, pressure-network** | **≈ 2–5 min** |

This is why the "15–35 min" claim must be restated: with GOES full-disk every 10 min and
no mesoscale sector, the satellite-only floor is ~10–15 min after the feature is visible.
Only a 1-min barometer network (or radar) can reliably deliver 20–30 min.

## 5. Alert logic

- Levels: `informativo` (internal), `amarillo` (watch), `naranja` (warning), `rojo` (severe).
- Two independent triggers required for `naranja`/`rojo`.
- Hysteresis: 20 min; no downgrade without an explicit all-clear.
- Rate limit: 4 messages/day/subscriber; critical SMS only for `rojo`.
- Every alert carries: level, hazard, window, P50/P90, action, triggers, sources, confidence.
- Expired alerts are closed, never deleted.

## 6. Channels

| Channel | Role | Cost | Notes |
|---|---|---|---|
| Web | canonical status, map, methodology | low | static + API |
| PWA push | mass, free, fast | low | requires install |
| Email | institutions, journalists | low | good for detail |
| SMS | critical, no-smartphone users | high | opt-in, sender ID registration |
| WhatsApp | later | per conversation | business API |

SMS is the only channel that reaches feature phones, but it is the most expensive and the
most regulated. It should be reserved for `rojo` in phase 3.

## 7. UX

- **Home:** map with alert polygon, level banner, next 60 min, "what to do".
- **Alert detail:** timeline, evidence (pressure, satellite, radar), confidence.
- **Subscribe:** location (map pin or department), channels, language, quiet hours.
- **Methodology:** how the model works, its limits, verification reports.
- **Status:** data freshness, last update, incidents, kill switch state.
- **Accessibility:** WCAG AA, colour-blind-safe palette (Okabe–Ito), large text,
  screen-reader labels, low-bandwidth mode.

## 8. Stack (proposed)

- **Ingest/API:** Python 3.12+, FastAPI, APScheduler/cron, `xarray`, `rioxarray`.
- **Storage:** PostgreSQL (+ PostGIS) for alerts/observations; object storage for frames.
- **Queue:** Redis or a managed queue for dispatch and retries.
- **Frontend:** MapLibre GL JS + a light framework (SvelteKit or Next.js), PWA.
- **Hosting:** Cloudflare (DNS/CDN/WAF) + a small API host in `us-east-1` (GOES egress).
- **Alerts:** CAP 1.2 XML + provider APIs (email, SMS).
- **Secrets:** environment variables, never in Git; rotate quarterly.
- **Observability:** uptime checks, freshness alarms, delivery receipts, audit log.

## 9. Operations

- 24/7 coverage is the hard constraint. A single researcher cannot sustain it.
- Minimum: two on-call people, a runbook, a kill switch, and a degraded mode that
  **fails silent** (no alert rather than a wrong alert).
- Monthly incident review; post-event review within 48 h.
- Institutional hosting (university or DMH) is strongly preferred.

## 10. Costs (order of magnitude)

| Item | Monthly |
|---|---|
| Domain + DNS | ~USD 1 |
| Hosting/API | USD 10–30 |
| Database | USD 0–25 |
| Object storage/egress | USD 0–20 |
| Email | USD 0–20 |
| Monitoring | USD 0–20 |
| SMS (critical only) | USD 50–300 in season |
| **Total MVP** | **≈ USD 60–400** |

Plus people time. The "zero cost" framing is not realistic for an operational service.

## 11. KPIs

- POD ≥ 0.6 and FAR ≤ 0.4 for W1 at 0–60 min (shadow).
- Median latency data → delivery < 2 min.
- Delivery success > 98% (push/email), > 95% (SMS).
- Opt-out rate < 2% per season.
- Zero alerts without two triggers.
- 100% of alerts with a public post-event note.

## 12. Roadmap

| Phase | Duration | Deliverable | Gate |
|---|---|---|---|
| 0 | now | archive, mechanism, SAP, protocol | SAP frozen |
| 1 | 3 months | barometer pilot (5 stations), recorder, model v0 | data flowing |
| 2 | 6 months | shadow season, internal dashboard | POD/FAR acceptable |
| 3 | 12 months | public web + email (read-only alerts) | DMH MOU + legal |
| 4 | 18 months | push + SMS, expansion | ops + privacy audit |

The post-Phase-2 evolution — deterministic physics nowcast, calibrated
probabilities and MAZU-style sectoral impact — is specified in
`docs/NOWCAST_EVOLUTION_PLAN_2026-12-13.md`. It does not change the Phase 0–2
gates or the frozen SAP; it adds Phase 0 prerequisites before any learned model.

## 13. What is deliberately not built

- A black-box ML model trained on one event.
- A parallel "official" warning service.
- A radar product without a radar.
- An SMS blaster without consent and rate limits.
