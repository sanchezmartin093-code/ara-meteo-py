# Deterministic nowcast — advection, motion and physical gates

**Status:** Phase 1, Step 5 prototype. Research/operations-prep; **not wired to
alerts**. **Date:** 2026-12-13.
**Contract:** `ara-alert/deterministic-nowcast/v1`.
**Code:** [`scripts/build_deterministic_nowcast.py`](../scripts/build_deterministic_nowcast.py).
**Output:** `datos/outputs/deterministic_nowcast.json` (regenerated, gitignored).
**Related:** [`NOWCAST_INPUTS.md`](NOWCAST_INPUTS.md),
[`NOWCAST_OPTICAL_FLOW.md`](NOWCAST_OPTICAL_FLOW.md),
[`NOWCAST_MOTION.md`](NOWCAST_MOTION.md),
[`NOWCAST_EVOLUTION_PLAN_2026-12-13.md`](NOWCAST_EVOLUTION_PLAN_2026-12-13.md).

## 1. What it does

It reads the QC input state and advects the observed GOES C13
brightness-temperature field and the GLM flash-density proxy to +15, +30, +45
and +60 minutes. It is deterministic, transparent and fail-closed.

It is **not** a trained model, a calibrated probability or an alert. The
optical-flow vector remains research-only.

## 2. Inputs and gate

| Input | Role |
|---|---|
| `datos/outputs/nowcast_inputs.json` | QC status, sensor mask, steering vector |
| `datos/archive/goes/goes19_numeric_latest.json` | C13 BT and GLM flash-density grid |
| `datos/archive/goes/goes19_motion_latest.json` | Optical-flow vector |

The nowcast returns `insufficient_data` and **no fields** when:

- `nowcast_inputs.status == "insufficient_data"`;
- `sensor_mask.goes_c13` is false;
- the numeric grid is missing, malformed or the array length is wrong;
- no usable motion vector exists (neither steering nor optical).

A missing field is never filled with zero or “calm”.

## 3. Motion selection

The script exposes four candidates for audit:

| Candidate | Meaning |
|---|---|
| `persistence` | Zero motion (no-advection baseline) |
| `fixed_ne_demo` | Documented +10/+15 km/h demo vector; not physical |
| `steering` | GFS Corfidi/mean-wind vector from `nowcast_inputs` |
| `optical` | GOES optical-flow vector |
| `blend` | 50/50 steering + optical, only if the angle ≤ 60° |

Selection rules:

1. If steering and optical are both usable and aligned within 60°, use the
   blend.
2. If the angle exceeds 60°, use steering and report the optical rejection.
3. If steering is unavailable, use optical.
4. If optical is unavailable, use steering and mark it if the steering cycle is
   stale.

The selected source, vector, speed, bearing and alignment are exported. The
optical vector is always labelled research-only. It is only accepted when the
motion artifact has `score >= 0.30` and `confidence` medium/high; low-quality
or missing-quality optical flow is rejected and recorded in
`motion.optical_quality`, falling back to steering instead of blending noise.

## 4. Advection and physical gates

The advection is a backward bilinear sample on the 165×165 grid:

```text
src_row = row + (v_kmh * dt_h) / km_per_cell_lat
src_col = col - (u_kmh * dt_h) / km_per_cell_lon
```

For each lead the artifact reports:

- `coverage`: fraction of destination cells with a finite source;
- `glm_mass_ratio`: advected/original GLM mass (sum ratio);
- `bt_jump_fraction`: fraction of adjacent BT pairs differing by > 20 K;
- `alignment_to_steering_deg`;
- pass/fail flags for coverage ≥ 0.5, mass ratio 0.8–1.25, jump fraction ≤ 0.05
  and alignment ≤ 60°.

Any failed gate marks that lead `degraded`; it does not silently pass.

## 5. Output shape

```json
{
  "schema": "ara-alert/deterministic-nowcast/v1",
  "reference_utc": "2026-12-13T10:30:00Z",
  "status": "ok | degraded | insufficient_data",
  "qc_status": "ok | degraded | insufficient_data",
  "motion": {
    "source": "blend",
    "u_kmh": 10.0,
    "v_kmh": 5.0,
    "speed_kmh": 11.18,
    "dir_to_deg": 63.4,
    "alignment_to_steering_deg": 0.0,
    "candidates": {"...": "..."}
  },
  "leads": [
    {
      "lead_min": 15,
      "valid_utc": "2026-12-13T10:45:00Z",
      "bt_c13_c": [null, -40.0, "..."],
      "glm_flash_density": [null, 0.5, "..."],
      "summary": {"...": "..."},
      "physics": {"...": "..."},
      "status": "ok | degraded"
    }
  ],
  "quality": {
    "sensor_mask": {"...": "..."},
    "degraded_reasons": [],
    "ablation": {
      "available": true,
      "truth_status": "not_evaluated",
      "note": "FSS/lead-time skill requires the verification harness."
    }
  }
}
```

