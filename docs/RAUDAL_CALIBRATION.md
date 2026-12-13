# Raudal calibration table (event → street segment)

**Status:** insufficient event truth.
**Command:** `make raudal-calibration`.
**Outputs:** `datos/raudal/calibration_events.csv`,
`datos/outputs/raudal_calibration.json`.
**Public status page:** `/calibracion/`.

## 1. What it builds

| Source | Rows | Label |
| :--- | ---: | :--- |
| `real_events.csv` + `sen_event_crosswalk.csv` | 4 | positive, `screening_barrio_to_sen` |
| optional `--reports` GeoJSON | variable | positive, `citizen_report` |
| optional `--with-controls` | 0 in the pilot | assumed negative, `assumed_negative` |

The four crosswalk events are linked from a named barrio to the nearest SEN
point and then to the nearest street segment. They are **not event coordinates**.

## 2. Why it is not ready

Formal calibration needs, per event:

1. verified event coordinates or segment,
2. event time to the minute,
3. observed impact (depth, impassable, drag),
4. rainfall at the segment,
5. negative controls from the same storm.

The current catalog provides only day-level locality and impact level for most
events. The script therefore sets:

```json
"calibration_ready": false,
"status": "insufficient_event_truth"
```

and does not fit thresholds or publish skill scores.

## 3. How to make it ready

1. Geocode the 11 SEN points and verify them in the field.
2. Attach at least one verified segment and time to each event.
3. Add rainfall from DMH/IMERG for the event window.
4. Collect at least 30 positive events and 30 matched negative controls.
5. Freeze the table before fitting (`v0.1-sap-frozen`).
6. Run a leave-one-event-out calibration; report POD, FAR, CSI and lead time.

## 4. Guards

- The table is not used by the live map.
- No threshold is tuned on the same rows used for evaluation.
- Distance controls are labelled and excluded from formal metrics until
  verified.
