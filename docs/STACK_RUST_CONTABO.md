# Verified Stack Decision: Rust (+ C++ FFI) on Contabo VPS + Cloudflare Pages/R2

**Status:** Architectural decision record (ADR) — verified against Phase 0 constraints (`2026-12-11`).
**Marginal cost:** USD 0/month (reuses existing Contabo VPS + Cloudflare Free Tier).
**Operational gate:** `shadow_mode: true` remains enforced. Build the **recorder and hindcast** first; do not enable public alerts before passing `G2` in `PLAN_REVIEW.md`.

## 1. Architecture Summary

```mermaid
flowchart LR
  subgraph INGEST["Ingestion & Science (Contabo VPS · systemd)"]
    SNS["AWS SNS Webhook (GOES-19) + Fallback Timer"]
    POLL["Timers: METAR / DMH EMAs / OMBG / PWS / SINARAME"]
    CORE["Rust Engine (tokio + rayon + ndarray + rstar)\nFFI: libnetcdf (Phase 1), eccodes/opencv (later)"]
    DB[("SQLite WAL\n(subscribers/zones, audit)")]
    SNS --> CORE
    POLL --> CORE
    CORE <--> DB
  end

  subgraph EDGE["Distribution (Cloudflare Free Tier · USD 0)"]
    R2["Cloudflare R2\nParquet archive, Zstd CAP feed, textures, FlatGeobuf"]
    PAGES["Cloudflare Pages\nSvelteKit / Svelte 5 + MapLibre + clima-wasm"]
  end

  CORE -->|"S3 API (~4.3k writes/mo)"| R2
  R2 -->|"USD 0 egress + CDN cache"| PAGES
```

| Layer | Choice | Verified Notes & Limits |
|---|---|---|
| **Compute (Backend)** | Existing Contabo VPS + `systemd` | USD 0 marginal cost. Shared CPU/RAM (watch CPU steal; no 24/7 SLA, matching best-effort policy). |
| **Language & Concurrency** | Rust (`tokio`, `axum`, `rayon`, `ndarray`, `rstar`, `sqlx`) + `mimalloc` | Single binary, ~150–400 MB RAM, no GC pauses. Exploration/verification remains in R/Quarto (`SAP.md`). |
| **C++ FFI (Minimal)** | Phase 1: `netcdf` (ABI/GLM) only. Later: `eccodes` (GRIB2), `opencv` (Optical Flow) | **Defer GDAL & OpenCV**: GOES-19 ABI Fixed Grid → EPSG:4326 is ~40 lines of trigonometry in pure Rust; Phase 1 uses rule-based + object tracking. |
| **Build & Reproducibility** | Nix Flakes + GitHub Actions (`ubuntu-latest`) | **Do not compile C++/Rust on Contabo** and note macOS (`aarch64-darwin`) cannot natively build `x86_64-linux` without a Linux builder. Compile in CI and deploy binary/`closure` via `rsync` + `systemctl restart`. |
| **State & Spatial Index** | SQLite (WAL mode) + `rstar` R-Tree in RAM | Replaces PostGIS + Redis. **Privacy (Ley 7593/2025):** never store exact user GPS coordinates; quantise to grid cell/district or evaluate point-in-polygon client-side in WASM. |
| **Object Storage & CDN** | Cloudflare R2 (10 GB, 1M Class A, 10M Class B, USD 0 egress) | Avoids AWS S3 egress risk ($0.09/GB). Every-10-min updates ≈ 4,320 writes/month (< 0.5% of free Class A). |
| **Frontend** | Cloudflare Pages (SvelteKit / Svelte 5 + MapLibre + `clima-wasm`) | Unlimited static bandwidth, 500 builds/month free. |

## 2. Technical Verification & Corrections Applied

1. **Data latency is still the primary bottleneck, not CPU:** GOES-19 ABI Full Disk arrives every **10 minutes** (+1–5 min S3 delivery). Rust cuts processing time from ~15–60 s to < 2 s, which helps, but **cannot create radar or historical archives**.
2. **AWS SNS (`NewGOES19Object`) requires a fallback timer:** SNS is *at-least-once* and needs a public HTTPS endpoint (e.g. Cloudflare Tunnel or Caddy). Keep a **2–5 minute reconciliation timer** for GOES-19, plus scheduled polling for METAR, DMH EMAs (10 min), OMBG (1 h), SINARAME, and PWS.
3. **WebP does NOT support native 16-bit channels:** Standard WebP (lossy and lossless VP8L) is **8-bit per channel RGBA**. For 16-bit scientific fields (e.g., ABI brightness temperature or rain rate), either:
   - quantise to 8-bit with scale/offset metadata,
   - pack 16-bit values into two 8-bit channels (`R = high byte`, `G = low byte`) using lossless WebP, or
   - serve Zstd-compressed binary grids decoded directly in `clima-wasm`.
4. **Wake-low priority (8-D finding):** The Rust engine must ingest and compute **surface pressure tendency (`Δp/Δt`)** across SGAS, OMBG, EMAs, and PWS as a first-class branch alongside GOES-19 ABI/GLM.
5. **Monorepo Cargo Workspace (when Phase 1 code starts):**
   - `clima-core` (pure Rust): CAP v1.2 types, GOES Fixed Grid projection, wake-low/rule logic, point-in-polygon (`geo`), Zstd dictionary codec.
   - `clima-server` (Rust + `netcdf` FFI): SNS/S3 + surface ingester, Parquet/R2 writer, `axum` API, `rstar` + SQLite WAL, notification dispatcher (shadow-logged first).
   - `clima-wasm` (`wasm32-unknown-unknown`): shared geometry, Zstd decompression, and client-side GPS-in-polygon check.

## 3. Phased Execution Alignment

Do **not** build the 50k-user Push fan-out or Optical Flow pipeline first. Follow `ZERO_BUDGET_PLAN.md`:
1. **Weeks 1–2 (Recorder):** Rust binary on Contabo ingesting GOES-19 ABI/GLM, METAR, OMBG, DMH EMAs, and PWS → Parquet on Cloudflare R2 + local SQLite WAL.
2. **Weeks 3–4 (Catalogue):** 2018–2026 event catalogue and baseline reconstruction.
3. **Weeks 5–8 (Rule Engine v0):** Pressure tendency (wake low) + GOES-19 cold-shield/GLM triggers in `clima-core`.
4. **Weeks 9–12 (Hindcast & Shadow):** Verification (`POD ≥ 0.60`, `FAR ≤ 0.30` stratified) before any public Web/Push release.
