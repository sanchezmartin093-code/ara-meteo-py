//! Ára Alert Production Server (Rust + Axum + Rayon + Archive + Live Ingest).
//! Computes South America / Paraguay hourly hazard grids in parallel via Rayon,
//! archives surface + hourly snapshots in `datos/archive/`, and serves `web/dist`.

mod archive;
mod feeds;
mod ingest;
mod notifier;
mod runtime;
mod subscribers;
mod surface;

use archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use axum::{
    extract::{Path, Query},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use clima_core::{
    assess_impacts, compute_hazard_cell, compute_hourly_frame, compute_raudal_risk,
    detect_wake_low, evaluate_alert_rules, raudal_hotspot_weight, soil_moisture_to_antecedent_mm,
    urban_basin_weight, AlertPreferences, BBox, CapAlertPreview, CellInputs, CivilProtectionLevel,
    GridSpec, HazardSeverity, HourlyFrame, RaudalInputs, StationPressureObs, PARAGUAY_GRID_NX,
    PARAGUAY_GRID_NY,
};
use ingest::{
    initial_goes_motion, initial_goes_numeric, initial_live_stations, initial_sources,
    run_ingest_cycle, spawn_ingest_scheduler, GoesMotion, GoesNumeric, SharedGoesMotion,
    SharedGoesNumeric, SharedLiveStations, SharedNwp, SharedPressureHistory, SharedRainHistory,
    SharedSources,
};
use rayon::prelude::*;
use serde::Deserialize;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use surface::{LiveStationsSnapshot, PressureHistory, RainHistory};
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

const FORECAST_HOURS: [u32; 8] = [0, 1, 2, 3, 6, 12, 18, 24];

#[derive(Serialize)]
struct HealthStatus {
    status: &'static str,
    service: &'static str,
    runtime: &'static str,
    shadow_mode: bool,
    kill_switch: bool,
    official_authority: &'static str,
    macro_bbox: BBox,
    paraguay_bbox: BBox,
    wake_low_demo_triggered: bool,
    archive_dir: String,
    archive_entries: usize,
    archive_bytes: u64,
    archive_last_utc: Option<String>,
}

#[derive(Serialize, Clone)]
struct MvpMeta {
    product: &'static str,
    engine: &'static str,
    data_mode: String, // "live_gfs_0p25" | "demo_fallback"
    nwp_source: String,
    generated_utc: String,
    shadow_mode: bool,
    disclaimer: &'static str,
    case_reference: &'static str,
    coverage: &'static str,
    forecast_hours: Vec<u32>,
    grid: GridSpec,
    py_grid: GridSpec,
}

#[derive(Serialize, Clone)]
struct StationInfo {
    id: &'static str,
    name: &'static str,
    lat: f64,
    lon: f64,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    peak_gust_kmh: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_qnh_hpa: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delta_p_hpa_h: Option<f64>,
}

#[derive(Serialize, Clone)]
struct EtaVector {
    id: String,
    origin_label: String,
    lon0: f64,
    lat0: f64,
    lon1: f64,
    lat1: f64,
    eta_label: String,
    /// Motion provenance: `demo`, `nwp`, `obs` or `blend`.
    motion_source: String,
}

#[derive(Serialize, Clone)]
struct MvpPayload {
    meta: MvpMeta,
    stations: Vec<StationInfo>,
    eta_vectors: Vec<EtaVector>,
    frames: BTreeMap<String, HourlyFrame>,
    py_frames: BTreeMap<String, HourlyFrame>,
}

fn build_mvp_payload() -> MvpPayload {
    let spec = GridSpec {
        bbox: [-82.0, -56.0, -34.0, 13.0],
        nx: 96,
        ny: 138,
    };
    let py_spec = GridSpec {
        bbox: [-63.5, -28.5, -53.5, -19.0],
        nx: PARAGUAY_GRID_NX,
        ny: PARAGUAY_GRID_NY,
    };

    let computed: Vec<(String, HourlyFrame, HourlyFrame)> = FORECAST_HOURS
        .par_iter()
        .map(|&h| {
            (
                h.to_string(),
                compute_hourly_frame(&spec, h),
                compute_hourly_frame(&py_spec, h),
            )
        })
        .collect();

    let mut frames = BTreeMap::new();
    let mut py_frames = BTreeMap::new();
    for (k, f_sa, f_py) in computed {
        frames.insert(k.clone(), f_sa);
        py_frames.insert(k, f_py);
    }

    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let stations = vec![
        StationInfo {
            id: "SGAS",
            name: "Silvio Pettirossi (Luque)",
            lat: -25.240,
            lon: -57.519,
            status: "NIL 12h post-peak (caso 2026-12-08)",
            peak_gust_kmh: Some(74.1),
            min_qnh_hpa: Some(998),
            delta_p_hpa_h: Some(-11.79),
        },
        StationInfo {
            id: "OMBG",
            name: "Observatorio San Lorenzo (UNA)",
            lat: -25.335,
            lon: -57.516,
            status: "Estación de archivo activa",
            peak_gust_kmh: None,
            min_qnh_hpa: None,
            delta_p_hpa_h: None,
        },
        StationInfo {
            id: "SGES",
            name: "Guaraní (Ciudad del Este)",
            lat: -25.455,
            lon: -54.843,
            status: "Estación de archivo activa",
            peak_gust_kmh: None,
            min_qnh_hpa: None,
            delta_p_hpa_h: None,
        },
        StationInfo {
            id: "SARP",
            name: "Posadas (AR)",
            lat: -27.386,
            lon: -55.971,
            status: "Ráfaga observada 39 kt",
            peak_gust_kmh: Some(72.2),
            min_qnh_hpa: None,
            delta_p_hpa_h: None,
        },
        StationInfo {
            id: "SARC",
            name: "Corrientes (AR)",
            lat: -27.445,
            lon: -58.762,
            status: "Estación de archivo activa",
            peak_gust_kmh: None,
            min_qnh_hpa: None,
            delta_p_hpa_h: None,
        },
        StationInfo {
            id: "SARE",
            name: "Resistencia (AR)",
            lat: -27.450,
            lon: -59.056,
            status: "Estación de archivo activa",
            peak_gust_kmh: None,
            min_qnh_hpa: None,
            delta_p_hpa_h: None,
        },
    ];

    let eta_vectors = vec![
        EtaVector {
            id: "eta-sare-asu".into(),
            origin_label: "Núcleo SARE → Sur PY (+45 min)".into(),
            lon0: -59.056,
            lat0: -27.450,
            lon1: -57.950,
            lat1: -26.450,
            eta_label: "+45m → Ñeembucú".into(),
            motion_source: "demo".into(),
        },
        EtaVector {
            id: "eta-sgas-cor".into(),
            origin_label: "Núcleo Central → Cordillera (+35 min)".into(),
            lon0: -57.519,
            lat0: -25.240,
            lon1: -56.900,
            lat1: -24.750,
            eta_label: "+35m → Cordillera".into(),
            motion_source: "demo".into(),
        },
    ];

    MvpPayload {
        meta: MvpMeta {
            product: "Ára Alert (Rust + Svelte 5)",
            engine: "clima-server (Rust + Rayon + Archive)",
            data_mode: "demo_fallback".into(),
            nwp_source: "Escenario de demostración (sin GFS cargado)".into(),
            generated_utc: format_epoch_utc(now_sec),
            shadow_mode: true,
            disclaimer: "NO OFICIAL — La autoridad competente en Paraguay es la DMH-DINAC.",
            case_reference: "2026-12-08 (Wake Low / MCS Asunción & Central)",
            coverage: "Paraguay: 17 departamentos + Asunción",
            forecast_hours: FORECAST_HOURS.to_vec(),
            grid: spec,
            py_grid: py_spec,
        },
        stations,
        eta_vectors,
        frames,
        py_frames,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CitizenReport {
    id: String,
    timestamp_utc: String,
    dept_id: String,
    #[serde(default)]
    locality: String,
    hazard: String, // "granizo" | "raudal" | "viento_fuerte" | "tormenta" | "sin_energia" | "arbol_caido"
    #[serde(default = "default_severity")]
    severity: String, // "leve" | "moderado" | "severo"
    /// Raudal-only: estimated water depth in cm. `None` means not reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    water_depth_cm: Option<u8>,
    /// Raudal-only: crossing impassable / vehicle stalled or swept.
    #[serde(default)]
    impassable: bool,
    note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    approx_lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    approx_lon: Option<f64>,
    verified_status: String, // "unverified_eswd_draft" | "accepted_eswd"
    #[serde(default = "default_moderation_status")]
    moderation_status: String, // "pending" | "accepted" | "rejected"
}

fn default_severity() -> String {
    "moderado".into()
}

fn default_moderation_status() -> String {
    "pending".into()
}

#[derive(Deserialize)]
struct NewReportReq {
    dept_id: String,
    #[serde(default)]
    locality: Option<String>,
    hazard: String,
    #[serde(default)]
    severity: Option<String>,
    /// Raudal-only: estimated water depth in cm (0..300).
    #[serde(default)]
    water_depth_cm: Option<u16>,
    /// Raudal-only: crossing impassable / vehicle stalled or swept.
    #[serde(default)]
    impassable: bool,
    note: String,
    #[serde(default)]
    lat: Option<f64>,
    #[serde(default)]
    lon: Option<f64>,
    /// Honeypot field: humans never fill it, simple bots do.
    #[serde(default)]
    website: String,
}

#[derive(Deserialize)]
struct ReportsQuery {
    dept: Option<String>,
    format: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
struct AlertsFeedQuery {
    dept: Option<String>,
    mode: Option<String>,
}

#[derive(Serialize)]
struct ShadowMetrics {
    hits: usize,
    misses: usize,
    false_alarms: usize,
    pod: Option<f64>,
    far: Option<f64>,
    csi: Option<f64>,
}

#[derive(Serialize)]
struct VerificationSummary {
    protocol: &'static str,
    shadow_mode: bool,
    targets: serde_json::Value,
    live_stations_count: usize,
    live_storm_reports: usize,
    wake_low_triggered: bool,
    wake_low_status: String,
    pressure_network_active: usize,
    pressure_network_expected: usize,
    archive_entries_recent: usize,
    citizen_reports_count: usize,
    shadow_metrics: ShadowMetrics,
}

/// Rate-limit + dedup + anti-spam guard for the open citizen-report endpoint.
///
/// The endpoint is intentionally public, so abuse protection is a hard requirement:
/// a flood of fake reports would poison the field-verification layer and the
/// shadow-season archive. Limits are per client IP (behind the reverse proxy) plus
/// a global ceiling, with a short duplicate window for copy/paste spam.
#[derive(Clone)]
struct ReportGuard {
    per_ip: Arc<Mutex<HashMap<String, Vec<u64>>>>,
    global: Arc<Mutex<Vec<u64>>>,
    recent: Arc<Mutex<HashMap<String, u64>>>,
    per_ip_limit: usize,
    per_ip_window_sec: u64,
    global_limit: usize,
    global_window_sec: u64,
    dedup_window_sec: u64,
}

impl ReportGuard {
    fn from_env() -> Self {
        fn num(key: &str, default: usize) -> usize {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v| *v > 0)
                .unwrap_or(default)
        }
        fn secs(key: &str, default: u64) -> u64 {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v| *v > 0)
                .unwrap_or(default)
        }
        Self {
            per_ip: Arc::new(Mutex::new(HashMap::new())),
            global: Arc::new(Mutex::new(Vec::new())),
            recent: Arc::new(Mutex::new(HashMap::new())),
            per_ip_limit: num("ARA_REPORTS_PER_IP", 4),
            per_ip_window_sec: secs("ARA_REPORTS_PER_IP_WINDOW_SEC", 600),
            global_limit: num("ARA_REPORTS_GLOBAL", 60),
            global_window_sec: secs("ARA_REPORTS_GLOBAL_WINDOW_SEC", 60),
            dedup_window_sec: secs("ARA_REPORTS_DEDUP_WINDOW_SEC", 900),
        }
    }

    fn client_ip(headers: &HeaderMap) -> String {
        for name in ["cf-connecting-ip", "x-real-ip", "x-forwarded-for"] {
            if let Some(value) = headers.get(name).and_then(|v| v.to_str().ok()) {
                let first = value.split(',').next().unwrap_or("").trim();
                if !first.is_empty() {
                    return first.to_string();
                }
            }
        }
        "unknown".to_string()
    }

    fn check(&self, ip: &str, now: u64) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
        {
            let mut per_ip = self.per_ip.lock().unwrap_or_else(|e| e.into_inner());
            if per_ip.len() > 4096 {
                per_ip.retain(|_, v| {
                    v.iter()
                        .any(|t| now.saturating_sub(*t) < self.per_ip_window_sec)
                });
            }
            let entry = per_ip.entry(ip.to_string()).or_default();
            entry.retain(|t| now.saturating_sub(*t) < self.per_ip_window_sec);
            if entry.len() >= self.per_ip_limit {
                let oldest = *entry.first().unwrap_or(&now);
                return Err(rate_limited(
                    self.per_ip_window_sec
                        .saturating_sub(now.saturating_sub(oldest)),
                ));
            }
            entry.push(now);
        }

        let mut global = self.global.lock().unwrap_or_else(|e| e.into_inner());
        global.retain(|t| now.saturating_sub(*t) < self.global_window_sec);
        if global.len() >= self.global_limit {
            let oldest = *global.first().unwrap_or(&now);
            return Err(rate_limited(
                self.global_window_sec
                    .saturating_sub(now.saturating_sub(oldest)),
            ));
        }
        global.push(now);
        Ok(())
    }

    fn duplicate_key(
        dept: &str,
        hazard: &str,
        note: &str,
        lat: Option<f64>,
        lon: Option<f64>,
    ) -> String {
        let normalized = note.split_whitespace().collect::<Vec<_>>().join(" ");
        format!(
            "{dept}|{hazard}|{}|{lat:?}|{lon:?}",
            normalized.to_lowercase()
        )
    }

    /// Atomically record a new report key. Returns `false` when the same key is
    /// already inside the dedup window, so concurrent retries cannot both pass.
    fn claim(&self, key: &str, now: u64) -> bool {
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        recent.retain(|_, t| now.saturating_sub(*t) < self.dedup_window_sec);
        if recent.contains_key(key) {
            false
        } else {
            recent.insert(key.to_string(), now);
            true
        }
    }
}

fn rate_limited(retry_after_sec: u64) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(serde_json::json!({
            "ok": false,
            "error": "rate_limited",
            "retry_after_sec": retry_after_sec.max(1),
        })),
    )
}

fn bad_request(error: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "ok": false, "error": error })),
    )
}

/// Static raudal susceptibility grid written by
/// `scripts/build_raudal_susceptibility.R`. Values are 0..1 and `null` outside
/// the Asunción metro window; the sampler treats null as "no static value".
#[derive(Debug, Clone, Deserialize)]
struct RaudalSusceptibility {
    product: String,
    bbox: [f64; 4],
    nx: usize,
    ny: usize,
    weight: Vec<Option<f32>>,
}

impl RaudalSusceptibility {
    fn load(path: &std::path::Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let grid: Self = serde_json::from_slice(&bytes).ok()?;
        if grid.product != "raudal_susceptibility" {
            return None;
        }
        if grid.nx == 0 || grid.ny == 0 || grid.weight.len() != grid.nx * grid.ny {
            return None;
        }
        Some(grid)
    }

    fn at(&self, lon: f64, lat: f64) -> Option<f32> {
        let [w, s, e, n] = self.bbox;
        if !lon.is_finite() || !lat.is_finite() || lon < w || lon > e || lat < s || lat > n {
            return None;
        }
        let dlon = (e - w) / self.nx.max(1) as f64;
        let dlat = (n - s) / self.ny.max(1) as f64;
        let ix = (((lon - w) / dlon).floor() as isize).clamp(0, self.nx as isize - 1) as usize;
        let iy = (((n - lat) / dlat).floor() as isize).clamp(0, self.ny as isize - 1) as usize;
        self.weight
            .get(iy * self.nx + ix)
            .copied()
            .flatten()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    }
}

#[derive(Clone)]
struct AppState {
    payload: Arc<MvpPayload>,
    store: ArchiveStore,
    sources: SharedSources,
    live_stations: SharedLiveStations,
    history: SharedPressureHistory,
    rain_history: SharedRainHistory,
    nwp_data: SharedNwp,
    goes_numeric: SharedGoesNumeric,
    goes_motion: SharedGoesMotion,
    raudal_susceptibility: Option<RaudalSusceptibility>,
    reports: Arc<tokio::sync::RwLock<Vec<CitizenReport>>>,
    reports_guard: ReportGuard,
    reverse_cache: Arc<tokio::sync::RwLock<BTreeMap<String, String>>>,
    alert_tracker: Arc<tokio::sync::RwLock<notifier::AlertStateTracker>>,
    push_subs: Arc<tokio::sync::RwLock<Vec<notifier::WebPushSubscription>>>,
    subs: subscribers::SubscriberStore,
    last_dispatch_sec: Arc<tokio::sync::RwLock<Option<u64>>>,
    last_daily: Arc<tokio::sync::RwLock<BTreeMap<i64, String>>>,
    digest_gate: Arc<tokio::sync::RwLock<notifier::DigestGate>>,
}

async fn health(state: axum::extract::State<AppState>) -> Json<HealthStatus> {
    let sample = vec![
        StationPressureObs {
            station_id: "SGAS".into(),
            lat: -25.240,
            lon: -57.519,
            delta_p_hpa_per_h: -11.79,
            amplitude_hpa: 12.0,
            wind_veer_deg: Some(45.0),
            cold_cloud_top: Some(true),
        },
        StationPressureObs {
            station_id: "OMBG".into(),
            lat: -25.335,
            lon: -57.516,
            delta_p_hpa_per_h: -5.1,
            amplitude_hpa: 9.2,
            wind_veer_deg: Some(50.0),
            cold_cloud_top: Some(true),
        },
    ];
    let stats = state.store.stats().unwrap_or_default();
    Json(HealthStatus {
        status: "ok",
        service: "ara-alert-mvp",
        runtime: "rust-axum-rayon-archive",
        shadow_mode: runtime::shadow_mode(),
        kill_switch: runtime::kill_switch_active(),
        official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
        macro_bbox: BBox::SOUTH_AMERICA_MACRO,
        paraguay_bbox: BBox::PARAGUAY_FOCUS,
        wake_low_demo_triggered: detect_wake_low(&sample, sample.len()).triggered(),
        archive_dir: state.store.root.display().to_string(),
        archive_entries: stats.entries,
        archive_bytes: stats.bytes,
        archive_last_utc: stats.last_utc,
    })
}

async fn get_verification_report() -> axum::response::Response {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("ARA_VERIFICATION_REPORT") {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(dir) = std::env::var("ARA_WEB_DIR") {
        candidates.push(PathBuf::from(dir).join("data/verification_report.json"));
    }
    candidates.push(PathBuf::from("web/public/data/verification_report.json"));
    candidates.push(PathBuf::from("web/dist/data/verification_report.json"));
    candidates.push(PathBuf::from("datos/outputs/verification_report.json"));

    for path in candidates {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            return (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                bytes,
            )
                .into_response();
        }
    }

    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        br#"{"status":"pending","note":"No verification report published yet."}"#.to_vec(),
    )
        .into_response()
}

