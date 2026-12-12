# Nowcast motion: Corfidi vectors and lead-time blending

**Status:** Phase 2 research helper, **partially integrated**. The server now reads
the GFS Corfidi fields at each station for the `+1 h` assimilation and for the public
ETA vectors; the R module remains the reference for blending/optical-flow and is not
on the alert path. `shadow_mode` remains `true`; nothing in this document changes
alerting.
**Code:** [`scripts/nowcast_motion.R`](../scripts/nowcast_motion.R)
**Last reviewed:** 2026-12-11

## 1. Why this exists

The operational server currently estimates storm displacement with two provisional
shortcuts:

1. **A fixed north-east offset.** Every live storm station produces an ETA vector with
   `lon1 = lon0 + 0.55`, `lat1 = lat0 + 0.45` (`crates/clima-server/src/main.rs`,
   `EtaVector` construction, around lines 444–456 as of 2026-12-11). The offset is
   independent of the actual wind, the storm mode, or the time of day.
2. **A surface-wind steering proxy.** `station_motion_kmh()` (around lines 636–644)
   converts the 10 m anemometer direction into a motion vector and applies a 0.75
   steering factor in `assimilate_grid()` (around line 667).

Both are placeholders. A surface gust — especially the wake-low wind that motivated the
8 December 2026 case — is not the motion of the convective system. Using it to displace
the hazard field can move the false-alarm maximum in the wrong direction and reinforces
the "Table 2 fallacy" of treating a surface observation as a steering flow.

This script provides the replacement primitives in R, with a self-test, so the physics
can be reviewed and verified before anything is ported to Rust.

## 2. Implemented functions

All functions are vectorised, accept length-1 arguments recycled against longer ones,
and propagate `NA` to `NA` (written as JSON `null`). Wind components are **m/s by
default**; `u` is eastward and `v` northward (flow-toward, the same convention as the
GFS/GEFS ingestion and `v850 < 0` in `docs/SAP.md`). Speeds are returned in km/h.

### 2.1 `corfidi_vectors(u850, v850, u_mean, v_mean, units = "m_s")`

Corfidi (1996, 1998) downshear propagation vector:

```text
V_LLJ    = (u850, v850)          low-level inflow (flow-toward)
V_mean   = (u_mean, v_mean)      850–300 hPa mean wind
V_prop   = V_mean - V_LLJ        Corfidi propagation vector
V_motion = V_mean + V_prop       advection + propagation
```

Equivalently, `V_prop` is the mean advection plus the vector opposite the low-level
inflow. For the regional SALLJ regime — inflow **from the north** (`v850 < 0`, flow
toward the south) and an eastward mean flow — the propagation vector points
**east/north-east**. The self-test locks that behaviour so a future sign change cannot
pass silently.

Returns `u_prop`, `v_prop`, `speed_kmh`, `dir_from_deg`, `dir_to_deg`, the total motion
components `u_motion`, `v_motion`, `motion_speed_kmh`, and both direction variants.
Only the LLJ-based (downshear) variant is implemented; the upper-level/upshear variant
is future work.

**Direction convention.** `dir_from_deg` is the meteorological direction the vector
points *from* (degrees clockwise from north); `dir_to_deg` is the bearing it points
*toward*. For a north-east propagation vector, `dir_to_deg` is near 34° and
`dir_from_deg` near 214°. An ETA cone should normally use `dir_to_deg`. Reporting both
removes the usual "from/to" ambiguity.

### 2.2 `motion_from_displacement(lon0, lat0, lon1, lat1, dt_min)`

Converts two centroids (satellite/radar tracking, optical-flow endpoints, or manual
fixes) and an elapsed time into a motion vector. Uses a local equirectangular
approximation with 111.32 km per degree of longitude at the equator and 110.57 km per
degree of latitude, evaluated at the mean latitude — the same constants as the Rust
assimilation code. Longitude differences are wrapped to the shortest path (±180°).
`dt_min` must be strictly positive; a zero or negative step aborts instead of returning
a silently infinite speed. Latitude is validated to [-90, 90].

