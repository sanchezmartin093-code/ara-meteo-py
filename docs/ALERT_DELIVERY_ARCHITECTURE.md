# Ára Alert — SOTA Usability, Interpretation & Multi-Channel Alert Delivery Architecture

**Author:** Martín Sánchez (`sanchez.martin093@gmail.com`)  
**Scope:** Elevating `ara-meteo-py` (`www.ara-alert.com`) to 95th–100th percentile usability, scientific interpretability, and multi-channel public alerting across **Cell Broadcast (CAP 1.2)**, **Telegram**, and **PWA Web Push (VAPID)**.  
**Authority Notice:** Ára Alert operates in **shadow / experimental mode** and is **not** an official warning service. Official authority in Paraguay rests solely with **DMH / DINAC** and **SEN**.

---

## Implementation status (2026-12)

This table reflects the code in `crates/clima-server` at the time of writing, not the target
design described below. Anything not listed as *exists* is a gap, even if an endpoint or
environment variable is already reserved.

| Channel | What exists | What is missing | Gate to enable |
|---|---|---|---|
| **CAP / RSS / JSON pull** | `GET /api/alerts.json`, `/api/alerts.cap.xml`, `/api/alerts.rss` served from `evaluate_public_alerts`; kill switch empties the feeds; CAP 1.2 validated by tests | Contour `<polygon>` geometry (feeds still use point/circle); no external CAP consumer or institutional subscriber; no signed feed | Two independent triggers verified for naranja/rojo, shadow season with POD/FAR/lead-time report (G2), CAP XSD check in CI |
| **Telegram channels (broadcast)** | `notifier::build_telegram_payload` (HTML, inline confirm/clear buttons); `dispatch_telegram_if_configured` fans out to `TELEGRAM_CHANNELS` (comma-separated) plus legacy `TELEGRAM_CHAT_ID`, with deduplication and 4 000-char truncation | No per-chat rate limit, retry/backoff or 429 handling; no per-channel state | Bot created and added as admin to every channel, numeric chat ids in `TELEGRAM_CHANNELS`, private shadow chat test green, `ARA_ADMIN_TOKEN` set |
| **Telegram bot webhook** (`/start`, `/zona`, `/silencio`, `/stop`, `/estado`) | `POST /api/telegram/webhook` validates `X-Telegram-Bot-Api-Secret-Token`, handles messages and callbacks, persists subscribers, sends the department keyboard, updates zone/quiet hours, deactivates on `/stop`, and keeps inline `rep:`/`ok:` callbacks as citizen reports | No staging-bot end-to-end test; no `/umbral`; no delivery receipts | Commands tested on a staging bot, `TELEGRAM_WEBHOOK_SECRET` verified on every update, `/stop` deactivates the subscriber record |
| **Web Push (VAPID / RFC 8030)** | `GET /api/push/vapid-key`; browser subscription in `AlertsModal.svelte`; `scripts/push_worker.mjs` (aes128gcm + ES256, zero dependencies); persistent subscriptions; `404`/`410` pruning; `ARA_PUSH_SHADOW` gate and a hard `shadow_mode` guard | No retry/backoff, TTL/urgency policy or delivery receipts; no installed-iOS test yet | VAPID keys in server env, Chrome and installed-iOS PWA tests, `ARA_PUSH_SHADOW=1` exercised only with test subscriptions |
| **Persistent subscriber store** | `subscribers.rs` is wired into `main.rs`: atomic `0600` JSON at `ARA_SUBSCRIBERS_PATH`, loaded on boot, saved on subscribe/unsubscribe/resubscribe, filtered by department/level/hazard/quiet hours | No retention job, backup/restore drill or SQLite migration | Store wired at `datos/private/subscribers.json` (gitignored), restart preserves subscriptions, backup/restore drill |
| **Admin / test endpoints** | `POST /api/notifications/dispatch` and `POST /api/alerts/test` require `Authorization: Bearer $ARA_ADMIN_TOKEN`; return 503 when the token is unset and 401 on mismatch | No audit log of admin calls; no IP allow-list | Token set in server env, reverse proxy restricted, first shadow test recorded |
| **Citizen field reports** | `POST /api/reports` with honeypot, per-IP + global rate limits, 15-min duplicate window and coordinate fuzzing; `GET` with department/format/status filters; `POST /api/reports/:id/moderate` (`pending/accepted/rejected`) behind `ARA_ADMIN_TOKEN`; rejected reports excluded from public feeds | No moderation UI, no reporter reputation, no automatic cross-check against ANDE/tree records | Moderation policy reviewed, first shadow-season impact dataset archived |
| **Email** | Nothing | Provider, templates, double opt-in, bounce/suppression handling, budget | Provider chosen within the $0 APC/budget policy and consent flow reviewed |
| **SMS / WhatsApp / cell broadcast** | Nothing | Everything: CBE/CBC agreement, provider, cost model, templates | Written MOU with SEN/DMH/CONATEL; no direct tower access is possible without a CBE |