async fn build_live_mvp(state: &AppState) -> MvpPayload {
    let mut out = (*state.payload).clone();
    let nwp_guard = state.nwp_data.read().await;
    if let Some(ref gfs) = *nwp_guard {
        out.meta.data_mode = if gfs.source.contains("GEFS") {
            "live_gfs_gefs".into()
        } else {
            "live_gfs_0p25".into()
        };
        out.meta.nwp_source = format!("{} · Ciclo {}", gfs.source, gfs.cycle_utc);
        out.meta.generated_utc = gfs.cycle_utc.clone();
        out.meta.grid = gfs.grid.clone();
        out.meta.py_grid = gfs.py_grid.clone();
        out.frames = gfs.frames.clone();
        out.py_frames = gfs.py_frames.clone();
    }
    drop(nwp_guard);

    // Recompute the hazard fields from the physical NWP arrays with the same
    // `compute_hazard_cell` used by the core engine. This closes the previous
    // gap where the live path only used GFS linear indices.
    let station_obs = state.live_stations.read().await.stations.clone();
    let goes_guard = state.goes_numeric.read().await;
    recompute_live_hazards_with_stations(
        &mut out.frames,
        &out.meta.grid,
        goes_guard.as_ref(),
        Some(&station_obs),
        state.raudal_susceptibility.as_ref(),
    );
    recompute_live_hazards_with_stations(
        &mut out.py_frames,
        &out.meta.py_grid,
        goes_guard.as_ref(),
        Some(&station_obs),
        state.raudal_susceptibility.as_ref(),
    );
    drop(goes_guard);

    let live = state.live_stations.read().await;
    if live.n_stations > 0 {
        // 1. Live ETA vectors from active storm stations. The displacement is
        //    derived from the GFS Corfidi vector at the station (+1 h frame,
        //    then +0 h) and only falls back to the observed-wind proxy when no
        //    NWP motion is available. At the +60 min lead it is blended with
        //    the GOES optical-flow observation (w_obs = 0.5, NOWCAST_MOTION.md
        //    §2.3); without a fresh optical vector the NWP motion is used
        //    unchanged. Stations with calm or missing motion are omitted
        //    instead of receiving an invented vector.
        let mut dyn_vecs = Vec::new();
        let motion_guard = state.goes_motion.read().await;
        let obs_motion = motion_guard.as_ref().and_then(GoesMotion::vector_kmh);
        let w_obs = obs_weight(ETA_LEAD_MIN);
        for st in live.stations.iter().filter(|s| s.severity == "storm") {
            if dyn_vecs.len() >= 5 {
                break;
            }
            let nwp_motion = station_eta_motion(&out.py_frames, &out.meta.py_grid, st);
            let Some(((u_kmh, v_kmh), motion_source)) = blend_motion(nwp_motion, obs_motion, w_obs)
            else {
                continue;
            };
            let Some((lon1, lat1)) = project_motion(
                st.lon,
                st.lat,
                u_kmh,
                v_kmh,
                ETA_LEAD_MIN,
                ETA_MAX_DISPLACEMENT_DEG,
            ) else {
                continue;
            };
            let speed_kmh = u_kmh.hypot(v_kmh);
            let dir_to_deg = bearing_to_deg(u_kmh, v_kmh);
            let dir_from_deg = (dir_to_deg + 180.0) % 360.0;
            dyn_vecs.push(EtaVector {
                id: format!("eta-{}", st.id),
                origin_label: format!(
                    "{} · {} · vector {:.0}°→{:.0}° · {}",
                    st.id,
                    st.wx.as_deref().unwrap_or("Tormenta"),
                    dir_from_deg,
                    dir_to_deg,
                    motion_source
                ),
                lon0: st.lon,
                lat0: st.lat,
                lon1,
                lat1,
                eta_label: format!(
                    "+{:.0}m · {:.0} km/h → {}",
                    ETA_LEAD_MIN,
                    speed_kmh,
                    cardinal(dir_to_deg)
                ),
                motion_source: motion_source.into(),
            });
        }
        drop(motion_guard);
        if !dyn_vecs.is_empty() {
            out.eta_vectors = dyn_vecs;
        }

        // 2. Assimilate live storm/rain stations into +0h and +1h frames
        let active_obs: Vec<_> = live
            .stations
            .iter()
            .filter(|st| st.severity == "storm" || st.severity == "rain")
            .collect();

        if !active_obs.is_empty() {
            // Assimilate into macro SA grid (~120 km Gaussian, 300 km cutoff).
            // The optical-flow vector (if fresh) is blended 50/50 with the
            // Corfidi/station steering at +1 h only; +0 h is never displaced.
            assimilate_grid(
                &mut out.frames,
                &out.meta.grid,
                &active_obs,
                120.0,
                300.0,
                obs_motion,
            );
            // Finer ~35 km local radius into the high-res Paraguay grid
            assimilate_grid(
                &mut out.py_frames,
                &out.meta.py_grid,
                &active_obs,
                35.0,
                100.0,
                obs_motion,
            );
        }
    }
    out
}

async fn get_mvp(state: axum::extract::State<AppState>) -> Json<MvpPayload> {
    Json(build_live_mvp(&state).await)
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn etag_for(body: &str) -> String {
    let digest = Sha256::digest(body.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Conditional GET for public feeds: stable ETag + short cache, 304 on match.
fn feed_response(
    headers: &HeaderMap,
    body: String,
    content_type: &'static str,
) -> axum::response::Response {
    use axum::body::Body;
    let etag = etag_for(&body);
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(',').any(|candidate| candidate.trim() == etag))
        .unwrap_or(false);
    let builder = axum::http::Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ETAG, etag)
        .header(
            header::CACHE_CONTROL,
            "public, max-age=60, stale-while-revalidate=120",
        );
    if not_modified {
        builder
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NOT_MODIFIED.into_response())
    } else {
        builder
            .status(StatusCode::OK)
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
    }
}

async fn get_alerts_json(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AlertsFeedQuery>,
) -> axum::response::Response {
    let mvp = build_live_mvp(&state).await;
    let feed = feeds::build_alerts_json(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        &mvp.meta.generated_utc,
        current_epoch_secs(),
        q.dept.as_deref(),
    );
    let body = serde_json::to_string(&feed).unwrap_or_else(|_| "{}".into());
    feed_response(&headers, body, "application/json; charset=utf-8")
}

async fn get_alerts_cap_xml(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AlertsFeedQuery>,
) -> axum::response::Response {
    let mvp = build_live_mvp(&state).await;
    let xml = feeds::build_alerts_cap_xml(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        current_epoch_secs(),
        q.dept.as_deref(),
        q.mode.as_deref() == Some("cb"),
    );
    feed_response(&headers, xml, "application/cap+xml; charset=utf-8")
}

async fn get_alerts_rss(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AlertsFeedQuery>,
) -> axum::response::Response {
    let mvp = build_live_mvp(&state).await;
    let rss = feeds::build_alerts_rss(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        current_epoch_secs(),
        q.dept.as_deref(),
    );
    feed_response(&headers, rss, "application/rss+xml; charset=utf-8")
}

fn value_at(v: &Option<Vec<f32>>, i: usize) -> Option<f32> {
    v.as_ref().and_then(|a| a.get(i)).copied()
}

/// Sampler for optional arrays that can carry per-cell `null` (e.g. GFS soil
/// moisture over masked/water cells). A null or non-finite cell is "no data",
/// never zero.
fn opt_value_at(v: &Option<Vec<Option<f32>>>, i: usize) -> Option<f32> {
    v.as_ref()
        .and_then(|a| a.get(i))
        .copied()
        .flatten()
        .filter(|x| x.is_finite())
}

fn int_at(v: &Option<Vec<i32>>, i: usize) -> Option<i32> {
    v.as_ref().and_then(|a| a.get(i)).copied()
}

/// Nearest-cell index of `(lon, lat)` on the GOES numeric grid, row-major
/// north -> south (docs/GOES_PRODUCTS.md §5.4). `None` outside the bbox or on
/// a degenerate grid.
fn goes_grid_index(g: &GoesNumeric, lon: f64, lat: f64) -> Option<usize> {
    if g.nx == 0 || g.ny == 0 || !lon.is_finite() || !lat.is_finite() {
        return None;
    }
    let [w, s, e, n] = g.bbox;
    if lon < w || lon > e || lat < s || lat > n {
        return None;
    }
    let dlon = (e - w) / (g.nx - 1).max(1) as f64;
    let dlat = (n - s) / (g.ny - 1).max(1) as f64;
    let ix = (((lon - w) / dlon).round() as isize).clamp(0, g.nx as isize - 1) as usize;
    let iy = (((n - lat) / dlat).round() as isize).clamp(0, g.ny as isize - 1) as usize;
    Some(iy * g.nx + ix)
}

/// Sample one flat GOES numeric array at `(lon, lat)`. Length mismatches with
/// the declared grid, `null` cells and non-finite values are all "no data".
fn goes_field_at(g: &GoesNumeric, field: &[Option<f32>], lon: f64, lat: f64) -> Option<f32> {
    if field.len() != g.nx * g.ny {
        return None;
    }
    let i = goes_grid_index(g, lon, lat)?;
    field.get(i).copied().flatten().filter(|v| v.is_finite())
}

/// GOES-19 C13 brightness temperature in kelvin (the file stores degrees C).
fn goes_bt_at(goes: Option<&GoesNumeric>, lon: f64, lat: f64) -> Option<f32> {
    let g = goes?;
    goes_field_at(g, &g.bt_c13_c, lon, lat).map(|v| v + 273.15)
}

/// Nearest station with a 24 h rain total within `radius_km`. The station value
/// is an observed antecedent; it is combined with the model soil estimate by
/// taking the larger of the two, never by averaging incompatible quantities.
fn station_antecedent_mm(
    stations: Option<&[surface::LiveStation]>,
    lon: f64,
    lat: f64,
    radius_km: f64,
) -> Option<f32> {
    let stations = stations?;
    let mut best: Option<(f64, f64)> = None;
    for st in stations {
        let Some(rain) = st.rain_24h_mm else {
            continue;
        };
        if !rain.is_finite() || rain < 0.0 {
            continue;
        }
        let dx = (lon - st.lon) * lat.to_radians().cos() * 111.32;
        let dy = (lat - st.lat) * 110.57;
        let d = (dx * dx + dy * dy).sqrt();
        if d <= radius_km && best.map_or(true, |(best_d, _)| d < best_d) {
            best = Some((d, rain));
        }
    }
    best.map(|(_, rain)| rain as f32)
}

fn recompute_live_hazards(
    frames: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    goes: Option<&GoesNumeric>,
) {
    recompute_live_hazards_with_stations(frames, grid, goes, None, None);
}

fn recompute_live_hazards_with_stations(
    frames: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    goes: Option<&GoesNumeric>,
    stations: Option<&[surface::LiveStation]>,
    susceptibility: Option<&RaudalSusceptibility>,
) {
    let [w, s, e, n] = grid.bbox;
    let nx = grid.nx;
    let ny = grid.ny;
    if nx == 0 || ny == 0 {
        return;
    }
    let dlon = (e - w) / (nx - 1).max(1) as f64;
    let dlat = (n - s) / (ny - 1).max(1) as f64;
    let total = nx * ny;

    for frame in frames.values_mut() {
        let Some(cape) = frame.cape_jkg.as_ref() else {
            continue;
        };
        if cape.len() != total {
            continue;
        }
        let has_ensemble_rain = frame
            .ens_rain_1mm
            .as_ref()
            .map(|v| v.len() == total)
            .unwrap_or(false);
        let has_ensemble_gust = frame
            .ens_gust_70kmh
            .as_ref()
            .map(|v| v.len() == total)
            .unwrap_or(false);
        let has_ensemble_rain15 = frame
            .ens_rain_15mm
            .as_ref()
            .map(|v| v.len() == total)
            .unwrap_or(false);

        for i in 0..total {
            let iy = i / nx;
            let ix = i % nx;
            let lat = n - (iy as f64) * dlat;
            let lon = w + (ix as f64) * dlon;
            let rain1 = value_at(&frame.ens_rain_1mm, i)
                .unwrap_or_else(|| frame.rain.get(i).copied().unwrap_or(0) as f32 / 100.0);
            let rain15 = value_at(&frame.ens_rain_15mm, i)
                .unwrap_or_else(|| frame.flash_flood.get(i).copied().unwrap_or(0) as f32 / 100.0);
            let rain30 = value_at(&frame.ens_rain_30mm, i).unwrap_or(0.0);
            let gust = value_at(&frame.ens_gust_70kmh, i)
                .unwrap_or_else(|| frame.wind_gust.get(i).copied().unwrap_or(0) as f32 / 100.0);
            // Antecedent wetness: GFS top-layer volumetric soil moisture
            // converted to a 0-60 mm equivalent. It is a model state, not a
            // rain-gauge accumulation, but it replaces the previous hard-coded
            // 0.0 that capped the raudal index at 0.35.
            let soil_mm = opt_value_at(&frame.soil_moisture_0_10cm, i)
                .map(soil_moisture_to_antecedent_mm)
                .unwrap_or(0.0);
            // Observed 24 h station rain, when a station is within 60 km. Use
            // the larger of the observed and model-soil estimates; they are
            // different quantities and must not be averaged.
            let antecedent_mm = station_antecedent_mm(stations, lon, lat, 60.0)
                .map(|rain| rain.max(soil_mm))
                .unwrap_or(soil_mm);
            // Static DEM/WorldCover susceptibility, when present for this cell,
            // is the metro baseline. The six known hotspots keep a 1.0 floor so
            // a coarse built-up fraction cannot lower a documented crossing.
            // Outside the static window, fall back to the legacy urban weight.
            let urban_w = susceptibility
                .and_then(|s| s.at(lon, lat))
                .map(|static_w| static_w.max(raudal_hotspot_weight(lon, lat) as f32))
                .unwrap_or_else(|| urban_basin_weight(lon, lat) as f32);
            let mut haz = compute_hazard_cell(CellInputs {
                ens_rain_1mm: rain1,
                ens_rain_15mm: rain15,
                mucape_j_kg: int_at(&frame.cape_jkg, i).unwrap_or(0) as f32,
                cin_j_kg: int_at(&frame.cin_jkg, i).unwrap_or(0) as f32,
                shear_0_6km_ms: value_at(&frame.shear_0_6km_ms, i).unwrap_or(0.0),
                freezing_level_m: value_at(&frame.freezing_level_m, i).unwrap_or(4000.0),
                lapse_700_500_c_km: value_at(&frame.lapse_700_500_c_km, i).unwrap_or(6.0),
                antecedent_rain_24h_mm: antecedent_mm,
                urban_basin_weight: urban_w,
                ens_gust_70kmh: gust,
                goes_bt_k: goes_bt_at(goes, lon, lat),
                // GLM flash density (flashes / 10 min / cell) is emitted by the
                // GOES numeric grid only when that field exists. A missing or
                // empty array samples as `None`, which `compute_hazard_cell`
                // treats as "no lightning evidence" (it also requires a BT,
                // so lightning alone never fabricates a storm boost).
                glm_flashes: goes.and_then(|g| goes_field_at(g, &g.glm_flash_density, lon, lat)),
                // GOES BTD/cooling sampled on the same nearest-cell grid as the
                // BT. Missing cells fall back to the neutral 0.0 documented in
                // `CellInputs`; the cooling grid is on the apparent frame, so
                // this is an evidence sample, not a colocated retrieval.
                btd_c08_c13_k: goes
                    .and_then(|g| goes_field_at(g, &g.btd_c08_c13_k, lon, lat))
                    .unwrap_or(0.0),
                btd_c13_c15_k: goes
                    .and_then(|g| goes_field_at(g, &g.btd_c13_c15_k, lon, lat))
                    .unwrap_or(0.0),
                cooling_k_per_min: goes
                    .and_then(|g| goes_field_at(g, &g.cooling_k_per_min, lon, lat))
                    .unwrap_or(0.0),
            });
            // The generic `compute_hazard_cell` has no P30 field; the live
            // server extends the raudal branch with the GEFS P30 fraction.
            haz.flash_flood_risk = compute_raudal_risk(RaudalInputs {
                ens_rain_15mm: rain15,
                ens_rain_30mm: rain30,
                antecedent_rain_24h_mm: antecedent_mm,
                urban_basin_weight: urban_w,
                wrf_rain_mmh: value_at(&frame.wrf_rain_mmh, i).unwrap_or(0.0),
            });
            frame.storm[i] = (haz.storm_prob * 100.0).round() as u8;
            frame.hail_proxy[i] = (haz.hail_proxy * 100.0).round() as u8;
            if has_ensemble_rain {
                frame.rain[i] = (haz.rain_prob * 100.0).round() as u8;
            }
            if has_ensemble_gust {
                frame.wind_gust[i] = (haz.wind_gust_prob * 100.0).round() as u8;
            }
            if has_ensemble_rain15 {
                frame.flash_flood[i] = (haz.flash_flood_risk * 100.0).round() as u8;
            }
        }
    }
}

/// Lead time (minutes) of the public ETA vectors.
const ETA_LEAD_MIN: f64 = 60.0;
/// Upper bound on an ETA displacement (degrees) so a bad vector cannot send a
/// marker across the map.
const ETA_MAX_DISPLACEMENT_DEG: f64 = 1.2;
/// Speeds below this threshold (km/h) are treated as calm: no vector is drawn.
const ETA_MIN_MOTION_KMH: f64 = 0.1;

fn station_motion_kmh(st: &surface::LiveStation) -> (f64, f64) {
    // Meteorological direction is "from"; convert to a motion vector.
    let Some(dir) = st.wind_dir_deg else {
        return (0.0, 0.0);
    };
    let speed = st.wind_kmh.unwrap_or(0.0).clamp(0.0, 80.0);
    let rad = dir.to_radians();
    (-speed * rad.sin(), -speed * rad.cos())
}

fn corfidi_at(frame: &HourlyFrame, grid: &GridSpec, lon: f64, lat: f64) -> Option<(f64, f64)> {
    let u = frame.corfidi_u.as_ref()?;
    let v = frame.corfidi_v.as_ref()?;
    let [w, s, e, n] = grid.bbox;
    let nx = grid.nx;
    let ny = grid.ny;
    if nx == 0 || ny == 0 || u.len() != nx * ny || v.len() != nx * ny {
        return None;
    }
    let dlon = (e - w) / (nx - 1).max(1) as f64;
    let dlat = (n - s) / (ny - 1).max(1) as f64;
    let ix = (((lon - w) / dlon).round() as isize).clamp(0, nx as isize - 1) as usize;
    let iy = (((n - lat) / dlat).round() as isize).clamp(0, ny as isize - 1) as usize;
    let i = iy * nx + ix;
    let (a, b) = (*u.get(i)?, *v.get(i)?);
    if a.is_finite() && b.is_finite() {
        Some((a as f64 * 3.6, b as f64 * 3.6))
    } else {
        None
    }
}

/// Filter a motion vector so only a finite, non-calm (km/h) vector survives.
fn usable_motion(u_kmh: f64, v_kmh: f64) -> Option<(f64, f64)> {
    if u_kmh.is_finite() && v_kmh.is_finite() && u_kmh.hypot(v_kmh) >= ETA_MIN_MOTION_KMH {
        Some((u_kmh, v_kmh))
    } else {
        None
    }
}

