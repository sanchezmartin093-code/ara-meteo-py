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
    ;;
  nwp)
    run_r Rscript scripts/fetch_nwp_gfs.R /archive/nwp/gfs_live_latest.json
    run_r Rscript scripts/fetch_nwp_gefs.R /archive/nwp/gefs_live_latest.json
    run_r Rscript scripts/fetch_nwp_ecmwf_open.R \
      --fetch --leads 0,3,6 \
      --out /archive/nwp/ecmwf_open_latest.json \
      --archive-dir /archive/nwp/ecmwf_open

    # WRF-SMN only publishes 00/12Z cycles. Fetch it only when GFS is on one of
    # those cycles; otherwise the server correctly rejects the cycle mismatch.
    gfs_cycle_hour="$(python3 - "${ARCHIVE}/nwp/gfs_live_latest.json" <<'PY'
import json, sys
try:
    print(json.load(open(sys.argv[1]))["cycle_utc"][11:13])
except Exception:
    pass
PY
)"
    if [[ "${gfs_cycle_hour}" == "00" || "${gfs_cycle_hour}" == "12" ]]; then
      run_r Rscript scripts/fetch_wrf_smn.R \
        --fetch --lead 3 \
        --out /archive/nwp/wrf_smn_latest.json
    fi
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
