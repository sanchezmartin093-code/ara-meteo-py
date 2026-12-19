# Privacy data flow — what Ára Alert stores and why

**Status:** design inventory for the PIA and the `privacy_review` gate. Not a legal
opinion.
**Principle:** collect the minimum needed for an alert, never exact home coordinates,
never names or emails in Git.

## 1. Inventory

| Data | Where | Personal data? | Purpose | Retention |
|---|---|---|---|---|
| Telegram `chat_id` + preferences | `datos/private/subscribers.json` (0600) | Yes, pseudonymous identifier | Deliver alerts and commands | Until `/stop` or 12 months inactive |
| Email address + preferences | `datos/private/subscribers.json` (0600) | Yes, contact identifier | Deliver email digest after double opt-in | Until unsubscribe link or 12 months inactive |
| Web Push endpoint + `p256dh`/`auth` keys | private subscriber store | Yes, device identifier | Browser push | Until unsubscribe or endpoint gone |
| Citizen report: dept, locality, hazard, severity, water depth, impassable, note | `datos/archive/reports/` + public API after moderation | Potentially, if the note contains a name/plate/address | Field verification | 24 months, then aggregate/delete |
| Approx. coordinates | report JSON/CSV | Yes, but rounded to ~1.1 km | Spatial verification | 24 months |
| Exact GPS | **never stored** | — | — | — |
| Client IP | in-memory `ReportGuard` / `AssistantGuard` only | Yes, transient | Rate limit/abuse | Seconds, not persisted |
| Assistant sessions, messages, usage, guardrail audit + feedback | `assistant.sqlite` SQLite WAL (`ARA_ASSISTANT_DB_PATH`, 0600, outside Git; legacy `assistant_sessions.json` imported once). IPs are not stored in the DB | Messages are free text and may contain personal data if the user types it; usage/guard/feedback rows store only metadata and anonymous session UUID | Conversation continuity, abuse guardrails, cost/token accounting, optional rating | 30 days from creation/activity, pruned on each assistant operation; user can clear messages via `/api/assistant/reset` |
| Station observations | `datos/archive/surface/` | No (public infrastructure) | Verification | 24 months |
| Forecast snapshots | `datos/archive/snapshots/` | No | Shadow season | One season + 12 months |
| Raw GOES/GFS/ECMWF | `datos/archive/` | No | Reproducibility | Per source licence |

## 2. Data flow

```text
User → Telegram/Web Push → chat_id/endpoint stored privately
User → /api/reports → moderation → public feed (no exact GPS, no identity)
User → assistant widget → /api/assistant/chat → server computes point/hour summary
     → deterministic guardrails → OpenCode inference (provider)
     → reply + SQLite (sessions, messages, usage_events, guard_events, feedback, 30 days)
Server → archive (forecasts, stations, reports) → verification report (aggregated)
```

- Public feeds never include `chat_id`, push keys, IPs or exact coordinates.
- Reports are rounded to 2 decimals (~1.1 km) before storage.
- Rejected reports are hidden from public feeds.
- The admin token guards moderation, not subscriber data.

## 3. Legal and ethical basis

- Ley 7593/2025 (in force Nov 2027) and the Paraguayan Constitution (art. 33/135).
- Purpose limitation: alert delivery and verification, not marketing or profiling.
- Data minimisation: no names, phones, exact GPS or plates. The optional email
  digest stores only the address and department/hazard preferences, with double
  opt-in and a one-click unsubscribe link; the registry remains private (0600,
  gitignored) and is never exposed by public APIs.
- Transparency: this inventory and the public privacy page.
- Security: private files mode 0600, no secrets in Git, rate limits and moderation.

## 4. Risks

| Risk | Mitigation |
|---|---|
| Free-text note contains a name, plate or address | Short note limit, moderation, public display can redact; never index in Git |
| Locality + time re-identifies a person | Rounded coordinates, department-level public display, no exact GPS |
| Telegram chat ID leak | Private store, 0600, no logs of IDs |
| Push endpoint leak | Private store, rotated on unsubscribe |
| IP logging | In-memory only, no persistence |
| Archive grows indefinitely | `scripts/archive_retention.py` and a 24-month report policy |
| Assistant free-text contains personal data | Public privacy notice, optional clear button, 30-day automatic pruning, no IP stored with messages |
| Prompt injection attempts via chat | Deterministic pre-provider guard blocks injection/extraction/authority misuse; post-provider output policy; no tools; audit category in `assistant_guard_events`; fallback FAQ and shadow disclaimer |

## 5. Data-subject requests

There is no automated self-service deletion yet. Until it exists:

1. The request is received by the admin contact.
2. The subscriber is removed from `subscribers.json` and the push store.
3. Reports are deleted or anonymised on request when they are not already public
   and aggregated.
4. The action is logged without retaining the requester’s identity beyond the
   legal minimum.

## 6. What is still missing for `privacy_review=true`

- A signed DPA/consent text reviewed by counsel.
- A written retention schedule with automatic enforcement.
- Encryption at rest for the private subscriber store.
- A documented breach-notification procedure.
- A published privacy policy and data-subject request channel.
- A completed PIA with the actual production data flow.

Until then, `docs/GOVERNANCE_READINESS.json` keeps `privacy_review` false.
