# Notifications runbook — Telegram and Web Push

**Status:** shadow mode restored (2026-12-13T01:55Z). The VPS runs the fail-closed
container with `SHADOW_MODE=true`; public dispatch stays disabled until the field leaves
`demo_fallback` and the G2 gate is signed. Ára Alert is **not**
an official warning service; DMH-DINAC is the authority. Message footers say **Experimental**;
the bot profile, channel description and website carry the non-official disclaimer.
**Owner:** on-call engineer (delivery) + science lead (gate decisions).
**Companion docs:** `docs/ALERT_DELIVERY_ARCHITECTURE.md` (design + implementation status),
`docs/RUNBOOK.md` (global incident handling), `config.yml` (`channels` and `ops` blocks).

## 0. Current production wiring (2026-12-13)

| Item | Value |
|---|---|
| API | `https://api.ara-alert.com` (Cloudflare Tunnel → `127.0.0.1:8766`) |
| Telegram webhook | `https://api.ara-alert.com/api/telegram/webhook` |
| Bot | `@alert_ara_bot` |
| Public channel | `@ara_alert_py` (`-1005858479341`) |
| Pages env | `ARA_API_ORIGIN=https://api.ara-alert.com` |
| Web Push | VAPID configured on the VPS |
| Mode | `shadow_mode=true`; kill switch available. Demo/fallback fields never dispatch. |

### Runtime and rollback (2026-12-13)

The API runs from the GHCR image, not from the old systemd binary:

```bash
docker run -d --name ara-alert-api --restart unless-stopped --network host \
  --env-file /etc/ara-alert.env \
  -e SHADOW_MODE=true \
  -e ARA_WEB_DIR=/nix/store/<ara-alert-web>/ \
  -v /var/lib/ara-alert:/var/lib/ara-alert \
  ghcr.io/sanchezmartin093-code/ara-alert:latest
```

`ara-alert.service` is stopped and disabled. Rollback:

```bash
docker rm -f ara-alert-api
systemctl enable --now ara-alert.service   # env file keeps SHADOW_MODE=true
```

Backups from the switch: `/opt/ara-alert/target/release/clima-server.bak-20261213-0155`
and `/etc/ara-alert.env.bak-20261213-0155`.

This runbook covers the two channels that exist in code today: **Telegram** (broadcast
channels plus bot webhook) and **PWA Web Push** (VAPID). It also documents the subscriber
store, the delivery rules, and how to switch everything off.

---

## 1. Purpose and safety gates

The notification stack exists to deliver a canonical CAP 1.2 / JSON alert to Telegram and to
browser push subscriptions. It must fail **silent**, never with a wrong alert.

Non-negotiable gates:

| Gate | Rule |
|---|---|
| **Shadow mode** | `SHADOW_MODE=true` (default when unset) means no public sends. Telegram uses `TELEGRAM_SHADOW_CHAT_ID` only; push fan-out is still expected to be dry-run. |
| **Two independent triggers** | Naranja/rojo require two independent sources (`require_two_sources: true`). No single person can publish alone. |
| **Kill switch** | `ARA_KILL_SWITCH=1` short-circuits every dispatcher and empties the JSON/CAP/RSS feeds. |
| **Admin token** | `POST /api/notifications/dispatch` and `POST /api/alerts/test` require `Authorization: Bearer $ARA_ADMIN_TOKEN`; the server returns 503 when the token is unset and 401 on mismatch. Keep `/api/notifications/*` behind the reverse proxy as defense in depth. |
| **Fail silent** | Missing token, missing chat id, missing VAPID keys, non-2xx responses: log and return, never fall back to another recipient. |
| **No PII** | Only push endpoints/keys and a department code are stored. No names, emails, GPS or phone numbers. |

Push fan-out checks both the kill switch and `shadow_mode`: in shadow mode it sends zero
notifications unless `ARA_PUSH_SHADOW=1` is set, which allows sends **only to test
subscriptions** you control. Never enable it with real public subscribers.

### Fail-closed on demo data

Two independent guards prevent a `demo_fallback` field from reaching a public channel:

1. `run_dispatch` returns before evaluating recipients when `data_mode` is not
   `live_gfs_*`; no Telegram or push call is made.
