# Two-layer alerts: hazard vs. civil-protection action

**Status:** implemented (`clima-core` enums + `PublicAlert` fields + CAP parameters).
**Date:** 2026-12-12.

## 1. The problem

Most public warning products collapse two different questions into one colour:

- *How unusual is the atmosphere?* (hazard)
- *What should a civil-protection actor do?* (action)

Chile separates them: DMC issues the meteorological alert, SENAPRED sets the
civil-protection level. That split is useful because the same hazard can justify
different actions depending on exposure, vulnerability, soil saturation, time of day
and institutional capacity. Collapsing them makes the product hard to verify and easy
to over-interpret.

Ára Alert adopts the split without claiming the civil-protection mandate. It publishes
the hazard layer, an explicit impact assessment, and a **recommended** action level
that is clearly experimental.

## 2. The two layers

| Layer | Field | Semantics | Owner in Paraguay |
|---|---|---|---|
| Hazard | `hazard_severity` | Meteorological severity: `none`, `minor`, `moderate`, `severe`, `extreme` | DMH-DINAC (official); Ára Alert experimental |
| Impact | `impact.level` | Expected societal impact: `low`, `moderate`, `high`, `extreme` | Shared evidence layer |
| Action | `civil_protection_level` | Recommended action: `informativo`, `amarillo`, `naranja`, `rojo` | SEN / municipalities (mandate); Ára Alert recommendation only |

`level` remains in the payload as a **legacy alias** of `civil_protection_level` so
existing consumers do not break. New consumers must read the explicit fields.

## 3. Phase 0 mapping

The action level is derived from the impact level, not directly from the hazard
percentile:

| Hazard severity (proxy) | Impact level | Civil-protection level |
|---|---|---|
| `none` (< 55) | `low` | `informativo` |
| `minor` (55–69) | `moderate` | `amarillo` |
| `moderate` (70–84) | `high` | `naranja` |
| `severe` (85–92) | `extreme` | `rojo` |
| `extreme` (≥ 93) | `extreme` | `rojo` |

The hazard has five classes; the action has four. That asymmetry is intentional: CAP
distinguishes `Severe` from `Extreme`, while the action scale has one top level.

Worked example: a wind proxy of 88 is `severe` hazard, `extreme` impact (roof/tree/ANDE
anchors) and `rojo` action. A rain-only event at 72 is `moderate` hazard, `high`
impact and `naranja` action. The fields can diverge; consumers must not assume a fixed
mapping.

## 4. Phase 1: vulnerability and exposure modifiers

The action layer may be raised above the impact baseline by declared modifiers:

| Modifier | Example | Effect |
|---|---|---|
| Antecedent rain / soil saturation | GFS 0–10 cm soil moisture (0.10→dry, 0.40→wet) or the nearest EMA 24 h rain total | Raise raudal impact one band; both inputs are implemented, but the 72 h rain modifier remains Phase 1 |
| Time of day | Overnight event in a flood-prone basin | Raise action for evacuation |
| Exposure | School dismissal window, outdoor event | Raise action, not hazard |
| Infrastructure fragility | Known ANDE feeder failure | Raise action for pre-positioning |
| Population vulnerability | Informal settlements near streams | Raise action for evacuation |

Modifiers must be explicit, logged, and defensible in the verification report. They
are **not** a license to inflate alerts; any modifier that raises action without a
matching impact anchor is a defect.

## 5. How the layers travel

JSON:

```json
"hazard_severity": "severe",
"civil_protection_level": "rojo",
"impact": {"level": "extreme", "expected": ["..."], "basis": "expert_defined_phase0_uncalibrated"},
"level": "rojo"
```

CAP 1.2:

- `<severity>` = hazard layer (`Minor|Moderate|Severe|Extreme`).
- `ARA:civil_protection_level` = action layer.
- `ARA:impact_level`, `ARA:impact_basis`, `ARA:expected_impacts` = impact layer.

`<status>Test</status>` and the `NO OFICIAL DMH` sender name stay in place while
`shadow_mode` is true. A CAP consumer must never treat this feed as an official
warning.

## 6. Governance rules

1. **Ára Alert never claims the action mandate.** The action level is a recommendation
   with an evidence trail, not a civil-protection declaration.
2. **Hazard and action are recorded separately** in the archive, so a future audit can
   ask whether the action was justified by the hazard and the impact evidence.
3. **Divergence is a feature, not a bug.** If the action level is raised by a
   vulnerability modifier, the hazard field stays unchanged; the reason is logged.
4. **No silent relabelling.** A change to the mapping is a documented policy change,
   with a revision log entry and a schema-compatible rollout.

## 7. Failure modes to watch

- **Hazard inflation:** using the action level as a proxy for severity in public copy.
- **Action creep:** raising the action level without an impact anchor or a logged
  modifier.
- **Consumer confusion:** aggregators reading only `level` and ignoring the two
  explicit fields.
- **CAP misuse:** mapping `civil_protection_level` back into `<severity>` and losing
  the distinction.

## 8. Sources

- DMC (Chile) alertamientos and SENAPRED civil-protection levels.
- WMO CAP 1.2 and impact-based forecasting guidance.
- `docs/REGIONAL_LANDSCAPE.md` §6 ("what to copy from Chile").
- `docs/IBF.md` for the impact matrix.

## Revision log

| Date | Change |
|---|---|
| 2026-12-12 | First version: layers, mapping, CAP representation, governance |
