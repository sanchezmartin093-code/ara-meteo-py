# Raudal real-event catalog

This directory holds **documented R2 events** used as impact evidence, not as a
calibration table yet.

`real_events.csv` columns:

| Column | Meaning |
|---|---|
| `event_id` | Stable id (`YYYY-MM-DD-raudal-place`). |
| `event_date` | Local calendar date (America/Asunción). |
| `regime` | `convective`, `frontal`, `isolated` or `unknown`; media usually only supports `convective`/`unknown`. |
| `event_time_utc` | Minute-level UTC time when known; empty when the source only gives a day. |
| `dept_id` | Department code (`CEN` for Asunción/Central). |
| `locality` | Neighbourhood or city from the source. |
| `impact_level` | `low`, `moderate`, `high` or `extreme`. |
| `impact_type` | `raudal`. |
| `source` | Media or institutional source. |
| `source_url` | Public URL. |
| `confidence` | `low`, `medium` or `high`; media-only day-level cases are `medium`. |
| `notes` | What happened and any precision caveat. |

## What this is not

- It is **not** a multi-season calibration set. Thirty-one media-documented
  events are enough for descriptive verification, but not for a 30-per-stratum
  calibration.
- It is **not** minute-level truth. Most sources give only a day or an evening.
  A row with an empty `event_time_utc` cannot be joined to a 10-min forecast
  without an explicit time estimate.
- Regimes are mostly `convective` or `unknown`: media reports do not distinguish
  organised MCS from isolated cells. A real calibration must not pretend they do.
- It does **not** replace moderated citizen reports. It is the seed of a real R2
  catalog; the target is at least 30 events per stratum before any calibration.

## Verification

`tests/test_raudal_catalog.py` checks the schema, unique ids, allowed impact
levels, ISO dates and public URLs. `make test` and `make audit` run it.
