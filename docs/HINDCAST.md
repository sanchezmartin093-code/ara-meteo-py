# Zero-budget hindcast — event catalog, free archives and verification

**Status:** skeleton + harness (2026-12-12). It does not yet decode historical GFS
into forecast snapshots; that is the next step. Everything else is wired and tested
without network.

## 1. Why this exists

The operational archive has one strong case (8 December 2026) and one partial
season. A single case cannot support a skill claim. The hindcast builds a
**multi-season, reproducible verification record** using only free public archives:

- NOAA GOES-19 ABI/GLM (public domain).
- NOAA GFS/GEFS (public domain).
- METAR/SPECI archives (Iowa Environmental Mesonet, attribution).
- The frozen 8 December case and curated impact records.

It follows the same rule as the rest of the repository: **no invented truth**. If a
snapshot, station cell or observation is missing, the row is skipped and the reason
is recorded. An empty dataset is `insufficient_data`, never "no skill".

## 2. Pipeline

```text
datos/hindcast/events.csv
        │
        ├─ scripts/hindcast_catalog.py
        │      validates the catalog, writes observations.csv + catalog_audit.json
        │
        ├─ scripts/hindcast_fetch.py
        │      lists/downloads GOES, GLM, METAR and GFS metadata per event
        │      (network; --dry-run for URLs only)
        │
        ├─ scripts/build_verification_dataset.R
        │      joins archived forecast snapshots with observations
        │
        └─ scripts/verify_forecasts.R
               POD/FAR/CSI/Brier/FSS/CRPS, by mechanism and impact level
```

`scripts/hindcast_run.py` orchestrates the four steps and writes
`datos/hindcast/run_manifest.json`. If no snapshot matches, it stops with
`status=insufficient_data` and does not run the verification.

## 3. Event catalog

**File:** `datos/hindcast/events.csv` (UTF-8, comma-separated, RFC 4180).

| Column | Required | Meaning |
|---|---|---|
| `event_id` | yes | Stable id; may repeat across stations of the same event. |
| `event_time_utc` | yes | ISO-8601 UTC of the observation/impact. |
| `station_id` | yes | Station identifier (SGAS, SGES, OMBG, SARP, …). |
| `lat`, `lon` | yes | Decimal degrees; used for nearest-cell sampling. |
| `regime` | yes | `MCS`, `wake_low`, `isolated`, `front`, `unknown`. |
| `hazard` | yes | `wind_gust`, `rain`, `storm`, `hail_proxy`, `flash_flood`, `compound`. |
| `observed` | yes for `verified` | `0`/`1` under the SAP definition; blank for candidates. |
| `impact_level` | optional | `low`, `moderate`, `high`, `extreme`. |
| `impact_summary` | optional | One line, public-facing. |
| `source` | recommended | File path, archive hash or institution. |
| `source_url` | optional | Public URL. |
| `confidence` | optional | `high`, `medium`, `low`. |
| `status` | yes | `verified` or `candidate`. Only `verified` rows are used. |
| `notes` | optional | Curation context. |

`datos/hindcast/CANDIDATES.md` is the queue for unverified events. A candidate is
promoted only when time, station, hazard, outcome and source are traceable.

### 3.1 Current catalog

The catalog currently contains the frozen 8 December 2026 wake-low case:

- `SGAS` at `2026-12-09T00:56:00Z` (21:56 PY): gust 74.1 km/h, QNH 998 hPa,
  `impact_level=extreme`.
- `SGES` at the same time: thunderstorm but no gust ≥70 km/h, `observed=0`,
  `impact_level=low` (negative control for the wind hazard).

## 4. Commands

```bash
# Validate the catalog and write observations/audit (no network).
make hindcast-catalog

# Fetch free archives/metadata (network; use --dry-run to inspect URLs).
make hindcast-fetch

# Build the dataset from the operational snapshot archive.
make hindcast-dataset

# Verify only if the dataset has rows.
make hindcast-verify

# Full offline run (catalog + dataset + verification).
make hindcast

# Full run including archive fetch.
make hindcast-full

# Fast, network-free tests.
make hindcast-test
```

Decode downloaded GRIB into a snapshot explicitly (the runner does this too):

```bash
Rscript scripts/hindcast_snapshot.R \
  --grib-dir datos/hindcast/raw/<event>/gfs \
  --cycle-utc 2026-12-09T00:00:00Z \
  --out datos/hindcast/snapshots/mvp_<event>.json \
  --leads 0,1,3,6,18
```

Grow the catalog from METAR/SPECI (station-verified; impacts stay blank until
curated):

```bash
python3 scripts/hindcast_candidates_from_metar.py \
  --start 2025-10-01 --end 2026-03-31 \
  --stations SGAS,SGES,SARP \
  --out datos/hindcast/generated_events.csv \
  --merge-into datos/hindcast/events.csv

# Mass hindcast: one nearest GFS lead per event (~20 MB/event), then decode.
python3 scripts/hindcast_fetch.py --lead-mode nearest --download-gfs
python3 scripts/hindcast_run.py --skip-fetch
```

Direct use:

```bash
python3 scripts/hindcast_catalog.py --catalog datos/hindcast/events.csv \
  --out-observations datos/hindcast/observations.csv \
  --out-audit datos/hindcast/catalog_audit.json

python3 scripts/hindcast_fetch.py --catalog datos/hindcast/events.csv \
  --out-dir datos/hindcast/raw --dry-run

python3 scripts/hindcast_run.py --skip-fetch
```

