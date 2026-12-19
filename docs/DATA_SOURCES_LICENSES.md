# Data sources, latency and licences

Status as of 2026-12-12. "Archive" means a public historical archive usable for
training/verification, not just a live feed.

## 1. Operational candidates

| Source | Product | Resolution | Latency | Licence | Archive | Status |
|---|---|---|---|---|---|---|
| NOAA GOES-19 (S3) | ABI L2 CMIPF C13, Enterprise RRQPE, GLM | 2 km IR (10 km L2), 10 min FD | 1–5 min | public domain | yes | **use CMIPF + GLM; RRQPE planned** |
| ECMWF Open Data | IFS 0.25° / 0.1°, AIFS 0.25° | 25 / 9 km, 3–6 h | ~7–10 h (0.1° +2 h) | CC BY 4.0 | rolling 12 runs | **use** |
| DWD Open Data | ICON global | 13 km, 6 h | 2–4 h | CC BY 4.0 | yes | **use** |
| NOAA NODD | GEFS v12 | 0.25°, 31 members, 6 h | 3–6 h | public domain | yes | **use** |
| NOAA NOMADS | GFS 0.25° PRATE, SOILW 0–10 cm, CAPE/CIN, winds | 25 km, hourly | 3–5 h | public domain | yes | **use** |
| SMN Argentina | WRF-SMN 4 km | 4 km, hourly, 72 h | 2–5 h | CC BY 2.5 AR | yes (S3) | **one lead opt-in** (`docs/WRF_SMN.md`) |
| SINARAME (SMN) | radar images / mosaic | ~240–250 km radius | 5–10 min | SMN terms | **no** | **archive missing; public images only** |
| NASA GPM IMERG Final | gridded precipitation, 0.1°, half-hourly | 0.1° (~11 km) | ~3.5 months (Final) | open, attribution | yes | **verification only (planned)** |
| DMH EMAs | surface JSON | 10 min | 10 min | public, attribution | **local snapshots + rain archive** | **use** |
| DMH daily precipitation history | accumulated precipitation per station | station/day | public endpoint `data.php?fecha=`; no SLA | public, attribution (preliminary data) | **fetched for event dates (exploratory)** | **use as rainfall context only; not 10-min or impact truth** |
| DMH CAP | warnings | polygon | minutes | public | **no** | **request archive** |
| DMH WRF | regional NWP | unknown | unknown | public | unknown | **evaluate** |
| OMBG UNA | San Lorenzo station | hourly | 1 h | academic | 3 months | **use for QC** |
| INMET (Brazil) | surface / radar | varies | 10 min–1 h | open data | varies | **evaluate** |
| ANDE | outage log | feeder | days | request | no | **request** |
| Natural Earth | admin-0/admin-1 boundaries (Paraguay) | 1:10m / 1:50m | static | public domain | yes (`web/public/data/`) | **use** |
| NASA SRTM | elevation, 30 m | 30 m | static | public domain | yes | **use (static)** |
| ESA WorldCover 2021 | land cover, built-up class 50 | 10 m | static | CC BY 4.0 | yes | **use (static)** |
| OpenStreetMap waterways | streams/canals/drains (lines) | OSM | static | ODbL | yes | **use (static)** |

## 2. Excluded

| Source | Reason |
|---|---|
| **Blitzortung / LightningMaps** | Terms explicitly prohibit use in storm-warning systems and commercial use. Not admissible. |
| **Open-Meteo free tier** | Non-commercial only; adds a proxy dependency. Self-host or pay for operational use. |
| **Google Maps** | Cost and licence incompatible with a free public service. Use OSM/MapLibre. |
| **ASCAT** | Ocean-only wind; no land coverage. |
| **ERA5 / MERRA-2** | Too slow for operations; use for climatology and training only. |
| **Any source without archive** | Cannot be verified or used for training. |

## 3. Product caveats

- **GOES-19 over Paraguay:** full-disk only. CONUS is US-only; mesoscale sectors are
  NWS-tasked. Expect 10-min frames, 2 km IR at night, ~35° satellite zenith angle.
- **DSI and TPW** are clear-sky products at 10 km. They are absent under the storm and
  at night. Do not use them as the primary nowcast signal.
- **RRQPE** is IR-based, 10 km, with limited regional validation. Use as a trend, not
  as a rain gauge. The legacy `ABI-L2-RRQPEF` product was retired on 2026-11-02
  1500 UTC; use the Enterprise `ABI-L2-FLDK-RRQPE-AWIPS` product instead. Neither is
  ingested by the current alert engine.
- **GPM IMERG Final** is a verification and climatology source, not an operational
  trigger: its Final run lags by about 3.5 months. IMERG Early/Late are available
  sooner but are less suitable as independent truth. Do not mix products in one
  verification table.
- **WRF-SMN** provides only surface fields. No reflectivity, no gusts, no pressure
  levels. Do not claim dBZ or 700 hPa diagnostics from it.
- **GEFS** is a 25 km ensemble; its gust field is parametrised. Use member exceedance
  fractions, not the raw P90, for local thresholds. Its `APCP` is a 3 h accumulation,
  so the derived rain rate cannot resolve a 30 min raudal burst. P15 and P30 are both
  emitted; P30 only adds a bounded intensity bonus to the raudal index.
- **GFS `SOILW`** is a model soil-moisture state (0–10 cm), not a gauge measurement.
  It is used only as an antecedent-wetness input for the raudal proxy, not as a
  water-balance or drainage model.
- **SINARAME** images are public but token-gated and have no public archive. A recorder
  is mandatory from day 1. Without that recorder there is no radar training set today,
  so the border radars are a **future validation source**, not a ready-made label set.
  In the Asunción area the beam is also too high for low-level rain and microbursts.
- **DMH EMAs** have no history endpoint; the live JSON is a snapshot with staleness
  flags. The 10-min cadence is inferred from timestamps, not guaranteed by an SLA.
  The server keeps a persisted 120 h rain archive and exposes `rain_24h_mm` and `api5_mm`; it
  treats `precipitacion` as the accumulation since the previous 10-min observation.
  The live JSON reports unit `mm` and values ≤2.2 mm per poll, consistent with that
  interpretation; `make ema-units` reproduces the diagnostic, but a direct gauge
  comparison is still pending. The archive is written atomically to
  `datos/archive/surface/rain_history.json` and pruned on load.

## 4. Attribution texts

- NOAA: "GOES-19 data courtesy of NOAA/NESDIS (public domain)."
- ECMWF: "Contains modified ECMWF IFS/AIFS data (CC BY 4.0)."
- DWD: "Contains modified DWD ICON data (CC BY 4.0)."
- SMN: "Contains modified SMN Argentina WRF data (CC BY 2.5 AR)."
- DMH: "Datos de la Dirección de Meteorología e Hidrología (DMH-DINAC)."
- OSM: "© OpenStreetMap contributors (ODbL)."
- Natural Earth: "Boundaries courtesy of Natural Earth (public domain)."
- SRTM: "Elevation data courtesy of NASA SRTM (public domain)."
- ESA WorldCover: "Contains modified ESA WorldCover 2021 data (CC BY 4.0)."

## 5. Cost notes

- GOES S3 GET from outside AWS may incur egress. Run ingest in `us-east-1`.
- ECMWF/GFS/ICON open data are free but large; cache only the needed variables.
- SMS is the only significant recurring cost; see `PRODUCT_PLAN.md`.
