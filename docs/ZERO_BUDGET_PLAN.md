# Zero-budget plan — 60-minute target without radar

**Decisions applied (2026-12-09):** independent researcher, no funding, no fiscal sponsor,
national scope, public service, no radar, no CAP archive, 60-minute target for school
closure / vehicle movement / crew preparation.

This document replaces the funded pilot assumptions in `COST_MODEL.md` for the current
phase. It is a design, not an implementation.

## 1. The honest feasibility statement

A 60-minute warning is **feasible for organised systems** (MCS, squall lines, SALLJ
nocturnal events) using free satellite + NWP + upstream radar + surface observations.
It is **not feasible for isolated summer cells**, whose predictable lifetime is
20–40 minutes. A wake low without a dense surface pressure network will often be detected
late.

Therefore the target is stratified, not universal:

| Regime | Target lead | Why |
|---|---|---|
| Organised MCS / squall line / SALLJ | **60 min** | large, long-lived, visible in satellite and upstream radar |
| Wake low (rear-stratiform wind) | **30–45 min** | needs pressure network; sparse network = late |
| Isolated cell | **20–30 min** | physical limit of predictability |
| Synoptic front | 6–18 h | NWP handles it |

If the project promises 60 min for every storm, it will fail verification. If it promises
60 min for organised systems and 20–30 min for isolated cells, it can be honest and useful.

## 2. Metric, adjusted to 60 minutes

Primary metric:

> **Lead time at FAR ≤ 0.30 and POD ≥ 0.60 for W1 (gust ≥ 90 km/h), stratified by regime.**
> Report the full lead-time curve; the 60-min point is the design goal, not a guarantee.

Why POD ≥ 0.60 and not 0.70: without radar, 0.70 at 60 min is optimistic. The system
should aim for 0.70 but be judged at 0.60. If it cannot reach 0.60, the 60-min target is
not met and the product should say so publicly.

Secondary: FSS 40 km, Brier, cost-loss value for school closure (action time ≈ 60 min).

## 3. How to replace the radar

Three legs, all free or nearly free:

### Leg 1 — Upstream radar as a sentinel
SINARAME radars see the source regions before the storm reaches Asunción:

| Radar | Coverage | Use |
|---|---|---|
| Resistencia (RMA4) | Chaco/Formosa, ~240 km | systems arriving from the west |
| Las Lomitas (RMA3) | Formosa, ~240 km | northwest approach |
| Mercedes (RMA8) | Corrientes, ~240 km | southwest approach |
| Bernardo de Irigoyen (RMA5) | Misiones, ~240 km | southeast approach |

They do **not** cover Asunción, but they show the MCS structure 1–4 h upstream. Record
the public images every 5–10 min. Access is token-gated; a research agreement with SMN
is the clean path. Without it, use the public web images and accept the gaps.

### Leg 2 — Satellite nowcast
GOES-19 ABI 10.3 µm every 10 min + GLM. Track objects, cloud-top cooling, cold-shield
growth, overshooting tops, storm motion. This is the local backbone. It cannot see the
low-level RIJ, but it sees the storm top and the anvil.

### Leg 3 — Surface confirmation
DMH EMAs + OMBG + METAR + **personal weather stations (PWS)** + **smartphone barometers**
(opt-in). Pressure tendency, wind veer, rain. Calibrate PWS against SGAS/OMBG.

The zero-cost surface network is the key innovation: instead of buying 10 barometers,
recruit existing PWS owners (Ecowitt, Davis, Weather Underground) to push data to a free
endpoint. Ecowitt supports a custom server; Davis WeatherLink can export. A PWS with
1-min pressure costs the project nothing.

## 4. Conflicts resolved

