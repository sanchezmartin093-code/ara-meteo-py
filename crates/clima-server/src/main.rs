//! Ára Alert Production Server (Rust + Axum + Rayon + Archive + Live Ingest).
//! Computes South America / Paraguay hourly hazard grids in parallel via Rayon,
//! archives surface + hourly snapshots in `datos/archive/`, and serves `web/dist`.

mod archive;
mod ingest;

use archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use axum::{
    routing::{get, post},
    Json, Router,
};
use clima_core::{compute_hourly_frame, detect_wake_low, BBox, GridSpec, HourlyFrame, StationPressureObs};
use ingest::{initial_sources, run_ingest_cycle, spawn_ingest_scheduler, SharedSources};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

const FORECAST_HOURS: [u32; 8] = [0, 1, 2, 3, 6, 12, 18, 24];

#[derive(Serialize)]
struct HealthStatus {
    service: &'static str,
    runtime: &'static str,
    shadow_mode: bool,
    official_authority: &'static str,
    macro_bbox: BBox,
    paraguay_bbox: BBox,
    wake_low_demo_triggered: bool,
    archive_dir: String,
}

#[derive(Serialize, Clone)]
struct MvpMeta {
    product: &'static str,
    engine: &'static str,
    generated_utc: String,
    shadow_mode: bool,
    disclaimer: &'static str,
    case_reference: &'static str,
    forecast_hours: Vec<u32>,
    grid: GridSpec,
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
struct MvpPayload {
    meta: MvpMeta,
    stations: Vec<StationInfo>,
    frames: BTreeMap<String, HourlyFrame>,
}

fn build_mvp_payload() -> MvpPayload {
    let spec = GridSpec {
        bbox: [-82.0, -56.0, -34.0, 13.0],
        nx: 96,
        ny: 138,
    };

    let computed: Vec<(String, HourlyFrame)> = FORECAST_HOURS
        .par_iter()
        .map(|&h| (h.to_string(), compute_hourly_frame(&spec, h)))
        .collect();

    let mut frames = BTreeMap::new();
    for (k, v) in computed {
        frames.insert(k, v);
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

    MvpPayload {
        meta: MvpMeta {
            product: "Ára Alert (Rust + Svelte 5)",
            engine: "clima-server (Rust + Rayon + Archive)",
            generated_utc: format_epoch_utc(now_sec),
            shadow_mode: true,
            disclaimer: "NO OFICIAL — La autoridad competente en Paraguay es la DMH-DINAC.",
            case_reference: "2026-12-08 (Wake Low / MCS Asunción & Central)",
            forecast_hours: FORECAST_HOURS.to_vec(),
            grid: spec,
        },
        stations,
        frames,
    }
}

#[derive(Clone)]
struct AppState {
    payload: Arc<MvpPayload>,
    store: ArchiveStore,
    sources: SharedSources,
}

async fn health(state: axum::extract::State<AppState>) -> Json<HealthStatus> {
    let sample = vec![
        StationPressureObs {
            station_id: "SGAS".into(),
            delta_p_hpa_per_h: -11.79,
            amplitude_hpa: 12.0,
        },
        StationPressureObs {
            station_id: "OMBG".into(),
            delta_p_hpa_per_h: -5.1,
            amplitude_hpa: 9.2,
        },
    ];
    Json(HealthStatus {
        service: "ara-alert-mvp",
        runtime: "rust-axum-rayon-archive",
        shadow_mode: true,
        official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
        macro_bbox: BBox::SOUTH_AMERICA_MACRO,
        paraguay_bbox: BBox::PARAGUAY_FOCUS,
        wake_low_demo_triggered: detect_wake_low(&sample),
        archive_dir: state.store.root.display().to_string(),
    })
}

async fn get_mvp(state: axum::extract::State<AppState>) -> Json<MvpPayload> {
    Json((*state.payload).clone())
}

async fn get_sources(state: axum::extract::State<AppState>) -> Json<Vec<ingest::SourceStatus>> {
    let guard = state.sources.read().await;
    Json(guard.values().cloned().collect())
}

async fn get_archive(state: axum::extract::State<AppState>) -> Json<Vec<serde_json::Value>> {
    Json(state.store.list_recent(25))
}

async fn trigger_ingest(state: axum::extract::State<AppState>) -> Json<Vec<ingest::SourceStatus>> {
    run_ingest_cycle(&state.store, &state.sources).await;
    let guard = state.sources.read().await;
    Json(guard.values().cloned().collect())
}

#[tokio::main]
async fn main() {
    let payload = Arc::new(build_mvp_payload());
    let store = ArchiveStore::from_env();
    let sources = initial_sources();

    // Persist initial model snapshot to archive
    if let Ok(bytes) = serde_json::to_vec(&*payload) {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let fname = format!("mvp_{}.json", compact_utc_stamp(now_sec));
        let _ = store.write_snapshot("snapshots", &fname, "clima_server", &bytes, "ok");
    }

    spawn_ingest_scheduler(store.clone(), sources.clone());

    let state = AppState {
        payload,
        store,
        sources,
    };

    let static_dir = PathBuf::from(std::env::var("ARA_WEB_DIR").unwrap_or_else(|_| "web/dist".into()));

    let app = Router::new()
        .route("/health", get(health))
        .route("/api/mvp_hourly.json", get(get_mvp))
        .route("/api/sources", get(get_sources))
        .route("/api/archive", get(get_archive))
        .route("/api/ingest/now", post(trigger_ingest))
        .with_state(state)
        .fallback_service(ServeDir::new(&static_dir))
        .layer(CorsLayer::permissive());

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
