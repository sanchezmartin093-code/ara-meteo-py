//! Ára Alert Production Server (Rust + Axum + Rayon + Archive + Live Ingest).
//! Computes South America / Paraguay hourly hazard grids in parallel via Rayon,
//! archives surface + hourly snapshots in `datos/archive/`, and serves `web/dist`.

mod alerts;
mod archive;
mod assistant;
mod assistant_guards;
mod email;
mod feeds;
mod geocode;
mod goes_routes;
mod http;
mod ingest;
mod notifier;
mod reports;
mod runtime;
mod subscribers;
mod surface;
mod telegram;
mod verification;

use archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use axum::{
    extract::{Path, Query},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use clima_core::{
    compute_hazard_cell, compute_hourly_frame, compute_raudal_risk, detect_wake_low,
    raudal_hotspot_weight, soil_moisture_to_antecedent_mm, urban_basin_weight, BBox, CellInputs,
    GridSpec, HourlyFrame, RaudalInputs, StationPressureObs, PARAGUAY_GRID_NX, PARAGUAY_GRID_NY,
};
use flate2::write::GzEncoder;
use flate2::Compression;
use ingest::{
    initial_goes_motion, initial_goes_numeric, initial_live_stations, initial_sources,
    run_ingest_cycle, spawn_ingest_scheduler, GoesMotion, GoesNumeric, SharedGoesMotion,
    SharedGoesNumeric, SharedLiveStations, SharedNwp, SharedPressureHistory, SharedRainHistory,
    SharedSources,
};
use rayon::prelude::*;
use reports::{CitizenReport, ReportGuard};
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use surface::{LiveStationsSnapshot, PressureHistory, RainHistory, RecentBurst};
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

const FORECAST_HOURS: [u32; 25] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];

/// Keep only hourly leads from "now" (`floor((now - cycle) / 1h)`) up to +24h,
/// falling back to the full lead list when fewer than 6 leads remain (e.g. stale/test fixtures).
pub(crate) fn trim_live_horizon(hours: &[u32], cycle_utc: &str, now_sec: u64) -> Vec<u32> {
    let Some(cycle_epoch) = surface::parse_utc_to_epoch(cycle_utc) else {
        return hours.to_vec();
    };
    let min_lead = if now_sec >= cycle_epoch {
        ((now_sec - cycle_epoch) / 3600) as u32
    } else {
        0
    };
    let max_lead = min_lead.saturating_add(24);
    let trimmed: Vec<u32> = hours
        .iter()
        .copied()
        .filter(|&h| h >= min_lead && h <= max_lead)
        .collect();
    if trimmed.len() >= 6 {
        trimmed
    } else {
        hours.to_vec()
    }
}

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

/// HAZARD_MODEL_VERSION: identifies the hazard/pipeline configuration that
/// produced a snapshot. Continuous station verification scores only snapshots
/// carrying a version (legacy snapshots archived before the GEFS APCP and
/// multi-model QPF fixes are kept in the archive but excluded by default), so
/// a model change can be compared against the previous era instead of being
/// silently mixed into one aggregate.
const HAZARD_MODEL_VERSION: &str = "qpf-v3-ecmwf-blend";

#[derive(Serialize, Clone)]
struct MvpMeta {
    product: &'static str,
    engine: &'static str,
    /// Version of the hazard/QPF pipeline; absent in legacy snapshots.
    hazard_model_version: &'static str,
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

#[derive(Serialize, Clone, Default)]
struct LeadSummary {
    rain: u8,
    storm: u8,
    wind_gust: u8,
    hail_proxy: u8,
    flash_flood: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    rain_any: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rain_torrential: Option<u8>,
    peak: u8,
}

#[derive(Serialize)]
struct BinaryInfo {
    magic: &'static str,
    version: u8,
    header_bytes: usize,
    hazard_fields: [&'static str; 7],
    u16_fields: [&'static str; 5],
    trailing_flag: &'static str,
    scales: serde_json::Value,
}

#[derive(Serialize)]
struct MvpMetaResponse {
    meta: MvpMeta,
    stations: Vec<StationInfo>,
    eta_vectors: Vec<EtaVector>,
    /// Per-domain, per-lead compact maxima so the timeline sparkline and
    /// layer summaries do not need the full grids.
    lead_summaries: BTreeMap<String, BTreeMap<String, LeadSummary>>,
    binary: BinaryInfo,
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
            hazard_model_version: HAZARD_MODEL_VERSION,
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
    /// Optional 250 m Asunción/Gran Asunción overlay; sampled first and then
    /// the national 165x165 grid is used as fallback when null/outside.
    #[serde(skip)]
    local: Option<Box<RaudalSusceptibility>>,
}

impl RaudalSusceptibility {
    fn from_path(path: &std::path::Path, products: &[&str]) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let grid: Self = serde_json::from_slice(&bytes).ok()?;
        if !products.contains(&grid.product.as_str()) {
            return None;
        }
        if grid.nx == 0 || grid.ny == 0 || grid.weight.len() != grid.nx * grid.ny {
            return None;
        }
        Some(grid)
    }

    fn load(path: &std::path::Path) -> Option<Self> {
        Self::from_path(path, &["raudal_susceptibility"])
    }

    fn load_local(path: &std::path::Path) -> Option<Self> {
        Self::from_path(path, &["raudal_susceptibility_local"])
    }

    fn with_local(mut self, local: Option<Self>) -> Self {
        self.local = local.map(Box::new);
        self
    }

    fn at(&self, lon: f64, lat: f64) -> Option<f32> {
        if let Some(local) = self.local.as_deref() {
            if let Some(weight) = local.at_raw(lon, lat) {
                return Some(weight);
            }
        }
        self.at_raw(lon, lat)
    }

    fn at_raw(&self, lon: f64, lat: f64) -> Option<f32> {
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
struct CachedMvpPayload {
    signature: String,
    payload: Arc<MvpPayload>,
}

#[derive(Clone)]
struct AppState {
    payload: Arc<MvpPayload>,
    mvp_cache: Arc<tokio::sync::RwLock<Option<CachedMvpPayload>>>,
    mvp_build_lock: Arc<tokio::sync::Mutex<()>>,
    store: ArchiveStore,
    http: reqwest::Client,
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
    email_guard: ReportGuard,
    reverse_cache: Arc<tokio::sync::RwLock<BTreeMap<String, String>>>,
    alert_tracker: Arc<tokio::sync::RwLock<notifier::AlertStateTracker>>,
    push_subs: Arc<tokio::sync::RwLock<Vec<notifier::WebPushSubscription>>>,
    subs: subscribers::SubscriberStore,
    last_dispatch_sec: Arc<tokio::sync::RwLock<Option<u64>>>,
    last_daily: Arc<tokio::sync::RwLock<BTreeMap<i64, String>>>,
    last_email_daily: Arc<tokio::sync::RwLock<BTreeMap<String, String>>>,
    digest_gate: Arc<tokio::sync::RwLock<notifier::DigestGate>>,
    assistant: assistant::AssistantService,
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

fn nowcast_artifact_candidates(env_path: Option<PathBuf>, filename: &str) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = env_path {
        candidates.push(path);
    }
    if let Ok(dir) = std::env::var("ARA_ARTIFACTS_DIR") {
        candidates.push(PathBuf::from(dir).join(filename));
    }
    if let Ok(dir) = std::env::var("ARA_WEB_DIR") {
        candidates.push(PathBuf::from(dir).join("data").join(filename));
    }
    // Production OCI container mounts the host's generated outputs here (ro).
    candidates.push(PathBuf::from("artifacts").join(filename));
    candidates.push(PathBuf::from("web/public/data").join(filename));
    candidates.push(PathBuf::from("web/dist/data").join(filename));
    candidates.push(PathBuf::from("datos/outputs").join(filename));
    candidates
}

/// True when any candidate path for an artifact already exists on disk.
fn artifact_available_in(candidates: &[PathBuf]) -> bool {
    candidates.iter().any(|path| path.is_file())
}

fn artifact_available(env_key: &str, filename: &str) -> bool {
    let env_path = std::env::var(env_key).ok().map(PathBuf::from);
    artifact_available_in(&nowcast_artifact_candidates(env_path, filename))
}

/// Capability discovery for the PWA. The nowcast artifacts are produced by
/// offline pipelines, so they are legitimately absent most of the time; clients
/// ask here before requesting an endpoint that would answer 404.
async fn get_capabilities() -> Json<serde_json::Value> {
    let deterministic =
        artifact_available("ARA_DETERMINISTIC_NOWCAST", "deterministic_nowcast.json");
    let ensemble = artifact_available("ARA_SHORT_RANGE_ENSEMBLE", "short_range_ensemble.json");
    let inputs = artifact_available("ARA_NOWCAST_INPUTS", "nowcast_inputs.json");
    let sectoral = artifact_available("ARA_SECTORAL_IMPACTS", "sectoral_impacts.json");
    let raudal_calibration =
        artifact_available("ARA_RAUDAL_CALIBRATION", "raudal_calibration.json");
    let p2_readiness = artifact_available("ARA_P2_READINESS", "p2_readiness.json");
    let weathernext =
        artifact_available("ARA_WEATHERNEXT", "weathernext_medium_range.json");
    let flood_gauges = artifact_available("ARA_FLOOD_GAUGES", "flood_gauges.json");
    let station_verification = artifact_available(
        "ARA_STATION_VERIFICATION",
        "station_verification.json",
    );
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Json(serde_json::json!({
        "generated_utc": format_epoch_utc(now_sec),
        "nowcast": {
            "inputs": inputs,
            "deterministic": deterministic,
            "ensemble": ensemble,
            "sectoral": sectoral,
            "raudal_calibration": raudal_calibration,
            "p2_readiness": p2_readiness,
            "weathernext": weathernext,
            "station_verification": station_verification,
            "available": deterministic || ensemble || inputs || sectoral || raudal_calibration || p2_readiness || weathernext || station_verification,
        },
        "hydro": {
            "flood_gauges": flood_gauges,
            "available": flood_gauges,
        },
        "official_authority": "DMH-DINAC Paraguay (experimental, non-official)",
        "shadow_mode": runtime::shadow_mode(),
    }))
}

async fn serve_nowcast_artifact_from(
    env_path: Option<PathBuf>,
    filename: &str,
    label: &str,
) -> axum::response::Response {
    for path in nowcast_artifact_candidates(env_path, filename) {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                bytes,
            )
                .into_response();
        }
    }

    let body = serde_json::json!({
        "status": "pending",
        "artifact": label,
        "note": "Run the corresponding make target first (catalog/nowcast/ensemble/verify).",
        "official_authority": "DMH-DINAC Paraguay (experimental, non-official)",
        "shadow_mode": runtime::shadow_mode(),
    });
    (
        StatusCode::NOT_FOUND,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        serde_json::to_vec(&body).unwrap_or_default(),
    )
        .into_response()
}

async fn serve_nowcast_artifact(
    env_key: &str,
    filename: &str,
    label: &str,
) -> axum::response::Response {
    let env_path = std::env::var(env_key).ok().map(PathBuf::from);
    serve_nowcast_artifact_from(env_path, filename, label).await
}

async fn get_nowcast_inputs() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_NOWCAST_INPUTS",
        "nowcast_inputs.json",
        "nowcast_inputs.json",
    )
    .await
}

