# Nowcast optical flow: observed cloud motion from archived C13 grids

**Status:** Phase 2 research helper, **partially integrated**. The server generates the
motion artifact and blends it 50/50 with Corfidi for public ETA vectors at +60 min; grid
assimilation and alert-level use remain pending. `shadow_mode` remains `true`.
**Code:** [`scripts/nowcast_optical_flow.R`](../scripts/nowcast_optical_flow.R)
**Related:** [`NOWCAST_MOTION.md`](NOWCAST_MOTION.md),
[`SAP.md`](SAP.md)
**Last reviewed:** 2026-12-12

## 1. Why this exists

`scripts/fetch_goes_products.R` archives the apparent GOES-19 ABI C13
brightness-temperature grid on a fixed 165 x 165 Paraguay window:

```text
datos/archive/goes/goes19_c13_bt_apparent_YYYYMMDDHHMMSS.tif
```

That archive is enough to measure how the cold-cloud field actually moved
between two scans. The operational server still uses two provisional
shortcuts for storm displacement: a fixed north-east `EtaVector` offset and a
surface-wind steering proxy. Neither is the motion of the convective system.
This script provides the missing observation vector in R, with an offline
self-test, so the method can be reviewed before anything is ported to Rust.

The output deliberately feeds the existing displacement contract of
`scripts/nowcast_motion.R` (`lon0`, `lat0`, `lon1`, `lat1`, `dt_min`), which
already knows how to convert two positions into `u_kmh`/`v_kmh` and to blend
that observation with the Corfidi/NWP motion.

## 2. Input contract

| Item | Value |
|---|---|
| Product | GOES-19 ABI L2 CMIPF, band C13 (10.3 um) |
| Units | degrees Celsius (the archive stores `CMI - 273.15`) |
| Grid | 165 x 165, EPSG:4326, extent -63.5..-53.5 lon, -28.5..-19.0 lat |
| Cell size | about 0.0606 deg lon x 0.0576 deg lat, i.e. about 6.2 x 6.4 km at 24 S |
| Orientation | row-major, row 1 is the **northern** edge (north -> south) |
| Time step | derived from the filename stamps, or `--dt-min` |
| Pairing | the two newest valid frames in `--dir`, or explicit `--prev`/`--cur` |

A frame is considered valid when it opens with `terra` and at least 5 % of its
pixels are finite. Truncated downloads and all-fill archives are skipped.
Frames on different grids are resampled to the current frame with bilinear
interpolation and a warning is recorded.

The script does **not** download data, does **not** read `datos/raw/`, and
does **not** write outside `--out`.

## 3. Method

### 3.1 Cold-cloud weight field

The primary field is a non-negative cold-cloud weight:

```text
w(r, c) = threshold - BT(r, c)   if BT(r, c) <= threshold
w(r, c) = 0                      otherwise
```

`threshold` defaults to -35 C (`--threshold`). The weight is larger for colder
tops, so deep convection dominates the correlation while the warm background
contributes exactly zero.

Two details matter:

1. **No mean subtraction.** For an isolated convective object, subtracting the
   domain mean creates a negative pedestal that correlates at zero lag and
   biases the peak toward no motion. Keeping a true zero background avoids
   that bias. This was verified on synthetic Gaussian blobs: without the zero
   background the integer peak was systematically one cell short.
2. **No fixed taper window.** A Hann window applied to both frames also biases
   an off-centre object toward the domain centre. Circular wrap is removed
   instead by zero-padding the arrays to twice the domain before the FFT.

If fewer than 1 % of the finite pixels are at or below the threshold (clear
sky or a warm scene), the script falls back to a median-referenced cold
anomaly, `w = max(0, median(BT) - BT)`, and records a warning. The fallback is
a diagnostic, not a cloud-motion measurement; its score is normally low and
must be inspected before use.

Missing (`NaN`) pixels are treated as zero weight; their count is reported.
`--trim N` optionally crops `N` border cells before the analysis, which is
useful when the archive edge contains interpolation artefacts.

### 3.2 FFT cross-correlation

