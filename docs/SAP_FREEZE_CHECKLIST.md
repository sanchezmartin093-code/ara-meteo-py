# SAP freeze checklist (G0)

**Current status:** `docs/SAP.md` is **v0.1 draft, pre-freeze**. No `v0.1-sap-frozen` tag
exists yet. Do **not** freeze without the science lead’s written sign-off.
See [`SAP_FREEZE_PACKAGE.md`](SAP_FREEZE_PACKAGE.md) for the prepared freeze record
and the remaining human actions (sign-off, OSF DOI, tag).

Freezing means: the analysis plan, event definitions, windows, metrics and sensitivity
analyses are fixed **before** the evaluation period is opened. Deviations are declared
later in section 12.

## 1. Content gate

- [ ] Scope and non-scope are explicit (research prototype; not official warnings).
- [ ] Estimand is a calibrated probability of exceedance, not a deterministic value.
- [ ] Event definitions W1/W2/R1/R2/C1 have thresholds, windows and truth sources.
- [ ] Geography, cells, buffers and target points are fixed.
- [ ] Data sources, latency, licences and exclusions are listed.
- [ ] Missing-data mechanism (MCAR/MAR/MNAR) and handling are specified.
- [ ] DAG and minimal adjustment set are included (no Table 2 fallacy).
- [ ] Primary vs secondary/exploratory outcomes and multiplicity correction are stated.
- [ ] Verification metrics (POD/FAR/CSI/FSS/Brier/BSS), CIs and block bootstrap are defined.
- [ ] Stratification by regime (MCS, wake low, isolated, front) is defined.
- [ ] Baselines (DMH CAP, persistence, climatology, SALLJ rule) are defined.
- [ ] Sensitivity analyses (±thresholds, with/without radar, day/night, leave-one-event-out).
- [ ] Sample-size and “descriptive only” rules are stated.
- [ ] Deviations section exists and is empty.

## 2. Data and code gate

- [ ] The case archive is frozen and hashed (`auditoria/HASHES.sha256` verifies).
- [ ] The archive recorder is running and its index is current.
- [ ] The analysis code is committed; the commit SHA is recorded in the SAP.
- [ ] The environment is sealed (`session_info.txt`, package versions).
- [ ] A dry run of `make analyze`, `make manifest`, `make verify` passes.
- [ ] The verification report template exists and is linked.

## 3. Pre-registration

- [ ] Create an OSF (or PROSPERO, if applicable) registration with the SAP PDF.
- [ ] Record the registration DOI/URL in `docs/SAP.md`.
- [ ] Create the signed Git tag `v0.1-sap-frozen`.
- [ ] Publish the tag/commit and the SAP PDF hash.
- [ ] Announce the freeze date internally and to the institutional liaison.

## 4. Sign-off

| Role | Name | Decision | Date |
|---|---|---|---|
| Science lead | | approve / reject | |
| Institutional liaison | | approve / reject | |
| Independent reviewer (optional) | | approve / reject | |

## 5. After freeze

- Any change requires a **Deviation from the pre-specified SAP** entry with date, reason,
  impact and approver.
- Do not re-run the evaluation period after seeing outcomes without declaring it.
- Negative results are published.
- Re-freeze only with a new version (`v0.2-sap-frozen`) and a new registration.
