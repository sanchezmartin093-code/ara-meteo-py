//! Live meteorological ingestion scheduler (Phase 1) for Ára Alert.
//! Fetches DMH EMAs, METAR/SPECI, OMBG UNA, and probes NOAA GOES-19 S3 availability,
//! archives raw snapshots via `ArchiveStore`, and updates live surface stations.

use crate::archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use crate::surface::{
    build_live_snapshot, parse_dmh_emas, parse_metar_raw, LiveStation, LiveStationsSnapshot,
    PressureHistory,
};
use clima_core::{GridSpec, HourlyFrame, WakeLowStatus};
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

/// Compact GOES-19 numeric grid written by `scripts/fetch_goes_products.R`.
///
/// The numeric grid can carry `null` cells (DQF-masked or missing pixels) and
/// `cooling_k_per_min` is a scalar `null` instead of an array when no previous
/// frame was accepted (docs/GOES_PRODUCTS.md §5.4). The tolerant deserializer
/// turns anything that is not an array into an empty vector, which downstream
/// samplers treat as "no data".
#[derive(Debug, Clone, Deserialize)]
pub struct GoesNumeric {
    /// Reference scan time, kept for the published numeric-grid contract.
    #[allow(dead_code)]
    pub frame_utc: String,
    pub bbox: [f64; 4],
    pub nx: usize,
    pub ny: usize,
    #[serde(default, deserialize_with = "opt_f32_array")]
    pub bt_c13_c: Vec<Option<f32>>,
    #[serde(default, deserialize_with = "opt_f32_array")]
    pub btd_c08_c13_k: Vec<Option<f32>>,
    #[serde(default, deserialize_with = "opt_f32_array")]
    pub btd_c13_c15_k: Vec<Option<f32>>,
    #[serde(default, deserialize_with = "opt_f32_array")]
    pub cooling_k_per_min: Vec<Option<f32>>,
    /// Optional GLM flash density (flashes / 10 min / cell). The GOES numeric
    /// producer emits this field when LCFA flashes are available; null/absent
    /// values yield an empty vector and the hazard pass receives `None`.
    #[serde(default, deserialize_with = "opt_f32_array")]
    pub glm_flash_density: Vec<Option<f32>>,
}

/// Deserialize a JSON array into `Vec<Option<f32>>`; `null` entries become
/// `None`, numbers are cast to `f32`, and a non-array payload (including the
/// scalar `null` used for a missing cooling raster) yields an empty vector.
fn opt_f32_array<'de, D>(deserializer: D) -> Result<Vec<Option<f32>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .map(|v| v.as_f64().map(|f| f as f32).filter(|f| f.is_finite()))
            .collect(),
        _ => Vec::new(),
    })
}

pub type SharedGoesNumeric = Arc<RwLock<Option<GoesNumeric>>>;

pub fn initial_goes_numeric() -> SharedGoesNumeric {
    Arc::new(RwLock::new(None))
}