**Safety invariants for this status:**

- `shadow_mode=true` (the default, `SHADOW_MODE` unset) means **no public sends**. Telegram
  falls back to `TELEGRAM_SHADOW_CHAT_ID`; public chat ids are only used when shadow mode is
  explicitly disabled. The kill switch (`ARA_KILL_SWITCH=1`) stops all dispatchers.
- The notification test/dispatch endpoints require `Authorization: Bearer $ARA_ADMIN_TOKEN`
  and return 401/503 otherwise; keep them behind the reverse proxy in addition to the token.
- Push fan-out checks both the kill switch and `shadow_mode`: in shadow mode it returns zero
  sends unless `ARA_PUSH_SHADOW=1` is set, which allows sends only to test subscriptions you
  control. Never enable it with real public subscribers.

---

## 1. Unified CAP-First Alert Architecture

A single **Alert Engine** inside `clima-server` evaluates gridded hazards (`py_frames`), surface pressure tendencies (`detect_wake_low`), and GOES-19 ABI/GLM triggers, applying **hysteresis (20 min)**, **quiet hours**, and **per-day caps** before emitting a canonical **CAP 1.2** object. All delivery channels consume this exact same source of truth.

Current P1 evidence hardening: alerts require at least two distinct hazard channels (wind, rain, raudal, storm), at least 5% of department cells meeting a trigger threshold (`affected_area_fraction`, provisional spatial-support gate), and export `hazard_index` plus `probability_calibrated` (null until calibrated). GEFS gust ≥90 and ≥110 km/h member fractions are ingested as additional wind evidence; rain ≥30 mm/h GEFS probabilities remain explicitly a 3-hour mean rate.

```mermaid
flowchart TD
  A["Ingest: GFS 0.25 + GOES-19 ABI/GLM + METAR/OMBG + Citizen Reports"] --> B["clima-core: Hazard Grids, Wake-Low & CAP Rules"]
  B --> C{"Alert State Machine\n(Hysteresis 20m · Anti-Fatigue)"}
  C -->|"Canonical CAP 1.2 + JSON"| D["/api/alerts.cap.xml · /api/alerts.json · /api/alerts.rss"]
  D --> E["Channel 1: Cell Broadcast Bridge\n(CBE -> CONATEL / SEN / MNO CBC)"]
  D --> F["Channel 2: Telegram Dispatcher\n(Public Dept Channels + Interactive Bot)"]
  D --> G["Channel 3: PWA Web Push\n(VAPID RFC 8030 -> sw.js)"]
  F -->|"Inline Feedback: Confirm Event"| A

  style A fill:#1e293b,stroke:#38bdf8,color:#ffffff
  style B fill:#0f172a,stroke:#22c55e,color:#ffffff
  style C fill:#1e293b,stroke:#f59e0b,color:#ffffff
  style D fill:#1e293b,stroke:#a855f7,color:#ffffff
  style E fill:#1e293b,stroke:#ef4444,color:#ffffff
  style F fill:#1e293b,stroke:#38bdf8,color:#ffffff
  style G fill:#1e293b,stroke:#22c55e,color:#ffffff
```

