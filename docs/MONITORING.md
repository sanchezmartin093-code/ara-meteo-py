# Source monitoring — external freshness checks

**Status:** operational helper for Phase 0/1 (shadow/read-only). It detects
degradation; it does not decide alerts.
**Script:** [`scripts/monitor_sources.py`](../scripts/monitor_sources.py)
**Authority:** DMH-DINAC. Ára Alert is **NO OFICIAL DMH**.
**Related:** [`RUNBOOK.md`](RUNBOOK.md), [`GOES_PRODUCTS.md`](GOES_PRODUCTS.md),
[`ECMWF_OPEN_DATA.md`](ECMWF_OPEN_DATA.md).

`monitor_sources.py` is a read-only, secret-free probe for cron or Uptime Kuma. It
queries the local API, compares source timestamps with explicit freshness limits and
prints a JSON report and an exit code. It does **not** replace the runbook: the runbook
says what to do, this monitor only says whether a source is fresh, stale, missing or
unknown.

## 1. What it checks

| Check | Endpoint | Timestamp | Default limit | Severity on breach |
|---|---|---|---|---:|
| Service health | `/health` | `status`, `kill_switch` | must be `ok`, kill switch off | critical |
| GFS 0.25° report | `/api/sources` | `nwp_gfs.last_ok_utc` | 8 h | warning |
| GEFS 0.25° report | `/api/sources` | `nwp_gefs.last_ok_utc` | 8 h | warning |
| GOES products | `/api/goes/products.json` | `frame_utc` | 40 min | warning |
| GOES numeric grid | `/api/goes/numeric.json` | `frame_utc` | 40 min | warning |
| ECMWF Open Data probe | `/api/nwp/ecmwf.json` | `cycle_utc` | 24 h | warning |
| Wake-low detector | `/health` or `/api/stations/live` | `wake_low_status` | `insufficient_data` | warning |

The wake-low status is read from `/health` when that field is exposed; otherwise the
monitor makes one supplemental GET to `/api/stations/live`. That supplemental probe is
optional: if it is unavailable the monitor emits a warning and never a critical failure.

The five API endpoints are required probes. A network error, non-2xx response or invalid
JSON on any of them is critical because the monitor cannot assess that source at all.

All findings are warnings or criticals; there is no "assume fresh" path. A missing
timestamp, a `pending` stub or an absent source entry produces `unknown` or `missing`,
never a fabricated `stale` or `fresh` state.

## 2. Severity model

### Critical

- A required endpoint is unreachable, returns a non-2xx status or returns invalid JSON.
- `/health` reports `status` other than `ok`, or omits it.
- `/health` reports `kill_switch: true`.
- A required artifact payload has no `status` field or an invalid timestamp.

A critical failure always exits `1`, with or without `--strict`.

### Warning / degraded

- GFS or GEFS `last_ok_utc` is older than 8 h, or the source is `degraded`, `stale`,
  `frozen_case`, `pending` or unrecognised.
- GOES products or numeric `frame_utc` is older than 40 min.
- GOES status is `partial`, `pending` or `unavailable`.
- ECMWF `cycle_utc` is older than 24 h, or the probe reports `no_cycles_found`,
  `network_unavailable`, `probe_decode_failed`, `probe_manifest_only` or `pending`.
- A timestamp is missing, so freshness cannot be assessed.
- A source entry is absent from `/api/sources`.
- `wake_low_status = insufficient_data`. This is explicitly a warning, not a failure:
  it means the detector could not be evaluated, not that conditions are calm.
- A timestamp is more than 5 min in the future (clock-skew suspicion).

Warnings exit `2` by default and `1` with `--strict`.

### ECMWF note

ECMWF Open Data is a probe, not a wired alert input (`RUNBOOK.md` §4.5). Its content
findings are warnings even when the cycle is old. Only a broken HTTP/JSON probe is
critical. Do not promote ECMWF to operational use because this monitor says it is fresh.

## 3. Exit codes

| Code | Meaning | Typical cause |
|---:|---|---|
| `0` | Healthy | Every check is `ok`. |
| `1` | Critical, or degraded with `--strict` | Probe/JSON failure, unhealthy `/health`, kill switch, or any warning when `--strict` is set. |
| `2` | Degraded without `--strict` | Stale/missing/partial/unknown source, wake-low `insufficient_data`. Also used by `argparse` for invalid flags. |
| `3` | Internal monitor error | Unexpected exception in the monitor itself. |

If your scheduler or Uptime Kuma only treats exit `1` as failure, use `--strict`.
If it treats any non-zero exit as failure, the default already surfaces warnings as
exit `2`.

## 4. Usage

