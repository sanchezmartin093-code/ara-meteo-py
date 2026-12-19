# WRF-SMN 4 km: availability, probe and integration plan

**Status:** source verified; one-lead artifact and server merge implemented as an
**opt-in** input. The full 0–6 h ingest is still not operational.
**Date:** 2026-12-12.
**Source:** SMN Argentina, WRF 4 km deterministic forecast, AWS Open Data
(`s3://smn-ar-wrf`).

## 1. What is available

- Two cycles per day: 00 and 12 UTC, up to 72 h, hourly files.
- Grid: 4 km, Lambert conformal; ~1249 × 999 cells.
- One file per lead, **~35–38 MB**.
- Variables in the probed file: `PP` (precipitation, mm accumulated over the
  lead), `SMOIS` (soil moisture), `T2`, `HR2`, `PSFC`, `TSLB`,
  `Freezing_level`, `dirViento10`, `magViento10`, and accumulated radiation
  fluxes.

Probe result for cycle **2026-12-12 00 UTC, lead 3 h**:

| Item | Value |
|---|---|
| File | `DATA/WRF/DET/2026/12/12/00/WRFDETAR_01H_20261212_00_003.nc` |
| Size | 35,171,125 bytes |
| `PP` | min 0.00, mean 0.11, max 83.96 mm over 3 h |
| `SMOIS` | min 0.042, mean 0.693, max 1.0 (model layer, not GFS units) |

`PP` is accumulated over the lead, so an hourly rate requires `/3` for f003 or
the difference between f006 and f003. `SMOIS` is **not** directly comparable to
GFS `SOILW`; it needs its own layer/unit validation.

## 2. Why it is not operational yet

Downloading 0–6 h for every cycle would be 7 files × ~35 MB × 4 cycles/day
≈ **1 GB/day (~30 GB/month)**. The zero-budget server and the AWS egress budget
do not support that. There is no OPeNDAP/THREDDS subset endpoint in the public
documentation; the files are plain NetCDF objects.

A future integration must choose one of:

1. **One lead per cycle** (f006 operationally) → ~140 MB/day, used as a
   precipitation prior at the matching 6 h lead.
2. A **subset/OPeNDAP** service or an AWS Lambda/worker that extracts only `PP`
   and `SMOIS` to a small JSON artifact.
3. A **lower cadence** (e.g. only the 00 UTC cycle) for research/hindcast.

## 3. Probe commands

```bash
make wrf-test       # offline: probe URL/variable/payload checks
make wrf-probe      # HEAD only: newest cycle exists
make wrf-fetch      # downloads ONE f003 file (~35 MB) and reports PP/SMOIS
make wrf-nwp-test   # offline: artifact URL/conversion/contract checks
make wrf-nwp        # downloads ONE f006 and writes the 165x165 artifact
```

`make wrf-fetch` writes `datos/outputs/wrf_smn_probe.json`; `make wrf-nwp`
writes `datos/archive/nwp/wrf_smn_latest.json` (gitignored). Both are opt-in;
the server only loads the artifact, it never downloads the 35 MB file itself.
The scripts never write to `datos/raw/`.

## 4. Implemented integration (one lead)

1. `make wrf-nwp` downloads f006 for the newest 00/12 cycle (operational default;
   f003 is already in the past once the matching GFS 00/12Z base is loaded and
   its frame is trimmed by `trim_live_horizon`, so f003 could never merge).
2. It reads `PP` and the 2D `lat`/`lon` arrays with `terra`, subsets to the
   Paraguay window and interpolates nearest-neighbour to the 165×165 grid.
3. It converts accumulation to a mean hourly rate (`PP/6`) and writes
   `rain_mmh` plus `rain_accum_mm` in a small JSON artifact.
4. `clima-server::refresh_wrf_smn` loads the artifact, checks the grid/bbox/lead
   and sets `HourlyFrame::wrf_rain_mmh` at the matching lead. GEFS probabilities
   are preserved; the WRF field only feeds the bounded deterministic QPF support
   and the raudal bonus.
5. `make wrf-nwp-test` and the Rust merge tests cover the contract.

Still pending: multi-lead coverage, station/IMERG validation, and a data-budget
decision for fetching beyond the single operational lead.

## 5. Caveats

- `PP` is accumulated over the lead, not an instantaneous rate.
- The file has no classic geotransform; GDAL uses geolocation arrays, so a
  reprojection step is mandatory. The artifact uses nearest-neighbour
  interpolation to the 165×165 grid.
- Leads are relative to the WRF cycle. The server merges the artifact only when
  `cycle_utc` matches the GFS cycle; WRF has 00/12 cycles, GFS has 00/06/12/18,
  so the WRF bonus is available at the 00 and 12 UTC cycles, not at 06/18.
- The artifact must be fresh (valid time ≤6 h old and ≤3 h in the future);
  a stale file is ignored and the source is marked `degraded`.
- `SMOIS` layer definitions and units differ from GFS; it cannot be substituted
  into `soil_moisture_to_antecedent_mm` without validation.
- The public bucket is free to read, but egress from AWS to the VPS is not
  guaranteed to be free at this volume.
- The source is Argentina's SMN, not DMH-DINAC. It is an input, not an authority.

## 6. References

- `scripts/probe_wrf_smn.R` — probe and offline selftest.
- SMN Argentina WRF documentation: `https://odp-aws-smn.github.io/documentation_wrf_det_en/`.
- AWS Open Data registry: `smn-ar-wrf`.
- `docs/RAUDAL.md` — why 3-hourly/4 km precipitation matters for raudal.
