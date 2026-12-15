# UI guide and quick tutorial

**Scope:** public Svelte PWA (`web/`) served at `https://www.ara-alert.com/`.
**Last UI revision:** 2026-12-13.

This guide documents the map controls, the layer semantics and the quick tutorial
shown in the left drawer.

## 1. Layer semantics

| Rail button | Key | What it represents | Main inputs |
|---|---|---|---|
| **Amen.** | `threat` | Conservative composite: maximum of the five hazard fields over the active domain (Paraguay by default; South America in the `macro_sa` view). Screening index, **not a probability**. | rain, storm, wind gust, hail proxy, raudal |
| **Lluvia** | `rain` | Two modes: **GFS rain rate (mm/h)** by default, or **GEFS P(rain ≥ 1 mm/h)** as the secondary view. Probability is not a rain amount. | GEFS/GFS/ECMWF/WRF, antecedent rain |
| **Convec.** | `storm` | Two modes: **CAPE (J/kg)** by default, or **probability of organised convection**. CAPE is the environment, not the intensity. | CAPE/CIN, 0–6 km shear, ensemble rain, GOES/GLM cold tops, BTD and cooling |
| **Viento** | `wind_gust` | Two modes: **GFS gust speed (km/h)** or **P(gust ≥ 70 km/h)**. The probability is not a wind speed. | GFS 10 m gust, GEFS gust ensemble |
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
- The composite covers the **active domain**: the higher-resolution Paraguay
  grid by default, and the South America grid in the `macro_sa` view. All five
  individual layers follow the same rule. Share links can force a domain with
  `?domain=focus_py` or `?domain=macro_sa`.
- If the composite is high, open the individual layer to identify the driver.

## 3. Timeline vs satellite

- The bottom timeline (`+0h … +24h`) changes the **forecast hazard fields**.
- `+0h` is the **model cycle start** (a GFS 00Z cycle starts at 21:00 PY the
  previous day), not the current clock. The live GFS artifact carries hourly
  leads **0–6 h** plus 12/18/24 h; the app opens on the step whose valid time is
  closest to now and **keeps following the clock** while it advances.
- The dock prints the **clock time first** (`08:00 PY`) with the lead as a small
  badge (`+5h`); the slider ticks are absolute hours (`08h`, `09h`, …), and a
  thin cyan marker shows where "now" falls between the discrete leads.
- Scrubbing the slider or pressing play pauses auto-follow; the button reads
  **Siguiendo** while following and **Ahora** when manual; pressing it returns to
  the closest step and resumes. The dock always prints the valid date and time
  in PY.
- GEFS is 3-hourly. Its ensemble fractions at 1/2/4/5 h are linearly
  interpolated between the bracketing GEFS steps and labelled as derived; no
  value is extrapolated beyond the available steps.
- The satellite overlay is a **single current frame** (updated every ~10 min);
  it does not move with the timeline.
- The timeline dock shows the active layer name and the model cycle.
- Pink dashed lines are **live storm-station ETA vectors**: origin at the
  station, direction from the blended motion, length at the +60 min lead. The
  hard-coded demo vectors are only shown when `data_mode = demo_fallback`; the
  client filters them out in live mode, and the server clears them when live
  NWP is loaded.

### Short-range nowcast (0–60 min)

- The **Horas / Minutos** toggle switches the dock to the 10-member
  motion-perturbation ensemble. The slider then moves through `+15, +30, +45,
  +60 min` and the map raster shows **P(cold cloud)** at the selected lead.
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

### Compact mode

- Legend cards collapse on small screens and **auto-collapse after choosing a
  mode**. Tap the card header to reopen it.
- The timeline dock has a chevron. Collapsed, it shows only the current hour,
  the active layer and the play button; the choice is persisted in
  `localStorage`.
