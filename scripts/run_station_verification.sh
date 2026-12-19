#!/usr/bin/env bash
# Build and score the continuous station-verification artifact.
#
# Pairs archived live forecast snapshots with DMH EMA / OMBG / METAR
# observations within the tolerance, then scores the pairs in R. Outputs are
# staged and moved into place atomically, so readers keep the previous valid
# artifact on any failure.
#
# Environment:
#   ARA_REPO_DIR                 default repository root
#   ARA_ARCHIVE_DIR              default $REPO/datos/archive
#   ARA_OUTPUTS_DIR              default $REPO/datos/outputs
#   ARA_VERIFY_LOOKBACK_HOURS    default 48
#   ARA_VERIFY_TOLERANCE_MIN     default 15
#   ARA_VERIFY_INCLUDE_LEGACY    default 0 (score only versioned model snapshots)
#   ARA_PYTHON_BIN               default python3
#   ARA_R_IMAGE                  Docker fallback when Rscript is not installed
#
# Usage: bash scripts/run_station_verification.sh
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="${ARA_REPO_DIR:-$(cd "$SCRIPT_DIR/.." && pwd)}"
ARCHIVE="${ARA_ARCHIVE_DIR:-$REPO/datos/archive}"
OUT="${ARA_OUTPUTS_DIR:-$REPO/datos/outputs}"
LOOKBACK="${ARA_VERIFY_LOOKBACK_HOURS:-48}"
TOLERANCE="${ARA_VERIFY_TOLERANCE_MIN:-15}"
INCLUDE_LEGACY="${ARA_VERIFY_INCLUDE_LEGACY:-0}"
PY="${ARA_PYTHON_BIN:-python3}"
LEGACY_FLAG=""
if [ "$INCLUDE_LEGACY" = "1" ]; then
  LEGACY_FLAG="--include-legacy"
fi

mkdir -p "$OUT"
STAGE_NAME=".station_verify_$$"
STAGE="$OUT/$STAGE_NAME"
mkdir -p "$STAGE"
trap 'rm -rf "$STAGE"' EXIT

"$PY" "$REPO/scripts/build_station_verification.py" \
  --snapshots-dir "$ARCHIVE/snapshots" \
  --surface-dir "$ARCHIVE/surface" \
  --out-csv "$STAGE/station_verification_pairs.csv" \
  --meta-out "$STAGE/station_verification_pairs_meta.json" \
  --lookback-hours "$LOOKBACK" \
  --tolerance-min "$TOLERANCE"

if command -v Rscript >/dev/null 2>&1; then
  Rscript "$REPO/scripts/score_station_verification.R" \
    --input "$STAGE/station_verification_pairs.csv" \
    --out-json "$STAGE/station_verification.json" \
    --out-csv "$STAGE/station_verification_summary.csv" \
    --tolerance-min "$TOLERANCE" ${LEGACY_FLAG}
elif command -v docker >/dev/null 2>&1; then
  IMAGE="${ARA_R_IMAGE:-ara-r-geo:4.6.2}"
  docker run --rm --user root \
    -v "$REPO:/work:ro" \
    -v "$ARCHIVE:/archive:ro" \
    -v "$OUT:/outputs" \
    -w /work "$IMAGE" \
    Rscript scripts/score_station_verification.R \
      --input "/outputs/$STAGE_NAME/station_verification_pairs.csv" \
      --out-json "/outputs/$STAGE_NAME/station_verification.json" \
      --out-csv "/outputs/$STAGE_NAME/station_verification_summary.csv" \
      --tolerance-min "$TOLERANCE" ${LEGACY_FLAG}
else
  echo "station verification: Rscript not found and docker unavailable" >&2
  exit 1
fi

for name in \
  station_verification.json \
  station_verification_summary.csv \
  station_verification_pairs.csv \
  station_verification_pairs_meta.json
do
  if [ -s "$STAGE/$name" ]; then
    chmod 644 "$STAGE/$name"
    mv -f "$STAGE/$name" "$OUT/$name"
  fi
done
echo "station verification artifact refreshed in $OUT"