/// Motion vector (km/h, east/north) for a storm station at the ETA lead time.
///
/// Prefers the GFS Corfidi field sampled at the station in the +1 h frame,
/// then the +0 h frame, and only then the observed-wind proxy. Returns `None`
/// when every source is missing, non-finite or calm, so the caller can omit the
/// station instead of drawing a default vector.
fn station_eta_motion(
    frames: &BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    st: &surface::LiveStation,
) -> Option<(f64, f64)> {
    for h_key in ["1", "0"] {
        if let Some((u, v)) = frames
            .get(h_key)
            .and_then(|frame| corfidi_at(frame, grid, st.lon, st.lat))
            .and_then(|(u, v)| usable_motion(u, v))
        {
            return Some((u, v));
        }
    }
    let (u, v) = station_motion_kmh(st);
    usable_motion(u, v)
}

/// Observed-motion weight for a lead time, following the pre-registered
/// piecewise-linear curve in `docs/NOWCAST_MOTION.md` §2.3: 1.0 at +0 min,
/// 0.5 at +60 min, 0.0 at +180 min. Clamped outside that window. The curve is
/// a design choice, not a calibrated result.
fn obs_weight(lead_min: f64) -> f64 {
    if !lead_min.is_finite() {
        return 0.0;
    }
    if lead_min <= 0.0 {
        1.0
    } else if lead_min >= 180.0 {
        0.0
    } else if lead_min <= 60.0 {
        1.0 - 0.5 * (lead_min / 60.0)
    } else {
        0.5 * (1.0 - (lead_min - 60.0) / 120.0)
    }
}

/// Blend an NWP/Corfidi steering vector with the GOES optical-flow observation.
///
/// `V = (1 - w) * V_nwp + w * V_obs`, computed in vector space so the two
/// components can oppose. Returns the vector plus its provenance label
/// (`"nwp"`, `"obs"` or `"blend"`). When there is no finite/non-calm
/// observation the NWP vector is returned unchanged; when there is no NWP
/// vector only a positively weighted observation is used.
fn blend_motion(
    nwp: Option<(f64, f64)>,
    obs: Option<(f64, f64)>,
    w_obs: f64,
) -> Option<((f64, f64), &'static str)> {
    let w = if w_obs.is_finite() {
        w_obs.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nwp = nwp.and_then(|(u, v)| usable_motion(u, v));
    let obs = obs.and_then(|(u, v)| usable_motion(u, v));

    match (nwp, obs) {
        (Some((nu, nv)), Some((ou, ov))) if w > 0.0 => {
            let u = (1.0 - w) * nu + w * ou;
            let v = (1.0 - w) * nv + w * ov;
            // Two opposing vectors can cancel to calm; keep the NWP steering
            // rather than emitting a zero-length ETA.
            if let Some(motion) = usable_motion(u, v) {
                Some((motion, if w >= 1.0 { "obs" } else { "blend" }))
            } else {
                Some(((nu, nv), "nwp"))
            }
        }
        (Some(motion), _) => Some((motion, "nwp")),
        (None, Some(motion)) if w > 0.0 => Some((motion, "obs")),
        _ => None,
    }
}

/// Destination `(lon, lat)` after `lead_min` minutes of uniform motion.
///
/// Uses the local equirectangular constants shared with the assimilation code
/// (`111.32 * cos(lat)` km per degree of longitude, `110.57` km per degree of
/// latitude) with `cos(lat)` clamped to 0.2. The total displacement is capped
/// at `max_deg` degrees while preserving the bearing.
fn project_motion(
    lon0: f64,
    lat0: f64,
    u_kmh: f64,
    v_kmh: f64,
    lead_min: f64,
    max_deg: f64,
) -> Option<(f64, f64)> {
    if !lon0.is_finite() || !lat0.is_finite() || !(-90.0..=90.0).contains(&lat0) {
        return None;
    }
    if lead_min <= 0.0 {
        return None;
    }
    let (u_kmh, v_kmh) = usable_motion(u_kmh, v_kmh)?;
    let hours = lead_min / 60.0;
    let mut dlon = u_kmh * hours / (111.32 * lat0.to_radians().cos().max(0.2));
    let mut dlat = v_kmh * hours / 110.57;
    let displacement = dlon.hypot(dlat);
    if max_deg > 0.0 && displacement > max_deg {
        let scale = max_deg / displacement;
        dlon *= scale;
        dlat *= scale;
    }
    let lon1 = lon0 + dlon;
    let lat1 = (lat0 + dlat).clamp(-90.0, 90.0);
    if lon1.is_finite() && lat1.is_finite() {
        Some((lon1, lat1))
    } else {
        None
    }
}

/// Bearing (degrees clockwise from north) the motion vector points toward.
fn bearing_to_deg(u_kmh: f64, v_kmh: f64) -> f64 {
    let deg = u_kmh.atan2(v_kmh).to_degrees();
    (deg + 360.0) % 360.0
}

/// Approximate 8-point compass label for a bearing in degrees.
fn cardinal(dir_to_deg: f64) -> &'static str {
    const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    let idx = ((dir_to_deg / 45.0).round() as i64).rem_euclid(8);
    NAMES[idx as usize]
}

/// Weight of the optical-flow observation when the `+1 h` grid assimilation
/// blends it with the Corfidi/station steering vector. It is the same curve the
/// public ETA vectors use at +60 min (`obs_weight(60) = 0.5`,
/// docs/NOWCAST_MOTION.md §2.3), so the two paths cannot drift apart.
const ASSIM_OBS_WEIGHT: f64 = 0.5;

/// Motion vector (km/h, east/north) that displaces a live station's influence
/// in [`assimilate_grid`], plus an internal provenance label.
///
/// `+0 h` is never moved: the Corfidi/station steering vector is returned
/// unchanged. At `+1 h` the GOES optical-flow observation, when usable, is
/// blended in vector space:
///
/// ```text
/// V = (1 - w) * V_steering + w * V_obs,   w = ASSIM_OBS_WEIGHT = 0.5
/// ```
///
/// Without a usable observation the steering vector is used unchanged; without
/// a usable steering vector (missing Corfidi field and calm anemometer) only
/// the optical vector is used. Calm or non-finite vectors are not observations
/// and never enter the blend. Labels: `"steering"`, `"blend"`, `"obs"`,
/// `"calm"` (only when neither source is usable).
fn assimilation_motion(
    steering_kmh: (f64, f64),
    obs_kmh: Option<(f64, f64)>,
    lead_h: f64,
) -> ((f64, f64), &'static str) {
    // +0 h is not moved; this also keeps the previous behaviour for the
    // assimilation frame that has no lead time.
    if lead_h < 1.0 {
        return (steering_kmh, "steering");
    }
    let steering = usable_motion(steering_kmh.0, steering_kmh.1);
    let obs = obs_kmh.and_then(|(u, v)| usable_motion(u, v));
    match (steering, obs) {
        (Some((nu, nv)), Some((ou, ov))) => {
            let u = (1.0 - ASSIM_OBS_WEIGHT) * nu + ASSIM_OBS_WEIGHT * ou;
            let v = (1.0 - ASSIM_OBS_WEIGHT) * nv + ASSIM_OBS_WEIGHT * ov;
            if usable_motion(u, v).is_some() {
                ((u, v), "blend")
            } else {
                // Two opposing vectors can cancel to calm; keep the steering
                // vector rather than anchoring the whole cell on the station.
                ((nu, nv), "steering")
            }
        }
        (Some(motion), None) => (motion, "steering"),
        (None, Some(motion)) => (motion, "obs"),
        (None, None) => (steering_kmh, "calm"),
    }
}

fn assimilate_grid(
    frames_map: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    active_obs: &[&surface::LiveStation],
    sigma_km: f64,
    cutoff_km: f64,
    obs_motion: Option<(f64, f64)>,
) {
    let [w, s, e, n] = grid.bbox;
    let nx = grid.nx;
    let ny = grid.ny;
    let dlon = (e - w) / (nx - 1) as f64;
    let dlat = (n - s) / (ny - 1) as f64;

    for h_key in ["0", "1"] {
        let Some(frame) = frames_map.get_mut(h_key) else {
            continue;
        };
        let lead_h = h_key.parse::<f64>().unwrap_or(0.0);
        let station_motions: Vec<(f64, f64)> = active_obs
            .iter()
            .map(|st| {
                // Steering vector: GFS Corfidi at the station when present,
                // otherwise the observed-wind proxy. At +1 h it is blended
                // with the optical-flow observation (see
                // `assimilation_motion`); the origin label is internal only.
                let steering = corfidi_at(frame, grid, st.lon, st.lat)
                    .unwrap_or_else(|| station_motion_kmh(st));
                let ((u, v), _origin) = assimilation_motion(steering, obs_motion, lead_h);
                (u, v)
            })
            .collect();
        // A 0.75 steering factor keeps a surface gust from moving the whole
        // cell at anemometer speed.
        let steering = 0.75 * lead_h;

        for iy in 0..ny {
            let lat = n - (iy as f64) * dlat;
            let cos_lat = lat.to_radians().cos().max(0.2);
            for ix in 0..nx {
                let lon = w + (ix as f64) * dlon;
                let idx = iy * nx + ix;
                for (si, st) in active_obs.iter().enumerate() {
                    let (u_kmh, v_kmh) = station_motions[si];
                    let st_lat = st.lat + (v_kmh * steering) / 110.57;
                    let st_lon = st.lon + (u_kmh * steering) / (111.32 * cos_lat);
                    let dx_km = (lon - st_lon) * 111.32 * cos_lat;
                    let dy_km = (lat - st_lat) * 110.57;
                    let d_km = dx_km.hypot(dy_km);
                    if d_km >= cutoff_km {
                        continue;
                    }
                    let weight = (-0.5 * (d_km / sigma_km).powi(2)).exp();
                    if st.severity == "storm" || st.severity == "rain" {
                        let (storm_target, rain_target) = if st.severity == "storm" {
                            (96.0, 92.0)
                        } else {
                            (72.0, 78.0)
                        };
                        frame.storm[idx] = frame.storm[idx].max(
                            (frame.storm[idx] as f64 * (1.0 - weight) + storm_target * weight)
                                .round() as u8,
                        );
                        frame.rain[idx] = frame.rain[idx].max(
                            (frame.rain[idx] as f64 * (1.0 - weight) + rain_target * weight).round()
                                as u8,
                        );
                    } else if st.severity == "normal" && st.precip_mm.unwrap_or(0.0) <= 0.0 {
                        // Negative assimilation: a dry station inside a falsely
                        // alarmed NWP cell must be allowed to reduce it.
                        let factor = (1.0 - 0.35 * weight).clamp(0.0, 1.0);
                        frame.storm[idx] = (frame.storm[idx] as f64 * factor).round() as u8;
                        frame.rain[idx] = (frame.rain[idx] as f64 * factor).round() as u8;
                    }
                }
            }
        }
    }
}

async fn get_sources(state: axum::extract::State<AppState>) -> Json<Vec<ingest::SourceStatus>> {
    let guard = state.sources.read().await;
    Json(guard.values().cloned().collect())
}

async fn get_archive(state: axum::extract::State<AppState>) -> Json<Vec<serde_json::Value>> {
    Json(state.store.list_recent(25))
}

async fn get_archive_verify(
    state: axum::extract::State<AppState>,
) -> Json<archive::ArchiveVerification> {
    Json(state.store.verify().unwrap_or_default())
}

async fn get_live_stations(state: axum::extract::State<AppState>) -> Json<LiveStationsSnapshot> {
    let guard = state.live_stations.read().await;
    Json(guard.clone())
}

async fn trigger_ingest(state: axum::extract::State<AppState>) -> Json<Vec<ingest::SourceStatus>> {
    run_ingest_cycle(
        &state.store,
        &state.sources,
        &state.live_stations,
        &state.history,
        &state.rain_history,
    )
    .await;
    let guard = state.sources.read().await;
    Json(guard.values().cloned().collect())
}

#[derive(Deserialize)]
struct PreviewQuery {
    dept_name: Option<String>,
    wind_pct: Option<u8>,
    rain_pct: Option<u8>,
    raudal_pct: Option<u8>,
    eta_window: Option<String>,
    local_hour: Option<u8>,
    min_wind_pct: Option<u8>,
    min_rain_pct: Option<u8>,
    min_raudal_pct: Option<u8>,
    quiet_start_h: Option<u8>,
    quiet_end_h: Option<u8>,
}

async fn preview_alert(Query(q): Query<PreviewQuery>) -> Json<CapAlertPreview> {
    let prefs = AlertPreferences {
        dept_id: "CEN".into(),
        min_wind_pct: q.min_wind_pct.unwrap_or(70),
        min_rain_pct: q.min_rain_pct.unwrap_or(75),
        min_raudal_pct: q.min_raudal_pct.unwrap_or(60),
        quiet_start_h: q.quiet_start_h.unwrap_or(23),
        quiet_end_h: q.quiet_end_h.unwrap_or(6),
        max_per_day: 4,
    };
    let preview = evaluate_alert_rules(
        q.dept_name.as_deref().unwrap_or("Central"),
        q.wind_pct.unwrap_or(84),
        q.rain_pct.unwrap_or(91),
        q.raudal_pct.unwrap_or(48),
        q.eta_window.as_deref().unwrap_or("+0h · Ahora"),
        q.local_hour.unwrap_or(18),
        0,
        60,
        &prefs,
    );
    Json(preview)
}

#[derive(Deserialize, Serialize)]
struct ShadowSubscribeReq {
    dept_id: String,
    channel: String, // "web_push_shadow" | "web_push" | "telegram_shadow"
    min_wind_pct: u8,
    min_rain_pct: u8,
    min_raudal_pct: u8,
    quiet_start_h: u8,
    quiet_end_h: u8,
    #[serde(default)]
    push_subscription: Option<notifier::WebPushSubscription>,
}

#[derive(Serialize)]
struct ShadowSubscribeRes {
    saved: bool,
    push_registered: bool,
    shadow_mode: bool,
    note: &'static str,
}

async fn subscribe_shadow(
    state: axum::extract::State<AppState>,
    Json(req): Json<ShadowSubscribeReq>,
) -> Json<ShadowSubscribeRes> {
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let live = build_live_mvp(&state).await;
    if !live.meta.data_mode.starts_with("live_gfs") {
        return Json(ShadowSubscribeRes {
            saved: false,
            push_registered: false,
            shadow_mode: true,
            note: "Datos demo: suscripciones deshabilitadas hasta que haya GFS live.",
        });
    }
    let dept_id = subscribers::normalize_dept(&req.dept_id).unwrap_or_else(|| "CEN".into());

    let mut push_registered = false;
    if let Some(ref sub) = req.push_subscription {
        // Reject junk endpoints early: Web Push services are always HTTPS and bounded in size.
        let valid_endpoint = sub.endpoint.starts_with("https://") && sub.endpoint.len() <= 2048;
        if valid_endpoint && !sub.keys.p256dh.trim().is_empty() && !sub.keys.auth.trim().is_empty()
        {
            // Map optional threshold sliders onto hazard filters; zero keeps all.
            let mut hazards = Vec::new();
            if req.min_wind_pct > 0 {
                hazards.push("severe_wind".to_string());
            }
            if req.min_rain_pct > 0 || req.min_raudal_pct > 0 {
                hazards.push("torrential_rain".to_string());
            }
            let subscriber = subscribers::PushSubscriber {
                endpoint: sub.endpoint.clone(),
                keys: sub.keys.clone(),
                dept_id: dept_id.clone(),
                min_level: "amarillo".into(),
                hazards,
                lang: "es".into(),
                quiet_start_h: req.quiet_start_h.min(23),
                quiet_end_h: req.quiet_end_h.min(23),
                created_at_sec: now_sec,
            };
            state.subs.upsert_push(subscriber);

            let mut guard = state.push_subs.write().await;
            if !guard.iter().any(|s| s.endpoint == sub.endpoint) {
                guard.push(sub.clone());
            }
            push_registered = true;
        }
    }

    let bytes = serde_json::to_vec(&req).unwrap_or_default();
    let fname = format!("sub_{}_{}.json", dept_id, compact_utc_stamp(now_sec));
    let ok = state
        .store
        .write_snapshot(
            "subscribers_shadow",
            &fname,
            &req.channel,
            &bytes,
            "shadow_saved",
        )
        .is_ok();
    let shadow = runtime::shadow_mode();
    Json(ShadowSubscribeRes {
        saved: ok,
        push_registered,
        shadow_mode: shadow,
        note: if shadow {
            "Preferencias guardadas sin GPS exacto (Ley 7593/2025). Sin envíos públicos mientras shadow_mode = true."
        } else {
            "Preferencias guardadas sin GPS exacto (Ley 7593/2025). Avisos públicos habilitados en el servidor."
        },
    })
}

#[derive(Deserialize)]
struct UnsubscribePushReq {
    endpoint: String,
}

/// Remove one Web Push subscription. Idempotent: a missing endpoint is not an error.
async fn unsubscribe_push(
    state: axum::extract::State<AppState>,
    Json(req): Json<UnsubscribePushReq>,
) -> Json<serde_json::Value> {
    let endpoint = req.endpoint.trim();
    if endpoint.is_empty() {
        return Json(
            serde_json::json!({ "ok": false, "removed": false, "error": "endpoint required" }),
        );
    }
    let removed = state.subs.remove_push(endpoint);
    let mut guard = state.push_subs.write().await;
    guard.retain(|s| s.endpoint != endpoint);
    Json(serde_json::json!({ "ok": true, "removed": removed }))
}

#[derive(Deserialize)]
struct ResubscribePushReq {
    old_endpoint: String,
    subscription: notifier::WebPushSubscription,
}

/// Browser-driven resubscription (`pushsubscriptionchange`): keep the user's
/// preferences, replace the endpoint and keys.
async fn resubscribe_push(
    state: axum::extract::State<AppState>,
    Json(req): Json<ResubscribePushReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    let old_endpoint = req.old_endpoint.trim();
    let new_endpoint = req.subscription.endpoint.trim().to_string();
    if new_endpoint.is_empty()
        || !new_endpoint.starts_with("https://")
        || new_endpoint.len() > 2048
        || req.subscription.keys.p256dh.trim().is_empty()
        || req.subscription.keys.auth.trim().is_empty()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "invalid subscription" })),
        );
    }
    let previous = state
        .subs
        .push_subscribers()
        .into_iter()
        .find(|s| s.endpoint == old_endpoint);
    let Some(prev) = previous else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "old_endpoint not found" })),
        );
    };
    let now_sec = current_epoch_secs();
    let updated = subscribers::PushSubscriber {
        endpoint: new_endpoint.clone(),
        keys: req.subscription.keys.clone(),
        dept_id: prev.dept_id,
        min_level: prev.min_level,
        hazards: prev.hazards,
        lang: prev.lang,
        quiet_start_h: prev.quiet_start_h,
        quiet_end_h: prev.quiet_end_h,
        created_at_sec: if prev.created_at_sec == 0 {
            now_sec
        } else {
            prev.created_at_sec
        },
    };
    let saved = state.subs.upsert_push(updated.clone());
    if old_endpoint != new_endpoint {
        state.subs.remove_push(old_endpoint);
    }
    let mut guard = state.push_subs.write().await;
    guard.retain(|s| s.endpoint != old_endpoint && s.endpoint != new_endpoint);
    guard.push(updated.as_web_push());
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": saved, "resubscribed": saved })),
    )
}