| Conflict | Resolution |
|---|---|
| ML nowcasting needs radar archive | v0 is rule-based + optical flow on GOES/GLM; ML only after 1–2 seasons of satellite archive. DGMR/NowcastNet deferred. |
| ProbSevere needs radar | Build a satellite-only analogue: GOES BT/cooling + GLM + NWP + surface. Recalibrate; do not claim ProbSevere skill. |
| Warn-on-forecast needs CAM ensemble | Use GEFS/IFS + WRF-SMN downscaling as environment probability; do not claim storm-scale WoF. |
| Polar satellites are not nowcasting | Use NOAA-20/21, Metop-C, GPM for environment, QPE and validation only. |
| No CAP baseline | Reconstruct from press + METAR + EMAs; start recording CAP now; compare prospectively in shadow mode. |
| No money for hardware | Use existing EMAs, OMBG, METAR, PWS and smartphones; no new sensors in phase 0. |
| No sponsor / no legal cover | Experimental dashboard + email/Telegram; no SMS; no official instructions; disclaimers. |
| No 24/7 staff | Best-effort service; fail silent; status page; no life-safety claim. |

## 5. Zero-cost stack

| Layer | Choice | Cost |
|---|---|---|
| Compute | Existing Contabo VPS (`systemd`, binary compiled via GitHub Actions / Nix) | USD 0 marginal |
| Storage | Cloudflare R2 free tier (10 GB, 1M Class A, 10M Class B, USD 0 egress) + Parquet | USD 0 |
| Database | SQLite (WAL mode) + in-memory `rstar` R-Tree (quantised zones, no raw GPS) | USD 0 |
| Ingest & Engine | Rust (`tokio`, `axum`, `ndarray`, `rayon`) + `libnetcdf` FFI + AWS SNS webhook + fallback timer | USD 0 |
| Model | Rule engine v0 (`clima-core`); ONNX Runtime on CPU later if validated | USD 0 |
| Web & Client | SvelteKit (Svelte 5) + MapLibre + `clima-wasm` (Zstd/CAP) on Cloudflare Pages | USD 0 |
| Alerts | Resend free tier (email), Telegram bot, PWA push (Web Push VAPID) | USD 0 |
| Monitoring | Uptime Kuma + Sentry free | USD 0 |
| CI | GitHub Actions | USD 0 |

Caveat: free tiers have no SLA. The service is best-effort, not 24/7 life-safety.

## 6. Shadow season (applied)

- **2026-27 convective season (Oct–Mar).** Run the full pipeline, send **no public alerts**.
- Log every decision: triggers, sources, latency, polygon, level, outcome.
- Weekly review; final report with POD/FAR/lead-time curve, stratified by regime.
- Publish the report even if the result is negative.
- Only after a satisfactory report can a public read-only phase start.

No sponsor means no official alerts; the shadow season is the only defensible way to
generate evidence.

## 7. 90-day plan (no cost)

| Weeks | Work | Output |
|---|---|---|
| 1–2 | Recorder for GOES/GLM/METAR/OMBG; inventory PWS in Asunción | data flowing |
| 3–4 | Event catalogue 2018–2026 from press + METAR; baseline reconstruction | verification set |
| 5–8 | Rule engine v0: satellite objects + NWP environment + surface | hindcast |
| 9–12 | Hindcast verification; lead-time curve; go/no-go | report |

No web app, no SMS, no model training until the hindcast shows value.

## 8. What will still fail

- 60 min for isolated cells: physically impossible.
- Wake low with a sparse surface network: likely late.
- National coverage without radar: organised systems only; large gaps.
- 24/7 operations: not resourced.
- Legal authority: none.

## 9. New questions

1. Can you get **SINARAME images** (research agreement or public scrape)?
2. Are there **PWS** in Asunción (Ecowitt, Davis, Weather Underground)? Can you contact
   the owners?
3. Do you have an **Oracle Cloud / Google Cloud** account for the free VM?
4. Can you keep a VM running 24/7 (home, university, lab)?
5. Do you accept the **stratified target** (60 / 30–45 / 20–30 min)?
6. Do you have any **university affiliation** (even informal) for data requests?
7. Do you want to start the **recorder** now (zero cost)?
8. Who validates the model if there is no radar? (METAR/EMA/PWS)
9. Will you publish the **shadow report**?
10. Is school closure the only action, or also vehicles and crews?