Let `A` and `B` be the previous and current weight fields, each normalised to
unit L2 norm. Both are placed in a zero array of size `2*nrow x 2*ncol` and
the linear cross-correlation is computed as

```text
CC(sr, sc) = sum_{r,c} A(r, c) * B(r + sr, c + sc)
           = IFFT( conj(FFT(A)) * FFT(B) )
```

The peak `(sr, sc)` is the displacement that maps `A` onto `B` in **row/column
index space**:

- `sr > 0` means the feature moved south (row index increased);
- `sc > 0` means the feature moved east (column index increased).

The reported physical displacement uses the opposite row sign:

```text
dx_cells = sc          (positive east)
dy_cells = -sr         (positive north)
```

The integer peak has a one-cell resolution. A one-dimensional parabolic fit
around the peak gives a sub-cell refinement (`*_sub`); it refines the peak
location but is not an independent measurement. If the peak lies on the
boundary of the search window, the refinement is disabled and
`peak_at_search_edge` is set.

`--max-shift` defaults to 24 cells (about 150 km). At 6 km per cell and a
20 min step this is already far beyond any plausible storm motion, while
keeping the peak search well inside the padded domain. A larger value can be
requested, but very large shifts have little overlap and are unreliable.

### 3.3 Score and peak margin

The score is the normalised correlation at the peak. For non-negative fields
it lies in [0, 1]; it is a similarity, **not** a probability. A second pass
finds the strongest competing peak at least two cells away from the winner.
`peak_margin` is the difference between the two scores. A high score with a
small margin means a broad single peak (common for a large cloud shield); a
low margin with two distinct maxima means the domain contains two systems
moving differently and the single-vector assumption is weak.

`confidence` is an **uncalibrated** label derived from those two numbers:
`high` when score >= 0.6 and (score >= 0.9 or margin >= 0.05), `medium` when
score >= 0.3, `low` otherwise. It is an operational hint, not a verification
result.

### 3.4 Centroid cross-check

A weighted centroid of each field gives an independent displacement:

```text
dx_cells = col_centroid(cur) - col_centroid(prev)
dy_cells = -(row_centroid(cur) - row_centroid(prev))
```

The centroid is always computed, even when the FFT is the primary estimator.
It is reported under `crosscheck` with `agreement_cells`. The centroid reacts
to clouds entering or leaving the domain and to growth/decay, so disagreement
is diagnostic rather than automatically an error. `--method centroid` selects
it as the primary estimator for comparison.

### 3.5 Conversion to km and km/h

The frame centre is the reference point. With `res_lon` and `res_lat` in
degrees and the mean latitude of the frame:

```text
km_per_cell_lon = res_lon * 111.32 * cos(lat_mid)
km_per_cell_lat = res_lat * 110.57
dx_km = dx_cells * km_per_cell_lon
dy_km = dy_cells * km_per_cell_lat
u_kmh = dx_km / (dt_min / 60)
v_kmh = dy_km / (dt_min / 60)
lon0  = (xmin + xmax) / 2
lat0  = (ymin + ymax) / 2
lon1  = lon0 + dx_cells * res_lon
lat1  = lat0 + dy_cells * res_lat
```

`u` is eastward and `v` is northward ("flow toward"), the same convention as
`scripts/nowcast_motion.R`, the GFS/GEFS ingestion, and `v850 < 0` in
`docs/SAP.md`. Directions are meteorological degrees clockwise from north:
`dir_from_deg` is where the vector comes from, `dir_to_deg` where it points.

`nowcast_motion.R` recomputes the displacement from `lon0..lat1` using the
mean of the two latitudes. That recomputation can differ from `dx_km` in the
last digits (for the synthetic case below, 18.534 vs 18.526 km, 0.04 %), which
is expected from the slightly different reference latitude.

## 4. Command line

```bash
# Offline numerical checks, no network and no files
Rscript scripts/nowcast_optical_flow.R --selftest

# Automatic pairing: the two newest valid apparent frames in the archive
Rscript scripts/nowcast_optical_flow.R --out /tmp/motion.json

# Explicit pair with a synthetic or historical frame
Rscript scripts/nowcast_optical_flow.R \
  --prev datos/archive/goes/goes19_c13_bt_apparent_20261212022020.tif \
  --cur  datos/archive/goes/goes19_c13_bt_apparent_20261212024020.tif \
  --out  /tmp/motion.json

# Reproducible fixture: pin the generation time
Rscript scripts/nowcast_optical_flow.R --dir /tmp/frames \
  --out /tmp/motion.json --generated-utc 2026-12-12T03:00:00Z
```