---

## 2. Channel 1 — Cell Broadcast (CBE → CBC via CAP 1.2)

### Regulatory & Technical Reality
A civic/open-source server **cannot** transmit directly to cellular towers. **Cell Broadcast (CB)** requires a **CBE (Cell Broadcast Entity)** (authorized institution such as **SEN / DMH / CONATEL**) connected to each Mobile Network Operator's **CBC (Cell Broadcast Center)** over LTE/5G (`3GPP TS 23.041`).

### How Ára Alert Integrates (Zero-Friction Institutional Bridge)
1. **Standardized CAP 1.2 Output (`/api/alerts.cap.xml`):** Already conforms to `urn:oasis:names:tc:emergency:cap:1.2`, which is the universal ingestion format for modern CBC gateways (e.g., Everbridge, Intersec, Genasys).
2. **Polygon Geometry (`<polygon>` + `<circle>`):** Upgrade `feeds.rs` from point-circle to **actual threat contour polygons** extracted from `py_frames` (reusing the marching-squares/contour logic already in `web/src/lib/geo.js`), so MNOs only page cell towers inside the storm footprint.
3. **Strict Character Budget for CB Payloads:**
   - **GSM-7 (93 chars/page, max 15 pages, recommended <= 360 chars):** Pure ASCII/Latin-1 without emojis.
   - **Format:** `[NIVEL] <Depto/Zona>: <Fenómeno> hasta <Hora PYT>. Acción: <1 frase>. NO OFICIAL / DMH.`
4. **Shadow Validation Gate:** Before any institutional CBE integration, Ára Alert logs `POD`, `FAR`, and `Lead Time` against real events (`docs/VERIFICATION_PROTOCOL.md`).

---

## 3. Channel 2 — Telegram Alerts (Public Channels + Interactive Bot)

Telegram has near-zero infrastructure cost, works reliably on congested 3G networks during storms, and requires **no phone number storage** (only numeric `chat_id` + department code, compliant with Paraguay Law 7593/2025).

### Architecture
1. **Broadcast Channels (Zero-Setup for Citizens):**
   - Regional channels (e.g., `@AraAlertCentral`, `@AraAlertAltoParana`, `@AraAlertItapua`, `@AraAlertChaco`).
   - When an alert transitions state (`ninguno -> amarillo/naranja/rojo` or `upgrade`), `clima-server` posts **one digest per chat and cycle** — never one message per department — plus a link to `https://www.ara-alert.com/?dept=CEN`.
2. **Interactive Bot (`alert_ara_bot`):**
   - `/start` returns one generic menu (choose department, minimum level, quiet hours, status) instead of a wall of alerts.
   - Commands: `/start`, `/zona <depto>`, `/umbral <viento|lluvia|raudal>`, `/silencio <23-06>`, `/estado`, `/reportar`.
   - **Closed-Loop Field Verification (SOTA):** Every alert message includes two inline keyboard buttons:
     - `✅ Confirmo lluvia/viento fuerte aquí`
     - `🌤 Todo tranquilo en mi zona`
     - Clicking either button sends a lightweight callback directly into `POST /api/reports`, feeding **real-time ground truth** back into the nowcast and verification metrics.
3. **Implementation Path in Rust:**
   - Add a `notifier.rs` module in `crates/clima-server` using `reqwest` (or `teloxide` if webhook/polling bot is hosted) reading `TELEGRAM_BOT_TOKEN` from environment variables (disabled automatically when `SHADOW_MODE=true` unless `TELEGRAM_SHADOW_CHAT_ID` is set for private testing).

