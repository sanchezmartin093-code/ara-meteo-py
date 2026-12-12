# Memorandum of Understanding (MOU) — template

**Between:** Dirección de Meteorología e Hidrología (DMH-DINAC) and Ára Alert /
Universidad Nacional de Asunción (UNA) **[confirm legal names]**.

**Status:** template. Not legal advice. Required for gate **G3** before any public alert.

## 1. Purpose

Define how Ára Alert provides **decision support** and machine-readable feeds to the DMH
and how the DMH remains the sole authority for official warnings, while protecting the
public from conflicting messages.

## 2. Scope

- Territory: Asunción and Departamento Central (Phase 1); expansion by annex.
- Hazards: severe wind, torrential rain, hail proxy, flash flood.
- Products: map/status, CAP 1.2/RSS/JSON feeds, verification reports, training.
- Not in scope: replacing DMH forecasts, issuing official alerts, legal representation.

## 3. Roles

| Party | Responsibilities |
|---|---|
| DMH-DINAC | Official warnings, validation, authority, CAP distribution, public communication |
| Ára Alert/UNA | Experimental nowcasting, evidence, feeds, verification, technical support |
| SEN (annex) | Civil protection actions, impact reporting, drills |

## 4. Alert authority and no parallel warnings

- Ára Alert **never** issues an official “red alert” in competition with the DMH.
- Public messages carry **NO OFICIAL DMH-DINAC** until this MOU is signed and a joint
  protocol says otherwise.
- Any public alert must be either (a) an official DMH product, or (b) an explicitly
  labelled experimental/read-only information product approved by both parties.
- Two independent triggers are required for orange/red; no single-person issuance.

## 5. Data sharing

- DMH provides: CAP feed, EMAs, radar frames (when available), WRF outputs, and historical
  data under Ley 5282/2014.
- Ára Alert provides: nowcast polygons, confidence, verification, archive, and incident
  reports.
- Licences, attribution, latency and retention are listed in Annex A.
- No personal data is exchanged unless a separate PIA and DPA are signed.

## 6. CAP and interoperability

- CAP 1.2 is the exchange format; the internal JSON is private.
- Ára Alert feeds are `status=Test` until the joint protocol is approved.
- The DMH may ingest, redistribute or reject Ára Alert products without penalty.
- A shared identifier and `<references>` scheme is defined in Annex B.

## 7. Attribution and branding

- Co-branding: “Ára Alert — apoyo experimental a la DMH” once approved.
- The DMH logo is used only with written permission.
- Publications cite both parties and the data licences.

## 8. Liability and disclaimers

- Ára Alert is decision support, not a guarantee; no warranty of accuracy or availability.
- Each party retains responsibility for its own products and staff.
- The MOU does not transfer legal authority or liability to Ára Alert.
- Insurance and indemnity clauses are reviewed by legal counsel.

## 9. Privacy and security

- Subscriber data is processed under the PIA and Ley 7593/2025.
- Security incidents are notified within 24 h; personal-data breaches follow the legal
  notification timeline.
- Access to DMH data is least-privilege and logged.

## 10. Term, review and termination

- Initial term: 24 months, automatically renewed for 12 months unless notice.
- Review every season; either party may terminate with 60 days’ notice.
- On termination, data is returned/destroyed per Annex A; public messages are updated.
- Disputes are resolved in good faith, then by the competent Paraguayan courts.

## 11. Annexes

- A. Data list, licences, latency, retention.
- B. CAP identifiers, references, polygons, message templates.
- C. Joint SOP and escalation tree.
- D. PIA and security contact.
- E. Verification report template.

## 12. Signatures

| Party | Name | Role | Date |
|---|---|---|---|
| DMH-DINAC | | | |
| Ára Alert / UNA | | | |
| SEN (optional) | | | |
