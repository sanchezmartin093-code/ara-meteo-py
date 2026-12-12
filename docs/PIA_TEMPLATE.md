# Privacy Impact Assessment (PIA) — template

**Status:** template. Complete before any subscriber, phone number, precise location or
impact report is collected in production. Required for gate **G3**.

**Legal context (Paraguay):** Ley 7593/2025 (data protection, in force from Nov 2027),
Constitution Art. 33/36, and sector rules. This is not legal advice; a local lawyer must
review the final PIA.

## 1. Purpose and scope

- Product: Ára Alert nowcasting and (future) alert delivery.
- Data subjects: subscribers, users who share location, citizens who submit impact reports,
  on-call staff.
- Systems: web/PWA, API, dispatch worker, archive, logs, support inbox.
- Out of scope: official DMH/SEN systems.

## 2. Data inventory

| Data | Source | Purpose | Sensitive? | Retention |
|---|---|---|---|---|
| Phone number | subscriber | SMS alerts | yes (identifiable) | until opt-out + 30 d |
| Email | subscriber | email alerts | yes | until opt-out + 30 d |
| Push endpoint/keys | browser | PWA push | pseudonymous | until unsubscribe |
| Department | subscriber | alert targeting | low | until opt-out |
| Precise location | browser opt-in | local risk, reverse geocode | yes | not stored (or < 24 h) |
| Impact report | citizen | verification | may identify | 2 seasons, then aggregate |
| Logs/IP | infrastructure | security/ops | yes | 90 d |
| Alert/audit log | system | accountability | low | 5 years |

## 3. Lawful basis and consent

- Subscribers: **explicit opt-in**, purpose-specific, easy withdrawal, no pre-ticked boxes.
- Location: **separate** opt-in; the app must work without it.
- Impact reports: consent + clear notice; no names required.
- Minors: do not target under-18 subscriptions without a guardianship process.
- No secondary use (advertising, profiling, sale) without a new basis.

## 4. Minimisation and privacy by design

- Collect only department/city, not exact coordinates, unless the user asks for local risk.
- Round or hash coordinates when sharing approximate impact zones.
- Separate identity (phone/email) from event data; use pseudonymous subscriber IDs.
- Do not put phone numbers, emails or precise coordinates in Git, logs or CAP messages.
- Rate-limit and authenticate admin endpoints; least-privilege tokens.

## 5. Retention and deletion

- Subscriber data: deleted within 30 days of opt-out; backups purged on the next cycle.
- Location: ephemeral; if cached, < 24 h and encrypted.
- Impact reports: 2 convective seasons, then aggregate/anonymise.
- Logs: 90 days, except security incidents.
- Document the deletion job and test it quarterly.

## 6. Security

- Encryption in transit (TLS) and at rest (database/storage).
- Secrets in a secret manager, rotated quarterly; never in the repo.
- Access control, MFA for admins, audit logs, backups with restore tests.
- Vendor review: SMS, email, push, hosting, analytics. Data-processing agreements.
- Incident response: 72 h notification to the authority and affected users when required.

## 7. Third parties and transfers

| Vendor | Data | Location | Safeguards |
|---|---|---|---|
| Cloudflare | IP, request logs | global edge | DPA, minimisation |
| SMS provider | phone, message | fill | DPA, sender ID |
| Email provider | email, message | fill | DPA |
| Push service | endpoint/keys | browser vendor | standard |
| Analytics | aggregated | fill | cookieless preferred |

## 8. Risks and mitigations

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Phone/email leak | medium | high | encryption, least privilege, rotation |
| Precise location exposure | medium | high | opt-in, rounding, no storage |
| Re-identification from reports | medium | medium | aggregate, remove free text PII |
| Spoofed alert/phishing | medium | high | signed messages, official domain, user education |
| Vendor breach | low | high | DPA, minimization, incident clause |
| Over-collection by logs | high | medium | log scrubbing, retention |

## 9. DPIA checklist

- [ ] Data inventory complete and approved.
- [ ] Lawful basis and consent text reviewed.
- [ ] Retention/deletion implemented and tested.
- [ ] Security controls verified; secrets rotated.
- [ ] Vendor DPAs signed.
- [ ] Incident response and breach notification tested.
- [ ] Privacy notice published and linked in the app.
- [ ] Data subject request process (access, correction, deletion) defined.
- [ ] Children/vulnerable groups addressed.
- [ ] Cross-border transfer reviewed.
- [ ] Sign-off by the science lead, legal counsel and institutional liaison.

## 10. Review

Review annually, before each season, and after any incident or new data source. Record
changes in the audit log and update the public privacy page.
