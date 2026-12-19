# ECMWF Open Data: availability, licence and integration status

**Status:** availability probe plus a multi-lead `--fetch` diagnostic artifact with a
deterministic rolling snapshot archive and a model-to-model ECMWF-vs-GFS `--bias` report.
`--model` selects **IFS** (default) or **AIFS Single**; `--resolution` selects **0.25°**
(default) or the IFS-only **0.1°** surface split.

> **Server blend (2026-12-15):** `clima-server` reads the pre-fetched
> `ecmwf_open_latest.json` and per-cycle snapshots and blends `10fg`, `msl` and
> `mucape` into the matching Paraguay frames **by valid time**:
> `artifact.cycle_utc + artifact lead == base.cycle_utc + target lead`. For
> example IFS 00Z f006 (valid 06Z) maps to GFS 06Z +0h; artifacts whose valid
> time precedes the base cycle or maps to a lead absent from the base payload
> are skipped and reported in the `ecmwf_ifs` source status. It never rewrites
> the payload `cycle_utc`. The blended `10fg` and `mucape` fields at matching
> leads feed the same live hazard recomputation as GFS/GEFS, so ECMWF can
> influence the gust/cape-derived hazard index and alert triggers at those
> leads; provenance labels use `nwp:gust_kmh` rather than attributing the value
> to GFS. No threshold value or alert level rule depends on ECMWF.


Last probe: **2026-12-12T03:33Z** with `--probe --model aifs` (AIFS-only inventory) and
**2026-12-12T03:02Z** with the default `--probe` (both models). Reports were written to
temporary paths.
Last `--fetch` tests (cycle 2026-12-11 18 UTC):
- **2026-12-12T03:31Z**: `--fetch --model aifs --leads 0,3` into `/tmp/ecmwf_aifs`. Lead 0 h
  decoded 5/7 fields (`2t`, `10u`, `10v`, `msl`, `tp`); `10fg` and `mucape` were
  `missing_in_index` with `values: null`; lead 3 h was `lead_missing` because AIFS 0.25
  publishes 6-hourly steps. One snapshot and one manifest line under
  `/tmp/ecmwf_aifs_archive/`.
- **2026-12-12T03:31Z**: IFS 0.25 with leads 0 and 12 h into `/tmp/ecmwf_ifs`; 7/7 fields
  at both leads and two snapshots.
- **2026-12-12T03:32Z**: IFS 0.1 with lead 0 h into `/tmp/ecmwf_0p1`; 7/7 fields from the
  `-sfc` split and one snapshot.
Last `--bias` test: **2026-12-12T03:33Z** on the local 2026-12-11 18 UTC IFS artifact and
snapshots (ECMWF and GFS cycles both 18 UTC). Leads 0/3/6 h were compared on the
165 × 165 grid for `msl`, `10fg` and `mucape`; `tp` was `not_comparable` because its
ECMWF unit is still unverified (section 6.4). Legacy snapshots with no model prefix were
still read as IFS 0.25.


## 1. What was verified

| Item | IFS 0.25° | AIFS Single 0.25° |
|---|---|---|
| Cycle found | 2026-12-11 18 UTC | 2026-12-11 18 UTC |
| Cycle time | 2026-12-11T18:00Z | 2026-12-11T18:00Z |
| Index `Last-Modified` | 2026-12-12 00:27 UTC | 2026-12-11 23:45 UTC |
| Index size | 41,917 B | 30,312 B |
| Step-0 GRIB size (HEAD only) | 95,341,124 B | 61,544,106 B |
| Indexed fields | 194 | 126 |
| Distinct parameter codes | 57 | 33 |
| Level types | `pl`, `sfc`, `sol` | `pl`, `sfc`, `sol` |
| Pressure levels (hPa) | 10, 50, 100, 150, 200, 250, 300, 400, 500, 600, 700, 850, 925, 1000 | same list |
| Soil levels | 1, 2, 3, 4 | 1, 2 |
| Fields by level type | pl 140 / sfc 46 / sol 8 | pl 97 / sfc 25 / sol 4 |
| GRIB decode test | yes, one field (`2t`) | yes, one field (`2t`, 2026-12-12T03:33Z) |
| Paraguay subset | 44 × 44 cells = 1,936 cells | 1,936 cells |
| Published step cadence | 3-hourly to 144 h | **6-hourly** (verified: step 3 → 404) |
| 0.1° tier | split `-sfc` / `-pl` | not published (404) |

At that moment the 00 UTC cycle of 2026-12-12 was still absent (HTTP 404 on the index),
so the newest published cycle was 18 UTC on 2026-12-11. This is consistent with the
published latency: the 0.25° IFS files become visible several hours after the cycle time.
It is an observation, not an SLA.

The decode test used `terra` 1.9.50 with GDAL 3.13.3 (GRIB raster driver present). It
fetched **one field** of step 0, `2t` (2 m temperature), with an HTTP byte-range request
of 319,270 B. `terra::rast` returned one band named `TMP_2-HTGL` with unit `C`, on a
1440 × 721 global grid (0.25°). The `config.yml` bounding box
`[-63.5, -30.5, -52.5, -19.5]` cropped to 1,936 cells; the observed sample had
min 20.24, mean 27.90 and max 36.99 in the unit reported by GDAL. The unit conversion
and the values themselves still need independent verification before operational use.

The full step-0 file (61–95 MB) was **not** downloaded. Only its size was read with
HTTP HEAD and documented here.

