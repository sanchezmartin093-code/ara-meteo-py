# Deploying the Rust backend on the VPS

`https://api.ara-alert.com` is served by the `ara-alert-api` container on the
Contabo VPS (`vmi3505766`). The PWA is served by Cloudflare Pages; the JSON API,
the reports endpoint and the archive live in this container.

## 1. How the image is built

| Step | Where | Trigger |
| :--- | :--- | :--- |
| Nix build (`clima-server`, web, push worker) and `docker push ghcr.io/.../ara-alert:latest` | `.github/workflows/nix-build.yml` | push to `main` touching `crates/**`, `web/**`, `Cargo.*`, `flake.*` |
| Static PWA deploy | `.github/workflows/deploy-cloudflare.yml` | push to `main` touching `web/**` |

The image is **not** pulled automatically. A code change reaches production only
after the container is recreated.

## 2. How to deploy

```bash
make deploy-vps-dry     # prints the container plan and env variable names
make deploy-vps-verify  # only checks the live /health and stations contract
make deploy-vps         # pulls the image, recreates the container, health-checks it
```

Both wrap `scripts/redeploy_vps.sh`:

```bash
bash scripts/redeploy_vps.sh
ARA_VPS_HOST=root@other-host bash scripts/redeploy_vps.sh
bash scripts/redeploy_vps.sh --image ghcr.io/sanchezmartin093-code/ara-alert:latest
```

The script:

1. pulls `ara-alert:latest` from GHCR,
2. reads the running container and reuses its **network mode, bind mounts, restart
   policy and environment** (env values are never printed, only names),
3. stops the current container, renames it to `ara-alert-api-prev` and starts the
   new image,
4. waits for `/health`, checks that `/api/stations/live` carries `api5_mm`, and
5. on failure restarts the previous container and exits non-zero.

Rollback after a successful deploy: the previous image stays tagged locally as
`ara-alert:rollback`.

## 3. Shutdown and downtime

`clima-server` installs its own SIGTERM/SIGINT handler and drains connections
before exiting. This matters because the process is PID 1 inside the container,
where the kernel ignores default-action signals: without the handler `docker stop`
waits the full grace period and then SIGKILLs the server mid-cycle.

## 4. Runtime contract

| Item | Value |
| :--- | :--- |
| Container | `ara-alert-api` |
| Network | `host` |
| Port | `8766` |
| Persistent bind | `/var/lib/ara-alert` → `/var/lib/ara-alert` |
| Nowcast artifacts bind (ro) | `/opt/ara-alert/datos/outputs` → `/app/artifacts` |
| Archive root | `/var/lib/ara-alert/archive` |
| Subscribers | `/var/lib/ara-alert/subscribers.json` |
| Assistant DB (SQLite WAL, 30 days, 0600) | `/var/lib/ara-alert/assistant.sqlite` |
| Legacy assistant JSON (one-time import) | `/var/lib/ara-alert/assistant_sessions.json` |
| Rain archive | `/var/lib/ara-alert/archive/surface/rain_history.json` |
| Restart policy | `unless-stopped` |

## 4.1 AI assistant configuration (host-only secret)

The public chat widget (`/api/assistant/chat`) runs in `clima-server` and calls
OpenCode Go server-side. The API key never ships in the image or the browser.
Store the host-only env file before deploying:

```bash
/opt/ara-alert/assistant.env   # chmod 0600, root:root
```

Supported keys (values are override-injected by `scripts/redeploy_vps.sh`;
only key names are printed):

```bash
OPENCODE_API_KEY=oc_...                       # never commit; empty = FAQ fallback
ARA_ASSISTANT_MODEL=deepseek-v4.1-flash
ARA_ASSISTANT_API_URL=https://opencode.ai/inference/go/openai/v1/chat/completions
ARA_ASSISTANT_FALLBACK_API_URL=https://opencode.ai/inference/openai/v1/chat/completions
ARA_ASSISTANT_MAX_TOKENS=320
ARA_ASSISTANT_TIMEOUT_SEC=30
ARA_ASSISTANT_DISABLE_THINKING=1
ARA_ASSISTANT_CONTEXT_MESSAGES=8
ARA_ASSISTANT_DB_PATH=/var/lib/ara-alert/assistant.sqlite
# Optional legacy JSON imported once when the SQLite DB is empty:
# ARA_ASSISTANT_SESSIONS_PATH=/var/lib/ara-alert/assistant_sessions.json
ARA_ASSISTANT_RETENTION_DAYS=30
ARA_ASSISTANT_PER_IP=8
ARA_ASSISTANT_WINDOW_SEC=60
ARA_ASSISTANT_PER_IP_DAILY=60
ARA_ASSISTANT_DAILY_MAX=300
```

The primary route is OpenCode Go (included allowance, $0 extra). If Go returns a
quota/limit/auth/error response and `ARA_ASSISTANT_FALLBACK_API_URL` is set, the
same key is retried once against OpenCode Models (pay-as-you-go balance, currently
~US$0.15/1M input and US$0.60/1M output for `deepseek-v4.1-flash`) with the daily
cap protecting spend. If the key is missing or both routes fail/timed out,
`/api/assistant/chat` answers from the deterministic FAQ fallback (200 with
`source = "faq_fallback"`) and records the exchange in the SQLite DB. Per-IP
minute/day and global daily limits are in memory behind the Pages Function
client-IP header. Prompt-injection, prompt-extraction and official-authority
requests are blocked before the provider call (`source = "guardrail"`); see
`docs/ASSISTANT_GUARDRAILS.md`. Verify with:

