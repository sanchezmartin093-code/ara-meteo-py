#!/usr/bin/env bash
# Refresh the Python-built nowcast / verification artifacts from the live
# archive into the directory mounted as `/app/artifacts` in the API container.
#
# Safe to run from cron every 10 minutes: outputs are staged and moved into
# place only when the build succeeds, so readers keep the previous artifacts on
# any failure.
#
# Environment:
#   ARA_REPO_DIR       default /opt/ara-alert
#   ARA_ARCHIVE_DIR    default /var/lib/ara-alert/archive
#   ARA_OUTPUTS_DIR    default /opt/ara-alert/datos/outputs
#   ARA_PYTHON_BIN     default python3
set -euo pipefail

REPO="${ARA_REPO_DIR:-/opt/ara-alert}"
ARCHIVE="${ARA_ARCHIVE_DIR:-/var/lib/ara-alert/archive}"
OUT="${ARA_OUTPUTS_DIR:-$REPO/datos/outputs}"
PY="${ARA_PYTHON_BIN:-python3}"

mkdir -p "$OUT" "$ARCHIVE/snapshots"
if [ ! -e "$REPO/datos/archive" ]; then
  ln -s "$ARCHIVE" "$REPO/datos/archive"
fi

STAGE="$(mktemp -d "$OUT/.stage.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
cd "$REPO"

NOW_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

"$PY" scripts/build_nowcast_inputs.py \
  --now-utc "$NOW_UTC" \
  --goes-products "$ARCHIVE/goes/goes19_products_latest.json" \
  --goes-numeric "$ARCHIVE/goes/goes19_numeric_latest.json" \
  --goes-motion "$ARCHIVE/goes/goes19_motion_latest.json" \
  --gfs "$ARCHIVE/nwp/gfs_live_latest.json" \
  --gefs "$ARCHIVE/nwp/gefs_live_latest.json" \
  --wrf "$ARCHIVE/nwp/wrf_smn_latest.json" \
  --ecmwf "$ARCHIVE/nwp/ecmwf_open_latest.json" \
  --surface-dir "$ARCHIVE/surface" \
  --out "$STAGE/nowcast_inputs.json"

"$PY" scripts/build_deterministic_nowcast.py \
  --inputs "$STAGE/nowcast_inputs.json" \
  --goes-numeric "$ARCHIVE/goes/goes19_numeric_latest.json" \
  --goes-motion "$ARCHIVE/goes/goes19_motion_latest.json" \
  --out "$STAGE/deterministic_nowcast.json"

"$PY" scripts/build_short_range_ensemble.py \
  --inputs "$STAGE/nowcast_inputs.json" \
  --goes-numeric "$ARCHIVE/goes/goes19_numeric_latest.json" \
  --goes-motion "$ARCHIVE/goes/goes19_motion_latest.json" \
  --out "$STAGE/short_range_ensemble.json"

# Latest shadow snapshot (plain JSON or gzipped) for the sectoral matrix.
LATEST_SNAP="$(ls -1 "$ARCHIVE/snapshots"/mvp_*.json* 2>/dev/null | sort | tail -1 || true)"
if [ -n "$LATEST_SNAP" ]; then
  "$PY" scripts/build_sectoral_impacts.py \
    --snapshot "$LATEST_SNAP" \
    --inputs "$STAGE/nowcast_inputs.json" \
    --out "$STAGE/sectoral_impacts.json" \
    --sector-layers "$REPO/datos/static/sector_layers.json" \
    --raudal "$REPO/datos/static/raudal_susceptibility.json" || true
fi

"$PY" scripts/shadow_status.py \
  --dir "$ARCHIVE/snapshots" \
  --out "$STAGE/shadow_status.json"

# Calibration readiness summary (static event catalog; regenerated so the
# public artifact always reflects the current catalogue and caveat).
"$PY" scripts/build_raudal_calibration.py || true

# Descriptive live station verification (network fetch of ASOS truth). A
# failure here must not discard the nowcast artifacts built above.
if [ -n "$LATEST_SNAP" ]; then
  # Accumulate one archived live snapshot per recent NWP cycle (default
  # 24 h lookback) instead of only the latest snapshot, so the temporal
  # verification sample grows over the day.
  timeout 120 "$PY" scripts/verify_live_stations.py \
    --out-csv "$STAGE/live_station_verification.csv" \
    --out-json "$STAGE/live_station_verification.json" || true
fi

skip_live_verification=0
if [ -s "$STAGE/live_station_verification.json" ] && [ -s "$OUT/live_station_verification.json" ]; then
  new_rows="$("$PY" -c 'import json,sys; print(int(json.load(open(sys.argv[1])).get("n_rows") or 0))' "$STAGE/live_station_verification.json" 2>/dev/null || echo 0)"
  if [ "${new_rows:-0}" -le 0 ]; then
    echo "live verification: new artifact has 0 rows; keeping previous valid artifact" >&2
    skip_live_verification=1
  fi
fi

for name in \
  nowcast_inputs.json \
  deterministic_nowcast.json \
  short_range_ensemble.json \
  sectoral_impacts.json \
  shadow_status.json \
  live_station_verification.json \
  live_station_verification.csv
do
  if [ "$skip_live_verification" -eq 1 ] && { [ "$name" = "live_station_verification.json" ] || [ "$name" = "live_station_verification.csv" ]; }; then
    continue
  fi
  if [ -s "$STAGE/$name" ]; then
    chmod 644 "$STAGE/$name"
    mv -f "$STAGE/$name" "$OUT/$name"
  fi
done

# Continuous station verification: rain/storm/gust/pressure forecast indices
# paired with the nearest archived DMH EMA, OMBG and METAR observations. The
# wrapper stages its own outputs and moves them atomically; a failure must not
# discard the nowcast artifacts already refreshed above.
ARA_REPO_DIR="$REPO" \
  ARA_ARCHIVE_DIR="$ARCHIVE" \
  ARA_OUTPUTS_DIR="$OUT" \
  timeout 180 bash "$REPO/scripts/run_station_verification.sh" || \
  echo "station verification refresh failed (keeping previous artifact)" >&2

# P2 readiness is evaluated after the live-verification artifact for this
# cycle is in place, so the gate sees the current sample and not the previous
# empty/no-truth fallback. It only reads local artifacts and env names.
"$PY" scripts/p2_readiness.py --out "$STAGE/p2_readiness.json" || true
if [ -s "$STAGE/p2_readiness.json" ]; then
  chmod 644 "$STAGE/p2_readiness.json"
  mv -f "$STAGE/p2_readiness.json" "$OUT/p2_readiness.json"
fi

echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') nowcast artifacts refreshed in $OUT"
