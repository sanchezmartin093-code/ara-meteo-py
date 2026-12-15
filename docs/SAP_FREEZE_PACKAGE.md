# SAP freeze package — prepared, **not frozen**

**Status:** 2026-12-15. `docs/SAP.md` remains **v0.1 draft, pre-freeze**.
No `v0.1-sap-frozen` tag exists yet. This package lists the remaining human
actions so the freeze can be completed without silently changing the plan.

## 1. What is already in place

- `docs/SAP.md` sections 1–13: estimand, event definitions W1/W2/R1/R2/C1,
  data sources/exclusions, v0 rule engine, validation split, metrics, sample
  size, sensitivity, deviations log and governance rules.
- `docs/VERIFICATION_PROTOCOL.md` with POD/FAR/CSI/Brier/FSS/CRPS definitions,
  block bootstrap and lead-time curves.
- `docs/SAP_FREEZE_CHECKLIST.md`: the G0 checklist that still requires
  sign-off.
- Frozen case archive and `auditoria/HASHES.sha256`; `make hashes` passes.
- Shadow recorder running at ~10 min cadence; recent 24 h coverage is near
  100 % (see `/api/nowcast/shadow-status` `recent_24h`).
- P0/P1 fixes already documented as deviations/pre-freeze changes; after the
  freeze they would require a section 12 deviation entry.

## 2. Human actions still required before the tag

1. **Science lead written sign-off** on the SAP text, event definitions,
   thresholds and decision rule.
2. **Institutional liaison sign-off** (or explicit note that no liaison is
   yet appointed and the prototype remains non-official).
3. **OSF pre-registration** of the SAP PDF; record the OSF DOI/URL in
   `docs/SAP.md` section 11.
4. **Record the freeze commit SHA and SAP PDF hash** in the SAP/freeze record.
5. Create the annotated/signed tag:

   ```bash
   # after the OSF DOI and commit SHA are recorded and committed:
   git tag -a v0.1-sap-frozen -m "SAP v0.1 frozen; OSF DOI: <doi>; commit <sha>"
   git push origin v0.1-sap-frozen
   ```

Do not create this tag until steps 1–4 are complete. The tag freezes the plan
before the evaluation period is opened; any later change must be declared in
`docs/SAP.md` section 12 with date, reason, impact and approver.

## 3. Current readiness evidence (2026-12-15)

- Shadow archive: ~3.45 days total, ~67 % all-time coverage; recent 24 h
  recorder coverage near 100 %.
- Temporal ASOS/METAR join: 360 matched station-lead rows, 0 positive
  (≥70 km/h), 360 negative — descriptive only, not a skill claim.
- Raudal calibration: 4 matched positive segments, 0 negative controls vs
  ≥30/30 required.
- Ensemble verification: 5 cases, provisional in-sample spread inflation.
- P2 readiness (`make p2-readiness`): `blocked` by archive, IMERG, GPU,
  calibration and cost-loss gates.

## 4. Freeze record (to complete at freeze time)

| Field | Value |
|---|---|
| SAP version | v0.1 |
| Freeze date | _pending_ |
| Freeze commit SHA | _pending_ |
| OSF registration DOI/URL | _pending_ |
| SAP PDF SHA-256 | _pending_ |
| Science lead sign-off | _pending_ |
| Institutional liaison sign-off | _pending_ |