async fn get_vapid_key() -> Json<notifier::VapidPublicRes> {
    let key = std::env::var("VAPID_PUBLIC_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let shadow_mode = runtime::shadow_mode();
    Json(notifier::VapidPublicRes {
        configured: key.is_some(),
        public_key: key,
        shadow_mode,
    })
}

async fn get_notifications_status(
    state: axum::extract::State<AppState>,
) -> Json<notifier::ChannelsStatus> {
    let shadow_mode = runtime::shadow_mode();
    let tg_ok = std::env::var("TELEGRAM_BOT_TOKEN")
        .ok()
        .is_some_and(|t| !t.trim().is_empty());
    let vapid_ok = std::env::var("VAPID_PUBLIC_KEY")
        .ok()
        .is_some_and(|k| !k.trim().is_empty());
    let subs_count = state.push_subs.read().await.len();
    let counts = state.subs.counts();
    let tracker = state.alert_tracker.read().await.by_dept.clone();
    let last_dispatch_utc = state.last_dispatch_sec.read().await.map(format_epoch_utc);

    Json(notifier::ChannelsStatus {
        shadow_mode,
        cap_cell_broadcast_ready: true,
        telegram_configured: tg_ok,
        web_push_vapid_configured: vapid_ok,
        web_push_subscribers_session: subs_count,
        push_total: counts.push_total,
        telegram_total: counts.telegram_total,
        last_dispatch_utc,
        tracked_departments: tracker,
    })
}

#[derive(Serialize)]
struct DispatchSummary {
    evaluated_alerts: usize,
    dispatched_after_hysteresis: usize,
    telegram_sent: usize,
    web_push_sent: usize,
    skipped: usize,
}

/// Single dispatch path shared by the HTTP trigger and the background scheduler.
async fn run_dispatch(state: &AppState) -> DispatchSummary {
    let mvp = build_live_mvp(state).await;
    let now_sec = current_epoch_secs();
    let alerts = feeds::evaluate_public_alerts(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        now_sec,
        None,
    );
    // Fail closed: never dispatch demo/fallback fields as public warnings.
    if !mvp.meta.data_mode.starts_with("live_gfs") {
        return DispatchSummary {
            evaluated_alerts: alerts.len(),
            dispatched_after_hysteresis: 0,
            telegram_sent: 0,
            web_push_sent: 0,
            skipped: alerts.len(),
        };
    }
    let to_dispatch: Vec<&feeds::PublicAlert> = {
        let mut tracker = state.alert_tracker.write().await;
        alerts
            .iter()
            .filter(|alert| tracker.should_notify(&alert.area.dept_id, &alert.level, now_sec))
            .collect()
    };
    let dispatched = to_dispatch.len();
    let mut tg_sent = 0usize;
    let mut push_sent = 0usize;
    let mut skipped = 0usize;

    let mut sent_chats: std::collections::HashSet<String> = Default::default();

    // One digest per broadcast chat, and only for levels at/above the channel
    // threshold (default: naranja). Persistent alerts are not re-sent.
    let channel_min = channel_min_rank();
    let channel_alerts: Vec<&feeds::PublicAlert> = to_dispatch
        .iter()
        .copied()
        .filter(|alert| notifier::level_rank(&alert.level) >= channel_min)
        .collect();
    let min_gap = digest_min_gap_sec();
    let max_per_day = digest_max_per_day();
    for chat in notifier::configured_telegram_chats() {
        let allowed = {
            let mut gate = state.digest_gate.write().await;
            gate.allow(&chat, &channel_alerts, now_sec, min_gap, max_per_day)
        };
        if allowed
            && sent_chats.insert(chat.clone())
            && notifier::dispatch_telegram_digest(&chat, &channel_alerts).await
        {
            tg_sent += 1;
        }
    }

    // Per-subscriber Telegram deliveries: one digest with only their matches.
    // In shadow mode these are public recipients, so they are skipped entirely.
    if runtime::shadow_mode() {
        skipped += state
            .subs
            .telegram_subscribers()
            .iter()
            .filter(|sub| sub.active)
            .count();
    } else {
        for sub in state.subs.telegram_subscribers() {
            if !sub.active {
                continue;
            }
            let matches: Vec<&feeds::PublicAlert> = to_dispatch
                .iter()
                .copied()
                .filter(|alert| alert.area.dept_id.eq_ignore_ascii_case(&sub.dept_id))
                .filter(|alert| {
                    notifier::should_deliver(&sub, &alert.level, &alert.hazard, now_sec)
                })
                .collect();
            if matches.is_empty() {
                skipped += 1;
                continue;
            }
            let chat = sub.chat_id.to_string();
            let allowed = {
                let mut gate = state.digest_gate.write().await;
                gate.allow(&chat, &matches, now_sec, min_gap, max_per_day)
            };
            if !allowed {
                skipped += 1;
                continue;
            }
            let tip = audience_tip(&sub.audience);
            let social = state
                .reports
                .read()
                .await
                .iter()
                .filter(|r| r.dept_id.eq_ignore_ascii_case(&sub.dept_id))
                .count();
            let sent = notifier::dispatch_telegram_digest_ctx(
                &chat,
                &matches,
                if tip.is_empty() { None } else { Some(tip) },
                social,
                &sub.lang,
            )
            .await;
            if sent && sent_chats.insert(chat.clone()) {
                tg_sent += 1;
                if let Some(top) = matches.first() {
                    let _ = state.subs.record_history(
                        sub.chat_id,
                        subscribers::AlertHistoryItem {
                            alert_id: top.alert_id.clone(),
                            level: top.level.clone(),
                            hazard: top.hazard.clone(),
                            dept_id: top.area.dept_id.clone(),
                            sent_at_sec: now_sec,
                        },
                    );
                }
            }
        }
    }

    for alert in &to_dispatch {
        // Persisted Web Push subscribers, filtered by prefs and pruned if gone.
        let (push_targets, push_skipped) =
            state
                .subs
                .matching_push(&alert.area.dept_id, &alert.level, &alert.hazard, now_sec);
        skipped += push_skipped;
        let (sent, gone) = notifier::dispatch_web_push_filtered(alert, &push_targets).await;
        push_sent += sent;
        if !gone.is_empty() {
            for endpoint in &gone {
                state.subs.remove_push(endpoint);
            }
            let mut session_subs = state.push_subs.write().await;
            session_subs.retain(|s| !gone.iter().any(|endpoint| endpoint == &s.endpoint));
        }
    }
    // Opt-in daily summary at 07:00 America/Asuncion (10:00 UTC).
    // In shadow mode it is delivered only to the private shadow chat.
    {
        let local_hour = ((now_sec / 3600 + 21) % 24) as u8;
        let shadow_chat = std::env::var("TELEGRAM_SHADOW_CHAT_ID").ok();
        if local_hour == 7 {
            let day = ((now_sec as i64 - 10_800).div_euclid(86_400)).to_string();
            let subscribers: Vec<subscribers::TelegramSubscriber> = state
                .subs
                .telegram_subscribers()
                .into_iter()
                .filter(|s| s.active && s.daily_summary && s.muted_until_sec <= now_sec)
                .filter(|s| {
                    if !runtime::shadow_mode() {
                        return true;
                    }
                    let chat = s.chat_id.to_string();
                    shadow_chat.as_deref() == Some(chat.as_str())
                })
                .collect();
            for sub in subscribers {
                let already = state
                    .last_daily
                    .read()
                    .await
                    .get(&sub.chat_id)
                    .cloned()
                    .as_deref()
                    == Some(day.as_str());
                if already {
                    continue;
                }
                let level = state
                    .alert_tracker
                    .read()
                    .await
                    .by_dept
                    .get(&sub.dept_id)
                    .map(|s| s.level.clone())
                    .unwrap_or_else(|| "sin alerta".into());
                let _ = notifier::send_telegram_text(
                    &sub.chat_id.to_string(),
                    &format!(
                        "☀️ <b>Buen día</b>\n\n• <b>Zona:</b> {}\n• <b>Nivel:</b> {}\n• <b>Actualización:</b> cada 10 min\n\nTe aviso solo si hay riesgo.",
                        subscribers::dept_label(&sub.dept_id),
                        level
                    ),
                    Some(main_menu_markup()),
                )
                .await;
                state
                    .last_daily
                    .write()
                    .await
                    .insert(sub.chat_id, day.clone());
            }
        }
    }

    let mut last = state.last_dispatch_sec.write().await;
    *last = Some(now_sec);

    DispatchSummary {
        evaluated_alerts: alerts.len(),
        dispatched_after_hysteresis: dispatched,
        telegram_sent: tg_sent,
        web_push_sent: push_sent,
        skipped,
    }
}

fn admin_guard(headers: &HeaderMap) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let expected = match std::env::var("ARA_ADMIN_TOKEN") {
        Ok(token) if !token.trim().is_empty() => token.trim().to_string(),
        _ => {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({
                    "ok": false,
                    "error": "ARA_ADMIN_TOKEN not configured; endpoint disabled",
                })),
            ));
        }
    };
    let supplied = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    if supplied != expected {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "unauthorized" })),
        ));
    }
    Ok(())
}

async fn dispatch_notifications(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
) -> Result<Json<DispatchSummary>, (StatusCode, Json<serde_json::Value>)> {
    admin_guard(&headers)?;
    Ok(Json(run_dispatch(&state).await))
}

/// Synthetic alert for the authenticated admin test endpoint. Never public.
fn synthetic_test_alert() -> feeds::PublicAlert {
    let now_sec = current_epoch_secs();
    let issued = format_epoch_utc(now_sec);
    let peak = 86u8;
    let impact = assess_impacts("severe_wind", peak, 10, 5);
    let severity = HazardSeverity::from_peak_pct(peak);
    let action = CivilProtectionLevel::from_impact(impact.level);
    feeds::PublicAlert {
        alert_id: format!("ara-test-{}", compact_utc_stamp(now_sec)),
        issued_at_utc: issued.clone(),
        valid_from_utc: issued,
        valid_to_utc: format_epoch_utc(now_sec + 3600),
        level: action.as_str().into(),
        hazard: "severe_wind".into(),
        hazard_severity: severity.as_str().into(),
        civil_protection_level: action.as_str().into(),
        impact,
        probability: 0.85,
        area: feeds::AlertArea {
            dept_id: "CEN".into(),
            dept_name: "Central".into(),
            lon: -57.5,
            lat: -25.45,
        },
        triggers: vec!["admin_test".into()],
        sources: vec!["clima-server:test".into()],
        confidence: "test".into(),
        impact_action: "Prueba privada del canal de avisos.".into(),
        why: "Solicitud autenticada del operador.".into(),
        shadow: true,
        cap_url: "https://www.ara-alert.com/api/alerts.cap.xml".into(),
        message: feeds::AlertMessage {
            es: "Prueba privada de Ára Alert. No es una alerta real.".into(),
            gn: "Prueba privada.".into(),
            en: "Private Ára Alert test. Not a real alert.".into(),
        },
    }
}

#[derive(Deserialize, Default)]
struct TestAlertReq {
    #[serde(default)]
    push_endpoint: Option<String>,
}

async fn post_test_alert(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TestAlertReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err((status, body)) = admin_guard(&headers) {
        return (status, body);
    }

    // Explicit opt-in target only: the shadow chat and, optionally, one endpoint.
    let shadow_chat = std::env::var("TELEGRAM_SHADOW_CHAT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let requested_endpoint = req
        .push_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty());
    let push_sub = requested_endpoint.and_then(|endpoint| {
        state
            .subs
            .push_subscribers()
            .into_iter()
            .find(|s| s.endpoint == endpoint)
    });
    let push_endpoint_found = push_sub.is_some();

    let alert = synthetic_test_alert();
    let (telegram_sent, web_push_sent) =
        notifier::dispatch_test_alert(&alert, shadow_chat.as_deref(), push_sub.as_ref()).await;

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "telegram_sent": telegram_sent,
            "web_push_sent": web_push_sent,
            "telegram_target_configured": shadow_chat.is_some(),
            "push_endpoint_requested": requested_endpoint.is_some(),
            "push_endpoint_found": push_endpoint_found,
            "shadow_mode": runtime::shadow_mode(),
        })),
    )
}

#[derive(Deserialize, Serialize)]
struct CommunityStationReq {
    station_id: String,
    name: Option<String>,
    department: Option<String>,
    lat: f64,
    lon: f64,
    pressure_hpa: Option<f64>,
    wind_gust_kmh: Option<f64>,
    rain_mm_h: Option<f64>,
}

async fn contribute_station(
    state: axum::extract::State<AppState>,
    Json(req): Json<CommunityStationReq>,
) -> impl IntoResponse {
    if !req.lat.is_finite()
        || !req.lon.is_finite()
        || !(-28.5..=-19.0).contains(&req.lat)
        || !(-63.5..=-53.5).contains(&req.lon)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(
                serde_json::json!({ "ok": false, "error": "Coordinates outside Paraguay bounds" }),
            ),
        );
    }
    if let Some(p) = req.pressure_hpa {
        if !(850.0..=1050.0).contains(&p) {
            return (
                StatusCode::BAD_REQUEST,
                Json(
                    serde_json::json!({ "ok": false, "error": "pressure_hpa out of physical range (850..1050)" }),
                ),
            );
        }
    }
    if let Some(g) = req.wind_gust_kmh {
        if !(0.0..=250.0).contains(&g) {
            return (
                StatusCode::BAD_REQUEST,
                Json(
                    serde_json::json!({ "ok": false, "error": "wind_gust_kmh out of physical range (0..250)" }),
                ),
            );
        }
    }
    if let Some(r) = req.rain_mm_h {
        if !(0.0..=300.0).contains(&r) {
            return (
                StatusCode::BAD_REQUEST,
                Json(
                    serde_json::json!({ "ok": false, "error": "rain_mm_h out of physical range (0..300)" }),
                ),
            );
        }
    }

    let now_sec = current_epoch_secs();
    let clean_id: String = req
        .station_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(16)
        .collect();
    if clean_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "station_id required" })),
        );
    }

    let severity =
        if req.wind_gust_kmh.unwrap_or(0.0) >= 65.0 || req.rain_mm_h.unwrap_or(0.0) >= 25.0 {
            "storm"
        } else if req.rain_mm_h.unwrap_or(0.0) >= 1.0 {
            "rain"
        } else {
            "normal"
        };

    let pws_id = format!("PWS-{clean_id}");
    let delta_p_hpa_h = {
        let mut hist = state.history.write().await;
        req.pressure_hpa
            .and_then(|p| hist.record_and_tendency(&pws_id, now_sec, p))
    };

    let st = surface::LiveStation {
        id: pws_id.clone(),
        name: req
            .name
            .unwrap_or_else(|| format!("Comunitaria {clean_id}"))
            .chars()
            .take(48)
            .collect(),
        department: req
            .department
            .unwrap_or_else(|| "CEN".into())
            .chars()
            .take(6)
            .collect(),
        source: "COMMUNITY_PWS".into(),
        lat: (req.lat * 100.0).round() / 100.0,
        lon: (req.lon * 100.0).round() / 100.0,
        obs_local: format_epoch_utc(now_sec),
        temp_c: None,
        rh_pct: None,
        qnh_hpa: req.pressure_hpa,
        delta_p_hpa_h,
        delta_p_60m_hpa_h: None,
        wind_veer_deg: None,
        wind_kmh: None,
        gust_kmh: req.wind_gust_kmh,
        wind_dir_deg: None,
        precip_mm: req.rain_mm_h,
        rain_24h_mm: None,
        wx: if severity == "storm" {
            Some("TSRA".into())
        } else if severity == "rain" {
            Some("RA".into())
        } else {
            None
        },
        severity: severity.into(),
    };

    if let Ok(bytes) = serde_json::to_vec(&st) {
        let fname = format!("pws_{}_{}.json", clean_id, compact_utc_stamp(now_sec));
        let _ = state
            .store
            .write_snapshot("community_stations", &fname, "pws", &bytes, "ok");
    }

    let mut live = state.live_stations.write().await;
    if let Some(existing) = live.stations.iter_mut().find(|s| s.id == st.id) {
        *existing = st.clone();
    } else {
        live.stations.push(st.clone());
    }
    live.n_stations = live.stations.len();
    live.n_storm_wx = live
        .stations
        .iter()
        .filter(|s| s.severity == "storm")
        .count();

    (
        StatusCode::CREATED,
        Json(serde_json::json!({ "ok": true, "station": st })),
    )
}

#[derive(Deserialize)]
struct TelegramUpdate {
    #[serde(default)]
    message: Option<TelegramMessage>,
    #[serde(default)]
    callback_query: Option<TelegramCallbackQuery>,
}

#[derive(Deserialize)]
struct TelegramChat {
    id: i64,
}

#[derive(Deserialize)]
struct TelegramUser {
    #[serde(default)]
    language_code: Option<String>,
}

#[derive(Deserialize)]
struct TelegramMessage {
    chat: TelegramChat,
    #[serde(default)]
    message_id: Option<i64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    from: Option<TelegramUser>,
}

#[derive(Deserialize)]
struct TelegramCallbackQuery {
    id: String,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    message: Option<TelegramMessage>,
}

fn webhook_secret_ok(headers: &HeaderMap) -> bool {
    let Ok(expected) = std::env::var("TELEGRAM_WEBHOOK_SECRET") else {
        return true;
    };
    let expected = expected.trim();
    if expected.is_empty() {
        return true;
    }
    headers
        .get("x-telegram-bot-api-secret-token")
        .and_then(|v| v.to_str().ok())
        .map(|value| value.trim() == expected)
        .unwrap_or(false)
}

fn fmt_local_hhmm(epoch_sec: u64) -> String {
    let local = (epoch_sec as i64 - 3 * 3600).rem_euclid(86_400);
    format!("{:02}:{:02} Hs", local / 3600, (local % 3600) / 60)
}

fn normalize_lang(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("es") => "es".into(),
        Some("en") => "en".into(),
        Some("gn") => "gn".into(),
        _ => "es".into(),
    }
}

fn help_text() -> String {
    "🤖 <b>Ára Alert</b>\n\
     <i>Experimental</i>\n\n\
     <b>Comandos</b>\n\
     • /start — elegir zona y nivel\n\
     • /ahora — estado de tu zona\n\
     • /historial — últimos avisos\n\
     • /zona CEN — cambiar depto\n\
     • /silencio 23 6 — pausar horas\n\
     • /pausa 24 — silencio temporal\n\
     • /estado — ver suscripción\n\
     • /stop — dar de baja"
        .to_string()
}

fn btn(text: &str, data: &str) -> serde_json::Value {
    serde_json::json!({ "text": text, "callback_data": data })
}

fn main_menu_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("📍 Mi zona", "menu:now"), btn("⚙️ Ajustes", "menu:start")],
            [btn("🕘 Historial", "menu:history"), btn("📤 Compartir", "menu:share")],
            [btn("🔕 Pausar 24 h", "menu:snooze")]
        ]
    })
}

fn settings_markup(sub: Option<&subscribers::TelegramSubscriber>) -> serde_json::Value {
    let daily = sub.map(|s| s.daily_summary).unwrap_or(false);
    serde_json::json!({
        "inline_keyboard": [
            [btn("📍 Zona", "menu:dept"), btn("🔔 Nivel", "menu:level:menu")],
            [btn("🌩 Amenazas", "menu:hazards"), btn("🌙 Silencio", "menu:quiet")],
            [btn(
                if daily { "📅 Resumen diario: sí" } else { "📅 Resumen diario: no" },
                "menu:daily"
            ), btn("🗣 Idioma", "menu:lang")],
            [btn("👤 Audiencia", "menu:audience"), btn("🧪 Probar aviso", "menu:test")],
            [btn("← Volver", "menu:home")]
        ]
    })
}

