# Baseline report — hindcast, descriptive only

**Status:** frozen descriptive baseline, **not a skill claim**. **Date:** 2026-12-13.
**Artifact:** `datos/outputs/baseline_report.json`.
**Frozen copy:** `auditoria/fase0_linea_base/2026-12-13_baseline/`.
**Code:** [`scripts/build_baseline_report.py`](../scripts/build_baseline_report.py).
**Related:** [`SAP.md`](SAP.md), [`VERIFICATION_PROTOCOL.md`](VERIFICATION_PROTOCOL.md),
[`SHADOW_SEASON.md`](SHADOW_SEASON.md).

## 1. What was measured

The available hindcast verification dataset contains:

| Item | Value |
|---|---:|
| Rows | 35 |
| Events | 33 |
| Positive observations | 20 |
| Negative observations | 15 |
| Threshold | 0.50 |
| Bootstrap resamples | 1,000 |

The forecast field is the archived MVP hazard grid, not a retrained model and
not a replay of the current rule engine at alert time. The truth is METAR/ASOS
and curated impact evidence. There is no radar truth.

The dataset now carries `verification_cell_id` for all 35 rows and an
event-level chronological `split`: 20 rows in train, 7 in validation and 8 in
test, with no event or timestamp in more than one split. The split is a
reproducibility aid, not a substitute for the frozen SAP or the shadow season.

## 2. Overall contingency table

| | Event observed | Event not observed |
|---|---:|---:|
| Alert issued | 0 (hit) | 1 (false alarm) |
| No alert | 20 (miss) | 14 (correct negative) |

| Metric | Value |
|---|---:|
| POD | 0.00 |
| FAR | 1.00 |
| CSI | 0.00 |
| Bias | 0.05 |
| Brier score | 0.3946 |
| Brier skill score vs climatology | −0.6114 |

The archive produced **no hits at the 0.50 threshold**. The single alert was a
false alarm with a forecast probability of 0.59. Twenty observed events stayed
below the threshold. This is a negative baseline, and it is reported as such.

## 3. Why this is not a skill claim

1. It is a **hindcast** over an opportunistic event catalogue, not the
   pre-registered shadow season.
2. The forecast field is the archived MVP grid, not a calibrated operational
   model. It cannot be used to claim that the current rule engine has zero
   skill.
3. The truth is station/impact evidence without radar; wind truth is
   METAR/ASOS, and some events have no independent areal check.
4. FSS and CRPS are unavailable: the dataset has no spatial or ensemble columns.
5. The sample has 33 events and only 15 negatives; stratified cells are
   descriptive.

The frozen artifact therefore carries:

```json
{
  "status": "hindcast_descriptive_baseline",
  "is_skill_claim": false
}
```

## 4. What the result does tell us

- The archived probability field is **under-confident relative to the observed
  events**: 20 positives never crossed 0.50.
- A threshold of 0.50 is not useful for this field; the reliability table shows
  the lowest bin containing most rows with an observed frequency near 0.62.
- The next baseline must be computed on a calibrated probability, not on the
  raw MVP hazard index.
- The result is a useful **floor**: any future model or calibration must improve
  on zero hits without inventing a favourable dataset.

## 5. Reproduce

```bash
make baseline-test   # offline selftest
make baseline        # rebuild the report and the frozen copy
```

The command reads `datos/hindcast/verification_report.json` and
`datos/hindcast/verification_dataset.csv`. If either is missing it fails with an
actionable error; it never fabricates a report.

The frozen directory contains the 35-row dataset, the original verification
report, the dataset audit (catalog join and split/leakage checks) and a
`MANIFEST.json` with SHA-256 hashes, the catalog hash, the counts, the
partition metadata and the caveats. The baseline JSON itself carries the same
`partition` block.

## 6. Next steps

1. Freeze the SAP tag before the evaluation period is examined.
2. Complete a full convective season with the 10-minute archive and at least
   90% coverage.
3. Add spatial columns for FSS 20/40/60 km and ensemble columns for CRPS.
4. Recompute the baseline with the frozen SAP on a genuinely blind period.
5. Publish the verification report with data, code and hashes, including
   negative results.
