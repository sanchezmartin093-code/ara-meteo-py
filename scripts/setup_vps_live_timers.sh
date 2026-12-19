#!/usr/bin/env bash
# Install/repair the systemd timers that refresh GOES/NWP inputs with the
# ara-r-geo image on the production VPS.
#
# Usage:
#   bash scripts/setup_vps_live_timers.sh
#   ARA_VPS_HOST=root@1.2.3.4 bash scripts/setup_vps_live_timers.sh
set -euo pipefail

HOST="${ARA_VPS_HOST:-root@169.58.171.22}"

ssh -o BatchMode=yes "$HOST" bash -s <<'REMOTE'
set -euo pipefail

cat >/etc/systemd/system/ara-live-goes.timer <<'EOF'
[Unit]
Description=Refresh Ara Alert GOES-19 live artifacts every 10 minutes

[Timer]
OnBootSec=3min
OnUnitActiveSec=10min
RandomizedDelaySec=60
Persistent=true

[Install]
WantedBy=timers.target
EOF

cat >/etc/systemd/system/ara-live-goes-products.timer <<'EOF'
[Unit]
Description=Refresh Ara Alert GOES-19 quantitative products every 10 minutes

[Timer]
OnBootSec=4min
OnCalendar=*:0/10
RandomizedDelaySec=45
Persistent=true

[Install]
WantedBy=timers.target
EOF

# Remove the old 30-min override; the base timer now uses *:0/10.
rm -rf /etc/systemd/system/ara-live-goes-products.timer.d

cat >/etc/systemd/system/ara-live-nwp.timer <<'EOF'
[Unit]
Description=Refresh Ara Alert NWP artifacts after GFS/GEFS cycles

[Timer]
OnCalendar=*-*-* 05,11,17,23:15:00 UTC
RandomizedDelaySec=300
Persistent=true

[Install]
WantedBy=timers.target
EOF

# Older hosts used a drop-in at 45 min past the cycle hour; remove it so the
# base C+5:15 schedule actually takes effect.
rm -rf /etc/systemd/system/ara-live-nwp.timer.d

# Ensure services exist (idempotent; ExecStart points at the host script).
for spec in \
  "ara-live-goes|Refresh Ara Alert GOES-19 live IR/GLM artifacts|goes-live|15min" \
  "ara-live-goes-products|Refresh Ara Alert quantitative GOES-19 products + optical flow|goes-products|30min" \
  "ara-live-nwp|Refresh Ara Alert GFS/GEFS/ECMWF artifacts|nwp|45min"
do
  IFS='|' read -r name desc mode timeout <<<"$spec"
  cat >"/etc/systemd/system/${name}.service" <<EOF
[Unit]
Description=${desc}
Wants=docker.service
After=docker.service

[Service]
Type=oneshot
ExecStart=/opt/ara-alert/scripts/refresh_live_artifacts.sh ${mode}
TimeoutStartSec=${timeout}
Nice=10

[Install]
WantedBy=multi-user.target
EOF
done

systemctl daemon-reload
systemctl enable --now ara-live-goes.timer ara-live-goes-products.timer ara-live-nwp.timer >/dev/null
systemctl restart ara-live-goes.timer ara-live-goes-products.timer ara-live-nwp.timer
systemctl list-timers ara-live-goes.timer ara-live-goes-products.timer ara-live-nwp.timer --no-pager
REMOTE