```bash
# Human-readable output, local server
python3 scripts/monitor_sources.py

# Explicit base URL and timeout
python3 scripts/monitor_sources.py --base-url http://127.0.0.1:8766 --timeout 10

# One-line JSON for logs and automation
python3 scripts/monitor_sources.py --json

# Treat any degradation as a failure
python3 scripts/monitor_sources.py --strict

# Print the plan without touching the network (exit 0)
python3 scripts/monitor_sources.py --dry-run

# Simulated responses, no network
python3 scripts/monitor_sources.py --selftest
```

Thresholds can be tightened without editing code:

```bash
python3 scripts/monitor_sources.py \
  --gfs-max-age-hours 8 \
  --gefs-max-age-hours 8 \
  --goes-max-age-minutes 40 \
  --ecmwf-max-age-hours 24
```

The runbook uses a stricter 20 min operational latency for satellite data. This external
monitor defaults to 40 min as a coarse gate; if it is the primary satellite freshness
alarm, run `--goes-max-age-minutes 20` instead of relaxing the runbook threshold.

`--json` prints exactly one JSON object on one line, so it can be appended to a JSONL
log. `--dry-run` is offline by design: it shows the endpoints, timeout and thresholds and
exits `0`; it does not prove that the API is reachable. Use `--selftest` to exercise the
evaluation logic, not to test a deployment.

## 5. Cron

Run every 5 min with an absolute path. Keep logs outside Git and rotate them with
`logrotate` or your platform's log service.

```cron
*/5 * * * * cd /srv/ara-meteo-py && /usr/bin/python3 scripts/monitor_sources.py --base-url http://127.0.0.1:8766 --timeout 10 --strict --json >> /var/log/ara-monitor/sources.jsonl 2>&1
```

To log a local alert when the monitor is non-zero:

```cron
*/5 * * * * cd /srv/ara-meteo-py && /usr/bin/python3 scripts/monitor_sources.py --strict --json > /var/log/ara-monitor/sources.jsonl 2>&1 || /usr/bin/logger -t ara-monitor "source monitor degraded; see /var/log/ara-monitor/sources.jsonl"
```

Notes:

- The monitor uses UTC internally; the host `TZ` does not change the reported ages.
- A run makes at most six sequential GETs (five required plus the optional stations
  probe), so `--timeout 10` bounds a run at about 60 s.
- There are no retries. A transient failure is reported; the next cron run retries.
- Do not put credentials in the URL. The script rejects `user:password@host` URLs.

## 6. Uptime Kuma

Uptime Kuma cannot evaluate timestamp arithmetic by itself. Use it in one of two ways.

### 6.1 Liveness only (simple)

Create an HTTP(s) monitor for the public or local `/health` endpoint, expected status
`200`. This detects that the API is up, but not that GFS, GOES or ECMWF are fresh. Pair it
with the cron job above if freshness matters.

### 6.2 Push monitor fed by cron (recommended for freshness)

Create a **Push** monitor in Uptime Kuma and copy its push URL. The URL contains a token;
store it in the crontab or a root-only environment file outside the repository. The
monitor script never reads or prints that token.

```cron
*/5 * * * * cd /srv/ara-meteo-py && /usr/bin/python3 scripts/monitor_sources.py --strict --json > /var/log/ara-monitor/sources.jsonl 2>&1; rc=$?; if [ "$rc" -eq 0 ]; then state=up; msg=healthy; else state=down; msg="exit_$rc"; fi; /usr/bin/curl -fsS -m 10 -G "https://<KUMA_HOST>/api/push/<PUSH_TOKEN>" --data-urlencode "status=$state" --data-urlencode "msg=$msg" >/dev/null
```

With `--strict`, a stale or missing source marks the push monitor down. The detailed
JSON remains in the log file; the push carries only `up`/`down` and the exit code, so no
secret or source payload leaves the host.

If you prefer not to put the token in the crontab, source a `600`-permission file:

```cron
*/5 * * * * . /etc/ara-monitor.env && cd /srv/ara-meteo-py && /usr/bin/python3 scripts/monitor_sources.py --strict --json > /var/log/ara-monitor/sources.jsonl 2>&1; rc=$?; if [ "$rc" -eq 0 ]; then state=up; else state=down; fi; /usr/bin/curl -fsS -m 10 -G "$KUMA_PUSH_URL" --data-urlencode "status=$state" --data-urlencode "msg=exit_$rc" >/dev/null
```

`/etc/ara-monitor.env` holds `KUMA_PUSH_URL=...` and must not be committed. The monitor
itself remains secret-free.

## 7. Output contract

A JSON run has this shape (abridged):

