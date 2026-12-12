# Regional alert landscape — Paraguay and Latin America

**Status:** reference document for Phase 0. **Reviewed:** 2026-12-12 (UTC).
**Question:** where does Ára Alert sit relative to the official meteorological alert
systems of Paraguay and Latin America, and what can it legitimately add?

Short answer: it does not compete with any of them. Every country in the region has a
mandated national meteorological and hydrological service (NMHS) that issues official
warnings, and most have a civil-protection layer that translates those warnings into
actions. Ára Alert is a **thin, open, sub-hourly layer** over that architecture: it
targets the 0–60 min mesoscale gap that official departmental warnings do not resolve,
in one country, for two hazards, with published verification and an explicit
`shadow_mode`.

This document is the evidence base for `/comparativa/` on the public site and for
[`CAPABILITY_COMPARISON.md`](CAPABILITY_COMPARISON.md), which covers the DMH specifically.

---

## 1. What "standard" means in the region

Three layers coexist, and conflating them produces bad comparisons.

| Layer | What it is | Examples | Binding? |
|---|---|---|---|
| Intergovernmental standard | Alerting-authority register, CAP 1.2 exchange, multi-hazard alerting framework | WMO Register of Alerting Authorities, WMO Severe Weather Information Centre (SWIC/GMAS), CAP 1.2, Early Warnings for All | Yes for members, not a product |
| National mandate | The NMHS issues the official meteorological warning; civil protection declares alert levels | DMH-DINAC, SMN, INMET, DMC, INAMHI, IDEAM, SENAMHI, INUMET, SENAMHI Bolivia | Yes |
| Sub-national / sectoral | Municipal heat plans, health surveillance, utility and school protocols | Asunción heat recommendations, Córdoba heat plan, state civil defence apps | Partial |

Two consequences for this project:

1. **Authority is not a feature you can out-engineer.** Ára Alert can be faster,
   finer or more transparent than an NMHS; it cannot be the official voice without a
   mandate. This is why every surface carries `NO OFICIAL DMH-DINAC`.
2. **CAP is table stakes, not differentiation.** A public CAP 1.2 feed is the minimum
   interoperability contract for civil defence, radio and aggregators. Ára Alert
   already publishes one (`/api/alerts.cap.xml`); the differentiator is the
   *nowcast content and its verification*, not the envelope.

### 1.1 The regional baseline in practice

- **Lead time:** NMHS warnings typically run from 6–48 h (synoptic and mesoscale
  environment) down to 1–6 h for nowcasting where radar exists. Departmental or
  provincial polygons are the usual spatial unit.
- **Levels:** almost every service uses a 3–4 colour scale (green/white → yellow →
  orange → red), with country-specific semantics. The colours are *not* harmonised
  across borders, and a "red" in one country is not a "red" in another. This is a known
  source of confusion in border regions and in cross-border media.
- **Channels:** web + social media + press release dominate; SMS and cell broadcast are
  uneven. Brazil (Defesa Civil `40199`), Chile (SAE), Peru (SISMATE) and Uruguay
  (SAT-Móvil, decree 244/026, 2026) have mass mobile channels. Paraguay still relies on
  app/SMS opt-in (SEN) and messaging channels (DMH), not population-wide cell broadcast.
- **Machine-readable output:** CAP feeds exist in several countries but coverage is
  partial and undocumented. There is no regional CAP aggregator with full South
  American coverage; WMO SWIC lists what each member publishes.
- **Verification:** almost no NMHS publishes routine POD/FAR/lead-time verification for
  convective nowcasting. This is the clearest scientific gap Ára Alert can occupy.

---

## 2. Paraguay

### 2.1 Institutional map

| Actor | Role | Public products (observed 2026-12) |
|---|---|---|
| **DMH-DINAC** — Dirección de Meteorología e Hidrología | Sole competent meteorological authority | Daily forecast, **numbered meteorological warnings** (`meteorologia.gov.py/avisos`), special meteorological bulletins with colour zones, heat/cold pages, WRF output, river levels, radar page, satellite imagery; distribution by web, X (`@DMH_paraguay`), WhatsApp channel and press |
| **SEN** — Secretaría de Emergencia Nacional | Civil protection, declaration of alerts, response | **SAT-SEN** app, SMS alerts by department, community devices **SAT** (fixed, siren + voice in Spanish/Guaraní) and **SATITO** (portable receiver); situation reports |
| **MSPBS / DGVS** | Health surveillance and heat-health communication | Heat advisories, epidemiological bulletins, national early-warning system for health events |
| **Municipalities (e.g. Asunción)** | Local heat and response recommendations | Heat recommendations, cooling advice, local protocols |
| **ANDE** | Utility | Outage information and storm-safety messaging |