fn level_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("🟡 Desde amarillo (todo)", "menu:level:amarillo")],
            [btn("🟠 Solo naranja/rojo", "menu:level:naranja")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn quiet_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("🌙 23:00–06:00", "menu:quiet:default")],
            [btn("🔔 No silenciar", "menu:quiet:none")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn audience_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("🏠 Hogar", "menu:audience:hogar"), btn("🏫 Escuela", "menu:audience:escuela")],
            [btn("🚗 Auto", "menu:audience:auto"), btn("🐕 Mascotas", "menu:audience:mascotas")],
            [btn("🏥 Hospital", "menu:audience:hospital"), btn("👤 General", "menu:audience:general")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn hazards_markup(sub: Option<&subscribers::TelegramSubscriber>) -> serde_json::Value {
    let marks = |id: &str| -> String {
        let on = sub
            .map(|s| s.hazards.iter().any(|h| h == id))
            .unwrap_or(false);
        format!("{} {}", if on { "✅" } else { "⬜" }, id)
    };
    serde_json::json!({
        "inline_keyboard": [
            [btn(&marks("severe_wind").replace("severe_wind", "Viento"), "haz:severe_wind")],
            [btn(&marks("torrential_rain").replace("torrential_rain", "Lluvia"), "haz:torrential_rain")],
            [btn(&marks("hail").replace("hail", "Granizo"), "haz:hail")],
            [btn(&marks("flash_flood").replace("flash_flood", "Raudal"), "haz:flash_flood")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn digest_min_gap_sec() -> u64 {
    std::env::var("ARA_DIGEST_MIN_GAP_MIN")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30)
        .clamp(5, 1_440)
        * 60
}

fn digest_max_per_day() -> u8 {
    std::env::var("ARA_DIGEST_MAX_PER_DAY")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        .unwrap_or(4)
        .clamp(1, 24)
}

fn channel_min_rank() -> u8 {
    let level = std::env::var("ARA_CHANNEL_MIN_LEVEL").unwrap_or_else(|_| "naranja".into());
    notifier::level_rank(level.trim())
}

fn audience_tip(audience: &str) -> &'static str {
    match audience {
        "hogar" => "Hogar: asegurá techo, ventanas y objetos sueltos.",
        "escuela" => "Escuela: resguardá patios y toldos; seguí el protocolo.",
        "auto" => "Auto: evitá árboles y calles anegadas.",
        "mascotas" => "Mascotas: refugio, agua y correa.",
        "hospital" => "Hospital: verificá generador y suministros.",
        _ => "",
    }
}

async fn send_now_card(state: &AppState, chat: &str, dept: &str) {
    let label = subscribers::dept_label(dept);
    let mvp = build_live_mvp(state).await;
    let alerts = feeds::evaluate_public_alerts(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        current_epoch_secs(),
        Some(dept),
    );
    if let Some(alert) = alerts.iter().find(|a| a.level != "informativo") {
        notifier::dispatch_telegram_to(alert, chat).await;
    } else {
        let next = fmt_local_hhmm(current_epoch_secs() + 600);
        notifier::send_telegram_text(
            chat,
            &format!(
                "✅ <b>Sin alertas</b>\n\n• Zona: {label}\n• Próxima actualización: {next}\n• Monitoreo: GOES-19, GFS y estaciones\n\nEl mapa muestra el detalle por capas.",
            ),
            Some(serde_json::json!({
                "inline_keyboard": [[
                    { "text": "🗺 Abrir mapa", "url": format!("https://www.ara-alert.com/?dept={dept}") }
                ]]
            })),
        )
        .await;
    }
}

async fn handle_telegram_callback(
    state: &AppState,
    cb: TelegramCallbackQuery,
) -> (StatusCode, Json<serde_json::Value>) {
    let chat_id = cb.message.as_ref().map(|m| m.chat.id);
    let message_id = cb.message.as_ref().and_then(|m| m.message_id);

    if let Some(data) = cb.data.as_deref() {
        if data == "menu:start" {
            if let Some(chat_id) = chat_id {
                let sub = state.subs.telegram_subscriber(chat_id);
                let (dept, level, muted) = sub
                    .as_ref()
                    .map(|s| {
                        (
                            s.dept_id.clone(),
                            s.min_level.clone(),
                            s.muted_until_sec > current_epoch_secs(),
                        )
                    })
                    .unwrap_or_else(|| ("CEN".into(), "amarillo".into(), false));
                let _ = notifier::answer_telegram_callback(&cb.id, "Ajustes").await;
                let text = format!(
                    "⚙️ <b>Ajustes</b>\n\n• <b>Zona:</b> {}\n• <b>Nivel:</b> {}\n• <b>Pausa:</b> {}\n\nTocá una opción 👇",
                    subscribers::dept_label(&dept),
                    level,
                    if muted { "activa" } else { "no" }
                );
                let markup = Some(settings_markup(sub.as_ref()));
                if let Some(mid) = message_id {
                    let _ = notifier::edit_telegram_text(&chat_id.to_string(), mid, &text, markup)
                        .await;
                } else {
                    let _ = notifier::send_telegram_text(&chat_id.to_string(), &text, markup).await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:dept" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Elegí tu departamento").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "📍 <b>Elegí tu departamento</b>\n\n• Podés cambiarlo cuando quieras\n• Se guarda solo tu código de depto",
                    Some(notifier::departments_reply_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(level) = data.strip_prefix("menu:level:") {
            if level == "menu" {
                if let Some(chat_id) = chat_id {
                    let _ = notifier::answer_telegram_callback(&cb.id, "Nivel").await;
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        "🔔 <b>Nivel mínimo</b>\n\n• Amarillo: todo\n• Naranja/rojo: solo lo importante",
                        Some(level_markup()),
                    )
                    .await;
                }
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            }
            if let Some(chat_id) = chat_id {
                let now_sec = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now_sec)
                });
                sub.min_level = if level == "naranja" {
                    "naranja".into()
                } else {
                    "amarillo".into()
                };
                sub.active = true;
                let onboarding = sub.onboard_step == 1 || sub.onboard_step == 2;
                if onboarding {
                    sub.onboard_step = 3;
                }
                state.subs.upsert_telegram(sub);
                let label = if level == "naranja" {
                    "solo naranja y rojo"
                } else {
                    "desde amarillo"
                };
                let _ = notifier::answer_telegram_callback(&cb.id, label).await;
                if onboarding {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!(
                            "✅ <b>Nivel:</b> {label}\n\n<b>Paso 3/3</b>\n• ¿Cuándo no querés recibir avisos?\n\nRojo siempre avisa 👇"
                        ),
                        Some(quiet_markup()),
                    )
                    .await;
                } else {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!("✅ <b>Nivel:</b> {label}\n\n¿Qué más querés ajustar?"),
                        Some(settings_markup(
                            state.subs.telegram_subscriber(chat_id).as_ref(),
                        )),
                    )
                    .await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:quiet" || data.starts_with("menu:quiet:") {
            if data == "menu:quiet" {
                if let Some(chat_id) = chat_id {
                    let _ = notifier::answer_telegram_callback(&cb.id, "Silencio").await;
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        "🌙 <b>Silencio</b>\n\n• Elegí una opción\n• Rojo siempre suena",
                        Some(quiet_markup()),
                    )
                    .await;
                }
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            }
            if let Some(chat_id) = chat_id {
                let now_sec = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now_sec)
                });
                if data != "menu:quiet" {
                    let quiet = data != "menu:quiet:none";
                    sub.quiet_start_h = if quiet { 23 } else { 0 };
                    sub.quiet_end_h = if quiet { 6 } else { 0 };
                }
                sub.active = true;
                let onboarding = sub.onboard_step == 3;
                if onboarding {
                    sub.onboard_step = 0;
                }
                let dept = sub.dept_id.clone();
                let level = sub.min_level.clone();
                let (qs, qe) = (sub.quiet_start_h, sub.quiet_end_h);
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, "Silencio guardado").await;
                if onboarding {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!(
                            "🎉 <b>Listo</b>\n\n• <b>Zona:</b> {}\n• <b>Nivel:</b> {}\n• <b>Silencio:</b> {:02}:00–{:02}:00\n\nTe aviso solo si hay riesgo.",
                            subscribers::dept_label(&dept),
                            level,
                            qs,
                            qe
                        ),
                        Some(serde_json::json!({
                            "inline_keyboard": [
                                [{ "text": "🧪 Probar aviso", "callback_data": "menu:test" }],
                                [
                                    { "text": "📍 Mi zona", "callback_data": "menu:now" },
                                    { "text": "⚙️ Ajustes", "callback_data": "menu:start" }
                                ]
                            ]
                        })),
                    )
                    .await;
                } else {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!(
                            "🌙 <b>Silencio</b>\n\n• {:02}:00–{:02}:00\n• Rojo siempre suena",
                            qs, qe
                        ),
                        Some(settings_markup(
                            state.subs.telegram_subscriber(chat_id).as_ref(),
                        )),
                    )
                    .await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:status" {
            if let Some(chat_id) = chat_id {
                let sub = state.subs.telegram_subscriber(chat_id);
                let text = match sub {
                    Some(sub) => format!(
                        "ℹ️ <b>Tu suscripción</b>\n\n• <b>Zona:</b> {} ({})\n• <b>Nivel:</b> {}\n• <b>Silencio:</b> {:02}:00–{:02}:00\n• <b>Modo:</b> sombra",
                        subscribers::dept_label(&sub.dept_id),
                        sub.dept_id,
                        sub.min_level,
                        sub.quiet_start_h,
                        sub.quiet_end_h
                    ),
                    None => "ℹ️ <b>Sin suscripción</b>\n\n• Enviá /start para elegir tu zona".into(),
                };
                let _ = notifier::answer_telegram_callback(&cb.id, "Estado").await;
                let _ = notifier::send_telegram_text(&chat_id.to_string(), &text, None).await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:now" {
            if let Some(chat_id) = chat_id {
                let dept = state
                    .subs
                    .telegram_subscriber(chat_id)
                    .map(|s| s.dept_id)
                    .unwrap_or_else(|| "CEN".into());
                let _ = notifier::answer_telegram_callback(&cb.id, "Estado actual").await;
                send_now_card(state, &chat_id.to_string(), &dept).await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:history" {
            if let Some(chat_id) = chat_id {
                let sub = state.subs.telegram_subscriber(chat_id);
                let text = match sub {
                    Some(sub) if !sub.history.is_empty() => {
                        let mut lines = vec!["🕘 <b>Últimos avisos</b>".to_string(), String::new()];
                        for item in sub.history.iter().take(5) {
                            lines.push(format!(
                                "• {} · {} · {}",
                                item.level.to_ascii_uppercase(),
                                subscribers::dept_label(&item.dept_id),
                                fmt_local_hhmm(item.sent_at_sec)
                            ));
                        }
                        lines.join("\n")
                    }
                    _ => "🕘 <b>Sin historial</b>\n\n• Todavía no se enviaron avisos a este chat"
                        .into(),
                };
                let _ = notifier::answer_telegram_callback(&cb.id, "Historial").await;
                let _ = notifier::send_telegram_text(&chat_id.to_string(), &text, None).await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:share" {
            if let Some(chat_id) = chat_id {
                let dept = state
                    .subs
                    .telegram_subscriber(chat_id)
                    .map(|s| s.dept_id)
                    .unwrap_or_else(|| "CEN".into());
                let url = notifier::share_url(&dept);
                let _ = notifier::answer_telegram_callback(&cb.id, "Compartir").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "📤 <b>Compartir Ára Alert</b>\n\n• Enviá el mapa a tu grupo o familia\n• No requiere cuenta ni instalar nada",
                    Some(serde_json::json!({
                        "inline_keyboard": [[{ "text": "Compartir por Telegram", "url": url }]]
                    })),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:snooze" {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.muted_until_sec = now + 24 * 3600;
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, "Pausa 24 h").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🔕 <b>Pausa 24 h</b>\n\n• Sin avisos por 24 horas\n• Rojo siempre suena\n• Reactivá con /start",
                    None,
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:home" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Menú").await;
                let text =
                    "🏠 <b>Ára Alert</b>\n\n• Mi zona: estado actual\n• Ajustes: zona, nivel y más";
                let markup = Some(main_menu_markup());
                if let Some(mid) = message_id {
                    let _ =
                        notifier::edit_telegram_text(&chat_id.to_string(), mid, text, markup).await;
                } else {
                    let _ = notifier::send_telegram_text(&chat_id.to_string(), text, markup).await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:daily" {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.daily_summary = !sub.daily_summary;
                let on = sub.daily_summary;
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(
                    &cb.id,
                    if on {
                        "Resumen diario: sí"
                    } else {
                        "Resumen diario: no"
                    },
                )
                .await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "📅 <b>Resumen diario</b>\n\n• Estado: {}\n• Hora: 07:00\n• Solo si está activo",
                        if on { "activado" } else { "desactivado" }
                    ),
                    Some(settings_markup(state.subs.telegram_subscriber(chat_id).as_ref())),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:lang" {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.lang = if sub.lang == "gn" {
                    "es".into()
                } else {
                    "gn".into()
                };
                let lang = sub.lang.clone();
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, &lang).await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "🗣 <b>Idioma</b>\n\n• Actual: {}\n• Los avisos usan el texto en ese idioma",
                        if lang == "gn" { "guaraní" } else { "español" }
                    ),
                    Some(settings_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:audience" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Audiencia").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "👤 <b>Tu perfil</b>\n\n• Ajusta la recomendación de “Qué hacer”\n• No cambia el nivel de alerta",
                    Some(audience_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(audience) = data.strip_prefix("menu:audience:") {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.audience = audience.to_string();
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, audience).await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "👤 <b>Perfil:</b> {}\n\n• {}",
                        audience,
                        audience_tip(audience)
                    ),
                    Some(settings_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:hazards" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Amenazas").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🌩 <b>Amenazas</b>\n\n• Tocá para activar o desactivar\n• Viento y lluvia están activos por defecto",
                    Some(hazards_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(hazard) = data.strip_prefix("haz:") {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                if let Some(pos) = sub.hazards.iter().position(|h| h == hazard) {
                    sub.hazards.remove(pos);
                } else {
                    sub.hazards.push(hazard.to_string());
                }
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, hazard).await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🌩 <b>Amenazas actualizadas</b>\n\n• Tocá otra para cambiar\n• Los cambios se aplican al próximo aviso",
                    Some(hazards_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:test" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Prueba").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🧪 <b>Aviso de prueba</b>\n\n• Nivel: amarillo\n• Zona: tu departamento\n• Esto es solo una demostración\n\nAsí se verá un aviso real.",
                    Some(main_menu_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(raw_dept) = data.strip_prefix("dept:") {
            let Some(chat_id) = chat_id else {
                let _ =
                    notifier::answer_telegram_callback(&cb.id, "No pude identificar el chat").await;
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            };
            let Some(dept) = subscribers::normalize_dept(raw_dept) else {
                let _ = notifier::answer_telegram_callback(&cb.id, "Departamento inválido").await;
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            };
            let now_sec = current_epoch_secs();
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, dept.clone(), now_sec)
            });
            sub.dept_id = dept.clone();
            sub.active = true;
            let onboarding = sub.onboard_step <= 1;
            if onboarding {
                sub.onboard_step = 2;
            }
            let saved = state.subs.upsert_telegram(sub);
            let label = subscribers::dept_label(&dept);
            let _ = notifier::answer_telegram_callback(&cb.id, &format!("Zona: {label}")).await;
            if onboarding {
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "✅ <b>Zona:</b> {label}\n\n<b>Paso 2/3</b>\n• ¿Qué nivel querés recibir?\n\nElegí una opción 👇"
                    ),
                    Some(level_markup()),
                )
                .await;
            } else {
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "✅ <b>Zona actualizada</b>\n\n• <b>Departamento:</b> {label} ({dept})\n\n¿Qué más querés ajustar?"
                    ),
                    Some(main_menu_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "dept_id": dept,
                    "saved": saved,
                })),
            );
        }

        if let Some((dept_id, hazard, note)) = notifier::parse_telegram_callback(data) {
            let now_sec = current_epoch_secs();
            let rep = CitizenReport {
                id: format!("tg-{}", compact_utc_stamp(now_sec)),
                timestamp_utc: format_epoch_utc(now_sec),
                dept_id,
                locality: "Telegram Bot".into(),
                hazard,
                severity: "moderado".into(),
                water_depth_cm: None,
                impassable: false,
                note,
                approx_lat: None,
                approx_lon: None,
                verified_status: "telegram_field_confirm".into(),
                moderation_status: "pending".into(),
            };
            if let Ok(bytes) = serde_json::to_vec(&rep) {
                let fname = format!("rep_tg_{}_{}.json", rep.dept_id, compact_utc_stamp(now_sec));
                let _ = state
                    .store
                    .write_snapshot("reports", &fname, "telegram_cb", &bytes, "ok");
            }
            state.reports.write().await.insert(0, rep);
            let _ = notifier::answer_telegram_callback(&cb.id, "Reporte registrado").await;
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": true })),
            );
        }
    }

    let _ = notifier::answer_telegram_callback(&cb.id, "Acción no reconocida").await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "recorded": false })),
    )
}

