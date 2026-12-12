# GOES-19 quantitative products: bands, diagnostics and output contract

**Status:** ingestion/research helper. The JSON summary is served at
`GET /api/goes/products.json` and the wake-low detector consumes its areal
cold-cloud fraction; a compact **numeric grid** is now written for the Rust
server (`goes19_numeric_latest.json`, §5.4, including a GLM flash-density proxy
and per-cell MFA/TOE proxies) but the hazard engine does not consume it yet.
`shadow_mode` remains `true`; nothing here can raise an alert.
**Code:** [`scripts/fetch_goes_products.R`](../scripts/fetch_goes_products.R)
**Schema:** [`schemas/goes_products.schema.json`](../schemas/goes_products.schema.json)
**Last reviewed:** 2026-12-12

## 1. What the script does

`fetch_goes_products.R` downloads the latest available GOES-19 ABI L2 CMIPF full-disk
frames for three infrared bands, projects them onto a fixed Paraguay window and derives
the cloud-top diagnostics that the nowcasting work needs:

1. brightness temperature (BT) at 10.3 µm in degrees Celsius;
2. brightness-temperature differences BTD(C08−C13) and BTD(C13−C15) in kelvin;
3. cloud-top cooling rate dBT/dt in K min⁻¹, from the previous archived C13 grid;
4. a geometric cloud-top parallax correction (approximate, not a retrieval);
5. flash counts from the last GLM-L2-LCFA records, a per-cell flash-density proxy
   in the numeric grid, per-cell MFA and TOE proxies derived from the LCFA
   per-flash records, plus an explicit availability record for the gridded GLM
   products that this feed does **not** contain;
6. a grid-cell flash-rate change (with an uncalibrated doubling-plus-floor jump proxy)
   against the previous numeric grid, and an overshooting-top proxy from BT and
   BTD(C08−C13). Both are research diagnostics, not alert triggers.

The output is one JSON summary, one flat numeric-grid JSON, an archived C13 GeoTIFF per
processed frame, and optional diagnostic PNG/CSV files. No numeric array is repeated
between the summary and the grid file. NOAA data are public domain. Ára Alert is
**NO OFICIAL DMH** and this is not an official DMH/DINAC product.

The script writes its products only to the two output directories it is given. Downloads
go to `--cache-dir` when supplied, otherwise to a temporary directory. It never writes to
`datos/raw/` or `auditoria/fase0_linea_base/`.

## 2. Source products and bands

| Item | Value |
|---|---|
| Bucket | `s3://noaa-goes19` (HTTPS endpoint `https://noaa-goes19.s3.amazonaws.com`) |
| ABI product | `ABI-L2-CMIPF` (Level 2 Cloud and Moisture Imagery, full disk) |
| GLM product | `GLM-L2-LCFA` (Level 2 Lightning Detection: events, groups and flashes) |
| Band C08 | 6.2 µm, water-vapour channel |
| Band C13 | 10.3 µm, clean longwave infrared window (the reference band) |
| Band C15 | 12.3 µm, longwave infrared window |

Band selection:

- The reference band is **C13** if any C13 scan exists, otherwise C08, otherwise C15.
- The reference time is the latest scan of that band found in the lookback window.
- For each band, the scan closest in time to the reference is used, provided the offset
  is at most **900 s**. A band outside that tolerance is treated as missing.
- The lookback window is `--max-hours` (default 4 h) of hourly S3 prefixes.

The brightness temperature comes from the ABI `CMI` variable (kelvin after the NetCDF
scale/offset applied by `terra`); the script subtracts 273.15 to report °C. Nothing is
synthesised: if a band cannot be found, downloaded or read, the frame is incomplete and
the JSON records why.

## 3. Derived diagnostics

### 3.1 Brightness temperature (C13)

`bt_c13_c = CMI(C13) − 273.15`, in °C, on a **165 × 165** grid over

```text
lon  −63.5 … −53.5        lat  −28.5 … −19.0        EPSG:4326
```

