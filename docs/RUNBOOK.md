# Operations runbook — Ára Alert

**Status:** template for Phase 1+ (shadow/read-only). Not an official warning service.
**Authority:** DMH-DINAC. **Escalation:** DMH-DINAC and SEN.

This runbook defines what to do when the system degrades, when data is stale, and how to
stop alerts safely. A top-tier alert service fails **silent**, never with a wrong alert.

## 1. Roles

| Role | Responsibility | Contact (fill) |
|---|---|---|
| Duty forecaster | Watch data freshness, decisions, messages | |
| On-call engineer | API, ingest, delivery, kill switch | |
| Science lead | Model thresholds, verification, deviations | |
| Communications | Public messages, corrections, media | |
| Institutional liaison | DMH-DINAC / SEN coordination | |

One person may hold several roles in Phase 0, but **two independent triggers** are still
required for orange/red. No single person can issue a public alert alone.

## 2. Operating modes

| Mode | Public alerts | Use |
|---|---|---|
| `shadow` | no | Default until G2/G3/G4 pass |
| `read_only` | no | Public web/status, no dispatch |
| `public` | yes | Only after signed gates |
| `degraded` | limited | Missing source/radar; publish only high-confidence |
| `kill` | no | Stop everything; explain publicly |

## 3. Kill switch

**Trigger it when:** wrong alert, data corruption, delivery storm, security incident, or
an institutional request.

1. Set `SHADOW_MODE=true`, `ARA_KILL_SWITCH=1` and `delivery.enabled: false` in the runtime configuration. The kill switch makes the JSON/CAP/RSS feeds empty and `/api/health` report `kill_switch: true`.
2. Disable the dispatcher (push/SMS/email) and revoke the provider credentials if needed.
3. Republish `/api/alerts.json`, `/api/alerts.rss` and `/api/alerts.cap.xml` as
   `status=Test` / empty alerts.
4. Purge the CDN cache for `/api/alerts.*` and `/estado/`.
5. Publish a status note: “Servicio en modo seguro; no se emiten avisos.”
6. Open an incident record with timestamps, scope and decisions.
7. Re-enable only after a written all-clear from the science lead and the institutional
   liaison.

**Test the kill switch monthly** and before every convective season. A kill switch that
has never been tested is not a kill switch.

## 4. Data freshness alarms

| Source | Max age | If stale |
|---|---|---|
| GOES-19 ABI/GLM | 20 min | degrade satellite layer; no satellite-only trigger |
| METAR/SPECI | 60 min | flag station; no gust trigger from that station |
| EMAs DMH | 30 min | flag station; no trigger |
| OMBG / PWS pressure | 15 min | disable wake-low detector |
| GFS/IFS/ICON | 12 h | degrade NWP; keep observations only |
| Radar (when available) | 10 min | disable radar-dependent products |

Any source older than its declared latency is `stale` and **cannot trigger**. The status
page must show it. Run `make data-check --strict` before a season and after any ingest
change; it checks schema, duplicates, status, gaps, freshness, file integrity and
SHA-256 for hashed entries.

## 5. Incident severity

| Sev | Example | Response |
|---|---|---|
| SEV1 | wrong public alert, data breach, delivery storm | kill switch, notify DMH/SEN, public correction |
| SEV2 | feed down, push/SMS failing, stale radar | degrade, status note, fix < 4 h |
| SEV3 | one source stale, UI bug | status note, fix < 24 h |
| SEV4 | cosmetic/SEO | normal backlog |

## 6. Delivery failures

- **Push:** retry with backoff; if > 5% failure, switch to email/SMS fallback; status note.
- **SMS:** provider receipt required; if < 98% delivery, pause SMS and use push/email.
- **Email:** bounce handling; remove hard bounces; never resend to suppressed addresses.
- **Feeds:** CAP/RSS/JSON must remain valid even with zero alerts. CAP is validated
  against the OASIS CAP 1.2 XSD in tests/CI; timestamps use `+00:00`, not `Z`.
- **Never** silently drop a red alert: if all channels fail, escalate to DMH/SEN and
  publish on the status page.

## 7. Model rollback

- Models are versioned and exported (ONNX/parameters), never edited in place.
- Every alert records `model_version`, thresholds and calibration date.
- Rollback = switch to the previous signed model version, keep the audit log, publish a
  note if the change affects active alerts.
- Do not retrain during an active event.

## 8. Public communication

- Use `docs/MESSAGE_TEMPLATES.md`; do not improvise levels or numbers.
- Every message carries **NO OFICIAL DMH-DINAC** until an MOU says otherwise.
- Corrections are explicit: “Corrección del aviso X: …”. Never delete an expired alert;
  close it.
- Approve public messages through the communications role; log who approved what.

## 9. Verification and reviews

- **Daily:** `make data-check` (archive schema, duplicates, status, gaps, freshness, files).
- **Weekly** during the shadow season: data gaps, false alarms, misses, latency; run
  `make verify` on the accumulated forecast/observation pairs.
- **Publish a real verification report:** `make verify-publish INPUT=path/to/forecasts.csv`
  (updates `web/public/data/verification_report.json`). Use `make verify-demo` only for
  the clearly labelled demo report.
- **Post-event** within 48 h: what was said, what happened, what would change the decision.
- **Monthly:** delivery success, uptime, stale-source minutes, incident count.
- **Annually:** public verification report, including negative results; archive
  retention run (`make archive-retention`, then `--delete`; see `ARCHIVE_RETENTION.md`).

## 10. On-call checklist

**Start of shift**
- [ ] `/estado/` green; data freshness within limits.
- [ ] API/feeds valid; CAP/RSS/JSON 200.
- [ ] Kill switch reachable; credentials valid.
- [ ] No active SEV1/SEV2; handover notes read.

**End of shift**
- [ ] Log decisions and anomalies.
- [ ] Handover: active alerts, stale sources, pending fixes.
- [ ] Confirm no alert is left in an inconsistent state.

## 11. Drills

- Monthly: kill switch + restore.
- Quarterly: tabletop with DMH/SEN (false alarm, radar outage, SMS failure).
- Pre-season: full end-to-end test with a synthetic alert, all channels, receipts.

## 12. Change management

- SAP changes require a deviation note and a new tag.
- Data-source changes require a licence check and a status-page update.
- Deploys require `make seo`, `make healthcheck`, CAP/RSS validation and a rollback plan.