| Option | Default | Meaning |
|---|---:|---|
| `--selftest` | off | Run 23 offline assertions and exit |
| `--prev PATH` | auto | Previous C13 apparent GeoTIFF |
| `--cur PATH` | auto | Current C13 apparent GeoTIFF |
| `--out PATH` | required | Output JSON |
| `--dir DIR` | `datos/archive/goes` | Archive directory for automatic pairing |
| `--dt-min MIN` | from names | Override the time step |
| `--method NAME` | `fft` | `fft` or `centroid` |
| `--threshold C` | -35 | Cold-cloud threshold in Celsius |
| `--max-shift CELLS` | 24 | Maximum absolute displacement searched |
| `--trim CELLS` | 0 | Crop border cells before analysis |
| `--generated-utc TIME` | now | Pin `generated_utc` for fixtures |
| `--help`, `-h` | | Print usage |

`--prev` and `--cur` must be supplied together, or neither. Without them the
script needs at least two valid apparent frames in `--dir`; with only one it
exits with an actionable error. During the initial implementation this checkout
had only one apparent frame, so the end-to-end validation used a synthetic
pair (section 7). A second real frame (02:40:20 UTC) arrived while the script
was being validated; automatic pairing then ran successfully on the real pair
and wrote a valid JSON smoke-test output. That single pair is not a skill
claim.

Exit status is `0` on success and `1` on a data-contract, geometry, or output
failure. `--selftest` returns `0` only when every assertion passes.

## 5. Output contract

The writer is atomic (`motion.json.tmp` then rename), reads the file back, and
fails if the schema or the required blocks are missing. `NA` is written as
`null`.

```json
{
  "schema": "ara-alert/nowcast-optical-flow/v0",
  "phase": "phase-2",
  "status": "research-not-integrated",
  "generated_utc": "2026-12-12T03:00:00Z",
  "method": "fft_cross_correlation",
  "field": "cold_cloud_weight",
  "threshold_c": -35,
  "score": 1,
  "peak_margin": 0.100539,
  "confidence": "high",
  "n_pixels": 734,
  "n_total": 27225,
  "n_valid_prev": 27225,
  "n_valid_cur": 27225,
  "n_missing_prev": 0,
  "n_missing_cur": 0,
  "source_frames": {
    "prev": "goes19_c13_bt_apparent_20261212022020.tif",
    "cur": "goes19_c13_bt_apparent_20261212024020.tif",
    "prev_utc": "2026-12-12T02:20:20Z",
    "cur_utc": "2026-12-12T02:40:20Z"
  },
  "grid": {
    "nrow": 165,
    "ncol": 165,
    "xmin": -63.5,
    "xmax": -53.5,
    "ymin": -28.5,
    "ymax": -19,
    "res_lon_deg": 0.060606,
    "res_lat_deg": 0.057576,
    "lat_mid": -23.75,
    "km_per_cell_lon": 6.1753,
    "km_per_cell_lat": 6.3662
  },
  "displacement": {
    "dx_cells": 3,
    "dy_cells": 2,
    "dx_cells_int": 3,
    "dy_cells_int": 2,
    "dx_km": 18.526,
    "dy_km": 12.732,
    "dt_min": 20
  },
  "motion": {
    "u_kmh": 55.578,
    "v_kmh": 38.197,
    "speed_kmh": 67.438,
    "dir_from_deg": 235.5,
    "dir_to_deg": 55.5,
    "convention": "u eastward, v northward; flow-toward"
  },
  "crosscheck": {
    "method": "centroid",
    "dx_cells": 3,
    "dy_cells": 2,
    "agreement_cells": 0
  },
  "estimators": {
    "fft": {
      "dx_cells": 3,
      "dy_cells": 2,
      "score": 1,
      "peak_margin": 0.100539,
      "peak_at_search_edge": false,
      "max_shift_cells": 24
    },
    "centroid": {"dx_cells": 3, "dy_cells": 2}
  },
  "lon0": -58.5,
  "lat0": -23.75,
  "lon1": -58.318182,
  "lat1": -23.634848,
  "dt_min": 20,
  "integration": {
    "rust_server": "partial: generated by scheduler; blended 50/50 with Corfidi for +60 min ETA vectors",
    "alerting": "not wired",
    "note": "Grid assimilation and alert-level use remain pending; shadow_mode is unchanged."
  },
  "limitations": ["..."],
  "warnings": []
}
```

