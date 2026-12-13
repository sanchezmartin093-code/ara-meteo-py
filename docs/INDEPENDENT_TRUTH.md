# Independent truth — IMERG, SINARAME and DMH EMAs

**Status:** connectors implemented; credentials/token are the only missing
operational inputs.  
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
- The server keeps a persisted 72 h rain archive (`rain_history.json`) and
  exposes `rain_24h_mm` for raudal.
- `make ema-units` reproduces the unit diagnostic.

**Use:** primary station truth for R1/R2 where available; not a dense network.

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
