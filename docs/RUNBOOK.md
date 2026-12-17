# Operations runbook — Ára Alert

**Status:** template for Phase 1+ (shadow/read-only). Not an official warning service.
**Authority:** DMH-DINAC. **Escalation:** DMH-DINAC and SEN.

This runbook defines what to do when the system degrades, when data is stale, and how to
stop alerts safely. A top-tier alert service fails **silent**, never with a wrong alert.

## 1. Roles

| Role | Responsibility | Contact (fill) |
|---|---|---|
| Duty forecaster | Watch data freshness, decisions, messages | |
| On-call engineer | API, ingest, delivery, kill switch | |
| Science lead | Model thresholds, verification, deviations | |
| Communications | Public messages, corrections, media | |
| Institutional liaison | DMH-DINAC / SEN coordination | |

One person may hold several roles in Phase 0, but **two independent triggers** are still
required for orange/red. No single person can issue a public alert alone.

## 2. Operating modes

| Mode | Public alerts | Use |
|---|---|---|
| `shadow` | no | Default until G2/G3/G4 pass |
| `read_only` | no | Public web/status, no dispatch |
| `public` | yes | Only after signed gates |
| `degraded` | limited | Missing source/radar; publish only high-confidence |
| `kill` | no | Stop everything; explain publicly |

## 3. Kill switch

**Trigger it when:** wrong alert, data corruption, delivery storm, security incident, or
an institutional request.

1. Set `SHADOW_MODE=true`, `ARA_KILL_SWITCH=1` and `delivery.enabled: false` in the runtime configuration. The kill switch makes the JSON/CAP/RSS feeds empty and `/api/health` report `kill_switch: true`.
2. Disable the dispatcher (push/SMS/email) and revoke the provider credentials if needed.
3. Republish `/api/alerts.json`, `/api/alerts.rss` and `/api/alerts.cap.xml` as
   `status=Test` / empty alerts.
4. Purge the CDN cache for `/api/alerts.*` and `/estado/`.
5. Publish a status note: “Servicio en modo seguro; no se emiten avisos.”
6. Open an incident record with timestamps, scope and decisions.
7. Re-enable only after a written all-clear from the science lead and the institutional
   liaison.

**Test the kill switch monthly** and before every convective season. A kill switch that
has never been tested is not a kill switch.

## 4. Data freshness alarms

| Source | Max age | If stale |
|---|---|---|
| GOES-19 ABI quantitative (C08/C13/C15) | 20 min | degrade satellite layer; no satellite-only trigger |
| GOES-19 PNG / GLM | 15 min PNG, 10 min GLM | hide satellite and lightning layers; no GLM-only trigger |
| METAR/SPECI | 60 min | flag station; no gust trigger from that station |
| DMH EMAs | 30 min | flag station; no trigger |
| OMBG / PWS pressure | 15 min | disable wake-low detector |
| GFS 0.25° (NOMADS) | 12 h cycle, 3 h file | degrade NWP; keep observations only |
| GEFS 0.25° 31-member (NOMADS) | 12 h cycle, 6 h file | drop ensemble fractions; label degraded |
| ECMWF Open Data (IFS/AIFS) | 24 h probe, not wired | no alert impact; keep GFS/GEFS |
| Radar (when available) | 10 min | disable radar-dependent products |

Any source older than its declared latency is `stale` and **cannot trigger**. The status
page must show it. Run `make data-check --strict` before a season and after any ingest
change; it checks schema, duplicates, status, gaps, freshness, file integrity and
SHA-256 for hashed entries.

**Resolution caveat.** GFS and GEFS are 0.25° products, about **25 km**. The 165 × 165
grid (about 6 km) is a display and surface-assimilation grid; bilinear interpolation does
not add information. Never describe the NWP as 6 km or use the fine grid to imply
local-scale NWP skill that the source cannot provide. The same 165 × 165 GOES grid is
about 9–10 km per cell (see `docs/GOES_PRODUCTS.md`).

**Command map.**

| Command | What it does | Network? |
|---|---|---|
| `make nwp` | Fetch GFS 0.25° and write `gfs_live_latest.json` | yes (NOMADS) |
| `make gefs` | Fetch GEFS 31-member fractions | yes (NOMADS) |
| `make goes-test` | Offline GOES geometry/statistics self-test | no |
| `make ecmwf-test` | Offline ECMWF URL/index self-test | no |
| `make audit` | Environment, tests, hashes, SEO, verification and offline self-tests | no |
| `make data-check` | Archive schema, freshness and integrity gate | no |

`make audit` is a correctness gate, not a source-availability check. A green audit does
not prove that NOMADS, NOAA S3 or ECMWF are reachable.

### 4.1 GFS 0.25° (NOMADS)