The 0.1° tier was checked separately on the same cycle: `ifs/0p1/oper/...-0h-oper-fc-sfc.index`
and `...-fc-pl.index` both returned HTTP 200, and the `-sfc` index contained all seven
fields used by `--fetch` (`2t`, `10u`, `10v`, `msl`, `10fg`, `mucape`, `tp`). A live
`--fetch --resolution 0p1 --leads 0` run decoded 7/7 fields (section 6.5). AIFS has no
0.1° directory at this endpoint (HTTP 404), and AIFS 0.25 only publishes 6-hourly steps:
step 0/6/12/18/24/48/72/96/120/144 returned HTTP 200 while step 3/9 returned 404.

No ecCodes command-line tools (`grib_ls`, `codes_info`, `grib_dump`) are installed on
the probe machine. GDAL's GRIB driver is enough to read the field, but ecCodes remains
the reference decoder and should be part of the production image.

## 2. URL and cycle convention

Verified pattern:

```text
https://data.ecmwf.int/forecasts/<yyyymmdd>/<HH>z/<model>/<resolution>/<stream>/
  <yyyymmdd><HH>0000-<step>h-<stream>-<type>[-<split>].<format>
```

- `model`: `ifs` (`--model ifs`, default) or `aifs-single` (`--model aifs`).
- `resolution`: `0p25` (default) or `0p1` (IFS only). `--resolution 0.25` / `0.1` are
  accepted aliases.
- `stream` / `type`: `oper` / `fc` for the deterministic forecast.
- `split`: absent for 0.25°; `sfc` or `pl` for the 0.1° IFS tier.
- `format`: `grib2`, plus a small `index` text file with one JSON record per field.
- Each index record has `_offset` and `_length`, so a single field can be fetched with
  `Range: bytes=<offset>-<offset + length - 1>`.
- Cycles: 00, 06, 12 and 18 UTC.
- IFS 0.25° is a single combined file per step and publishes 3-hourly steps to 144 h
  (then 6-hourly to 360 h). AIFS 0.25° is also a single file per step but was verified to
  publish **6-hourly steps only**; a 3 h or 9 h lead has no index and is `lead_missing`.
- The 0.1° IFS tier is split into `-sfc` and `-pl`; `--fetch` reads only `-sfc` because
  the fixed field set has no pressure-level parameter. AIFS has no 0.1° tier.
- ECMWF keeps a rolling archive of the latest runs (about 4 days / 12 runs). There is no
  long-term archive at this endpoint; historical data requires a separate arrangement.
  This remains true regardless of model or resolution: the upstream files rotate.

The probe checks only the last 24 h, newest cycle first. A 404 is expected while a cycle
is still being published and is recorded in the report, not treated as a failure.

## 3. Fields advertised by ECMWF

Parameter codes below are the raw ECMWF `shortName` values copied from the index. No
semantic mapping has been approved yet.

**IFS surface fields (46 codes):**
`100u, 100v, 10fg, 10u, 10v, 2d, 2t, asn, cp, ewss, hcc, lcc, lsm, mcc, mn2t3, msl,
mucape, mx2t3, nsss, ptype, ro, rsn, sd, sdor, sf, sithick, skt, slor, sp, ssr, ssrd,
str, strd, sve, svn, tcc, tciw, tclw, tcrw, tcw, tcwv, tp, tprate, ttr, z, zos`

**AIFS surface fields (25 codes):**
`100u, 100v, 10u, 10v, 2d, 2t, cp, fscov, hcc, lcc, lsm, mcc, msl, rowe, sdor, sf, skt,
slor, sp, ssrd, strd, tcc, tcw, tp, z`

Relevant gaps for Ára Alert:

- AIFS has **no `10fg`** (10 m gust), **no `mucape`/CAPE** and **no `tprate`**, so it
  cannot replace the gust and instability diagnostics that the severe-wind trigger needs.
  In `--fetch --model aifs` those three parameters are hard-coded as
  `missing_in_index` with `values: null`; nothing is derived from IFS or another model.
- AIFS has no `tcwv`; only accumulated `tp` and `cp`.
- AIFS 0.25° publishes 6-hourly steps only (verified on the 2026-12-11 18 UTC cycle). A
  lead such as 3 h is reported as `lead_missing`; it is not interpolated.
- AIFS has no 0.1° tier at this endpoint. `--model aifs --resolution 0p1` is rejected.
- Both models lack radar reflectivity and lightning fields. Those must keep coming from
  GOES/GLM, not from this source.
- Pressure-level temperature, wind, humidity and geopotential are available, but no
  level selection, interpolation or derived index has been validated.

## 4. Licence and attribution

ECMWF Open Data is published under **CC BY 4.0**. The attribution text already approved
for the project is:

> Contains modified ECMWF IFS/AIFS data (CC BY 4.0).

Conditions that matter for the product:

- Attribution must remain visible in the web app, API responses and any redistributed
  figure or CAP message that uses the data.
- The licence does not imply endorsement by ECMWF and gives no warranty.
- ECMWF asks users not to imply that modified products are official ECMWF products.
  Ára Alert is already "NO OFICIAL DMH"; it is also not an ECMWF product.
- Redistribution of the derived JSON is allowed with attribution, but the upstream GRIB
  files should not be mirrored as a substitute for ECMWF's service.
- There is no SLA. The endpoint can be delayed, throttled or changed. A production
  ingestion needs a fallback (GFS/GEFS or DWD ICON) and a health check.

## 5. What the probe mode does

`scripts/fetch_nwp_ecmwf_open.R`:

```bash
# Offline checks: URL building, cycle selection, index parsing, units, JSON writing.
Rscript scripts/fetch_nwp_ecmwf_open.R --selftest

# Network probe, default report path.
Rscript scripts/fetch_nwp_ecmwf_open.R --probe

# Network probe to a temporary report.
Rscript scripts/fetch_nwp_ecmwf_open.R --probe --out /tmp/ecmwf_probe.json

# Probe only one model (no --model keeps the historical both-model inventory).
Rscript scripts/fetch_nwp_ecmwf_open.R --probe --model aifs --out /tmp/ecmwf_probe_aifs.json

# Multi-lead field fetch for Paraguay (section 6).
Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --leads 0,3 --out /tmp/ecmwf_multi
```

It sends HTTP HEAD requests for the step-0 `.index` of each candidate cycle for both
models (or only the model selected with `--model`), then downloads the index (tens of KB)
and summarises it. If terra exposes the GDAL GRIB driver, it downloads exactly one field
with a byte-range request, decodes it, crops Paraguay and records the result. The full
step is never downloaded. `--probe` always uses the 0.25° tier; `--resolution 0p1` is
rejected in probe mode and only works with `--fetch` (section 6.5).

Report fields include: timestamp, cycle found per model, URLs, HTTP status of every
attempt, index size, field/parameter inventory, pressure and soil levels, GRIB driver
status, decode result, source extent, bbox, subset statistics, limitations and errors.

Exit code is 0 for every completed probe, including "no GRIB support" and "no cycle
found". Exit code 2 is reserved for a bad command line and 1 for an unexpected internal
error. A missing GRIB decoder therefore does not break `make audit` or CI.

The report is written to `datos/outputs/ecmwf_open/ecmwf_open_probe.json` by default. It
is a probe artifact, not a forecast product, and must not be consumed by the alert engine.

## 6. Fetch mode (`--fetch`): multiple leads and a basic archive

`Rscript scripts/fetch_nwp_ecmwf_open.R --fetch` writes
`datos/archive/nwp/ecmwf_open_latest.json` for **IFS 0.25** by default. Every other
model/resolution combination gets its own file:
`datos/archive/nwp/ecmwf_open_<model>_<resolution>_latest.json` (for example
`ecmwf_open_aifs_0p25_latest.json` or `ecmwf_open_ifs_0p1_latest.json`). `--out` overrides
it: a path ending in `.json` is used verbatim, anything else (including
`--out /tmp/ecmwf_multi`) is treated as a directory and the model-specific default file
name is appended. The artifact is internal and diagnostic; it is not a forecast product.

| Option | Default | Meaning |
|---|---|---|
| `--model` | `ifs` | `ifs` or `aifs` (`aifs-single` accepted as alias); `--probe` with `--model` inventories only that model |
| `--resolution` | `0p25` | `0p25` or `0p1` (IFS only; `0.25`/`0.1` accepted as aliases). 0.1° reads the `-sfc` split |
| `--leads` | `0,3,6` | comma-separated lead hours, sorted and de-duplicated, accepted range **0–48** |
| `--archive-dir` | `datos/archive/nwp/ecmwf_open/` | directory for immutable per-model/resolution/cycle/lead snapshots |
| `--keep-runs` | `8` | number of newest forecast cycles retained; older snapshots and manifest lines are pruned |
| `--out` | model-specific latest file | latest-lead artifact (file, or directory that gets the default name) |

The 0.25° IFS tier remains the priority. AIFS 0.25 is supported with its documented gaps,
and IFS 0.1 is supported for surface fields only (section 6.5). `--model aifs
--resolution 0p1` is rejected because AIFS has no 0.1° tier.

What the mode does:

1. Sends HTTP HEAD requests for the step-0 `.index` of the four runs of the selected
   model/resolution in the last 24 h (00/06/12/18 UTC), newest first, and keeps the first
   one that returns HTTP 200.
2. For each requested lead, uses `step = lead` (no interpolation) and downloads that
   step's **own** index. For 0.1° the URL is `...-<lead>h-oper-fc-sfc.index`. A missing
   step (HTTP 404, e.g. AIFS 3 h, or a step outside the published horizon) is recorded as
   `lead_missing` with every field's status set to `lead_missing`; the other leads
   continue and the process still exits 0.
3. Parses `_offset` / `_length` from that index and downloads **only** the GRIB message of
   each required field with `Range: bytes=<offset>-<offset + length - 1>`. The full step
   file (61–95 MB at 0.25°, larger at 0.1°) is never downloaded.
4. For AIFS, `10fg` and `mucape` (and `tprate`, which is not in the fetched set) are
   written as `missing_in_index` with `values: null` before any index lookup. They are
   never substituted from IFS.
5. Decodes with terra/GDAL (rotating a 0..360 grid when present), crops a padded 1° window
   around `[-63.5, -28.5, -53.5, -19.0]` and resamples bilinearly to the national
   165 × 165 grid from `config.yml`. Each field is stored as 27,225 values in
   **row-major north-to-south order**: the first 165 numbers are the northern row, west to
   east, and the last 165 are the southern row.
6. Converts units explicitly and records `unit_reported`, `unit_assumed`, `conversion`
   and the final `unit`. Missing cells stay `null`; they are never zero-filled.
7. Writes one immutable snapshot per model/resolution/cycle/lead that produced at least
   one field under `--archive-dir`, computes its SHA-256 and appends one line per snapshot
   to `ecmwf_open_manifest.jsonl` in the same directory.
8. Writes the latest artifact for the **highest lead that produced at least one field**
   (if nothing decoded, the highest requested lead is used so the report still explains
   what was attempted).