2. `evaluate_public_alerts` marks every alert as shadow (`shadow = true`) and the CAP
   status as `Test` whenever `SHADOW_MODE=true` or `data_mode != live_gfs_gefs`.

The Pages edge additionally suppresses demo alerts in `/api/alerts.json`, drops demo
RSS items, and serves a valid no-alert CAP.

**Do not** set `SHADOW_MODE=false` while `/api/health` reports `data_mode:
demo_fallback`; the service would still refuse to dispatch, but the public status page
would flag the mismatch.

---

## 2. Telegram setup

### 2.1 Create the bot

1. Open Telegram, talk to **@BotFather**, send `/newbot`, choose a display name and a
   username ending in `bot` (the production bot is `alert_ara_bot`).
2. Store the token **only** in the server environment (`TELEGRAM_BOT_TOKEN`), never in Git,
   tickets or chat. If it leaks, rotate it (section 2.7).
3. Optional housekeeping in BotFather:
   - `/setdescription` — "Avisos experimentales de Ára Alert. NO OFICIAL DMH-DINAC."
   - `/setuserpic` — project logo.
   - `/setcommands` — paste the command list from section 3.

### 2.2 Create the broadcast channels

1. Create one channel per zone/region (for example `AraAlertCentral`, `AraAlertItapua`,
   `AraAlertChaco`). Public channels are discoverable; private ones need an invite link.
2. Add the bot as an **administrator** with "Post messages" permission. A bot that is not an
   admin cannot post.
3. Get each numeric chat id (ids for channels/groups start with `-100`):

   ```bash
   curl -sS "https://api.telegram.org/bot${TELEGRAM_BOT_TOKEN}/getUpdates" | jq '.result[].message.chat'
   ```

   Post a message in the channel first, then read `chat.id` from the update. Do **not** use
   `@handle` values in `TELEGRAM_CHANNELS`; the current dispatcher expects numeric ids.
4. Export the list as comma-separated ids, no spaces:

   ```bash
   TELEGRAM_CHANNELS=-1001234567890,-1009876543210
   ```

### 2.3 Configure the environment

```bash
# /etc/ara-alert/clima-server.env (systemd EnvironmentFile, chmod 600)
TELEGRAM_BOT_TOKEN=123456:replace-me
TELEGRAM_CHANNELS=-1001234567890,-1009876543210
TELEGRAM_CHAT_ID=-1001234567890          # fallback single public target
TELEGRAM_SHADOW_CHAT_ID=123456789        # private test chat (your own user id)
TELEGRAM_WEBHOOK_SECRET=$(openssl rand -hex 32)
ARA_ADMIN_TOKEN=$(openssl rand -hex 32)
ARA_SUBSCRIBERS_PATH=datos/private/subscribers.json
ARA_PUSH_SHADOW=0
SHADOW_MODE=true
ARA_KILL_SWITCH=0
```

`TELEGRAM_SHADOW_CHAT_ID` is used while `SHADOW_MODE=true`; `TELEGRAM_CHAT_ID` is only used
when shadow mode is explicitly disabled (see `crates/clima-server/src/notifier.rs`).

Get your own user id by messaging **@userinfobot**, or read `message.from.id` from
`getUpdates` after sending `/start` to the bot.

### 2.4 Register the webhook

The webhook must be HTTPS on the public domain, with the secret token Telegram will echo back
in `X-Telegram-Bot-Api-Secret-Token`:

```bash
curl -sS "https://api.telegram.org/bot${TELEGRAM_BOT_TOKEN}/setWebhook?url=https://www.ara-alert.com/api/telegram/webhook&secret_token=${TELEGRAM_WEBHOOK_SECRET}" | jq
```

Expected: `{"ok": true, "result": true, "description": "Webhook was set"}`.

Restrict update types to what the server uses (messages + callback queries):

```bash
curl -sS "https://api.telegram.org/bot${TELEGRAM_BOT_TOKEN}/setWebhook?url=https://www.ara-alert.com/api/telegram/webhook&secret_token=${TELEGRAM_WEBHOOK_SECRET}&allowed_updates=%5B%22message%22%2C%22callback_query%22%5D" | jq
```

Verify:

