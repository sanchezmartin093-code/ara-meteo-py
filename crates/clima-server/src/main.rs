//! Ára Alert Production Server (Rust + Axum + Rayon + Archive + Live Ingest).
//! Computes South America / Paraguay hourly hazard grids in parallel via Rayon,
//! archives surface + hourly snapshots in `datos/archive/`, and serves `web/dist`.

mod archive;
mod ingest;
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
    compute_hourly_frame, detect_wake_low, evaluate_alert_rules, AlertPreferences, BBox,
    CapAlertPreview, GridSpec, HourlyFrame, StationPressureObs,
};
use serde::Deserialize;
use ingest::{
    initial_live_stations, initial_sources, run_ingest_cycle, spawn_ingest_scheduler,
    SharedLiveStations, SharedNwp, SharedPressureHistory, SharedSources,
};
use surface::{LiveStationsSnapshot, PressureHistory};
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
    data_mode: String, // "live_gfs_0p25" | "demo_fallback"
    nwp_source: String,
    generated_utc: String,
    shadow_mode: bool,
    disclaimer: &'static str,
    case_reference: &'static str,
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
        nx: 110,
        ny: 110,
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
    hazard: String, // "granizo" | "raudal" | "viento_fuerte" | "tormenta" | "sin_energia"
    note: String,
    verified_status: String, // "unverified_eswd_draft"
}

#[derive(Deserialize)]
struct NewReportReq {
    dept_id: String,
    hazard: String,
    note: String,
}

#[derive(Serialize)]
struct VerificationSummary {
    protocol: &'static str,
    shadow_mode: bool,
    targets: serde_json::Value,
    live_stations_count: usize,
    live_storm_reports: usize,
    wake_low_triggered: bool,
    archive_entries_recent: usize,
    citizen_reports_count: usize,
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
}