### 2.2 How a DMH warning actually looks

A DMH warning is a short official text with fixed fields: phenomenon expected, issue
date/time (HOP), body text, coverage zone and affected departments. Warnings are
numbered sequentially (e.g. `Aviso Meteorológico N° 1432/2026`) and each new warning
replaces the previous one. Special bulletins add **colour zones** (naranja / amarilla /
blanca) with rainfall and gust thresholds for multi-day events.

What it does well:

- official, trusted, and reaches the press within minutes;
- broad lead time (hours to days) and national coverage;
- institutional authority to trigger SEN and municipal action.

What it does not do (by design or capacity):

- no sub-hourly, object-based nowcast of an individual storm;
- no probabilistic polygon with a calibrated confidence;
- no public verification of hits, misses and false alarms;
- no machine-readable CAP feed identified in public channels during this review;
- no population-wide cell broadcast;
- radar unavailable for much of 2026 (the only national radar has been out of service
  since May 2026, per the project case file), so the mesoscale observing gap is real.

### 2.3 The gap in one line

Paraguay has an **official, broad and early** warning system and an **opt-in** delivery
system (SAT-SEN). It does not have a **local, short, probabilistic and verifiable**
nowcast layer. That is the niche, and it is deliberately narrow.

---

## 3. Latin America at a glance

The table compares the *public, documented* surface of each system. It is a landscape
map, not a rating: mandates, budgets and hazard profiles differ too much for a score.

| Country | Authority | Warning product / levels | Mass delivery | Notable strength | Main limitation for 0–60 min |
|---|---|---|---|---|---|
| **Argentina** | SMN | General alerts (verde/amarilla/naranja/roja) + **SAT-TE Calor** (57 localities, daily 19:00, 24 h validity, amarilla/naranja/rojo) | Web, app, media, provincial systems | Heat-health system with explicit mortality evidence and published methodology | Convective nowcast still areal/departmental; no object-based polygon |
| **Bolivia** | SENAMHI | Advisories and warnings by region | Web, media, civil defence | Andean/Amazon hazard coverage | Radar and station density; institutional capacity |
| **Brazil** | INMET + CEMADEN + Defesa Civil | INMET alerts (amarelo/laranja/vermelho); CEMADEN hydro-geological alerts | **SMS 40199**, apps, TV, cell broadcast pilots | Largest, most mature multi-agency ecosystem; dense radar in the South/Southeast | Coverage and response capacity vary hugely by state |
| **Chile** | DMC + SENAPRED | DMC alertamientos (aviso/alerta/alarma); SENAPRED green/yellow/red and ATP | **SAE cell broadcast**, apps, media | Clean split between meteorological hazard and civil-protection level | Strong for synoptic/frontal events; convective nowcasting less developed |
| **Colombia** | IDEAM + UNGRD | IDEAM alerts (roja/naranja/amarilla) and bulletins | Web, media, UNGRD chains | Hydrological + landslide + fire integration | Convective nowcasting and verification are limited |
| **Ecuador** | INAMHI | Advertencias and avisos, by zone | Web, media, ECU 911 | Zonal advisories, nowcasting PDFs | Short lead for isolated cells; dissemination |
| **Paraguay** | DMH-DINAC + SEN | Numbered warnings; special bulletins with colour zones | SAT-SEN app/SMS/devices, web, X, WhatsApp | Official authority + opt-in delivery; Guaraní/Spanish voice devices | No sub-hourly polygon, no public CAP, no cell broadcast, radar outage |
| **Peru** | SENAMHI + INDECI | 4 levels (blanco/amarillo/naranja/rojo), up to 96 h | SISMATE cell broadcast, apps, media | Explicit 4-level semantics and GIS shapefiles per warning | Mostly synoptic; convective nowcast limited outside Lima |
| **Uruguay** | INUMET + SINAE | Advertencias; SINAE green/yellow/orange/red | **SAT-Móvil** cell broadcast (decree 244/026, operational before 31 Dec 2026) | Modern mass-alert legal framework, Amber integration | Convective nowcasting capacity small |
| **Venezuela** | INAMEH | Advisories | Web, media | National coverage | Institutional and data continuity |