The cell size is about 0.091° in longitude and 0.086° in latitude (≈ 9.3 km east–west at
the domain's mean latitude and ≈ 9.5 km north–south). The grid is built with bilinear
projection from the GOES fixed grid (`+proj=geos +lon_0=-75.2 +h=35786023`, GRS80).

### 3.2 Brightness-temperature differences (BTD)

| Field | Formula | Meaning |
|---|---|---|
| `btd_c08_c13_k` | C08 − C13 | water-vapour minus IR-window difference (K) |
| `btd_c13_c15_k` | C13 − C15 | split-window difference (K) |

Both are computed on the same grid. They are differences of calibrated BT, not
radiances, and are reported before and after the parallax re-gridding (see §3.4).

### 3.3 Cooling rate

```text
cooling_rate = ( BT_C13(current frame) − BT_C13(previous frame) ) / Δt
```

- Units: **K min⁻¹**. Negative values mean the cloud top is cooling.
- The previous frame is the most recent `goes19_c13_bt_*.tif` in the same `--out-dir`.
- The previous frame is accepted only if `0.5 < Δt ≤ --max-cooling-minutes`
  (default **30 min**). An older file is reported as `stale_previous_frame` and the
  rate is `null`; it is never reported as a multi-hour rate.
- The current frame is archived **after** the comparison, so the next run can use it.
- The first run, or a run with no recent predecessor, yields `no_previous_frame` and a
  `null` cooling block.

The cooling block always reports `status`, the previous frame time and file, Δt, the grid
used (`grid`: `parallax_corrected`, `apparent` or `null`) and the statistics object.
Possible statuses: `ok`, `band_missing`, `no_previous_frame`, `stale_previous_frame`,
`previous_grid_unreadable`, plus `no_valid_delta` when the difference raster contains no
valid cells.

### 3.4 Parallax correction

Cloud tops are displaced away from the sub-satellite point when seen from a
geostationary satellite. The script applies the **GOES-R Product User Guide**
geostationary ellipsoid-ray intersection (`goes_ll` + `parallax_correct`), reused from
`scripts/analyze_goes.R`, with:

| Cloud-top BT (C13) | Assumed height | Displacement |
|---|---:|---|
| `BT < −52 °C` | 12 km | applied |
| `−52 °C ≤ BT < −35 °C` | 8 km | applied |
| `BT ≥ −35 °C` | 0 km | none |

The displaced pixels are re-gridded onto the regular Paraguay template with
nearest-neighbour interpolation inside a 0.15° search radius. Nearest neighbour is
intentional: it preserves the observed BT instead of smoothing it. The PUG equations use
the orbital radius `h + a = 42,164,160 m`; the JSON emits both `satellite_height_m`
(35,786,023 m) and `orbital_radius_m`.

This is a **crude operational first guess**, not a retrieved cloud-top height. It must
not be used for quantitative cloud-height studies. The JSON records both the corrected
and the apparent statistics (`stats` and `stats_apparent`) so the effect is auditable,
and reports `parallax.applied`, the geometry (`satellite_height_m`, `orbital_radius_m`),
displacement quantiles over all finite pixels (`mean_displacement_km`,
`p95_displacement_km`, `max_displacement_km`), the mean over displaced pixels only
(`mean_displacement_shifted_km`), the count of pixels moved more than 1 km, and the
height-class counts.

### 3.5 DQF masking

ABI L2 files carry a Data Quality Flag (`DQF`) per pixel:

- **DQF ≥ 2** (bad), **DQF < 0** (fill) or a missing/non-finite DQF value → masked to
  `null` and excluded from all statistics.
- **DQF = 1** (conditionally usable) → **retained**, not masked, and counted in
  `dqf_conditional_pixels`.
- **DQF = 0** (good) → retained.

Each `ok` band entry reports `n_total`, `n_valid`, `dqf_masked_pixels` and
`dqf_conditional_pixels`. If the band's DQF raster cannot be read or projected, the band
is kept without masking and both DQF counters stay `0`.

### 3.6 Statistics block

Every statistic is a `stat_block` object with the same shape:

```json
{"min": -78.4, "mean": -52.1, "max": 31.2, "sd": 9.8,
 "n_valid": 22770, "n_total": 27225, "fraction_valid": 0.8364,
 "unit": "degC", "status": "ok"}
```

`min`, `mean`, `max` and `sd` become `null` when no valid data remain; `n_valid` is `0`
and `status` is `no_valid_data`. BT statistics use a plausibility filter of
−110…60 °C, so impossible values are excluded from the summary (the raster itself is
not altered). `sd` is `null` for a single valid cell.

`cloud_fractions` reports the fraction of corrected C13 pixels below −35, −52, −60 and
−70 °C, or `null` if no valid pixel exists.

### 3.7 Flash-rate change and overshooting-top proxies (research only)

Two additional per-cell diagnostics are written to the **numeric grid only**. They are
not part of the summary schema, are not consumed by `clima-server`, and never trigger an
alert.

- **Flash-rate change** (`glm_flash_density_change`): current `glm_flash_density` minus
  the density in the previous run's numeric grid, in flashes per 10 min per cell. It is
  emitted only when the previous grid is 4–30 min older and contains a finite
  `glm_flash_density`. `glm_flash_density_change_per_min` divides by the separation.
  `glm_lightning_jump_proxy` is `1` when the cell already has ≥ 2 flashes per 10 min and
  the change is at least the larger of 2 and the previous density (a doubling rule with
  an absolute floor). This is **not** the storm-cell tracked 2σ lightning-jump algorithm:
  there is no object tracking, no cell-area normalisation and no calibration against
  severe reports.
- **Overshooting-top proxy** (`ot_proxy`): `1` where corrected C13 BT ≤ −55 °C **and**
  BTD(C08−C13) ≥ 0 K. A penetrating top is cold and the 6.2 µm channel approaches or
  exceeds the 10.3 µm temperature as the top enters the stratosphere. The cooling rate is
  deliberately not combined because it is computed on the apparent frame, not on this
  parallax-corrected grid. The threshold is uncalibrated and is not an operational OT
  product.

Both arrays follow the same row-major 165×165 indexing as `bt_c13_c`. When the input is
missing they are scalar `null`, with a status in `glm_lightning_jump_status`
(`no_current_density`, `no_previous_numeric`, `previous_unreadable`,
`previous_time_missing`, `previous_not_older`, `too_close`, `stale_previous`,
`previous_density_missing`, `invalid_delta` or `not_computed`).

## 4. GLM-L2-LCFA: what is actually available

GLM-L2-LCFA contains **event, group and flash records** — point lists with latitude,
longitude, time, radiant energy and footprint area. It does **not** contain the gridded
products:

| Product | Variable sought | Present in LCFA? |
|---|---|---|
| FED (flash extent density) | `flash_extent_density` | **no** |
| MFA (minimum flash area) | `minimum_flash_area` | **no** |
| TOE (total optical energy) | `total_optical_energy` | **no** |

What LCFA *does* carry, per flash, is a footprint area and a radiant energy:

| Field | Variable | Units | Storage in the file | Used for |
|---|---|---|---|---|
| Flash area | `flash_area` | m² | packed `short`, `_Unsigned = true`, scale/offset, `_FillValue = -1` | MFA proxy (§4.2) |
| Flash radiant energy | `flash_energy` | J | packed `short`, `_Unsigned = true`, scale/offset, `_FillValue = -1` | TOE proxy (§4.2) |
| Flash quality | `flash_quality_flag` | 1 | packed `short` | not used (see §8) |

Both are **packed integer** fields. The script reads the scale factor, offset,
`_Unsigned` flag and fill value from the file header at run time (via `ncdf4` or
`ncdump`), converts the fill to `null`, applies the scale/offset and only then
aggregates. Nothing is hardcoded: if the attributes cannot be read, the proxy is
`null` rather than a guess. In the GOES-19 files inspected for this document the
values are `flash_area` ≈ 152 601.9 m² per count and `flash_energy` ≈ 9.999 96e-16 J
per count with offset 2.8515e-16 J, which puts a single flash at roughly 6.7e7–3.8e9 m²
(≈ 67–3 800 km²) and 1e-15–3e-12 J.

The script inspects the NetCDF header (via `ncdf4` if installed, otherwise `ncdump`).
When a variable is genuinely absent it writes:

```json
"fed": null,
"availability": {
  "fed": {
    "available": false,
    "variable": "flash_extent_density",
    "reason": "variable absent from GLM-L2-LCFA header; NOAA publishes only event/group/flash records in this product"
  }
}
```

The same pattern applies to `mfa` and `toe`. The `fed`, `mfa` and `toe` fields are never
interpolated, invented or relabelled from point records. If a gridded variable were
genuinely present, `read_glm_grid()` would resample it; if the read fails, the field becomes
the read-failure object above instead of a statistics block. That is a contingency, not the
current NOAA feed. The LCFA point records are instead summarised into separate, explicitly
named proxies (`glm_flash_density`, `glm_mfa_proxy_m2`, `glm_toe_proxy_j`; §4.1, §4.2).

What the script does report from LCFA:

- up to `--glm-files` (default **6**, roughly 2 min) of the latest files;
- `flash_count_total` (all valid `flash_lat`/`flash_lon` points read);
- `flash_count_bbox` (those inside the Paraguay window);
- `flash_rate_per_min_bbox` = bbox count / window minutes;
- the observation window (`window_utc`, `window_minutes`) and `time_alignment`, which
  compares the ABI frame time with the GLM window midpoint (`offset_minutes`); the two
  feeds are not guaranteed to coincide;
- `glm.status` ∈ `ok`, `records_only`, `header_unavailable`,
  `available_but_unreadable`, `unavailable`, `download_failed`, `error`;
- `flash_read_status` ∈ `ok`, `partial`, `read_failed` (normal records branch only);
- `glm_products_in_bucket`, the top-level S3 prefixes under `GLM/` seen during the run;
- `header_variables`, the GLM NetCDF variable names, or `null` if no header reader works;
- `glm_flash_density` in the numeric grid (§4.1, §5.4): flash-centroid counts per
  cell, normalised to flashes per 10 minutes per cell, or `null` when it cannot be
  derived honestly;
- `glm_mfa_proxy_m2` and `glm_toe_proxy_j` in the numeric grid (§4.2, §5.4): per-cell
  minimum `flash_area` and summed `flash_energy`, or `null` when the records or the
  packed header attributes are unusable.

If a variable is declared in the header but its gridded field cannot be read, `fed`, `mfa`
or `toe` is not `null`: it becomes
`{"available": true, "variable": "...", "unit": "...", "status": "read_failed"}` instead
of a statistics block. Consumers must accept `null`, a statistics block, or that
read-failure object.

A GLM failure never discards the ABI products. The summary is written with the GLM
block degraded and a warning.

### 4.1 Flash-density proxy (not FED)

The numeric grid carries `glm_flash_density`, a **point-count proxy** built from the
LCFA flash records that were read for the current run:

1. every valid `flash_lat`/`flash_lon` centroid inside the Paraguay bbox is assigned to
   exactly one cell of the 165 × 165 template, using the same row-major
   north → south, west → east indexing as every other array (§5.4);
2. the cell count is normalised to a fixed ten-minute window:
   `glm_flash_density = count × 10 / glm_flash_density_window_min`, rounded to three
   decimals;
3. `glm_flash_density_window_min` is the span from the earliest file start to the latest
   file end among the LCFA files actually read (not the union of their scan durations).

The field is a **scalar `null`** when any of these is true:

- no LCFA file or flash record could be read (`flash_read_status` is `partial` or
  `read_failed`, or the GLM block is `unavailable`/`download_failed`/`error`);
- `window_minutes` is missing, non-finite or ≤ 0;
- no flash centroid falls inside the bbox.

It is never replaced with zeros, interpolated or filled from another source. Within a
valid array, a `0` means only that this cell received no flash centroid; it does not mean
that the cell's area had no lightning. Nor is it a lower bound in general: a partial read
is rejected outright instead of being reported as an undercount.

**Difference from FED.** FED (`flash_extent_density`) is a gridded NOAA product that
measures the *extent* of flash illumination per unit area and time (flashes km⁻² min⁻¹)
on its own projection and pixel footprint. The proxy here counts *flash centroids* — one
point per flash, roughly 2 km LCFA resolution — collapsed into ~9 km CMIPF-template cells,
and ignores flash area, optical energy and overlap. It is therefore **not FED**, not MFA
and not TOE: the values are not comparable with those products and must not be used as a
calibrated lightning density.

### 4.2 MFA and TOE proxies (not the operational products)

The numeric grid also carries `glm_mfa_proxy_m2` and `glm_toe_proxy_j`, built from
the **per-flash** variables `flash_area` (m²) and `flash_energy` (J) of the same LCFA
records used by the density proxy. They are proxies because the *definitions* differ
from the operational gridded products, not because the inputs are synthetic.

Aggregation, per cell of the 165 × 165 template, over the observation window:

| Array | Input | Aggregation | Unit | Window treatment |
|---|---|---|---|---|
| `glm_mfa_proxy_m2` | `flash_area` | **minimum** per cell | m² (rounded to the nearest m²) | minimum; window-invariant |
| `glm_toe_proxy_j` | `flash_energy` | **sum** per cell | J (rounded to 6 significant digits) | **total** over the window, not a rate |

Rules that hold for both arrays:

1. A flash contributes to exactly one cell — the one containing its **centroid** — using
   the same row-major north → south, west → east indexing as every other array (§5.4).
   A flash footprint that spans several cells is not split across them.
2. `flash_area` is the union of the ~8 km GLM sensor pixels that contained the flash, so
   the MFA proxy is typically of the order of 10⁸ m² — larger than a ~9 km template cell
   (≈ 8.7 × 10⁷ m²). The proxy is a minimum *of flash footprints*, not a fraction of the
   cell's area.
3. Within a valid array, a cell with no flash centroid carries `null` for MFA (there is no
   minimum of an empty set) and `0` for TOE (the sum of an empty set is zero). A TOE `0`
   therefore means "no flash centroid in this cell", not "no lightning anywhere in the
   cell's area".
4. `glm_mfa_proxy_window_min` and `glm_toe_proxy_window_min` repeat the LCFA span from
   §4.1 step 3, so the aggregation interval is self-describing.

Both fields are a **scalar `null`** — never a partial array — when any of the following
holds:

- `flash_read_status` is `partial` or `read_failed` (the per-flash records must be
  complete for the window, exactly as for the density proxy);
- `flash_area` or `flash_energy` is absent, or its scale/offset/`_Unsigned`/fill
  attributes cannot be read, or the records cannot be unpacked for every file used;
- `window_minutes` is missing, non-finite or ≤ 0;
- no flash centroid falls inside the bbox, or every value in the domain is non-finite.

**Difference from the operational products.** FED, MFA and TOE are produced by NOAA as
separate **gridded** GLM products on a fixed ~2 km grid with a per-minute cadence, and
with their own definitions and quality flags: MFA is the minimum area of flashes whose
*extent* overlaps a cell, and TOE is the optical energy accumulated per grid cell. They
are not distributed in the `noaa-goes19` S3 bucket used here — at the time of writing the
bucket exposes only `GLM-L2-LCFA/` — and no code in this repository reads them. Therefore:

- the proxies are computed on the ~9 km CMIPF template, not on the 2 km GLM grid;
- they are **not normalised per unit area or per minute**, cannot be compared cell-by-cell
  with the operational MFA/TOE, and must not be used as calibrated products;
- they inherit every limitation of the centroid assignment (§4.1): no footprint overlap,
  no flash splitting, no quality-flag filtering (`flash_quality_flag` values 1, 3 and 5 are
  kept), no correction for GLM detection efficiency;
- `flash_energy` is radiant energy at the sensor (~1e-15 J per flash), so TOE values are
  correspondingly small; that is why the array is rounded to six significant digits instead
  of a fixed number of decimals.

The summary fields `fed`, `mfa` and `toe` remain `null` and are unrelated to these proxies.

## 5. Outputs

### 5.1 JSON summary

`<out-dir>/goes19_products_latest.json` (default
`datos/archive/goes/goes19_products_latest.json`) is overwritten on every run. It is a
latest-state diagnostic, **not** an immutable raw observation. Schema:
`schemas/goes_products.schema.json`.

Top-level fields:

| Field | Type | Notes |
|---|---|---|
| `product` | string | constant `goes19_quantitative_products` |
| `schema_version` | string | `1.0.0` |
| `generated_utc` | ISO 8601 UTC | wall-clock time of the run |
| `status` | enum | `ok` (all three bands), `partial` (C13 plus a missing band), `unavailable` (no C13) |
| `frame_utc` | ISO 8601 UTC or null | reference scan time |
| `frame_label` | string | absent only in the `unavailable` payload |
| `reference_band` | `C08`/`C13`/`C15` | absent only in the `unavailable` payload |
| `bbox` | 4 numbers | `[xmin, ymin, xmax, ymax]` |
| `grid` | object | `nrow`, `ncol`, `crs`, `resolution_deg`, `resolution_km_approx` |
| `source` | object | bucket, ABI/GLM product names, licence |
| `bands` | object | `C08`, `C13`, `C15`; each `wavelength_um` plus `ok`, `missing`, `download_failed` or `read_failed` |
| `paths` | object | `json`, `archive_grid`, `csv`, `png` (relative or null); the numeric grid is a fixed sibling file, see §5.4 |
| `stats` | object | corrected BT, both BTDs, cooling rate |
| `stats_apparent` | object | same BT/BTD statistics without parallax |
| `cloud_fractions` | object | `bt_lt_m35`, `bt_lt_m52`, `bt_lt_m60`, `bt_lt_m70` |
| `parallax` | object | method, geometry, displacement diagnostics, caveat |
| `cooling` | object | previous-frame metadata, `grid` and `stats` |
| `glm` | object | flash counts, read status, availability, header variables |
| `warnings` | array of strings | every degradation encountered |

A band entry in `ok` state carries `wavelength_um`, `key`, `scan_utc`,
`delta_from_reference_s`, `bytes`, `n_total`, `n_valid`, `dqf_masked_pixels` and
`dqf_conditional_pixels`. A `missing` band carries `null` key and scan time; a download
or read failure carries the key, scan time and wavelength so the failure can be traced.

When no usable ABI frame exists, the script still writes a minimal JSON with `status:
"unavailable"`, `frame_utc: null`, the bbox and the warnings. That keeps monitoring
simple: the file always exists after a run.

The summary never carries the numeric arrays. `schemas/goes_products.schema.json` sets
`additionalProperties: false` on `paths`, so the grid is published as a **fixed-name
sibling file** of the summary (§5.4) rather than a new `paths` key. Consumers derive the
path from `--out-dir`; it is not negotiated through the summary.

**Server consumption.** `clima-server` serves the file verbatim at
`GET /api/goes/products.json` and reads `cloud_fractions.bt_lt_m60 >= 0.5` as the
cold-cloud gate of the live wake-low diagnostic (`crates/clima-server/src/ingest.rs`).
That status is exposed read-only; it does not set an alert level or dispatch a CAP
message. When the file is absent the endpoint returns a 200 stub
`{"status":"pending","note":"No quantitative GOES products yet."}` which is **not**
described by this schema.

### 5.2 Archived C13 GeoTIFF

`<out-dir>/goes19_c13_bt_YYYYMMDDHHMMSS.tif`, one file per processed frame:

- 165 × 165, EPSG:4326, Float32 (`FLT4S`) with DEFLATE compression;
- values are **C13 brightness temperature in °C**, already parallax-corrected when the
  correction succeeded;
- named with the scan time in UTC to the second;
- written atomically (temporary `.tmp.tif` then rename).

These files are the input for the next run's cooling rate. They are an archive of derived
grids, not raw ABI data.

### 5.3 Diagnostic CSV and PNG

`<products-dir>/goes19_products_latest.csv` — one row per grid cell, comma-delimited
UTF-8 with no quoting (all fields are numeric), empty string for missing values:

```text
lon,lat,bt_c13_c,btd_c08_c13_k,btd_c13_c15_k,cooling_rate_k_per_min
```

`<products-dir>/goes19_products_latest.png` — 1350 × 420 three-panel diagnostic: corrected
BT C13, BTD C08−C13, and dBT/dt (or BTD C13−C15 when no cooling raster exists).

Default `<products-dir>` is `datos/outputs/goes_products`. **If `--out-dir` is given
without `--products-dir`, the CSV/PNG go to `<out-dir>/products`**, not to the repository
default. `--no-csv` and `--no-figure` suppress them independently.

### 5.4 Compact numeric grid

`<out-dir>/goes19_numeric_latest.json` (default
`datos/archive/goes/goes19_numeric_latest.json`) is the machine-readable counterpart of the
summary. It lives in the **archive directory next to the summary**, not in
`<products-dir>`, and is overwritten on every run. It is written compactly
(`pretty = FALSE`), atomically (temporary `.tmp` then rename), and is **not** duplicated in
any other file.

Layout: `nx = 165`, `ny = 165`, `n_cells = 27,225`. Each array is flat and **row-major**:
rows run **north → south**, columns **west → east**, so element `0` is the north-west cell.
`glm_flash_density`, `glm_mfa_proxy_m2` and `glm_toe_proxy_j` follow the same order. Index a
pixel with `i = row * nx + col`; its centre is `lon = xmin + (col + 0.5) * (xmax − xmin) / nx`
and `lat = ymax − (row + 0.5) * (ymax − ymin) / ny`.

| Field | Type | Notes |
|---|---|---|
| `product` | string | constant `goes19_numeric_grid` |
| `schema_version` | string | `1.0.0` for this grid contract |
| `generated_utc` | ISO 8601 UTC | wall-clock time of the run |
| `status` | enum | `ok`, `partial`, `unavailable` — same value as the summary |
| `frame_utc` | ISO 8601 UTC or null | reference scan time |
| `bbox` | 4 numbers | `[xmin, ymin, xmax, ymax]`, identical to the summary |
| `nx`, `ny`, `n_cells` | integers | `165`, `165`, `27225` |
| `crs` | string | `EPSG:4326` |
| `order` | string | `row-major: rows north to south, columns west to east` |
| `rounding` | object | decimals applied per array (2, 2, 2, 3, 3, 3, 4 for the change arrays) |
| `units` | object | `degC`, `K`, `K`, `K min-1`, flash-density and change units, plus `m2`/`J` for the LCFA proxies |
| `null_representation` | string | JSON `null` = invalid, DQF-masked or missing cell (and a MFA cell with no flash) |
| `valid_definition` | string | `1` where `bt_c13_c` is finite, else `0` |
| `cooling_status` | enum | mirrors `cooling.status` of the summary |
| `cooling_grid` | string or null | `apparent_fixed_grid` when a C13 grid exists; `null` when there is none |
| `previous_frame_utc` | ISO 8601 UTC or null | scan of the differenced frame |
| `bt_c13_c` | 27,225 numbers or null | C13 BT, parallax-corrected, °C |
| `btd_c08_c13_k` | 27,225 numbers or null | C08 − C13, K |
| `btd_c13_c15_k` | 27,225 numbers or null | C13 − C15, K |
| `cooling_k_per_min` | 27,225 numbers or null | dBT/dt, K min⁻¹, apparent grid |
| `valid` | 27,225 integers or null | `1`/`0` mask derived from `bt_c13_c` |
| `glm_flash_density` | 27,225 numbers or null | flash-centroid density proxy, per 10 min per cell (§4.1) |
| `glm_flash_density_unit` | string | constant `flashes per 10 min per cell` |
| `glm_flash_density_window_min` | number or null | LCFA window span used for the normalisation |
| `glm_flash_density_note` | string | constant `proxy from LCFA flash centroids; not FED/MFA/TOE` |
| `glm_flash_density_change` | 27,225 numbers or null | current minus previous density, flashes per 10 min per cell (§3.7) |
| `glm_flash_density_change_per_min` | 27,225 numbers or null | change divided by the frame separation, per minute (§3.7) |
| `glm_lightning_jump_proxy` | 27,225 integers or null | `1` where the doubling-plus-floor rule fires; uncalibrated (§3.7) |
| `glm_lightning_jump_status` | string | `not_computed` or the reason the change was not emitted (§3.7) |
| `glm_lightning_jump_previous_frame_utc` | ISO 8601 UTC or null | frame used for the change |
| `glm_lightning_jump_delta_minutes` | number or null | separation between the two numeric grids |
| `glm_lightning_jump_note` | string | restates that this is not a storm-cell 2σ jump and not an alert trigger |
| `ot_proxy` | 27,225 integers or null | overshooting-top proxy from BT and BTD(C08−C13) (§3.7) |
| `ot_proxy_note` | string | threshold and caveat for the OT proxy |
| `glm_mfa_proxy_m2` | 27,225 numbers or null | per-cell minimum `flash_area`, m²; `null` where no flash centroid (§4.2) |
| `glm_mfa_proxy_unit` | string | constant `m2` |
| `glm_mfa_proxy_aggregation` | string | constant `minimum flash_area per cell over the observation window` |
| `glm_mfa_proxy_rounding` | string | constant `nearest m2` |
| `glm_mfa_proxy_window_min` | number or null | LCFA window span used |
| `glm_mfa_proxy_note` | string | constant `proxy from LCFA per-flash records; not the operational MFA/TOE product` |
| `glm_toe_proxy_j` | 27,225 numbers or null | per-cell sum of `flash_energy`, J (total over the window); `0` where no flash centroid (§4.2) |
| `glm_toe_proxy_unit` | string | constant `J` |
| `glm_toe_proxy_aggregation` | string | constant `sum of flash_energy per cell over the observation window (total, not a rate)` |
| `glm_toe_proxy_rounding` | string | constant `6 significant digits` |
| `glm_toe_proxy_window_min` | number or null | LCFA window span used |
| `glm_toe_proxy_note` | string | constant `proxy from LCFA per-flash records; not the operational MFA/TOE product` |
| `fed`, `mfa`, `toe` | null | always null; LCFA has no gridded fields (§4) |
| `lightning_note` | string | restates that the three lightning fields are null and that the `glm_*_proxy_*` arrays are local summaries |

`bt_c13_c`, `btd_c08_c13_k` and `btd_c13_c15_k` are the **parallax-corrected** grids, so
they match `stats`, `cloud_fractions` and the diagnostic CSV cell by cell.
`cooling_k_per_min` is computed on the stable apparent grid (§3.3) and is a **scalar
`null`** — not an array of nulls — when no previous frame was accepted; `cooling_status`
then reports `no_previous_frame`, `stale_previous_frame`, `previous_grid_unreadable` or
`band_missing`. When `status` is `unavailable` (no usable C13 frame) every array is a
scalar `null` and `frame_utc` is `null`, but the file is still refreshed so its timestamp
reflects the last attempt.

`glm_flash_density` is an array only when the LCFA flash records were fully readable, the
observation window was valid and at least one centroid fell inside the bbox; otherwise it
is a **scalar `null`** and `glm_flash_density_window_min` is `null` when the window itself
was unusable. A `0` inside a valid array means that cell received no flash centroid; a
`null` never appears inside a valid array. The array uses the same cell indexing as
`bt_c13_c`, so it can be overlaid directly, but it is a centroid-count proxy and is **not
FED** (§4.1).

`glm_mfa_proxy_m2` and `glm_toe_proxy_j` follow the same gating as the density proxy and
additionally require the packed per-flash variables to be readable for every LCFA file
(§4.2). They are **scalar `null`** when that fails; when they are arrays, the density,
MFA and TOE arrays are non-empty on exactly the same set of cells (every cell with a
flash centroid). Inside a valid MFA array, cells with no flash are `null`; inside a valid
TOE array, cells with no flash are `0`. The three arrays share the `bt_c13_c` indexing, so
they overlay directly, but their values are **not** the operational FED/MFA/TOE products.

Rounding: 2 decimals for BT and both BTDs, 3 for the cooling rate, the flash-density
proxy and the change array, 4 for the change per minute, the nearest m² for MFA and 6
significant digits for TOE (a per-flash radiant energy is ~1e-15 J). `-0` is normalised to
`0`. A typical file is **~0.5–1.0 MB** (≈ 0.6 MB with a full cooling array); the density,
change and OT arrays add little because most cells are zeros, and the MFA array adds
mostly `null`s.

Minimal example — **arrays shortened to three elements for readability; a real file always
holds exactly 27,225 entries per array**:

```json
{
  "product": "goes19_numeric_grid",
  "schema_version": "1.0.0",
  "generated_utc": "2026-12-12T02:31:04Z",
  "status": "ok",
  "frame_utc": "2026-12-12T02:30:20Z",
  "bbox": [-63.5, -28.5, -53.5, -19.0],
  "nx": 165, "ny": 165, "n_cells": 27225,
  "crs": "EPSG:4326",
  "order": "row-major: rows north to south, columns west to east",
  "rounding": {"bt_c13_c": 2, "btd_c08_c13_k": 2, "btd_c13_c15_k": 2, "cooling_k_per_min": 3, "glm_flash_density": 3},
  "units": {"bt_c13_c": "degC", "btd_c08_c13_k": "K", "btd_c13_c15_k": "K", "cooling_k_per_min": "K min-1", "glm_mfa_proxy_m2": "m2", "glm_toe_proxy_j": "J"},
  "null_representation": "JSON null marks an invalid, DQF-masked or missing cell",
  "valid_definition": "1 when bt_c13_c is finite on the corrected grid, 0 otherwise",
  "cooling_status": "ok",
  "cooling_grid": "apparent_fixed_grid",
  "previous_frame_utc": "2026-12-12T02:25:20Z",
  "bt_c13_c": [12.97, 12.31, null],
  "btd_c08_c13_k": [-4.12, -3.98, null],
  "btd_c13_c15_k": [1.87, 1.92, null],
  "cooling_k_per_min": [0.0, 0.0, null],
  "valid": [1, 1, 0],
  "glm_flash_density": [10, 10, 0],
  "glm_flash_density_unit": "flashes per 10 min per cell",
  "glm_flash_density_window_min": 2,
  "glm_flash_density_note": "proxy from LCFA flash centroids; not FED/MFA/TOE",
  "glm_flash_density_change": [8, 4, 0],
  "glm_flash_density_change_per_min": [0.8, 0.4, 0.0],
  "glm_lightning_jump_proxy": [1, 1, 0],
  "glm_lightning_jump_status": "ok",
  "glm_lightning_jump_previous_frame_utc": "2026-12-12T02:20:20Z",
  "glm_lightning_jump_delta_minutes": 10,
  "glm_lightning_jump_note": "grid-cell flash-rate change proxy; not a storm-cell tracked 2-sigma lightning jump; uncalibrated and not an alert trigger",
  "ot_proxy": [1, 1, 0],
  "ot_proxy_note": "1 where BT C13 <= -55 C and BTD(C08-C13) >= 0 K; uncalibrated overshooting-top proxy, not an operational OT product",
  "glm_mfa_proxy_m2": [70196874, 275828561, null],
  "glm_mfa_proxy_unit": "m2",
  "glm_mfa_proxy_aggregation": "minimum flash_area per cell over the observation window",
  "glm_mfa_proxy_rounding": "nearest m2",
  "glm_mfa_proxy_window_min": 2,
  "glm_mfa_proxy_note": "proxy from LCFA per-flash records; not the operational MFA/TOE product",
  "glm_toe_proxy_j": [1.53e-14, 1.71e-14, 0],
  "glm_toe_proxy_unit": "J",
  "glm_toe_proxy_aggregation": "sum of flash_energy per cell over the observation window (total, not a rate)",
  "glm_toe_proxy_rounding": "6 significant digits",
  "glm_toe_proxy_window_min": 2,
  "glm_toe_proxy_note": "proxy from LCFA per-flash records; not the operational MFA/TOE product",
  "fed": null, "mfa": null, "toe": null,
  "lightning_note": "GLM-L2-LCFA carries event/group/flash records only; no gridded FED, MFA or TOE product exists in this feed, so fed, mfa and toe are always null. glm_mfa_proxy_m2 and glm_toe_proxy_j are local summaries of the per-flash flash_area and flash_energy records, not those products."
}
```

In Rust, `serde_json::Value` or `Vec<Option<f64>>` both read the arrays as written; no
transpose is required. A pixel is usable only when `valid[i] == 1`; `null` in a numeric
array and `valid[i] == 0` always coincide.

## 6. Command line

```bash
# Offline geometry, statistics and parsing checks (no network, no files)
Rscript scripts/fetch_goes_products.R --selftest

# Normal run with the repository defaults
Rscript scripts/fetch_goes_products.R

# Explicit directories
Rscript scripts/fetch_goes_products.R \
  --out-dir /tmp/goes \
  --products-dir /tmp/goes/products
```

| Option | Default | Meaning |
|---|---|---|
| `--selftest` | — | run offline checks and exit |
| `--out-dir DIR` | `datos/archive/goes` | JSON + C13 GeoTIFF archive |
| `--products-dir DIR` | `datos/outputs/goes_products` | CSV and PNG |
| `--max-hours N` | `4` | hours of S3 listings to scan |
| `--glm-files N` | `6` | latest LCFA files to read (≥ 1) |
| `--max-cooling-minutes N` | `30` | oldest acceptable previous C13 grid (> 0) |
| `--cache-dir DIR` | none | cache downloaded NetCDF files |
| `--no-figure` | figure enabled | skip the PNG |
| `--no-csv` | CSV enabled | skip the gridded CSV |
| `--quiet` | off | suppress progress messages |
| `--help`, `-h` | — | print usage |

A single positional argument is accepted as `--out-dir` for backwards compatibility.
Unknown options and missing values abort with exit code 1.

### Exit codes

| Code | Meaning |
|---:|---|
| `0` | at least the C13 reference frame was processed (`ok` or `partial`) |
| `2` | no usable ABI frame; a diagnostic JSON was still written |
| `1` | invalid command line or unexpected fatal error |

A missing band or a missing GLM product degrades the output; it does not abort. The JSON
is written before the exit code is chosen.

## 7. Dependencies and self-test

- R packages: `terra` and `jsonlite` (required).
- `curl` executable (used for S3 listing and downloads).
- `ncdf4` or `ncdump` (optional, only for GLM header inspection).

`--selftest` exercises S3 XML parsing, NetCDF header parsing, packed-attribute parsing,
unsigned/fill/scale/offset decoding of the per-flash variables, scan-time decoding, the
geostationary geometry, the parallax no-op at zero height, the north-west displacement of
a 12 km top, the statistics block, `fraction_below`, the cooling formula, frame selection
across bands, parallax re-gridding and second-resolution archive-name discovery. It also
checks the compact numeric contract: row-major north→south flattening, 165 × 165 array
lengths, the `0`/`1` `valid` mask, `null` cooling without a previous frame, FED/MFA/TOE
remaining `null`, that the payload serialises without `NA`/`NaN`, and the three GLM
proxies:

- density: null without flashes, for an unusable window or an incomplete read; one flash
  placed in the expected cell; `count × 10 / window` normalisation; 165 × 165 length;
- MFA: per-cell minimum of repeated flashes, `null` in empty cells, non-finite areas
  ignored, out-of-domain centroids dropped, null for an unusable window/partial read;
- TOE: per-cell sum of repeated flashes, `0` in empty cells, null for an unusable
  window/partial read;
- the numeric payload carries all three arrays with their unit/window/note metadata, and
  they serialise as `null` by default.

It makes no network request and writes no file.

## 8. Limitations and integration status

- **Not connected to alert levels or delivery.** There is no Makefile target for a live
  ingestion and no CAP message uses the file. `clima-server` does serve it read-only at
  `/api/goes/products.json` and uses its areal cold-cloud fraction as a gate in the live
  wake-low diagnostic, but that diagnostic is not passed to `evaluate_alert_rules`, does
  not set alert levels. The numeric grid (§5.4) is published but **not yet read** by the
  hazard engine — no Rust code parses `goes19_numeric_latest.json` today. The `goes-test`
  target (also part of `make audit`) only runs `--selftest`.
- **Latest-state only.** Both JSON files are overwritten. The GeoTIFF archive is the only
  per-frame history, and it stores derived BT, not raw radiances.
- **The numeric grid mixes two grids on purpose.** BT and both BTDs are
  parallax-corrected; `cooling_k_per_min` is differenced on the apparent fixed grid (§3.3),
  so a cell's cooling value is not colocated with its BT value. `glm_flash_density`,
  `glm_mfa_proxy_m2` and `glm_toe_proxy_j` are tied to the template geometry and are not
  parallax-corrected at all. Consumers must not treat them as the same pixel footprint.
- **The numeric grid has no timestamps per cell.** It describes one scan. A consumer that
  needs a time series must pair successive files, and the file is a latest-state snapshot.
- **Parallax height is assumed, not retrieved.** The three height classes are a rough
  operational approximation.
- **GLM is point data.** FED, MFA and TOE are unavailable by design in LCFA; consumers
  must handle `null`, not expect a gridded field.
- **The lightning grids are proxies, not products.** `glm_flash_density` counts flash
  centroids per ~9 km cell; it does not measure flash extent or optical energy, is not
  comparable with FED/MFA/TOE, and has no calibration against ground networks. A partial
  read, an unusable window or an empty domain is reported as `null`, never as zeros or an
  interpolated field. The window is the file span, so missing files are not compensated.
- **The MFA/TOE proxies are not the operational products.** They aggregate `flash_area`
  and `flash_energy` by flash *centroid* on the ~9 km template, with no footprint overlap,
  no flash splitting, no `flash_quality_flag` filtering and no detection-efficiency
  correction (§4.2). `flash_area` is a union of ~8 km sensor pixels, so the MFA proxy is
  typically 10⁷–10⁹ m² per cell and is not a fraction of the cell. TOE is a total over the
  window in J, not a rate, and its magnitudes (~1e-14 J per cell) reflect sensor radiant
  energy. Neither is normalised for cell area or time, and neither is comparable with the
  NOAA gridded MFA/TOE, which are not present in the `noaa-goes19` bucket used here.
- **The flash-rate change is not a lightning jump.** It compares two gridded latest
  states, not tracked storm cells, and the previous window may be only ~1–2 min long.
  The doubling-plus-floor rule is uncalibrated and can fire on sampling noise; it is a
  research diagnostic, not an alert trigger.
- **The OT proxy is not an OT product.** It uses only BT and BTD thresholds, does not
  retrieve tropopause height or a local thermal gradient, and is not validated against
  radar or severe reports.
- **No uncertainty.** The summary provides distribution statistics, not confidence
  intervals for the derived diagnostics.
- **No calibration against DMH observations.** BT/BTD thresholds are diagnostic, not
  validated alert thresholds.
- **`n_total` depends on the block.** A statistic computed over a present raster has
  `n_total = 27,225` (165 × 165); a block whose raster is absent reports `n_total = 0`.
  `n_valid` counts finite cells after projection and DQF masking, so `fraction_valid`
  mixes genuinely missing data with masked pixels.

## 9. References

- NOAA GOES-19 S3 bucket: `s3://noaa-goes19` (public domain).
- GOES-R Series Product Definition and User's Guide (PUG), Volume 3: Level 2 Products —
  ABI and GLM product descriptions, including the geostationary parallax geometry.
- GOES-R ABI L2 CMIPF and GLM L2 LCFA product documentation (NOAA/NESDIS).
- Ára Alert `docs/SAP.md` (missing-data rule) and `docs/NOWCAST_MOTION.md` (downstream
  use of motion vectors).