async fn get_deterministic_nowcast() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_DETERMINISTIC_NOWCAST",
        "deterministic_nowcast.json",
        "deterministic_nowcast.json",
    )
    .await
}

async fn get_short_range_ensemble() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_SHORT_RANGE_ENSEMBLE",
        "short_range_ensemble.json",
        "short_range_ensemble.json",
    )
    .await
}

async fn get_sectoral_impacts() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_SECTORAL_IMPACTS",
        "sectoral_impacts.json",
        "sectoral_impacts.json",
    )
    .await
}

async fn get_raudal_calibration() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_RAUDAL_CALIBRATION",
        "raudal_calibration.json",
        "raudal_calibration.json",
    )
    .await
}

async fn get_live_station_verification() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_LIVE_STATION_VERIFICATION",
        "live_station_verification.json",
        "live_station_verification.json",
    )
    .await
}

/// Continuous station verification (rain, storm, gust, pressure) paired with
/// archived nearest-station observations. Descriptive only; not an alert feed.
async fn get_station_verification() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_STATION_VERIFICATION",
        "station_verification.json",
        "station_verification.json",
    )
    .await
}

async fn get_ensemble_verification() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_ENSEMBLE_VERIFICATION",
        "ensemble_verification.json",
        "ensemble_verification.json",
    )
    .await
}

/// Shadow-season coverage gate (`datos/outputs/shadow_status.json`).
///
/// Reports snapshot coverage, demo/non-live fractions and archive gaps. It is a
/// descriptive status artifact: it never asserts that the season is closed.
async fn get_shadow_status() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_SHADOW_STATUS",
        "shadow_status.json",
        "shadow_status.json",
    )
    .await
}

/// P2 readiness gates (`datos/outputs/p2_readiness.json`). Read-only: reports
/// which learned/probabilistic/blend gates are blocked and why.
async fn get_p2_readiness() -> axum::response::Response {
    serve_nowcast_artifact("ARA_P2_READINESS", "p2_readiness.json", "p2_readiness.json").await
}

/// 14-day medium-range weather + Aedes aegypti bioclimatic risk by ADM1.
async fn get_weathernext_medium_range() -> axum::response::Response {
    serve_nowcast_artifact(
        "ARA_WEATHERNEXT",
        "weathernext_medium_range.json",
        "weathernext_medium_range.json",
    )
    .await
}

/// 7-day riverine flood discharge forecasts for Paraguay & Parana stations.
async fn get_flood_gauges() -> axum::response::Response {
    serve_nowcast_artifact("ARA_FLOOD_GAUGES", "flood_gauges.json", "flood_gauges.json").await
}