---

## 4. Channel 3 — PWA & Web Push Notifications (VAPID / RFC 8030)

### Current State
- `web/public/manifest.webmanifest` and `web/public/sw.js` are already registered in `web/src/main.js`.
- `POST /api/alerts/subscribe` currently stores shadow preferences without a push endpoint.

### SOTA Upgrade Plan
1. **Browser Subscription Flow:**
   - Expose `GET /api/push/vapid-key` returning the server's public ECDSA P-256 VAPID key.
   - In `AlertsModal.svelte`, add an explicit **"Activar notificaciones en este dispositivo"** button that requests `Notification.requestPermission()` only on user gesture (never on page load) and calls `registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey })`.
   - Send `{ endpoint, keys: { p256dh, auth }, dept_id, min_wind_pct, min_rain_pct, min_raudal_pct, quiet_start_h, quiet_end_h }` to `POST /api/alerts/subscribe`.
2. **Service Worker (`web/public/sw.js`) Enhancements:**
   - Listen to `self.addEventListener("push", ...)` to display rich notifications with `badge`, `icon-192.png`, `tag` (deduplication key = `dept_id + hazard` so updates replace old notifications instead of spamming), and `renotify: true` only on severity escalation.
   - Listen to `self.addEventListener("notificationclick", ...)` to deep-link directly to `/?dept=<ID>&layer=<hazard>`.
   - **Offline Storm Resilience:** Cache the latest `/api/mvp_hourly.json` and `/api/alerts.json` with a `stale-while-revalidate` strategy so users keep seeing the last storm trajectory even if mobile data drops during a power outage.
3. **Server-Side Push Fan-Out (`crates/clima-server`):**
   - Use `web-push` crate (VAPID JWT signing) inside an async `tokio::spawn` dispatcher triggered after `run_ingest_cycle`.
   - Automatically prune `410 Gone` / `404 Not Found` expired push subscriptions.

---

## 5. SOTA Checklist: Usability, Interpretation & Alerting (95th–100th Percentile)

1. **Decision-First UX (Impact-Based Forecasting, WMO Standard):**
   - **Implemented:** every alert carries `impact.level`, `impact.expected` and `civil_protection_level` (see `docs/IBF.md` and `docs/HAZARD_ACTION_LAYERS.md`), and `AlertsModal.svelte` renders them from `/api/alerts.json?dept=…` with a clearly labelled local fallback.
   - Replace raw percentages alone with **impact + action** (*"Ráfagas probables > 75 km/h entre 21:30 y 22:15 · Evite estacionar bajo árboles"*).
   - Add a **traffic-light summary card** on mobile open: *"¿Qué pasa en mi ubicación en los próximos 60 minutos?"* (one glance, zero map-reading required).
2. **CAP certainty:** the default feed maps internal confidence to
   `Likely`/`Possible`/`Unlikely`. An optional probability mapping
   (`ARA_CAP_PROBABILITY_CERTAINTY=1`) uses 0.80/0.50 thresholds and never emits
   `Observed` for a forecast; see [`CAP_CERTAINTY.md`](CAP_CERTAINTY.md).
   Alerts also carry `sectoral_impacts` and export `ARA:sector_*` parameters;
   see [`SECTORAL_IMPACTS.md`](SECTORAL_IMPACTS.md).

3. **Honest Uncertainty & Confidence Communication:**
   - Always show **why** an alert fired (e.g. `GFS 0.25 + GOES-19 -65°C + caída -4.2 hPa/h en SGAS`) and **confidence** (`Low / Medium / High`).
   - Clearly label experimental proxies (`Experimental — No Radar`) so users build calibrated trust.
4. **Low-Bandwidth & Accessibility:**
   - Keep initial load lean (`maplibre-gl` lazy-loaded or cached by `sw.js`), high-contrast dark mode for night storms, and bilingual **Spanish / Guaraní** action phrases.