- The old storm-vector card was removed. Hover the pink line or label for the
  one-line explanation (origin, lead, motion speed/direction, "not wind, not an
  alert").

### Colour semantics

All layers share one **severity** scale:

| Colour | Meaning |
|---|---|
| Green | Low |
| Yellow | Moderate |
| Orange | High |
| Red | Very high |
| Dark red | Extreme |

The legend label carries the unit: `%` for probability, `km/h` for wind speed,
`mm/h` for rain rate. Yellow always means *moderate severity*, never "high" in
one layer and "moderate" in another. Low probabilities (<30%) stay transparent;
physical spectra show their low values in green.

The **interface accent is cyan**, not red: active layers, active tabs, the play
button and the current-time marker use cyan/blue. The severity palette
(green/yellow/orange/red/dark red) is reserved for data, so a red control is
never mistaken for a red hazard.

Physical fields also draw **contour lines with numeric labels** (`10/25/50
mm/h`, `40/60/80 km/h`, `1500/3000/4500 J/kg`) from zoom 4.5, and the threat
index labels its 60/75 contours. The labels are the colour-blind-safe redundancy:
the map does not depend on hue alone. Labels carry units; the raster colour
remains secondary.

### Probability vs spectrum

The intended pattern is one **primary physical field** view plus the specific
**event probability** as the second option, stacked below it:

| Layer | Physical (primary) | Probability / risk (secondary) | Status |
|---|---|---|---|
| Viento | gust speed (km/h) | P(gust ≥ 70 km/h) | Implemented |
| Lluvia | rain rate (mm/h) | P(rain ≥ 1 mm/h) | Implemented |
| Convección | CAPE (J/kg) | P(organised storm) | Implemented; CAPE is environment, not intensity |
| Granizo | no physical size | hail potential | Not available; stays potential |
| Raudal | street depth (m) | risk index | Implemented; depth is local Mburicaó pilot only |

The **Lluvia** toggle is `Lluvia mm/h` / `Probabilidad`; the storm toggle is
`CAPE J/kg` / `Probabilidad`; the wind toggle is `Velocidad km/h` /
`Probabilidad ≥70%`. Rain, wind and convection open on the physical field by
default; the probability is the second, lower option. Raudal keeps the national
risk index as its default because depth exists only for the 3,147 street
segments of the Mburicaó pilot; in the depth view the national raster is
cleared, so the map is intentionally empty outside Asunción until you zoom in.
Rain rate and CAPE use the same severity colours with their own units.

### Wind: speed vs probability

The **Viento** layer has a local toggle:

- **Velocidad km/h** (default): continuous GFS 10 m gust speed, 0–120 km/h,
  with a colour-blind-safe sequential scale. This is a physical speed, not a
  probability.
- **Prob. ≥70%**: the GEFS probability that the gust reaches 70 km/h. The
  30–54, 55–74 and ≥75 figures are **percentages**, not km/h.

The speed view is descriptive and uncalibrated. It does not change the alert
threshold (70 km/h) used by the engine, CAP and verification. The probability
view remains the product layer tied to those alerts.

### Naming: two different “ensembles”

The UI never calls both products an “ensemble” without qualification:

| Label | Product | What it means |
|---|---|---|
| **Lluvia** / “Lluvia intensa — probabilidad GEFS” | Hourly `rain` hazard layer | GEFS 31-member probability of ≥ 1 mm/h at the forecast hour. Shown as a 0–100 index, not a rain amount. |
| **Ensamble de movimiento (0–60 min)** | Short-range nowcast | 10-member C13 brightness-temperature ensemble that perturbs only cell motion. It is an uncalibrated cold-cloud probability, **not** a calibrated probability of rain, and it issues no alerts. |

Rules for new copy:

- The hourly layer is always “probabilidad GEFS”, never a bare “ensemble”.
- The minute field is always “ensamble de movimiento”, qualified by its 0–60 min
  window and by “no calibrado”.
- Both keep the explicit negative: Lluvia does not measure convection; the
  minute field does not measure rain.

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

## 3.2 Shareable view state

The URL mirrors `layer`, `mode`, `domain` and, only when the timeline is in
manual mode, `h`. While the app is following the clock it omits `h`, so a
reload keeps following. `domain=focus_py` opens the map on Paraguay;
`domain=macro_sa` opens the continental context. The side drawer has a
**Copiar enlace** action with a clipboard fallback. Coordinates and the picked
point are never written to the URL. The first paint shows a small shimmering
**Cargando pronóstico…** bar over the timeline area until the hourly payload
arrives.

## 3.1 Status and trust

A persistent chip at the top centre reads **Experimental · sin avisos oficiales**
and, on wide screens, the live cycle and its age (`GFS 06Z · hace 4 h 25 min`).
The dot is green for live data and amber for demo/degraded. Tapping the chip
opens the menu with the methodology and disclaimers. The nowcast pending state
is a compact **Minutos · pendiente** button, not a permanent warning line.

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

### View modes and action-first summary

- The top-bar mode button cycles **Ciudadano → Municipal → Técnico** and the
  drawer exposes the same three-way selector. The choice persists in
  `localStorage` (`ara_view_mode`).
- **Ciudadano:** map, action-first summary (“¿Qué hago ahora?”), alerts CTA,
  share and quick links; the technical layer rail is hidden.
- **Municipal:** opens the summary with four operational sector cards
  (drenaje/raudales, red eléctrica, movilidad, aire libre) derived from the same
  uncalibrated indices. They are decision-support prompts, not calibrated
  impacts.
- **Técnico:** shows the layer rail and full technical controls.
- The collapsed citizen summary is a discreet pill (`● Sin amenaza ▸`) that
  expands on click/tap; it does not cover the map or show a large card.

### Reports: offline queue and moderation

- Reports are queued in `localStorage` (`ara_pending_reports_v1`) when the
  network fails and flushed automatically on reconnect.
- The report modal explains what to report and the privacy rule (no names,
  plates or exact addresses).
- A collapsible **Moderación de reportes (operador)** section accepts
  `ARA_ADMIN_TOKEN` in memory (never persisted), lists pending reports and
  calls `POST /api/reports/:id/moderate` to accept/reject.

### Accessibility & mobile checks

- Skip link to the map, visible `:focus-visible` outlines, ARIA live text
  summary, 44px touch targets on coarse pointers and reduced-motion support
  (disables animations and wind particles).
- Automated Lighthouse in citizen and municipal modes: Accessibility 100,
  Best Practices 100, SEO 100. Native Guaraní review and screen-reader/320px
  manual testing remain human tasks.

## 6. Changes in this UI revision

- Added the **Amenaza** composite layer and made it the default view.
- Renamed **Torm → Convección** and **Lluvia → Lluvia intensa** in metadata,
  accessible names and tooltips.
- Added one-line tooltips explaining the rain/convection difference.
- Made the **Sat legend** collapsible and scrollable (`max-height: 72vh`).
- Removed the **Paraguay/Sudamérica** domain toggle, the **Campo** button and
  the **Estac** button from the layer rail.
- Added the **Tutorial rápido** section to the left drawer.
- Let the composite raster follow the active domain (South America by default) and hid values < 30.
- Added the **Ahora (0–60 min)** panel, the **Horas / Minutos** timeline toggle
  and the point-sheet cold-cloud card. Minute mode is uncalibrated and
  movement-only.
- Added the sectoral impact cards to the alert panel and the ASOS / ensemble /
  shadow-season sections to the science panel. All are descriptive, with no
  skill or calibration claim.
- Added a **Velocidad km/h / Prob. ≥70%** toggle inside the Viento layer, plus a
  permanent storm-vector help card and stacked legends.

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