async fn build_live_mvp(state: &AppState) -> MvpPayload {
    let mut out = {
        let nwp_guard = state.nwp_data.read().await;
        if let Some(ref gfs) = *nwp_guard {
            // Build the live payload directly instead of cloning the demo
            // payload first and then overwriting both 15 MB frame maps.
            let mut meta = state.payload.meta.clone();
            meta.data_mode = if gfs.source.contains("GEFS") {
                "live_gfs_gefs".into()
            } else {
                "live_gfs_0p25".into()
            };
            meta.nwp_source = format!("{} · Ciclo {}", gfs.source, gfs.cycle_utc);
            meta.generated_utc = gfs.cycle_utc.clone();
            meta.grid = gfs.grid.clone();
            meta.py_grid = gfs.py_grid.clone();
            let mut frames = gfs.frames.clone();
            let mut py_frames = gfs.py_frames.clone();
            // The reader must report the leads that actually exist in the live
            // artifact. The GFS producer writes hourly 0-6 h plus 12/18/24 h, so
            // the UI can open on the step that contains "now" instead of the
            // cycle's +0 h. The demo payload keeps its own constant.
            let mut hours: Vec<u32> = gfs
                .frames
                .keys()
                .filter_map(|k| k.parse::<u32>().ok())
                .collect();
            hours.sort_unstable();
            hours.dedup();
            if !hours.is_empty() {
                let trimmed = trim_live_horizon(&hours, &gfs.cycle_utc, current_epoch_secs());
                if trimmed.len() < hours.len() {
                    let keep: std::collections::HashSet<u32> = trimmed.iter().copied().collect();
                    frames.retain(|k, _| {
                        k.parse::<u32>().map(|h| keep.contains(&h)).unwrap_or(false)
                    });
                    py_frames.retain(|k, _| {
                        k.parse::<u32>().map(|h| keep.contains(&h)).unwrap_or(false)
                    });
                }
                meta.forecast_hours = trimmed;
            }
            MvpPayload {
                meta,
                stations: state.payload.stations.clone(),
                // Demo ETA vectors are hard-coded in the fallback payload. Never
                // carry them into a live view: they are replaced below only when
                // a real storm station produces a usable motion vector.
                eta_vectors: Vec::new(),
                frames,
                py_frames,
            }
        } else {
            (*state.payload).clone()
        }
    };

    // Recompute the hazard fields from the physical NWP arrays with the same
    // `compute_hazard_cell` used by the core engine. This closes the previous
    // gap where the live path only used GFS linear indices.
    let station_obs = state.live_stations.read().await.stations.clone();
    let cycle_utc = out.meta.generated_utc.clone();
    let goes_guard = state.goes_numeric.read().await;
    recompute_live_hazards_with_stations(
        &mut out.frames,
        &out.meta.grid,
        goes_guard.as_ref(),
        Some(&station_obs),
        state.raudal_susceptibility.as_ref(),
        Some(cycle_utc.as_str()),
    );
    recompute_live_hazards_with_stations(
        &mut out.py_frames,
        &out.meta.py_grid,
        goes_guard.as_ref(),
        Some(&station_obs),
        state.raudal_susceptibility.as_ref(),
        Some(cycle_utc.as_str()),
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

        // 2. Assimilate live storm/rain stations plus recent gauge-confirmed
        //    bursts (90-min raudal persistence) into +0h and +1h frames.
        let recent_bursts: BTreeMap<String, RecentBurst> = {
            let now_epoch = current_epoch_secs();
            let rh = state.rain_history.read().await;
            live.stations
                .iter()
                .filter_map(|st| {
                    rh.recent_burst(&st.id, now_epoch, 90 * 60)
                        .map(|b| (st.id.clone(), b))
                })
                .collect()
        };
        let active_obs: Vec<_> = live
            .stations
            .iter()
            .filter(|st| {
                st.severity == "storm"
                    || st.severity == "rain"
                    || recent_bursts
                        .get(&st.id)
                        .is_some_and(|b| b.mm >= 5.0 && b.age_min <= 90.0)
            })
            .collect();

        if !active_obs.is_empty() {
            // Assimilate into macro SA grid (~120 km Gaussian, 300 km cutoff).
            // The optical-flow vector (if fresh) is blended 50/50 with the
            // Corfidi/station steering at +1 h only; +0 h is never displaced.
            assimilate_grid_with_susceptibility(
                &mut out.frames,
                &out.meta.grid,
                &active_obs,
                120.0,
                300.0,
                obs_motion,
                state.raudal_susceptibility.as_ref(),
                Some(&recent_bursts),
            );
            // Finer ~35 km local radius into the high-res Paraguay grid
            assimilate_grid_with_susceptibility(
                &mut out.py_frames,
                &out.meta.py_grid,
                &active_obs,
                35.0,
                100.0,
                obs_motion,
                state.raudal_susceptibility.as_ref(),
                Some(&recent_bursts),
            );
        }
    }
    out
}

/// Cheap fingerprint of every input that `build_live_mvp` reads. The live
/// payload is ~30 MB of grids and its construction recomputes hazards over all
/// frames, so rebuilding it on every page load or frame request added seconds
/// of TTFB. Cache it until the NWP cycle, station snapshot, GOES products or
/// optical-flow vector changes (or the hourly horizon trim crosses an hour).
async fn live_mvp_signature(state: &AppState) -> String {
    let nwp_sig = {
        let guard = state.nwp_data.read().await;
        match guard.as_ref() {
            Some(g) => {
                let mut keys: Vec<&str> = g.frames.keys().map(String::as_str).collect();
                keys.sort_unstable();
                format!(
                    "{}|{}|{}|{}",
                    g.source,
                    g.cycle_utc,
                    g.frames.len(),
                    keys.join(",")
                )
            }
            None => "none".to_string(),
        }
    };
    let live_sig = {
        let guard = state.live_stations.read().await;
        // Hash the actual station observations, not the ingest timestamp:
        // an unchanged cycle must not invalidate the payload cache just because
        // the poller bumped `updated_utc`.
        let station_json = serde_json::to_string(&guard.stations).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        station_json.hash(&mut hasher);
        format!(
            "{}|{}|{:x}",
            guard.n_stations,
            guard.n_storm_wx,
            hasher.finish()
        )
    };
    let goes_sig = {
        let guard = state.goes_numeric.read().await;
        guard
            .as_ref()
            .map(|g| g.frame_utc.clone())
            .unwrap_or_default()
    };
    let motion_sig = {
        let guard = state.goes_motion.read().await;
        guard
            .as_ref()
            .map(|m| {
                format!(
                    "{}|{:.4}|{:.4}",
                    m.generated_utc, m.motion.u_kmh, m.motion.v_kmh
                )
            })
            .unwrap_or_default()
    };
    format!(
        "{nwp_sig}#{live_sig}#{goes_sig}#{motion_sig}#{}",
        current_epoch_secs() / 1800
    )
}

pub(crate) async fn cached_live_mvp(state: &AppState) -> Arc<MvpPayload> {
    let signature = live_mvp_signature(state).await;
    if let Some(cached) = state.mvp_cache.read().await.as_ref() {
        if cached.signature == signature {
            return cached.payload.clone();
        }
    }
    // Single-flight: concurrent meta/frame/point requests wait for one build
    // instead of each cloning and recomputing the full payload.
    let _build_guard = state.mvp_build_lock.lock().await;
    if let Some(cached) = state.mvp_cache.read().await.as_ref() {
        if cached.signature == signature {
            return cached.payload.clone();
        }
    }
    let payload = Arc::new(build_live_mvp(state).await);
    *state.mvp_cache.write().await = Some(CachedMvpPayload {
        signature,
        payload: payload.clone(),
    });
    payload
}

fn binary_info() -> BinaryInfo {
    BinaryInfo {
        magic: "ARAF",
        version: 1,
        header_bytes: 10,
        hazard_fields: [
            "rain",
            "storm",
            "wind_gust",
            "hail_proxy",
            "flash_flood",
            "rain_any",
            "rain_torrential",
        ],
        u16_fields: ["rain_mmh", "gust_kmh", "sallj_kmh", "qnh_hpa", "cape_jkg"],
        trailing_flag: "sallj_flag",
        scales: serde_json::json!({
            "rain_mmh": 100,
            "gust_kmh": 10,
            "sallj_kmh": 10,
            "qnh_hpa": 10,
            "cape_jkg": 1,
        }),
    }
}

fn summarize_frame(frame: &HourlyFrame) -> LeadSummary {
    let max_u8 = |values: &[u8]| values.iter().copied().max().unwrap_or(0);
    let rain = max_u8(&frame.rain);
    let storm = max_u8(&frame.storm);
    let wind_gust = max_u8(&frame.wind_gust);
    let hail_proxy = max_u8(&frame.hail_proxy);
    let flash_flood = max_u8(&frame.flash_flood);
    LeadSummary {
        rain,
        storm,
        wind_gust,
        hail_proxy,
        flash_flood,
        rain_any: frame.rain_any.as_deref().map(max_u8),
        rain_torrential: frame.rain_torrential.as_deref().map(max_u8),
        peak: rain
            .max(storm)
            .max(wind_gust)
            .max(hail_proxy)
            .max(flash_flood),
    }
}

fn summarize_domain(frames: &BTreeMap<String, HourlyFrame>) -> BTreeMap<String, LeadSummary> {
    frames
        .iter()
        .map(|(k, frame)| (k.clone(), summarize_frame(frame)))
        .collect()
}

fn push_u16_field(out: &mut Vec<u8>, values: &Option<Vec<f32>>, cells: usize, scale: f32) {
    for i in 0..cells {
        let raw = values
            .as_ref()
            .and_then(|v| v.get(i))
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let q = (raw * scale).round().clamp(0.0, 65535.0) as u16;
        out.extend_from_slice(&q.to_le_bytes());
    }
}

fn push_u8_field(out: &mut Vec<u8>, values: &[u8], cells: usize) {
    if values.len() == cells {
        out.extend_from_slice(values);
    } else {
        out.extend(std::iter::repeat(0u8).take(cells));
    }
}