9. Applies retention **after** the current snapshots and manifest lines are written: the
   `--keep-runs` newest cycles are kept and older snapshots/manifest lines are removed.
   The cycle of the current run is never pruned (section 6.2).

### 6.1 Snapshot naming and manifest

Snapshot file:
`ecmwf_open_<model>_<resolution>_<yyyymmddTHHMMZ>_<NNNh>.json`, for example
`ecmwf_open_ifs_0p25_20261211T1800Z_003h.json` or
`ecmwf_open_aifs_0p25_20261211T1800Z_000h.json`. The model/resolution prefix prevents
IFS/AIFS and 0.25/0.1 from overwriting each other. Each snapshot repeats the per-lead
contract (`model`, `model_key`, `model_path`, `resolution`, `cycle_utc`, `step_hours`,
`fields`, `available_fields`, `missing_fields`, `index_url`, `terra`, `limitations`,
`status`) so it can be audited without the latest artifact.

Snapshots written by older versions use `ecmwf_open_<yyyymmddTHHMMZ>_<NNNh>.json` (no
prefix). They are still recognised as **IFS 0.25** when reading, pruning or comparing, so
existing archives remain usable.

`ecmwf_open_manifest.jsonl` is append-only and records:

```text
timestamp_utc, source, model, resolution, cycle_utc, lead_hours, rel_path, bytes,
sha256, status (created | exists_unchanged), available_fields, missing_fields
```

An existing snapshot is **never overwritten**. A second run in the same cycle recomputes
the hash, reports `unchanged`/`exists_unchanged` and does not add a duplicate manifest
line. If no hasher is available, `sha256` is `null`; a fake hash is never written.

This archive is a **rolling local cache**, not a long-term archive: ECMWF only keeps about
4 days (~12 runs) and `datos/archive/` is gitignored. It does not replace the auditable
archive required by the project.

### 6.2 Retention and pruning (`--keep-runs`)

A "run" is one forecast cycle (not one lead). After the current run has appended its
snapshots and manifest lines, `--keep-runs N` (default `8`) keeps the `N` newest cycles by
`cycle_utc`. Every snapshot whose file name matches either the prefixed or the legacy
pattern above and whose cycle is older is deleted, and the manifest is rewritten keeping
the lines of the retained cycles in their original order. The current run's cycle is
always retained, even if its timestamp is older than the newest `N` (clock skew or a
replayed archive).

IFS and AIFS can share `--archive-dir`. Snapshots never collide because the model and
resolution are part of the file name, but retention counts **shared cycles**: a run of one
model can prune old cycles of the other. That is acceptable for a rolling cache; use
separate `--archive-dir` paths if each model must have its own retention window.

The rule is deliberately deterministic and conservative:

- Ordering is by `cycle_utc` descending; equal timestamps are broken by the ISO string.
- `--keep-runs 1` keeps the current cycle only.
- Files that do not match the snapshot pattern (for example a README or a temporary file)
  are never deleted.
- Manifest lines whose `cycle_utc` cannot be parsed are preserved; they cannot be proven
  old.
- The manifest is append-only **during** the run. Pruning is a final compaction that
  rewrites the surviving lines in place; a second prune with the same arguments is a no-op.
- If a run writes or reuses no snapshot at all (no network, no cycle, no decoder), retention
  is skipped, so an offline run never prunes existing snapshots.
- A prune failure is reported under `archive.retention.error` and never aborts the run.

The latest artifact (`ecmwf_open_latest.json`) is outside the snapshot directory and is
not pruned. Retention only applies to the per-cycle snapshots and their manifest.

### 6.3 Field set, units and artifact contract

Field set and units:

| Parameter | Meaning | IFS | AIFS | Target unit | Conversion applied |
|---|---|---|---|---|---|
| `2t` | 2 m temperature | yes | yes | °C | K → °C when reported in K; °C left as is |
| `10u`, `10v` | 10 m wind components | yes | yes | m/s | km/h → m/s if reported in km/h |
| `10fg` | 10 m wind gust | yes | **no** | m/s | same rule as wind |
| `msl` | mean sea level pressure | yes | yes | hPa | Pa → hPa when reported in Pa |
| `mucape` | most-unstable CAPE | yes | **no** | J/kg | as reported |
| `tp` | total precipitation | yes | yes | mm | Explicit conversion: ECMWF IFS Open Data `tp` param 228 is documented in metres of water equivalent (×1000 → mm); AIFS param 228228 is kg m⁻² (numerically mm). The GRIB message carries no unit string, so `unit_assumed` records the documented source. The server only consumes `tp` after this conversion, de-accumulates it to a 3-hour interval mean (or lead mean when the previous same-cycle lead is absent), and blends it 50/50 with GFS hourly `rain_mmh`. Negative resampling overshoot is clipped to 0 mm. |

For AIFS the `10fg` and `mucape` rows are always written as `missing_in_index` with
`values: null`; `tprate` is likewise absent but is not part of the fetched set. No value
is copied from IFS and no gust/CAPE is derived from wind or temperature.

If a unit cannot be verified, it is **not** invented. The numbers are kept and the field
carries `unit`, `unit_reported` and `unit_assumed` as documented; an unrecognised `tp`
unit is reported as `unit: null` with `conversion: none_unit_unverified` rather than being
multiplied by 1000. Two magnitude heuristics are explicitly labelled in `conversion`
(`2t` above a median of 150 is treated as K, `msl` above 20,000 as Pa).

Top-level JSON contract (latest artifact):

