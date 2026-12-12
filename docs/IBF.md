# Impact-based forecasting (IBF) — Ára Alert

**Status:** Phase 0 policy, implemented in `clima-core::assess_impacts` and exported in
`/api/alerts.json` and `/api/alerts.cap.xml`. **Basis:** `expert_defined_phase0_uncalibrated`.

## 1. Why impact-based

A gust threshold in km/h is a hazard statement. It does not tell a school, a
municipality or ANDE what is likely to happen, and it cannot be verified against
societal outcomes. WMO's impact-based forecasting and warning (IBF/W) guidance, and
the Chilean DMC/SENAPRED split, both separate three things:

1. **hazard** — what the atmosphere will do (km/h, mm/h, probability);
2. **impact** — what that is likely to do to exposed assets and people;
3. **action** — what a civil-protection actor decides to do about it.

Ára Alert remains a meteorological layer. It does **not** declare civil-protection
levels. It publishes a hazard layer plus an explicit, auditable impact assessment so
that the actor with the mandate can make the action decision with better evidence.

## 2. The Phase 0 matrix

Bands are applied independently to the wind, rain and raudal (flash-flood) proxies;
the alert impact level is the maximum, and the expected-impact list is the union
(deduplicated, capped at six items). Copy is public-facing Spanish; the machine token
is language-neutral.

| Proxy band (0–100) | Impact level | Wind | Torrential rain | Raudal |
|---|---|---|---|---|
| ≥ 85 | **extreme** | Structural damage to light roofs and sheds; widespread tree/pole fall; prolonged ANDE outages; risk to people | Widespread flash flooding; stream overflows and impassable crossings; rescue/evacuation risk | Severe flash floods with life risk; preventive evacuation near streams |
| 70–84 | **high** | Roof blow-off and isolated tree fall; localised ANDE outages; risk to motorcycles and high vehicles | Localised flash flooding and flooded streets; traffic disruption in low areas | Dangerous stream crossings; vehicles swept away |
| 55–69 | **moderate** | Loose objects displaced; branches and young trees down; isolated power cuts | Street flooding in low areas; reduced visibility | Water accumulation at stream crossings |
| < 55 | **low** | No impact items emitted | No impact items emitted | No impact items emitted |

The matrix is deliberately conservative: it lists **plausible** impacts at each band,
not a damage forecast. It is anchored on the outcomes that Paraguay actually records:
ANDE outages, tree fall, roof damage and flash-flood crossings.

### 2.1 Why these anchors

- **ANDE outages** are the most frequent, spatially extensive and verifiable storm
  impact in the country; they also have an operational actor who can use lead time.
- **Tree fall and roof damage** are the classic wind impacts reported by media and
  municipal crews, and they are visible in the field-report layer.
- **Raudal crossings** are the dominant flash-flood life-safety impact in Asunción and
  Central, and they are the reason a rain-only threshold is insufficient.

### 2.2 Raudal is not river flooding

The raudal proxy describes a short urban flash flood (street, low crossing, small
arroyo), not the slow river flood of the Paraguay/Paraná system. The current chain uses
GEFS P(rain ≥ 15 mm/h), a bounded P(rain ≥ 30 mm/h) bonus, GFS 0–10 cm soil moisture and
a static urban-basin weight with six Asunción hotspot anchors. It does **not** include a
DEM, drainage capacity or imperviousness, and the 3-hourly GEFS rate cannot resolve a
30-min burst. See [`RAUDAL.md`](RAUDAL.md) for the full chain, verification tiers and
roadmap. The index is experimental and must not be described as a calibrated probability
of a raudal.

## 3. Representation in the API

JSON (`/api/alerts.json`, `schemas/alert.schema.json`):

```json
"impact": {
  "level": "high",
  "expected": ["Voladura de techos y caída de árboles aislados", "..."],
  "basis": "expert_defined_phase0_uncalibrated",
  "indicators": {"peak_pct": 78, "wind_pct": 78, "rain_pct": 64, "raudal_pct": 51}
}
```

CAP 1.2 (`/api/alerts.cap.xml`): the hazard is the standard `<severity>` element; the
action and impact layers travel as parameters so aggregators can consume both without
conflating them:

```xml
<parameter><valueName>ARA:civil_protection_level</valueName><value>naranja</value></parameter>
<parameter><valueName>ARA:impact_level</valueName><value>high</value></parameter>
<parameter><valueName>ARA:impact_basis</valueName><value>expert_defined_phase0_uncalibrated</value></parameter>
<parameter><valueName>ARA:expected_impacts</valueName><value>…; …</value></parameter>
```

## 4. Verification and calibration plan

The frozen SAP primary endpoint is unchanged. IBF adds **secondary, impact-stratified
verification**, reported separately:

| Question | Metric | Truth source |
|---|---|---|
| Did the expected impact occur? | Impact POD / FAR by level | ANDE outage log, municipal tree/roof reports, media, field reports |
| Did we over-warn? | False-alarm rate at `high`/`extreme` | Same, with a 24 h attribution window |
| Is the matrix ordered? | Monotonicity of impact frequency across bands | Multi-season contingency table |
| Is the copy stable? | Drift in `expected` strings | Schema/hash test in CI |

Requirements before any calibration claim:

1. At least one full convective season (Oct–Mar) in shadow mode.
2. A deduplicated impact dataset with explicit provenance and ascertainment flags.
3. Spatial verification (neighborhood/FSS) in addition to point contingency tables.
4. Hierarchical Bayesian estimates with credible intervals; no point estimates from a
   single event.

## 5. Limitations

- The matrix is **expert-defined**, not calibrated. The `basis` token says so.
- Impact data are opportunistic and biased toward urban, media-covered events.
- A single wind band cannot represent exposure or vulnerability; Phase 1 will add
  modifiers (antecedent rain, soil saturation, time of day, ANDE fragility). The raudal
  branch already consumes GFS top-layer soil moisture, but the urban-basin weight is
  static and the 3-hourly GEFS rate is too coarse for a 30-min burst.
- The matrix is Spanish-first because it is public copy; translations must preserve
  the impact meaning, not just the words.

## 6. Relationship to the frozen SAP

This is a **declared extension**, not a silent change. It does not alter the frozen
primary endpoint, the pre-registered lead-time-at-fixed-FAR decision rule, or the
shadow-season gate. Any impact-weighted metric is secondary and must be labelled as
such in the verification report.

## 7. Sources

- WMO, *Guidelines on Multi-hazard Impact-based Forecast and Warning Services* (2015,
  updated guidance).
- DMC / SENAPRED (Chile): separation between meteorological alert and civil-protection
  level.
- SMN Argentina, SAT-TE Calor: published methodology and mortality evidence as a model
  for making thresholds auditable.
- NWS Impact-based Warning Tags (IBW): impact tags attached to warnings.

## Revision log

| Date | Change |
|---|---|
| 2026-12-12 | First version: matrix, API/CAP representation, verification plan |
| 2026-12-12 | Raudal branch clarified: GFS soil-moisture antecedent, dry-soil floor, R2a–R2c tiers and 3-hourly GEFS limitation (`docs/RAUDAL.md`) |