**Cadence.** Four cycles per day (00, 06, 12 and 18 UTC), hourly steps. `make nwp`
probes the current cycle and the previous 3, 6, 9, 12 and 18 h cycles, then fetches
f000/f001/f002/f003/f006/f012/f018/f024. The server refreshes the file when it is older
than 3 h; schedule the job after each cycle, allowing 3–4 h for NOMADS publication.
Data are public domain (NOAA).

**Expected file.** `datos/archive/nwp/gfs_live_latest.json`. Required top-level keys:
`cycle_utc`, `fetched_utc`, `grid` (96 × 138 South America), `py_grid` (165 × 165
Paraguay), `frames` and `py_frames`. `py_grid` is the display/assimilation grid; it is
not 6 km NWP resolution.

**Stale signal.** Missing file; `fetched_utc` older than 3–6 h; `cycle_utc` older than
12 h; `/api/sources` shows `nwp_gfs` as `degraded` or `stale`; `make nwp` exits non-zero
with `No available GFS 0.25 cycle found on NOMADS` or `Failed to fetch GFS fNNN`. If no
live GFS JSON is loaded, the server keeps serving the frozen/demo payload with
`data_mode: demo_fallback`. The shadow recorder is live-only by default: it
waits up to 15 minutes for NWP and does not archive demo states unless
`ARA_ARCHIVE_DEMO=1`. A prolonged GFS outage therefore appears as a coverage
gap, not a fake live snapshot.

**Fallback.** Keep the last good JSON, use fresh GEFS ensemble fractions if available,
then observations. If both GFS and GEFS are stale, run without NWP and mark the product
degraded. NWP alone cannot trigger orange/red: two independent triggers are mandatory.

**Action.** Retry `make nwp` once. Check NOMADS status and outbound HTTPS; run
`make nwp-test` for the offline numerical checks. If stale for more than 12 h, publish a
status note, disable NWP-dependent grid products, and do not edit the JSON by hand.

### 4.2 GEFS 0.25° 31-member (NOMADS)

**Cadence.** Four cycles per day (00, 06, 12 and 18 UTC). Members `gec00` plus
`gep01`…`gep30`; steps f000/f003/f006/f012/f018/f024. The server refreshes the merged
product when the JSON is older than 6 h. Public domain.

**Expected file.** `datos/archive/nwp/gefs_live_latest.json`. Required keys: `members`
(31), `member_hours`, `grid`, `py_grid`, `frames` and `py_frames`, with
`ens_rain_1mm`, `ens_rain_15mm` and `ens_gust_70kmh` fractions. A file with fewer
members is still parseable; treat it as degraded.

**Stale signal.** `members < 31` or `member_hours` materially below the expected
member-hours; the script exits with `Not enough GEFS members downloaded for some
forecast hours`; the file is older than 6–12 h; individual `warning: GEFS member …
failed` lines; `/api/sources` shows `nwp_gefs` degraded. The merge silently leaves
ensemble fields empty when GEFS is absent, so check the fields, not only HTTP 200.

**Fallback.** Use deterministic GFS only and omit ensemble fractions. Do not substitute
the raw P90 of a 25 km gust field for a local threshold and do not invent probabilities.
Label the product as deterministic/degraded.

**Action.** Rerun `make gefs`. For a quick NOMADS check use
`GEFS_MEMBERS=11 make gefs`, then restore the default 31. If failures persist, keep GFS,
publish a status note, and do not promote ensemble-only language to the public UI.

### 4.3 GOES-19 quantitative products (ABI C08/C13/C15, GLM)

**Cadence.** ABI L2 CMIPF full-disk frames arrive about every 10 min. The ingestion
scans the last 4 h and uses the latest C13 (fallback C08, then C15) within 900 s of the
reference; the server refreshes the products JSON every 10 min. `make goes-test` is the
offline self-test only; the live run is `Rscript scripts/fetch_goes_products.R`.

**Expected files.** `datos/archive/goes/goes19_products_latest.json` (latest-state
diagnostic, overwritten), `datos/archive/goes/goes19_c13_bt_apparent_YYYYMMDDHHMMSS.tif`
(one derived grid per frame), and `datos/outputs/goes_products/goes19_products_latest.csv`
and `.png`. Served at `GET /api/goes/products.json`.

**Stale signal.** `generated_utc` or `frame_utc` older than 20 min; `status` is `partial`
or `unavailable`; `cooling.status` is `no_previous_frame`, `stale_previous_frame`,
`band_missing` or `no_valid_delta`; no recent C13 GeoTIFF; the endpoint returns the
`{"status":"pending"}` stub. Exit code 2 means no usable ABI frame but the diagnostic
JSON was still written.

**Fallback.** Keep the last good JSON and GeoTIFF. Disable cloud-top cooling and the
cold-cloud gate; never synthesise a missing band. Satellite data are not a stand-alone
trigger.

