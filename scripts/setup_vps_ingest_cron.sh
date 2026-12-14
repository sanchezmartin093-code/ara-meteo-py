#!/usr/bin/env bash
# setup_vps_ingest_cron.sh — install a continuous 10-minute (24/7, including dawn)
# ingestion cron job on the production VPS using `docker exec ara-alert-api clima-ingest --once`.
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

CRON_LINE="*/10 * * * * /opt/ara-alert/ingest_tick.sh"
(crontab -l 2>/dev/null | grep -v '/opt/ara-alert/ingest_tick.sh' || true; echo "$CRON_LINE") | crontab -

echo "Installed cron:"
crontab -l
REMOTE