```bash
curl -sS "https://api.telegram.org/bot${TELEGRAM_BOT_TOKEN}/getWebhookInfo" | jq
```

Check `url`, `has_custom_certificate`, `pending_update_count`, `last_error_date` and
`last_error_message`. A healthy hook has `pending_update_count: 0` and no recent error.
A `401 Unauthorized` here usually means the bot token was revoked.

### 2.5 Test in the shadow chat

1. Confirm `SHADOW_MODE=true` and that `TELEGRAM_SHADOW_CHAT_ID` is a **private** chat you own.
2. Trigger a preview dispatch (requires the admin token; the server enforces it):

   ```bash
   curl -sS -X POST https://www.ara-alert.com/api/notifications/dispatch \
     -H "Authorization: Bearer ${ARA_ADMIN_TOKEN}" | jq
   ```

   A healthy response reports `evaluated_alerts`, `dispatched_after_hysteresis`,
   `telegram_sent` and `web_push_sent`.
3. Confirm the message arrives only in the shadow chat, with the level badge, action line,
   evidence line and "Experimental · NO OFICIAL DMH".
4. Press **✅ Confirmo aquí** and **🌤 Todo tranquilo**; both must be recorded as citizen
   reports (`/api/reports`) and not trigger any public send.

### 2.6 Rotate the bot token

1. BotFather → `/revoke` → select the bot → copy the new token.
2. Replace `TELEGRAM_BOT_TOKEN` in the environment file, `chmod 600`, restart the service.
3. Re-run `setWebhook` with the new token (step 2.4); the old hook dies with the old token.
4. Verify `getWebhookInfo` and send one message to the shadow chat.
5. Record the rotation date in the incident/audit log. Never reuse a revoked token.

---

## 3. Bot commands and expected replies

Command list to paste into BotFather `/setcommands`:

```text
start - Onboarding: zona, nivel y silencio (3 pasos)
ahora - Estado actual de mi zona
historial - Últimos cinco avisos
zona - Cambiar departamento
pausa - Silencio temporal (ej. /pausa 24)
silencio - Horario de silencio (por defecto 23-06)
estado - Suscripción y estado del sistema
compartir - Compartir el mapa
stop - Dar de baja
```

| Command | Expected reply | Notes |
|---|---|---|
| `/start` | Step 1/3: department keyboard | Then level (2/3) and quiet hours (3/3); ends with a "Probar aviso" button. |
| `/ahora` | Current card or an explicit "sin alertas" with next update | Pull only; never sends an alert. |
| `/historial` | Last five alerts (level, department, local time) | Metadata only, no content. |
| `/zona` | Department picker (17 departments + Asunción) | Stores a department code, never coordinates. |
| `/pausa 24` | "Pausa 24 h" confirmation | Rojo bypasses the pause. |
| `/silencio` | Quiet-hours picker (default `23:00–06:00` America/Asuncion) | Rojo bypasses quiet hours. |
| `/stop` | "Avisos pausados" | Deactivates the record; `/start` reactivates. |
| `/estado` | Subscription + system status | Never invents numbers; values come from the API. |
| `/compartir` | Share link | Opens Telegram's share sheet. |

Inline buttons: **Mi zona**, **Ajustes**, **Historial**, **Compartir**, **Pausar 24 h**,
**Zona**, **Nivel**, **Amenazas**, **Silencio**, **Resumen diario**, **Idioma**, **Audiencia**
and **Probar aviso**. Alert messages add **✅ Confirmo**, **🌤 Tranquilo** and **📤 Compartir**.

Implementation note (2026-12): the webhook route, `secret_token` check, the five commands and
inline callbacks are implemented. `/start` creates the subscriber record, `/stop` deactivates
it, and replies go only to the requesting chat. Test on a staging bot before announcing it.

Automated setup (idempotent):

```bash
read -s "TELEGRAM_BOT_TOKEN?Pegá el token y Enter: "; export TELEGRAM_BOT_TOKEN
make telegram-setup BASE=https://www.ara-alert.com
# or: bash scripts/telegram_setup.sh https://www.ara-alert.com
```