/// Compact binary representation of one frame and grid. Layout (little-endian):
/// header 10 B = magic "ARAF" + version u8 + nx u16 + ny u16 + flags u8; then
/// 7 x u8 arrays (rain, storm, wind_gust, hail_proxy, flash_flood, rain_any,
/// rain_torrential), 5 x u16 scaled arrays (rain_mmh x100, gust_kmh x10,
/// sallj_kmh x10, qnh_hpa x10, cape_jkg x1) and 1 x u8 sallj_flag array.
fn encode_frame_binary(frame: &HourlyFrame, grid: &GridSpec) -> Vec<u8> {
    let cells = grid.nx * grid.ny;
    let mut out = Vec::with_capacity(10 + cells * 18);
    out.extend_from_slice(b"ARAF");
    out.push(1u8);
    out.extend_from_slice(&(grid.nx as u16).to_le_bytes());
    out.extend_from_slice(&(grid.ny as u16).to_le_bytes());
    out.push(0u8);
    for values in [
        &frame.rain,
        &frame.storm,
        &frame.wind_gust,
        &frame.hail_proxy,
        &frame.flash_flood,
    ] {
        push_u8_field(&mut out, values, cells);
    }
    for values in [&frame.rain_any, &frame.rain_torrential] {
        match values {
            Some(v) if v.len() == cells => out.extend_from_slice(v),
            _ => out.extend(std::iter::repeat(0u8).take(cells)),
        }
    }
    push_u16_field(&mut out, &frame.rain_mmh, cells, 100.0);
    push_u16_field(&mut out, &frame.gust_kmh, cells, 10.0);
    push_u16_field(&mut out, &frame.sallj_kmh, cells, 10.0);
    push_u16_field(&mut out, &frame.qnh_hpa, cells, 10.0);
    for i in 0..cells {
        let raw = frame
            .cape_jkg
            .as_ref()
            .and_then(|v| v.get(i))
            .copied()
            .unwrap_or(0);
        let q = raw.clamp(0, 65535) as u16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    match &frame.sallj_flag {
        Some(v) if v.len() == cells => out.extend_from_slice(v),
        _ => out.extend(std::iter::repeat(0u8).take(cells)),
    }
    out
}

fn json_cache_response(body: Vec<u8>, content_type: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CACHE_CONTROL,
                "public, max-age=300, stale-while-revalidate=600",
            ),
        ],
        body,
    )
        .into_response()
}

async fn get_mvp(state: axum::extract::State<AppState>) -> Response {
    let payload = cached_live_mvp(&state).await;
    let body = serde_json::to_vec(&*payload).unwrap_or_default();
    json_cache_response(body, "application/json; charset=utf-8")
}

async fn get_mvp_meta(state: axum::extract::State<AppState>) -> Response {
    let payload = cached_live_mvp(&state).await;
    let mut lead_summaries = BTreeMap::new();
    lead_summaries.insert("macro_sa".to_string(), summarize_domain(&payload.frames));
    lead_summaries.insert("focus_py".to_string(), summarize_domain(&payload.py_frames));
    let body = serde_json::to_vec(&MvpMetaResponse {
        meta: payload.meta.clone(),
        stations: payload.stations.clone(),
        eta_vectors: payload.eta_vectors.clone(),
        lead_summaries,
        binary: binary_info(),
    })
    .unwrap_or_default();
    json_cache_response(body, "application/json; charset=utf-8")
}

#[derive(Deserialize)]
struct FrameQuery {
    domain: Option<String>,
}

async fn get_mvp_frame(
    state: axum::extract::State<AppState>,
    Path(hour): Path<String>,
    Query(q): Query<FrameQuery>,
) -> Response {
    let hour = hour.trim_end_matches(".bin").to_string();
    let payload = cached_live_mvp(&state).await;
    let domain = q.domain.as_deref().unwrap_or("focus_py");
    let (grid, frames) = if domain == "macro_sa" {
        (&payload.meta.grid, &payload.frames)
    } else {
        (&payload.meta.py_grid, &payload.py_frames)
    };
    let Some(frame) = frames.get(&hour) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "frame_not_found",
                "hour": hour,
                "domain": domain,
                "available": frames.keys().cloned().collect::<Vec<_>>()
            })),
        )
            .into_response();
    };
    let bytes = encode_frame_binary(frame, grid);
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (
                header::CACHE_CONTROL,
                "public, max-age=300, stale-while-revalidate=600",
            ),
        ],
        bytes,
    )
        .into_response()
}

#[derive(Deserialize)]
struct PointQuery {
    lon: f64,
    lat: f64,
}

#[derive(Serialize)]
struct PointLead {
    h: u32,
    rain: f64,
    storm: f64,
    wind_gust: f64,
    hail_proxy: f64,
    flash_flood: f64,
    rain_any: Option<f64>,
    rain_torrential: Option<f64>,
    threat: f64,
    qnh: Option<f64>,
    rain_mmh: Option<f64>,
    gust_kmh: Option<f64>,
    sallj_kmh: Option<f64>,
    cape_jkg: Option<f64>,
    raudal: serde_json::Value,
}