```json
{
  "monitor": "ara-alert-source-monitor",
  "schema_version": 1,
  "generated_utc": "2026-12-12T03:00:00Z",
  "base_url": "http://127.0.0.1:8766",
  "timeout_seconds": 10.0,
  "thresholds": {
    "nwp_gfs_max_age_hours": 8.0,
    "nwp_gefs_max_age_hours": 8.0,
    "goes_max_age_minutes": 40.0,
    "ecmwf_max_age_hours": 24.0
  },
  "summary": {
    "ok": false,
    "status": "degraded",
    "critical": 0,
    "warnings": 1,
    "checks": 11
  },
  "checks": [
    {
      "check": "goes_products.freshness",
      "level": "warning",
      "state": "stale",
      "endpoint": "/api/goes/products.json",
      "detail": "GOES products frame_utc: age 45.0 min > 40.0 min",
      "timestamp_utc": "2026-12-12T02:15:00Z",
      "age_minutes": 45.0,
      "max_age_minutes": 40.0
    }
  ]
}
```

`level` is `ok`, `warning` or `critical`. `state` adds the reason: `ok`, `stale`,
`missing`, `unavailable`, `partial`, `frozen`, `degraded`, `unknown`, `invalid` or
`error`. Consumers should key on `summary.status` and `summary.ok`; the individual
checks are diagnostic detail.

## 8. Security and privacy

- Read-only: only HTTP `GET`; no `POST`, no cookies, no `Authorization` header.
- No tokens, API keys or environment secrets are read by the script.
- URLs containing `user:password@` are rejected.
- Only status fields, identifiers and timestamps are extracted. The raw payloads are
  not copied into the report, so station metadata or subscriber data cannot leak.
- The output contains no personal data. The Uptime Kuma push token, when used, lives
  outside the repository in the scheduler configuration.
- The monitor does not call NOMADS, NOAA S3 or ECMWF directly; it reads the local API,
  which is the intended public surface.

## 9. Relationship to the runbook and other gates

This monitor is an **external freshness alarm**, not an operations manual and not a
correctness gate.

| Tool | Answers | Does not answer |
|---|---|---|
| `monitor_sources.py` | Are the local API and selected source timestamps fresh? | What to do, why data are missing, whether an alert is correct. |
| [`RUNBOOK.md`](RUNBOOK.md) | What to do when a source is stale, degraded or stopped. | Whether a source is currently fresh. |
| `make healthcheck` | Is the public site/API/feed/CAP surface healthy? | Source age or archive integrity. |
| `make data-check` | Are archive schema, duplicates, gaps, freshness and hashes valid? | Schema drift in the live API or external reachability. |
| `make audit` | Do tests, hashes, SEO and offline self-tests pass? | Live source availability. |

When a check is stale, follow `RUNBOOK.md` §4 for the specific source and §5 for incident
severity. Do not lower thresholds, edit JSON by hand or treat this monitor's green
status as proof that an alert decision is valid. A green monitor does not exercise the
kill switch, delivery channels, CAP 1.2 validation or model calibration.

## 10. Troubleshooting

| Symptom | Likely cause | Action |
|---|---|---|
| `health.fetch` critical, connection refused | API not running, wrong `--base-url` or port. | Start the service; confirm `curl http://127.0.0.1:8766/health`. |
| `invalid JSON` | Wrong base path, SPA fallback or a proxy returning HTML. | Check the URL and reverse proxy; the API must return JSON. |
| `goes_*.status: missing` | The artifact has not been generated; the endpoint returns a `pending` stub. | Follow `RUNBOOK.md` §4.3; do not treat it as "no clouds". |
| `sources.*.freshness: unknown` | `/api/sources` has no `last_ok_utc` yet. | Check the ingest cycle; the monitor will not invent a stale age. |
| `wake_low.status` warning | `insufficient_data` or stations endpoint unavailable. | Check the pressure network and `/api/stations/live`; read it as "not evaluable". |
| Timestamp in the future | Clock skew between hosts. | Check NTP on the API host and the data producer. |
| ECMWF warning only | Probe is not wired or the cycle is old. | No alert impact while ECMWF is a probe; see §4.5 of the runbook. |

## 11. Verification

Before deploying a change to this script:

```bash
python3 -m py_compile scripts/monitor_sources.py
python3 scripts/monitor_sources.py --selftest
python3 scripts/monitor_sources.py --dry-run
```

`--selftest` covers 13 simulated scenarios, including healthy, stale, missing, pending,
unhealthy `/health`, missing source entries, invalid JSON, future timestamps, kill switch,
wake-low `insufficient_data` and the dry-run plan. It performs no network access.
