# Mechanism diagnosis — 8 December 2026, Asunción

**Question.** Was the damaging wind a microburst/downburst, a wake low, or a gravity
wave? The answer determines which predictors Ára Alert can use.

**Short answer.** The instrumental evidence is consistent with a **wake low (baja de
estela) with a superimposed gravity-wave component**, behind an organised MCS that moved
north of Asunción. A classic microburst is **not** supported as the primary mechanism.
Confidence: high for "not a classic downburst"; moderate (≈0.8) for "wake low" as the
dominant mechanism, because no radar or 1-min surface network was available.

## Evidence

| Time (HOP) | Observation (SGAS, Luque) | Reading |
|---|---|---|
| 19:00 | 250° 10 kt, QNH 1007 | convective/stratiform passage |
| 19:25 | QNH 1005 | pressure minimum of the first oscillation |
| 20:00 | 300° 10 kt gust 20 kt (37 km/h), QNH 1010 | **+5 hPa in 35 min** |
| 21:00 | 020° 11 kt, QNH 1009 | wind veers, pressure starts to fall |
| **21:56** | **070° 25 kt gust 40 kt (74.1 km/h), QNH 998** | **−11 hPa in 56 min; wind at the pressure minimum** |
| 22:00 → 09:00 | METAR NIL | station outage during and after the peak |

Supporting evidence:

- **MCS position.** DMH reported the organised system moving from the Chaco (≈19:00)
  northwards through Central, San Pedro and Concepción. Asunción was therefore **behind
  and south of** the convective core when the damage occurred.
- **Satellite.** GOES-19 ABI 10.3 µm shows a deep cloud shield over Asunción: mean
  brightness temperature in a 60 km box was −72.5 °C at 20:50, −71.4 °C at 21:30,
  −69.9 °C at 21:50 and −69.2 °C at 22:00; the minimum was −79.3 °C at 20:50. Every
  pixel in the box was below −60 °C. This is a mature MCS anvil, not a clear-air
  environment. (These are apparent-pixel values. The parallax-corrected reanalysis,
  which shifts the box ~10 km NW, gives −71.0, −70.5, −69.2 and −68.5 °C; every
  pixel remains below −60 °C.)
- **Wind direction.** The peak gust came from **070°** (ENE) while the system moved
  north/northeast. In a wake low the wind blows **toward the rear** of the MCS, i.e.
  roughly opposite to its motion; a downburst would blow **along** the storm motion.
- **Pressure amplitude.** 12 hPa between the pre-event maximum (1010) and the minimum
  (998), with rapid ±5 hPa oscillations. Wake lows typically produce 4–10 hPa
  perturbations and pressure falls of 4–10 hPa/h (Johnson & Hamilton 1988; Gaffin;
  Coleman & Knupp 2011). A 10 hPa fall in 20 min has been documented.
- **Duration.** DMH reported 30–35 min of sustained wind; EFE reported 40–60 min.
  Microbursts last 5–15 min; wake lows last 1–3 h.
- **Regional context.** Posadas (SARP) recorded a 39 kt gust at 20:00 HOP from 320°,
  consistent with a regional organised system, not an isolated cell.

## Signature scoring

| Signature | Wake low | Downburst | Observed | Points to |
|---|---|---|---|---|
| Pressure change at the wind maximum | fall | rise (mesohigh) | −11 hPa | wake low |
| Wind direction | toward the rear | along storm motion | 070° vs N/NE motion | wake low |
| Timing relative to the core | after passage | at the leading edge | 2–3 h after | wake low |
| Cloud structure | stratiform shield | convective core overhead | deep anvil, core to the north | wake low |
| Duration | 1–3 h | 5–15 min | 30–60 min | wake low |
| Rapid oscillation | gravity wave common | not typical | ±5 hPa in <1 h | wave component |

**Verdict:** wake low + gravity wave. Downburst cannot be excluded at sub-city scale
(there is no instrument inside the damaged neighbourhoods), but it is not needed to
explain the observations and would contradict the pressure sign and wind direction.

## What is missing

- **Radar.** The only Paraguayan radar (San Lorenzo) has been out of service since May
  2026. SINARAME frames for Resistencia/Las Lomitas are token-gated and have no public
  archive. Without radial velocity we cannot see the descending rear-inflow jet directly.
- **Surface network.** San Lorenzo (OMBG) stops at 20:00 HOP; SGAS goes NIL at 22:00 HOP.
  There is no 1-min pressure series inside Asunción.
- **Damage survey.** The 100–120 km/h figure is damage-based, not anemometer-based.

## Consequences for Ára Alert

1. **Pressure is a first-class predictor.** A dense barometer network (10–20 stations)
   would have detected the 12 hPa gradient with 20–40 min of lead time. This is cheaper
   and more specific than any satellite-only approach.
2. **Do not rely on lightning jumps.** The mechanism is stratiform/subsident; lightning
   may be decreasing when the wind arrives.
3. **Direction matters.** The model must compare surface wind direction with MCS motion.
4. **The "cone" must include the rear flank.** An optical-flow cone that follows the
   convective core would have pointed away from Asunción.
5. **Triggers to test** (draft, to be calibrated):
   - Δp ≤ −3 hPa/h in a 15–30 min window at ≥ 2 stations within 60 km;
   - pressure amplitude ≥ 8 hPa between mesohigh and mesolow;
   - wind veer ≥ 30° with falling pressure;
   - cloud shield ≤ −60 °C over the target area;
   - radar rear-edge reflectivity gradient / RIJ when available.
   The pressure tendency must be corrected for the semi-diurnal barometric tide
   S2 (A₂ ≈ 1.4 hPa, phase ≈ 10:00 local); otherwise the afternoon tide alone can
   contribute ~0.7 hPa/h to the apparent fall.
6. **Parallax.** The GOES-19 10.3 µm cloud-top positions used above are apparent
   (surface-intersection) coordinates. For 14–16 km tops over Asunción the true
   cloud is displaced ~10–15 km NW of the apparent pixel; the corrected analysis
   is in `datos/outputs/goes19_parallax_2026-12-08/` (the frozen case directory is
   preserved unchanged).
7. **Falsification.** A radar radial-velocity cross-section showing a descending RIJ
   together with a mesohigh and wind aligned with storm motion would overturn this
   diagnosis. That is the first target of the next field campaign.

## References

- Johnson, R. H., & Hamilton, P. J. (1988). The relationship of surface pressure
  features to the precipitation and airflow structure of an intense midlatitude squall
  line. *Monthly Weather Review*.
- Gaffin, D. M. Wake low severe wind events in the Mississippi River valley.
  NWS Morristown.
- Coleman, T. A., & Knupp, K. R. (2011). A review of three significant wake lows over
  Alabama and Georgia. *Weather and Forecasting*, 26(5).
- Coleman, T. A., & Knupp, K. R. (2016). Article review and case studies of
  non-traditional severe local windstorms. *Journal of Operational Meteorology*.