/// Build a transparent per-point explanation for the raudal index, separating
/// live gauge observations from the NWP forecast and exposing the physical
/// factors. It never changes the index; it only explains the value shown.
fn raudal_point_breakdown(
    frame: &HourlyFrame,
    grid: &GridSpec,
    lon: f64,
    lat: f64,
    stations: &[surface::LiveStation],
    susceptibility: Option<&RaudalSusceptibility>,
) -> serde_json::Value {
    let flash = sample_u8_at(&frame.flash_flood, grid, lon, lat);
    let rain_pct = sample_u8_at(&frame.rain, grid, lon, lat) * 100.0;
    let p30_pct = frame
        .rain_torrential
        .as_ref()
        .map(|v| sample_u8_at(v, grid, lon, lat) * 100.0);
    let rain_mmh = sample_opt_f32_at(&frame.rain_mmh, grid, lon, lat);
    let cape = sample_cape_at(&frame.cape_jkg, grid, lon, lat);
    let hotspot = raudal_hotspot_weight(lon, lat) as f32;
    let static_weight = susceptibility.and_then(|s| s.at(lon, lat));
    let urban_w = static_weight
        .map(|w| w.max(hotspot))
        .unwrap_or_else(|| urban_basin_weight(lon, lat) as f32);

    let mut nearest: Option<(&surface::LiveStation, f64, f64)> = None;
    for st in stations {
        let precip = st.precip_mm.unwrap_or(0.0);
        if !(st.severity == "storm" || st.severity == "rain") || precip < 0.2 {
            continue;
        }
        let dx = (lon - st.lon) * lat.to_radians().cos() * 111.32;
        let dy = (lat - st.lat) * 110.57;
        let dist = dx.hypot(dy);
        if dist > 100.0 {
            continue;
        }
        if nearest.is_none_or(|(_, best_d, _)| dist < best_d) {
            let spatial = (-0.5 * (dist / 35.0).powi(2)).exp() as f32;
            nearest = Some((st, dist, spatial as f64));
        }
    }

    let observed_json = nearest.map(|(st, dist, spatial)| {
        let spatial = spatial as f32;
        let precip = st.precip_mm.unwrap_or(0.0).clamp(0.0, 100.0);
        let obs_rate = (precip * 6.0) as f32;
        let p15 = (obs_rate / 15.0).clamp(0.0, 1.0);
        let p30 = (obs_rate / 30.0).clamp(0.0, 1.0);
        let risk = compute_raudal_risk(RaudalInputs {
            ens_rain_15mm: p15,
            ens_rain_30mm: p30,
            antecedent_rain_24h_mm: st.rain_24h_mm.unwrap_or(0.0).clamp(0.0, 500.0) as f32,
            urban_basin_weight: urban_w,
            wrf_rain_mmh: 0.0,
        }) * 100.0;
        let potential = risk * spatial;
        serde_json::json!({
            "station_id": st.id,
            "name": st.name,
            "source": st.source,
            "distance_km": (dist * 10.0).round() / 10.0,
            "precip_mm_10m": (precip * 10.0).round() / 10.0,
            "rate_mm_h": (obs_rate * 10.0).round() / 10.0,
            "rain_24h_mm": st.rain_24h_mm,
            "severity": st.severity,
            "observed_local": st.obs_local,
            "spatial_weight": (spatial * 1000.0).round() / 1000.0,
            "potential_pct": (potential * 10.0).round() / 10.0,
            "observed_support": flash >= 0.30
                && potential >= (flash as f32) * 100.0 * 0.70,
        })
    });

    let observed_support = observed_json
        .as_ref()
        .and_then(|o| o.get("observed_support"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let source = if flash >= 0.30 {
        if observed_support {
            "observed_station"
        } else {
            "model_forecast"
        }
    } else {
        "none"
    };
    let level = if flash >= 0.75 {
        "crítico"
    } else if flash >= 0.55 {
        "alto"
    } else if flash >= 0.30 {
        "precaución"
    } else {
        "bajo"
    };
    let summary = match source {
        "observed_station" => observed_json.as_ref().map(|o| {
            format!(
                "Riesgo {:.0}%: observado en {} a {} km ({} mm en 10 min ≈ {:.0} mm/h; lluvia 24 h {:.1} mm).",
                flash * 100.0,
                o["name"].as_str().unwrap_or("estación"),
                o["distance_km"],
                o["precip_mm_10m"],
                o["rate_mm_h"].as_f64().unwrap_or(0.0),
                o["rain_24h_mm"].as_f64().unwrap_or(0.0)
            )
        }).unwrap_or_default(),
        "model_forecast" => format!(
            "Riesgo {:.0}%: pronóstico/modelo (lluvia {:.1} mm/h, índice de lluvia {:.0}%), sin estación observada que explique el pico.",
            flash * 100.0,
            rain_mmh.unwrap_or(0.0),
            rain_pct
        ),
        _ => "Sin señal de raudal; sin estación con lluvia intensa cerca.".to_string(),
    };

    serde_json::json!({
        "risk_pct": (flash * 1000.0).round() / 10.0,
        "level": level,
        "source": source,
        "summary": summary,
        "observed": observed_json,
        "factors": {
            "rain_index_pct": (rain_pct * 10.0).round() / 10.0,
            "rain_mm_h": rain_mmh,
            "p30_pct": p30_pct,
            "cape_jkg": cape,
            "static_susceptibility": static_weight,
            "hotspot_weight": (hotspot * 1000.0).round() / 1000.0,
            "urban_weight": (urban_w * 1000.0).round() / 1000.0,
        }
    })
}

fn grid_sample_index(grid: &GridSpec, lon: f64, lat: f64) -> Option<usize> {
    let [w, s, e, n] = grid.bbox;
    if grid.nx < 2 || grid.ny < 2 || !lon.is_finite() || !lat.is_finite() {
        return None;
    }
    if lon < w || lon > e || lat < s || lat > n {
        return None;
    }
    let fx = ((lon - w) / (e - w)).clamp(0.0, 1.0) * (grid.nx - 1) as f64;
    let fy = ((n - lat) / (n - s)).clamp(0.0, 1.0) * (grid.ny - 1) as f64;
    let ix = (fx.round() as usize).min(grid.nx - 1);
    let iy = (fy.round() as usize).min(grid.ny - 1);
    Some(iy * grid.nx + ix)
}

fn sample_u8_at(values: &[u8], grid: &GridSpec, lon: f64, lat: f64) -> f64 {
    grid_sample_index(grid, lon, lat)
        .and_then(|i| values.get(i))
        .map(|v| *v as f64 / 100.0)
        .unwrap_or(0.0)
}

fn sample_opt_f32_at(
    values: &Option<Vec<f32>>,
    grid: &GridSpec,
    lon: f64,
    lat: f64,
) -> Option<f64> {
    let idx = grid_sample_index(grid, lon, lat)?;
    values
        .as_ref()
        .and_then(|v| v.get(idx))
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| v as f64)
}

fn sample_cape_at(values: &Option<Vec<i32>>, grid: &GridSpec, lon: f64, lat: f64) -> Option<f64> {
    let idx = grid_sample_index(grid, lon, lat)?;
    values
        .as_ref()
        .and_then(|v| v.get(idx))
        .copied()
        .map(|v| v as f64)
}

async fn get_mvp_point(
    state: axum::extract::State<AppState>,
    Query(q): Query<PointQuery>,
) -> Response {
    if !q.lon.is_finite()
        || !q.lat.is_finite()
        || !(-180.0..=180.0).contains(&q.lon)
        || !(-90.0..=90.0).contains(&q.lat)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid_coordinates" })),
        )
            .into_response();
    }
    let payload = cached_live_mvp(&state).await;
    let [w, s, e, n] = payload.meta.py_grid.bbox;
    let in_py = q.lon >= w && q.lon <= e && q.lat >= s && q.lat <= n;
    let (domain, grid, frames) = if in_py {
        ("focus_py", &payload.meta.py_grid, &payload.py_frames)
    } else {
        ("macro_sa", &payload.meta.grid, &payload.frames)
    };
    let live_stations = state.live_stations.read().await.stations.clone();
    let susceptibility = state.raudal_susceptibility.as_ref();
    let mut keys: Vec<u32> = frames
        .keys()
        .filter_map(|k| k.parse::<u32>().ok())
        .collect();
    keys.sort_unstable();
    let mut leads = Vec::new();
    for h in keys {
        let Some(frame) = frames.get(&h.to_string()) else {
            continue;
        };
        let rain = sample_u8_at(&frame.rain, grid, q.lon, q.lat);
        let storm = sample_u8_at(&frame.storm, grid, q.lon, q.lat);
        let wind_gust = sample_u8_at(&frame.wind_gust, grid, q.lon, q.lat);
        let hail_proxy = sample_u8_at(&frame.hail_proxy, grid, q.lon, q.lat);
        let flash_flood = sample_u8_at(&frame.flash_flood, grid, q.lon, q.lat);
        let rain_any = frame
            .rain_any
            .as_ref()
            .map(|v| sample_u8_at(v, grid, q.lon, q.lat));
        let rain_torrential = frame
            .rain_torrential
            .as_ref()
            .map(|v| sample_u8_at(v, grid, q.lon, q.lat));
        let threat = rain
            .max(storm)
            .max(wind_gust)
            .max(hail_proxy)
            .max(flash_flood);
        leads.push(PointLead {
            h,
            rain,
            storm,
            wind_gust,
            hail_proxy,
            flash_flood,
            rain_any,
            rain_torrential,
            threat,
            qnh: sample_opt_f32_at(&frame.qnh_hpa, grid, q.lon, q.lat),
            rain_mmh: sample_opt_f32_at(&frame.rain_mmh, grid, q.lon, q.lat),
            gust_kmh: sample_opt_f32_at(&frame.gust_kmh, grid, q.lon, q.lat),
            sallj_kmh: sample_opt_f32_at(&frame.sallj_kmh, grid, q.lon, q.lat),
            cape_jkg: sample_cape_at(&frame.cape_jkg, grid, q.lon, q.lat),
            raudal: raudal_point_breakdown(
                frame,
                grid,
                q.lon,
                q.lat,
                &live_stations,
                susceptibility,
            ),
        });
    }
    let body = serde_json::to_vec(&serde_json::json!({
        "data_mode": payload.meta.data_mode,
        "generated_utc": payload.meta.generated_utc,
        "domain": domain,
        "lon": q.lon,
        "lat": q.lat,
        "leads": leads,
    }))
    .unwrap_or_default();
    (
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=60"),
        ],
        body,
    )
        .into_response()
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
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
        if d <= radius_km && best.is_none_or(|(best_d, _)| d < best_d) {
            best = Some((d, rain));
        }
    }
    best.map(|(_, rain)| rain as f32)
}

#[cfg(test)]
fn recompute_live_hazards(
    frames: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    goes: Option<&GoesNumeric>,
) {
    recompute_live_hazards_with_stations(frames, grid, goes, None, None, None);
}

/// Lead hour (relative to the NWP cycle) whose valid time is closest to the
/// GOES scan. The current observation is only applied to that analysis frame,
/// never repeated on every hourly forecast lead.
fn goes_analysis_lead(goes: Option<&GoesNumeric>, cycle_utc: Option<&str>) -> Option<u32> {
    let goes_epoch = goes.and_then(|g| surface::parse_utc_to_epoch(&g.frame_utc))?;
    let cycle_epoch = cycle_utc.and_then(surface::parse_utc_to_epoch)?;
    if goes_epoch.saturating_add(1800) < cycle_epoch {
        return None;
    }
    Some((goes_epoch.saturating_sub(cycle_epoch).saturating_add(1800) / 3_600) as u32)
}

