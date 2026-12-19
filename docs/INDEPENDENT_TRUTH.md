# Independent truth — IMERG, SINARAME and DMH EMAs

**Status:** connectors implemented. On 2026-12-13 the first live
`live_gfs_gefs` cycle was verified against public ASOS/METAR station truth
(`docs/LIVE_STATION_VERIFICATION.md`); the result is one quiet day with no
threshold-level gust, so it is a negative control, not a skill estimate.
Credentialed areal truth and impact truth remain the missing operational inputs.
**Rule:** independent truth is used for **verification**, never as a real-time
trigger for raudal or wind.

## 1. GPM IMERG Final (areal rain truth)

- Product: `GPM_3IMERGDF.07` daily Final, 0.1°, mm/day.
- Provider: NASA GES DISC; requires a free Earthdata login.
- Latency: about **3.5 months** (Final). It is a post-season source, not an
  operational trigger.
- Script: `scripts/fetch_imerg_final.R`.

```bash
make imerg-test
EARTHDATA_USERNAME=... EARTHDATA_PASSWORD=... make imerg-fetch DATE=2026-09-15
```

The script downloads one daily file, reads `precipitation`, crops to Paraguay,
resamples to 165×165 and writes a compact JSON under `datos/archive/truth/`.
It never prints the password and uses a temporary netrc with mode 0600.

**Caveats:** IMERG Final is a satellite-gauge product, not a gauge. It is a
better areal check than a single station, but it must not replace the station
primary endpoint. Do not mix Final and Early/Late in one verification table.

## 2. SINARAME (partial radar truth)

- Public images are token-gated and have **no public archive**.
- The Asunción beam is too high for low-level rain and microbursts.
- Script: `scripts/record_sinarame.py` (generic recorder with SHA-256 manifest).

```bash
make sinarame-test
SINARAME_TOKEN=... make sinarame-record \
  URLS='https://example/radar.png?token={token}'
```

The recorder writes images plus an immutable manifest under
`datos/archive/radar/`. It redacts the token from the manifest. Without a token
and explicit URLs it exits 2; it never invents a radar feed.

**Use:** partial reflectivity labels where the beam is usable, and a recorder
that starts building the archive the project currently lacks.

## 3. DMH EMAs (station truth)

- Live JSON, 10-min cadence, unit `mm` (diagnosed as a 10-min accumulation).
- No public history endpoint; a formal request under Ley 5282/2014 is required.
- The server keeps a persisted 120 h rain archive (`rain_history.json`) and
  exposes `rain_24h_mm` and `api5_mm` for raudal.
- `make ema-units` reproduces the unit diagnostic.

**Use:** primary station truth for R1/R2 where available; not a dense network.

## 3.1 ASOS/METAR (public station truth, automated)

- Source: Iowa Environmental Mesonet ASOS archive (public, attribution).
- Script: `scripts/verify_live_stations.py` (`make live-verify`).
- Stations: SGAS, SGES, SARP, SARC, SARE. The last three are Argentine
  airports near the border, used as independent truth rather than a national
  sample.
- It samples the live snapshot at each station and compares the gust hazard
  index with the observed gust, within ±30 min of the forecast valid time.
- A report with sustained wind and no gust group is treated as "no gust
  reported", not as missing truth.
- It emits **no** POD/FAR/Brier: those stay in the R scorer and need positive
  events.

The 2026-12-13 00Z cycle produced 30 station-lead rows, zero threshold events
and a maximum observed gust of 55.6 km/h. See
[`LIVE_STATION_VERIFICATION.md`](LIVE_STATION_VERIFICATION.md).

## 3.2 Continuous station forecast verification (rain/storm/gust/pressure)

- Scripts: `scripts/build_station_verification.py` (pairing connector) and
  `scripts/score_station_verification.R` (R scorer), wrapper
  `scripts/run_station_verification.sh` (`make station-verify`).
- Scheduled every 10 minutes from `refresh_nowcast_artifacts.sh`; artifact
  `station_verification.json`, API `/api/nowcast/station-verification`.
- Truth: DMH EMA + OMBG + METAR archive matched to the nearest forecast grid
  cell within ±15 min; descriptive stratified contingency/POD/FAR/CSI.
- See [`STATION_VERIFICATION.md`](STATION_VERIFICATION.md).

## 4. Verification hierarchy

1. **Primary:** quality-controlled station observation (W1/R1).
2. **Impact:** moderated citizen reports, SEN/municipal reports, media.
3. **Areal:** IMERG Final for accumulated rain; SINARAME where the beam is usable.
4. **Never:** a model output used as its own truth.

## 5. Current gaps

- Earthdata credentials are not stored in the repository (by design).
- SINARAME token/URLs are not available; the recorder is ready for them.
- DMH EMA/CAP history requires an institutional request.
- IMERG Final cannot validate the current season until its latency elapses.
- ASOS gust truth is automated, but the first live cycle had no observed gust
  event, so POD/FAR/CSI cannot be estimated yet.
- Impact truth (outages, road closures, injuries) is still absent; the first
  impact-verification gate remains open.