async fn handle_telegram_message(
    state: &AppState,
    msg: TelegramMessage,
) -> (StatusCode, Json<serde_json::Value>) {
    let chat_id = msg.chat.id;
    let chat = chat_id.to_string();
    let lang = normalize_lang(msg.from.as_ref().and_then(|f| f.language_code.as_deref()));
    let text = msg.text.unwrap_or_default();
    let now_sec = current_epoch_secs();

    match notifier::parse_telegram_command(&text) {
        notifier::TelegramCommand::Start(dept) => {
            let dept = dept.unwrap_or_else(|| "CEN".into());
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, dept.clone(), now_sec)
            });
            sub.dept_id = dept.clone();
            sub.active = true;
            sub.lang = lang.clone();
            sub.onboard_step = 1;
            state.subs.upsert_telegram(sub);
            notifier::send_telegram_text(
                &chat,
                &format!(
                    "👋 <b>Ára Alert</b>\n<i>Experimental · No oficial DMH</i>\n\n<b>Qué es</b>\n• Nowcast de tormentas, viento y lluvia para Paraguay\n• Cobertura: los 18 departamentos\n• Avisos breves cuando hay riesgo en tu zona\n\n<b>Para qué sirve</b>\n• Anticipar 10–60 minutos\n• Decidir: asegurar techo, mover el auto, suspender clases\n\n<b>Cómo funciona</b>\n• Satélite: ve nubes y rayos\n• Pronóstico: estima viento y lluvia\n• Estaciones: confirman en el suelo\n• Se actualiza cada 10 minutos\n\n<b>Paso 1/3 · ¿Dónde estás?</b>\nElegí tu departamento 👇",
                ),
                Some(notifier::departments_reply_markup()),
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "dept_id": dept,
                    "active": true,
                })),
            )
        }
        notifier::TelegramCommand::Zone(Some(dept)) => {
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, dept.clone(), now_sec)
            });
            sub.dept_id = dept.clone();
            sub.active = true;
            let saved = state.subs.upsert_telegram(sub);
            let label = subscribers::dept_label(&dept);
            notifier::send_telegram_text(
                &chat,
                &format!("✅ Zona actualizada a {label} ({dept})."),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "dept_id": dept,
                    "saved": saved,
                })),
            )
        }
        notifier::TelegramCommand::Zone(None) => {
            notifier::send_telegram_text(
                &chat,
                "Elegí un departamento de la lista (o enviá /zona CEN):",
                Some(notifier::departments_reply_markup()),
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
        notifier::TelegramCommand::Silence(start_h, end_h) => {
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now_sec)
            });
            sub.quiet_start_h = start_h;
            sub.quiet_end_h = end_h;
            sub.lang = lang.clone();
            state.subs.upsert_telegram(sub);
            notifier::send_telegram_text(
                &chat,
                &format!(
                    "🌙 Horas silenciosas: {start_h:02}:00–{end_h:02}:00 (hora de Asunción).\nLas alertas rojas se envían igual."
                ),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "quiet_start_h": start_h,
                    "quiet_end_h": end_h,
                })),
            )
        }
        notifier::TelegramCommand::Stop => {
            let changed = state.subs.deactivate_telegram(chat_id);
            notifier::send_telegram_text(
                &chat,
                "🔕 <b>Avisos pausados</b>\n\n• No vas a recibir mensajes\n• Reactivá con /start",
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({"ok": true, "recorded": false, "deactivated": changed})),
            )
        }
        notifier::TelegramCommand::Now => {
            let sub = state.subs.telegram_subscriber(chat_id);
            let dept = sub
                .as_ref()
                .map(|s| s.dept_id.clone())
                .unwrap_or_else(|| "CEN".into());
            let label = subscribers::dept_label(&dept);
            let mvp = build_live_mvp(&state).await;
            let alerts = feeds::evaluate_public_alerts(
                &mvp.meta.py_grid,
                &mvp.py_frames,
                &mvp.meta.data_mode,
                current_epoch_secs(),
                Some(&dept),
            );
            if let Some(alert) = alerts.iter().find(|a| a.level != "informativo") {
                notifier::dispatch_telegram_to(alert, &chat).await;
            } else {
                let next = fmt_local_hhmm(current_epoch_secs() + 600);
                notifier::send_telegram_text(
                    &chat,
                    &format!(
                        "✅ <b>Sin alertas</b>\n\n• Zona: {label}\n• Próxima actualización: {next}\n• Monitoreo: GOES-19, GFS y estaciones\n\nEl mapa muestra el detalle por capas.",
                    ),
                    Some(serde_json::json!({
                        "inline_keyboard": [[
                            { "text": "🗺 Abrir mapa", "url": format!("https://www.ara-alert.com/?dept={dept}") }
                        ]]
                    })),
                )
                .await;
            }
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false, "dept_id": dept })),
            )
        }
        notifier::TelegramCommand::History => {
            let sub = state.subs.telegram_subscriber(chat_id);
            let text = match sub {
                Some(sub) if !sub.history.is_empty() => {
                    let mut lines = vec!["🕘 <b>Últimos avisos</b>".to_string(), String::new()];
                    for item in sub.history.iter().take(5) {
                        lines.push(format!(
                            "• {} · {} · {}",
                            item.level.to_ascii_uppercase(),
                            subscribers::dept_label(&item.dept_id),
                            fmt_local_hhmm(item.sent_at_sec)
                        ));
                    }
                    lines.join("\n")
                }
                _ => {
                    "🕘 <b>Sin historial</b>\n\n• Todavía no se enviaron avisos a este chat".into()
                }
            };
            notifier::send_telegram_text(&chat, &text, None).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
        notifier::TelegramCommand::Share => {
            let sub = state.subs.telegram_subscriber(chat_id);
            let dept = sub
                .as_ref()
                .map(|s| s.dept_id.clone())
                .unwrap_or_else(|| "CEN".into());
            let url = notifier::share_url(&dept);
            notifier::send_telegram_text(
                &chat,
                "📤 <b>Compartir Ára Alert</b>\n\n• Enviá el mapa a tu grupo o familia\n• No requiere cuenta ni instalar nada",
                Some(serde_json::json!({
                    "inline_keyboard": [[{ "text": "Compartir por Telegram", "url": url }]]
                })),
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
        notifier::TelegramCommand::Snooze(hours) => {
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(
                    chat_id,
                    "CEN".into(),
                    current_epoch_secs(),
                )
            });
            sub.muted_until_sec = current_epoch_secs() + u64::from(hours) * 3600;
            state.subs.upsert_telegram(sub);
            notifier::send_telegram_text(
                &chat,
                &format!(
                    "🔕 <b>Pausa activada</b>\n\n• Sin avisos por {hours} h\n• Rojo siempre suena\n• Reactivá con /start"
                ),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false, "hours": hours })),
            )
        }
        notifier::TelegramCommand::Status => {
            let counts = state.subs.counts();
            let sub = state.subs.telegram_subscriber(chat_id);
            let dept = sub
                .as_ref()
                .map(|s| s.dept_id.clone())
                .unwrap_or_else(|| "—".into());
            let active = sub.as_ref().map(|s| s.active).unwrap_or(false);
            let level = if dept == "—" {
                None
            } else {
                let tracker = state.alert_tracker.read().await;
                tracker.by_dept.get(&dept).map(|state| state.level.clone())
            };
            let text = format!(
                "📊 <b>Estado</b>\n\n• <b>Modo:</b> {}\n• <b>Zona:</b> {} ({})\n• <b>Suscripción:</b> {}\n• <b>Nivel actual:</b> {}\n• <b>Push:</b> {}\n• <b>Telegram:</b> {} ({} activos)\n\n<i>Experimental</i>",
                if runtime::shadow_mode() { "sombra" } else { "público" },
                subscribers::dept_label(&dept),
                dept,
                if active { "activa" } else { "pausada" },
                level.unwrap_or_else(|| "sin alerta activa".into()),
                counts.push_total,
                counts.telegram_total,
                counts.telegram_active,
            );
            notifier::send_telegram_text(&chat, &text, None).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "shadow_mode": runtime::shadow_mode(),
                    "dept_id": dept,
                    "active": active,
                    "push_total": counts.push_total,
                    "telegram_total": counts.telegram_total,
                })),
            )
        }
        notifier::TelegramCommand::Help => {
            notifier::send_telegram_text(&chat, &help_text(), None).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
    }
}

async fn telegram_webhook(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Json(upd): Json<TelegramUpdate>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !webhook_secret_ok(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "unauthorized" })),
        );
    }
    if let Some(cb) = upd.callback_query {
        return handle_telegram_callback(&state, cb).await;
    }
    if let Some(msg) = upd.message {
        return handle_telegram_message(&state, msg).await;
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "recorded": false })),
    )
}

fn sanitize_hazard(raw: &str) -> String {
    match raw.trim() {
        "granizo" | "raudal" | "viento_fuerte" | "tormenta" | "sin_energia" | "arbol_caido" => {
            raw.trim().to_string()
        }
        _ => "tormenta".to_string(),
    }
}

fn sanitize_severity(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim()).unwrap_or("moderado") {
        "leve" | "moderado" | "severo" => raw.unwrap().trim().to_string(),
        _ => "moderado".to_string(),
    }
}

fn round_coord_privacy(val: Option<f64>, min: f64, max: f64) -> Option<f64> {
    val.and_then(|v| {
        if v.is_finite() && v >= min && v <= max {
            // Round to 2 decimals (~1.1 km) to protect home-level privacy
            Some((v * 100.0).round() / 100.0)
        } else {
            None
        }
    })
}

async fn submit_report(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Json(req): Json<NewReportReq>,
) -> Result<Json<CitizenReport>, (StatusCode, Json<serde_json::Value>)> {
    // Honeypot: a filled hidden field is a bot signal; reject without hinting why.
    if !req.website.trim().is_empty() {
        return Err(bad_request("invalid_request"));
    }

    let now_sec = current_epoch_secs();
    let ip = ReportGuard::client_ip(&headers);
    state.reports_guard.check(&ip, now_sec)?;

    let dept_id: String = req
        .dept_id
        .trim()
        .to_ascii_uppercase()
        .chars()
        .take(6)
        .collect();
    let hazard = sanitize_hazard(&req.hazard);
    let water_depth_cm = if hazard == "raudal" {
        req.water_depth_cm
            .filter(|v| *v > 0)
            .map(|v| v.min(300) as u8)
    } else {
        None
    };
    let impassable = hazard == "raudal" && req.impassable;
    let note: String = req.note.trim().chars().take(160).collect();
    if note.chars().count() < 3 {
        return Err(bad_request("note_too_short"));
    }
    let approx_lat = round_coord_privacy(req.lat, -28.5, -19.0);
    let approx_lon = round_coord_privacy(req.lon, -63.5, -53.5);

    let dedup_key = ReportGuard::duplicate_key(&dept_id, &hazard, &note, approx_lat, approx_lon);
    if !state.reports_guard.claim(&dedup_key, now_sec) {
        return Err((
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "ok": false,
                "error": "duplicate_recent",
                "message": "Reporte idéntico recibido hace menos de 15 minutos.",
            })),
        ));
    }

    let mut hasher = Sha256::new();
    hasher.update(dedup_key.as_bytes());
    let digest = hasher.finalize();
    let id_suffix = format!("{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2]);

    let rep = CitizenReport {
        id: format!("eswd-{}-{}", compact_utc_stamp(now_sec), id_suffix),
        timestamp_utc: format_epoch_utc(now_sec),
        dept_id,
        locality: req
            .locality
            .unwrap_or_default()
            .trim()
            .chars()
            .take(64)
            .collect(),
        hazard,
        severity: sanitize_severity(req.severity.as_deref()),
        water_depth_cm,
        impassable,
        note,
        approx_lat,
        approx_lon,
        verified_status: "unverified_eswd_draft".into(),
        moderation_status: "pending".into(),
    };
    if let Ok(bytes) = serde_json::to_vec(&rep) {
        let stamp = rep.id.strip_prefix("eswd-").unwrap_or(&rep.id);
        let fname = format!("rep_{}_{}.json", rep.dept_id, stamp);
        let _ = state
            .store
            .write_snapshot("reports", &fname, "citizen_eswd", &bytes, "ok");
    }
    let mut guard = state.reports.write().await;
    guard.insert(0, rep.clone());
    if guard.len() > 100 {
        guard.truncate(100);
    }
    Ok(Json(rep))
}

#[derive(Deserialize)]
struct ModerateReportReq {
    status: String,
}

/// Authenticated moderation of a citizen report (`pending|accepted|rejected`).
async fn moderate_report(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ModerateReportReq>,
) -> Result<Json<CitizenReport>, (StatusCode, Json<serde_json::Value>)> {
    admin_guard(&headers)?;
    let status = match req.status.trim().to_ascii_lowercase().as_str() {
        "pending" | "accepted" | "rejected" => req.status.trim().to_ascii_lowercase(),
        _ => return Err(bad_request("invalid_moderation_status")),
    };
    let mut guard = state.reports.write().await;
    let rep = guard.iter_mut().find(|r| r.id == id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "report_not_found" })),
        )
    })?;
    rep.moderation_status = status.clone();
    rep.verified_status = if status == "accepted" {
        "accepted_eswd".into()
    } else {
        "unverified_eswd_draft".into()
    };
    Ok(Json(rep.clone()))
}

fn csv_escape(s: &str) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.contains(',') || clean.contains('"') {
        format!("\"{}\"", clean.replace('"', "\"\""))
    } else {
        clean
    }
}

async fn list_reports(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ReportsQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<serde_json::Value>)> {
    let is_admin = admin_guard(&headers).is_ok();
    let status_filter = q
        .status
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    match status_filter.as_deref() {
        Some("rejected") | Some("all") if !is_admin => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "ok": false,
                    "error": "admin_only",
                    "message": "Los reportes rechazados o el historial completo requieren token de administración.",
                })),
            ));
        }
        Some("pending") | Some("accepted") | Some("rejected") | Some("all") | None => {}
        Some(_) => return Err(bad_request("invalid_status")),
    }

    let guard = state.reports.read().await;
    let dept_filter = q.dept.as_deref().map(|s| s.trim().to_ascii_uppercase());
    let filtered: Vec<CitizenReport> = guard
        .iter()
        .filter(|r| match &dept_filter {
            Some(d) if !d.is_empty() => r.dept_id.eq_ignore_ascii_case(d),
            _ => true,
        })
        .filter(|r| match status_filter.as_deref() {
            Some("all") => true,
            Some(s) => r.moderation_status == s,
            None => r.moderation_status != "rejected",
        })
        .cloned()
        .collect();

    match q.format.as_deref() {
        Some("csv") => {
            let mut csv = String::from(
                "id,timestamp_utc,dept_id,locality,hazard,severity,approx_lat,approx_lon,verified_status,moderation_status,note,water_depth_cm,impassable\n",
            );
            for r in &filtered {
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                    csv_escape(&r.id),
                    csv_escape(&r.timestamp_utc),
                    csv_escape(&r.dept_id),
                    csv_escape(&r.locality),
                    csv_escape(&r.hazard),
                    csv_escape(&r.severity),
                    r.approx_lat.map(|v| format!("{v:.2}")).unwrap_or_default(),
                    r.approx_lon.map(|v| format!("{v:.2}")).unwrap_or_default(),
                    csv_escape(&r.verified_status),
                    csv_escape(&r.moderation_status),
                    csv_escape(&r.note),
                    r.water_depth_cm.map(|v| v.to_string()).unwrap_or_default(),
                    r.impassable,
                ));
            }
            Ok((
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
                csv,
            )
                .into_response())
        }
        Some("geojson") => {
            let features: Vec<serde_json::Value> = filtered
                .iter()
                .filter_map(|r| {
                    let (lat, lon) = (r.approx_lat?, r.approx_lon?);
                    Some(serde_json::json!({
                        "type": "Feature",
                        "geometry": { "type": "Point", "coordinates": [lon, lat] },
                        "properties": {
                            "id": r.id,
                            "timestamp_utc": r.timestamp_utc,
                            "dept_id": r.dept_id,
                            "locality": r.locality,
                            "hazard": r.hazard,
                            "severity": r.severity,
                            "water_depth_cm": r.water_depth_cm,
                            "impassable": r.impassable,
                            "note": r.note,
                            "verified_status": r.verified_status,
                            "moderation_status": r.moderation_status,
                        }
                    }))
                })
                .collect();
            Ok(Json(serde_json::json!({
                "type": "FeatureCollection",
                "features": features
            }))
            .into_response())
        }
        _ => Ok(Json(filtered).into_response()),
    }
}

#[derive(Deserialize)]
struct ReverseQuery {
    lat: f64,
    lon: f64,
}

#[derive(Serialize)]
struct ReverseRes {
    label: String,
    cached: bool,
}

async fn reverse_geocode(
    state: axum::extract::State<AppState>,
    Query(q): Query<ReverseQuery>,
) -> Json<ReverseRes> {
    let key = format!("{:.3},{:.3}", q.lat, q.lon);
    {
        let cache = state.reverse_cache.read().await;
        if let Some(hit) = cache.get(&key) {
            return Json(ReverseRes {
                label: hit.clone(),
                cached: true,
            });
        }
    }

    let url = format!(
        "https://nominatim.openstreetmap.org/reverse?format=jsonv2&lat={:.5}&lon={:.5}&zoom=16&addressdetails=1&accept-language=es",
        q.lat, q.lon
    );
    let out = tokio::process::Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "5",
            "-A",
            "AraAlert/0.2 (www.ara-alert.com)",
            &url,
        ])
        .output()
        .await;

    let mut label = format!("{:.2}°, {:.2}°", q.lat, q.lon);
    if let Ok(o) = out {
        if o.status.success() {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) {
                if let Some(addr) = v.get("address") {
                    let road = addr.get("road").and_then(|x| x.as_str());
                    let hood = addr
                        .get("neighbourhood")
                        .or_else(|| addr.get("suburb"))
                        .or_else(|| addr.get("quarter"))
                        .and_then(|x| x.as_str());
                    let city = addr
                        .get("city")
                        .or_else(|| addr.get("town"))
                        .or_else(|| addr.get("village"))
                        .or_else(|| addr.get("municipality"))
                        .and_then(|x| x.as_str());
                    let dept = addr
                        .get("state")
                        .or_else(|| addr.get("region"))
                        .and_then(|x| x.as_str());
                    let country = addr.get("country").and_then(|x| x.as_str());

                    let mut parts: Vec<String> = Vec::new();
                    for item in [road, hood, city, dept, country].into_iter().flatten() {
                        if !item.is_empty() && !parts.iter().any(|p| p == item) {
                            parts.push(item.to_string());
                        }
                        if parts.len() == 4 {
                            break;
                        }
                    }
                    if !parts.is_empty() {
                        label = parts.join(", ");
                    }
                }
            }
        }
    }

    let mut cache = state.reverse_cache.write().await;
    if cache.len() > 500 {
        cache.clear();
    }
    cache.insert(key, label.clone());
    Json(ReverseRes {
        label,
        cached: false,
    })
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

#[derive(Serialize)]
struct SearchHit {
    label: String,
    lat: f64,
    lon: f64,
}

async fn search_place(Query(q): Query<SearchQuery>) -> Json<Vec<SearchHit>> {
    let query = q.q.trim();
    if query.len() < 2 {
        return Json(Vec::new());
    }
    let encoded: String = query
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect();
    let url = format!(
        "https://nominatim.openstreetmap.org/search?format=jsonv2&q={encoded},+Paraguay&limit=5&accept-language=es"
    );
    let out = tokio::process::Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "5",
            "-A",
            "AraAlert/0.2 (www.ara-alert.com)",
            &url,
        ])
        .output()
        .await;

    let mut hits = Vec::new();
    if let Ok(o) = out {
        if o.status.success() {
            if let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(&o.stdout) {
                for item in arr.into_iter().take(5) {
                    let label = item
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split(',')
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(",");
                    let lat = item
                        .get("lat")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<f64>().ok());
                    let lon = item
                        .get("lon")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<f64>().ok());
                    if let (Some(la), Some(lo)) = (lat, lon) {
                        if !label.is_empty() {
                            hits.push(SearchHit {
                                label,
                                lat: la,
                                lon: lo,
                            });
                        }
                    }
                }
            }
        }
    }
    Json(hits)
}

async fn get_goes_c13_png(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state
        .store
        .root
        .join("goes")
        .join("goes19_c13_sa_latest.png");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (StatusCode::OK, [(header::CONTENT_TYPE, "image/png")], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn get_goes_glm_json(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state.store.root.join("goes").join("goes19_glm_latest.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            b"{\"flashes\":[],\"n_flashes\":0}".to_vec(),
        )
            .into_response(),
    }
}

async fn get_goes_products_json(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state
        .store
        .root
        .join("goes")
        .join("goes19_products_latest.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            br#"{"status":"pending","note":"No quantitative GOES products yet."}"#.to_vec(),
        )
            .into_response(),
    }
}

async fn get_goes_motion_json(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state
        .store
        .root
        .join("goes")
        .join("goes19_motion_latest.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            br#"{"status":"pending","note":"No optical-flow motion artifact yet."}"#.to_vec(),
        )
            .into_response(),
    }
}

async fn get_ecmwf_numeric_json(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state.store.root.join("nwp").join("ecmwf_open_latest.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            br#"{"status":"pending","note":"No ECMWF Open Data artifact yet."}"#.to_vec(),
        )
            .into_response(),
    }
}