```text
source, license, attribution, script, mode,
model, model_key, model_path, resolution, resolution_deg, step_hours,
leads_requested, leads_available,
generated_utc, fetched_utc, cycle_utc,
bbox (W,S,E,N), bbox_order, nx, ny, n_cells, row_order,
fields, available_fields, missing_fields, lead_results,
archive (dir, manifest, keep_runs, snapshots_written, snapshots_reused,
         retention (kept_cycles, snapshots_before/deleted/after,
                    manifest_lines_before/deleted/after, changed)),
network (reachable, head_attempts, candidates),
terra (version, GDAL version, GRIB driver, ecCodes CLI),
limitations, errors, status, index_url, index
```

`model` is the display label (`IFS 0.25`, `AIFS Single 0.25`, `IFS 0.1`), `model_key` is
`ifs`/`aifs`, `model_path` is the upstream directory, and `resolution` is `0p25`/`0p1`
with `resolution_deg` as the decimal spelling. The same four fields are repeated in every
snapshot and, as `model`/`resolution`, in every manifest line.

`leads_available` lists the requested leads that produced at least one field; `step_hours`,
`fields`, `available_fields`, `missing_fields`, `index_url` and `index` describe the
highest available lead (the “latest” artifact). `lead_results` is a per-lead summary keyed
by label (`0h`, `3h`, …):

```text
lead_hours, step_hours, status, index_url, index,
available_fields, missing_fields, field_status, errors,
snapshot (rel_path, bytes, sha256, status) or null
```

Per-field object (`fields.<param>`):

```text
field, status, unit, unit_reported, unit_assumed, conversion,
values (27,225 numbers, or null when nothing was decoded), n, min, max, mean,
bytes, offset, length, step, error
```

`status` is one of `ok`, `missing_in_index` (parameter not advertised **or known to be
absent for the model**, written as `null`), `lead_missing` (the per-step index for that
lead was unavailable, so the whole lead is `null`), `download_failed`, `decode_failed`,
`not_attempted` (no network/cycle/index) or `no_grib_decoder`. A missing field or lead
never aborts the other fields/leads.

The script exits **0** whenever the latest JSON could be written, including no network, no
cycle, no GDAL GRIB driver, missing leads and per-field failures, so `make audit` is never
broken by ECMWF. Exit code 2 is a bad command line and 1 an unexpected internal error.

Verified on 2026-12-12T03:00Z (IFS 0.25, leads 0/3 h) and 2026-12-12T03:31Z (IFS 0.25,
leads 0/12 h): seven fields decoded at every lead (27,225 values each), with immutable
snapshots and manifest lines. At step 0 `10fg` and `tp` were constant zero (224-byte
constant GRIB messages); GDAL reported no unit for the constant `tp` message, so that
field is written with `unit: null` and `conversion: none_unit_unverified`. At lead 3 h,
`10fg` ranged 2.2–20.5 m/s; at lead 12 h `10fg` reached 17.6 m/s and `tp` 0.06 in the
reported (still unverified) unit, so gusts and precipitation only become non-zero once a
later lead is fetched. GDAL reported `-` as the unit for the accumulated `tp` message, so
those numbers are kept unscaled and remain `unit: null`. Snapshot hashes were re-verified
with an independent SHA-256 check; a second run reported the snapshots as `unchanged`,
kept the same hashes and did not add manifest lines.

Verified on 2026-12-12T03:31Z against AIFS 0.25, cycle 2026-12-11 18 UTC, leads 0 h and
3 h. Lead 0 h decoded 5/7 fields (`2t`, `10u`, `10v`, `msl`, `tp`) and wrote one snapshot
named `ecmwf_open_aifs_0p25_20261211T1800Z_000h.json`; `10fg` and `mucape` were
`missing_in_index` with `values: null` (the manifest lists them under `missing_fields`).
Lead 3 h was `lead_missing` for every field because the step-3 index returned HTTP 404:
AIFS 0.25 is 6-hourly. The latest artifact was `fetch_partial`, which is the honest status
for a model with documented gaps.

Verified on 2026-12-12T03:32Z for IFS 0.1, cycle 2026-12-11 18 UTC, lead 0 h: the URL used
`...-0h-oper-fc-sfc.index`, 7/7 fields decoded (27,225 values each), and the snapshot was
`ecmwf_open_ifs_0p1_20261211T1800Z_000h.json`. The `-pl` split was not requested.

Known limitations of this mode:

- The **0.25° IFS deterministic tier** is the priority. AIFS 0.25 is supported with the
  documented gaps and 6-hourly steps; IFS 0.1 is surface-only (`-sfc` split). There is no
  ensemble ingestion and no pressure-level field handling. The per-lead loop covers one
  cycle and the requested leads only.
- AIFS `10fg` and `mucape` are impossible to obtain from this source and stay
  `missing_in_index`/`null`. AIFS is therefore **not** a replacement for IFS in the
  severe-wind or instability diagnostics.
- Leads are limited to 0–48 h and each lead is the step of the same number. There is no
  interpolation to fill a 3 h lead when AIFS publishes only 6 h steps; the gap is reported
  as `lead_missing`.
- `10fg` and `tp` can be zero at step 0 by construction (no gust signal; zero-length
  accumulation window). They must not be read as “no wind/no rain”. At later leads `tp` is
  a non-zero accumulation, but GDAL reports its unit as `-`, so it stays
  `unit: null` / `none_unit_unverified` until an ecCodes reference check is done.
