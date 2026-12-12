//! Live meteorological ingestion scheduler (Phase 1) for Ára Alert.
//! Fetches DMH EMAs, METAR/SPECI, OMBG UNA, and probes NOAA GOES-19 S3 availability,
//! archives raw snapshots via `ArchiveStore`, and updates live surface stations.

use crate::archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use crate::surface::{
    build_live_snapshot, parse_dmh_emas, parse_metar_raw, LiveStation, LiveStationsSnapshot,
    PressureHistory,
};
use clima_core::{GridSpec, HourlyFrame};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Deserialize)]
pub struct LiveNwpDataset {
    pub source: String,
    pub cycle_utc: String,
    pub grid: GridSpec,
    pub py_grid: GridSpec,
    pub frames: BTreeMap<String, HourlyFrame>,
    pub py_frames: BTreeMap<String, HourlyFrame>,
}

pub type SharedNwp = Arc<RwLock<Option<LiveNwpDataset>>>;

#[derive(Debug, Clone, Serialize)]
pub struct SourceStatus {
    pub id: String,
    pub label: String,
    pub cadence_min: u32,
    pub status: String, // "live" | "degraded" | "frozen_case"
    pub last_attempt_utc: Option<String>,
    pub last_ok_utc: Option<String>,
    pub last_error: Option<String>,
    pub last_bytes: usize,
    pub snapshots_saved: u64,
}

pub type SharedSources = Arc<RwLock<BTreeMap<String, SourceStatus>>>;
pub type SharedLiveStations = Arc<RwLock<LiveStationsSnapshot>>;
pub type SharedPressureHistory = Arc<RwLock<PressureHistory>>;

pub fn initial_sources() -> SharedSources {
    let mut map = BTreeMap::new();
    let entries = [
        ("dmh_emas", "DMH EMAs (Paraguay)", 10),
        ("metar", "METAR/SPECI (SGAS/SGES/NEA)", 15),
        ("ombg_una", "OMBG San Lorenzo (UNA)", 60),
        ("goes19", "GOES-19 ABI/GLM (NOAA S3)", 10),
        ("nwp_gefs", "NOAA GFS 0.25° (NOMADS)", 360),
        ("ecmwf_ifs", "ECMWF IFS 0.25° (Open-Meteo)", 360),
        ("sinarame_radar", "Radares Fronterizos SINARAME (NEA)", 15),
    ];
    for (id, label, cadence_min) in entries {
        map.insert(
            id.to_string(),
            SourceStatus {
                id: id.to_string(),
                label: label.to_string(),
                cadence_min,
                status: if id == "nwp_gefs" {
                    "frozen_case".into()
                } else {
                    "pending".into()
                },
                last_attempt_utc: None,
                last_ok_utc: None,
                last_error: None,
                last_bytes: 0,
                snapshots_saved: 0,
            },
        );
    }
    Arc::new(RwLock::new(map))
}

pub fn initial_live_stations() -> SharedLiveStations {
    Arc::new(RwLock::new(LiveStationsSnapshot {
        updated_utc: String::new(),
        n_stations: 0,
        n_storm_wx: 0,
        wake_low_triggered: false,
        stations: Vec::new(),
    }))
}

async fn fetch_url_bytes(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "12", url])
        .output()
        .await
        .map_err(|e| format!("curl spawn error: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("curl failed ({}): {}", out.status, err.trim()));
    }
    Ok(out.stdout)
}

