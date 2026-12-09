# `web/` — not built

The Ára Alert web application is **not implemented** in Phase 0. This folder is a
placeholder so that the repository structure matches the product plan.

Before writing code, the following must exist:

1. `docs/SAP.md` frozen (`v0.1-sap-frozen`).
2. A shadow season with a verification report (`docs/VERIFICATION_PROTOCOL.md`).
3. A DMH/DINAC agreement and a legal/privacy review (`docs/GOVERNANCE_LEGAL_ETHICS.md`).
4. A running data archive and a barometer network.

## Planned pages

| Route | Content |
|---|---|
| `/` | map, current level, next 60 min, actions |
| `/alerta/[id]` | alert detail, evidence, confidence, CAP link |
| `/suscribirse` | channels, location, language, quiet hours |
| `/metodologia` | model, limits, verification reports |
| `/estado` | data freshness, incidents, kill switch state |
| `/api/v1/alerts` | JSON (schema: `schemas/alert.schema.json`) |

## Acceptance criteria (phase 3)

- WCAG AA; works on a 3G connection; < 200 KB initial JS.
- No alert without two triggers; no alert while `shadow_mode = true`.
- Every message carries "NO OFICIAL DMH" and a source link.
- Kill switch tested; delivery receipts stored.
- Spanish and Guaraní, reviewed by native speakers.

## Stack (proposed, not installed)

MapLibre GL JS + SvelteKit (or Next.js), FastAPI backend, PostgreSQL/PostGIS, Redis
queue, Cloudflare in front, API host in `us-east-1` for GOES egress.
