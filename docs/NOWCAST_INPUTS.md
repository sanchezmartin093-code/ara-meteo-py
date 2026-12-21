# Nowcast inputs — multisensor QC and sensor mask

**Status:** Phase 1, Step 4 artifact. Research/operations-prep; **not wired to
alerts**. **Date:** 2026-12-13.
**Contract:** `ara-alert/nowcast-inputs/v1`.
**Code:** [`scripts/build_nowcast_inputs.py`](../scripts/build_nowcast_inputs.py).
**Output:** `datos/outputs/nowcast_inputs.json` (regenerated, gitignored).
**Related:** [`NOWCAST_EVOLUTION_PLAN_2026-12-13.md`](NOWCAST_EVOLUTION_PLAN_2026-12-13.md),
[`SAP.md`](SAP.md), [`GOES_PRODUCTS.md`](GOES_PRODUCTS.md),
[`RAUDAL.md`](RAUDAL.md).

## 1. Why this exists

The deterministic nowcast needs to know **which sensors are actually usable**,
not only which files exist. A stale GOES frame, a missing pressure station or an
NWP cycle that is 16 hours old must be explicit. Treating a missing sensor as
“calm” is the failure mode this artifact prevents.

The script synchronises the latest available artifacts, computes freshness
against a reference time, exposes a boolean `sensor_mask`, and extracts the
physical features the next nowcast step needs.

## 2. Inputs and maximum ages

| Sensor | Source | Maximum age |
|---|---|---:|
| `goes_c13` | `goes19_products_latest.json` `frame_utc` | 30 min (ABI scan-start timestamp is ~10 min older than S3 availability) |
| `goes_glm` | `goes19_products_latest.json` `glm.window_utc.end` | 10 min |
| `surface_dmh` | two newest `dmh_emas_*.json` snapshots | 30 min per station |
| `surface_ombg` | newest row of the latest `ombg_*.json` list (`dateutc`/`date`) | 90 min |
| `nwp_gfs` | `gfs_live_latest.json` `cycle_utc` | 12 h |
| `nwp_gefs` | `gefs_live_latest.json` `cycle_utc` | 12 h |
| `nwp_wrf` | `wrf_smn_latest.json` `valid_utc` (fallback `cycle_utc`) | 6 h |
| `nwp_ecmwf` | `ecmwf_open_latest.json` `cycle_utc` | 18 h |
| `optical_flow` | `goes19_motion_latest.json` `generated_utc` | 30 min |

The ages are design thresholds, not calibration results. They are deliberately
conservative for a 0–60 min nowcast.

For the DMH and OMBG archives, files whose filename timestamp is later than the
reference time are excluded. A pinned backtest (`--now-utc`) therefore cannot
silently read a later file. Station freshness uses the observations inside the
file, not only the API's `actualizado` timestamp.

## 3. Sensor statuses

Each sensor carries:

```json
{
  "status": "ok | degraded | stale | missing | invalid | research",
  "last_utc": "2026-12-13T10:20:00Z",
  "age_min": 10.0,
  "max_age_min": 30.0,
  "usable_for_alerts": true,
  "notes": ["..."]
}
```

- `ok`: fresh and structurally valid.
- `degraded`: present but not enough fresh stations/coverage. For DMH, the
  state is degraded when fewer than three stations are fresh, fewer than half
  of the reporting stations are fresh, or the median station age exceeds 30
  minutes.
- `stale`: present but older than its maximum age.
- `missing`: no artifact.
- `invalid`: unreadable, required fields absent, or a timestamp more than one
  minute in the future relative to the reference time.
- `research`: usable for research, never for alerts (the current optical-flow
  vector).

The `sensor_mask` is the compact boolean view. `true` means `status == "ok"`.
The overall `status` is:

- `insufficient_data` if any essential sensor (`goes_c13`, `goes_glm`,
  `nwp_gfs`) is not `ok`;
- `degraded` if the essentials are `ok` but any non-research optional sensor is
  not;
- `ok` only when all non-research sensors are `ok`.

The optical-flow vector is research-only by design; its mask is `false` and it
does not downgrade an otherwise fresh state on its own.

## 4. Derived features

### 4.1 Cloud-top cooling

Taken from the latest GOES products. `available` is true only when the cooling
status is `ok` and at least one pixel is valid. A stale previous frame yields
`available: false`; no zero is invented.

### 4.2 GLM lightning

The artifact reports the 2-minute flash window, total/bbox counts, bbox flash
rate, the ABI–GLM time offset, and the gridded-product availability. **FED, MFA
and TOE are always false** because GLM-L2-LCFA contains records only.

### 4.3 Pressure tendency

Computed from the two newest `dmh_emas_*.json` snapshots for stations with a
valid pressure and observation time. It reports `n_pairs`, the strongest falls,
and `s2_corrected: false`.

This is a **QC diagnostic**, not the operational wake-low detector.
`clima-core` remains authoritative for the S2-corrected wake-low test. A single
OMBG station is not a pressure network; if OMBG is missing, the sensor is
`missing`.

### 4.4 Steering flow

Samples the GFS `py_frames["1"]` at the target cell (Asunción by default). It
uses the Corfidi components when available and falls back to the 850–300 hPa
mean wind, with the source/units explicit. `fresh` mirrors the GFS sensor
status; an old GFS cycle can still produce a vector, but it is not fresh.

## 5. Output shape

The full file is large enough to be inspected with `jq`; the stable top-level
keys are:

```json
{
  "schema": "ara-alert/nowcast-inputs/v1",
  "generated_utc": "2026-12-13T10:30:00Z",
  "reference_utc": "2026-12-13T10:30:00Z",
  "target": {"name": "Asunción", "lat": -25.282, "lon": -57.635},
  "status": "insufficient_data",
  "sensor_mask": {
    "goes_c13": false,
    "goes_glm": false,
    "surface_dmh": false,
    "surface_ombg": false,
    "nwp_gfs": false,
    "nwp_gefs": false,
    "nwp_wrf": false,
    "nwp_ecmwf": false,
    "optical_flow": false
  },
  "sensors": {"...": "..."},
  "derived": {
    "cooling_rate": {"...": "..."},
    "glm": {"...": "..."},
    "pressure_tendency": {"...": "..."},
    "steering": {"...": "..."},
    "surface_station_quality": {"...": "..."}
  },
  "quality_flags": ["goes_c13_stale", "..."],
  "data_quality": {
    "status": "insufficient_data",
    "reference_utc": "2026-12-13T10:30:00Z",
    "sensor_mask": {"...": "..."},
    "quality_flags": ["..."],
    "sufficient_for_nowcast": false,
    "usable_for_alerts": false
  },
  "limitations": ["..."]
}
```

The example mask is the real 2026-12-13 10:30 UTC state before the refresh: the
archived GOES frame and NWP cycles were older than their thresholds, the DMH
station set was degraded, OMBG was absent, and the optical flow was
research-only. It is a diagnostic, not an alert.

After refreshing GOES, GFS, GEFS and ECMWF, the same command reported
`degraded` with five usable sensors (`goes_c13`, `goes_glm`, `nwp_gfs`,
`nwp_gefs`, `nwp_ecmwf`) and the deterministic nowcast produced its four leads.
WRF remained stale, DMH was degraded and OMBG was missing.

## 6. Commands

```bash
make nowcast-inputs-test   # offline selftest
make nowcast-inputs        # write datos/outputs/nowcast_inputs.json

python3 scripts/build_nowcast_inputs.py --now-utc 2026-12-13T10:30:00Z
python3 scripts/build_nowcast_inputs.py --selftest
```

### 6.1 Refresh sequence

A full refresh is network-bound and can take several minutes:

```bash
Rscript scripts/fetch_goes_products.R --quiet
make nwp                    # allow up to 15 min; it writes a large GFS artifact
make gefs                   # optional ensemble
make wrf-nwp                # optional regional artifact
make ecmwf-fetch            # optional ECMWF probe
Rscript scripts/nowcast_optical_flow.R \
  --out datos/archive/goes/goes19_motion_latest.json

make nowcast-inputs NOW_UTC=2026-12-13T11:50:00Z
make deterministic-nowcast NOW_UTC=2026-12-13T11:50:00Z
```

`NOW_UTC` pins the reference time. Without it, the recipe uses the current UTC;
an archived frame older than its threshold is marked stale and the nowcast
fails closed.

### 6.2 Read-only API exposure

The Rust server serves the artifacts without changing the alert engine:

```text
GET /api/nowcast/inputs          -> nowcast_inputs.json
GET /api/nowcast/deterministic   -> deterministic_nowcast.json
GET /api/nowcast/ensemble        -> short_range_ensemble.json
GET /api/nowcast/live-verification -> live_station_verification.json
GET /api/nowcast/verification    -> ensemble_verification.json
GET /api/nowcast/shadow-status   -> shadow_status.json
```

- `content-type: application/json; charset=utf-8`
- `cache-control: no-store`
- If the artifact is absent, the response is **404** with
  `{"status":"pending","artifact":"..."}`.
- Optional path overrides:
  `ARA_NOWCAST_INPUTS`, `ARA_DETERMINISTIC_NOWCAST`,
  `ARA_SHORT_RANGE_ENSEMBLE`, `ARA_ENSEMBLE_VERIFICATION`.
- The Cloudflare Pages demo returns an explicit pending response; live data
  requires `ARA_API_ORIGIN` pointing to the Rust server.

These endpoints are diagnostic/read-only. They do not issue alerts and do not
change `shadow_mode`, thresholds or CAP.

Only GOES C13, GLM and GFS are essential to the deterministic nowcast. GEFS,
WRF and ECMWF improve the optional mask but are not required for the
fail-closed gate. The first GFS attempt in this session exceeded a 5-minute
timeout; the retry uses a 15-minute allowance.

The writer is deterministic for a fixed `--now-utc` and input set. It does not
download data and does not write to `datos/raw/` or `auditoria/`.

## 7. Limitations

- It is not an alert engine and does not change `shadow_mode`, thresholds or CAP.
- It is not wired into the Rust API or the PWA; a future step can expose it as a
  read-only diagnostic endpoint.
- The pressure tendency is not S2-corrected; the wake-low detector remains in
  `clima-core`.
- The DMH station file may be current while many station observations are stale;
  the artifact reports both the file age and the station ages.
- A missing sensor is explicit; it is never replaced with a calm or zero value.
- On 2026-12-13 the public OMBG observations endpoint returned HTTP 404; by
  2026-12-15 `proxy_ambient.php` returned an empty `[]` because Ambient Weather
  replies HTTP 429, and the historical endpoint's newest row is 2026-12-08
  20:00 UTC. The sensor remains `missing`/`degraded` until the provider
  restores it or an archive is supplied; no value is imputed.
- The optical-flow vector is research-only until the shadow evaluation.