Returns `u_kmh`, `v_kmh`, `speed_kmh`, `dir_from_deg`, `dir_to_deg`, `dx_km`, `dy_km`,
`dt_h`. This function does **not** compute optical flow; it only turns two positions
into a vector once a tracking method exists.

### 2.3 `obs_weight(lead_min)` and `blend_motion(nwp_u, nwp_v, obs_u, obs_v, w_obs)`

The blend is a linear combination in vector space:

```text
V = (1 - w) * V_nwp + w * V_obs
```

`w_obs` is supplied by the caller. The helper `obs_weight()` turns nowcast age into a
weight using a **provisional, pre-registered** piecewise-linear curve:

| Lead time | Observation weight |
|---:|---:|
| +0 min | 1.00 |
| +60 min | 0.50 |
| +180 min | 0.00 |
| < +0 min | 1.00 (clamped) |
| > +180 min | 0.00 (clamped) |

`config.yml` sets `target_lead_minutes: 60`, so the +60 min weight is a deliberate
midpoint: equal trust in the extrapolated observation and the NWP steering flow. The
curve is **not calibrated**. It must be evaluated in shadow mode and recorded in the SAP
before any verification claim. Until then it is a design choice, not a result.

`w_obs` is clamped to [0, 1]; `NA` weights fall back to pure NWP. If the observation
components are missing, the effective weight is 0 for that record and the NWP vector is
returned unchanged. The blend is unit-agnostic; the `units` argument only controls the
km/h speed conversion. Because `0 * NA` is `NA` in R, fallback records are handled by
index replacement rather than multiplication; the self-test covers this case.

## 3. Command line

```bash
# Numerical checks (no files, no network)
Rscript scripts/nowcast_motion.R --selftest

# Process a JSON file
Rscript scripts/nowcast_motion.R \
  --input motions.json \
  --out motions_out.json \
  --generated-utc 2026-12-11T00:00:00Z
```

`--out` is required. `--generated-utc` is optional and exists so test fixtures are
byte-reproducible. `--help` prints the usage. The script never downloads data, never
reads `datos/raw/`, and never calls the server API.

## 4. Input contract

The parser accepts any of these layouts:

- a top-level object with parallel arrays (`u850`, `v850`, `u_mean`, `v_mean`);
- a top-level array of point objects;
- an object with a `points`, `records`, `motions`, or `arrays` container holding an
  object or an array of objects. Containers are merged positionally with top-level
  scalars.

All recognised fields must have length 1 or the same length N. A scalar is recycled;
any other mismatch aborts. Unknown keys (for example `note`, `source`) are ignored.

| Field group | Fields | Required together | Notes |
|---|---|---|---|
| Corfidi | `u850`, `v850`, `u_mean`, `v_mean` | yes | m/s by default |
| Displacement | `lon0`, `lat0`, `lon1`, `lat1`, `dt_min` | yes | degrees, minutes |
| Blend | `nwp_u`, `nwp_v`, `obs_u`, `obs_v` | yes | same units as input |
| Blend weight | `w_obs` **or** `lead_min` | one of them | `w_obs` takes precedence; `NA` entries are filled from `lead_min` when available |
| Identity | `id`, `event_id`, `name` | no | used as the record id |
| Units | `units` | no | `"m_s"`/`"m/s"` (default) or `"km_h"`/`"km/h"` |

At least one complete group is required. A partially supplied group is a data-contract
violation and aborts with the missing field names. This is intentional: a half-specified
vector should never be silently dropped.

Example with Corfidi + displacement + blend:

```json
{
  "units": "m_s",
  "u850": [0, -12],
  "v850": [-15, -5],
  "u_mean": [10, 8],
  "v_mean": [0, 2],
  "lead_min": [0, 120],
  "nwp_u": [8, 7],
  "nwp_v": [1, 1],
  "obs_u": [12, 9],
  "obs_v": [3, 2],
  "points": [
    {"id": "P1", "lon0": -57.6, "lat0": -25.3, "lon1": -57.2, "lat1": -25.05, "dt_min": 30},
    {"id": "P2", "lon0": -57.5, "lat0": -25.2, "lon1": -57.9, "lat1": -25.4, "dt_min": 60}
  ]
}
```

## 5. Output contract

