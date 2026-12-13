# Service level objectives (best effort, published for honesty)

**Status:** targets, not yet a measured SLA. The project is a single-VPS,
best-effort service in shadow mode. These numbers are the contract we are willing
to publish; they must be measured before any public-alert claim.

## 1. Objectives

| Dimension | Target | Measurement |
|---|---|---|
| API availability (`/health`, `/api/mvp_hourly.json`) | ≥ 99.0% monthly | external probe every 5 min, Uptime Kuma |
| Forecast freshness | ≤ 20 min since last successful ingest | `meta.generated_utc` vs now |
| GFS/GEFS refresh | ≤ 8 h since cycle | source `last_ok_utc` |
| GOES C13/GLM refresh | ≤ 30 min | source `last_ok_utc` |
| Surface station refresh | ≤ 30 min | source `last_ok_utc` |
| Alert decision latency | ≤ 60 s from data to API | logged timestamps |
| Archive completeness | ≥ 90% of 10-min slots | `make shadow-status` |
| Kill switch | tested before each season | `ARA_KILL_SWITCH=1` drill |

## 2. What is not promised

- No 24/7 on-call until a host institution staffs it.
- No SMS/WhatsApp delivery guarantee.
- No life-safety guarantee; DMH-DINAC remains the authority.
- No sub-10-minute forecast latency claim.

## 3. Degraded modes

- If GFS is stale, the API reports `data_mode=degraded` and does not promote the
  forecast to an alert.
- If GOES is stale, satellite-dependent fields are neutral, not zero.
- If the pressure network is below 70%, the wake-low detector returns
  `insufficient_data`, never “no alert”.
- If the kill switch is active, no notification is sent.

## 4. Measurement

```bash
make healthcheck        # local API check
make monitor            # external freshness monitor
make shadow-status      # archive coverage
```

The monthly report must include: uptime, p95 latency, stale-source minutes,
archive coverage, and every incident with duration and cause. Publish negative
months too; the credibility of the service depends on it.

## 5. Readiness link

This document satisfies the **method** for `slo_published`, but the readiness
flag stays `false` until at least one month of measurements is published.
