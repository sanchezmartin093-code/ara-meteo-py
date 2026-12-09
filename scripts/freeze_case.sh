#!/usr/bin/env bash
# Re-freeze the lightweight sources of the 2026-12-08 case.
# Heavy GOES-19 files are checked, not re-downloaded, to keep the run cheap.
set -euo pipefail
export TZ=UTC LC_ALL=C.UTF-8

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CASE="$ROOT/auditoria/fase0_linea_base/2026-12-08"
RAW="$ROOT/datos/raw/goes19"
mkdir -p "$CASE/metar" "$CASE/ombg" "$RAW"

echo "[1/3] METAR/SPECI (Ogimet, 2026-12-07 12Z to 2026-12-09 12Z)"
for icao in SGAS SGES SARP SARC SARE; do
  out="$CASE/metar/${icao}_20261207_20261209.txt"
  if [ ! -s "$out" ]; then
    curl -fsS -m 90 "https://www.ogimet.com/cgi-bin/getmetar?icao=${icao}&begin=202612071200&end=202612091200&lang=en" -o "$out"
  fi
  printf "  %s  %s lines\n" "$icao" "$(wc -l < "$out" | tr -d ' ')"
done

echo "[2/3] OMBG San Lorenzo (hourly public API)"
out="$CASE/ombg/ombg_san_lorenzo_20261206_20261210.json"
if [ ! -s "$out" ]; then
  curl -fsS -m 60 -A "Mozilla/5.0" -G "https://ombg.pol.una.py/esta-urba/datos/api_datos_historicos.php" \
    --data-urlencode "action=datos" --data-urlencode "limit=2000" --data-urlencode "offset=0" \
    --data-urlencode "fecha_inicio=2026-12-06" --data-urlencode "fecha_fin=2026-12-10" \
    --data-urlencode "variables[]=presion" --data-urlencode "variables[]=viento" \
    --data-urlencode "variables[]=lluvia" --data-urlencode "variables[]=temperatura" \
    -o "$out"
fi
python3 - "$out" <<'PY'
import csv, json, sys
p = sys.argv[1]
d = json.load(open(p)).get("data", [])
print(f"  {len(d)} rows; first={d[0]['fecha_hora'] if d else None}; last={d[-1]['fecha_hora'] if d else None}")
with open(p.replace('.json', '.csv'), 'w', newline='') as f:
    if d:
        w = csv.DictWriter(f, fieldnames=list(d[0].keys()))
        w.writeheader(); w.writerows(d)
PY

echo "[3/3] GOES-19 raw inventory (download if missing)"
fetch() {
  local key="$1" out="$RAW/$(basename "$1")"
  [ -s "$out" ] || curl -fsS -m 300 "https://noaa-goes19.s3.amazonaws.com/$key" -o "$out"
}
fetch "ABI-L2-CMIPF/2026/342/23/OR_ABI-L2-CMIPF-M6C13_G19_s20263422350204_e20263422359524_c20263422359593.nc"
fetch "ABI-L2-CMIPF/2026/343/00/OR_ABI-L2-CMIPF-M6C13_G19_s20263430030204_e20263430039523_c20263430039595.nc"
fetch "ABI-L2-CMIPF/2026/343/00/OR_ABI-L2-CMIPF-M6C13_G19_s20263430050204_e20263430059523_c20263430059599.nc"
fetch "ABI-L2-CMIPF/2026/343/01/OR_ABI-L2-CMIPF-M6C13_G19_s20263430100204_e20263430109523_c20263430109591.nc"

for h in "2026/342/23" "2026/343/00"; do
  dest="$RAW/glm/$(echo "$h" | tr '/' '_')"
  mkdir -p "$dest"
  if [ "$(find "$dest" -name 'OR_GLM-L2-LCFA*.nc' | wc -l | tr -d ' ')" -lt 180 ]; then
    curl -fsS -m 60 "https://noaa-goes19.s3.amazonaws.com/?list-type=2&prefix=GLM-L2-LCFA/${h}/&max-keys=1000" \
      | sed 's/></>\n</g' | grep "<Key>" | sed 's/<[^>]*>//g' > /tmp/glm_keys.txt
    while read -r k; do
      out="$dest/$(basename "$k")"
      [ -s "$out" ] || curl -fsS -m 60 "https://noaa-goes19.s3.amazonaws.com/$k" -o "$out"
    done < /tmp/glm_keys.txt
  fi
done

n_abi=$(find "$RAW" -maxdepth 1 -name 'OR_ABI-L2-CMIPF-M6C13*.nc' | wc -l | tr -d ' ')
n_glm=$(find "$RAW/glm" -name 'OR_GLM-L2-LCFA*.nc' 2>/dev/null | wc -l | tr -d ' ')
echo "  ABI C13 frames: $n_abi (expected 4)"
echo "  GLM files:      $n_glm (expected 360)"
[ "$n_abi" -ge 4 ] && [ "$n_glm" -ge 360 ] || { echo "ERROR: incomplete GOES inventory"; exit 1; }

echo "freeze: ok"
