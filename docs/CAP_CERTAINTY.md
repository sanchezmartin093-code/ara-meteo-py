# CAP `<certainty>` — optional probability mapping

**Status:** opt-in, default off. **Date:** 2026-12-13.
**Code:** `crates/clima-server/src/feeds.rs` (`cap_certainty`).
**Related:** [`ALERT_DELIVERY_ARCHITECTURE.md`](ALERT_DELIVERY_ARCHITECTURE.md),
[`VERIFICATION_PROTOCOL.md`](VERIFICATION_PROTOCOL.md).

## Default

The CAP 1.2 feed keeps the existing confidence mapping:

| Internal confidence | CAP `<certainty>` |
|---|---|
| `high` | `Likely` |
| `medium` | `Possible` |
| `low` | `Unlikely` |

This is the default and is unchanged unless the opt-in flag is set.

## Alert probability fields

Alert JSON exports `hazard_index` (0–100 composite screening index, **not** a
probability) and `probability_calibrated` (calibrated exceedance probability
when available; `null` in Phase 0). The old uncalibrated `peak / 100`
`probability` field has been removed from the alert contract.

## Opt-in mapping

Set:

```bash
ARA_CAP_PROBABILITY_CERTAINTY=1
```

Then the feed maps **`probability_calibrated`** when it is present and finite; if
it is `null`, the feed falls back to the confidence mapping above. The hazard
index is never treated as a probability.

| Probability | CAP `<certainty>` |
|---:|---|
| ≥ 0.80 | `Likely` |
| 0.50–0.79 | `Possible` |
| < 0.50 | `Unlikely` |

`Observed` is never emitted for a forecast; it is reserved for an actual
observation.

## Why it is opt-in

The current probabilities (GEFS fractions, motion ensemble) are **uncalibrated**.
Turning this flag on before reliability calibration would overstate certainty.
The default stays confidence-based until a multi-season calibration exists.

## Tests

`crates/clima-server/src/feeds.rs` includes unit tests for both the default and
the probability mapping, including `None` fallback when no calibrated
probability exists and a non-finite calibrated-probability fallback.
