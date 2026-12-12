# Zero-budget PWS / barometer network

**Goal:** 20–50 volunteer stations in Asunción–Central first, then the Chaco
corridor. The network is the only realistic way to improve wake-low/downburst
detection without a radar.

## 1. What each station contributes

| Sensor | Variable | Why |
|---|---|---|
| BMP390 / BME280 | pressure (hPa), temperature, humidity | pressure tendency and wake-low precursor |
| Anemometer (optional) | wind speed/direction, gust | wind veer and gust truth |
| Tipping bucket (optional) | rain | antecedent wetness and raudal |
| ESP32 / LoRa / WiFi | transport | zero-cost data path |

A pressure-only station is useful. A station without a calibrated pressure
sensor is not.

## 2. Siting

- Pressure sensor at **1.5–2.5 m** above ground, shaded, away from AC units,
  exhausts, sealed rooms and roof edges.
- Record `pressure_height_m`; the QC compares against OMBG/METAR at the same
  height or applies a documented correction.
- Avoid direct sun and rain ingress; use a radiation shield.
- One station per neighbourhood is enough; clustering does not add skill.

## 3. Registry

**File:** `datos/pws/stations.csv`

| Column | Required | Meaning |
|---|---|---|
| `station_id` | yes | Stable id (`PWS-CEN-001`). |
| `name` | yes | Public place name, not a person. |
| `lat`, `lon` | yes | Decimal degrees. |
| `dept_id` | yes | Department code (`CEN`, `ASU`, …). |
| `owner_alias` | recommended | Organization alias, never personal data. |
| `sensor_model` | recommended | BMP390, BME280, Davis, Ecowitt, … |
| `pressure_height_m` | recommended | Sensor height above ground. |
| `installed_utc` | optional | ISO-8601 UTC. |
| `calibration_ref` | optional | OMBG, METAR, intercomparison. |
| `status` | yes | `active`, `reference`, `example`, `inactive`. |
| `notes` | optional | Siting or maintenance context. |

The `example` row in the registry is a template. Replace it before use.

## 4. Data formats

### CSV drop

```csv
station_id,observed_at_utc,pressure_hpa,wind_kmh,gust_kmh,rain_mm
PWS-CEN-001,2026-12-09T00:55:00Z,1005.2,18,31,0
```

A template with the reference and example stations is in
`datos/pws/readings.example.csv`.

### API

`POST /api/stations/contribute` accepts validated surface pressure, gust and
rain readings (`850–1050 hPa`, Paraguay bounds). Keep the same `station_id` as
the registry.

## 5. QC gate

```bash
python3 scripts/pws_qc.py \
  --registry datos/pws/stations.csv \
  --readings datos/pws/readings.csv \
  --out datos/pws/readings_qc.csv \
  --audit-out datos/pws/qc_audit.json
```

The gate rejects or flags:

- unknown or inactive station;
- invalid timestamp, duplicate `(station, time)`;
- pressure outside `850–1050 hPa`;
- wind outside `0–250 km/h`, gust outside `0–300 km/h`;
- gust below sustained wind (suspect);
- rain outside `0–200 mm`;
- pressure bias > 3 hPa against a reference station (suspect);
- stale reading when `--max-age-min` is provided.

Nothing is silently repaired. A rejected row is not used for the wake-low
detector or the archive.

## 6. Calibration

1. Run the station for 7 days next to OMBG/METAR.
2. Compute bias and MAE for pressure at the same timestamp (±10 min).
3. If |bias| > 1.5 hPa, apply a documented offset or move the sensor.
4. Repeat seasonally; temperature-dependent bias is common in cheap sensors.
5. Record the calibration in `calibration_ref`.

## 7. Recruitment (zero budget)

- UNA/FIUNA, schools, radio clubs, municipalities, civil society.
- Offer a public station page and a weekly QC report.
- Do not ask for personal data; use an organization alias.
- Publish the station map and data licence.

## 8. Operations

- Daily: ingest, QC, update station status.
- Weekly: publish the QC report and thank active stations.
- Monthly: recalibrate or retire stations with > 10% reject rate.
- Before each season: test the ingest and the alert path.

## 9. What this unlocks

- A denser pressure network for the wake-low detector.
- Station truth for hindcast and shadow verification.
- A credible, public, zero-budget observing contribution that the DMH/SEN can
  use without a procurement process.

## 10. Limits

- Volunteer siting is heterogeneous; QC cannot fix a badly placed sensor.
- Pressure-only stations do not measure wind; the gust truth still depends on
  METAR/PWS with anemometers.
- Coverage is urban/central until Chaco stations exist.
- A station is not an official observation; label it as experimental.
