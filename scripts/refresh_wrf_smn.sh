#!/usr/bin/env bash
# Refresh the WRF-SMN 4 km precipitation artifact (one lead, ~36 MB).
#
# WRF-SMN only publishes 00/12 UTC cycles, so it is fetched after the matching
# GFS 00/12Z base is present. Default lead is f006: by the time GFS 00Z/12Z is
# loaded (~05:15/17:15 UTC) and the wrapper runs (~06:10/18:10 UTC), f003's valid
# time is already in the past and the server has trimmed that frame. f006 is
# valid at 06Z/18Z and matches the lead-6 frame the server keeps.
# Runs the R fetcher in the existing ara-r-geo container because the host
# serves the API with a shell-less Nix OCI image.
set -euo pipefail

REPO="${ARA_REPO_DIR:-/opt/ara-alert}"
ARCHIVE="${ARA_ARCHIVE_DIR:-/var/lib/ara-alert/archive}"
IMAGE="${ARA_R_IMAGE:-ara-r-geo:4.6.2}"
LEAD="${ARA_WRF_LEAD:-6}"

GFS="$ARCHIVE/nwp/gfs_live_latest.json"
GFS_HOUR="$(python3 - "$GFS" <<'PY'
import json, sys
try:
    print(json.load(open(sys.argv[1]))["cycle_utc"][11:13])
except Exception:
    print("")
PY
)"
if [[ "$GFS_HOUR" != "00" && "$GFS_HOUR" != "12" ]]; then
  echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') WRF-SMN skipped (GFS cycle ${GFS_HOUR:-unknown}Z; need 00/12Z)"
  exit 0
fi

# One fetch per matching GFS cycle: remember the WRF cycle already fetched.
WRF_ART="$ARCHIVE/nwp/wrf_smn_latest.json"
GFS_CYCLE="$(python3 - "$GFS" <<'PY'
import json, sys
try:
    print(json.load(open(sys.argv[1]))["cycle_utc"])
except Exception:
    print("")
PY
)"
EXISTING_CYCLE="$(python3 - "$WRF_ART" <<'PY'
import json, sys
try:
    print(json.load(open(sys.argv[1])).get("cycle_utc") or "")
except Exception:
    print("")
PY
)"
if [[ -n "$GFS_CYCLE" && "$EXISTING_CYCLE" == "$GFS_CYCLE" && -s "$WRF_ART" ]]; then
  echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') WRF-SMN already fetched for cycle $GFS_CYCLE"
  exit 0
fi

docker run --rm --user root \
  -e HOME=/tmp \
  -v "${REPO}:/work:ro" \
  -v "${ARCHIVE}:/archive" \
  -w /work \
  "${IMAGE}" \
  Rscript scripts/fetch_wrf_smn.R \
    --fetch --lead "${LEAD}" --out /archive/nwp/wrf_smn_latest.json

chmod 644 "${ARCHIVE}/nwp/wrf_smn_latest.json" 2>/dev/null || true
echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') WRF-SMN refreshed (GFS ${GFS_HOUR}Z)"