- The local snapshots are a rolling cache, not a long-term archive; ECMWF itself keeps
  only about 12 runs. `--keep-runs` (default 8 cycles) now bounds the local directory, but
  it is a local retention rule, not a production recorder or a disk-quota policy.
- Resampling to 165 × 165 is bilinear in EPSG:4326; no orographic correction or local-grid
  validation was done.
- No station or observational comparison was performed. The `--bias` report is a
  model-to-model ECMWF-vs-GFS disagreement (section 6.4), not forecast skill, and the
  values are not approved for any alert threshold.
- The artifact is **not connected to `clima-server`**, to the web app or to the alert
  engine. Snapshot SHA-256 hashes are local; they are not registered in `MANIFEST.json`.

### 6.4 Model-to-model bias (`--bias`)

```bash
Rscript scripts/fetch_nwp_ecmwf_open.R --bias
Rscript scripts/fetch_nwp_ecmwf_open.R --bias --out /tmp/ecmwf_bias.json
Rscript scripts/fetch_nwp_ecmwf_open.R --bias --ecmwf PATH --gfs PATH --archive-dir DIR
```

`--bias` reads the ECMWF latest artifact
(`datos/archive/nwp/ecmwf_open_latest.json`) and the GFS artifact
(`datos/archive/nwp/gfs_live_latest.json`). The latest ECMWF artifact carries only the
highest available lead, so the per-model snapshots in `--archive-dir` are also read when
present to cover the other leads of the **same cycle, model and resolution**. Snapshots
from another cycle or model are ignored; legacy unprefixed snapshots are treated as IFS
0.25. The report is written to `datos/outputs/ecmwf_bias_report.json` by default.

`--bias` takes the model and resolution from the artifact metadata, not from the command
line; `--model` and `--resolution` are rejected in bias mode. For AIFS the report carries
a limitation and `10fg`/`mucape` stay `not_comparable` because the model does not publish
them.

Both models are already on the same national 165 × 165 grid, in row-major
north-to-south order, with the bounding box `[-63.5, -28.5, -53.5, -19.0]` (W, S, E, N).
No independent regridding is applied. Only leads present in both artifacts are compared.
GFS values are used exactly as written by `fetch_nwp_gfs.R` (already rounded, and
`qnh_hpa` falls back to 1013 hPa when PRMSL is missing there), so preprocessing
differences are part of the reported disagreement.

| ECMWF field | GFS field | GFS unit | Conversion before comparison | Gate |
|---|---|---|---|---|
| `msl` | `qnh_hpa` | hPa | none | ECMWF `unit` must be `hPa` |
| `10fg` | `gust_kmh` | km/h | m/s × 3.6 | ECMWF `unit` must be `m/s` |
| `mucape` | `cape_jkg` | J/kg | none | ECMWF `unit` must be `J/kg` |
| `tp` | `rain_mmh` | mm/h | none | ECMWF `unit` must be `mm`; otherwise `not_comparable` |

For every field and lead the report records `n_valid` (cells with both values finite),
mean bias (`mean(ECMWF − GFS)`, positive means ECMWF is higher), MAE, RMSE and Pearson
correlation. Correlation is `null` when either sample has zero variance or `n_valid < 2`.
A missing ECMWF field, a missing GFS vector, a grid-size mismatch or an unverified unit is
written as `status: not_comparable` with an explicit `reason`; nothing is zero-filled or
unit-guessed. If the ECMWF and GFS cycles differ, a limitation is added because the
comparison is not time-aligned at the boundary.

Verified on 2026-12-12T03:15Z and re-checked at 2026-12-12T03:33Z with the local
artifacts of cycle 2026-12-11 18 UTC (both models on the same cycle): common leads 0, 3
and 6 h. `msl`, `10fg` and `mucape` produced `status: ok` with 27,225 valid cells each;
`tp` was `not_comparable` at every lead because the ECMWF `tp` unit is still `null`
(`none_unit_unverified`). At lead 0 the ECMWF `10fg` field is constant zero, so its
correlation is `null` and its bias only reflects the GFS gust signal. The 03:33Z re-check
also read the two legacy unprefixed snapshots (`ecmwf_open_20261211T1800Z_000h.json` and
`_003h.json`) while the latest artifact supplied the 6 h lead, confirming backward
compatibility.

**This is model-to-model only.** It compares two NWP models, not a model against
observations. A non-zero bias is a disagreement between ECMWF and GFS, not evidence that
either model is wrong and not a forecast-error or skill score. Grid cells are spatially
correlated, so no significance test, effective sample size or multiplicity correction is
applied. `tp` is an accumulation over the lead window while `rain_mmh` is an instantaneous
hourly rate; when the ECMWF unit is verified as mm the comparison is numerically valid but
still not a like-for-like accumulation comparison. The report does not change any alert
threshold and is not connected to `clima-server`.

### 6.5 0.1° tier (`--resolution 0p1`)

The 0.1° IFS tier is split into `-sfc` and `-pl` files. `--fetch --resolution 0p1` reads
**only** the `-sfc` split, because the fixed field set (`2t`, `10u`, `10v`, `msl`, `10fg`,
`mucape`, `tp`) is entirely surface-level and the `-pl` split would only add pressure-level
parameters that this mode does not ingest. The URL becomes:

```text
https://data.ecmwf.int/forecasts/<yyyymmdd>/<HH>z/ifs/0p1/oper/
  <yyyymmdd><HH>0000-<step>h-oper-fc-sfc.index
  <yyyymmdd><HH>0000-<step>h-oper-fc-sfc.grib2
```