The output is a single JSON object:

```json
{
  "schema": "ara-alert/nowcast-motion/v0",
  "phase": "phase-2",
  "status": "research-not-integrated",
  "generated_utc": "2026-12-11T00:00:00Z",
  "input": "motions.json",
  "units": {"wind_input": "m_s", "speed": "km_h", "direction": "..."},
  "methods": {"corfidi": "...", "displacement": "...", "blend": "...", "obs_weight": "..."},
  "integration": {"rust_server": "not integrated (Phase 2)", "note": "..."},
  "n_records": 2,
  "records": [
    {
      "id": "P1",
      "corfidi": {
        "inputs": {"u850": 0, "v850": -15, "u_mean": 10, "v_mean": 0},
        "u_prop": 10, "v_prop": 15,
        "speed_kmh": 64.899923,
        "dir_from_deg": 213.690068, "dir_to_deg": 33.690068,
        "u_motion": 20, "v_motion": 15,
        "motion_speed_kmh": 90,
        "motion_dir_from_deg": 233.130102, "motion_dir_to_deg": 53.130102
      },
      "displacement": {"inputs": {"...": "..."}, "dx_km": 40.3, "dy_km": 27.6,
                       "u_kmh": 80.6, "v_kmh": 55.3, "speed_kmh": 97.7,
                       "dir_from_deg": 235.6, "dir_to_deg": 55.6},
      "blend": {"inputs": {"...": "..."}, "w_obs": 1, "w_source": "lead_min",
                "u": 12, "v": 3, "speed_kmh": 44.5,
                "dir_from_deg": 256.0, "dir_to_deg": 76.0}
    }
  ]
}
```

Numbers above are illustrative synthetic values, not verification results. The writer
rounds to six significant digits, writes `NA` as `null`, and reads the file back before
exiting so a malformed write fails the command. `records` is always a JSON array, even
for a single record.

## 6. Self-test coverage

`--selftest` checks, without files or network:

1. **Corfidi sign and quadrant.** Northerly inflow (`v850 = -15`) plus an eastward mean
   flow gives `(u_prop, v_prop) = (+10, +15)`, a north-east bearing, and a south-west
   `dir_from`. A pure northerly inflow with no mean flow gives due-north propagation.
2. **Vectorisation and recycling.** A scalar `u_mean` recycles against a length-2
   `v850` vector.
3. **Zero vector.** Calm gives zero speed and `NA` directions, never `0°`.
4. **Blend endpoints.** `w_obs = 1` returns the observation, `w_obs = 0` returns the
   NWP vector, `w_obs = 0.5` returns the arithmetic mean, and missing observations fall
   back to NWP. The lead-time weights are checked at -5, 0, 30, 60, 120, 180, and
   240 min.
5. **Displacement conversion.** One degree of longitude per hour at the equator gives
   111.32 km/h; one degree of latitude per hour gives 110.57 km/h; a north-east
   displacement near Asunción stays in the north-east quadrant; a zero time step
   raises an error.

## 7. Integration plan (partially done)

`fetch_nwp_gfs.R` now requests 300 hPa and emits `u_mean_850_300`,
`v_mean_850_300`, `u_mean_850_500`, `v_mean_850_500`, `corfidi_u`, `corfidi_v`,
`corfidi_speed_kmh` and `corfidi_dir_to_deg` per frame (empty arrays when 300 hPa
is unavailable). `clima-server` samples the Corfidi vector at each station and
uses it for the `+1 h` assimilation and the public ETA vectors, falling back to
the observed-wind proxy otherwise. The fixed north-east ETA offsets in the demo
case remain as historical case labels only.

Recommended remaining order:

1. **Add the missing NWP levels.** `fetch_nwp_gfs.R` currently requests 850, 700, and
   500 hPa (`lev_850_mb`, `lev_700_mb`, `lev_500_mb`), but not 300 hPa; GEFS ingestion
   fetches surface fields only. The 850–300 hPa mean wind therefore needs either a
   300 hPa request or a documented 850–500 hPa proxy. Do not silently relabel a
   850–500 mean as 850–300.