The script runs `getMe`, `setWebhook` (with a generated `secret_token` if unset),
`setMyCommands` and `getWebhookInfo`, without printing the token. After sending `/start` to
the bot, `bash scripts/telegram_setup.sh --updates` prints your numeric `chat_id`.

---

## 4. Web Push setup (VAPID)

### 4.1 Generate keys

```bash
node scripts/push_worker.mjs --keygen
```

Output (JSON, one-time; the public key is 65-byte uncompressed P-256):

```json
{
  "VAPID_PUBLIC_KEY": "B...",
  "VAPID_PRIVATE_KEY": "..."
}
```

Store both keys in the server environment file with `chmod 600`. If they are lost or leaked,
every existing subscription must be re-created (the public key is pinned by the browser).

### 4.2 Configure the server

```bash
VAPID_PUBLIC_KEY=B...
VAPID_PRIVATE_KEY=...
VAPID_SUBJECT=mailto:sanchez.martin093@gmail.com   # or https://www.ara-alert.com
ARA_PUSH_WORKER=scripts/push_worker.mjs
ARA_PUSH_SHADOW=0          # 1 = allow push sends in shadow mode (test subscriptions only)
```

Restart the service and verify the key is exposed:

```bash
curl -sS https://www.ara-alert.com/api/push/vapid-key | jq
# {"configured": true, "public_key": "B...", "shadow_mode": true}
```

`configured: false` means the server cannot see `VAPID_PUBLIC_KEY` (wrong file, typo, or the
process was not restarted).

### 4.3 Test on Chrome (desktop/Android)

1. Open `https://www.ara-alert.com` in Chrome, click **Activar notificaciones en este
   dispositivo** (permission must be requested on a user gesture, never on load).
2. Accept the permission prompt; confirm the subscription appears in
   `GET /api/notifications/status` (`web_push_subscribers_session` increments).
3. Trigger the admin dispatch and verify the notification arrives with the correct tag
   (`ara-<DEPT>-<hazard>`) and deep link `/?dept=<DEPT>`.
4. In DevTools → Application → Service Workers, confirm `sw.js` is active.

### 4.4 Test on iOS (Safari 16.4+)

1. Open the site in Safari, tap **Share → Add to Home Screen**. Web Push only works for an
   **installed** PWA; it does not work in a regular Safari tab.
2. Launch from the home-screen icon, enable notifications inside the app, accept the prompt.
3. Send a test alert; verify the notification appears when the PWA is backgrounded.
4. If nothing arrives: check that the icon is the PWA (not Safari), that Focus modes are off,
   and that the subscription is present in `/api/notifications/status`.
5. `404`/`410` responses from the push service mean the subscription is dead and is pruned;
   re-subscribe from the device.

### 4.5 Unsubscribe and resubscribe

- The in-app **Desactivar notificaciones** button calls `subscription.unsubscribe()` and then
  `POST /api/alerts/unsubscribe` with `{ "endpoint": "<push endpoint>" }`. The endpoint is
  idempotent: `{ "ok": true, "removed": false }` means it was already gone.
- When the browser rotates a subscription it fires `pushsubscriptionchange`; the service
  worker posts `POST /api/alerts/resubscribe` with
  `{ "old_endpoint": "...", "subscription": { "endpoint": "...", "keys": { "p256dh": "...", "auth": "..." } } }`.
  The server keeps the previous department/preferences and replaces the endpoint. A `404`
  means the old endpoint was unknown; the user must subscribe again.

---

## 5. Subscriber storage and privacy

| Item | Rule |
|---|---|
| Path | `ARA_SUBSCRIBERS_PATH=datos/private/subscribers.json` |
| Permissions | File `0600`, directory `0700`, owned by the service user |
| Git | `datos/private/` and `subscribers/` are in `.gitignore`; never commit exports |
| Fields | `endpoint`, `keys.p256dh`, `keys.auth`, `dept_id`, hazard thresholds, quiet hours, timestamps. **No phone numbers, names, emails or GPS** |
| Retention | Delete inactive records after **90 days** without an alert interaction or successful push. Until the retention job ships, run the manual query/drill monthly |
| Legal basis | Paraguay **Ley 7593/2025** (data protection): purpose limitation, data minimisation, deletion on request |
| Deletion | `/stop` in Telegram, the in-app unsubscribe action, or an operator delete by `dept_id`/endpoint; log the deletion without the secret material |
| Backups | Encrypted, same retention, never copied to a workstation or a public bucket |