fn goes19_prefix_for_epoch(epoch_sec: u64) -> String {
    // Compute YYYY/DDD/HH for NOAA GOES-19 S3 bucket
    let days_since_epoch = (epoch_sec / 86_400) as i64;
    let rem = epoch_sec % 86_400;
    let hour = rem / 3_600;
    let utc_str = format_epoch_utc(epoch_sec);
    let year: i64 = utc_str[0..4].parse().unwrap_or(2026);
    let month: i64 = utc_str[5..7].parse().unwrap_or(12);
    let day: i64 = utc_str[8..10].parse().unwrap_or(11);
    let _ = days_since_epoch;
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let mdays = [31, if is_leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let doy: i64 = mdays[..(month as usize - 1)].iter().sum::<i64>() + day;
    format!("ABI-L2-CMIPF/{year:04}/{doy:03}/{hour:02}/")
}

pub async fn run_ingest_cycle(
    store: &ArchiveStore,
    sources: &SharedSources,
    live_stations: &SharedLiveStations,
    history: &SharedPressureHistory,
) {
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let now_utc = format_epoch_utc(now_sec);
    let stamp = compact_utc_stamp(now_sec);

    let mut collected_stations: Vec<LiveStation> = Vec::new();

    // 1. DMH EMAs (Paraguay automatic stations)
    match fetch_url_bytes("https://www.meteorologia.gov.py/emas/data.json").await {
        Ok(bytes) if !bytes.is_empty() => {
            let fname = format!("dmh_emas_{stamp}.json");
            let saved = store.write_snapshot("surface", &fname, "dmh_emas", &bytes, "ok");
            let mut h_guard = history.write().await;
            let mut parsed = parse_dmh_emas(&bytes, now_sec, &mut h_guard);
            collected_stations.append(&mut parsed);

            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("dmh_emas") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_ok_utc = Some(now_utc.clone());
                st.last_error = None;
                st.last_bytes = bytes.len();
                st.status = "live".into();
                if saved.is_ok() {
                    st.snapshots_saved += 1;
                }
            }
        }
        Ok(_) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("dmh_emas") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some("empty response".into());
                st.status = "degraded".into();
            }
        }
        Err(err) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("dmh_emas") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some(err);
                st.status = "degraded".into();
            }
        }
    }

    // 2. METAR / SPECI (SGAS, SGES, SARP, SARC, SARE)
    match fetch_url_bytes(
        "https://aviationweather.gov/api/data/metar?ids=SGAS,SGES,SARP,SARC,SARE&format=raw&hours=2",
    )
    .await
    {
        Ok(bytes) if !bytes.is_empty() => {
            let fname = format!("metar_{stamp}.txt");
            let saved = store.write_snapshot("surface", &fname, "metar", &bytes, "ok");
            let mut h_guard = history.write().await;
            let mut parsed = parse_metar_raw(&bytes, now_sec, &mut h_guard);
            collected_stations.append(&mut parsed);

            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("metar") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_ok_utc = Some(now_utc.clone());
                st.last_error = None;
                st.last_bytes = bytes.len();
                st.status = "live".into();
                if saved.is_ok() {
                    st.snapshots_saved += 1;
                }
            }
        }
        Ok(_) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("metar") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some("empty response".into());
                st.status = "degraded".into();
            }
        }
        Err(err) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("metar") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some(err);
                st.status = "degraded".into();
            }
        }
    }

    if !collected_stations.is_empty() {
        let h_guard = history.read().await;
        let snap = build_live_snapshot(now_utc.clone(), collected_stations, &h_guard);
        let mut live_guard = live_stations.write().await;
        *live_guard = snap;
    }

    // 3. GOES-19 ABI live S3 probe
    let prefix = goes19_prefix_for_epoch(now_sec);
    let goes_url = format!(
        "https://noaa-goes19.s3.amazonaws.com/?list-type=2&prefix={prefix}&max-keys=5"
    );
    match fetch_url_bytes(&goes_url).await {
        Ok(bytes) if !bytes.is_empty() => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("goes19") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_ok_utc = Some(now_utc.clone());
                st.last_error = None;
                st.last_bytes = bytes.len();
                st.status = "live".into();
            }
        }
        Err(err) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("goes19") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some(err);
                st.status = "degraded".into();
            }
        }
        Ok(_) => {}
    }

    // 4. OMBG UNA
    match fetch_url_bytes("https://ombg.pol.una.py/api/observations/latest").await {
        Ok(bytes) if !bytes.is_empty() => {
            let fname = format!("ombg_{stamp}.json");
            let saved = store.write_snapshot("surface", &fname, "ombg_una", &bytes, "ok");
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("ombg_una") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_ok_utc = Some(now_utc);
                st.last_error = None;
                st.last_bytes = bytes.len();
                st.status = "live".into();
                if saved.is_ok() {
                    st.snapshots_saved += 1;
                }
            }
        }
        Ok(_) => {}
        Err(err) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("ombg_una") {
                st.last_attempt_utc = Some(now_utc);
                st.last_error = Some(err);
                st.status = "degraded".into();
            }
        }
    }
}