2. **Build the observation vector.** GOES/GLM centroid tracking or radar optical flow
   must produce `lon0, lat0, lon1, lat1, dt_min`. `motion_from_displacement()` is ready
   for that output; the tracking itself is not implemented here.
3. **Port the formulas to Rust** (preferred) into `clima-core` or `clima-server`, with
   unit tests mirroring the R selftest, then replace the `EtaVector` offsets and
   `station_motion_kmh`/0.75 steering. Alternatively, run this script offline over a
   JSON dump and let the server consume `motions_out.json`; that avoids an R runtime
   dependency but adds a freshness/atomicity problem for an operational service.
   **Initial port:** `clima_core::corfidi_downshear()` now exists with a unit test
   matching the R P1 case; it is not yet wired to the frames.
4. **Keep this R file as the reference implementation** and the numerical oracle for
   the Rust port. The two implementations must agree on the selftest cases.
5. **Verify before switching.** Compare fixed NE, persistence, Corfidi-only, and blended
   motion in shadow mode with FSS/lead-time curves. The weights in section 2.3 are
   hypotheses until that comparison exists.

No API change is required or proposed now. When the server starts emitting motion-based
polygons, the JSON should get a versioned schema under `schemas/`; today there is none
for this file.

## 8. Limitations

- **One uniform vector per record.** The MCS is treated as a rigid object. There is no
  spatial deformation, growth/decay, or cell splitting; a real nowcast needs an
  object/optical-flow field.
- **Corfidi assumptions.** The method assumes a coherent LLJ and a quasi-steady mean
  flow. It performs poorly for disorganised convection, back-building boundaries, and
  terrain-locked systems. Only the downshear (LLJ) variant is implemented.
- **Mean-wind availability.** 850–300 hPa winds are not currently ingested (see
  section 7). An 850–500 hPa substitute must be labelled as such.
- **Inflow level.** `u850`/`v850` is fixed at 850 hPa, as specified for this phase. A
  925–700 hPa mean often represents the LLJ better; changing it requires upstream data
  and is a future refinement, not a silent substitution.
- **Surface winds are not motion.** The existing `station_motion_kmh` proxy should not
  be reused as the observation vector. Wake-low winds can oppose or diverge from MCS
  motion; this is the core reason for the replacement.
- **Geometry, not flow.** `motion_from_displacement()` is an equirectangular conversion.
  It is not a geodesic and does not correct satellite parallax. For the ~100 km and
  0–3 h scales involved the error is small, but it must not be used for long baselines.
- **No uncertainty.** No ensemble, confidence interval, or per-cell spread is returned.
  A single vector is not a forecast distribution.
- **No calibration.** The 1.0/0.5/0.0 weights are a pre-registered heuristic, not fitted
  to data. Any change after the SAP freeze must be recorded in the SAP deviations
  table.
- **Missing data stays missing.** `NA` becomes `null`; it is never interpreted as calm
  or as zero motion, consistent with the SAP missing-data rule.
- **Partially wired.** The GFS Corfidi vector is consumed at stations for `+1 h`;
  the R blending module, optical-flow observation vector and public ETA vectors are
  not wired. No JSON Schema existed before `schemas/nowcast_motion.schema.json`.

## 9. References

- Corfidi, S. F., J. H. Merritt, and J. M. Fritsch, 1996: Predicting the movement of
  mesoscale convective complexes. *Weather and Forecasting*, 11, 41–46.
  DOI: 10.1175/1520-0434(1996)011<0041:PTMOMC>2.0.CO;2.
- Corfidi, S. F., 1998: Forecasting MCS mode and motion. *Preprints, 19th Conference on
  Severe Local Storms*, American Meteorological Society, 626–629.
- Imhoff, R. O., et al., 2023: Scale-dependent blending of extrapolation and NWP for
  precipitation nowcasting. *Quarterly Journal of the Royal Meteorological Society*
  (cited in `SCIENTIFIC_AUDIT_2026-12-11.md`).
- Smith, et al., 2024: pySTEPS optical flow with satellite infrared imagery for
  convective nowcasting. *Natural Hazards and Earth System Sciences* (cited in
  `SCIENTIFIC_AUDIT_2026-12-11.md`).