**Action.** Run `make goes-test` first (offline), then the live script. Check S3 access,
AWS egress, `terra`/GDAL and the 4 h lookback. If stale for more than 20 min, degrade the
satellite layer and publish a status note; do not lower the cold-cloud threshold to
compensate.

### 4.4 GOES-19 PNG and GLM lightning

**Cadence.** The C13 PNG and raw frames are refreshed when older than 10 min;
`/api/goes/frames.json` serves a 30-minute sampled playlist by default
(`?cadence_min=10` returns the raw 10-minute frames) so the 24 h loop loads
about one third of the images. `fetch_goes_live.R`
writes both the PNG and the legacy GLM JSON, reading the latest six GLM-L2-LCFA files
(about 2 min); the quantitative products JSON also carries a GLM block. GLM-L2-LCFA is
lower-latency than ABI L2 CMIPF.

**Expected files.** `datos/archive/goes/goes19_c13_sa_latest.png` and
`datos/archive/goes/goes19_glm_latest.json` for the image and legacy endpoints. The
legacy JSON carries the point list (`n_flashes`, `flashes`, `fetched_utc`); the
quantitative products JSON carries the diagnostic summary (`glm.status`,
`glm.flash_count_bbox`, `glm.flash_read_status`, `glm.availability`). Endpoints:
`/api/goes/c13.png`, `/api/goes/glm.json` and `/api/goes/products.json`.

**Stale signal.** PNG mtime older than 15 min or `/api/goes/c13.png` returns 404;
`/api/goes/glm.json` returns `{"flashes":[],"n_flashes":0}` — this is also the
“file absent” fallback, so compare the file mtime and the `glm` block before calling it
“no lightning”. `glm.flash_read_status`/availability missing or `flash_count_bbox` zero
with no structure. No GLM-only trigger exists.

**Fallback.** Hide or label the satellite/lightning layer as unavailable; keep the last
valid frame only as a clearly aged layer. Do not display “no lightning” when the feed is
missing; do not use GLM as the sole trigger.

**Action.** Re-run the live GOES ingestion; for the PNG and legacy GLM use
`Rscript scripts/fetch_goes_live.R`, and for the quantitative GLM block use
`Rscript scripts/fetch_goes_products.R`. Check the S3 listing and file mtimes. If the PNG
or GLM remains absent, publish a status note and leave the quantitative JSON path active.

### 4.5 ECMWF Open Data (IFS 0.25° / AIFS Single 0.25°)

**Cadence.** Four cycles per day (00, 06, 12 and 18 UTC); 0.25° files become visible
several hours after the cycle (observed about 7–10 h). `make ecmwf-test` is an offline
self-test; the live probe is `Rscript scripts/fetch_nwp_ecmwf_open.R --probe`. It checks
the last 24 h and reads only the `.index` plus one byte-range field. ECMWF is **not
wired** into `clima-server` and no alert uses it.

**Expected file.** `datos/outputs/ecmwf_open/ecmwf_open_probe.json` by default. Key
fields: `status` (`probe_decoded`, `probe_manifest_only`, `probe_decode_failed`,
`no_cycles_found`, `network_unavailable`), `models.ifs_0p25.cycle_utc`,
`grib_decode.ok`, `errors` and `limitations`.

**Stale signal.** `cycle_utc` older than 24 h; `status` is `no_cycles_found`,
`network_unavailable` or `probe_decode_failed`; HTTP 404 on every candidate; missing
GRIB driver (then `probe_manifest_only`). A passing `make ecmwf-test` proves only URL
and index parsing, not live availability.

**Fallback.** GFS/GEFS remain the operational NWP; DWD ICON is the next candidate when
wired. ECMWF must never be a single source. There is no alert impact while it is a
probe.

**Action.** Rerun the live probe; check `data.ecmwf.int`, outbound HTTPS, the GDAL GRIB
driver and ecCodes. Record the `limitations` and `errors` fields. Do not promote ECMWF
to operational use without a schema, archive/hash, bias check and documented fallback.

### 4.6 Pressure network and wake-low detector

**Cadence.** Ingest cycle every 10 min. DMH EMAs about 10 min, METAR/SPECI polled every
10 min (reports are typically hourly), OMBG hourly, and community PWS via
`POST /api/stations/contribute`. The parser discards observations older than 3 h; the
wake-low tendency uses a 15–30 min window and removes the S2 barometric tide.

**Expected files/endpoints.** `datos/archive/surface/dmh_emas_*.json`,
`datos/archive/surface/metar_*.txt`, `datos/archive/surface/ombg_una_*.json`,
`datos/archive/community_stations/pws_*.json`; `GET /api/stations/live` and
`GET /api/health` expose `updated_utc`, `wake_low_status`, `pressure_network_active` and
`pressure_network_expected`.