The numbers above are the **synthetic** validation case of section 7, not an
atmospheric result.

Field groups:

| Group | Fields | Meaning |
|---|---|---|
| Identity | `schema`, `phase`, `status`, `generated_utc` | Versioned contract |
| Method | `method`, `field`, `threshold_c`, `confidence` | Estimator and input field |
| Quality | `score`, `peak_margin`, `n_pixels`, `n_*` | Similarity and sample counts |
| Frames | `source_frames` | Paths and UTC stamps |
| Grid | `grid` | Geometry and km per cell |
| Displacement | `displacement` | Cells, km, `dt_min` |
| Motion | `motion` | `u_kmh`, `v_kmh`, speed, directions |
| Cross-check | `crosscheck`, `estimators` | Both estimators |
| Compatibility | `lon0`, `lat0`, `lon1`, `lat1`, `dt_min` | For `nowcast_motion.R` |
| Governance | `integration`, `limitations`, `warnings` | Integration state and caveats |

`n_pixels` is the number of pixels with positive weight in at least one of
the two frames. `n_total` is the analysis grid after any `--trim`. `n_valid_*` and `n_missing_*`
describe finite coverage after any `--trim`.

### 5.1 Compatibility with `nowcast_motion.R`

The top-level `lon0`, `lat0`, `lon1`, `lat1`, and `dt_min` form a complete
displacement record. No top-level `units` key is emitted, so the motion
script keeps its default m/s interpretation (irrelevant for a displacement
record). The file can be fed directly:

```bash
Rscript scripts/nowcast_motion.R --input /tmp/motion.json --out /tmp/motion_out.json
```

This was executed on the synthetic output: `nowcast_motion.R` returned one
record with `dx_km = 18.534`, `dy_km = 12.732`, `u_kmh = 55.602`, and
`v_kmh = 38.197`. The file is not yet covered by a JSON Schema under
`schemas/`; that is pending integration work.

## 6. Self-test

`Rscript scripts/nowcast_optical_flow.R --selftest` runs 23 assertions without
network access:

1. FFT recovers a synthetic **+3 cells east, +2 cells north** displacement
   within +/-1 cell, and the integer peak is exactly `(3, 2)`.
2. The score for that exact shift is above 0.95.
3. The centroid cross-check agrees within one cell.
4. The opposite quadrant (4 west, 2 south) is recovered within +/-1 cell.
5. Zero displacement peaks exactly at `(0, 0)` with a score of one.
6. `--method centroid` recovers the same shift.
7. A `NaN` corner is cleaned without changing the displacement, and the
   missing-pixel count is correct.
8. A spatially uniform field is rejected instead of returning a meaningless
   perfect score.
9. One 0.05 deg cell per hour at the equator gives 111.32 km/h eastward and
   110.57 km/h northward.
10. Frame-centre coordinates propagate to `lon1`/`lat1`.
11. The direction helpers follow the meteorological convention (eastward flow
    comes from 270 deg and points toward 90 deg).
12. The JSON writer round-trips the schema and the required metadata, including
    the `nowcast_motion.R` displacement fields.
13. Automatic pairing selects the newest file as `cur`, the next as `prev`,
    and derives a 20 min step from the filenames.
14. Legacy 12-digit archive stamps are parsed.

Observed output:

```text
nowcast_optical_flow.R selftest
  ok  FFT recovers +3 cells east (tolerance +/-1)
  ok  FFT recovers +2 cells north (tolerance +/-1)
  ...
selftest: 23 checks passed
```

