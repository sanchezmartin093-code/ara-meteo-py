#!/usr/bin/env bash
# Refresh the live artifacts consumed by clima-server.
#
# The public server image is a pure Rust reader. This wrapper runs the R
# fetchers in the rocker/geospatial image and writes into the same archive
# root that the server reads (`ARA_ARCHIVE_DIR`).
#
# Usage:
#   scripts/refresh_live_artifacts.sh goes-live
#   scripts/refresh_live_artifacts.sh goes-products
#   scripts/refresh_live_artifacts.sh nwp
#   scripts/refresh_live_artifacts.sh all
#
# Environment:
#   ARA_ARCHIVE_DIR   default /var/lib/ara-alert/archive
#   ARA_REPO_DIR      default /opt/ara-alert
#   ARA_R_IMAGE       default ara-r-geo:4.6.2 (rocker/geospatial + curl)
#   ARA_RESTART_SERVER default 1 (restart the API after an NWP refresh)
set -euo pipefail

MODE="${1:-all}"
ARCHIVE="${ARA_ARCHIVE_DIR:-/var/lib/ara-alert/archive}"
REPO="${ARA_REPO_DIR:-/opt/ara-alert}"
IMAGE="${ARA_R_IMAGE:-ara-r-geo:4.6.2}"
RESTART="${ARA_RESTART_SERVER:-1}"

mkdir -p "${ARCHIVE}/nwp/ecmwf_open" "${ARCHIVE}/goes/products"

run_r() {
  docker run --rm --user root \
    -e HOME=/tmp \
    -e GEFS_MEMBERS="${GEFS_MEMBERS:-31}" \
    -e GEFS_HOURS="${GEFS_HOURS:-0,3,6,9,12,15,18,21,24,27,30}" \
    -v "${REPO}:/work:ro" \
    -v "${ARCHIVE}:/archive" \
    -w /work \
    "${IMAGE}" "$@"
}

case "${MODE}" in
  goes-live)
    run_r Rscript scripts/fetch_goes_live.R /archive/goes
    ;;
  goes-products)
    run_r Rscript scripts/fetch_goes_products.R \
      --out-dir /archive/goes \
      --products-dir /archive/goes/products
    # Observed cloud motion from the two newest archived C13 frames. It is
    # read by the nowcast pipeline every 10 min; a failure leaves the previous
    # artifact in place and is visible in the systemd journal.
    run_r Rscript scripts/nowcast_optical_flow.R \
      --dir /archive/goes \
      --out /archive/goes/goes19_motion_latest.json
    ;;
  nwp)
    run_r Rscript scripts/fetch_nwp_gfs.R /archive/nwp/gfs_live_latest.json
    run_r Rscript scripts/fetch_nwp_gefs.R /archive/nwp/gefs_live_latest.json
    # IFS Open Data lags the GFS cycle by one 6-hour run at our refresh times.
    # Leads 6,9,12 align with GFS base +0/+3/+6 (or +6/+9/+12 when same-cycle)
    # and provide the previous 3-hour lead for accumulation differencing.
    # Fetching extras 15/18 doubled partial-fetch failures without adding a
    # usable base lead at the normal refresh times.
    run_r Rscript scripts/fetch_nwp_ecmwf_open.R \
      --fetch --leads 6,9,12 \
      --out /archive/nwp/ecmwf_open_latest.json \
      --archive-dir /archive/nwp/ecmwf_open
    # WRF-SMN is refreshed by scripts/refresh_wrf_smn.sh (wrf_tick cron) once
    # per matching GFS 00/12Z cycle, so it is not duplicated here.
    ;;
  all)
    "${0}" goes-live
    "${0}" goes-products
    "${0}" nwp
    ;;
  *)
    echo "Usage: $0 {goes-live|goes-products|nwp|all}" >&2
    exit 2
    ;;
esac

chown -R ara-alert:ara-alert "${ARCHIVE}/nwp" "${ARCHIVE}/goes" 2>/dev/null || true

if [[ "${MODE}" == "nwp" || "${MODE}" == "all" ]] && [[ "${RESTART}" == "1" ]]; then
  docker restart ara-alert-api >/dev/null
fi