pub async fn refresh_nwp_gfs(
    store: &ArchiveStore,
    sources: &SharedSources,
    nwp_data: &SharedNwp,
) {
    let gfs_path = store.root.join("nwp").join("gfs_live_latest.json");
    let needs_fetch = match std::fs::metadata(&gfs_path).and_then(|m| m.modified()) {
        Ok(mod_t) => SystemTime::now()
            .duration_since(mod_t)
            .map(|d| d.as_secs() > 10_800)
            .unwrap_or(true),
        Err(_) => true,
    };

    if needs_fetch && Path::new("scripts/fetch_nwp_gfs.R").exists() {
        let _ = Command::new("Rscript")
            .args(["scripts/fetch_nwp_gfs.R", &gfs_path.to_string_lossy()])
            .output()
            .await;
    }

    if let Ok(bytes) = tokio::fs::read(&gfs_path).await {
        if let Ok(parsed) = serde_json::from_slice::<LiveNwpDataset>(&bytes) {
            let cy = parsed.cycle_utc.clone();
            let mut guard = nwp_data.write().await;
            *guard = Some(parsed);

            let mut s_guard = sources.write().await;
            if let Some(st) = s_guard.get_mut("nwp_gefs") {
                st.status = "live".into();
                st.last_ok_utc = Some(cy);
                st.last_bytes = bytes.len();
                st.last_error = None;
            }
        }
    }
}

pub async fn refresh_nwp_ecmwf(
    store: &ArchiveStore,
    sources: &SharedSources,
    nwp_data: &SharedNwp,
) {
    let url = "https://api.open-meteo.com/v1/ecmwf?latitude=-25.28,-25.45,-25.51,-27.05,-22.55&longitude=-57.63,-57.50,-54.85,-55.85,-59.80&hourly=precipitation,wind_gusts_10m&forecast_hours=24";
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let now_utc = format_epoch_utc(now_sec);

    let bytes = match fetch_url_bytes(url).await {
        Ok(b) => b,
        Err(err) => {
            let mut s_guard = sources.write().await;
            if let Some(st) = s_guard.get_mut("ecmwf_ifs") {
                st.last_attempt_utc = Some(now_utc);
                st.last_error = Some(err);
                st.status = "degraded".into();
            }
            return;
        }
    };

    let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let Some(arr) = parsed.as_array() else {
        return;
    };

    let fname = format!("ecmwf_{}.json", compact_utc_stamp(now_sec));
    let _ = store.write_snapshot("nwp", &fname, "ecmwf_ifs", &bytes, "ok");

    // Multi-model blend (50% GFS + 50% ECMWF IFS) on matching anchor points
    let anchors: [(f64, f64); 5] = [
        (-25.28, -57.63), // Asunción
        (-25.45, -57.50), // Central
        (-25.51, -54.85), // Alto Paraná
        (-27.05, -55.85), // Itapúa
        (-22.55, -59.80), // Chaco
    ];

    let mut nwp_guard = nwp_data.write().await;
    if let Some(ref mut gfs) = *nwp_guard {
        let [w, s, e, n] = gfs.py_grid.bbox;
        let nx = gfs.py_grid.nx;
        let ny = gfs.py_grid.ny;
        let dlon = (e - w) / (nx - 1).max(1) as f64;
        let dlat = (n - s) / (ny - 1).max(1) as f64;

        for (h_key, frame) in gfs.py_frames.iter_mut() {
            let h_idx: usize = h_key.parse().unwrap_or(0).min(23);
            for (idx_pt, (alat, alon)) in anchors.iter().enumerate() {
                let Some(pt) = arr.get(idx_pt) else { continue };
                let precip_mm = pt["hourly"]["precipitation"][h_idx].as_f64().unwrap_or(0.0);
                let gust_kmh = pt["hourly"]["wind_gusts_10m"][h_idx].as_f64().unwrap_or(0.0);
                let ecmwf_rain_pct = ((precip_mm / 15.0) * 100.0).clamp(0.0, 100.0);
                let ecmwf_wind_pct = (((gust_kmh - 25.0) / 55.0) * 100.0).clamp(0.0, 100.0);

                for iy in 0..ny {
                    let lat = n - (iy as f64) * dlat;
                    for ix in 0..nx {
                        let lon = w + (ix as f64) * dlon;
                        let d = (lon - alon).hypot(lat - alat);
                        if d < 1.2 {
                            let w_blend = 0.5 * (-(d / 0.55).powi(2)).exp();
                            let i = iy * nx + ix;
                            frame.rain[i] = ((frame.rain[i] as f64) * (1.0 - w_blend) + ecmwf_rain_pct * w_blend).round() as u8;
                            frame.wind_gust[i] = ((frame.wind_gust[i] as f64) * (1.0 - w_blend) + ecmwf_wind_pct * w_blend).round() as u8;
                        }
                    }
                }
            }
        }
        if !gfs.source.contains("ECMWF") {
            gfs.source = format!("{} + ECMWF IFS", gfs.source);
        }
    }
    drop(nwp_guard);

    let mut s_guard = sources.write().await;
    if let Some(st) = s_guard.get_mut("ecmwf_ifs") {
        st.status = "live".into();
        st.last_attempt_utc = Some(now_utc.clone());
        st.last_ok_utc = Some(now_utc);
        st.last_bytes = bytes.len();
        st.last_error = None;
        st.snapshots_saved += 1;
    }
}

