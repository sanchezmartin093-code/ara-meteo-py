# Ára Alert — `ara-meteo-py`

[![M8ven Score](https://m8ven.ai/badge/mcp/sanchezmartin093-code/ara-meteo-py)](https://m8ven.ai/mcp/sanchezmartin093-code/ara-meteo-py?s=readme)

**Open-source severe-weather nowcasting, surface assimilation, and public alerting prototype for Paraguay.**  
Live site: **[www.ara-alert.com](https://www.ara-alert.com)** · Author: **Martín Sánchez** ([AUTHORS.md](AUTHORS.md)) · License: **AGPL-3.0-or-later** ([LICENSE](LICENSE))

> **Important Public-Service Disclaimer:**
> Ára Alert is an experimental, civic, open-source nowcasting platform currently operating in **shadow verification mode**.
> It is **NOT** an official warning service. The **Dirección de Meteorología e Hidrología (DMH / DINAC)** is the sole competent meteorological authority in Paraguay.

---

## Why Ára Alert Exists

On 8 December 2026, a severe convective event struck Asunción and the Central Department with estimated 100–120 km/h gusts. While synoptic guidance existed, mesoscale extremes were not quantified in real time, the airport station stopped reporting for 12 hours after a 40 kt (74 km/h) gust and 998 hPa QNH drop, and Paraguay's only weather radar has been out of service since May 2026.

**Ára Alert** is built to close that gap as a **transparent, reproducible public service** combining satellite, numerical weather prediction, surface stations, and citizen field verification.

---

## Current Capabilities

- **Rust Backend (`crates/clima-core`, `crates/clima-server`, `crates/clima-wasm`):**
  - Parallel hourly hazard grids via Rayon (South America macro grid + `165×165` high-resolution Paraguay grid).
  - Live **NOAA GFS 0.25°** physical ingestion + **GEFS 31-member** ensemble fractions + **surface station assimilation** (`+0h`/`+1h`) + **wake-low** pressure tendency detector.
  - Live **GOES-19 ABI C13** infrared imagery and **GLM** lightning density layer.
- **Progressive Web App (`web/`):**
  - Built with **Svelte 5 + Vite + MapLibre GL**, 2× bilinear interpolated hazard layers, 4-cut severity legend, unified logo-menu drawer (national/department timeline summary, alerts, bulletin, and site info), right-side collapsible layer rail, and bilingual **Spanish / Guaraní** CAP alert previews.
  - Optional **street-level Mburicaó pilot layer** (3 147 segments, population, CN, HAND/TWI, SEN points and critical facilities) under the raudal view; the segment colour comes from a 1D street kernel forced by IDW-interpolated DMH rain, API5-adjusted CN and the 10-minute nowcast, and moderated citizen reports are overlaid when the API is available. It is diagnostic and not consumed by the national hazard engine. See [`docs/RAUDAL_PILOT_LAYERS.md`](docs/RAUDAL_PILOT_LAYERS.md).
- **Two-Layer, Impact-Based Alerts:**
  - The meteorological hazard (`hazard_severity`) and the civil-protection action level (`civil_protection_level`) are separate products, mirroring the DMC/SENAPRED split; see [`docs/HAZARD_ACTION_LAYERS.md`](docs/HAZARD_ACTION_LAYERS.md).
  - Every alert carries an **impact assessment** (`impact.level`, `impact.expected`, indicators) anchored on ANDE outages, tree fall, roof damage and flash-flood crossings; the Phase 0 matrix is explicitly **uncalibrated** ([`docs/IBF.md`](docs/IBF.md)).
  - CAP exports the hazard as `<severity>` and the action/impact layers as `ARA:*` `<parameter>` elements, so aggregators can consume both without conflating them.
- **Open Public Feeds (Interoperable Standards):**
  - `GET /api/alerts.json` — Machine-readable alert envelope following [`schemas/alert.schema.json`](schemas/alert.schema.json) (optional `?dept=CEN`). While `shadow_mode = true`, public alert items are withheld (`public_feeds_withheld: true`) until the G2/G3 public-alert gate is passed.
  - `GET /api/alerts.cap.xml` — **OASIS CAP 1.2** Common Alerting Protocol XML feed for civil defense, radio stations, and emergency services.
  - `GET /api/alerts.rss` — **RSS 2.0** feed for community media, Telegram/WhatsApp bots, and feed readers.
  - `GET /api/nowcast/{inputs,deterministic,ensemble,sectoral,live-verification,verification,shadow-status}` — **read-only** diagnostic artifacts with explicit QC/status; 404 `pending` when absent.
  - **Compact map loading:** `GET /api/mvp_hourly.meta.json` (small metadata + per-lead summaries), `GET /api/mvp_hourly/frame/:hour?domain=focus_py|macro_sa` (compact binary `ARAF` v1 frame), and `GET /api/mvp_hourly/point.json?lon=&lat=` (point meteogram series). The legacy `GET /api/mvp_hourly.json` remains for compatibility and on-demand detail modals.
- **Structured Citizen Field Reports (ESWD-style):**
  - `POST /api/reports` & `GET /api/reports` (supports `?dept=CEN&format=csv|geojson|json`) for hail, *raudal* (flash flood), damaging wind, fallen trees, and ANDE power outages without storing personal identifiers or exact home GPS coordinates.
  - Abuse protection is built in: per-IP + global rate limits, a 15-minute duplicate window, a honeypot field, and an authenticated moderation workflow (`pending → accepted|rejected`) via `POST /api/reports/:id/moderate`.
- **Agent Discovery (B2A / A2A):**
  - `GET /openapi.json` — OpenAPI 3.1 contract with stable `operationId`s.
  - `GET /.well-known/agent-card.json` — A2A agent card (skills, limits, licence, disclaimer).
  - `GET /.well-known/api-catalog` — RFC 9727 API catalog.
  - `POST /mcp` — stateless MCP server (JSON-RPC 2.0 over Streamable HTTP) with read-only tools.
  - `GET /llms.txt` & `/llms-full.txt` — GEO indexes for LLM answer engines; see [`docs/SEO_GEO.md`](docs/SEO_GEO.md).

### Use from an agent

```json
{ "mcpServers": { "ara-alert": { "type": "http", "url": "https://www.ara-alert.com/mcp" } } }
```

The server is published in the official MCP Registry as `com.ara-alert/ara-alert`.
Discovery documents: [`/agentes/`](https://www.ara-alert.com/agentes/),
[`/openapi.json`](https://www.ara-alert.com/openapi.json),
[`/.well-known/agent-card.json`](https://www.ara-alert.com/.well-known/agent-card.json),
[`/llms.txt`](https://www.ara-alert.com/llms.txt).

---

## System Architecture

```mermaid
flowchart LR
  A["GOES-19 ABI/GLM + NOAA GFS 0.25 + GEFS + METAR/OMBG"] --> B["clima-server (Rust / Axum / Rayon)"]
  C["Citizen Field Reports (ESWD-style)"] --> B
  B --> D["165x165 Paraguay Hazard Grids + Wake-Low"]
  D --> E["Web PWA (Svelte 5 + MapLibre + WASM)"]
  D --> F["Open Feeds: /api/alerts.cap.xml · .rss · .json"]
  B --> G["Immutable Archive & Shadow Verification"]

  style A fill:#1e293b,stroke:#38bdf8,color:#ffffff
  style B fill:#0f172a,stroke:#22c55e,color:#ffffff
  style C fill:#1e293b,stroke:#f59e0b,color:#ffffff
  style D fill:#1e293b,stroke:#38bdf8,color:#ffffff
  style E fill:#1e293b,stroke:#a855f7,color:#ffffff
  style F fill:#1e293b,stroke:#22c55e,color:#ffffff
  style G fill:#1e293b,stroke:#94a3b8,color:#ffffff
```

---

## Quick Start

### 1. Run the Rust Server (`clima-server`)
```bash
cargo test --workspace
cargo run -p clima-server
# Serves API + built PWA on http://localhost:8766
```

### 2. Run / Build the Frontend (`web/`)
```bash
cd web
npm ci
npm run dev     # development server on port 5173 (proxies /api to :8766)
npm run build   # production bundle into web/dist
```

### 3. Production Push, Telegram & Community Stations
```bash
cp .env.example .env
# Generate VAPID keys for encrypted Web Push (RFC 8291/8292) with zero npm deps:
node scripts/push_worker.mjs --keygen
```
- **Community Barometers / PWS:** `POST /api/stations/contribute` accepts validated surface pressure, gust, and rain readings (`850–1050 hPa`, Paraguay bounds).
- **Live Shadow Verification:** `GET /api/verification` reports live `hits`, `misses`, `false_alarms` and `sample_size`; below 30 comparisons it is explicitly descriptive-only and POD/FAR/CSI stay `null`.

### 4. Reproducible Case Audit & Verification
```bash
make check-env      # R, Python and package checks
make analyze        # rebuild case tables, metrics and figures
make nwp            # fetch NOAA GFS physical fields
make gefs           # fetch NOAA GEFS ensemble probabilities
make catalog        # versioned 10 km verification cells + subbasin anchors
make baseline       # freeze the descriptive hindcast baseline
make nowcast-inputs # multisensor QC, sensor mask and derived inputs
make deterministic-nowcast # advect C13/GLM fields (fail-closed)
make nowcast-ablation # small-sample C13 advection ablation
make short-range-ensemble # uncalibrated 0-60 min motion ensemble
make ensemble-verify # CRPS, Brier/reliability and rank histogram
make sector-layers  # OSM power/road/outdoor exposure proxies (network)
make sectoral       # conservative sectoral impact matrix
make raudal-pilot   # import the Mburicaó street-level diagnostic layers
make raudal-pilot-test # validate the ported GeoJSON layers
make raudal-calibration # event→segment table + readiness gate
make raudal-kernel-test # unit tests for the 1D street kernel
make audit          # tests + hash verification
```

### 5. Split the API from the ingest worker (recommended in production)
```bash
# Public server: no Rscript spawned, reads validated artifacts only.
ARA_INGEST_SCRIPTS=0 ./target/release/clima-server

# Worker: cron every 10 min, or `--loop` for a long-lived process.
clima-ingest --once
```
See [`docs/INGEST_WORKER.md`](docs/INGEST_WORKER.md). All outbound HTTP now uses
one pooled `reqwest` client; no endpoint shells out to `curl`.

### 6. API contract tests
```bash
node --test web/tests/contract.test.mjs                       # Cloudflare fallback
BASE_URL=http://127.0.0.1:8766 node --test web/tests/contract.test.mjs  # live Rust API
```
The same assertions run against the Pages Function demo and `clima-server`, so a
field added to one side cannot silently disappear from the other. CI runs both
in the `api-contract` job.

---

## Documentation

| Document | What it answers |
|---|---|
| [`docs/REGIONAL_LANDSCAPE.md`](docs/REGIONAL_LANDSCAPE.md) | How Ára Alert compares with Paraguay (DMH, SEN, MSPBS) and the official alert systems of Latin America, and what it can legitimately add |
| [`docs/CAPABILITY_COMPARISON.md`](docs/CAPABILITY_COMPARISON.md) | Dimension-by-dimension comparison with the current DMH service, including the 8 December 2026 walkthrough |
| [`docs/ARCHITECTURE_V1.md`](docs/ARCHITECTURE_V1.md) | Historical design note (2026-12-09); current status lives in `CAPABILITY_MATURITY.md` |
| [`docs/CAPABILITY_MATURITY.md`](docs/CAPABILITY_MATURITY.md) | Single maturity matrix: implemented / unit-tested / shadow-verified / planned |
| [`docs/HAZARD_ACTION_LAYERS.md`](docs/HAZARD_ACTION_LAYERS.md) | Two-layer model: meteorological hazard vs. civil-protection action level |
| [`docs/IBF.md`](docs/IBF.md) | Impact-based matrix (wind, rain, raudal → ANDE, trees, roofs) and calibration plan |
| [`docs/HINDCAST.md`](docs/HINDCAST.md) | Zero-budget multi-season hindcast: event catalog, free archives and verification |
| [`docs/PWS_NETWORK.md`](docs/PWS_NETWORK.md) | Zero-budget PWS/barometer network: registry, siting, QC and calibration |
| [`docs/RAUDAL.md`](docs/RAUDAL.md) | Raudal chain: GEFS rain, GFS soil moisture, static urban weight, verification tiers and limits |
| [`docs/WRF_SMN.md`](docs/WRF_SMN.md) | WRF-SMN 4 km source probe, data volume and integration plan |
| [`docs/PRODUCT_PLAN.md`](docs/PRODUCT_PLAN.md) | Users, scope, latency budget, channels, KPIs and roadmap |
| [`docs/SAP.md`](docs/SAP.md) | Statistical analysis plan v0.1 draft (pre-freeze) and verification gates |
| [`docs/VERIFICATION_PROTOCOL.md`](docs/VERIFICATION_PROTOCOL.md) | POD/FAR/CSI/Brier definitions and shadow-season protocol |
| [`docs/EXTERNAL_ROADMAP_AUDIT_2026-12-12.md`](docs/EXTERNAL_ROADMAP_AUDIT_2026-12-12.md) | Claim-by-claim check of an external radar-free nowcasting roadmap, and what was applied |
| [`docs/NOWCAST_EVOLUTION_PLAN_2026-12-13.md`](docs/NOWCAST_EVOLUTION_PLAN_2026-12-13.md) | Verified evolution roadmap: physics-informed nowcast, probabilistic engine and sectoral impact, with corrections, phases and gates |
| [`docs/NOWCAST_INPUTS.md`](docs/NOWCAST_INPUTS.md) | Multisensor QC, freshness thresholds, explicit sensor mask and derived steering/cooling/lightning/pressure inputs |
| [`docs/DETERMINISTIC_NOWCAST.md`](docs/DETERMINISTIC_NOWCAST.md) | Deterministic C13/GLM advection, motion selection and physical gates; fail-closed prototype |
| [`docs/NOWCAST_ABLATION.md`](docs/NOWCAST_ABLATION.md) | Small-sample C13 advection ablation: persistence vs fixed NE vs optical, with FSS/MAE and explicit caveats |
| [`docs/SHORT_RANGE_ENSEMBLE.md`](docs/SHORT_RANGE_ENSEMBLE.md) | Uncalibrated 10-member motion-perturbation ensemble with p10/p50/p90 and cold-cloud exceedance |
| [`docs/ENSEMBLE_VERIFICATION.md`](docs/ENSEMBLE_VERIFICATION.md) | Five-case CRPS/Brier/rank diagnostics; underdispersion and provisional k=3 train/test correction |
| [`docs/SECTORAL_IMPACTS.md`](docs/SECTORAL_IMPACTS.md) | Conservative sectoral matrix (raudales, power, mobility, outdoor) with static OSM exposure proxies |
| [`docs/CAP_CERTAINTY.md`](docs/CAP_CERTAINTY.md) | Optional probability-based CAP `<certainty>` mapping; confidence default |
| [`docs/VERIFICATION_CATALOG.md`](docs/VERIFICATION_CATALOG.md) | Versioned 10 km verification cells, stable identifiers and six provisional subbasin anchors |
| [`docs/BASELINE_REPORT.md`](docs/BASELINE_REPORT.md) | Frozen hindcast baseline, explicitly descriptive and not a skill claim |
| [`docs/SHADOW_SEASON.md`](docs/SHADOW_SEASON.md) | 10-min compact archive, coverage audit and end-of-season gate |
| [`docs/INDEPENDENT_TRUTH.md`](docs/INDEPENDENT_TRUTH.md) | IMERG Final, SINARAME recorder, DMH EMA and automated ASOS station truth |
| [`docs/LIVE_STATION_VERIFICATION.md`](docs/LIVE_STATION_VERIFICATION.md) | First live cycle verified against ASOS gust truth; negative-control day, no skill claim |
| [`docs/PUBLIC_ALERT_GATE.md`](docs/PUBLIC_ALERT_GATE.md) | Readiness checklist and fail-closed public-alert guard |
| [`docs/DATA_REQUEST_DMH.md`](docs/DATA_REQUEST_DMH.md) | Formal Ley 5282 request for EMAs/CAP/radar history |
| [`docs/SOLICITUD_DATOS_RAUDAL_2026-12-19.md`](docs/SOLICITUD_DATOS_RAUDAL_2026-12-19.md) | Ready-to-send Spanish Ley 5282 request to DMH, SEN and Gran Asunción municipalities for 10-min rain, radar archive and raudal impact logs |
| [`docs/RAUDAL_CALIBRATION.md`](docs/RAUDAL_CALIBRATION.md) | Raudal calibration gates, public DMH daily precipitation context and gated logistic/isotonic harness |
| [`docs/SLO.md`](docs/SLO.md) | Best-effort service objectives and measurement |
| [`docs/PRIVACY_DATA_FLOW.md`](docs/PRIVACY_DATA_FLOW.md) | Data inventory, retention and privacy risks |
| [`docs/RUNBOOK.md`](docs/RUNBOOK.md) | Operations, kill switch and degraded modes |
| [`docs/GOVERNANCE_LEGAL_ETHICS.md`](docs/GOVERNANCE_LEGAL_ETHICS.md) | Authority, liability, privacy and ethics |
| [`docs/DATA_SOURCES_LICENSES.md`](docs/DATA_SOURCES_LICENSES.md) | Every upstream dataset and its licence |
| [`docs/SEO_GEO.md`](docs/SEO_GEO.md) | Public web/agent surface and its automated gates |

The public, Spanish-language version of the regional comparison is served at
**[www.ara-alert.com/comparativa/](https://www.ara-alert.com/comparativa/)**.

## Repository Map

| Path | Content |
|---|---|
| `crates/clima-core` | Pure-Rust meteorological domain types, GOES projection, wake-low detector, CAP rules |
| `crates/clima-server` | Axum API server, GFS/GOES/METAR ingest, surface assimilation, CAP/RSS/JSON feeds, reports |
| `crates/clima-wasm` | WebAssembly bindings for client-side computation |
| `web/` | Svelte 5 + MapLibre GL PWA (`www.ara-alert.com`) |
| `schemas/alert.schema.json` | JSON Schema for CAP-inspired alert payloads |
| `auditoria/fase0_linea_base/2026-12-08/` | Frozen case file: METAR/SPECI, OMBG, GOES-19 ABI/GLM, impact record |
| `docs/` | Scientific analysis plan (`SAP.md`), verification protocol, cost model, legal/ethics governance |
| `docs/SEO_GEO.md` | Canonical host, static content, `llms.txt`, structured data and deployment checks |
| `docs/DEPLOY_VPS.md` | GHCR image, container contract and `make deploy-vps` for the Rust API |
| `scripts/` | Data freeze, parsing, analysis, and manifest scripts |

---

## Contributing, Authorship & License

Contributions are welcome! See **[CONTRIBUTING.md](CONTRIBUTING.md)**, **[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)**, and **[SECURITY.md](SECURITY.md)**.

- **License:** Code is licensed under **GNU Affero General Public License v3.0 (`AGPL-3.0-or-later`)** — see [LICENSE](LICENSE) and [NOTICE](NOTICE). Any modified version or hosted network service must remain open source and preserve original attribution.
- **Data:** Upstream meteorological datasets retain their original licences (see [docs/DATA_SOURCES_LICENSES.md](docs/DATA_SOURCES_LICENSES.md)). Case archive is `CC BY 4.0`.
- **Citation:** Use GitHub's *"Cite this repository"* button or see [CITATION.cff](CITATION.cff).