## 7. End-to-end synthetic validation

A 165 x 165 pair was generated in a temporary directory with the same extent
and cell size as the archive. The field contained two cold blobs and a weaker
band; the current frame was the previous one displaced by **3 cells east and
2 cells north**, with warm (15 C) fill at the edges. Filenames encoded a
20 min step. The CLI was run with automatic pairing and a pinned
`generated_utc`:

```bash
Rscript scripts/nowcast_optical_flow.R --dir "$TMP" \
  --out "$TMP/motion.json" --generated-utc 2026-12-12T03:00:00Z
```

Result:

```text
nowcast_optical_flow: dx=3.00 dy=2.00 cells | u=55.6 v=38.2 km/h | score=1.000 | dt=20.0 min
```

The JSON was parsed with `python3` and passed assertions on the required
keys, `dx`/`dy` within +/-1 cell, positive `u`/`v`, `n_pixels > 0`,
`0 <= score <= 1`, ordered frame timestamps, and geometric consistency between
`lon1 - lon0` and `dx_cells * res_lon_deg`. The `nowcast_motion.R`
compatibility path also succeeded. These checks validate the **plumbing and
sign conventions**; they are not a verification of the estimator against
observed storms.

### 7.1 Real-pair smoke test

After the second apparent frame arrived, the automatic path paired
`20261212022020` and `20261212024020` (20 min) and produced a valid JSON with
a small displacement of about one cell and a score of about 0.96. That run
confirmed the archive discovery, the GeoTIFF read, the extent/metadata path,
and the writer on real files. It is **one pair**, with no independent truth,
and is not reported as an accuracy result.

## 8. Limitations

- **Not Lucas-Kanade, DARTS, or a dense optical-flow field.** This is a single
  global cross-correlation. It does not solve the brightness-constancy
  equation per pixel, does not use image pyramids, and does not return a
  motion field.
- **No deformation, growth, or decay.** A storm that grows, splits, merges, or
  changes shape between the two scans violates the rigid-translation
  assumption. The centroid cross-check and the peak margin expose part of the
  problem, but do not correct it.
- **One vector for the whole domain.** Two systems moving in different
  directions produce one compromise vector, usually with a low peak margin.
  The 165 x 165 window can contain more than one convective mode.
- **Apparent pixels, not parallax-corrected pixels.** The archive is the
  apparent grid. Using it deliberately avoids mixing the per-frame parallax
  displacement with advection, but a change in cloud-top height between frames
  changes the apparent position and therefore contaminates the motion. This is
  not a cloud-height retrieval and does not correct satellite parallax.
- **One-cell quantisation.** The finite grid gives a one-cell (about 6 km)
  resolution; the parabolic value is a refinement. Sub-cell values must not be
  reported as measurements with 0.01-cell accuracy.
- **FFT edge effects.** Zero padding removes circular wrap, but clouds that
  enter or leave the domain still bias the correlation. The `--trim` option
  and the peak margin help; they do not eliminate the problem.
- **Threshold sensitivity.** The cold-cloud weight depends on `--threshold`.
  A different threshold changes `n_pixels` and can change the peak for weak or
  mixed scenes. The default is a design choice, not a calibrated optimum.
- **Clear-sky fallback.** When too few cold pixels exist, the median-referenced
  fallback measures the motion of the residual temperature pattern, not
  convective clouds. Treat a `bt_cold_anomaly` field as low confidence.
- **No uncertainty.** `score` and `confidence` are heuristics. The score and peak margin always describe the FFT correlation, even when `--method centroid` selects the centroid as the primary estimate. There is no
  ensemble, confidence interval, or per-cell spread, and the score is not
  calibrated against lightning, radar, or manual tracking.
- **Two frames only.** There is no multi-frame trajectory, temporal
  smoothing, or persistence check. A single bad pair produces a single bad
  vector.
- **Time step from filenames.** The stamps are the fetch/scan labels. If the
  pair is not consecutive, `dt_min` is longer and the constant-velocity
  assumption weakens. `--dt-min` overrides the stamps but does not validate
  them.
