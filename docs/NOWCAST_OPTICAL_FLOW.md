# Nowcast optical flow: GOES C13 displacement

**Status:** Phase 2 research helper. The script writes
`datos/archive/goes/goes19_motion_latest.json` and the server exposes it read-only at
`GET /api/goes/motion.json`; it does **not** yet feed the alert engine or the public ETA
vectors. `shadow_mode` remains `true`.

**Code:** [`scripts/nowcast_optical_flow.R`](../scripts/nowcast_optical_flow.R)
**Input:** `datos/archive/goes/goes19_c13_bt_apparent_YYYYMMDDHHMMSS.tif`
**Last reviewed:** 2026-12-12

## 1. Method

The script pairs the two most recent valid C13 apparent GeoTIFFs (or an explicit
`--prev`/`--cur` pair) and estimates one global displacement by FFT cross-correlation of
the brightness-temperature fields. A weighted centroid estimate is computed as a
cross-check. The peak offset is converted from cells to km using the local
equirectangular factors (`111.32·cos(lat)` east–west, `110.57` north–south) and then to
`u_kmh`/`v_kmh`.

It is deliberately a **single rigid vector**, not Lucas–Kanade, DARTS or a deformation
field. It is intended to replace the fixed north-east offset with an observation-derived
motion once the tracking is validated.

## 2. Usage

```bash
Rscript scripts/nowcast_optical_flow.R --selftest
Rscript scripts/nowcast_optical_flow.R --out datos/archive/goes/goes19_motion_latest.json
Rscript scripts/nowcast_optical_flow.R --prev A.tif --cur B.tif --out /tmp/motion.json
```

`--dir` changes the archive directory, `--max-shift` bounds the search (cells), and
`--dt-min` overrides the file-derived time step. Output is atomic JSON with schema
`ara-alert/nowcast-optical-flow/v0`.

## 3. Output

Key fields:

- `score` and `peak_margin` (correlation confidence),
- `displacement.dx_cells`, `dy_cells`, `dx_km`, `dy_km`, `dt_min`,
- `motion.u_kmh`, `v_kmh`, `speed_kmh`, `dir_from_deg`, `dir_to_deg`,
- `source_frames` and `grid` metadata,
- `crosscheck` from the centroid method,
- `warnings` and `status: "research-not-integrated"`.

A low score or a peak at the search edge is recorded as a warning; it is not silently
treated as a valid motion.

## 4. Validation and limits

`--selftest` uses synthetic shifted fields and checks: exact shift recovery, ±1-cell
tolerance, zero motion, centroid agreement, NaN cleaning, km/h conversion, direction
convention, frame pairing and JSON round-trip. The current selftest passes 21 checks.

Limits:

- global vector only; no growth/decay, rotation, deformation or per-cell flow;
- cloud-top apparent grid, not a parallax-corrected displacement field;
- FFT assumes a dominant coherent displacement and can fail with multi-cell or
  disorganised convection;
- no uncertainty/ensemble, and no bias validation against stations or radar;
- the server exposes the JSON but the hazard engine does not consume it yet.
