#!/usr/bin/env bash
# setup_vps_ingest_cron.sh — install continuous ingestion, Python nowcast artifact
# refresh and WRF-SMN refresh cron jobs on the production VPS.
#
# Usage:
#   bash scripts/setup_vps_ingest_cron.sh
#   ARA_VPS_HOST=root@1.2.3.4 bash scripts/setup_vps_ingest_cron.sh
set -euo pipefail

HOST="${ARA_VPS_HOST:-root@169.58.171.22}"
CONTAINER="${ARA_CONTAINER:-ara-alert-api}"

ssh -o BatchMode=yes "$HOST" env CONTAINER="$CONTAINER" bash -s <<'REMOTE'
set -euo pipefail
mkdir -p /opt/ara-alert /var/log

cat <<EOF >/opt/ara-alert/ingest_tick.sh
#!/usr/bin/env bash
set -euo pipefail
LOCK=/run/ara-ingest.lock
LOG=/var/log/ara-ingest.log

# Keep log bounded (~2 MB)
if [ -f "\$LOG" ] && [ "\$(wc -c < "\$LOG")" -gt 2097152 ]; then
  tail -n 500 "\$LOG" > "\$LOG.tmp" && mv "\$LOG.tmp" "\$LOG"
fi

exec 9>"\$LOCK"
if ! flock -n 9; then
  exit 0
fi

echo "[\$(date -u '+%Y-%m-%dT%H:%M:%SZ')] starting clima-ingest --once" >> "\$LOG"
docker exec "$CONTAINER" clima-ingest --once >> "\$LOG" 2>&1
echo "[\$(date -u '+%Y-%m-%dT%H:%M:%SZ')] finished clima-ingest --once" >> "\$LOG"
EOF
chmod +x /opt/ara-alert/ingest_tick.sh

# Refresh Python-built nowcast/verification artifacts every 10 min, two
# minutes after ingest (staged writes; old artifacts survive failures).
cat <<'EOF' >/opt/ara-alert/nowcast_tick.sh
#!/usr/bin/env bash
set -euo pipefail
LOG=/var/log/ara-nowcast.log
if [ -f "$LOG" ] && [ "$(wc -c < "$LOG")" -gt 2097152 ]; then
  tail -n 500 "$LOG" > "$LOG.tmp" && mv "$LOG.tmp" "$LOG"
fi
exec 9>/run/ara-nowcast.lock
if ! flock -n 9; then
  exit 0
fi
echo "[$(date -u '+%Y-%m-%dT%H:%M:%SZ')] starting nowcast refresh" >> "$LOG"
/opt/ara-alert/scripts/refresh_nowcast_artifacts.sh >> "$LOG" 2>&1 || echo "nowcast refresh failed" >> "$LOG"
echo "[$(date -u '+%Y-%m-%dT%H:%M:%SZ')] finished nowcast refresh" >> "$LOG"
EOF
chmod +x /opt/ara-alert/nowcast_tick.sh

# Check hourly for WRF-SMN after a matching GFS 00/12Z cycle; the wrapper
# skips until the GFS cycle matches and only fetches once per cycle.
cat <<'EOF' >/opt/ara-alert/wrf_tick.sh
#!/usr/bin/env bash
set -euo pipefail
LOG=/var/log/ara-wrf.log
if [ -f "$LOG" ] && [ "$(wc -c < "$LOG")" -gt 1048576 ]; then
  tail -n 300 "$LOG" > "$LOG.tmp" && mv "$LOG.tmp" "$LOG"
fi
exec 9>/run/ara-wrf.lock
if ! flock -n 9; then
  exit 0
fi
echo "[$(date -u '+%Y-%m-%dT%H:%M:%SZ')] starting WRF-SMN refresh" >> "$LOG"
/opt/ara-alert/scripts/refresh_wrf_smn.sh >> "$LOG" 2>&1 || echo "WRF-SMN refresh failed" >> "$LOG"
echo "[$(date -u '+%Y-%m-%dT%H:%M:%SZ')] finished WRF-SMN refresh" >> "$LOG"
EOF
chmod +x /opt/ara-alert/wrf_tick.sh

TMP_CRON="$(mktemp)"
(crontab -l 2>/dev/null | grep -v '/opt/ara-alert/ingest_tick.sh' | grep -v '/opt/ara-alert/nowcast_tick.sh' | grep -v '/opt/ara-alert/wrf_tick.sh' || true) > "$TMP_CRON"
echo "*/10 * * * * /opt/ara-alert/ingest_tick.sh" >> "$TMP_CRON"
echo "2,12,22,32,42,52 * * * * /opt/ara-alert/nowcast_tick.sh" >> "$TMP_CRON"
echo "10 * * * * /opt/ara-alert/wrf_tick.sh" >> "$TMP_CRON"
crontab "$TMP_CRON"
rm -f "$TMP_CRON"

echo "Installed cron:"
crontab -l
REMOTE