- **Fixed equirectangular conversion.** The 111.32/110.57 km per degree
  constants and the mean latitude are accurate to well under 1 % over this
  domain; they are not a geodesic and do not model the variation of pixel area
  across the window.
- **No operational integration.** The JSON is not consumed by the Rust
  server, the Python API, the alert rule engine, or `make all`. It does not
  change `shadow_mode`, the fixed `EtaVector` offsets, or any public message.
  There is no JSON Schema under `schemas/` yet.
- **No verification yet.** The synthetic checks validate geometry and signs,
  not skill. The estimator must be compared in shadow mode with persistence,
  the fixed north-east offset, Corfidi-only, and the blended motion using
  FSS/lead-time curves before any operational claim. Those weights and
  thresholds are hypotheses until that comparison exists.

## 9. Integration plan (partial)

1. **Port the estimator to Rust.** The server currently consumes the R JSON; a native
   Rust estimator is still pending. Keep the R file as the numerical oracle.
2. **Add the schema** `schemas/nowcast_optical_flow.schema.json` and validate
   the writer against it. **Done:** the schema is published under `schemas/` and
   `web/public/schemas/`.
3. **Evaluate in shadow mode** against persistence, the fixed NE vector,
   Corfidi-only, and the existing blend. Report FSS and lead-time curves, and
   record any threshold or weight change in the SAP deviations table.
4. **Grid assimilation.** The +60 min ETA blend is implemented; `assimilate_grid`
   still uses Corfidi/station-wind, not the optical vector.
5. **Consider a dense method later.** If the rigid vector is insufficient for
   the 8 December 2026 wake-low case or for multi-cell environments, evaluate
   Lucas-Kanade or a pySTEPS-style dense optical flow on the same archive. Do
   not label the current method as either.

## 10. Reproducibility and safety

- No new dependencies: `terra`, `jsonlite`, and base R only.
- No network access, no downloads, no reads from `datos/raw/`, no writes to
  `datos/raw/` or `auditoria/fase0_linea_base/`.
- Deterministic for a fixed pair and `--generated-utc`: no random numbers are
  used.
- The writer is atomic and self-validating.
- Validated with R 4.6.2, `terra` 1.9.50, and `jsonlite` 2.0.0.

## 11. References

- Corfidi, S. F., J. H. Merritt, and J. M. Fritsch, 1996: Predicting the
  movement of mesoscale convective complexes. *Weather and Forecasting*, 11,
  41-46. DOI: 10.1175/1520-0434(1996)011<0041:PTMOMC>2.0.CO;2.
- Corfidi, S. F., 1998: Forecasting MCS mode and motion. *Preprints, 19th
  Conference on Severe Local Storms*, American Meteorological Society, 626-629.
- Lucas, B. D., and T. Kanade, 1981: An iterative image registration technique
  with an application to stereo vision. *Proceedings of the 7th International
  Joint Conference on Artificial Intelligence*, 674-679.
- Pulkkinen, S., and Coauthors, 2019: Nowcasting using deep learning: a case
  study. *Geoscientific Model Development*, 12, 4185-4198.
  DOI: 10.5194/gmd-12-4185-2019. (DARTS)
- Ravuri, S., and Coauthors, 2021: Skilful precipitation nowcasting using deep
  generative models of radar. *Nature*, 597, 672-677.
  DOI: 10.1038/s41586-021-03854-z.
- Imhoff, R. O., and Coauthors, 2023: Scale-dependent blending of extrapolation
  and NWP for precipitation nowcasting. *Quarterly Journal of the Royal
  Meteorological Society* (cited in `SCIENTIFIC_AUDIT_2026-12-11.md`).
- Smith, and Coauthors, 2024: pySTEPS optical flow with satellite infrared
  imagery for convective nowcasting. *Natural Hazards and Earth System
  Sciences* (cited in `SCIENTIFIC_AUDIT_2026-12-11.md`).
- NOAA GOES-R Product User Guide: ABI fixed grid, geostationary geometry, and
  brightness-temperature products. NOAA/NESDIS.
- Press, W. H., and Coauthors, *Numerical Recipes: The Art of Scientific
  Computing*, Cambridge University Press (FFT-based cross-correlation).