pub async fn check_border_radars(sources: &SharedSources) {
    let now_utc = format_epoch_utc(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    let url = "https://www.smn.gob.ar/";
    let res = fetch_url_bytes(url).await;
    let mut s_guard = sources.write().await;
    if let Some(st) = s_guard.get_mut("sinarame_radar") {
        st.last_attempt_utc = Some(now_utc.clone());
        match res {
            Ok(b) => {
                st.status = "live".into();
                st.last_ok_utc = Some(now_utc);
                st.last_bytes = b.len();
                st.last_error = None;
            }
            Err(e) => {
                st.status = "degraded".into();
                st.last_error = Some(e);
            }
        }
    }
}

pub async fn refresh_goes_live(store: &ArchiveStore) {
    let goes_dir = store.root.join("goes");
    let png_path = goes_dir.join("goes19_c13_sa_latest.png");
    let needs_fetch = match std::fs::metadata(&png_path).and_then(|m| m.modified()) {
        Ok(mod_t) => SystemTime::now()
            .duration_since(mod_t)
            .map(|d| d.as_secs() > 600)
            .unwrap_or(true),
        Err(_) => true,
    };
    if needs_fetch && Path::new("scripts/fetch_goes_live.R").exists() {
        let _ = Command::new("Rscript")
            .args(["scripts/fetch_goes_live.R", &goes_dir.to_string_lossy()])
            .output()
            .await;
    }
}

pub fn spawn_ingest_scheduler(
    store: ArchiveStore,
    sources: SharedSources,
    live_stations: SharedLiveStations,
    history: SharedPressureHistory,
    nwp_data: SharedNwp,
) {
    tokio::spawn(async move {
        refresh_nwp_gfs(&store, &sources, &nwp_data).await;
        refresh_nwp_ecmwf(&store, &sources, &nwp_data).await;
        refresh_goes_live(&store).await;
        run_ingest_cycle(&store, &sources, &live_stations, &history).await;
        check_border_radars(&sources).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        let mut ticks = 0u64;
        loop {
            interval.tick().await;
            ticks += 1;
            run_ingest_cycle(&store, &sources, &live_stations, &history).await;
            check_border_radars(&sources).await;
            refresh_goes_live(&store).await;
            if ticks % 18 == 0 {
                refresh_nwp_gfs(&store, &sources, &nwp_data).await;
                refresh_nwp_ecmwf(&store, &sources, &nwp_data).await;
            }
        }
    });
}
