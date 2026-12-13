# Kill-switch drill

**Date:** 2026-12-13 (UTC)  
**Environment:** local `clima-server`, shadow mode, demo payload.  
**Command:**

```bash
ARA_KILL_SWITCH=1 SHADOW_MODE=true PORT=8797 \
  ARA_ARCHIVE_DIR=/tmp/ara_kill_test \
  cargo run -q -p clima-server
```

**Checks:**

```bash
curl -sS http://localhost:8797/api/alerts.json
curl -sS http://localhost:8797/health
```

**Observed:**

- `/api/alerts.json`: `alerts_count: 0`, `alerts: []`, `shadow_mode: true`.
- `/health`: `status: ok`, `kill_switch: true`, `shadow_mode: true`.

**Conclusion:** the kill switch fails closed for the public feed and is visible in
health. This satisfies the `kill_switch_tested` readiness item for the current
build; repeat before each season and after any change to the feed/notifier path.