async fn get_goes_numeric_json(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state
        .store
        .root
        .join("goes")
        .join("goes19_numeric_latest.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            br#"{"status":"pending","note":"No quantitative GOES numeric grid yet."}"#.to_vec(),
        )
            .into_response(),
    }
}

async fn get_verification(state: axum::extract::State<AppState>) -> Json<VerificationSummary> {
    let mvp = build_live_mvp(&state).await;
    let now_sec = current_epoch_secs();
    let active_alerts = feeds::evaluate_public_alerts(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        now_sec,
        None,
    );
    let live = state.live_stations.read().await;
    let reps = state.reports.read().await;
    let archive_recent = state.store.list_recent(200).len();

    let alert_depts: std::collections::BTreeSet<String> = active_alerts
        .iter()
        .map(|a| a.area.dept_id.to_ascii_uppercase())
        .collect();
    let observed_depts: std::collections::BTreeSet<String> = reps
        .iter()
        .map(|r| r.dept_id.to_ascii_uppercase())
        .chain(
            live.stations
                .iter()
                .filter(|s| s.severity == "storm" || s.severity == "rain")
                .map(|s| s.department.to_ascii_uppercase()),
        )
        .collect();

    let hits = alert_depts.intersection(&observed_depts).count();
    let misses = observed_depts.difference(&alert_depts).count();
    let false_alarms = alert_depts.difference(&observed_depts).count();

    let pod = if hits + misses > 0 {
        Some((hits as f64) / ((hits + misses) as f64))
    } else {
        None
    };
    let far = if hits + false_alarms > 0 {
        Some((false_alarms as f64) / ((hits + false_alarms) as f64))
    } else {
        None
    };
    let csi = if hits + misses + false_alarms > 0 {
        Some((hits as f64) / ((hits + misses + false_alarms) as f64))
    } else {
        None
    };

    Json(VerificationSummary {
        protocol: "VERIFICATION_PROTOCOL.md (pre-registered shadow season)",
        shadow_mode: true,
        targets: serde_json::json!({
            "pod_min": 0.60,
            "far_max": 0.30,
            "lead_time_min": {
                "organised_mcs": 60,
                "wake_low": 45,
                "isolated_cell": 30
            }
        }),
        live_stations_count: live.n_stations,
        live_storm_reports: live.n_storm_wx,
        wake_low_triggered: live.wake_low_triggered,
        wake_low_status: live.wake_low_status.clone(),
        pressure_network_active: live.pressure_network_active,
        pressure_network_expected: live.pressure_network_expected,
        archive_entries_recent: archive_recent,
        citizen_reports_count: reps.len(),
        shadow_metrics: ShadowMetrics {
            hits,
            misses,
            false_alarms,
            pod,
            far,
            csi,
        },
    })
}

fn build_router(state: AppState, static_dir: PathBuf) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/health", get(health))
        .route("/api/mvp_hourly.json", get(get_mvp))
        .route("/api/sources", get(get_sources))
        .route("/api/archive", get(get_archive))
        .route("/api/archive/verify", get(get_archive_verify))
        .route("/api/stations/live", get(get_live_stations))
        .route("/api/stations/contribute", post(contribute_station))
        .route("/api/ingest/now", post(trigger_ingest))
        .route("/api/alerts/preview", get(preview_alert))
        .route("/api/alerts.json", get(get_alerts_json))
        .route("/api/alerts.cap.xml", get(get_alerts_cap_xml))
        .route("/api/alerts.rss", get(get_alerts_rss))
        .route("/api/alerts/subscribe", post(subscribe_shadow))
        .route("/api/alerts/unsubscribe", post(unsubscribe_push))
        .route("/api/alerts/resubscribe", post(resubscribe_push))
        .route("/api/push/vapid-key", get(get_vapid_key))
        .route("/api/notifications/status", get(get_notifications_status))
        .route("/api/notifications/dispatch", post(dispatch_notifications))
        .route("/api/alerts/test", post(post_test_alert))
        .route("/api/telegram/webhook", post(telegram_webhook))
        .route("/api/reports", get(list_reports).post(submit_report))
        .route("/api/reports/:id/moderate", post(moderate_report))
        .route("/api/verification", get(get_verification))
        .route("/api/verification/report", get(get_verification_report))
        .route("/api/reverse", get(reverse_geocode))
        .route("/api/search", get(search_place))
        .route("/api/goes/c13.png", get(get_goes_c13_png))
        .route("/api/goes/glm.json", get(get_goes_glm_json))
        .route("/api/goes/products.json", get(get_goes_products_json))
        .route("/api/goes/numeric.json", get(get_goes_numeric_json))
        .route("/api/goes/motion.json", get(get_goes_motion_json))
        .route("/api/nwp/ecmwf.json", get(get_ecmwf_numeric_json))
        .with_state(state)
        .fallback_service(ServeDir::new(&static_dir))
        .layer(CompressionLayer::new())
        .layer(CorsLayer::permissive())
}

