# W1 hindcast report — deterministic GFS gust baseline

**Status:** frozen descriptive hindcast baseline, **not a skill claim**. **Date:** 2026-12-15.
**Event definition:** SAP W1 — station gust ≥ 90 km/h (`docs/SAP.md` §2).
**Frozen copy:** `auditoria/fase0_linea_base/2026-12-15_w1_hindcast/`.
**Code:** `scripts/hindcast_fetch.py`, `scripts/hindcast_run.py`, `scripts/hindcast_snapshot.R`, `scripts/build_verification_dataset.R`.
**Reproduce:** `make hindcast-w1`.

## 1. Dataset

The corrected station catalogue (`datos/hindcast/events_w1_2021_2026.csv`) contains
**31 W1 events and 120 negative controls** from 20 airports (12 Paraguay, 5 Argentina,
3 Brazil) over five complete convective seasons (2021–22 through 2025–26). The 2026–27
season is excluded until the SAP is frozen.

| Item | Value |
|---|---:|
| Observations used | 151 / 151 |
| Verification rows | 153 |
| Event IDs | 140 |
| Positive observations | 31 |
| Negative observations | 120 |
| Rows with catalog cell | 153 / 153 |
| Split (rows) | 88 train / 33 validation / 32 test |

The small row/observation difference is the dataset builder matching two
observations to an additional lead window; both rows remain independently
traceable in `verification_dataset_audit.json`.

## 2. Forecast field and pairing

For each event, `hindcast_fetch.py --gfs-only --field-set gust` downloads only the
GFS 0.25° surface `GUST` field at the nearest hourly lead (compact byte-range
request, ~0.6 MB/event). The snapshot keeps only `gust_kmh`, the dataset samples the
nearest 165×165 grid cell at the station, and `--value-mode deterministic_exceedance
--event-threshold 90` emits `forecast_prob = 1` when `gust_kmh ≥ 90 km/h` and `0`
otherwise. This is a deterministic exceedance, not a calibrated probability.

## 3. Results at 90 km/h

| Metric | Value |
|---|---:|
| Hits / misses | 0 / 31 |
| False alarms | 0 |
| Correct negatives | 122 |
| POD | 0.00 |
| FAR | undefined (no alerts) |
| CSI | 0.00 |
| Bias | 0.00 |
| Brier score | 0.2026 |
| Brier skill vs climatology | −0.2541 |
| Brier 95% block-bootstrap CI | 0.1419–0.2638 |
| Brier skill 95% CI | −0.3584 to −0.1654 |

**Interpretation:** the raw deterministic GFS 0.25° surface-gust field never reaches
90 km/h at the station grid cell in these events. On the 31 positive events the
model grid maximum at the station cell is 60.9 km/h (median ~50 km/h), while the
observed W1 gusts are 90–102 km/h. This is a **negative baseline**: deterministic
GFS 0.25° gusts cannot be used as a W1 alert probability without bias correction,
downscaling/nowcasting or an ensemble/ML calibration step.

An exploratory test-split sensitivity at lower deterministic thresholds illustrates
the lack of usable separation: 45 km/h gives POD 0.60 / FAR 0.62 / CSI 0.30 on the
test rows, and 50 km/h gives POD 0.40 / FAR 0.60 / CSI 0.25. Those thresholds are
not adopted and are not calibrated; they are recorded to show why lowering the raw
threshold is not a fix.

## 4. What this closes and what remains

- Closes the event-definition gap: the station catalogue and verifier now use the
  SAP W1 threshold (90 km/h), not the legacy 70 km/h threshold.
- Closes the missing deterministic-GFS W1 verification artifact: 5 seasons, 20
  stations, frozen dataset/report/manifest with hashes.
- Still open: a model that actually resolves W1. Next candidates are GEFS member
  fractions, ECMWF/IFS, GOES-based nowcast features and calibrated combinations,
  evaluated on the same event-level splits after the SAP is frozen. No alert,
  threshold or `shadow_mode` flag changes from this report.
