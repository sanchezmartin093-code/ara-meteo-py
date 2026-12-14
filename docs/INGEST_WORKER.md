# Ingest worker (Rust web server, out-of-process R fetchers)

`clima-server` used to spawn `Rscript` from inside the HTTP process. That coupled
the public listener to R, GRIB downloads and heavy NWP refreshes: a slow R run
could delay requests, and the container needed the full R toolchain.

The ingest path is now split into two binaries built from the same crate:

| Binary | Responsibility | Needs R? |
|---|---|---|
| `clima-server` | Axum API, feeds, alerts, PWA, archive readers | Only if `ARA_INGEST_SCRIPTS=1` (default for single-box installs) |
| `clima-ingest` | Surface/METAR/GOES S3 cycle + GFS/GEFS/ECMWF/GOES artifact refresh | Yes (unless artifacts are produced elsewhere) |

## Recommended production layout

1. Run the web server as a pure Rust reader:

   ```bash
   ARA_INGEST_SCRIPTS=0 ./clima-server
   ```

2. Run the worker from a systemd timer or cron every 10 minutes:

   ```cron
   */10 * * * * cd /srv/ara-meteo-py && /usr/local/bin/clima-ingest --once >> /var/log/ara-ingest.log 2>&1
   ```

   Or keep a long-lived worker:

   ```bash
   /usr/local/bin/clima-ingest --loop
   ```

Both binaries share `ARA_ARCHIVE_DIR` (`datos/archive` by default), so the
worker writes validated artifacts and the server reads them without sharing
memory or a socket.

### Startup order after a reboot

Pre-warm the worker before the public reader:

```bash
ARA_INGEST_SCRIPTS=1 clima-ingest --once
ARA_INGEST_SCRIPTS=0 ./clima-server
```

The server loads `nwp/gfs_live_latest.json` from the shared archive. The
shadow recorder waits up to 15 minutes for NWP and, with
`ARA_ARCHIVE_DEMO=0` (default), skips `demo_fallback`; a live snapshot appears
on its first 10-minute tick once the dataset is loaded. If the archive is
empty, the server's own R fetcher can still populate it, but that path is
slower and should not be relied on for the first season snapshot.

## Local use

```bash
make ingest-worker ARGS=--once
make ingest-worker ARGS=--loop
```

## Environment

| Variable | Default | Meaning |
|---|---|---|
| `ARA_INGEST_SCRIPTS` | `1` | `0`/`false` forbids the web server from spawning `Rscript`; artifact files are still read if present. |
| `ARA_ARCHIVE_DIR` | `datos/archive` | Shared artifact root for both binaries. |

The HTTP server no longer shells out to `curl` for any request: geocoding,
Telegram and ingest HTTP calls use one pooled `reqwest::Client`
(`crates/clima-server/src/http.rs`).

## VPS artifact timers

The production reader is the GHCR container; the R fetchers run in a separate
image so the public process stays small. Build the fetcher image once:

```bash
docker build -f scripts/R-geo.Dockerfile -t ara-r-geo:4.6.2 .
```

`scripts/refresh_live_artifacts.sh` writes into `ARA_ARCHIVE_DIR` (default
`/var/lib/ara-alert/archive`) and supports four modes:

| Mode | Cadence | Artifacts |
|---|---|---|
| `goes-live` | 10 min | `goes19_c13_sa_latest.png`, `goes19_glm_latest.json` |
| `goes-products` | 30 min | `goes19_products_latest.json`, `goes19_numeric_latest.json` |
| `nwp` | 6 h | GFS, GEFS and ECMWF latest artifacts; restarts the reader |
| `all` | manual | all of the above |

The systemd units `ara-live-goes.timer`, `ara-live-goes-products.timer` and
`ara-live-nwp.timer` call those modes. The NWP timer runs at **04:45, 10:45,
16:45 and 22:45 UTC** (with up to 5 min of randomized delay). GFS 0.25° f024 is
normally published about four hours after the cycle, so the :45 slot avoids
fetching the previous cycle. GFS, GEFS, WRF-SMN and ECMWF artifacts are merged
only when their `cycle_utc` matches the live GFS cycle: every lead is relative
to its own cycle, so a mismatched source is skipped and reported as degraded
instead of shifting fields in time. ECMWF has a longer latency, so its blend
usually waits for the next matching cycle (see `docs/ECMWF_OPEN_DATA.md`). A
timer run restarts the reader so the new cycle is loaded immediately. The base `rocker/geospatial:4.6.2`
image does not ship `curl`; the products fetcher needs it for the S3 listing,
which is why `scripts/R-geo.Dockerfile` installs `curl` and `netcdf-bin`.