#[tokio::main]
async fn main() {
    let payload = Arc::new(build_mvp_payload());
    let store = ArchiveStore::from_env();
    let sources = initial_sources();
    let live_stations = initial_live_stations();
    let history = Arc::new(tokio::sync::RwLock::new(PressureHistory::default()));
    let rain_history = Arc::new(tokio::sync::RwLock::new(RainHistory::default()));
    let raudal_susceptibility = std::env::var("ARA_RAUDAL_SUSCEPTIBILITY")
        .ok()
        .and_then(|p| RaudalSusceptibility::load(std::path::Path::new(&p)))
        .or_else(|| {
            RaudalSusceptibility::load(std::path::Path::new(
                "datos/static/raudal_susceptibility.json",
            ))
        });
    let nwp_data: SharedNwp = Arc::new(tokio::sync::RwLock::new(None));
    let goes_numeric = initial_goes_numeric();
    let goes_motion = initial_goes_motion();

    // Persist initial model snapshot to archive
    if let Ok(bytes) = serde_json::to_vec(&*payload) {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let fname = format!("mvp_{}.json", compact_utc_stamp(now_sec));
        let _ = store.write_snapshot("snapshots", &fname, "clima_server", &bytes, "ok");
    }

    spawn_ingest_scheduler(
        store.clone(),
        sources.clone(),
        live_stations.clone(),
        history.clone(),
        rain_history.clone(),
        nwp_data.clone(),
        goes_numeric.clone(),
        goes_motion.clone(),
    );

    let subs_store = subscribers::SubscriberStore::new();

    let state = AppState {
        payload,
        store,
        sources,
        live_stations,
        history,
        rain_history,
        nwp_data,
        goes_numeric,
        goes_motion,
        raudal_susceptibility,
        reports: Arc::new(tokio::sync::RwLock::new(Vec::new())),
        reports_guard: ReportGuard::from_env(),
        reverse_cache: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
        alert_tracker: Arc::new(tokio::sync::RwLock::new(
            notifier::AlertStateTracker::default(),
        )),
        push_subs: Arc::new(tokio::sync::RwLock::new(
            subs_store
                .push_subscribers()
                .iter()
                .map(|s| s.as_web_push())
                .collect(),
        )),
        subs: subs_store,
        last_dispatch_sec: Arc::new(tokio::sync::RwLock::new(None)),
        last_daily: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
        digest_gate: Arc::new(tokio::sync::RwLock::new(notifier::DigestGate::default())),
    };

    let auto_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            interval.tick().await;
            let _ = run_dispatch(&auto_state).await;
        }
    });

    let static_dir =
        PathBuf::from(std::env::var("ARA_WEB_DIR").unwrap_or_else(|_| "web/dist".into()));

    let app = build_router(state, static_dir.clone());

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8766);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!(
        "Ára Alert Rust clima-server listening on http://localhost:{port} (static: {})",
        static_dir.display()
    );
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::OnceLock;
    use tower::ServiceExt;

    static ENV_LOCK: Mutex<()> = Mutex::new(());
    static TEST_PAYLOAD: OnceLock<Arc<MvpPayload>> = OnceLock::new();

    fn shared_payload() -> Arc<MvpPayload> {
        TEST_PAYLOAD
            .get_or_init(|| Arc::new(build_mvp_payload()))
            .clone()
    }

    fn permissive_guard() -> ReportGuard {
        ReportGuard {
            per_ip: Arc::new(Mutex::new(HashMap::new())),
            global: Arc::new(Mutex::new(Vec::new())),
            recent: Arc::new(Mutex::new(HashMap::new())),
            per_ip_limit: 1000,
            per_ip_window_sec: 600,
            global_limit: 1000,
            global_window_sec: 60,
            dedup_window_sec: 900,
        }
    }

    fn test_state_with_guard(guard: ReportGuard) -> AppState {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ara_test_{}_{}", std::process::id(), nanos));
        AppState {
            payload: shared_payload(),
            store: ArchiveStore::new(root.join("archive")),
            sources: initial_sources(),
            live_stations: initial_live_stations(),
            history: Arc::new(tokio::sync::RwLock::new(PressureHistory::default())),
            rain_history: Arc::new(tokio::sync::RwLock::new(RainHistory::default())),
            nwp_data: Arc::new(tokio::sync::RwLock::new(None)),
            goes_numeric: initial_goes_numeric(),
            goes_motion: initial_goes_motion(),
            raudal_susceptibility: None,
            reports: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            reports_guard: guard,
            reverse_cache: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
            alert_tracker: Arc::new(tokio::sync::RwLock::new(
                notifier::AlertStateTracker::default(),
            )),
            push_subs: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            subs: subscribers::SubscriberStore::new_at(root.join("subs.json")),
            last_dispatch_sec: Arc::new(tokio::sync::RwLock::new(None)),
            last_daily: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
            digest_gate: Arc::new(tokio::sync::RwLock::new(notifier::DigestGate::default())),
        }
    }

    fn test_state() -> AppState {
        test_state_with_guard(permissive_guard())
    }

    fn test_app(state: AppState) -> Router {
        build_router(state, std::env::temp_dir().join("ara_test_static"))
    }

    fn report_body(note: &str) -> serde_json::Value {
        serde_json::json!({
            "dept_id": "CEN",
            "hazard": "granizo",
            "severity": "moderado",
            "note": note,
            "lat": -25.30,
            "lon": -57.60
        })
    }

    async fn post_json(
        app: &Router,
        uri: &str,
        body: serde_json::Value,
        ip: &str,
        token: Option<&str>,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .header("x-forwarded-for", ip);
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let request = builder.body(Body::from(body.to_string())).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    async fn get_json(
        app: &Router,
        uri: &str,
        token: Option<&str>,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder().method("GET").uri(uri);
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let request = builder.body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn live_station(severity: &str, lon: f64, lat: f64) -> surface::LiveStation {
        surface::LiveStation {
            id: "TEST".into(),
            name: "Test".into(),
            department: "CEN".into(),
            source: "TEST".into(),
            lat,
            lon,
            obs_local: String::new(),
            temp_c: None,
            rh_pct: None,
            qnh_hpa: None,
            delta_p_hpa_h: None,
            delta_p_60m_hpa_h: None,
            wind_veer_deg: None,
            wind_kmh: Some(20.0),
            gust_kmh: None,
            wind_dir_deg: Some(0.0),
            precip_mm: Some(0.0),
            rain_24h_mm: None,
            wx: None,
            severity: severity.into(),
        }
    }

    #[test]
    fn test_assimilate_grid_negative_and_positive() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let mut frames = BTreeMap::new();
        let mut frame = compute_hourly_frame(&grid, 0);
        frame.storm = vec![100; n];
        frame.rain = vec![100; n];
        frames.insert("0".to_string(), frame);

        let dry = live_station("normal", -58.5, -24.0);
        assimilate_grid(&mut frames, &grid, &[&dry], 50.0, 200.0, None);
        assert!(frames["0"].storm[4] < 100, "dry station must suppress");
        assert!(frames["0"].rain[4] < 100, "dry station must suppress");

        let mut frames2 = BTreeMap::new();
        let mut frame2 = compute_hourly_frame(&grid, 0);
        frame2.storm = vec![0; n];
        frame2.rain = vec![0; n];
        frames2.insert("0".to_string(), frame2);
        let storm = live_station("storm", -58.5, -24.0);
        assimilate_grid(&mut frames2, &grid, &[&storm], 50.0, 200.0, None);
        assert!(frames2["0"].storm[4] > 80, "storm station must boost");
    }

    #[test]
    fn test_assimilation_motion_blends_optical_at_plus_one_hour() {
        // w_obs must be the same 0.5 used by the +60 min ETA curve.
        assert!((ASSIM_OBS_WEIGHT - obs_weight(ETA_LEAD_MIN)).abs() < 1e-9);

        let steering = (36.0, 18.0);
        let obs = Some((20.0, -2.0));
        let ((u, v), source) = assimilation_motion(steering, obs, 1.0);
        assert!((u - 28.0).abs() < 1e-9, "u = 0.5*36 + 0.5*20");
        assert!((v - 8.0).abs() < 1e-9, "v = 0.5*18 + 0.5*(-2)");
        assert_eq!(source, "blend");

        // +0 h is never displaced, even when an optical vector exists.
        let ((u0, v0), source0) = assimilation_motion(steering, obs, 0.0);
        assert_eq!((u0, v0), steering);
        assert_eq!(source0, "steering");

        // Without a usable optical vector the steering vector is unchanged.
        assert_eq!(
            assimilation_motion(steering, None, 1.0),
            (steering, "steering")
        );
        // Without a usable steering vector the optical vector is used.
        assert_eq!(
            assimilation_motion((0.0, 0.0), obs, 1.0),
            ((20.0, -2.0), "obs")
        );
        // A calm optical vector is not an observation.
        assert_eq!(
            assimilation_motion(steering, Some((0.0, 0.0)), 1.0),
            (steering, "steering")
        );
        // Opposing vectors that cancel keep the steering vector.
        assert_eq!(
            assimilation_motion((10.0, 0.0), Some((-10.0, 0.0)), 1.0),
            ((10.0, 0.0), "steering")
        );
        // Neither source usable: calm, never an invented vector.
        assert_eq!(
            assimilation_motion((0.0, 0.0), None, 1.0),
            ((0.0, 0.0), "calm")
        );
    }

    #[test]
    fn test_assimilate_grid_blends_optical_only_at_plus_one_hour() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 11,
            ny: 11,
        };
        let n = grid.nx * grid.ny;
        let make_frames = || {
            let mut frames = BTreeMap::new();
            for h in ["0", "1"] {
                let mut f = compute_hourly_frame(&grid, 0);
                f.storm = vec![0; n];
                f.rain = vec![0; n];
                frames.insert(h.to_string(), f);
            }
            frames
        };
        // 80 km/h wind from the north (southward motion) plus a strong eastward
        // optical vector; the station sits on the centre cell.
        let mut st = live_station("storm", -58.5, -23.75);
        st.wind_dir_deg = Some(0.0);
        st.wind_kmh = Some(80.0);
        st.precip_mm = Some(1.0);
        let centre = 5 * grid.nx + 5;

        let mut without = make_frames();
        assimilate_grid(&mut without, &grid, &[&st], 50.0, 300.0, None);
        let mut with = make_frames();
        assimilate_grid(&mut with, &grid, &[&st], 50.0, 300.0, Some((400.0, 0.0)));

        // +0 h must be identical with and without the optical vector.
        assert_eq!(with["0"].storm, without["0"].storm);
        assert_eq!(with["0"].rain, without["0"].rain);
        // At +1 h the blend moves the influence east, so the station cell gets
        // a smaller boost than the pure steering (southward) case.
        assert!(without["1"].storm[centre] > 0);
        assert!(with["1"].storm[centre] < without["1"].storm[centre]);
    }

    #[test]
    fn test_goes_glm_flash_density_feeds_the_hazard_pass() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let base_goes = GoesNumeric {
            frame_utc: "2026-12-12T02:40:20Z".into(),
            bbox: grid.bbox,
            nx: grid.nx,
            ny: grid.ny,
            bt_c13_c: vec![Some(-80.0); n],
            btd_c08_c13_k: vec![Some(0.0); n],
            btd_c13_c15_k: vec![Some(0.0); n],
            cooling_k_per_min: vec![Some(0.0); n],
            glm_flash_density: vec![Some(20.0); n],
        };
        assert_eq!(
            goes_field_at(&base_goes, &base_goes.glm_flash_density, -58.5, -24.0),
            Some(20.0)
        );

        let make_frames = || {
            let mut frames = BTreeMap::new();
            let mut frame = compute_hourly_frame(&grid, 0);
            frame.cape_jkg = Some(vec![2000; n]);
            frame.cin_jkg = Some(vec![0; n]);
            frame.shear_0_6km_ms = Some(vec![20.0; n]);
            frame.freezing_level_m = Some(vec![3800.0; n]);
            frame.lapse_700_500_c_km = Some(vec![7.0; n]);
            frame.ens_rain_1mm = Some(vec![0.2; n]);
            frame.ens_rain_15mm = Some(vec![0.1; n]);
            frame.ens_gust_70kmh = Some(vec![0.2; n]);
            frames.insert("0".to_string(), frame);
            frames
        };

        let mut without = make_frames();
        recompute_live_hazards(&mut without, &grid, None);
        let mut with_glm = make_frames();
        recompute_live_hazards(&mut with_glm, &grid, Some(&base_goes));
        assert!(
            with_glm["0"].storm[4] > without["0"].storm[4],
            "cold top + GLM flash density must raise the storm hazard"
        );

        // An empty GLM array samples as no data; without a lightning count the
        // cold top alone does not enter the GOES/GLM branch.
        let no_glm = GoesNumeric {
            glm_flash_density: Vec::new(),
            ..base_goes
        };
        assert_eq!(
            goes_field_at(&no_glm, &no_glm.glm_flash_density, -58.5, -24.0),
            None
        );
        let mut empty_glm = make_frames();
        recompute_live_hazards(&mut empty_glm, &grid, Some(&no_glm));
        assert_eq!(empty_glm["0"].storm, without["0"].storm);
    }

    #[test]
    fn test_live_soil_moisture_raises_the_raudal_risk() {
        // A 3x3 grid centred on Asunción, where the static urban-basin weight
        // is near 1.0.
        let grid = GridSpec {
            bbox: [-57.7, -25.4, -57.5, -25.2],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let make_frames = |soilw: f32, p15: f32, p30: f32| {
            let mut frames = BTreeMap::new();
            let mut frame = compute_hourly_frame(&grid, 0);
            frame.cape_jkg = Some(vec![1000; n]);
            frame.ens_rain_1mm = Some(vec![1.0; n]);
            frame.ens_rain_15mm = Some(vec![p15; n]);
            frame.ens_rain_30mm = Some(vec![p30; n]);
            frame.ens_gust_70kmh = Some(vec![0.0; n]);
            frame.soil_moisture_0_10cm = Some(vec![Some(soilw); n]);
            frames.insert("0".to_string(), frame);
            frames
        };
        let mut dry = make_frames(0.05, 1.0, 0.0);
        let mut wet = make_frames(0.40, 1.0, 0.0);
        let mut masked = make_frames(0.05, 1.0, 0.0);
        masked.get_mut("0").unwrap().soil_moisture_0_10cm = Some(vec![None; n]);
        let mut p30 = make_frames(0.40, 0.8, 1.0);
        let mut no_p30 = make_frames(0.40, 0.8, 0.0);
        recompute_live_hazards(&mut dry, &grid, None);
        recompute_live_hazards(&mut wet, &grid, None);
        recompute_live_hazards(&mut masked, &grid, None);
        recompute_live_hazards(&mut p30, &grid, None);
        recompute_live_hazards(&mut no_p30, &grid, None);
        assert!(
            dry["0"].flash_flood[4] >= 55,
            "dry urban raudal must reach the high band, got {}",
            dry["0"].flash_flood[4]
        );
        assert!(
            wet["0"].flash_flood[4] > dry["0"].flash_flood[4],
            "wet soil must raise the raudal risk"
        );
        assert_eq!(
            masked["0"].flash_flood, dry["0"].flash_flood,
            "a masked soil cell must fall back to the dry floor, not saturate"
        );
        assert!(
            p30["0"].flash_flood[4] > no_p30["0"].flash_flood[4],
            "P30 must add the bounded intensity bonus"
        );
    }

    #[test]
    fn test_raudal_susceptibility_samples_and_keeps_nulls() {
        let grid = RaudalSusceptibility {
            product: "raudal_susceptibility".into(),
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 2,
            ny: 1,
            weight: vec![Some(0.4), None],
        };
        assert_eq!(grid.at(-63.0, -24.0), Some(0.4));
        assert_eq!(grid.at(-54.0, -24.0), None);
        assert_eq!(grid.at(-70.0, -24.0), None);
    }

    #[test]
    fn test_station_antecedent_uses_nearest_within_radius() {
        let mut near = live_station("rain", -57.6, -25.3);
        near.rain_24h_mm = Some(42.0);
        let mut far = live_station("rain", -56.0, -25.3);
        far.rain_24h_mm = Some(90.0);
        let stations = vec![near, far];
        assert_eq!(
            station_antecedent_mm(Some(&stations), -57.6, -25.3, 60.0),
            Some(42.0)
        );
        // A station with no rain archive is not used.
        let mut dry = live_station("rain", -57.6, -25.3);
        dry.rain_24h_mm = None;
        assert_eq!(
            station_antecedent_mm(Some(&[dry]), -57.6, -25.3, 60.0),
            None
        );
        assert_eq!(station_antecedent_mm(None, -57.6, -25.3, 60.0), None);
    }

    #[test]
    fn test_corfidi_at_samples_grid() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let mut frame = compute_hourly_frame(&grid, 0);
        frame.corfidi_u = Some(vec![10.0; n]);
        frame.corfidi_v = Some(vec![5.0; n]);
        let (u, v) = corfidi_at(&frame, &grid, -58.5, -24.0).unwrap();
        assert!((u - 36.0).abs() < 1e-9);
        assert!((v - 18.0).abs() < 1e-9);
        frame.corfidi_u = None;
        assert!(corfidi_at(&frame, &grid, -58.5, -24.0).is_none());
    }

    #[test]
    fn test_project_motion_northward_and_southward() {
        // One hour at 110.57 km/h along the meridian is one degree of latitude.
        let (lon_n, lat_n) = project_motion(-58.0, -25.0, 0.0, 110.57, 60.0, 10.0).unwrap();
        assert!((lon_n + 58.0).abs() < 1e-9);
        assert!(
            (lat_n + 24.0).abs() < 1e-9,
            "northward wind must move north"
        );

        let (lon_s, lat_s) = project_motion(-58.0, -25.0, 0.0, -110.57, 60.0, 10.0).unwrap();
        assert!((lon_s + 58.0).abs() < 1e-9);
        assert!(
            (lat_s + 26.0).abs() < 1e-9,
            "southward wind must move south"
        );
    }

    #[test]
    fn test_project_motion_caps_displacement_and_rejects_calm() {
        let (lon1, lat1) = project_motion(
            -58.0,
            -25.0,
            500.0,
            500.0,
            ETA_LEAD_MIN,
            ETA_MAX_DISPLACEMENT_DEG,
        )
        .unwrap();
        let displacement = (lon1 + 58.0).hypot(lat1 + 25.0);
        assert!(
            displacement <= ETA_MAX_DISPLACEMENT_DEG + 1e-9,
            "displacement must be capped, got {displacement}"
        );
        assert!(displacement > ETA_MAX_DISPLACEMENT_DEG - 1e-6);

        assert!(project_motion(-58.0, -25.0, 0.0, 0.0, 60.0, 1.2).is_none());
        assert!(project_motion(-58.0, -25.0, 10.0, 10.0, 0.0, 1.2).is_none());
    }

    #[test]
    fn test_station_eta_motion_prefers_corfidi_then_wind() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let mut frames = BTreeMap::new();
        let mut frame = compute_hourly_frame(&grid, 0);
        frame.corfidi_u = Some(vec![10.0; n]);
        frame.corfidi_v = Some(vec![5.0; n]);
        frames.insert("0".to_string(), frame);

        let st = live_station("storm", -58.5, -24.0);
        let (u, v) = station_eta_motion(&frames, &grid, &st).unwrap();
        assert!((u - 36.0).abs() < 1e-9);
        assert!((v - 18.0).abs() < 1e-9);

        // With no NWP frames the observed north wind (from 0°) moves south.
        let empty = BTreeMap::new();
        let (u, v) = station_eta_motion(&empty, &grid, &st).unwrap();
        assert!(u.abs() < 1e-9);
        assert!((v + 20.0).abs() < 1e-9);
    }

    #[test]
    fn test_obs_weight_curve_matches_documented_weights() {
        assert!((obs_weight(0.0) - 1.0).abs() < 1e-9);
        assert!((obs_weight(30.0) - 0.75).abs() < 1e-9);
        assert!((obs_weight(60.0) - 0.5).abs() < 1e-9);
        assert!((obs_weight(120.0) - 0.25).abs() < 1e-9);
        assert_eq!(obs_weight(180.0), 0.0);
        assert_eq!(obs_weight(240.0), 0.0);
        assert_eq!(obs_weight(-5.0), 1.0);
        assert_eq!(obs_weight(f64::NAN), 0.0);
    }

    #[test]
    fn test_blend_motion_uses_half_observation_at_sixty_minutes() {
        let w = obs_weight(ETA_LEAD_MIN);
        assert!((w - 0.5).abs() < 1e-9);
        let ((u, v), source) = blend_motion(Some((10.0, 4.0)), Some((20.0, -2.0)), w).unwrap();
        assert!((u - 15.0).abs() < 1e-9, "u = 0.5*10 + 0.5*20");
        assert!((v - 1.0).abs() < 1e-9, "v = 0.5*4 + 0.5*(-2)");
        assert_eq!(source, "blend");
    }

    #[test]
    fn test_blend_motion_falls_back_to_nwp_without_valid_observation() {
        let nwp = Some((10.0, 4.0));
        assert_eq!(blend_motion(nwp, None, 0.5), Some(((10.0, 4.0), "nwp")));
        assert_eq!(
            blend_motion(nwp, Some((f64::NAN, 2.0)), 0.5),
            Some(((10.0, 4.0), "nwp"))
        );
        assert_eq!(
            blend_motion(nwp, Some((0.0, 0.0)), 0.5),
            Some(((10.0, 4.0), "nwp")),
            "calm observation is not blended"
        );
        assert_eq!(
            blend_motion(nwp, Some((30.0, 30.0)), 0.0),
            Some(((10.0, 4.0), "nwp")),
            "zero observation weight keeps NWP"
        );
        assert_eq!(
            blend_motion(None, Some((20.0, -2.0)), 0.5),
            Some(((20.0, -2.0), "obs"))
        );
        assert_eq!(blend_motion(None, None, 0.5), None);

        let ((u, v), source) = blend_motion(nwp, Some((20.0, -2.0)), 1.0).unwrap();
        assert!((u - 20.0).abs() < 1e-9 && (v + 2.0).abs() < 1e-9);
        assert_eq!(source, "obs");
    }

    #[test]
    fn test_goes_numeric_btd_and_cooling_are_sampled_on_the_same_grid() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let goes = GoesNumeric {
            frame_utc: "2026-12-12T02:40:20Z".into(),
            bbox: grid.bbox,
            nx: grid.nx,
            ny: grid.ny,
            bt_c13_c: vec![Some(-45.0); n],
            btd_c08_c13_k: vec![Some(6.0); n],
            btd_c13_c15_k: vec![Some(2.0); n],
            cooling_k_per_min: vec![Some(-2.0); n],
            glm_flash_density: Vec::new(),
        };
        let mut frames = BTreeMap::new();
        let mut frame = compute_hourly_frame(&grid, 0);
        frame.cape_jkg = Some(vec![2000; n]);
        frame.cin_jkg = Some(vec![0; n]);
        frame.shear_0_6km_ms = Some(vec![20.0; n]);
        frame.freezing_level_m = Some(vec![3800.0; n]);
        frame.lapse_700_500_c_km = Some(vec![7.0; n]);
        frames.insert("0".to_string(), frame);

        let mut without = frames.clone();
        recompute_live_hazards(&mut without, &grid, None);
        recompute_live_hazards(&mut frames, &grid, Some(&goes));
        assert!(
            frames["0"].storm[4] > without["0"].storm[4],
            "BTD and cooling must raise the storm hazard"
        );
        // The BT grid is in degrees C and the sampler must convert to kelvin.
        assert!((goes_bt_at(Some(&goes), -58.5, -24.0).unwrap() - 228.15).abs() < 1e-4);
        assert_eq!(
            goes_field_at(&goes, &goes.cooling_k_per_min, -58.5, -24.0),
            Some(-2.0)
        );
        // A scalar-null cooling array is parsed as empty and samples as no data.
        let no_cooling = GoesNumeric {
            cooling_k_per_min: Vec::new(),
            ..goes
        };
        assert_eq!(
            goes_field_at(&no_cooling, &no_cooling.cooling_k_per_min, -58.5, -24.0),
            None
        );
    }

    #[test]
    fn test_bearing_and_cardinal() {
        assert!((bearing_to_deg(0.0, 1.0) - 0.0).abs() < 1e-9);
        assert_eq!(cardinal(bearing_to_deg(0.0, 1.0)), "N");
        assert!((bearing_to_deg(1.0, 0.0) - 90.0).abs() < 1e-9);
        assert_eq!(cardinal(bearing_to_deg(1.0, 0.0)), "E");
        assert_eq!(cardinal(359.0), "N");
        assert_eq!(cardinal(225.0), "SW");
    }

    #[test]
    fn test_recompute_live_hazards_uses_physical_fields() {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 3,
            ny: 3,
        };
        let n = grid.nx * grid.ny;
        let mut frames = BTreeMap::new();
        let mut frame = compute_hourly_frame(&grid, 0);
        frame.cape_jkg = Some(vec![2400; n]);
        frame.cin_jkg = Some(vec![0; n]);
        frame.shear_0_6km_ms = Some(vec![22.0; n]);
        frame.freezing_level_m = Some(vec![3800.0; n]);
        frame.lapse_700_500_c_km = Some(vec![7.0; n]);
        frame.ens_rain_1mm = Some(vec![0.85; n]);
        frame.ens_rain_15mm = Some(vec![0.60; n]);
        frame.ens_gust_70kmh = Some(vec![0.55; n]);
        frames.insert("0".to_string(), frame);
        recompute_live_hazards(&mut frames, &grid, None);
        let f = &frames["0"];
        assert!(f.storm.iter().all(|&v| v > 80));
        assert!(f.hail_proxy.iter().all(|&v| v > 40));
        assert!(f.wind_gust.iter().all(|&v| v > 50));
    }

    #[test]
    fn test_etag_is_stable_and_quoted() {
        let a = etag_for("same body");
        let b = etag_for("same body");
        let c = etag_for("other body");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with('"') && a.ends_with('"'));
    }

    #[test]
    fn test_feed_response_returns_304_on_if_none_match() {
        let body = "{\"ok\":true}".to_string();
        let etag = etag_for(&body);
        let mut headers = HeaderMap::new();
        headers.insert(
            header::IF_NONE_MATCH,
            axum::http::HeaderValue::from_str(&etag).unwrap(),
        );
        let response = feed_response(&headers, body, "application/json");
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    }

    #[test]
    fn test_feed_response_returns_200_without_match() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::IF_NONE_MATCH,
            axum::http::HeaderValue::from_static("\"stale\""),
        );
        let response = feed_response(&headers, "{}".into(), "application/json");
        assert_eq!(response.status(), StatusCode::OK);
    }

    fn test_report_guard() -> ReportGuard {
        ReportGuard {
            per_ip: Arc::new(Mutex::new(HashMap::new())),
            global: Arc::new(Mutex::new(Vec::new())),
            recent: Arc::new(Mutex::new(HashMap::new())),
            per_ip_limit: 2,
            per_ip_window_sec: 60,
            global_limit: 10,
            global_window_sec: 60,
            dedup_window_sec: 900,
        }
    }

    #[test]
    fn test_report_guard_enforces_per_ip_window() {
        let guard = test_report_guard();
        assert!(guard.check("1.1.1.1", 1000).is_ok());
        assert!(guard.check("1.1.1.1", 1001).is_ok());
        let blocked = guard.check("1.1.1.1", 1002).unwrap_err();
        assert_eq!(blocked.0, StatusCode::TOO_MANY_REQUESTS);
        // A different IP is unaffected.
        assert!(guard.check("2.2.2.2", 1003).is_ok());
        // The window slides: after 60 s the first two timestamps are stale.
        assert!(guard.check("1.1.1.1", 1062).is_ok());
    }

    #[test]
    fn test_report_guard_dedup_window() {
        let guard = test_report_guard();
        let key = ReportGuard::duplicate_key(
            "CEN",
            "granizo",
            "  Granizo   grande ",
            Some(-25.3),
            Some(-57.6),
        );
        // Atomic claim: the first call wins, the retry is rejected, and the
        // window expires after `dedup_window_sec`.
        assert!(guard.claim(&key, 2000));
        assert!(!guard.claim(&key, 2001));
        assert!(guard.claim(&key, 2901));

        assert!(guard.claim("claim-key", 3000));
        assert!(!guard.claim("claim-key", 3001));
        assert!(guard.claim("claim-key", 3901));
    }

    #[test]
    fn test_report_guard_extracts_proxy_client_ip() {
        let mut headers = HeaderMap::new();
        headers.insert("cf-connecting-ip", "203.0.113.9".parse().unwrap());
        assert_eq!(ReportGuard::client_ip(&headers), "203.0.113.9");

        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.4, 10.0.0.1".parse().unwrap());
        assert_eq!(ReportGuard::client_ip(&headers), "198.51.100.4");

        assert_eq!(ReportGuard::client_ip(&HeaderMap::new()), "unknown");
    }

    #[tokio::test]
    async fn test_reports_http_dedup_honeypot_and_validation() {
        let app = test_app(test_state());

        let (status, report) = post_json(
            &app,
            "/api/reports",
            report_body("Granizo grande en Luque"),
            "203.0.113.10",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["moderation_status"], "pending");
        assert!(report["id"]
            .as_str()
            .unwrap_or_default()
            .starts_with("eswd-"));

        let (status, body) = post_json(
            &app,
            "/api/reports",
            report_body("Granizo grande en Luque"),
            "203.0.113.10",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], "duplicate_recent");

        let mut honeypot = report_body("Reporte de prueba bot");
        honeypot["website"] = serde_json::json!("http://spam.example");
        let (status, _) = post_json(&app, "/api/reports", honeypot, "203.0.113.10", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, body) = post_json(
            &app,
            "/api/reports",
            report_body("ab"),
            "203.0.113.10",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "note_too_short");
    }

    #[tokio::test]
    async fn test_raudal_report_carries_depth_and_impassable() {
        let app = test_app(test_state());

        let mut body = report_body("Raudal en Av. España");
        body["hazard"] = serde_json::json!("raudal");
        body["water_depth_cm"] = serde_json::json!(45);
        body["impassable"] = serde_json::json!(true);
        let (status, report) = post_json(&app, "/api/reports", body, "203.0.113.12", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["water_depth_cm"], 45);
        assert_eq!(report["impassable"], true);

        // Raudal-only fields are ignored for a non-raudal hazard.
        let mut hail = report_body("Granizo grande en Luque");
        hail["water_depth_cm"] = serde_json::json!(45);
        hail["impassable"] = serde_json::json!(true);
        let (status, report) = post_json(&app, "/api/reports", hail, "203.0.113.13", None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(report["water_depth_cm"].is_null());
        assert_eq!(report["impassable"], false);
    }

    #[tokio::test]
    async fn test_reports_http_rate_limit_per_ip() {
        let mut guard = permissive_guard();
        guard.per_ip_limit = 2;
        let app = test_app(test_state_with_guard(guard));

        let (first, _) = post_json(
            &app,
            "/api/reports",
            report_body("Viento fuerte uno"),
            "198.51.100.7",
            None,
        )
        .await;
        let (second, _) = post_json(
            &app,
            "/api/reports",
            report_body("Viento fuerte dos"),
            "198.51.100.7",
            None,
        )
        .await;
        let (third, body) = post_json(
            &app,
            "/api/reports",
            report_body("Viento fuerte tres"),
            "198.51.100.7",
            None,
        )
        .await;
        assert_eq!(first, StatusCode::OK);
        assert_eq!(second, StatusCode::OK);
        assert_eq!(third, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(body["error"], "rate_limited");
        assert!(body["retry_after_sec"].as_u64().unwrap_or(0) >= 1);

        let (other_ip, _) = post_json(
            &app,
            "/api/reports",
            report_body("Viento fuerte cuatro"),
            "198.51.100.8",
            None,
        )
        .await;
        assert_eq!(other_ip, StatusCode::OK);
    }

    #[tokio::test]
    async fn test_reports_http_moderation_flow() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("ARA_ADMIN_TOKEN", "test-admin-token");
        let app = test_app(test_state());

        let (status, report) = post_json(
            &app,
            "/api/reports",
            report_body("Árbol caído sobre la ruta"),
            "203.0.113.11",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let id = report["id"].as_str().unwrap_or_default().to_string();
        let moderate_uri = format!("/api/reports/{id}/moderate");

        let (status, _) = post_json(
            &app,
            &moderate_uri,
            serde_json::json!({"status": "rejected"}),
            "203.0.113.11",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = post_json(
            &app,
            &moderate_uri,
            serde_json::json!({"status": "rejected"}),
            "203.0.113.11",
            Some("wrong-token"),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = post_json(
            &app,
            &moderate_uri,
            serde_json::json!({"status": "maybe"}),
            "203.0.113.11",
            Some("test-admin-token"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = post_json(
            &app,
            "/api/reports/does-not-exist/moderate",
            serde_json::json!({"status": "rejected"}),
            "203.0.113.11",
            Some("test-admin-token"),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, body) = post_json(
            &app,
            &moderate_uri,
            serde_json::json!({"status": "rejected"}),
            "203.0.113.11",
            Some("test-admin-token"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["moderation_status"], "rejected");

        // Rejected reports disappear from the public feed.
        let (status, public) = get_json(&app, "/api/reports", None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(public
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != id.as_str()));

        // The rejected filter requires the admin token.
        let (status, _) = get_json(&app, "/api/reports?status=rejected", None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, admin_list) = get_json(
            &app,
            "/api/reports?status=rejected",
            Some("test-admin-token"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(admin_list
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id.as_str()));

        std::env::remove_var("ARA_ADMIN_TOKEN");
    }
}