The arrays are row-major, row 0 north, column 0 west, matching the numeric grid.

## 6. Real 2026-12-13 runs

### 6.1 Before the refresh

At 10:30 UTC the QC artifact reported `insufficient_data`: the archived GOES
frame and NWP cycles were older than their thresholds and the C13 mask was
false. The nowcast therefore returned `insufficient_data` with an empty `leads`
array. That is the intended fail-closed behaviour, not a bug.

### 6.2 After refreshing GOES and GFS

After refreshing GOES (C13 11:30:21Z, GLM window ending 11:46:00Z), GFS (06Z
cycle), GEFS (06Z cycle), ECMWF (00Z cycle) and the optical vector, the QC
artifact became `degraded` with five usable sensors (`goes_c13`, `goes_glm`,
`nwp_gfs`, `nwp_gefs`, `nwp_ecmwf`). With a reference time of 11:50Z the
nowcast produced four leads:

| Lead | Status | Coverage | GLM mass ratio | BT jump fraction | Cold-cloud fraction |
|---:|---|---:|---:|---:|---:|
| +15 min | ok | 0.994 | 0.993 | 0.0036 | 0.069 |
| +30 min | ok | 0.982 | 0.967 | 0.0030 | 0.065 |
| +45 min | ok | 0.972 | 0.942 | 0.0035 | 0.066 |
| +60 min | ok | 0.964 | 0.916 | 0.0038 | 0.066 |

Selected motion: **blend**, u = 29.3 km/h, v = 7.6 km/h, speed = 30.2 km/h,
bearing 75.5°, alignment with steering 20.9°. WRF remained stale, the DMH
station set was degraded and OMBG was missing, so the overall QC status is
still `degraded`; that does not block the satellite nowcast.

## 7. Ablation and verification

The artifact exposes `persistence`, `fixed_ne_demo`, `steering`, `optical` and
`blend` candidates. It does **not** compute FSS or lead-time skill: that
requires an independent truth dataset and the verification harness. The
`quality.ablation.truth_status` field is deliberately `not_evaluated`.

The next evaluation step is to run the deterministic nowcast over archived
events and compare the candidates with the pre-registered FSS/lead-time
protocol. Until then, no skill claim is made.

## 7.1 Valid-time anchoring and mass gate

`valid_utc` is anchored to `reference_utc + lead_min` (the issue reference),
while the observed fields are advected for `lead_min + observation_age_min` from
their own source time: C13 `frame_utc` and GLM window end. The payload exposes
`source_frame_utc`, `observation_age_min`, `glm_source_utc`,
`glm_observation_age_min` and per-lead `advection` minutes so the elapsed age
is never hidden in a mislabeled valid time.

The GLM mass gate compares advected mass against the original mass whose
uniform-motion destination remains inside the open domain
(`glm_expected_retained_mass`). Real outflow across the domain boundary is not
reported as a mass-conservation failure. The accepted ratio band is 0.8–1.25:
the upper headroom absorbs bilinear/rounding noise (1.2002 was observed on a
valid advection) without loosening the lower bound.

## 8. Commands

```bash
make deterministic-nowcast-test   # offline selftest
make deterministic-nowcast        # depends on nowcast-inputs

python3 scripts/build_deterministic_nowcast.py --leads 15,30,45,60
python3 scripts/build_deterministic_nowcast.py --selftest
```

The advected fields are deterministic for a fixed input set and reference time;
`generated_utc` is the build timestamp. It does not download data and does not
write to `datos/raw/` or `auditoria/`.

## 9. Limitations

- It is deterministic advection, not a PINN or a learned residual.
- It advects observed fields; it does not create a calibrated probability.
- Mass continuity is a sum-ratio diagnostic, not a physical conservation solver.
- The optical-flow vector is research-only; blending it is labelled, not an
  operational endorsement.
- It does not change `shadow_mode`, thresholds, CAP, MCP or public messages.
- The fixed NE candidate is a demo baseline, not a forecast method.
