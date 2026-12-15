# Live station verification (ASOS connector)

**Status:** first live cycle verified descriptively on 2026-12-13. The connector
is reproducible and the truth is public; the result is a negative-control day,
not a skill claim.

## 1. What it does

`scripts/verify_live_stations.py` pairs a live MVP snapshot with public
METAR/SPECI observations from the Iowa Environmental Mesonet (IEM) ASOS
archive and emits one row per **station × forecast lead**:

```text
lead valid_utc  forecast_wind_gust_index  observed_gust_kmh  observed_event
```

Stations: 12 Paraguayan airports (`SGAS`, `SGES`, `SGCO`, `SGEN`, `SGGR`,
`SGLV`, `SGME`, `SGPC`, `SGPI`, `SGPJ`, `SGSJ`, `SGSP`) plus border airports in
Argentina (`SARP`, `SARC`, `SARE`, `SARF`, `SARI`) and Brazil (`SBPP`, `SBFI`,
`SBCA`). They provide independent meteorological truth and pressure coverage,
not a dense national spatial sample.

## 2. Truth rules

- The forecast valid time is `meta.generated_utc` (NWP cycle) plus each
  `forecast_hours` entry.
- An observation is matched only within `--tolerance-min` (default 30 min).
- An ASOS report with a sustained wind (`sknt`) is a valid observation.
  A null gust (`gust = M`) then means **no gust reported**, which is coded as
  `observed_event = 0` and `gust_status = not_reported`.
- `observed_event = 1` when the reported gust is `>= --gust-kmh` (default
  70 km/h, same threshold as the hindcast catalogue).
- `demo_fallback` snapshots return `insufficient_data` and no rows.

The ASOS response is cached under `datos/archive/surface/asos_batch_v2_*` with
a sidecar containing the request URL and fetch time, so reruns work offline.

## 3. First live cycle (2026-12-13)

Snapshot: `mvp_20261213_150039Z.json.gz`, `data_mode = live_gfs_gefs`,
cycle `2026-12-13T00:00:00Z`.

```bash
make live-verify
```

Result:

| Field | Value |
|---|---:|
| Station-lead rows | 30 |
| Observed gust events (≥ 70 km/h) | 0 |
| Station-hours with no gust reported | 30 |
| Maximum observed gust | 55.6 km/h (SARP, 13:00Z) |
| Mean forecast gust index | 10.8 |
| Rows with index ≥ 50 | 2 (SGAS +1 h and +2 h) |
| Leads skipped (no observation yet) | 10 (+18 h and +24 h) |

Interpretation: the cycle's valid hours (00, 01, 02, 03, 06 and 12 UTC) had no
threshold-level gust at any of the five stations. The two index values above 50
at SGAS did not correspond to an observed gust event, but this is a single
quiet day and **cannot** be read as a false-alarm rate.

## 4. API and MCP

- REST: `GET /api/nowcast/live-verification` serves
  `datos/outputs/live_station_verification.json`; returns `404` with
  `status: pending` when the artifact has not been generated.
- MCP: `get_live_station_verification` proxies the same endpoint.
- OpenAPI: `/api/nowcast/live-verification`.
- The payload always carries `descriptive_only: true` and `skill_claim: false`.
- `temporal_contingency` publishes hits/misses/false alarms/correct negatives
  for the wind-index threshold (default 50) on **temporally matched** rows
  (forecast `valid_utc` vs nearest ASOS observation within `tolerance_min`).
  The `/api/verification` shadow counter reads this artifact; the old
  comparison of active alerts against simultaneous current observations was
  removed.
- Default runs accumulate one archived live snapshot per NWP cycle in the last
  24 h (`--lookback-hours`), deduplicating 10-minute snapshots from the same
  cycle so the sample does not pseudo-replicate. `--latest-only` reproduces the
  previous single-snapshot mode; `--snapshot` remains available for fixtures.

## 5. What it does not do

- It does **not** compute POD, FAR, CSI or Brier. The 0-100 fields are hazard
  indices, not calibrated probabilities. Statistical scoring stays in
  `scripts/verify_forecasts.R` and requires a sample with positive events.
- It does **not** verify impact truth (power outages, road closures, injuries).
- It does **not** replace DMH EMAs or IMERG Final; it is a fast, public,
  station-level check that can run while institutional truth is pending.
- It does **not** change `shadow_mode`, thresholds, CAP or public messages.

## 6. Why Python here

The repository rule is "R for verification and calibration, Python for
ingestion/API". This script is an ingestion and matching connector: it fetches
ASOS, aligns times, samples the grid and writes rows. All scoring remains in R.

## 7. Commands

```bash
make live-verify-test   # network-free selftest
make live-verify        # latest live snapshot + ASOS truth
python3 scripts/verify_live_stations.py --offline
python3 scripts/verify_live_stations.py --snapshot <file> --observations <csv>
```

Outputs:

```text
datos/outputs/live_station_verification.csv
datos/outputs/live_station_verification.json
```

## 8. Limitations

- ASOS stations remain airport-based and unevenly distributed; many Paraguayan
  interior airports report only a few times per day and still do not provide the
  dense barometer network required for wake-low detection.
- Hourly ASOS `p01i` can report `0.00` during convective rain flagged in the
  METAR text, so precipitation is recorded for context and is **not** used as
  truth here.
- Gusts are reported intermittently; a null gust is treated as no event only
  when the same report has a sustained wind.
- One cycle is not a season. The shadow archive gate is unchanged
  (`docs/SHADOW_SEASON.md`).


## Threshold alignment (2026-12-15)

Default observed event threshold is 90 km/h (SAP W1). The frozen 35-row legacy
hindcast baseline used 70 km/h; the new `datos/hindcast/events_w1_2021_2026.csv`
catalogue uses 90 km/h across 20 airports and five complete convective seasons.