Telegram chat ids are pseudonymous numeric identifiers, not phone numbers. Do not join them
with any user directory. Push endpoints are capability URLs: treat them as secrets.

---

## 6. Delivery rules

| Rule | Value | Source |
|---|---|---|
| Minimum level to notify | `amarillo` (rank ≥ 2); `informativo` never pushes | `notifier::should_notify` |
| Hazards | `severe_wind`, `torrential_rain`; `compound` matches either | `config.yml` scope |
| Quiet hours | `23:00–06:00` America/Asuncion; **rojo bypasses** | `config.yml` / subscriber preference |
| Daily cap | Max **4** digests per chat per day (`ARA_DIGEST_MAX_PER_DAY`); rojo bypasses | `DigestGate` |
| Anti-spam gap | **30 min** between digests for new areas (`ARA_DIGEST_MIN_GAP_MIN`) | `DigestGate` |
| Repeat policy | Persistent alerts are **not** re-sent; only new event or escalation | `DigestGate` |
| Broadcast threshold | Channel receives `naranja`/`rojo` only (`ARA_CHANNEL_MIN_LEVEL`) | `DigestGate` |
| Hysteresis | **20 min**; escalation notifies immediately | `config.yml`, `AlertStateTracker` |
| Idempotency key | `alert_id + channel + target` | dispatcher contract |
| Two triggers | Required for naranja/rojo | `require_two_sources: true` |

Retries and error handling (target contract; verify against the deployed build):

| Response | Action |
|---|---|
| Telegram `429` | Read `parameters.retry_after`, wait that many seconds (cap 30 s), retry up to 3 times with backoff (2 s → 8 s → 30 s) |
| Telegram `5xx` / network error | Retry up to 3 times, then drop the message and increment the failure counter |
| Telegram `400 chat not found` / `403 bot was blocked` | No retry; mark the target invalid, alert the operator |
| Web Push `404` / `410` | Subscription is gone: prune permanently, no retry |
| Web Push `429` | Honour `Retry-After`, retry once, then drop and count |
| Web Push `5xx` / timeout | Retry up to 3 times, then keep the subscription for the next cycle |
| Kill switch active | Zero sends, zero retries, return early |

Never re-send a message that was already acknowledged. Never retry a `4xx` that is not `429`.

---

## 7. Operational checks

| Check | How | Healthy signal |
|---|---|---|
| Channel status | `curl -sS https://www.ara-alert.com/api/notifications/status \| jq` | `shadow_mode: true`, `telegram_configured: true`, `web_push_vapid_configured: true`, `web_push_subscribers_session` plausible |
| VAPID key | `GET /api/push/vapid-key` | `configured: true`, `public_key` present |
| Test dispatch | `POST /api/notifications/dispatch` with `Authorization: Bearer $ARA_ADMIN_TOKEN` | Counters increase; message only in shadow chat while shadow mode is on |
| Telegram hook | `getWebhookInfo` | `pending_update_count: 0`, no recent `last_error_message` |
| Service logs | `journalctl -u clima-server -f` (or the systemd unit used by the host) | Dispatch summaries, no repeated 4xx/5xx, no panic |
| Push worker | worker exits `0` and prints `{"status":200,"ok":true,"gone":false}` | Non-zero exit means key/credential error |

Metrics to watch during a season:

- Dispatch success rate per channel (target ≥ 95% in shadow tests).
- Telegram `429` count and `retry_after` spikes (a storm signal, not a bug).
- Web Push `404`/`410` churn (a spike means key rotation or a service-worker regression).
- `web_push_subscribers_session` trend (silent loss of subscriptions is a delivery outage).
- Webhook `pending_update_count` and `last_error_date`.
- Alerts evaluated vs dispatched after hysteresis (a large gap is expected; it means the
  anti-fatigue rules are working).

---

## 8. Costs and limits

