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

## Opt-in mapping

Set:

```bash
ARA_CAP_PROBABILITY_CERTAINTY=1
```

Then the feed maps the calibrated probability:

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
the probability mapping, including a non-finite probability fallback.