Cross-cutting observations:

1. **The colour scale is local, not regional.** A regional product must never translate
   "naranja" across borders without saying whose scale it is.
2. **Mass mobile delivery is being solved outside the NMHS.** Chile, Peru, Brazil and
   Uruguay show that cell broadcast is a civil-protection/telecom decision, not a
   meteorological one. Paraguay is the outlier in this set.
3. **Heat is the newest front.** Argentina's SAT-TE Calor is the regional reference; PAHO
   is pushing heat-health warning systems in the six-country agenda (2026). A storm
   nowcaster should not pretend to cover heat.
4. **Verification is the regional weak point.** None of the reviewed services publishes
   routine, event-level POD/FAR for convective nowcasting. This is where an open project
   can contribute evidence even without authority.

---

## 4. Capability matrix: official systems vs Ára Alert

Values for Ára Alert are taken from the frozen plan and the current public build; values
for official systems are the documented public surface as of the review date.

| Dimension | Official systems (regional median) | Ára Alert (Phase 0) | Verdict |
|---|---|---|---|
| Legal mandate | Yes | None | **Official systems win** |
| Hazard coverage | Multi-hazard, national | Wind + torrential rain, hail proxy, flash flood; national 10 km grid (17 departments + Asunción) | Official systems win on mandate; Ára Alert covers the same territory experimentally |
| Horizon | 6–48 h, plus 1–6 h nowcast where radar exists | 0–18 h environment; 0–60 min nowcast | Complement |
| Spatial unit | Department / province / zone | 10 km grid and object polygon | **Ára Alert finer** |
| Update cadence | Hours | 10 min satellite/surface (design) | **Ára Alert faster** |
| Probability | Deterministic text | P50/P90 + calibrated probability (design) | **Ára Alert adds** |
| Evidence trail | Narrative | BT, GLM, pressure, wind, NWP per alert | **Ára Alert adds** |
| CAP output | Partial across the region | CAP 1.2, RSS, JSON | Comparable |
| Mass delivery | Cell broadcast / SMS / app, varies | PWA, email, Telegram (planned push) | Official systems win |
| Verification | Rarely public | Pre-registered POD/FAR/CSI/Brier | **Ára Alert adds** |
| Openness | Closed data products | AGPL code, CC BY case, open feeds | **Ára Alert adds** |
| Cost | Public budget | ~USD 0–5/month infra | Not comparable |
| 24/7 operations | Institutional | Best effort | Official systems win |
| Rural coverage | National | Organised systems, urban network | Official systems win |

Reading the matrix: Ára Alert wins on **resolution, cadence, probability, traceability,
verification and openness**; it loses on **authority, scope, delivery, staffing and
rural coverage**. Any honest product claim must be built from the first column and must
concede the second.

---

## 5. What Ára Alert can and cannot claim

### Can claim (if the shadow season holds)

- A 20–60 min polygon for organised systems (squall lines, MCS, wake lows) with explicit
  triggers and confidence.
- A defensible "no alert" statement when the environment is favourable but no storm is
  organising — something deterministic text cannot express.
- Public POD/FAR/lead-time at a fixed FAR, with the archive and hashes to reproduce it.
- A CAP/RSS/JSON layer that a civil-defence API or a community radio bot can consume
  without a contract.
- Spanish/Guaraní messaging with accessibility and low-bandwidth constraints.

### Cannot claim

- Official status, or parity with DMH's national mandate.
- 60 min lead for isolated cells (physics: 20–30 min).
- Exact gust magnitude (range + probability, not "120 km/h").
- 24/7 life-safety coverage without staff and an institutional host.
- Heat, flood forecasting, drought or multi-hazard coverage in Phase 0.
- Rural coverage where the surface network is absent.

---

## 6. What to copy from each system