/// Phase-2 bounded deterministic QPF consensus support. GEFS probabilities
/// use 3-hour APCP means and can miss short convective bursts (documented in
/// docs/RAUDAL.md). When the ensemble has a P15 field, half of the normalized
/// GFS/WRF hourly heavy-rain signal is combined as independent support:
///   p_eff = p_ens + (1 - p_ens) * WEIGHT * clamp(rate_mmh / threshold)
/// The same bounded support is applied to P30. This is an experimental
/// uncalibrated hedge, never an alert trigger; shadow_mode stays true.
const DETERMINISTIC_RAIN_SUPPORT_WEIGHT: f32 = 0.5;

fn recompute_live_hazards_with_stations(
    frames: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    goes: Option<&GoesNumeric>,
    stations: Option<&[surface::LiveStation]>,
    susceptibility: Option<&RaudalSusceptibility>,
    cycle_utc: Option<&str>,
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
    let goes_lead = goes_analysis_lead(goes, cycle_utc);

    for (key, frame) in frames.iter_mut() {
        let frame_lead = key.parse::<u32>().ok();
        let apply_goes = match (goes_lead, frame_lead) {
            (Some(analysis_lead), Some(lead)) => analysis_lead == lead,
            (None, Some(lead)) => lead == 0,
            _ => false,
        };
        let goes = if apply_goes { goes } else { None };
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
        let has_ensemble_rain30 = frame
            .ens_rain_30mm
            .as_ref()
            .map(|v| v.len() == total)
            .unwrap_or(false);
        let mut rain_any_out = if has_ensemble_rain {
            Some(vec![0u8; total])
        } else {
            None
        };
        let mut rain_torrential_out = if has_ensemble_rain30 {
            Some(vec![0u8; total])
        } else {
            None
        };

        for i in 0..total {
            let iy = i / nx;
            let ix = i % nx;
            let lat = n - (iy as f64) * dlat;
            let lon = w + (ix as f64) * dlon;
            let rain1 = value_at(&frame.ens_rain_1mm, i)
                .unwrap_or_else(|| frame.rain.get(i).copied().unwrap_or(0) as f32 / 100.0);
            let ens_rain15 = value_at(&frame.ens_rain_15mm, i)
                .unwrap_or_else(|| frame.rain.get(i).copied().unwrap_or(0) as f32 / 100.0);
            let ens_rain30 = value_at(&frame.ens_rain_30mm, i).unwrap_or(0.0);
            // Deterministic QPF consensus support only when GEFS exists; the
            // no-GEFS path already uses the GFS deterministic fallback fields.
            let (rain15, rain30) = if has_ensemble_rain15 {
                let det_rate = value_at(&frame.rain_mmh, i)
                    .unwrap_or(0.0)
                    .max(value_at(&frame.wrf_rain_mmh, i).unwrap_or(0.0))
                    .max(0.0);
                let support15 = (det_rate / 15.0).clamp(0.0, 1.0)
                    * DETERMINISTIC_RAIN_SUPPORT_WEIGHT;
                let support30 = (det_rate / 30.0).clamp(0.0, 1.0)
                    * DETERMINISTIC_RAIN_SUPPORT_WEIGHT;
                let eff15 =
                    (ens_rain15 + (1.0 - ens_rain15).clamp(0.0, 1.0) * support15).clamp(0.0, 1.0);
                let base30 = if has_ensemble_rain30 { ens_rain30 } else { 0.0 };
                let eff30 = (base30 + (1.0 - base30).clamp(0.0, 1.0) * support30)
                    .clamp(0.0, eff15);
                (eff15, eff30)
            } else {
                (ens_rain15, ens_rain30)
            };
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
            if has_ensemble_rain15 {
                frame.rain[i] = (haz.rain_prob * 100.0).round() as u8;
            }
            if let Some(ref mut out) = rain_any_out {
                out[i] = (rain1.clamp(0.0, 1.0) * 100.0).round() as u8;
            }
            if let Some(ref mut out) = rain_torrential_out {
                // Keep this diagnostic field as the raw GEFS P30 fraction;
                // deterministic support is reported through `rain`/raudal.
                out[i] = (ens_rain30.clamp(0.0, 1.0) * 100.0).round() as u8;
            }
            if has_ensemble_gust {
                frame.wind_gust[i] = (haz.wind_gust_prob * 100.0).round() as u8;
            }
            if has_ensemble_rain15 {
                frame.flash_flood[i] = (haz.flash_flood_risk * 100.0).round() as u8;
            }
        }
        frame.rain_any = rain_any_out;
        frame.rain_torrential = rain_torrential_out;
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

#[cfg(test)]
fn assimilate_grid(
    frames_map: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    active_obs: &[&surface::LiveStation],
    sigma_km: f64,
    cutoff_km: f64,
    obs_motion: Option<(f64, f64)>,
) {
    assimilate_grid_with_susceptibility(
        frames_map,
        grid,
        active_obs,
        sigma_km,
        cutoff_km,
        obs_motion,
        None,
        None,
    );
}

fn assimilate_grid_with_susceptibility(
    frames_map: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    active_obs: &[&surface::LiveStation],
    sigma_km: f64,
    cutoff_km: f64,
    obs_motion: Option<(f64, f64)>,
    susceptibility: Option<&RaudalSusceptibility>,
    recent_bursts: Option<&BTreeMap<String, surface::RecentBurst>>,
) {
    let [w, s, e, n] = grid.bbox;
    let nx = grid.nx;
    let ny = grid.ny;
    let dlon = (e - w) / (nx - 1) as f64;
    let dlat = (n - s) / (ny - 1) as f64;

    // Live payloads trim past leads (`trim_live_horizon`), so the "now" frame
    // is not necessarily key "0". Assimilate into the earliest available lead
    // (current hour) and the following one (+1 h), regardless of their keys.
    let mut available_leads: Vec<u32> = frames_map
        .keys()
        .filter_map(|k| k.parse::<u32>().ok())
        .collect();
    available_leads.sort_unstable();
    available_leads.dedup();
    let base_lead = available_leads.first().copied().unwrap_or(0);
    let targets: Vec<(String, f64)> = available_leads
        .into_iter()
        .take(2)
        .map(|lead| (lead.to_string(), (lead - base_lead) as f64))
        .collect();

    for (h_key, lead_h) in targets {
        let Some(frame) = frames_map.get_mut(&h_key) else {
            continue;
        };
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
                // Consensus count: a lone station must not saturate a whole
                // grid cell; two nearby storm/rain stations carry more weight.
                let consensus = active_obs
                    .iter()
                    .enumerate()
                    .filter(|(si, st)| {
                        if !(st.severity == "storm" || st.severity == "rain") {
                            return false;
                        }
                        let (u_kmh, v_kmh) = station_motions[*si];
                        let st_lat = st.lat + (v_kmh * steering) / 110.57;
                        let st_lon = st.lon + (u_kmh * steering) / (111.32 * cos_lat);
                        let dx_km = (lon - st_lon) * 111.32 * cos_lat;
                        let dy_km = (lat - st_lat) * 110.57;
                        dx_km.hypot(dy_km) < cutoff_km
                    })
                    .count();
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
                    let is_active = st.severity == "storm" || st.severity == "rain";
                    // Temporal persistence: a gauge-confirmed burst remains an
                    // observed forcing for up to 90 min, decaying linearly from
                    // 1.0 (<=15 min) to 0.5 at 90 min. This prevents the raudal
                    // signal from disappearing between polls or when the gauge
                    // drops below storm severity.
                    let current_precip = st.precip_mm.unwrap_or(0.0).clamp(0.0, 100.0);
                    let (obs_precip, burst_age) = recent_bursts
                        .and_then(|m| m.get(&st.id))
                        .filter(|b| b.age_min <= 90.0 && b.mm.is_finite() && b.mm > 0.0)
                        .map(|b| {
                            let decay = if b.age_min <= 15.0 {
                                1.0
                            } else {
                                (1.0 - 0.5 * ((b.age_min - 15.0) / 75.0).clamp(0.0, 1.0))
                                    .clamp(0.5, 1.0)
                            };
                            let eff = b.mm * decay;
                            if eff > current_precip {
                                (eff, Some(b.age_min))
                            } else {
                                (current_precip, None)
                            }
                        })
                        .unwrap_or((current_precip, None));
                    if is_active {
                        let (storm_target, rain_target, weight) =
                            match (st.severity.as_str(), consensus >= 2) {
                                ("storm", true) => (92.0, 86.0, weight),
                                ("storm", false) => (78.0, 72.0, weight * 0.65),
                                (_, true) => (68.0, 76.0, weight),
                                (_, false) => (60.0, 68.0, weight * 0.65),
                            };
                        frame.storm[idx] = frame.storm[idx].max(
                            (frame.storm[idx] as f64 * (1.0 - weight) + storm_target * weight)
                                .round() as u8,
                        );
                        frame.rain[idx] = frame.rain[idx].max(
                            (frame.rain[idx] as f64 * (1.0 - weight) + rain_target * weight).round()
                                as u8,
                        );
                    }
                    // A gauge-confirmed 10-min accumulation (or a recent burst
                    // inside its 90-min persistence window) forces the physical
                    // rain rate and the urban flash-flood index, which otherwise
                    // only see the NWP/GEFS fields. A burst-only station does
                    // not inflate the convective/rain probability fields.
                    let obs_rate = (obs_precip * 6.0) as f32;
                    if (is_active || burst_age.is_some()) && obs_rate > 0.0 {
                        let hazard_weight = if is_active { weight } else { weight * 0.85 };
                        if let Some(ref mut arr) = frame.rain_mmh {
                            if arr.len() == nx * ny {
                                let blended = arr[idx] as f64 * (1.0 - hazard_weight)
                                    + obs_rate as f64 * hazard_weight;
                                if blended > arr[idx] as f64 {
                                    arr[idx] = blended as f32;
                                }
                            }
                        }
                        if frame.flash_flood.len() == nx * ny {
                            let p15 = (obs_rate / 15.0).clamp(0.0, 1.0);
                            let p30 = (obs_rate / 30.0).clamp(0.0, 1.0);
                            // Use the same static Asunción / Gran Asunción (and
                            // CDE) DEM/WorldCover susceptibility grid as the NWP
                            // pass; these pixels are observed impacts, so they
                            // must not fall back to the coarse legacy Gaussian
                            // when static data exist.
                            let urban_w = susceptibility
                                .and_then(|s| s.at(lon, lat))
                                .map(|static_w| {
                                    static_w.max(raudal_hotspot_weight(lon, lat) as f32)
                                })
                                .unwrap_or_else(|| urban_basin_weight(lon, lat) as f32);
                            let risk = compute_raudal_risk(RaudalInputs {
                                ens_rain_15mm: p15,
                                ens_rain_30mm: p30,
                                antecedent_rain_24h_mm: st
                                    .rain_24h_mm
                                    .unwrap_or(0.0)
                                    .clamp(0.0, 500.0) as f32,
                                urban_basin_weight: urban_w,
                                wrf_rain_mmh: 0.0,
                            });
                            let target = (risk * 100.0).clamp(0.0, 100.0) as f64;
                            let blended = frame.flash_flood[idx] as f64 * (1.0 - hazard_weight)
                                + target * hazard_weight;
                            if blended > frame.flash_flood[idx] as f64 {
                                frame.flash_flood[idx] =
                                    blended.round().clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                    if !is_active
                        && st.severity == "normal"
                        && current_precip <= 0.0
                        && burst_age.is_none()
                    {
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
        api5_mm: None,
        api5_hours: None,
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

fn build_router(state: AppState, static_dir: PathBuf) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/health", get(health))
        .route("/api/mvp_hourly.json", get(get_mvp))
        .route("/api/mvp_hourly.meta.json", get(get_mvp_meta))
        .route("/api/mvp_hourly/frame/:hour", get(get_mvp_frame))
        .route("/api/mvp_hourly/point.json", get(get_mvp_point))
        .route("/api/sources", get(get_sources))
        .route("/api/archive", get(get_archive))
        .route("/api/archive/verify", get(get_archive_verify))
        .route("/api/stations/live", get(get_live_stations))
        .route("/api/stations/contribute", post(contribute_station))
        .route("/api/ingest/now", post(trigger_ingest))
        .route("/api/alerts/preview", get(alerts::preview_alert))
        .route("/api/alerts.json", get(alerts::get_alerts_json))
        .route("/api/alerts.cap.xml", get(alerts::get_alerts_cap_xml))
        .route("/api/alerts.rss", get(alerts::get_alerts_rss))
        .route("/api/alerts/subscribe", post(alerts::subscribe_shadow))
        .route("/api/alerts/unsubscribe", post(alerts::unsubscribe_push))
        .route("/api/alerts/resubscribe", post(alerts::resubscribe_push))
        .route("/api/alerts/email/subscribe", post(email::subscribe_email))
        .route("/api/alerts/email/confirm", get(email::confirm_email))
        .route(
            "/api/alerts/email/unsubscribe",
            get(email::unsubscribe_email),
        )
        .route("/api/push/vapid-key", get(alerts::get_vapid_key))
        .route(
            "/api/notifications/status",
            get(alerts::get_notifications_status),
        )
        .route(
            "/api/notifications/dispatch",
            post(alerts::dispatch_notifications),
        )
        .route("/api/alerts/test", post(alerts::post_test_alert))
        .route("/api/telegram/webhook", post(telegram::telegram_webhook))
        .route(
            "/api/reports",
            get(reports::list_reports).post(reports::submit_report),
        )
        .route("/api/reports/:id/moderate", post(reports::moderate_report))
        .route("/api/verification", get(verification::get_verification))
        .route("/api/verification/report", get(get_verification_report))
        .route("/api/capabilities", get(get_capabilities))
        .route("/api/nowcast/inputs", get(get_nowcast_inputs))
        .route("/api/nowcast/deterministic", get(get_deterministic_nowcast))
        .route("/api/nowcast/ensemble", get(get_short_range_ensemble))
        .route("/api/nowcast/sectoral", get(get_sectoral_impacts))
        .route(
            "/api/nowcast/raudal-calibration",
            get(get_raudal_calibration),
        )
        .route(
            "/api/nowcast/live-verification",
            get(get_live_station_verification),
        )
        .route(
            "/api/nowcast/station-verification",
            get(get_station_verification),
        )
        .route("/api/nowcast/verification", get(get_ensemble_verification))
        .route("/api/nowcast/shadow-status", get(get_shadow_status))
        .route("/api/nowcast/p2-readiness", get(get_p2_readiness))
        .route("/api/nowcast/weathernext", get(get_weathernext_medium_range))
        .route("/api/hydro/gauges", get(get_flood_gauges))
        .route("/api/reverse", get(geocode::reverse_geocode))
        .route("/api/search", get(geocode::search_place))
        .route("/api/goes/c13.png", get(goes_routes::get_goes_c13_png))
        .route("/api/goes/frames.json", get(goes_routes::get_goes_frames_json))
        .route("/api/goes/frames/:name", get(goes_routes::get_goes_frame_png))
        .route("/api/goes/glm.json", get(goes_routes::get_goes_glm_json))
        .route(
            "/api/goes/products.json",
            get(goes_routes::get_goes_products_json),
        )
        .route(
            "/api/goes/numeric.json",
            get(goes_routes::get_goes_numeric_json),
        )
        .route(
            "/api/goes/motion.json",
            get(goes_routes::get_goes_motion_json),
        )
        .route(
            "/api/nwp/ecmwf.json",
            get(goes_routes::get_ecmwf_numeric_json),
        )
        .route("/api/assistant/chat", post(assistant::chat))
        .route("/api/assistant/feedback", post(assistant::feedback))
        .route("/api/assistant/history", get(assistant::history))
        .route("/api/assistant/reset", post(assistant::reset))
        .route("/api/assistant/status", get(assistant::status))
        .with_state(state)
        .fallback_service(ServeDir::new(&static_dir))
        .layer(CompressionLayer::new())
        .layer(CorsLayer::permissive())
}

fn should_archive_initial_snapshot(payload: &MvpPayload) -> bool {
    payload.meta.data_mode != "demo_fallback"
}

fn should_archive_shadow_snapshot(data_mode: &str, allow_demo: bool) -> bool {
    data_mode != "demo_fallback" || allow_demo
}

fn rounded_option_f32(values: &Option<Vec<f32>>, scale: f64) -> Option<Vec<Option<f64>>> {
    values.as_ref().map(|items| {
        items
            .iter()
            .map(|value| {
                value
                    .is_finite()
                    .then(|| ((*value as f64) * scale).round() / scale)
            })
            .collect()
    })
}

/// Compact, gzipped shadow-season snapshot. Only the national hazard fields
/// needed by the station verification and verification-dataset builders are
/// kept; the full payload (stations, ETA vectors, macro grid) stays out of the
/// 10-min archive. `rain_mmh` is the deterministic multi-model hourly rate and
/// `rain_torrential` is the raw GEFS P30 index, both sampled at station cells
/// by `scripts/build_station_verification.py`.
fn shadow_snapshot_bytes(payload: &MvpPayload) -> Option<Vec<u8>> {
    let mut frames = BTreeMap::new();
    for (hour, frame) in &payload.py_frames {
        frames.insert(
            hour.clone(),
            serde_json::json!({
                "rain": frame.rain,
                "storm": frame.storm,
                "wind_gust": frame.wind_gust,
                "hail_proxy": frame.hail_proxy,
                "flash_flood": frame.flash_flood,
                "rain_mmh": rounded_option_f32(&frame.rain_mmh, 100.0),
                "rain_torrential": frame.rain_torrential,
            }),
        );
    }
    let compact = serde_json::json!({
        "meta": &payload.meta,
        // Keep the key present so the R builder selects `py_frames` without
        // falling back to the (intentionally omitted) macro grid.
        "frames": {},
        "py_frames": frames,
    });
    let raw = serde_json::to_vec(&compact).ok()?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw).ok()?;
    encoder.finish().ok()
}

#[tokio::main]
async fn main() {
    // Fail closed: a public launch requires both shadow_mode=false and an
    // explicit governance acknowledgement. The Python gate
    // (`make governance-check`) is the auditable checklist; this is the last
    // line of defence against an accidental environment variable.
    if !runtime::shadow_mode() && !runtime::env_bool("ARA_GOVERNANCE_READY", false) {
        eprintln!(
            "FATAL: shadow_mode=false without ARA_GOVERNANCE_READY=1. \
             Complete docs/GOVERNANCE_READINESS.json and run `make governance-check` first."
        );
        std::process::exit(1);
    }

    let payload = Arc::new(build_mvp_payload());
    let store = ArchiveStore::from_env();
    let sources = initial_sources();
    let live_stations = initial_live_stations();
    let history = Arc::new(tokio::sync::RwLock::new(PressureHistory::default()));
    let rain_history = Arc::new(tokio::sync::RwLock::new(RainHistory::default()));
    let raudal_susceptibility = std::env::var("ARA_RAUDAL_SUSCEPTIBILITY")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .and_then(|p| RaudalSusceptibility::load(std::path::Path::new(&p)))
        .or_else(|| {
            RaudalSusceptibility::load(std::path::Path::new(
                "datos/static/raudal_susceptibility.json",
            ))
        })
        .map(|national| {
            let local_path = std::env::var("ARA_RAUDAL_SUSCEPTIBILITY_LOCAL")
                .ok()
                .filter(|p| !p.trim().is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    let candidate = PathBuf::from(
                        "datos/static/raudal_susceptibility_gran_asuncion.json",
                    );
                    candidate.exists().then_some(candidate)
                });
            let local = local_path
                .as_deref()
                .and_then(RaudalSusceptibility::load_local);
            national.with_local(local)
        });
    let nwp_data: SharedNwp = Arc::new(tokio::sync::RwLock::new(None));
    let goes_numeric = initial_goes_numeric();
    let goes_motion = initial_goes_motion();

    // Persist the initial model snapshot only when it is not the demo
    // fallback. The scheduler loads NWP asynchronously; archiving the startup
    // demo payload would inflate the shadow-season demo fraction on every
    // restart. The periodic recorder still archives a demo state if the live
    // ingest genuinely fails, so the audit remains honest.
    if should_archive_initial_snapshot(&payload) {
        if let Ok(bytes) = serde_json::to_vec(&*payload) {
            let now_sec = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let fname = format!("mvp_{}.json", compact_utc_stamp(now_sec));
            let _ = store.write_snapshot("snapshots", &fname, "clima_server", &bytes, "ok");
        }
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
        mvp_cache: Arc::new(tokio::sync::RwLock::new(None)),
        mvp_build_lock: Arc::new(tokio::sync::Mutex::new(())),
        store,
        http: http::client().clone(),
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
        email_guard: ReportGuard::from_env(),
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
        last_email_daily: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
        digest_gate: Arc::new(tokio::sync::RwLock::new(notifier::DigestGate::default())),
        assistant: assistant::AssistantService::from_env(),
    };

    // Restore recent community PWS observations from the archive after a
    // restart (the in-memory live snapshot is rebuilt by the ingest cycle).
    {
        let now_sec = current_epoch_secs();
        let restored = ingest::load_community_stations(&state.store, now_sec);
        if !restored.is_empty() {
            let mut live = state.live_stations.write().await;
            for station in restored {
                if !live.stations.iter().any(|s| s.id == station.id) {
                    live.stations.push(station);
                }
            }
            live.n_stations = live.stations.len();
            live.n_storm_wx = live
                .stations
                .iter()
                .filter(|s| s.severity == "storm")
                .count();
        }
    }

    // Proactively warm the live payload cache whenever ingest inputs change.
    // Without this, the first user request after every 10-min ingest paid the
    // full ~2 s payload rebuild; with it, map/API requests stay fast.
    let warmer_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        loop {
            let signature = live_mvp_signature(&warmer_state).await;
            let fresh = warmer_state
                .mvp_cache
                .read()
                .await
                .as_ref()
                .is_some_and(|cached| cached.signature == signature);
            if !fresh {
                let _ = cached_live_mvp(&warmer_state).await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        }
    });

    let auto_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            interval.tick().await;
            let _ = alerts::run_dispatch(&auto_state).await;
        }
    });

    // Shadow-season recorder: archive the live payload every 10 min. The
    // verification dataset builder consumes `datos/archive/snapshots/mvp_*.json`.
    //
    // Live-only by default: wait up to 15 min for the ingest scheduler to load
    // NWP, and never archive `demo_fallback` unless ARA_ARCHIVE_DEMO=1. A long
    // GFS outage becomes a coverage gap, not a fake live snapshot.
    let shadow_state = state.clone();
    tokio::spawn(async move {
        let allow_demo = runtime::env_bool("ARA_ARCHIVE_DEMO", false);
        if !allow_demo {
            let deadline = Instant::now() + Duration::from_secs(900);
            loop {
                if shadow_state.nwp_data.read().await.is_some() {
                    break;
                }
                if Instant::now() >= deadline {
                    eprintln!(
                        "shadow recorder: no live NWP after 15 min; live-only archive disabled"
                    );
                    return;
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        } else {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }

        let mut interval = tokio::time::interval(Duration::from_secs(600));
        loop {
            interval.tick().await;
            let payload = cached_live_mvp(&shadow_state).await;
            if !should_archive_shadow_snapshot(&payload.meta.data_mode, allow_demo) {
                continue;
            }
            if let Some(bytes) = shadow_snapshot_bytes(&payload) {
                let now_sec = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let fname = format!("mvp_{}.json.gz", compact_utc_stamp(now_sec));
                let _ = shadow_state.store.write_snapshot(
                    "snapshots",
                    &fname,
                    "shadow_season",
                    &bytes,
                    "ok",
                );
            }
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
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .unwrap();
}

/// Resolve on SIGTERM or SIGINT. PID 1 in a container ignores default-action
/// signals, so an explicit handler is required: without it `docker stop` waits
/// for the grace period and then SIGKILLs the server mid-cycle.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        let mut int = signal(SignalKind::interrupt()).expect("install SIGINT handler");
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
    println!("shutdown signal received; draining connections");
}

#[cfg(test)]
mod tests;
