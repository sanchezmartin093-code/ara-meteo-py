//! Ára Alert Production Server (Rust + Axum + Rayon + Archive + Live Ingest).
//! Computes South America / Paraguay hourly hazard grids in parallel via Rayon,
//! archives surface + hourly snapshots in `datos/archive/`, and serves `web/dist`.

mod archive;
mod feeds;
mod ingest;
mod notifier;
mod runtime;
mod surface;

use archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use axum::{
    extract::Query,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use clima_core::{
    compute_hazard_cell, compute_hourly_frame, detect_wake_low, evaluate_alert_rules,
    urban_basin_weight, AlertPreferences, BBox, CapAlertPreview, CellInputs, GridSpec, HourlyFrame,
    StationPressureObs, PARAGUAY_GRID_NX, PARAGUAY_GRID_NY,
};
use ingest::{
    initial_live_stations, initial_sources, run_ingest_cycle, spawn_ingest_scheduler,
    SharedLiveStations, SharedNwp, SharedPressureHistory, SharedSources,
};
use rayon::prelude::*;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use surface::{LiveStationsSnapshot, PressureHistory};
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
        },
        EtaVector {
            id: "eta-sgas-cor".into(),
            origin_label: "Núcleo Central → Cordillera (+35 min)".into(),
            lon0: -57.519,
            lat0: -25.240,
            lon1: -56.900,
            lat1: -24.750,
            eta_label: "+35m → Cordillera".into(),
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
    note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    approx_lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    approx_lon: Option<f64>,
    verified_status: String, // "unverified_eswd_draft"
}

fn default_severity() -> String {
    "moderado".into()
}

#[derive(Deserialize)]
struct NewReportReq {
    dept_id: String,
    #[serde(default)]
    locality: Option<String>,
    hazard: String,
    #[serde(default)]
    severity: Option<String>,
    note: String,
    #[serde(default)]
    lat: Option<f64>,
    #[serde(default)]
    lon: Option<f64>,
}

#[derive(Deserialize)]
struct ReportsQuery {
    dept: Option<String>,
    format: Option<String>,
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

#[derive(Clone)]
struct AppState {
    payload: Arc<MvpPayload>,
    store: ArchiveStore,
    sources: SharedSources,
    live_stations: SharedLiveStations,
    history: SharedPressureHistory,
    nwp_data: SharedNwp,
    reports: Arc<tokio::sync::RwLock<Vec<CitizenReport>>>,
    reverse_cache: Arc<tokio::sync::RwLock<BTreeMap<String, String>>>,
    alert_tracker: Arc<tokio::sync::RwLock<notifier::AlertStateTracker>>,
    push_subs: Arc<tokio::sync::RwLock<Vec<notifier::WebPushSubscription>>>,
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
    recompute_live_hazards(&mut out.frames, &out.meta.grid);
    recompute_live_hazards(&mut out.py_frames, &out.meta.py_grid);

