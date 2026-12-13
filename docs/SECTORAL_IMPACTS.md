# Sectoral impacts — conservative, uncalibrated matrix

**Status:** Phase 3, Step 11 first version. **Not calibrated**, not an alert.
**Date:** 2026-12-13.
**Contract:** `ara-alert/sectoral-impacts/v1`.
**Code:** [`scripts/build_sectoral_impacts.py`](../scripts/build_sectoral_impacts.py).
**Output:** `datos/outputs/sectoral_impacts.json` (regenerated, gitignored).
**Related:** [`IBF.md`](IBF.md), [`HAZARD_ACTION_LAYERS.md`](HAZARD_ACTION_LAYERS.md),
[`RAUDAL.md`](RAUDAL.md), [`DETERMINISTIC_NOWCAST.md`](DETERMINISTIC_NOWCAST.md).

## 1. What it does

It reads an existing MVP snapshot and maps the hazard fields to four sectors:

| Sector | Fields sampled | Life risk |
|---|---|---|
| `urban_flash_flood_raudales` | `flash_flood`, `rain` | yes |
| `power_grid` | `wind_gust`, `storm` | no |
| `road_mobility` | `rain`, `flash_flood`, `wind_gust` | no |
| `outdoor_safety` | `storm`, `wind_gust`, `hail_proxy` | yes |

For each sector and lead it reports:

- `hazard_index` 0–100 (the maximum of the sampled fields);
- `vulnerability` 0–1 from the static layer, or null;
- `risk_index = hazard_index × vulnerability`;
- `index`: `risk_index` when available, otherwise `hazard_index`;
- `level`: `informativo`, `amarillo`, `naranja` or `rojo`;
- `driver`: the sampled fields, vulnerability and values;
- `confidence`: `medium` only for a live snapshot with `data_quality = ok`,
  otherwise `low`;
- `basis: expert_defined_phase0_uncalibrated`;
- `calibrated: false`;
- `vulnerability_layer`: the static layer reference (or null if absent);
- `vulnerability_status`: `static_open_data` or `not_available`.

The sector `risk_index` is `hazard_index × vulnerability`. When the static
layer is absent, `risk_index` is null and the level uses the hazard index only.
The overall `civil_protection_level` is the maximum sector level
(`max_sector_level_weighted_by_life_risk`), with the full sector breakdown
preserved.

## 2. Level mapping

| Index | Level |
|---:|---|
| < 30 | `informativo` |
| 30–54 | `amarillo` |
| 55–74 | `naranja` |
| ≥ 75 | `rojo` |

This mirrors the public 30/55/75 display cuts. It is an **expert rule**, not a
calibrated probability.

## 3. Fail-closed behavior

The builder returns `insufficient_data` and no leads when:

- the snapshot is `demo_fallback`;
- the snapshot has no `py_grid`/`py_frames` (or `frames`);
- the target cell or fields cannot be sampled.

This is why the current `datos/archive/snapshots` (demo-heavy) does not produce
sector levels. A hindcast snapshot can be used explicitly for a descriptive
artifact:

```bash
python3 scripts/build_sectoral_impacts.py \
  --snapshot datos/hindcast/snapshots/mvp_....json \
  --out /tmp/sectoral_hindcast.json
```

Such an output is marked `mode: hindcast` and `status: degraded`.

## 3.1 Current live run

On 2026-12-13 the live `live_gfs_gefs` snapshot produced eight leads (0, 1, 2,
3, 6, 12, 18 and 24 h) with:

| Lead | Overall | Outdoor | Power | Road | Raudal |
|---:|---|---|---|---|---|
| +0 h | amarillo | amarillo | informativo | informativo | informativo |
| +1 h | amarillo | amarillo | informativo | amarillo | informativo |
| +2 h | naranja | naranja | informativo | amarillo | informativo |
| +6 h | naranja | naranja | informativo | informativo | informativo |

The overall level is driven by `outdoor_safety`; `power_grid` stays low because
the static OSM proximity weight at the target is about 0.38, and `raudales`
stays low because the sampled flood/rain fields are zero. This is an exposure
matrix, not a calibrated impact forecast.

The static layer has **262 finite cells** across the Asunción and Ciudad del
Este windows.

## 4. Output shape

```json
{
  "schema": "ara-alert/sectoral-impacts/v1",
  "status": "degraded",
  "source": {"snapshot": "...", "data_mode": "live_gfs_gefs", "mode": "live"},
  "target": {"name": "Asunción", "lat": -25.282, "lon": -57.635},
  "is_alert": false,
  "is_calibrated": false,
  "basis": "expert_defined_phase0_uncalibrated",
  "vulnerability_layer": ["datos/static/sector_layers.json#power_grid", "..."],
  "vulnerability_status": "static_open_data",
  "aggregation": "max_sector_level_weighted_by_life_risk",
  "life_risk_sectors": ["outdoor_safety", "urban_flash_flood_raudales"],
  "data_quality": {"status": "degraded", "...": "..."},
  "data_quality_match": true,
  "leads": [
    {
      "lead_minutes": 0,
      "valid_utc": "2026-12-13T11:30:21Z",
      "civil_protection_level": "naranja",
      "sectors": {
        "urban_flash_flood_raudales": {"...": "..."},
        "power_grid": {"...": "..."},
        "road_mobility": {"...": "..."},
        "outdoor_safety": {"...": "..."}
      }
    }
  ],
  "limitations": ["..."]
}
```

## 5. Alert JSON and CAP

Every alert carries a `sectoral_impacts` object with the four sector levels,
`overall`, `aggregation` and `risk_index = hazard_index × vulnerability`.
The Rust evaluator loads `sector_layers.json` and
`raudal_susceptibility.json` at first use. If a layer is absent it falls back to
the hazard index and declares `vulnerability_status: not_available`.

CAP 1.2 exports the same levels as standard parameters:

```text
ARA:sector_overall
ARA:sector_urban_flash_flood_raudales
ARA:sector_power_grid
ARA:sector_road_mobility
ARA:sector_outdoor_safety
```

## 6. API and MCP

Read-only endpoint:

```text
GET /api/nowcast/sectoral
```

- `200` when `datos/outputs/sectoral_impacts.json` exists;
- `404` with `{"status":"pending"}` when absent;
- `cache-control: no-store`;
- override: `ARA_SECTORAL_IMPACTS`.

MCP tool: `get_sectoral_impact` (proxies the endpoint; demo returns pending).
The tool always exposes `is_calibrated: false` and `vulnerability_layer: null`.

## 7. Commands

```bash
make sector-layers-test   # offline layer selftest
make sector-layers        # OSM power/road/outdoor layers (network)
make sectoral-test        # offline matrix selftest
make sectoral             # latest snapshot; fails closed on demo

python3 scripts/build_sectoral_impacts.py --selftest
python3 scripts/build_sectoral_impacts.py --snapshot ...
```

## 8. Limitations

- The vulnerability layers are static OSM proximity/fraction proxies, not an
  ANDE feeder map, traffic model or municipal event registry.
- The matrix uses a single target cell, not an areal polygon.
- The levels are expert rules, not calibrated impact probabilities.
- The matrix is not an alert and does not change `shadow_mode`, thresholds, CAP
  or public messages.
- Sector-specific verification needs moderated impact data before any
  calibration claim.
