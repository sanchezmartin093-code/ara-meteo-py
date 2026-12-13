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

### 1.1 Live-only recorder

By default the recorder is **live-only**:

- it waits up to 15 minutes for the ingest scheduler to load NWP;
- it does **not** archive `demo_fallback` snapshots;
- if NWP never loads, the recorder disables itself and the season shows a gap,
  not a fake live snapshot.

For diagnostics only, `ARA_ARCHIVE_DEMO=1` enables demo/fallback snapshots.
The default is `0`; the season gate expects a demo fraction near zero and treats
unexplained demo snapshots as a failure.

## 2. Coverage audit

```bash
make shadow-status-test   # offline selftest
make shadow-status        # report only
make shadow-check         # strict gate (30 days, ≥90% coverage, ≤10% demo)
```

The report is written to `datos/outputs/shadow_status.json`:

- first/last snapshot and span;
- expected 10-min slots vs actual coverage;
- demo/fallback fraction, non-live fraction and live NWP modes;
- gaps longer than 30 min;
- snapshots with missing `py_frames`.

The audit uses the **snapshot issue time from the filename**
(`mvp_YYYYMMDD_HHMMSSZ`), not `meta.generated_utc`, because the latter is the NWP
cycle and can be hours older than the moment the snapshot was archived.

Current archive on 2026-12-13: **30 snapshots, 12.1% coverage, demo fraction
0.70, non-live fraction 0.93, 4 gaps >30 min, span 1.72 days**. The first live
`live_gfs_gefs` snapshots have appeared, but this is **not** a completed season
and does not pass the gate.

Early archives recorded demo/fallback states. After the live-only change, a
demo snapshot means `ARA_ARCHIVE_DEMO=1` was set deliberately; otherwise a long
GFS outage appears as a coverage gap.

## 3. Gates

| Gate | Criterion | Current |
|---|---|---|
| Recorder | ≥90% of 10-min slots over the season | in progress (12.1%) |
| Live data | demo fraction ≤10% and non-live ≤10% | in progress (demo 0.70, non-live 0.93) |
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