## 5. Outputs

| File | What it is |
|---|---|
| `datos/hindcast/observations.csv` | Station truth, one row per verified station/time. |
| `datos/hindcast/catalog_audit.json` | Schema, hashes, counts, errors, warnings. |
| `datos/hindcast/raw/<event_id>/manifest.json` | GOES/GLM/GFS/METAR URLs, keys, hashes, status. |
| `datos/hindcast/verification_dataset.csv` | `event_id, regime, lead_window, forecast_prob, observed, impact_level`. |
| `datos/hindcast/verification_dataset_audit.json` | Join audit, skips and reasons. |
| `datos/hindcast/verification_report.json` | POD/FAR/CSI/Brier/FSS/CRPS and by-group metrics. |
| `datos/hindcast/run_manifest.json` | Commands, inputs, output hashes and final status. |

## 6. Free sources and licences

| Source | Product | Licence | Use |
|---|---|---|---|
| NOAA GOES-19 S3 | ABI C13, GLM LCFA | public domain | cloud-top and lightning proxies |
| NOAA GFS AWS | `gfs.tHHz.pgrb2.0p25` + `.idx` | public domain | environment and surface fields |
| Iowa Mesonet ASOS | METAR/SPECI text | public, attribution | station truth |
| DMH/SEN/ANDE/press | impacts | public / fair use for research | curated impact labels |

Downloaded files are not committed. Keep them in `datos/hindcast/raw/` (gitignored)
and record their SHA-256 in the manifest.

GFS `.idx` selection: `PRATE`/`GUST` (surface), `PRMSL` (mean sea level),
`CAPE`/`CIN` (surface, 180–0 mb, 255–0 mb), `UGRD`/`VGRD` (850/700/500/300 mb),
`TMP`/`HGT` (850/700/500 mb), `PWAT` (entire atmosphere) and `RH` (700 mb).
That is the field set the hazard core consumes, not every level in the GRIB file.

## 7. What it does and does not do

**Does**

- Validate the catalog and fail closed on malformed or duplicate truth.
- List the nearest GOES/GLM scan for each event and fetch METAR text.
- Read GFS `.idx` metadata and optionally download selected byte ranges.
- Build the verification dataset from **existing** snapshots.
- Run the existing verification harness and carry `impact_level`.
- Report `insufficient_data` when no snapshot matches.

**Does not (yet)**

- Decode historical GFS GRIB into new snapshots. This is the next engineering step:
  download selected fields, decode with `terra`/`eccodes`, and call the same hazard
  core used by the server.
- Reconstruct a multi-season station archive automatically. The catalog is curated.
- Replace the frozen SAP or claim skill from a small sample.

## 8. Historical NWP snapshots (implemented)

`hindcast_fetch.py --download-gfs` downloads the selected GFS byte ranges.
`hindcast_snapshot.R` decodes them with `terra`, reuses `extract_frame()` from
`fetch_nwp_gfs.R` (the same hazard definitions as the live pipeline) and writes an
`mvp_*.json` snapshot with `meta.generated_utc`, `meta.grid`/`py_grid` and
`frames`/`py_frames`. `hindcast_run.py` performs this step automatically for every
event directory that contains GRIB files.

What this first implementation does:

- one GFS cycle per event, with the requested leads (`0,1,3,6,18` by default);
- a frame valid near the observation is paired by the dataset builder;
- missing leads and decode failures are recorded in `meta.skipped_leads`.

Remaining scaling work:

- fetch **multiple cycles** per event so the 2–6 h and 6–18 h windows are covered
  for arbitrary event times, not only the lead whose valid time happens to match;
- add more stations and seasons to the catalog;
- curate impact labels for the station-verified events.

### 8.1 First real result: 8 December 2026

The first decoded hindcast used GFS cycle `2026-12-09T00:00:00Z`, lead 1 h, and the
two station observations:

| Station | Forecast P(gust ≥70 km/h) | Observed | Window |
|---|---|---|---|
| SGAS | 0.02 | 1 | 30–120 min |
| SGES | 0.04 | 0 | 30–120 min |

Result: **POD 0.00, CSI 0.00, Brier 0.481, BSS −0.924** (one event, descriptive
only). The GFS-only field missed the wake-low. That is a useful negative result: it
is the evidence for keeping the pressure/wake-low branch and the dense barometer
network in the product, rather than replacing them with deterministic GFS gusts.

## 9. Scientific guardrails

- Pre-register the analysis (`docs/SAP.md`) and do not tune thresholds on the same
  events used for verification.
- Report by mechanism and by impact level; do not pool wake-lows with isolated cells.
- Report POD/FAR with 95% CI and FSS/CRPS; fewer than 30 events are descriptive only.
- Publish the negative results and the skip reasons.
- Keep the catalog's `source` and `confidence` visible in the audit.

## 10. Limitations

- No radar: wind and hail remain proxies; the truth is station and impact based.
- Impact records have ascertainment bias toward urban, media-covered events.
- METAR/SPECI is point truth at the airport, not a spatial field.
- One GFS cycle per event covers only the lead whose valid time matches the
  observation; multi-cycle coverage is the next scaling step.
- The ASOS archive rate-limits bursts; the generator retries with backoff and is
  intentionally slow. A full multi-season scan takes time.
- The current catalog is small by design; it must grow to a multi-season set before
  any skill claim. Station-verified rows without an impact label count for hazard
  verification, not for impact-stratified metrics.
