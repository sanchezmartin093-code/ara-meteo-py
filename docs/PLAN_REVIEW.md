# Plan review — is the Ára Alert plan feasible?

**Verdict:** the product is feasible, but the original plan overpromises. It cannot
deliver "15–35 min" with the stated sources, it cannot train a model on one event, and it
cannot legally operate as a parallel warning service. With a re-scoped phase 0–1, it is
technically and institutionally viable.

## 1. Findings

| # | Finding | Severity | Evidence | Fix |
|---|---|---|---|---|
| 1 | **No archive, no model.** There is no historical series of EMAs, radar or CAP. The model cannot be trained or validated on the 8-D case alone. | **blocker** | `CASE_FREEZE_2026-12-08.md` gaps 1–3 | Start recording now; 2 seasons before ML |
| 2 | **Radar is not available.** Paraguay's only radar is out of service since May 2026; SINARAME frames are token-gated with no archive. Without radar, the wake-low RIJ cannot be seen. | **blocker** | HOY 2026-10-12/15; SMN 401/403 | Agreement with SMN/DMH; own archive; barometer network |
| 3 | **GOES gives 10 min, not 1 min.** Mesoscale sectors are NWS-tasked and do not cover Paraguay; DSI/TPW are clear-sky 10 km. | high | GOES-R docs | Restate lead time; use IR + GLM; add pressure network |
| 4 | **WRF-SMN cannot produce dBZ or 700 hPa winds.** The open dataset is surface-only (T2m, RH2m, wind10m, precip). | high | AWS registry | Use ICON/IFS + own WRF, or drop the dBZ claim |
| 5 | **Blitzortung is prohibited for warning systems.** Its terms explicitly forbid use in storm warning. | **blocker** | blitzortung.org terms | Remove; use GLM + DMH network + commercial if needed |
| 6 | **"Aviso 1396/2026" and "37 km/h" are wrong.** The peak METAR gust was 40 kt (74 km/h); the station then went NIL for 12 h. | high | `metricas_clave.json` | Correct the narrative; cite the SPECI |
| 7 | **The mechanism was mis-specified.** The evidence points to a wake low, not a microburst. DCAPE/lightning-jump logic would mis-fire. | high | `MECHANISM_2026-12-08.md` | Rebuild the wind branch around pressure |
| 8 | **The performance table is unsourced.** POD/FAR/error values have no simulation behind them and exceed the literature. | high | — | Delete; replace with the verification protocol |
| 9 | **No legal authority.** DMH/DINAC is the official service; a private "red alert" creates liability and confusion. | **blocker** | DMH mandate | MOU, disclaimer, CAP integration, "informational" until validated |
| 10 | **SMS is expensive and regulated.** Costs and sender-ID rules vary by carrier; delivery is not guaranteed. | medium | provider docs | Opt-in, critical-only, fallback channels |
| 11 | **24/7 operations are not resourced.** A research group cannot staff an alert desk. | high | — | Institutional host + on-call + kill switch |
| 12 | **Privacy law.** Phone numbers are personal data; Ley 7593/2025 enters into force in Nov 2027. | medium | BACN / MITIC | Design for compliance now: consent, minimisation, retention, security |

## 2. What survives from the original plan

- The **funnel idea** (environment → mesoscale → nowcast → impact) is sound.
- The **multi-source, open-data** approach is right.
- The **wake-low/SALLJ emphasis** is correct for organised nocturnal events.
- The **distinction between organised systems and isolated cells** is honest.
- The **JSON/structured output** is right, but it should be **CAP-compatible**, not a
  parallel format.

## 3. What must change

1. **Rename the promise.** From "15–35 min" to "0–18 h, with a 10–30 min nowcast whose
   floor depends on the pressure network". Publish the latency budget.
2. **Replace the microburst engine** with a wake-low detector (pressure) plus a
   downburst branch (radar/GLM) that is only active when radar exists.
3. **Drop the performance table.** Replace it with the pre-registered verification.
4. **Add the missing layer:** 10–20 barometers in Central. This is the single highest
   value intervention and it is cheap.
5. **Add the missing sources:** SINARAME mosaic, DMH CAP, DMH WRF, radiosonde, OMBG.
6. **Remove Blitzortung** and Open-Meteo free tier from the operational path.
7. **Make it institutional:** co-design with DMH, host at a university, publish under
   a clear "decision support" label.

## 4. Go / no-go gates

| Gate | Criterion | If failed |
|---|---|---|
| G0 | Case frozen, SAP signed, archive recorder running | stop |
| G1 | 5 barometers + radar archive for 3 months, no gaps > 10% | redesign |
| G2 | Shadow season: POD ≥ 0.6, FAR ≤ 0.4 for W1 at 0–60 min, 95% CI reported | do not launch |
| G3 | DMH MOU + legal review + privacy impact assessment | do not launch |
| G4 | Delivery success > 98%, kill switch tested, on-call staffed | delay SMS |

## 5. Revised timeline

| Months | Work | Output |
|---|---|---|
| 0–3 | archive recorder, barometer pilot, data agreements, SAP freeze | phase 0 report |
| 3–6 | model v0 (rules), internal dashboard, hindcast 2018–2026 | shadow build |
| 6–12 | shadow season, verification report, web read-only | G2 evidence |
| 12–18 | public web + email, DMH MOU, privacy audit | G3 |
| 18–24 | push + SMS, expansion, annual report | G4 |

## 6. Budget (order of magnitude)

- Barometers (10 units, installed): USD 3,000–8,000.
- Server/cloud: USD 1,000/year.
- SMS (critical only): USD 1,000–3,000/season.
- Legal/privacy review: USD 2,000–5,000.
- People: the dominant cost; 0.5–1 FTE plus on-call.

## 7. Open questions for the user

1. Is Ára Alert intended as a **research prototype**, a **public service**, or a
   **commercial product**? The legal path changes completely.
2. Is there an institutional partner (UNA, DMH, municipality, NGO) willing to host the
   operational side?
3. Is there funding for the barometer network and SMS?
4. Is the initial scope Asunción/Central only, or the whole Oriental region?
5. Who is accountable for a false alarm or a missed event?

Until these are answered, the correct action is what this repository does: freeze the
evidence, fix the mechanism, and pre-register the verification. **Do not build the app.**