| Source | Adopt | Why |
|---|---|---|
| Argentina SMN | Publish the methodology and the mortality/impact evidence behind thresholds; daily fixed issuance time | Builds trust and comparability |
| Brazil CEMADEN/INMET | Separate meteorological hazard from impact alert; document the chain | Avoids conflating "storm" with "emergency" |
| Chile DMC/SENAPRED | Clean two-layer model: hazard (DMC) vs civil-protection level (SENAPRED) | **Implemented:** `hazard_severity` vs `civil_protection_level` (`docs/HAZARD_ACTION_LAYERS.md`) |
| Peru SENAMHI | Four-level semantics with explicit "blanco" (no hazard) | The "no alert" state must be a first-class product |
| Uruguay SAT-Móvil | Advocate cell broadcast as the mass channel; do not build a parallel SMS blaster | Policy, not engineering |
| Paraguay SAT-SEN | Guaraní/Spanish voice and community devices | Inclusion beyond smartphones |
| WMO SWIC / CAP | Keep CAP 1.2 as the interchange contract; register the feed | Interoperability and discovery |

---

## 7. Positioning statement

> Ára Alert is a civic, open, sub-hourly nowcasting layer for severe wind and torrential
> rain in Paraguay (validation focused on Asunción and Central). It complements — and never replaces — the official
> warnings of the DMH-DINAC and the emergency coordination of the SEN. Its value is
> measured in minutes of lead time at a fixed false-alarm ratio, in polygons rather than
> departments, and in a public verification record that the region currently lacks.

That is the only claim the evidence supports. If the shadow season does not show a
measurable gain in lead time at a fixed FAR, the project should not launch (decision
rule in [`CAPABILITY_COMPARISON.md`](CAPABILITY_COMPARISON.md) §5).

---

## 8. Sources and access dates

All sources were read on 2026-12-12. They are public institutional pages or the
project's own frozen case file; no private data was used.

| # | Source | Used for |
|---|---|---|
| 1 | DMH — <https://meteorologia.gov.py/avisos/> | Warning structure, numbering, coverage fields |
| 2 | DMH home — <https://meteorologia.gov.py/> | Products (WRF, radar, heat/cold, river levels) |
| 3 | SEN SAT-SEN — <https://satsen.com.py/> | App, SMS, SAT/SATITO devices, languages |
| 4 | SEN — <https://sen.gov.py/> | Institutional role, situation reports |
| 5 | MSPBS/DGVS — <https://dgvs.mspbs.gov.py/> | Health early warning and heat communication |
| 6 | SMN Argentina — <https://www.smn.gob.ar/alertas> and SAT-TE Calor | Levels, heat system, 57 localities |
| 7 | SMN technical note 2021-111 | SAT-TE Calor methodology |
| 8 | INMET — <https://alertas2.inmet.gov.br/> | Brazilian alert levels |
| 9 | CEMADEN — <https://www.cemaden.gov.br/> | Hydro-geological alerts |
| 10 | DMC — <https://www.meteochile.gob.cl/>; SENAPRED — <https://senapred.cl/> | Alertamientos and civil-protection levels |
| 11 | INAMHI — <https://www.inamhi.gob.ec/> and `/alertas` | Ecuador advisories |
| 12 | IDEAM — <https://www.ideam.gov.co/> | Colombian bulletins and alert levels |
| 13 | SENAMHI Peru — <https://www.senamhi.gob.pe/?p=avisos> | Four-level scheme, 96 h horizon, shapefiles |
| 14 | INUMET — <https://www.inumet.gub.uy/>; SINAE | Uruguayan warnings and alert levels |
| 15 | Uruguay decree 244/026 (SAT-Móvil) | Cell broadcast framework and timeline |
| 16 | WMO Register of Alerting Authorities — <https://alertingauthority.wmo.int/> | Mandate and authority mapping |
| 17 | WMO SWIC — <https://severeweather.wmo.int/> | CAP warnings and GMAS framework |
| 18 | PAHO heat-health workshop (Nov 2026) | Regional heat agenda |
| 19 | Project case file — `auditoria/fase0_linea_base/2026-12-08/` | Radar outage, station outage, event mechanism |

### Revision log

| Date | Change |
|---|---|
| 2026-12-12 | First version: Paraguay deep dive, LatAm table, capability matrix, positioning |