    let live = state.live_stations.read().await;
    if live.n_stations > 0 {
        // 1. Live ETA vectors from active storm stations
        let mut dyn_vecs = Vec::new();
        for st in live
            .stations
            .iter()
            .filter(|s| s.severity == "storm")
            .take(5)
        {
            dyn_vecs.push(EtaVector {
                id: format!("eta-{}", st.id),
                origin_label: format!(
                    "{} ({}) → NE",
                    st.id,
                    st.wx.as_deref().unwrap_or("Tormenta")
                ),
                lon0: st.lon,
                lat0: st.lat,
                lon1: st.lon + 0.55,
                lat1: st.lat + 0.45,
                eta_label: format!("{} · +45m NE", st.id),
            });
        }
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
            // Assimilate into macro SA grid (~120 km Gaussian, 300 km cutoff)
            assimilate_grid(&mut out.frames, &out.meta.grid, &active_obs, 120.0, 300.0);
            // Finer ~35 km local radius into the high-res Paraguay grid
            assimilate_grid(
                &mut out.py_frames,
                &out.meta.py_grid,
                &active_obs,
                35.0,
                100.0,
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

async fn get_alerts_json(
    state: axum::extract::State<AppState>,
    Query(q): Query<AlertsFeedQuery>,
) -> Json<feeds::AlertsFeedJson> {
    let mvp = build_live_mvp(&state).await;
    let feed = feeds::build_alerts_json(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        &mvp.meta.generated_utc,
        current_epoch_secs(),
        q.dept.as_deref(),
    );
    Json(feed)
}

async fn get_alerts_cap_xml(
    state: axum::extract::State<AppState>,
    Query(q): Query<AlertsFeedQuery>,
) -> impl IntoResponse {
    let mvp = build_live_mvp(&state).await;
    let xml = feeds::build_alerts_cap_xml(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        current_epoch_secs(),
        q.dept.as_deref(),
        q.mode.as_deref() == Some("cb"),
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/cap+xml; charset=utf-8")],
        xml,
    )
}

async fn get_alerts_rss(
    state: axum::extract::State<AppState>,
    Query(q): Query<AlertsFeedQuery>,
) -> impl IntoResponse {
    let mvp = build_live_mvp(&state).await;
    let rss = feeds::build_alerts_rss(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        current_epoch_secs(),
        q.dept.as_deref(),
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        rss,
    )
}

fn value_at(v: &Option<Vec<f32>>, i: usize) -> Option<f32> {
    v.as_ref().and_then(|a| a.get(i)).copied()
}

fn int_at(v: &Option<Vec<i32>>, i: usize) -> Option<i32> {
    v.as_ref().and_then(|a| a.get(i)).copied()
}

fn recompute_live_hazards(frames: &mut BTreeMap<String, HourlyFrame>, grid: &GridSpec) {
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
            let gust = value_at(&frame.ens_gust_70kmh, i)
                .unwrap_or_else(|| frame.wind_gust.get(i).copied().unwrap_or(0) as f32 / 100.0);
            let haz = compute_hazard_cell(CellInputs {
                ens_rain_1mm: rain1,
                ens_rain_15mm: rain15,
                mucape_j_kg: int_at(&frame.cape_jkg, i).unwrap_or(0) as f32,
                cin_j_kg: int_at(&frame.cin_jkg, i).unwrap_or(0) as f32,
                shear_0_6km_ms: value_at(&frame.shear_0_6km_ms, i).unwrap_or(0.0),
                freezing_level_m: value_at(&frame.freezing_level_m, i).unwrap_or(4000.0),
                lapse_700_500_c_km: value_at(&frame.lapse_700_500_c_km, i).unwrap_or(6.0),
                // Antecedent 24 h rain is not in the current GFS subset; the
                // R frame keeps its own flood proxy until the archive layer
                // provides a real antecedent accumulation.
                antecedent_rain_24h_mm: 0.0,
                urban_basin_weight: urban_basin_weight(lon, lat) as f32,
                ens_gust_70kmh: gust,
                goes_bt_k: None,
                glm_flashes: None,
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

fn assimilate_grid(
    frames_map: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    active_obs: &[&surface::LiveStation],
    sigma_km: f64,
    cutoff_km: f64,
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
                corfidi_at(frame, grid, st.lon, st.lat).unwrap_or_else(|| station_motion_kmh(st))
            })
            .collect();
        // Prefer the GFS Corfidi vector at the station when present; otherwise
        // fall back to the observed-wind proxy. A 0.75 steering factor keeps a
        // surface gust from moving the whole cell at anemometer speed.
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
    let mut push_registered = false;
    if let Some(ref sub) = req.push_subscription {
        let mut guard = state.push_subs.write().await;
        if !guard.iter().any(|s| s.endpoint == sub.endpoint) {
            guard.push(sub.clone());
        }
        push_registered = true;
    }

    let bytes = serde_json::to_vec(&req).unwrap_or_default();
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fname = format!("sub_{}_{}.json", req.dept_id, compact_utc_stamp(now_sec));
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
    Json(ShadowSubscribeRes {
        saved: ok,
        push_registered,
        shadow_mode: true,
        note: "Preferencias guardadas sin GPS exacto (Ley 7593/2025). Sin envíos públicos mientras shadow_mode = true.",
    })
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
    let tracker = state.alert_tracker.read().await.by_dept.clone();

    Json(notifier::ChannelsStatus {
        shadow_mode,
        cap_cell_broadcast_ready: true,
        telegram_configured: tg_ok,
        web_push_vapid_configured: vapid_ok,
        web_push_subscribers_session: subs_count,
        tracked_departments: tracker,
    })
}

#[derive(Serialize)]
struct DispatchSummary {
    evaluated_alerts: usize,
    dispatched_after_hysteresis: usize,
    telegram_sent: usize,
    web_push_sent: usize,
}

async fn dispatch_notifications(state: axum::extract::State<AppState>) -> Json<DispatchSummary> {
    let mvp = build_live_mvp(&state).await;
    let now_sec = current_epoch_secs();
    let alerts = feeds::evaluate_public_alerts(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        now_sec,
        None,
    );
    let mut dispatched = 0usize;
    let mut tg_sent = 0usize;
    let mut push_sent = 0usize;
    let mut tracker = state.alert_tracker.write().await;
    let mut subs = state.push_subs.write().await;
    for a in &alerts {
        if tracker.should_notify(&a.area.dept_id, &a.level, now_sec) {
            dispatched += 1;
            if notifier::dispatch_telegram_if_configured(a).await {
                tg_sent += 1;
            }
            push_sent += notifier::dispatch_web_push_if_configured(a, &mut subs).await;
        }
    }
    Json(DispatchSummary {
        evaluated_alerts: alerts.len(),
        dispatched_after_hysteresis: dispatched,
        telegram_sent: tg_sent,
        web_push_sent: push_sent,
    })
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
    callback_query: Option<TelegramCallbackQuery>,
}

#[derive(Deserialize)]
struct TelegramCallbackQuery {
    data: Option<String>,
}

async fn telegram_webhook(
    state: axum::extract::State<AppState>,
    Json(upd): Json<TelegramUpdate>,
) -> Json<serde_json::Value> {
    if let Some(cb) = upd.callback_query {
        if let Some(data) = cb.data {
            if let Some((dept_id, hazard, note)) = notifier::parse_telegram_callback(&data) {
                let now_sec = current_epoch_secs();
                let rep = CitizenReport {
                    id: format!("tg-{}", compact_utc_stamp(now_sec)),
                    timestamp_utc: format_epoch_utc(now_sec),
                    dept_id,
                    locality: "Telegram Bot".into(),
                    hazard,
                    severity: "moderado".into(),
                    note,
                    approx_lat: None,
                    approx_lon: None,
                    verified_status: "telegram_field_confirm".into(),
                };
                if let Ok(bytes) = serde_json::to_vec(&rep) {
                    let fname =
                        format!("rep_tg_{}_{}.json", rep.dept_id, compact_utc_stamp(now_sec));
                    let _ =
                        state
                            .store
                            .write_snapshot("reports", &fname, "telegram_cb", &bytes, "ok");
                }
                state.reports.write().await.insert(0, rep);
                return Json(serde_json::json!({ "ok": true, "recorded": true }));
            }
        }
    }
    Json(serde_json::json!({ "ok": true, "recorded": false }))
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
    Json(req): Json<NewReportReq>,
) -> Json<CitizenReport> {
    let now_sec = current_epoch_secs();
    let rep = CitizenReport {
        id: format!("eswd-{}", compact_utc_stamp(now_sec)),
        timestamp_utc: format_epoch_utc(now_sec),
        dept_id: req
            .dept_id
            .trim()
            .to_ascii_uppercase()
            .chars()
            .take(6)
            .collect(),
        locality: req
            .locality
            .unwrap_or_default()
            .trim()
            .chars()
            .take(64)
            .collect(),
        hazard: sanitize_hazard(&req.hazard),
        severity: sanitize_severity(req.severity.as_deref()),
        note: req.note.trim().chars().take(160).collect(),
        approx_lat: round_coord_privacy(req.lat, -28.5, -19.0),
        approx_lon: round_coord_privacy(req.lon, -63.5, -53.5),
        verified_status: "unverified_eswd_draft".into(),
    };
    if let Ok(bytes) = serde_json::to_vec(&rep) {
        let fname = format!("rep_{}_{}.json", rep.dept_id, compact_utc_stamp(now_sec));
        let _ = state
            .store
            .write_snapshot("reports", &fname, "citizen_eswd", &bytes, "ok");
    }
    let mut guard = state.reports.write().await;
    guard.insert(0, rep.clone());
    if guard.len() > 100 {
        guard.truncate(100);
    }
    Json(rep)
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
    Query(q): Query<ReportsQuery>,
) -> impl IntoResponse {
    let guard = state.reports.read().await;
    let dept_filter = q.dept.as_deref().map(|s| s.trim().to_ascii_uppercase());
    let filtered: Vec<CitizenReport> = guard
        .iter()
        .filter(|r| match &dept_filter {
            Some(d) if !d.is_empty() => r.dept_id.eq_ignore_ascii_case(d),
            _ => true,
        })
        .cloned()
        .collect();

    match q.format.as_deref() {
        Some("csv") => {
            let mut csv = String::from(
                "id,timestamp_utc,dept_id,locality,hazard,severity,approx_lat,approx_lon,verified_status,note\n",
            );
            for r in &filtered {
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{},{}\n",
                    csv_escape(&r.id),
                    csv_escape(&r.timestamp_utc),
                    csv_escape(&r.dept_id),
                    csv_escape(&r.locality),
                    csv_escape(&r.hazard),
                    csv_escape(&r.severity),
                    r.approx_lat.map(|v| format!("{v:.2}")).unwrap_or_default(),
                    r.approx_lon.map(|v| format!("{v:.2}")).unwrap_or_default(),
                    csv_escape(&r.verified_status),
                    csv_escape(&r.note),
                ));
            }
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
                csv,
            )
                .into_response()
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
                            "note": r.note,
                            "verified_status": r.verified_status,
                        }
                    }))
                })
                .collect();
            Json(serde_json::json!({
                "type": "FeatureCollection",
                "features": features
            }))
            .into_response()
        }
        _ => Json(filtered).into_response(),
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

