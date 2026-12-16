#!/usr/bin/env bash
# Refresh ECMWF Open Data station validation artifacts from the live archive.
#
# Runs on the VPS host (needs docker + the mounted archive/outputs). It builds a
# tidy METAR table from archived surface reports, validates the latest cycle
# and pools all archived cycles in the rolling ECMWF Open Data directory.
set -euo pipefail

REPO="${ARA_REPO_DIR:-/opt/ara-alert}"
ARCHIVE="${ARA_ARCHIVE_DIR:-/var/lib/ara-alert/archive}"
OUT="${ARA_OUTPUTS_DIR:-$REPO/datos/outputs}"
IMAGE="${ARA_R_IMAGE:-ara-r-geo:4.6.2}"
PY="${ARA_PYTHON_BIN:-python3}"
LOG="${ARA_ECMWF_VALIDATION_LOG:-/var/log/ara-ecmwf-validation.log}"

mkdir -p "$OUT"
if [ -f "$LOG" ] && [ "$(wc -c < "$LOG")" -gt 2097152 ]; then
  tail -n 500 "$LOG" > "$LOG.tmp" && mv "$LOG.tmp" "$LOG"
fi
exec 9>/run/ara-ecmwf-validation.lock
if ! flock -n 9; then
  exit 0
fi

{
  echo "[$(date -u '+%Y-%m-%dT%H:%M:%SZ')] starting ECMWF validation refresh"
  "$PY" "$REPO/scripts/build_metar_tidy_from_archive.py" \
    --dir "$ARCHIVE/surface" --out "$OUT/metar_tidy_archive.csv"
  docker run --rm --user root \
    -v "$REPO:/work:ro" -v "$ARCHIVE:/archive:ro" -v "$OUT:/outputs" \
    -w /work "$IMAGE" \
    Rscript scripts/validate_ecmwf_stations.R --all-cycles \
      --archive-dir /archive/nwp/ecmwf_open \
      --metar /outputs/metar_tidy_archive.csv \
      --out /outputs/ecmwf_station_validation_multicycle.json
  docker run --rm --user root \
    -v "$REPO:/work:ro" -v "$ARCHIVE:/archive:ro" -v "$OUT:/outputs" \
    -w /work "$IMAGE" \
    Rscript scripts/validate_ecmwf_stations.R \
      --ecmwf /archive/nwp/ecmwf_open_latest.json \
      --archive-dir /archive/nwp/ecmwf_open \
      --metar /outputs/metar_tidy_archive.csv \
      --out /outputs/ecmwf_station_validation.json
  "$PY" "$REPO/scripts/p2_readiness.py" --out "$OUT/p2_readiness.json" >/dev/null || true
  echo "[$(date -u '+%Y-%m-%dT%H:%M:%SZ')] finished ECMWF validation refresh"
} >> "$LOG" 2>&1
