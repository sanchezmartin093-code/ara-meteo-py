# Cost model — Ára Alert

All figures are order-of-magnitude, USD, 2026. Paraguay: ≈ G. 7,300/USD (verify).
They are for planning, not procurement.

## 1. Barometer network

The wake-low signal is 5–12 hPa, so a pressure sensor with ±0.1 hPa and 1-min sampling
is enough. The expensive part is siting, power, communications and maintenance.

| Tier | Hardware | Capex/station | 10 stations | Opex |
|---|---|---|---|---|
| A — research | Vaisala PTB210/PTB110 + datalogger + solar + LTE | USD 2,500–4,000 | USD 25k–40k | USD 50–100/station/month |
| B — prosumer | Davis Vantage Pro2 + LTE + solar | USD 1,200–1,800 | USD 12k–18k | USD 30–60/station/month |
| C — low-cost | BMP390 + ESP32 + LTE/LoRa + solar + shield | USD 150–400 | USD 1.5k–4k | USD 10–25/station/month |

**Recommendation:** Tier C pilot (5 stations) cross-calibrated against SGAS/OMBG; if the
pressure signal is clean, scale to 15–20. Tier C needs a radiation shield, a stable
mount, and monthly calibration checks.

Installation labour is the hidden cost: USD 100–300/station if not volunteer.

## 2. GNSS-PWV

| Option | Cost | Note |
|---|---|---|
| Use existing CORS (IGM/SIRGAS) | USD 0–5k/year | data access + PPP processing |
| New receiver + antenna | USD 2k–10k | siting, power, communications |
| Processing software | free (PPP) to USD 5k | depends on latency |

GNSS-PWV is the cheapest high-value addition after pressure: it gives 1–5 min
pre-convective moisture with existing infrastructure.

## 3. Commercial microwave links (CML)

| Option | Cost | Note |
|---|---|---|
| Research agreement with one operator | USD 0–10k/year | anonymised link metadata + RSL |
| Commercial licence | USD 20k–100k/year | depends on scope and operator |
| Dedicated link for validation | USD 5k–15k/link | hardware + installation |

CML needs 100–300 links for Asunción. The cost is mostly legal/relationship, not hardware.
Without an operator agreement, CML is not available.

## 4. Radar

| Option | Capex | Opex/year | Note |
|---|---|---|---|
| Repair San Lorenzo (already awarded) | ≈ USD 450k (G. 3.34 bn) | USD 30–60k | public figure, Oct 2026 |
| New C-band dual-pol | USD 1.5M–3M | 5–10% capex | 10–15 year life |
| X-band gap-filler | USD 250k–600k | USD 20–50k | shorter range, lower cost |
| Second C-band (Misiones) | ≈ USD 2.7M (G. 20 bn) | 5–10% | planned for 2028 |

An independent researcher cannot buy or maintain a radar. The strategy is to use
SINARAME (Argentina) and the repaired DMH radar, and to advocate for the second radar.

## 5. Alerts

| Channel | Cost | Note |
|---|---|---|
| Email (Resend/SES) | USD 0–20/month | free tier enough for pilot |
| PWA push | USD 0 | needs install |
| Telegram | USD 0 | good for institutions |
| SMS | USD 0.03–0.10/message | 1,000 subs × 30 msgs = USD 0.9k–3k/season |
| WhatsApp Business | per conversation | later |

With no budget, SMS is only viable with a sponsor or for a tiny critical list.

## 6. Hosting

| Item | Monthly |
|---|---|
| Domain + DNS | ~USD 1 |
| VPS (Hetzner/Fly) | USD 5–20 |
| Cloudflare Pages/R2 | USD 0 (free tier) |
| Postgres (managed/free tier) | USD 0–25 |
| Monitoring | USD 0–20 |
| **Total** | **USD 6–65** |

## 7. Scenarios

| Scenario | Capex | Opex/month | What it delivers |
|---|---|---|---|
| **A. Zero-budget dashboard** | USD 0 | USD 0–10 | national read-only map, email digest, no alerts |
| **B. Asunción pilot** | USD 1.5k–4k (5 barometers) + USD 0–2k GNSS | USD 50–150 | 30–60 min nowcast for Central, email/push |
| **C. National with radar** | USD 3M–6M | USD 15k–40k | national radar + 20 stations + CML + ops |

Scenario C is a public investment, not an independent project. Scenario B is the
realistic first step; Scenario A is what can be done this month.

## 8. Funding options (no money now)

- **CONACYT Paraguay** — research grants, equipment.
- **WMO CREWS / UNDRR / IDRC / IDB** — early warning and adaptation.
- **University lab** — hosting, students, legal cover.
- **Telecom operators** — CML data as in-kind research collaboration.
- **Cloud credits** — AWS Open Data, Google Cloud research, Microsoft AI for Good.
- **Crowdfunding / municipal sponsorship** — 5 barometers is a small ask.

## 9. What USD 0 buys

- GOES-19, IFS/AIFS, GEFS, ICON, WRF-SMN, SINARAME images, METAR, OMBG.
- A national read-only map with nowcast for organised systems.
- Email/Telegram alerts for a small list.
- A pre-registered verification and a shadow season.

It does **not** buy 24/7 operations, SMS at scale, radar, or a validated 15-min nowcast.