What was verified on 2026-12-12T03:32Z (cycle 2026-12-11 18 UTC, lead 0 h):

- The `-sfc` index contained all seven fetched parameters; `-pl` exists but was not read.
- Seven GRIB messages were downloaded by byte range and decoded, each resampled to
  27,225 cells.
- The snapshot was `ecmwf_open_ifs_0p1_20261211T1800Z_000h.json`, with
  `resolution: 0p1` in the JSON and manifest.
- A 0.1° GRIB message is roughly 1.4–2.9 MB per field (global 0.1° grid), so a run costs
  more than 0.25° but still far less than the full split file.

Constraints:

- `--model aifs --resolution 0p1` is a command-line error: AIFS has no 0.1° tier at this
  endpoint (HTTP 404).
- `--probe` does not handle 0.1° and rejects `--resolution 0p1`; it remains a 0.25°
  inventory tool.
- There is no merging of `-sfc` and `-pl`, no pressure-level field, and no claim that the
  0.1° grid improves the product until it is validated against stations. 0.25° remains the
  priority path and the default.
- The 0.1° and 0.25° artifacts never collide: snapshot names include the resolution and
  the latest file is `ecmwf_open_ifs_0p1_latest.json`.

## 7. Why it is not connected to `clima-server` yet

1. **No GRIB ingestion in the Rust service.** `clima-server` consumes gridded JSON/CSV,
   not GRIB2. Decoding, unit handling and regridding currently live only in the R
   probe/fetch script.
2. **Volume and cadence.** One 0.25° step is 61–95 MB and a 00/12 UTC run has 0–144 h
   every 3 h plus 150–360 h every 6 h. AIFS 0.25 is 6-hourly; IFS 0.1° is split and its
   surface half is larger than the combined 0.25° step. Downloading whole steps is
   impractical. A production design must fetch selected fields by byte range, cache them,
   and define exactly which leads and levels are needed.
3. **Field selection is not approved.** The alert engine needs 10 m wind, gusts, MSLP,
   precipitation and CAPE at specific leads. IFS provides them; AIFS does not provide
   gusts or CAPE. The script now records those gaps explicitly but a mixed IFS/AIFS
   strategy has not been validated.
4. **No bias or skill assessment against truth.** A model-to-model ECMWF-vs-GFS
   comparison now exists (section 6.4), but no comparison against DMH stations, METAR,
   GOES or radar has been done. The values decoded by GDAL (including the reported °C unit
   for `2t`) still need a reference check with ecCodes before being trusted.
5. **Archive policy.** The endpoint is a rolling archive of roughly 12 runs, regardless
   of model or resolution. The `--fetch` mode writes immutable
   per-model/resolution/cycle/lead snapshots with SHA-256 into a JSONL manifest and prunes
   to the `--keep-runs` newest cycles, but there is still no disk quota, production
   recorder, off-host copy or monitoring for these files. A shared archive directory makes
   the retention window apply to shared cycles, not to each model independently.
6. **Data contract and provenance.** There is no schema or `MANIFEST.json` entry for ECMWF
   fields; the local snapshot manifest is not the project's audit manifest, and the
   probe/fetch JSON is intentionally outside the data contract.
7. **Shadow mode.** The product is still in shadow mode. Adding a new NWP source before
   the SAP freeze and the G2 gate would change the evidence base without a protocol.
8. **Operational dependencies.** No monitoring, retry budget, disk quota, fallback or
   on-call runbook exists for this source. The probe's curl retries are not a substitute.

## 8. Phase 2 integration checklist

- [ ] Pin an ecCodes version in the runtime image and validate `2t` against ecCodes and
      GDAL; record the unit conversion explicitly.
- [ ] Select the minimum field set: `10u`, `10v`, `10fg`, `msl`, `tp`, `mucape` (IFS),
      plus the pressure levels needed by the diagnostics. Document every code and unit.
- [ ] Decide the role of AIFS: it cannot supply `10fg` or `mucape`, and its 6-hourly steps
      leave 3 h leads as `lead_missing`. A mixed IFS/AIFS policy needs an explicit
      fallback rule before any alert use.
- [ ] If 0.1° is adopted, define whether the `-pl` split is needed, merge it explicitly,
      and validate the finer grid against stations. The current `--fetch` reads `-sfc`
      only and must not be described as full 0.1° ingestion.
- [ ] Fetch fields by byte range from the index, not whole steps; store the index and the
      byte ranges used for each run. (`--fetch` does this per lead and records offsets in
      each snapshot, but it still does not store a copy of the index file.)
- [ ] Convert GRIB to a versioned gridded artifact (COG/Parquet/ONNX-friendly table) and
      add it to `datos/processed/` with a SHA-256 manifest.
- [ ] Add temporal and spatial alignment to the alert grid, including lead-time handling
      and the 0.25° → local grid interpolation method.
- [ ] Validate against DMH stations, METAR and radar; the current `--bias` report is
      model-to-model only (ECMWF vs GFS) and does not establish skill against truth.
- [ ] Replace the local `--keep-runs` rule with a production recorder: disk quota, health
      check, off-host copy and defined behaviour when ECMWF is late or unavailable.
- [ ] Wire the derived fields into `clima-server` behind a feature flag, with attribution
      in API responses and the web UI.
- [ ] Add the source to `DATA_SOURCES_LICENSES.md` status once the above is complete, and
      keep the CC BY 4.0 attribution in every output.

## 9. Reproduce