| Item | Cost | Limit / note |
|---|---|---|
| Telegram Bot API | **Free** | ~30 messages/second globally across the bot, ~1 message/second per chat, 4096 characters per message (1024 for captions), ~20 messages/minute per group |
| Telegram channels | **Free** | Bots must be admins; one post per alert transition |
| Web Push (VAPID) | **Free** | No per-message fee; browser push services rate-limit abusively and may return `429`; payload is encrypted end-to-end |
| VPS / bandwidth | Already budgeted | Cap per `config.yml` `budget_usd_month: 0`; best-effort, no SLA |
| SMS / WhatsApp / cell broadcast | **Not purchased** | Requires provider and/or CBE-CBC agreement; out of scope for Phase 0 |

No paid tier, no credit card, no APC. If a provider starts charging, stop and re-open the
budget decision.

---

## 9. Incident playbook

### 9.1 Bot token revoked or leaked

Symptoms: `getMe`/`setWebhook` return `401 Unauthorized`; dispatches stop; `telegram_sent: 0`.

1. BotFather → `/revoke`, generate a new token.
2. Update `TELEGRAM_BOT_TOKEN`, restart, re-run `setWebhook` with the secret.
3. Verify `getWebhookInfo` and a shadow-chat test.
4. If the token was public: rotate `TELEGRAM_WEBHOOK_SECRET` and `ARA_ADMIN_TOKEN` too, review
   the access logs, and open a SEV2/SEV1 record per `docs/RUNBOOK.md`.

### 9.2 Webhook down

Symptoms: `pending_update_count` grows, `last_error_message` shows timeouts or `5xx`.

1. `curl -I https://www.ara-alert.com/api/telegram/webhook` — must be HTTPS and reachable.
2. Check the reverse proxy/TLS certificate and the service (`systemctl status`).
3. Re-run `setWebhook` (idempotent) and confirm `pending_update_count: 0`.
4. If the outage is longer than one hour, announce on the status page that the bot is
   read-only; keep the broadcast channels working.

### 9.3 Rate-limit (429) storm

1. Pause automatic dispatch (`ARA_KILL_SWITCH=1` stops everything; prefer disabling the
   scheduler or setting `delivery.enabled: false` if available).
2. Inspect `retry_after` values; reduce fan-out to the highest-severity departments only.
3. Resume with one channel, then add channels one by one while watching 429 counts.
4. Never loop on `sendMessage`; a 429 loop can get the bot throttled for hours.

### 9.4 Push `404`/`410` spike

1. Expected for old devices: pruning is correct, no action.
2. If the spike follows a deploy, check that `VAPID_PUBLIC_KEY` did not change (key rotation
   invalidates every subscription).
3. Verify `sw.js` still handles `push` and `notificationclick`.
4. Ask affected users to re-enable notifications; the app must show the button again.

### 9.5 Wrong or duplicate alert

1. `ARA_KILL_SWITCH=1`, `SHADOW_MODE=true`, restart.
2. Delete the offending Telegram messages from the channels (bots can delete their own posts
   within 48 h) and publish an explicit correction.
3. Open a SEV1 record; do not resume until the science lead and institutional liaison sign off.

---

## 10. Rollback

Fastest safe rollback, in order:

1. **Kill switch:** set `SHADOW_MODE=true` and `ARA_KILL_SWITCH=1` in the environment file,
   restart the service. Feeds go empty; no sends.
2. **Remove credentials:** unset `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHANNELS`, `TELEGRAM_CHAT_ID`,
   `VAPID_PUBLIC_KEY`, `VAPID_PRIVATE_KEY`, and set `ARA_PUSH_SHADOW=0`, restart.
   The channels report `configured: false` and fail silent.
3. **Delete the webhook** so Telegram stops queueing updates:

   ```bash
   curl -sS "https://api.telegram.org/bot${TELEGRAM_BOT_TOKEN}/deleteWebhook?drop_pending_updates=true" | jq
   ```

4. **Revoke the bot** in BotFather if the token may be compromised.
5. **Preserve evidence:** copy the environment file metadata (not the secrets), logs and
   dispatch counters to the incident record.
6. **Restore** only after a written all-clear: re-add keys, `setWebhook`, shadow test, then
   re-enable public delivery by clearing the kill switch and (only if the gates are signed)
   setting `SHADOW_MODE=false`.

Test this rollback monthly and before every convective season. A rollback that has never been
executed is not a rollback.