/// Observed cold-cloud motion from `scripts/nowcast_optical_flow.R`
/// (`ara-alert/nowcast-optical-flow/v0`). One rigid vector for the whole
/// domain; it is an observation to blend with the NWP/Corfidi steering, not a
/// forecast by itself (docs/NOWCAST_MOTION.md §2.3).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct GoesMotion {
    #[serde(default)]
    pub schema: String,
    /// Parsed for the schema contract; freshness is enforced from the file
    /// modification time in `refresh_optical_flow`.
    #[serde(default)]
    #[allow(dead_code)]
    pub generated_utc: String,
    #[serde(default)]
    pub motion: GoesMotionVector,
    /// Source frames of the optical-flow pair; kept for traceability even
    /// though the ETA blend only needs the vector.
    #[serde(default)]
    #[allow(dead_code)]
    pub source_frames: GoesMotionFrames,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GoesMotionVector {
    #[serde(default)]
    pub u_kmh: f64,
    #[serde(default)]
    pub v_kmh: f64,
    /// Published speed; the vector components are authoritative here.
    #[serde(default)]
    #[allow(dead_code)]
    pub speed_kmh: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GoesMotionFrames {
    #[serde(default)]
    #[allow(dead_code)]
    pub cur_utc: Option<String>,
}

impl GoesMotion {
    pub const SCHEMA_PREFIX: &'static str = "ara-alert/nowcast-optical-flow";

    /// Accept only the documented schema with a finite, non-calm vector.
    /// A missing or calm observation returns `None` so the caller falls back
    /// to NWP instead of treating "no motion" as a measurement.
    pub fn vector_kmh(&self) -> Option<(f64, f64)> {
        if !self.schema.starts_with(Self::SCHEMA_PREFIX) {
            return None;
        }
        let (u, v) = (self.motion.u_kmh, self.motion.v_kmh);
        if u.is_finite() && v.is_finite() && u.hypot(v) > 1e-9 {
            Some((u, v))
        } else {
            None
        }
    }
}

pub type SharedGoesMotion = Arc<RwLock<Option<GoesMotion>>>;

pub fn initial_goes_motion() -> SharedGoesMotion {
    Arc::new(RwLock::new(None))
}

/// Maximum age (seconds) of the optical-flow JSON accepted as a live vector.
const MOTION_MAX_AGE_SEC: u64 = 3_600;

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
        ("goes19_products", "GOES-19 ABI/GLM products (NOAA S3)", 30),
        ("nwp_gfs", "NOAA GFS 0.25° (NOMADS)", 360),
        ("nwp_gefs", "NOAA GEFS 31-member (NOMADS)", 360),
        (
            "ecmwf_ifs",
            "ECMWF IFS/AIFS Open Data (pending GRIB decode)",
            360,
        ),
        ("sinarame_radar", "Radares Fronterizos SINARAME (NEA)", 15),
    ];
    for (id, label, cadence_min) in entries {
        map.insert(
            id.to_string(),
            SourceStatus {
                id: id.to_string(),
                label: label.to_string(),
                cadence_min,
                status: if id == "nwp_gfs" {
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
        wake_low_status: WakeLowStatus::InsufficientData.as_str().into(),
        pressure_network_expected: 0,
        pressure_network_active: 0,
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
    let mdays = [
        31,
        if is_leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let doy: i64 = mdays[..(month as usize - 1)].iter().sum::<i64>() + day;
    format!("ABI-L2-CMIPF/{year:04}/{doy:03}/{hour:02}/")
}

/// Read the latest quantitative GOES products and decide whether a cold cloud
/// shield covered >50% of the Paraguay window. `None` means no fresh product.
fn read_cold_cloud_flag(store: &ArchiveStore) -> Option<bool> {
    let path = store.root.join("goes").join("goes19_products_latest.json");
    let bytes = std::fs::read(path).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let frac = v
        .pointer("/cloud_fractions/bt_lt_m60")
        .and_then(|x| x.as_f64())?;
    Some(frac >= 0.5)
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
        let cold_cloud = read_cold_cloud_flag(store);
        let snap = build_live_snapshot(now_utc.clone(), collected_stations, &h_guard, cold_cloud);
        let mut live_guard = live_stations.write().await;
        *live_guard = snap;
    }

    // 3. GOES-19 ABI live S3 probe
    let prefix = goes19_prefix_for_epoch(now_sec);
    let goes_url =
        format!("https://noaa-goes19.s3.amazonaws.com/?list-type=2&prefix={prefix}&max-keys=5");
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

pub async fn refresh_nwp_gfs(store: &ArchiveStore, sources: &SharedSources, nwp_data: &SharedNwp) {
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
            if let Some(st) = s_guard.get_mut("nwp_gfs") {
                st.status = "live".into();
                st.last_ok_utc = Some(cy);
                st.last_bytes = bytes.len();
                st.last_error = None;
            }
        }
    }
}

fn same_grid(a: &GridSpec, b: &GridSpec) -> bool {
    a.nx == b.nx && a.ny == b.ny && a.bbox == b.bbox
}

fn merge_ensemble(base: &mut LiveNwpDataset, ens: &LiveNwpDataset) {
    if !same_grid(&base.grid, &ens.grid) || !same_grid(&base.py_grid, &ens.py_grid) {
        return;
    }
    for (h, ef) in &ens.frames {
        if let Some(bf) = base.frames.get_mut(h) {
            bf.ens_rain_1mm = ef.ens_rain_1mm.clone();
            bf.ens_rain_15mm = ef.ens_rain_15mm.clone();
            bf.ens_gust_70kmh = ef.ens_gust_70kmh.clone();
        }
    }
    for (h, ef) in &ens.py_frames {
        if let Some(bf) = base.py_frames.get_mut(h) {
            bf.ens_rain_1mm = ef.ens_rain_1mm.clone();
            bf.ens_rain_15mm = ef.ens_rain_15mm.clone();
            bf.ens_gust_70kmh = ef.ens_gust_70kmh.clone();
        }
    }
    if !base.source.contains("GEFS") {
        base.source = format!("{} + GEFS {}", base.source, ens.cycle_utc);
    }
}

/// Load the NOAA GEFS probability fields (public domain, 31 members) and merge
/// the ensemble fractions into the deterministic GFS frames. The GFS MUCAPE/CIN
/// and shear fields are retained; GEFS only supplies real ensemble fractions.
pub async fn refresh_nwp_gefs(store: &ArchiveStore, sources: &SharedSources, nwp_data: &SharedNwp) {
    let gefs_path = store.root.join("nwp").join("gefs_live_latest.json");
    let needs_fetch = match std::fs::metadata(&gefs_path).and_then(|m| m.modified()) {
        Ok(mod_t) => SystemTime::now()
            .duration_since(mod_t)
            .map(|d| d.as_secs() > 21_600)
            .unwrap_or(true),
        Err(_) => true,
    };

    if needs_fetch && Path::new("scripts/fetch_nwp_gefs.R").exists() {
        let _ = Command::new("Rscript")
            .args(["scripts/fetch_nwp_gefs.R", &gefs_path.to_string_lossy()])
            .output()
            .await;
    }

    let Ok(bytes) = tokio::fs::read(&gefs_path).await else {
        return;
    };
    let Ok(parsed) = serde_json::from_slice::<LiveNwpDataset>(&bytes) else {
        return;
    };
    let cycle = parsed.cycle_utc.clone();
    let n_frames = parsed.frames.len();
    let mut guard = nwp_data.write().await;
    if let Some(ref mut gfs) = *guard {
        merge_ensemble(gfs, &parsed);
    } else {
        *guard = Some(parsed);
    }
    drop(guard);

    let mut s_guard = sources.write().await;
    if let Some(st) = s_guard.get_mut("nwp_gefs") {
        st.status = "live".into();
        st.last_attempt_utc = Some(format_epoch_utc(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        ));
        st.last_ok_utc = Some(cycle);
        st.last_bytes = bytes.len();
        st.last_error = None;
        if n_frames > 0 {
            st.snapshots_saved += 1;
        }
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

pub async fn refresh_goes_products(
    store: &ArchiveStore,
    sources: &SharedSources,
    goes_numeric: &SharedGoesNumeric,
) {
    let goes_dir = store.root.join("goes");
    let products_dir = goes_dir.join("products");
    let json_path = goes_dir.join("goes19_products_latest.json");
    let needs_fetch = match std::fs::metadata(&json_path).and_then(|m| m.modified()) {
        Ok(mod_t) => SystemTime::now()
            .duration_since(mod_t)
            .map(|d| d.as_secs() > 1_800)
            .unwrap_or(true),
        Err(_) => true,
    };
    if needs_fetch && Path::new("scripts/fetch_goes_products.R").exists() {
        let _ = Command::new("Rscript")
            .args([
                "scripts/fetch_goes_products.R",
                "--out-dir",
                &goes_dir.to_string_lossy(),
                "--products-dir",
                &products_dir.to_string_lossy(),
            ])
            .output()
            .await;
    }

    let numeric_path = goes_dir.join("goes19_numeric_latest.json");
    if let Ok(bytes) = tokio::fs::read(&numeric_path).await {
        if let Ok(parsed) = serde_json::from_slice::<GoesNumeric>(&bytes) {
            *goes_numeric.write().await = Some(parsed);
        }
    }

    let mut guard = sources.write().await;
    if let Some(st) = guard.get_mut("goes19_products") {
        st.status = if json_path.exists() {
            "live"
        } else {
            "degraded"
        }
        .into();
        if json_path.exists() {
            st.last_ok_utc = Some(format_epoch_utc(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            ));
            st.last_bytes = std::fs::metadata(&json_path)
                .map(|m| m.len() as usize)
                .unwrap_or(0);
            st.last_error = None;
        } else {
            st.last_error = Some("GOES products JSON not produced".into());
        }
    }
}

pub async fn refresh_optical_flow(store: &ArchiveStore, goes_motion: &SharedGoesMotion) {
    let goes_dir = store.root.join("goes");
    let out = goes_dir.join("goes19_motion_latest.json");
    let needs = match std::fs::metadata(&out).and_then(|m| m.modified()) {
        Ok(mod_t) => SystemTime::now()
            .duration_since(mod_t)
            .map(|d| d.as_secs() > 1_200)
            .unwrap_or(true),
        Err(_) => true,
    };
    if needs && Path::new("scripts/nowcast_optical_flow.R").exists() {
        let _ = Command::new("Rscript")
            .args([
                "scripts/nowcast_optical_flow.R",
                "--dir",
                &goes_dir.to_string_lossy(),
                "--out",
                &out.to_string_lossy(),
            ])
            .output()
            .await;
    }

    // Load only a fresh, schema-valid, finite vector. A stale or malformed
    // file clears the shared slot so the ETA vectors fall back to NWP rather
    // than steering with an old measurement (SAP missing-data rule).
    let fresh = std::fs::metadata(&out)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_secs() <= MOTION_MAX_AGE_SEC)
        .unwrap_or(false);
    let parsed = if fresh {
        tokio::fs::read(&out)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<GoesMotion>(&bytes).ok())
            .filter(|m| m.vector_kmh().is_some())
    } else {
        None
    };
    *goes_motion.write().await = parsed;
}

pub fn spawn_ingest_scheduler(
    store: ArchiveStore,
    sources: SharedSources,
    live_stations: SharedLiveStations,
    history: SharedPressureHistory,
    nwp_data: SharedNwp,
    goes_numeric: SharedGoesNumeric,
    goes_motion: SharedGoesMotion,
) {
    tokio::spawn(async move {
        refresh_nwp_gfs(&store, &sources, &nwp_data).await;
        refresh_nwp_gefs(&store, &sources, &nwp_data).await;
        refresh_goes_live(&store).await;
        refresh_goes_products(&store, &sources, &goes_numeric).await;
        refresh_optical_flow(&store, &goes_motion).await;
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
            if ticks.is_multiple_of(3) {
                refresh_goes_products(&store, &sources, &goes_numeric).await;
                refresh_optical_flow(&store, &goes_motion).await;
            }
            if ticks.is_multiple_of(18) {
                refresh_nwp_gfs(&store, &sources, &nwp_data).await;
                refresh_nwp_gefs(&store, &sources, &nwp_data).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_goes_numeric_tolerates_null_and_scalar_fields() {
        let json = r#"{
            "frame_utc": "2026-12-12T02:40:20Z",
            "bbox": [-63.5, -28.5, -53.5, -19.0],
            "nx": 2, "ny": 1,
            "bt_c13_c": [-40.5, null],
            "btd_c08_c13_k": [5.5, null],
            "btd_c13_c15_k": null,
            "cooling_k_per_min": null
        }"#;
        let g: GoesNumeric = serde_json::from_str(json).unwrap();
        assert_eq!(g.bt_c13_c, vec![Some(-40.5), None]);
        assert_eq!(g.btd_c08_c13_k, vec![Some(5.5), None]);
        assert!(g.btd_c13_c15_k.is_empty(), "scalar null is not an array");
        assert!(g.cooling_k_per_min.is_empty(), "scalar null cooling");
    }

    #[test]
    fn test_goes_numeric_parses_optional_glm_flash_density() {
        let with = r#"{
            "frame_utc": "2026-12-12T02:40:20Z",
            "bbox": [-63.5, -28.5, -53.5, -19.0],
            "nx": 3, "ny": 1,
            "bt_c13_c": [-40.5, null, -42.0],
            "glm_flash_density": [8.0, null, 0.0]
        }"#;
        let g: GoesNumeric = serde_json::from_str(with).unwrap();
        assert_eq!(
            g.glm_flash_density,
            vec![Some(8.0), None, Some(0.0)],
            "numbers and nulls are preserved"
        );

        // The field is optional: an older writer that never emits it parses
        // to an empty vector, which samplers treat as "no data".
        let without = r#"{
            "frame_utc": "2026-12-12T02:40:20Z",
            "bbox": [-63.5, -28.5, -53.5, -19.0],
            "nx": 3, "ny": 1,
            "bt_c13_c": [-40.5, null, -42.0]
        }"#;
        let g: GoesNumeric = serde_json::from_str(without).unwrap();
        assert!(g.glm_flash_density.is_empty());
    }

    #[test]
    fn test_goes_motion_requires_schema_and_finite_vector() {
        let ok = r#"{
            "schema": "ara-alert/nowcast-optical-flow/v0",
            "generated_utc": "2026-12-12T02:53:32Z",
            "motion": {"u_kmh": 20.676, "v_kmh": -17.041,
                       "speed_kmh": 26.793},
            "source_frames": {"cur_utc": "2026-12-12T02:40:20Z"}
        }"#;
        let m: GoesMotion = serde_json::from_str(ok).unwrap();
        assert_eq!(m.vector_kmh(), Some((20.676, -17.041)));
        assert_eq!(
            m.source_frames.cur_utc.as_deref(),
            Some("2026-12-12T02:40:20Z")
        );

        let wrong_schema = GoesMotion {
            schema: "other/v0".into(),
            motion: GoesMotionVector {
                u_kmh: 10.0,
                v_kmh: 10.0,
                speed_kmh: 14.1,
            },
            ..Default::default()
        };
        assert_eq!(wrong_schema.vector_kmh(), None);

        let calm = GoesMotion {
            schema: "ara-alert/nowcast-optical-flow/v0".into(),
            ..Default::default()
        };
        assert_eq!(calm.vector_kmh(), None, "calm is not an observation");
    }
}
