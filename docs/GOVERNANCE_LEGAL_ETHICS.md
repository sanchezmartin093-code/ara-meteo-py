# Governance, legal and ethics

## 1. Authority

The Dirección de Meteorología e Hidrología (DMH), under DINAC, is the competent
authority for meteorological warnings in Paraguay. Ára Alert does not replace it.

Until a formal agreement exists, Ára Alert is:
- a **research prototype** and **decision-support tool**;
- explicitly labelled "no oficial" in every public message;
- silent (shadow mode) for at least one full season.

A public service that issues its own "red alert" without DMH would create legal
exposure and, more importantly, could confuse the public during an emergency.

## 2. Legal framework (Paraguay)

| Norm | Relevance |
|---|---|
| Ley 5282/2014 — acceso a la información pública | request historical EMAs, CAP archive, ANDE logs |
| Ley 7593/2025 — protección de datos personales | phone numbers, emails, location; **in force Nov 2027**, compliance window 2026–2027 |
| Constitución, art. 33 and 135 | privacy and hábeas data |
| Ley 6534/2020 | credit data; not the main regime, but still relevant |

The data-protection law is not yet in force, but the product must be designed as if it
were: consent, purpose limitation, minimisation, retention, security, breach response
and a contact point for data subjects.

## 3. Liability

- Terms of service must state that alerts are probabilistic, may be wrong, and do not
  replace official instructions.
- No guarantee of delivery; SMS and email can fail.
- The product must never say "evacuate" or "official alert"; it recommends actions.
- Consider civil liability insurance before public launch.
- Keep an immutable audit log of every alert and every delivery attempt.

## 4. Consent and personal data

- **Double opt-in** for SMS and email (web form + confirmation).
- Store only: channel address, location (department or pin), language, quiet hours,
  consent timestamp, opt-out status. No names, no ID numbers.
- Encrypt at rest; restrict access; log reads.
- Retention: active while subscribed + 30 days; then delete.
- One-click opt-out in every message; honour it within 24 h.
- No sharing with third parties beyond the delivery provider (data-processor agreement).
- No location tracking beyond the subscription point.
- Minors: not targeted.

## 5. Ethics

- **False alarms are not free.** They erode trust and can cause injuries during
  evacuations. The design prefers a missed low-confidence alert over a confident false
  one, except for `rojo` where the cost asymmetry justifies a lower threshold.
- **Equity:** not everyone has a smartphone or data. SMS and community intermediaries
  (schools, health centres, municipalities) are part of the design.
- **Language:** Spanish and Guaraní. Guaraní messages must be written/validated by
  native speakers, not machine-translated.
- **Accessibility:** WCAG AA, colour-blind-safe palette, large text, low-bandwidth mode.
- **Transparency:** publish the method, the verification reports and the failures.
- **No stigmatisation** of neighbourhoods or institutions in post-event reports.

## 6. Institutional checklist (MOU)

- [ ] Scope and responsibilities (who issues what).
- [ ] Data sharing: EMAs, radar, CAP, ANDE.
- [ ] Attribution and logos.
- [ ] Liability and disclaimers.
- [ ] Escalation protocol and contacts.
- [ ] Joint post-event review.
- [ ] Exit clause and data return.
- [ ] Privacy roles (controller/processor).
- [ ] Security incident notification.

## 7. Incident response

1. Detect (monitoring, user report, DMH call).
2. Contain (pause dispatcher, kill switch).
3. Notify (subscribers, DMH, partners).
4. Correct (fix data/model, reissue if needed).
5. Review (within 48 h, public note).
6. Record (audit log, SAP deviation if applicable).

## 8. Kill switch

A single operator must be able to:
- stop all outbound messages;
- mark the service as degraded on the web;
- purge a queued alert before delivery.

The kill switch is tested before every season.