```bash
curl -s https://www.ara-alert.com/api/assistant/status | jq
curl -s https://www.ara-alert.com/api/assistant/status | jq '.storage, .guardrails'
```

## 5. Verifying a deploy

```bash
curl -s https://api.ara-alert.com/health | jq
curl -s https://api.ara-alert.com/api/stations/live \
  | jq '{n: .n_stations,
         api5: [.stations[].api5_mm] | map(select(. != null)) | length,
         max_hours: [.stations[].api5_hours] | map(select(. != null)) | max}'
curl -s https://api.ara-alert.com/api/capabilities | jq '.nowcast'
curl -s https://api.ara-alert.com/api/nowcast/shadow-status | jq '.status'
```

`redeploy_vps.sh` automatically mounts `/opt/ara-alert/datos/outputs` read-only at
`/app/artifacts` when that host directory exists, so `/api/nowcast/*` and
`/api/capabilities` resolve in production without baking generated artifacts into
the image. `--verify` checks both the station contract and the artifact contract;
`scripts/healthcheck.py` runs the same post-deploy smoke checks every 30 minutes.

### Scheduled artifact refresh

`scripts/setup_vps_ingest_cron.sh` installs three idempotent host cron jobs
(the duplicate `ingest_tick.sh` was removed; live surface ingest is owned by
`clima-server`'s in-process 10-minute scheduler):

| Schedule (UTC) | Script | Purpose |
|---|---|---|
| `2,12,22,32,42,52 * * * *` | `/opt/ara-alert/nowcast_tick.sh` | Refreshes `nowcast_inputs`, `deterministic_nowcast`, `short_range_ensemble`, `sectoral_impacts`, `p2_readiness`, `shadow_status`, `live_station_verification` and continuous `station_verification` into `/opt/ara-alert/datos/outputs` atomically |
| `10 * * * *` | `/opt/ara-alert/wrf_tick.sh` | Fetches the WRF-SMN f006 artifact once per matching GFS 00/12Z cycle |
| `20 6 * * *` | `/opt/ara-alert/ecmwf_validation_tick.sh` | Rebuilds the tidy METAR archive table and refreshes single-cycle + pooled multi-cycle ECMWF station validation, then `p2_readiness.json` |

The ECMWF validation wrapper is `/opt/ara-alert/scripts/refresh_ecmwf_validation.sh`
(`scripts/refresh_ecmwf_validation.sh`); it uses the same `ara-r-geo` image and
writes bounded logs to `/var/log/ara-ecmwf-validation.log`.

The separate systemd timers `ara-live-goes` (10 min), `ara-live-goes-products`
(10 min, aligned with the ABI cadence) and `ara-live-nwp` (05:15/11:15/17:15/23:15 UTC)
refresh the R-built GOES/NWP inputs from the `ara-r-geo` image.
`scripts/setup_vps_live_timers.sh` installs/repairs those timers with the
10-minute GOES-products override.

The nowcast wrapper uses a lock, staged directory and keeps the previous
artifacts if a step fails. Logs are bounded at `/var/log/ara-nowcast.log`,
`/var/log/ara-wrf.log`, `/var/log/ara-ecmwf-validation.log` and the legacy
`/var/log/ara-ingest.log`.

### Production caveats

- **OMBG:** the public `proxy_ambient.php` is a proxy to Ambient Weather. Rows
  are parsed into the OMBG live station (QNH, gust, rain-rate and rolling rain
  archive) when the newest observation is at most 3 h old. When the upstream
  account is rate-limited (HTTP 429 / empty `[]`) or it serves an old archive
  (e.g. latest row 2026-12-19 01:05 UTC at 11:54 UTC), the server reports
  `ombg_una degraded` rather than labelling stale data live or inventing
  pressure. Recovery depends on the upstream station/key; the server retries
  on the normal ingest cadence.
- **WRF-SMN:** WRF publishes only 00/12 UTC cycles while GFS runs 00/06/12/18;
  the source is intentionally `degraded` on non-matching GFS cycles.
- **SINARAME radar:** returns 403 without token and the radar is out of service;
  `degraded` is the expected state.

`api5_mm` is part of the payload as soon as the new image runs. Its **value** is
`null` until a station has accumulated at least 144 archived 10-minute samples
(24 h). The archive retention is 120 h, so the field fills in on its own; nothing
else needs to be restarted.

## 6. What this deploy activated

- `api5_mm` (5-day antecedent precipitation index, 0.9 daily decay) on every
  station in `/api/stations/live`, plus `api5_hours` (archive span behind it).
- 120 h rain archive retention, persisted to `rain_history.json` after each
  ingest cycle and reloaded on startup.

The frontend already interpolates `api5_mm` by IDW and adjusts curve numbers by
AMC; until the index has 24 h of history it falls back to `rain_24h_mm` with
`api5_status = "fallback_24h"`.

## 7. Notes and limits

- The container has no compose file; its definition is the container itself.
  `redeploy_vps.sh` treats the running container as the source of truth.
- `ARA_WEB_DIR` points inside the image, so the API host also serves whichever web
  build shipped with that image. Cloudflare Pages remains the public site.
- Do not run the script with a `latest` image older than the code you expect:
  check `gh run list --workflow=nix-build.yml --limit 3` first.