```bash
Rscript -e 'invisible(parse("scripts/fetch_nwp_ecmwf_open.R"))'
Rscript scripts/fetch_nwp_ecmwf_open.R --selftest
Rscript scripts/fetch_nwp_ecmwf_open.R --probe --out /tmp/ecmwf_probe.json
Rscript scripts/fetch_nwp_ecmwf_open.R --probe --model aifs --out /tmp/ecmwf_probe_aifs.json

# IFS 0.25 (legacy latest file name)
Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --leads 0,12 --out /tmp/ecmwf_ifs \
  --archive-dir /tmp/ecmwf_ifs_archive --keep-runs 8
python3 -c "import json;d=json.load(open('/tmp/ecmwf_ifs/ecmwf_open_latest.json'));print(d['status'],d['model_key'],d['resolution'],d['leads_available'],d['fields']['10fg']['step'])"

# AIFS 0.25: 10fg/mucape are null and 3 h is lead_missing (6-hourly model)
Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --model aifs --leads 0,3 \
  --out /tmp/ecmwf_aifs --archive-dir /tmp/ecmwf_aifs_archive
python3 -c "import json;d=json.load(open('/tmp/ecmwf_aifs/ecmwf_open_aifs_0p25_latest.json'));print(d['status'],d['leads_available'],d['lead_results']['3h']['status'],d['fields']['10fg']['status'],d['fields']['10fg']['values'],d['fields']['mucape']['status'])"

# IFS 0.1 surface split (IFS-only; -sfc, not -pl)
Rscript scripts/fetch_nwp_ecmwf_open.R --fetch --resolution 0p1 --leads 0 \
  --out /tmp/ecmwf_0p1 --archive-dir /tmp/ecmwf_0p1_archive
python3 -c "import json;d=json.load(open('/tmp/ecmwf_0p1/ecmwf_open_ifs_0p1_latest.json'));print(d['status'],d['resolution'],d['index_url'])"

cat /tmp/ecmwf_aifs_archive/ecmwf_open_manifest.jsonl
Rscript scripts/fetch_nwp_ecmwf_open.R --bias --out /tmp/ecmwf_bias.json
python3 -c "import json;d=json.load(open('/tmp/ecmwf_bias.json'));print(d['status'],d['leads_common'],d['fields']['tp']['by_lead'])"
```

`--selftest` performs no network access and does not need `terra`; it exercises model and
resolution parsing, the IFS/AIFS gap table, lead parsing (0–48 h), the identity
lead-to-step mapping, step-aware field selection, SHA-256, snapshot naming/immutability,
legacy-name recognition, retention/pruning (idempotence and current-cycle protection) and
the bias statistics on synthetic 165 × 165 arrays. `--probe`, `--fetch` and `--bias` need
the artifacts on disk; `--probe` and `--fetch` also need outbound HTTPS to
`data.ecmwf.int` and, to decode GRIB, `terra` with the GDAL GRIB driver. A machine without
the decoder prints `no_grib_decoder` and still exits 0.

## 10. Change log

- 2026-12-15: `clima-server` deterministic blend now aligns ECMWF artifacts to
  the live GFS/GEFS base by valid time instead of requiring the exact same
  cycle; payload `cycle_utc` remains the GFS/GEFS cycle and unmatched leads are
  reported as skipped.

- 2026-12-12: first probe. IFS and AIFS 18 UTC cycles found; one `2t` field decoded with
  terra/GDAL; no integration. Document created.
- 2026-12-12: minimal `--fetch` mode added. Seven IFS fields (`2t`, `10u`, `10v`, `msl`,
  `10fg`, `mucape`, `tp`) fetched by byte range, converted explicitly, resampled to
  165 × 165 and written to `ecmwf_open_latest.json`; contract and limitations documented.
  Still not connected to `clima-server`.
- 2026-12-12: `--fetch` extended to multiple leads (`--leads`, default `0,3,6`) and a basic
  archive (`--archive-dir`). Each lead uses its own per-step index; immutable snapshots
  and an append-only `ecmwf_open_manifest.jsonl` with SHA-256 were added. Missing leads
  and fields are recorded as `lead_missing`/`missing_in_index` and do not abort the run.
  Latest artifact now carries the highest available lead plus `leads_available` and
  `lead_results`. Still 0.25° IFS only, still not validated against observations and still
  not connected to `clima-server`.
- 2026-12-12: deterministic retention added (`--keep-runs`, default 8 cycles). After the
  current snapshots and manifest lines are appended, older cycles are pruned by
  `cycle_utc`; the current cycle is never removed, non-matching files are untouched and a
  second prune is a no-op. The retention summary is reported under `archive.retention`.
- 2026-12-12: `--bias` added. ECMWF `msl`, `10fg` and `mucape` are compared against GFS
  `qnh_hpa`, `gust_kmh` and `cape_jkg` on the shared 165 × 165 grid per common lead, with
  mean bias (ECMWF − GFS), MAE, RMSE, correlation and valid-cell counts. `tp` is compared
  only when its ECMWF unit is verified as mm; it is currently `not_comparable` because the
  unit remains `null`. The report is **model-to-model only**, not validation against truth.
- 2026-12-12: `--model ifs|aifs` and `--resolution 0p25|0p1` added. AIFS 0.25 uses
  `aifs-single/0p25/oper`, is 6-hourly and omits `10fg`, `mucape` and `tprate`; those
  fields are `missing_in_index`/`null`, never derived from IFS. IFS 0.1 surface is read
  from the `-sfc` split. Leads are validated 0–48 h without interpolation, snapshots and
  manifest carry model/resolution, and legacy IFS 0.25 names remain readable.