#[tokio::main]
async fn main() {
    let payload = Arc::new(build_mvp_payload());
    let store = ArchiveStore::from_env();
    let sources = initial_sources();
    let live_stations = initial_live_stations();
    let history = Arc::new(tokio::sync::RwLock::new(PressureHistory::default()));
    let nwp_data: SharedNwp = Arc::new(tokio::sync::RwLock::new(None));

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
        nwp_data.clone(),
    );

    let state = AppState {
        payload,
        store,
        sources,
        live_stations,
        history,
        nwp_data,
        reports: Arc::new(tokio::sync::RwLock::new(Vec::new())),
        reverse_cache: Arc::new(tokio::sync::RwLock::new(BTreeMap::new())),
        alert_tracker: Arc::new(tokio::sync::RwLock::new(
            notifier::AlertStateTracker::default(),
        )),
        push_subs: Arc::new(tokio::sync::RwLock::new(Vec::new())),
    };

    let auto_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            interval.tick().await;
            let mvp = build_live_mvp(&auto_state).await;
            let now_sec = current_epoch_secs();
            let alerts = feeds::evaluate_public_alerts(
                &mvp.meta.py_grid,
                &mvp.py_frames,
                &mvp.meta.data_mode,
                now_sec,
                None,
            );
            let mut tracker = auto_state.alert_tracker.write().await;
            let mut subs = auto_state.push_subs.write().await;
            for a in &alerts {
                if tracker.should_notify(&a.area.dept_id, &a.level, now_sec) {
                    let _ = notifier::dispatch_telegram_if_configured(a).await;
                    let _ = notifier::dispatch_web_push_if_configured(a, &mut subs).await;
                }
            }
        }
    });

    let static_dir =
        PathBuf::from(std::env::var("ARA_WEB_DIR").unwrap_or_else(|_| "web/dist".into()));

    let app = Router::new()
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
        .route("/api/push/vapid-key", get(get_vapid_key))
        .route("/api/notifications/status", get(get_notifications_status))
        .route("/api/notifications/dispatch", post(dispatch_notifications))
        .route("/api/telegram/webhook", post(telegram_webhook))
        .route("/api/reports", get(list_reports).post(submit_report))
        .route("/api/verification", get(get_verification))
        .route("/api/verification/report", get(get_verification_report))
        .route("/api/reverse", get(reverse_geocode))
        .route("/api/search", get(search_place))
        .route("/api/goes/c13.png", get(get_goes_c13_png))
        .route("/api/goes/glm.json", get(get_goes_glm_json))
        .route("/api/goes/products.json", get(get_goes_products_json))
        .with_state(state)
        .fallback_service(ServeDir::new(&static_dir))
        .layer(CompressionLayer::new())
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assimilate_grid(&mut frames, &grid, &[&dry], 50.0, 200.0);
        assert!(frames["0"].storm[4] < 100, "dry station must suppress");
        assert!(frames["0"].rain[4] < 100, "dry station must suppress");

        let mut frames2 = BTreeMap::new();
        let mut frame2 = compute_hourly_frame(&grid, 0);
        frame2.storm = vec![0; n];
        frame2.rain = vec![0; n];
        frames2.insert("0".to_string(), frame2);
        let storm = live_station("storm", -58.5, -24.0);
        assimilate_grid(&mut frames2, &grid, &[&storm], 50.0, 200.0);
        assert!(frames2["0"].storm[4] > 80, "storm station must boost");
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
        recompute_live_hazards(&mut frames, &grid);
        let f = &frames["0"];
        assert!(f.storm.iter().all(|&v| v > 80));
        assert!(f.hail_proxy.iter().all(|&v| v > 40));
        assert!(f.wind_gust.iter().all(|&v| v > 50));
    }
}
