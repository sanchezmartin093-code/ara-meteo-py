# Data sources, latency and licences

Status as of 2026-12-09. "Archive" means a public historical archive usable for
training/verification, not just a live feed.

## 1. Operational candidates

| Source | Product | Resolution | Latency | Licence | Archive | Status |
|---|---|---|---|---|---|---|
| NOAA GOES-19 (S3) | ABI L2 CMIPF C13, RRQPE, GLM | 2 km IR (10 km L2), 10 min FD | 1–5 min | public domain | yes | **use** |
| ECMWF Open Data | IFS 0.25° / 0.1°, AIFS 0.25° | 25 / 9 km, 3–6 h | ~7–10 h (0.1° +2 h) | CC BY 4.0 | rolling 12 runs | **use** |
| DWD Open Data | ICON global | 13 km, 6 h | 2–4 h | CC BY 4.0 | yes | **use** |
| NOAA NODD | GEFS v12 | 0.25°, 31 members, 6 h | 3–6 h | public domain | yes | **use** |
| SMN Argentina | WRF-SMN 4 km | 4 km, hourly, 72 h | 2–5 h | CC BY 2.5 AR | yes (S3) | **use, surface only** |
| SINARAME (SMN) | radar images / mosaic | ~240 km radius | 5–10 min | SMN terms | **no** | **archive missing** |
| DMH EMAs | surface JSON | 10 min | 10 min | public, attribution | **no** | **request history** |
| DMH CAP | warnings | polygon | minutes | public | **no** | **request archive** |
| DMH WRF | regional NWP | unknown | unknown | public | unknown | **evaluate** |
| OMBG UNA | San Lorenzo station | hourly | 1 h | academic | 3 months | **use for QC** |
| INMET (Brazil) | surface / radar | varies | 10 min–1 h | open data | varies | **evaluate** |
| ANDE | outage log | feeder | days | request | no | **request** |
| Natural Earth | admin-0/admin-1 boundaries (Paraguay) | 1:10m / 1:50m | static | public domain | yes (`web/public/data/`) | **use** |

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
  as a rain gauge.
- **WRF-SMN** provides only surface fields. No reflectivity, no gusts, no pressure
  levels. Do not claim dBZ or 700 hPa diagnostics from it.
- **GEFS** is a 25 km ensemble; its gust field is parametrised. Use member exceedance
  fractions, not the raw P90, for local thresholds.
- **SINARAME** images are public but token-gated and have no public archive. A recorder
  is mandatory from day 1.
- **DMH EMAs** have no history endpoint; the live JSON is a snapshot with staleness
  flags. The 10-min cadence is inferred from timestamps, not guaranteed by an SLA.

## 4. Attribution texts

- NOAA: "GOES-19 data courtesy of NOAA/NESDIS (public domain)."
- ECMWF: "Contains modified ECMWF IFS/AIFS data (CC BY 4.0)."
- DWD: "Contains modified DWD ICON data (CC BY 4.0)."
- SMN: "Contains modified SMN Argentina WRF data (CC BY 2.5 AR)."
- DMH: "Datos de la Dirección de Meteorología e Hidrología (DMH-DINAC)."
- OSM: "© OpenStreetMap contributors (ODbL)."
- Natural Earth: "Boundaries courtesy of Natural Earth (public domain)."

## 5. Cost notes

- GOES S3 GET from outside AWS may incur egress. Run ingest in `us-east-1`.
- ECMWF/GFS/ICON open data are free but large; cache only the needed variables.
- SMS is the only significant recurring cost; see `PRODUCT_PLAN.md`.