**Stale signal.** `updated_utc` older than 15–30 min; active/expected fraction below
0.70; `wake_low_status = insufficient_data` (not `not_detected`); a station older than
3 h disappears from the snapshot; `/api/sources` shows `dmh_emas`, `metar` or
`ombg_una` degraded. `not_detected` means the criteria were evaluated and not met;
`insufficient_data` means they could not be evaluated.

**Detection criteria.** At least two stations within 60 km, Δp ≤ −3 hPa/h in a 15–30 min
window, amplitude ≥ 8 hPa, wind veer ≥ 30° and the cold-cloud gate (Tb ≤ −60 °C over
the target). A sparse network or an uncomputable tendency returns `insufficient_data`;
a missing criterion is not evidence of absence, so inspect the station fields instead of
reading it as `not_detected`.

**Fallback.** Disable the wake-low detector and any wake-low-specific public wording;
retain independent hazards only if their own triggers and freshness hold. Never impute a
missing station as “calm”, never lower the Δp/veer/amplitude thresholds to compensate,
and never let pressure be the sole trigger for orange/red.

**Action.** Check `/api/sources` and `/api/stations/live`; verify the DMH EMAs endpoint,
aviationweather METAR and OMBG. Confirm QNH is in hPa and within 850–1050 hPa and that
station clocks are sane. If the network fraction is below 0.70 or data are older than
30 min, publish a status note, disable the detector, and restore only after a full
ingest cycle with fresh values.

## 5. Incident severity

| Sev | Example | Response |
|---|---|---|
| SEV1 | wrong public alert, data breach, delivery storm | kill switch, notify DMH/SEN, public correction |
| SEV2 | feed down, push/SMS failing, stale radar | degrade, status note, fix < 4 h |
| SEV3 | one source stale, UI bug | status note, fix < 24 h |
| SEV4 | cosmetic/SEO | normal backlog |

## 6. Delivery failures

- **Push:** retry with backoff; if > 5% failure, switch to email/SMS fallback; status note.
- **SMS:** provider receipt required; if < 98% delivery, pause SMS and use push/email.
- **Email:** bounce handling; remove hard bounces; never resend to suppressed addresses.
- **Feeds:** CAP/RSS/JSON must remain valid even with zero alerts. CAP is validated
  against the OASIS CAP 1.2 XSD in tests/CI; timestamps use `+00:00`, not `Z`.
- **Never** silently drop a red alert: if all channels fail, escalate to DMH/SEN and
  publish on the status page.

## 7. Model rollback

- Models are versioned and exported (ONNX/parameters), never edited in place.
- Every alert records `model_version`, thresholds and calibration date.
- Rollback = switch to the previous signed model version, keep the audit log, publish a
  note if the change affects active alerts.
- Do not retrain during an active event.

## 8. Public communication

- Use `docs/MESSAGE_TEMPLATES.md`; do not improvise levels or numbers.
- Every message carries **NO OFICIAL DMH-DINAC** until an MOU says otherwise.
- Corrections are explicit: “Corrección del aviso X: …”. Never delete an expired alert;
  close it.
- Approve public messages through the communications role; log who approved what.

## 9. Verification and reviews

- **Daily:** `make data-check` (archive schema, duplicates, status, gaps, freshness, files).
- **Weekly** during the shadow season: data gaps, false alarms, misses, latency; run
  `make verify` on the accumulated forecast/observation pairs.
- **Publish a real verification report:** `make verify-publish INPUT=path/to/forecasts.csv`
  (updates `web/public/data/verification_report.json`). Use `make verify-demo` only for
  the clearly labelled demo report.
- **Post-event** within 48 h: what was said, what happened, what would change the decision.
- **Monthly:** delivery success, uptime, stale-source minutes, incident count.
- **Annually:** public verification report, including negative results; archive
  retention run (`make archive-retention`, then `--delete`; see `ARCHIVE_RETENTION.md`).

## 10. On-call checklist

**Start of shift**
- [ ] `/estado/` green; data freshness within limits.
- [ ] API/feeds valid; CAP/RSS/JSON 200.
- [ ] Kill switch reachable; credentials valid.
- [ ] No active SEV1/SEV2; handover notes read.

**End of shift**
- [ ] Log decisions and anomalies.
- [ ] Handover: active alerts, stale sources, pending fixes.
- [ ] Confirm no alert is left in an inconsistent state.

## 11. Drills

- Monthly: kill switch + restore.
- Quarterly: tabletop with DMH/SEN (false alarm, radar outage, SMS failure).
- Pre-season: full end-to-end test with a synthetic alert, all channels, receipts.

## 12. Change management

- SAP changes require a deviation note and a new tag.
- Data-source changes require a licence check and a status-page update.
- Deploys require `make seo`, `make healthcheck`, CAP/RSS validation and a rollback plan.
