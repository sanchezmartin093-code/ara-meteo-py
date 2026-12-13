# UI guide and quick tutorial

**Scope:** public Svelte PWA (`web/`) served at `https://www.ara-alert.com/`.
**Last UI revision:** 2026-12-13.

This guide documents the map controls, the layer semantics and the quick tutorial
shown in the left drawer.

## 1. Layer semantics

| Rail button | Key | What it represents | Main inputs |
|---|---|---|---|
| **Amen.** | `threat` | Conservative composite: maximum of the five hazard fields, limited to the Paraguay window + sentinel belt. Screening index, **not a probability**. | rain, storm, wind gust, hail proxy, raudal |
| **Lluvia** | `rain` | Probability of rain from the ensemble, rendered as a 0–100 index. Does **not** measure convection. | GEFS/GFS/ECMWF/WRF, antecedent rain |
| **Convec.** | `storm` | Probability of organised convection. Does **not** measure rain amount. | CAPE/CIN, 0–6 km shear, ensemble rain, GOES/GLM cold tops, BTD and cooling |
| **Viento** | `wind_gust` | Probability of gusts ≥ 70 km/h. It is not the expected wind speed. | GEFS gust ensemble |
| **Granizo** | `hail_proxy` | Hail potential proxy without radar. | CAPE, shear, lapse rate, freezing level, storm probability |
| **Raudal** | `flash_flood` | Urban flash-flood risk index. | rain, P30, antecedent rain, urban basin weight, WRF |
| **Flujo** | particles | Wind-flow particles. | wind field |
| **Sat** | satellite | GOES-19 ABI C13 IR cloud tops + GLM lightning flashes. | NOAA GOES-19 |

### Why `rain` and `storm` stay separate

- A dry microburst can have high convection and low rain.
- Stratiform heavy rain can have high rain probability and low convection.
- Actions differ: lightning/hail/gust shelters vs flood-prone crossings.
- Verification, CAP events and the impact matrix are hazard-specific.

The composite `threat` view is a UI convenience; it never replaces the
separate fields in the engine, verification or CAP.

## 2. Default view

The app opens on **Amenaza**:

- Cell value = `max(rain, storm, wind_gust, hail_proxy, flash_flood)`.
- Values below 30 are hidden to avoid washing the map with low probabilities.
- The raster is masked to `PY_THREAT_BBOX` (`-63.5, -28.5, -53.5, -19.0`), the
  Paraguay window + sentinel belt. Individual layers still cover the full
  South America domain.
- If the composite is high, open the individual layer to identify the driver.

## 3. Timeline vs satellite

- The bottom timeline (`+0h … +24h`) changes the **forecast hazard fields**.
- The satellite overlay is a **single current frame** (updated every ~10 min);
  it does not move with the timeline.
- The timeline dock shows the active layer name and the model cycle.

### Short-range nowcast (0–60 min)

- The **Horas / Minutos** toggle switches the dock to the motion-perturbation
  ensemble. The slider then moves through `+15, +30, +45, +60 min` and the map
  raster shows **P(cold cloud)** at the selected lead.
- `Detalle →` opens the **Ahora (0–60 min)** panel with p10/p50/p90 brightness
  temperature, cold-cloud probability, lightning p90, motion vector, QC and the
  point-level evolution.
- The point sheet adds a compact **Ahora (0–60 min)** card with the cold-cloud
  probability at each lead.
- Minute mode is explicitly labelled **experimental, uncalibrated, movement
  only**. It does not issue alerts and it hides the hourly station ETA vectors
  so they are not confused with the minute field.
- If the API artifacts are absent, **Minutos** stays disabled and the panel
  shows an explicit pending state.

### Sectoral impacts in alerts

- When the alert engine publishes `sectoral_impacts`, the alert panel adds four
  cards: **Raudal**, **Red eléctrica**, **Movilidad** and **Aire libre**.
- Each card shows the sector level, the `risk_index` (or the hazard index when
  vulnerability is unavailable) and the overall sector level.
- The note is explicit: static OSM exposure, uncalibrated with observed impacts,
  not an alert.

### Verification, ensemble and shadow season

The science panel adds three collapsible sections, all descriptive and
collapsed by default:

- **ASOS station verification:** status, cycle, rows, positives, maximum
  observed gust and a per-station table. Always "no skill claim".
- **Short-range ensemble:** cases, mean CRPS/Brier/RMSE, spread, spread
  inflation, rank histogram and `is_skill_claim = false`.
- **Shadow season:** snapshots, coverage, non-live fraction, span, gaps and the
  coverage gate (`CUMPLIDA` / `NO CUMPLIDA`). The season remains open.

## 4. Satellite legend

The `Sat` button shows GOES-19 IR + GLM. The legend is a collapsible, scrollable
card in the layer panel:

| Colour | Cloud-top temperature | Meaning |
|---|---|---|
| Blue-grey | −15 to −35 °C | Medium clouds; cloud shield, not necessarily rain |
| Yellow/orange | −35 to −52 °C | Moderate convection; growing towers |
| Orange/red | −52 to −68 °C | Very cold tops; strong updrafts, hail/gust potential |
| Magenta/white | < −68 °C | Overshooting tops; intense convection |
| Yellow dot | — | GLM lightning flash in the last ~2 minutes |

The legend states **“No es lluvia ni radar”**: IR observes cloud tops, not surface
precipitation. Cold tops can be displaced by parallax; cirrus can be cold without
significant rain.

## 5. Left-drawer tutorial

The left drawer (hamburger menu) contains **🎓 Tutorial rápido**:

1. Choose a layer and read the composite first.
2. Understand Lluvia vs Convección.
3. Move the timeline; the satellite stays current.
4. Tap the map to open the point sheet (probabilities, meteogram, actions).
5. Turn on Sat and read the IR colour legend.
6. Configure alerts; shadow mode does not send public warnings.

The tutorial opens on the first visit, can be collapsed, and the **Entendido**
button stores `ara_tutorial_done=1` in `localStorage` so it does not reopen
automatically. The **Abrir capas** button closes the drawer and opens the layer
panel.

## 6. Changes in this UI revision

- Added the **Amenaza** composite layer and made it the default view.
- Renamed **Torm → Convección** and **Lluvia → Lluvia intensa** in metadata,
  accessible names and tooltips.
- Added one-line tooltips explaining the rain/convection difference.
- Made the **Sat legend** collapsible and scrollable (`max-height: 72vh`).
- Removed the **Paraguay/Sudamérica** domain toggle, the **Campo** button and
  the **Estac** button from the layer rail.
- Added the **Tutorial rápido** section to the left drawer.
- Constrained the composite raster to the Paraguay window and hid values < 30.
- Added the **Ahora (0–60 min)** panel, the **Horas / Minutos** timeline toggle
  and the point-sheet cold-cloud card. Minute mode is uncalibrated and
  movement-only.
- Added the sectoral impact cards to the alert panel and the ASOS / ensemble /
  shadow-season sections to the science panel. All are descriptive, with no
  skill or calibration claim.

## 7. Files

| File | Change |
|---|---|
| `web/src/App.svelte` | Tutorial section, default layer `threat`, tutorial persistence, short-range nowcast state |
| `web/src/lib/NowcastNow.svelte` | New 0–60 min panel (p10/p50/p90, cold-cloud probability, QC) |
| `web/src/lib/TimelineBar.svelte` | Horas / Minutos toggle and minute legend |
| `web/src/lib/AlertsModal.svelte` | Sectoral impact cards from `sectoral_impacts` |
| `web/src/lib/ScienceModal.svelte` | ASOS, ensemble and shadow-season sections |
| `web/src/lib/LayerDrawer.svelte` | Amenaza button, renames, tooltips, collapsible Sat legend, removed rail buttons/domain toggle |
| `web/src/lib/MapCanvas.svelte` | Composite field rendering, late GOES layer attachment, IR opacity/cache version |
| `web/src/lib/geo.js` | `threat` metadata, `hazardIndex`, Paraguay-window mask |
| `web/src/styles.css` | Satellite legend, tutorial styles |

## 8. Accessibility

- Rail buttons keep visible labels and descriptive `aria-label`/`title`.
- The satellite legend is an `aside` with `aria-label`, and its header is a
  button with `aria-expanded`.
- The tutorial is an ordered list; the close button is a normal button.
- Colour is never the only cue: labels, percentages and text descriptions are
  present.
