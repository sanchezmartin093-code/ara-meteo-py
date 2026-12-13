# Shadow season — archive, coverage and gate

**Season:** 2026-10-01 → 2027-03-31 (America/Asunción).  
**Status:** recorder implemented; the season is running in shadow mode.  
**Rule:** no public alerts until the G2 gate and the governance gate pass.

## 1. What is archived

The server records a **compact gzipped snapshot every 10 minutes**:

```text
datos/archive/snapshots/mvp_YYYYMMDD_HHMMSSZ.json.gz
```

Each file contains:

- `meta`: product, engine, `data_mode`, `nwp_source`, `generated_utc`,
  `shadow_mode`, `py_grid`;
- `py_frames`: the national 165×165 hazard fields `rain`, `storm`,
  `wind_gust`, `hail_proxy`, `flash_flood` for every forecast hour.

Stations, ETA vectors and the macro South America grid are deliberately excluded.
The compact snapshot is ~100–300 KB gzipped, not the full multi-megabyte payload.

`scripts/build_verification_dataset.R` reads `.json.gz` directly.

## 2. Coverage audit

```bash
make shadow-status-test   # offline selftest
make shadow-status        # report only
make shadow-check         # strict gate (30 days, ≥90% coverage, ≤10% demo)
```

The report is written to `datos/outputs/shadow_status.json`:

- first/last snapshot and span;
- expected 10-min slots vs actual coverage;
- demo/fallback fraction and live NWP modes;
- gaps longer than 30 min;
- snapshots with missing `py_frames`.

Example from the first day of the archive: 28 snapshots, 41.8% coverage,
75% demo, 3 gaps >30 min. That is expected while the archive is being
populated; it is **not** a completed season.

## 3. Gates

| Gate | Criterion | Current |
|---|---|---|
| Recorder | ≥90% of 10-min slots over the season | in progress |
| Live data | demo fraction ≤10% | in progress |
| Gaps | no gap >30 min unexplained | in progress |
| G2 | POD ≥0.60, FAR ≤0.40 for W1 at 0–60 min, 95% CI | not evaluated |
| Governance | `docs/GOVERNANCE_READINESS.json` all true | blocked |

`make shadow-check` is the end-of-season gate. It is intentionally **not** part
of `make audit` until the season is complete; `make shadow-status-test` is.

The frozen hindcast baseline in `docs/BASELINE_REPORT.md` is a descriptive
reference, not G2 evidence. It covers 33 catalogued events, produced no hits at
the 0.50 threshold and must not be presented as a shadow-season result.

## 4. What counts as a failed season

- Coverage below 90% or a demo fraction above 10%.
- No live GFS/GEFS/GOES for long stretches.
- Station observations missing around the events.
- The verification report not published with data, code and hashes.

A failed season is still published. The credibility of the product depends on it.