async fn health(state: axum::extract::State<AppState>) -> Json<HealthStatus> {
    let sample = vec![
        StationPressureObs {
            station_id: "SGAS".into(),
            lat: -25.240,
            lon: -57.519,
            delta_p_hpa_per_h: -11.79,
            amplitude_hpa: 12.0,
        },
        StationPressureObs {
            station_id: "OMBG".into(),
            lat: -25.335,
            lon: -57.516,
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
    let mut out = (*state.payload).clone();
    let nwp_guard = state.nwp_data.read().await;
    if let Some(ref gfs) = *nwp_guard {
        out.meta.data_mode = "live_gfs_0p25".into();
        out.meta.nwp_source = format!("{} · Ciclo {}", gfs.source, gfs.cycle_utc);
        out.meta.generated_utc = gfs.cycle_utc.clone();
        out.meta.grid = gfs.grid.clone();
        out.meta.py_grid = gfs.py_grid.clone();
        out.frames = gfs.frames.clone();
        out.py_frames = gfs.py_frames.clone();
    }
    drop(nwp_guard);

    let live = state.live_stations.read().await;
    if live.n_stations > 0 {
        // 1. Live ETA vectors from active storm stations
        let mut dyn_vecs = Vec::new();
        for st in live.stations.iter().filter(|s| s.severity == "storm").take(5) {
            dyn_vecs.push(EtaVector {
                id: format!("eta-{}", st.id),
                origin_label: format!("{} ({}) → NE", st.id, st.wx.as_deref().unwrap_or("Tormenta")),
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
            // Assimilate into macro SA grid
            assimilate_grid(&mut out.frames, &out.meta.grid, &active_obs, 0.95, 2.2);
            // Assimilate with finer ~35 km local radius into high-res Paraguay grid
            assimilate_grid(&mut out.py_frames, &out.meta.py_grid, &active_obs, 0.35, 1.0);
        }
    }
    Json(out)
}

fn assimilate_grid(
    frames_map: &mut BTreeMap<String, HourlyFrame>,
    grid: &GridSpec,
    active_obs: &[&surface::LiveStation],
    sigma_deg: f64,
    cutoff_deg: f64,
) {
    let [w, s, e, n] = grid.bbox;
    let nx = grid.nx;
    let ny = grid.ny;
    let dlon = (e - w) / (nx - 1) as f64;
    let dlat = (n - s) / (ny - 1) as f64;

    for h_key in ["0", "1"] {
        if let Some(frame) = frames_map.get_mut(h_key) {
            let shift = if h_key == "1" { 0.25 } else { 0.0 };
            for iy in 0..ny {
                let lat = n - (iy as f64) * dlat;
                for ix in 0..nx {
                    let lon = w + (ix as f64) * dlon;
                    let idx = iy * nx + ix;
                    for st in active_obs {
                        let d = (lon - (st.lon + shift)).hypot(lat - (st.lat + shift * 0.8));
                        if d < cutoff_deg {
                            let w_gauss = (-(d / sigma_deg).powi(2)).exp();
                            let boost_storm = if st.severity == "storm" { 96.0 } else { 72.0 };
                            let boost_rain = if st.severity == "storm" { 92.0 } else { 78.0 };
                            let s_val = (boost_storm * w_gauss).round() as u8;
                            let r_val = (boost_rain * w_gauss).round() as u8;
                            if s_val > frame.storm[idx] {
                                frame.storm[idx] = s_val;
                            }
                            if r_val > frame.rain[idx] {
                                frame.rain[idx] = r_val;
                            }
                        }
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

async fn get_live_stations(state: axum::extract::State<AppState>) -> Json<LiveStationsSnapshot> {
    let guard = state.live_stations.read().await;
    Json(guard.clone())
}

async fn trigger_ingest(state: axum::extract::State<AppState>) -> Json<Vec<ingest::SourceStatus>> {
    run_ingest_cycle(&state.store, &state.sources, &state.live_stations, &state.history).await;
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
    channel: String, // "web_push_shadow" | "telegram_shadow"
    min_wind_pct: u8,
    min_rain_pct: u8,
    min_raudal_pct: u8,
    quiet_start_h: u8,
    quiet_end_h: u8,
}

#[derive(Serialize)]
struct ShadowSubscribeRes {
    saved: bool,
    shadow_mode: bool,
    note: &'static str,
}

async fn subscribe_shadow(
    state: axum::extract::State<AppState>,
    Json(req): Json<ShadowSubscribeReq>,
) -> Json<ShadowSubscribeRes> {
    let bytes = serde_json::to_vec(&req).unwrap_or_default();
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fname = format!("sub_{}_{}.json", req.dept_id, compact_utc_stamp(now_sec));
    let ok = state
        .store
        .write_snapshot("subscribers_shadow", &fname, &req.channel, &bytes, "shadow_saved")
        .is_ok();
    Json(ShadowSubscribeRes {
        saved: ok,
        shadow_mode: true,
        note: "Preferencias guardadas sin GPS exacto (Ley 7593/2025). Sin envíos públicos mientras shadow_mode = true.",
    })
}

async fn submit_report(
    state: axum::extract::State<AppState>,
    Json(req): Json<NewReportReq>,
) -> Json<CitizenReport> {
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let rep = CitizenReport {
        id: format!("eswd-{}", compact_utc_stamp(now_sec)),
        timestamp_utc: format_epoch_utc(now_sec),
        dept_id: req.dept_id.chars().take(6).collect(),
        hazard: req.hazard.chars().take(24).collect(),
        note: req.note.chars().take(160).collect(),
        verified_status: "unverified_eswd_draft".into(),
    };
    if let Ok(bytes) = serde_json::to_vec(&rep) {
        let fname = format!("rep_{}_{}.json", rep.dept_id, compact_utc_stamp(now_sec));
        let _ = state.store.write_snapshot("reports", &fname, "citizen_eswd", &bytes, "ok");
    }
    let mut guard = state.reports.write().await;
    guard.insert(0, rep.clone());
    if guard.len() > 50 {
        guard.truncate(50);
    }
    Json(rep)
}

async fn list_reports(state: axum::extract::State<AppState>) -> Json<Vec<CitizenReport>> {
    let guard = state.reports.read().await;
    Json(guard.clone())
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
            return Json(ReverseRes { label: hit.clone(), cached: true });
        }
    }

    let url = format!(
        "https://nominatim.openstreetmap.org/reverse?format=jsonv2&lat={:.5}&lon={:.5}&zoom=16&addressdetails=1&accept-language=es",
        q.lat, q.lon
    );
    let out = tokio::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "5", "-A", "AraAlert/0.2 (araalert.com)", &url])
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
    Json(ReverseRes { label, cached: false })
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
        .args(["-fsSL", "--max-time", "5", "-A", "AraAlert/0.2 (araalert.com)", &url])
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
                    let lat = item.get("lat").and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok());
                    let lon = item.get("lon").and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok());
                    if let (Some(la), Some(lo)) = (lat, lon) {
                        if !label.is_empty() {
                            hits.push(SearchHit { label, lat: la, lon: lo });
                        }
                    }
                }
            }
        }
    }
    Json(hits)
}

async fn get_goes_c13_png(state: axum::extract::State<AppState>) -> impl IntoResponse {
    let path = state.store.root.join("goes").join("goes19_c13_sa_latest.png");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "image/png")],
            bytes,
        )
            .into_response(),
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

async fn get_verification(state: axum::extract::State<AppState>) -> Json<VerificationSummary> {
    let live = state.live_stations.read().await;
    let reps = state.reports.read().await;
    let archive_recent = state.store.list_recent(200).len();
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
        archive_entries_recent: archive_recent,
        citizen_reports_count: reps.len(),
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
    };

    let static_dir = PathBuf::from(std::env::var("ARA_WEB_DIR").unwrap_or_else(|_| "web/dist".into()));

    let app = Router::new()
        .route("/health", get(health))
        .route("/api/mvp_hourly.json", get(get_mvp))
        .route("/api/sources", get(get_sources))
        .route("/api/archive", get(get_archive))
        .route("/api/stations/live", get(get_live_stations))
        .route("/api/ingest/now", post(trigger_ingest))
        .route("/api/alerts/preview", get(preview_alert))
        .route("/api/alerts/subscribe", post(subscribe_shadow))
        .route("/api/reports", get(list_reports).post(submit_report))
        .route("/api/verification", get(get_verification))
        .route("/api/reverse", get(reverse_geocode))
        .route("/api/search", get(search_place))
        .route("/api/goes/c13.png", get(get_goes_c13_png))
        .route("/api/goes/glm.json", get(get_goes_glm_json))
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
