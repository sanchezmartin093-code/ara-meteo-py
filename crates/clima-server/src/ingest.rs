//! Live meteorological ingestion scheduler (Phase 1) for Ára Alert.
//! Fetches DMH EMAs, METAR/SPECI, OMBG UNA, and probes NOAA GOES-19 S3 availability,
//! archives raw snapshots via `ArchiveStore`, and updates live surface stations.
//! It also blends the deterministic ECMWF IFS 0.25° Open Data artifact written by
//! `scripts/fetch_nwp_ecmwf_open.R --fetch` onto the live GFS/GEFS dataset (see
//! `refresh_nwp_ecmwf`); the server never downloads GRIB itself.

use crate::archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use crate::surface::{
    build_live_snapshot, parse_dmh_emas, parse_metar_raw, parse_ombg_raw, parse_utc_to_epoch,
    LiveStation, LiveStationsSnapshot, PressureHistory, RainHistory,
};
use clima_core::{GridSpec, HourlyFrame, WakeLowStatus};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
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

/// Whether this process may invoke the out-of-process R fetchers.
///
/// Production can run the HTTP server with `ARA_INGEST_SCRIPTS=0` and let the
/// `clima-ingest` binary (cron/systemd timer) own Rscript, keeping the public
/// web process free of R and heavy GRIB/NetCDF work.
pub fn scripts_enabled() -> bool {
    std::env::var("ARA_INGEST_SCRIPTS")
        .map(|v| !(v == "0" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true)
}

fn script_available(path: &str) -> bool {
    scripts_enabled() && Path::new(path).exists()
}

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
pub type SharedRainHistory = Arc<RwLock<RainHistory>>;

pub fn initial_sources() -> SharedSources {
    let mut map = BTreeMap::new();
    let entries = [
        ("dmh_emas", "DMH EMAs (Paraguay)", 10),
        ("metar", "METAR/SPECI (PY/NEA/BR airports)", 15),
        ("ombg_una", "OMBG San Lorenzo (UNA)", 60),
        ("goes19", "GOES-19 ABI/GLM (NOAA S3)", 10),
        ("goes19_products", "GOES-19 ABI/GLM products (NOAA S3)", 30),
        ("nwp_gfs", "NOAA GFS 0.25° (NOMADS)", 360),
        ("nwp_gefs", "NOAA GEFS 31-member (NOMADS)", 360),
        (
            "ecmwf_ifs",
            "ECMWF IFS 0.25° Open Data (deterministic blend)",
            360,
        ),
        ("wrf_smn", "WRF-SMN 4 km precipitation artifact", 360),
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
    let response = crate::http::client()
        .get(url)
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| format!("http error: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("http status {}", response.status()));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|e| format!("http body error: {e}"))
}

/// Like `fetch_url_bytes`, but keeps a short upstream error body so a 429 or
/// proxy error is visible in `/api/sources` instead of a generic status line.
async fn fetch_url_bytes_detail(url: &str) -> Result<Vec<u8>, String> {
    let response = crate::http::client()
        .get(url)
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| format!("http error: {e}"))?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("http body error: {e}"))?;
    if !status.is_success() {
        let text = String::from_utf8_lossy(&bytes);
        let snippet: String = text.trim().chars().take(160).collect();
        return Err(format!(
            "http status {}{}",
            status.as_u16(),
            if snippet.is_empty() {
                String::new()
            } else {
                format!(": {snippet}")
            }
        ));
    }
    Ok(bytes.to_vec())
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

const RAIN_HISTORY_FILE: &str = "rain_history.json";
const PRESSURE_HISTORY_FILE: &str = "pressure_history.json";

/// Restore the rolling pressure/wind history after a restart so the wake-low
/// detector retains its 15-30 min tendencies and wind veer across deploys.
pub fn load_pressure_history(store: &ArchiveStore, now_sec: u64) -> PressureHistory {
    let path = store.root.join("surface").join(PRESSURE_HISTORY_FILE);
    let mut history = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PressureHistory>(&bytes).ok())
        .unwrap_or_default();
    history.prune(now_sec);
    history
}

fn persist_pressure_history(store: &ArchiveStore, history: &PressureHistory) {
    let dir = store.root.join("surface");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(PRESSURE_HISTORY_FILE);
    let tmp = dir.join(format!(".{PRESSURE_HISTORY_FILE}.tmp"));
    if let Ok(bytes) = serde_json::to_vec(history) {
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn load_rain_history(store: &ArchiveStore, now_sec: u64) -> RainHistory {
    let path = store.root.join("surface").join(RAIN_HISTORY_FILE);
    let mut history = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RainHistory>(&bytes).ok())
        .unwrap_or_default();
    history.prune(now_sec);
    history
}

/// Community PWS contributions are archived under `community_stations/` as
/// one JSON snapshot per report. Reload the newest fresh record per station on
/// startup so a restart does not silently discard the pilot observations.
pub fn load_community_stations(store: &ArchiveStore, now_sec: u64) -> Vec<LiveStation> {
    let dir = store.root.join("community_stations");
    let mut latest: BTreeMap<String, (String, LiveStation)> = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("pws_") || !name.ends_with(".json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(station) = serde_json::from_slice::<LiveStation>(&bytes) else {
            continue;
        };
        let fresh = parse_utc_to_epoch(&station.obs_local)
            .map(|t| now_sec.saturating_sub(t) <= 6 * 3_600)
            .unwrap_or(false);
        if !fresh {
            continue;
        }
        let replace = latest
            .get(&station.id)
            .map(|(existing, _)| name.as_str() > existing.as_str())
            .unwrap_or(true);
        if replace {
            latest.insert(station.id.clone(), (name, station));
        }
    }
    latest.into_values().map(|(_, station)| station).collect()
}

fn persist_rain_history(store: &ArchiveStore, history: &RainHistory) {
    let dir = store.root.join("surface");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(RAIN_HISTORY_FILE);
    let tmp = dir.join(format!(".{RAIN_HISTORY_FILE}.tmp"));
    if let Ok(bytes) = serde_json::to_vec(history) {
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn ombg_payload_has_observations(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Array(items)) => !items.is_empty(),
        Ok(serde_json::Value::Object(map)) => !map.is_empty(),
        _ => false,
    }
}

pub async fn run_ingest_cycle(
    store: &ArchiveStore,
    sources: &SharedSources,
    live_stations: &SharedLiveStations,
    history: &SharedPressureHistory,
    rain_history: &SharedRainHistory,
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
            let mut r_guard = rain_history.write().await;
            let mut parsed = parse_dmh_emas(&bytes, now_sec, &mut h_guard, &mut r_guard);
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

    // 2. METAR / SPECI (Paraguay airports + NEA Argentina / S Brazil)
    match fetch_url_bytes(
        "https://aviationweather.gov/api/data/metar?ids=SGAS,SGES,SGCO,SGEN,SGGR,SGLV,SGME,SGPC,SGPI,SGPJ,SGSJ,SGSP,SARP,SARC,SARE,SARF,SARI,SBPP,SBFI,SBCA&format=raw&hours=2",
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

    // 3. OMBG UNA. The public site uses `proxy_ambient.php?limit=576` (Ambient
    // Weather proxy). Parse it before building the live snapshot so a fresh
    // OMBG observation (pressure, gust, rain) joins the current cycle; stale
    // archives are kept in `datos/archive/surface/` but never labelled live.
    let ombg_primary =
        fetch_url_bytes_detail("https://ombg.pol.una.py/proxy_ambient.php?limit=576").await;
    let ombg_result = match ombg_primary {
        Ok(bytes) if ombg_payload_has_observations(&bytes) => Ok(bytes),
        Ok(bytes) => {
            // Empty array: ask the plain endpoint for the failure reason (and
            // accept it if it happens to carry a valid array).
            match fetch_url_bytes_detail("https://ombg.pol.una.py/proxy_ambient.php").await {
                Ok(fallback) if ombg_payload_has_observations(&fallback) => Ok(fallback),
                Ok(_) => Err(format!(
                    "OMBG proxy returned an empty array ({} bytes); upstream Ambient Weather unavailable or rate-limited",
                    bytes.len()
                )),
                Err(err) => Err(format!(
                    "OMBG proxy returned an empty array ({} bytes); diagnostic call failed: {err}",
                    bytes.len()
                )),
            }
        }
        Err(err) => Err(err),
    };
    match ombg_result {
        Ok(bytes) => {
            let fname = format!("ombg_{stamp}.json");
            let saved = store.write_snapshot("surface", &fname, "ombg_una", &bytes, "ok");
            let (mut parsed_ombg, latest_epoch) = {
                let mut h_guard = history.write().await;
                let mut r_guard = rain_history.write().await;
                parse_ombg_raw(&bytes, now_sec, &mut h_guard, &mut r_guard)
            };
            let fresh = latest_epoch
                .map(|e| now_sec.saturating_sub(e) <= 3 * 3_600)
                .unwrap_or(false);
            if fresh {
                collected_stations.append(&mut parsed_ombg);
            }
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("ombg_una") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_bytes = bytes.len();
                if saved.is_ok() {
                    st.snapshots_saved += 1;
                }
                if fresh {
                    st.last_ok_utc = latest_epoch.map(format_epoch_utc);
                    st.last_error = None;
                    st.status = "live".into();
                } else {
                    if let Some(e) = latest_epoch {
                        st.last_ok_utc = Some(format_epoch_utc(e));
                    }
                    st.last_error = Some(match latest_epoch {
                        Some(e) => format!(
                            "stale OMBG archive: latest observation {} UTC ({} min old)",
                            format_epoch_utc(e),
                            now_sec.saturating_sub(e) / 60
                        ),
                        None => "OMBG payload has no valid observations".into(),
                    });
                    st.status = "degraded".into();
                }
            }
        }
        Err(err) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("ombg_una") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some(err);
                st.status = "degraded".into();
            }
        }
    }

    if !collected_stations.is_empty() {
        // Preserve fresh community PWS observations across the 10-min official
        // station refresh (they are not re-fetched from DMH/METAR).
        {
            let live_guard = live_stations.read().await;
            for station in live_guard
                .stations
                .iter()
                .filter(|s| s.source == "COMMUNITY_PWS")
            {
                let fresh = parse_utc_to_epoch(&station.obs_local)
                    .map(|t| now_sec.saturating_sub(t) <= 6 * 3_600)
                    .unwrap_or(false);
                if fresh && !collected_stations.iter().any(|s| s.id == station.id) {
                    collected_stations.push(station.clone());
                }
            }
        }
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

    // Persist the rolling rain archive after every cycle. It is small (one
    // sample per station per 10 min for 120 h) and lets a restart keep the
    // observed antecedent instead of starting dry.
    let rain = rain_history.read().await;
    persist_rain_history(store, &rain);
    let pressure = history.read().await;
    persist_pressure_history(store, &pressure);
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

    if needs_fetch && script_available("scripts/fetch_nwp_gfs.R") {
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

/// WRF-SMN 4 km precipitation artifact written by
/// `scripts/fetch_wrf_smn.R --fetch`. Only the fields the merge consumes are
/// typed; the producer can grow without breaking the server.
#[derive(Debug, Clone, Deserialize)]
struct WrfSmnArtifact {
    #[serde(default)]
    product: String,
    #[serde(default)]
    cycle_utc: Option<String>,
    #[serde(default)]
    valid_utc: Option<String>,
    #[serde(default)]
    lead_hours: u32,
    #[serde(default)]
    bbox: Option<[f64; 4]>,
    #[serde(default)]
    nx: Option<usize>,
    #[serde(default)]
    ny: Option<usize>,
    #[serde(default)]
    rain_mmh: Vec<Option<f32>>,
}

/// Merge a WRF-SMN artifact into the matching `py_frames` lead. The artifact is
/// a deterministic 4 km prior; it never overwrites the GEFS probabilities. A
/// null cell becomes 0.0 (no bonus), never a fabricated rain rate.
fn apply_wrf_smn(base: &mut LiveNwpDataset, artifact: &WrfSmnArtifact) -> bool {
    if artifact.product != "wrf_smn_precip" {
        return false;
    }
    // A lead is relative to its own cycle. Merging a 00Z WRF f003 into a 06Z
    // GFS f003 would be a three-hour time shift, so cycles must match exactly.
    let Some(ref cycle) = artifact.cycle_utc else {
        return false;
    };
    if cycle != &base.cycle_utc {
        return false;
    }
    let n = base.py_grid.nx * base.py_grid.ny;
    if artifact.rain_mmh.len() != n {
        return false;
    }
    if artifact.nx.is_some_and(|v| v != base.py_grid.nx)
        || artifact.ny.is_some_and(|v| v != base.py_grid.ny)
    {
        return false;
    }
    if artifact.bbox.is_some_and(|bbox| bbox != base.py_grid.bbox) {
        return false;
    }
    let key = artifact.lead_hours.to_string();
    let Some(frame) = base.py_frames.get_mut(&key) else {
        return false;
    };
    frame.wrf_rain_mmh = Some(
        artifact
            .rain_mmh
            .iter()
            .map(|v| v.filter(|x| x.is_finite()).unwrap_or(0.0))
            .collect(),
    );
    true
}

/// A WRF-SMN artifact is usable only when its valid time is not older than
/// 6 h and not more than 3 h in the future. Without this gate a stale file
/// would keep adding a rain bonus from a previous cycle.
fn wrf_artifact_fresh(valid_utc: Option<&str>, now_sec: u64) -> bool {
    let Some(t) = valid_utc.and_then(parse_utc_to_epoch) else {
        return false;
    };
    t <= now_sec.saturating_add(3 * 3_600) && now_sec.saturating_sub(t) <= 6 * 3_600
}

pub async fn refresh_wrf_smn(store: &ArchiveStore, sources: &SharedSources, nwp_data: &SharedNwp) {
    let path = store.root.join("nwp").join("wrf_smn_latest.json");
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return;
    };
    let parsed = match serde_json::from_slice::<WrfSmnArtifact>(&bytes) {
        Ok(v) => v,
        Err(err) => {
            let mut guard = sources.write().await;
            if let Some(st) = guard.get_mut("wrf_smn") {
                st.last_error = Some(format!("artifact parse failed: {err}"));
                st.status = "degraded".into();
            }
            return;
        }
    };
    let cycle = parsed.cycle_utc.clone().unwrap_or_default();
    let valid = parsed.valid_utc.clone().unwrap_or_default();
    let lead = parsed.lead_hours;
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fresh = wrf_artifact_fresh(parsed.valid_utc.as_deref(), now_sec);
    let mut guard = nwp_data.write().await;
    let merged = if fresh {
        guard
            .as_mut()
            .map(|base| apply_wrf_smn(base, &parsed))
            .unwrap_or(false)
    } else {
        false
    };
    drop(guard);

    let mut s_guard = sources.write().await;
    if let Some(st) = s_guard.get_mut("wrf_smn") {
        st.last_attempt_utc = Some(valid.clone());
        st.last_bytes = bytes.len();
        if merged {
            st.status = "live".into();
            st.last_ok_utc = Some(cycle);
            st.last_error = None;
            st.snapshots_saved += 1;
        } else {
            st.status = "degraded".into();
            st.last_error = Some(if fresh {
                format!("artifact does not match the national grid or lead {lead}")
            } else {
                "artifact valid_utc is missing, stale (>6 h) or too far in the future".into()
            });
        }
    }
}

fn merge_ensemble(base: &mut LiveNwpDataset, ens: &LiveNwpDataset) -> bool {
    // GEFS frames are keyed by lead relative to the GEFS cycle. Merging a 00Z
    // ensemble into a 06Z deterministic base would shift every probability by
    // six hours, so the cycles must match exactly.
    if ens.cycle_utc != base.cycle_utc {
        return false;
    }
    if !same_grid(&base.grid, &ens.grid) || !same_grid(&base.py_grid, &ens.py_grid) {
        return false;
    }
    for (h, ef) in &ens.frames {
        if let Some(bf) = base.frames.get_mut(h) {
            bf.ens_rain_1mm = ef.ens_rain_1mm.clone();
            bf.ens_rain_15mm = ef.ens_rain_15mm.clone();
            bf.ens_rain_30mm = ef.ens_rain_30mm.clone();
            bf.ens_gust_70kmh = ef.ens_gust_70kmh.clone();
            bf.ens_gust_90kmh = ef.ens_gust_90kmh.clone();
            bf.ens_gust_110kmh = ef.ens_gust_110kmh.clone();
        }
    }
    for (h, ef) in &ens.py_frames {
        if let Some(bf) = base.py_frames.get_mut(h) {
            bf.ens_rain_1mm = ef.ens_rain_1mm.clone();
            bf.ens_rain_15mm = ef.ens_rain_15mm.clone();
            bf.ens_rain_30mm = ef.ens_rain_30mm.clone();
            bf.ens_gust_70kmh = ef.ens_gust_70kmh.clone();
            bf.ens_gust_90kmh = ef.ens_gust_90kmh.clone();
            bf.ens_gust_110kmh = ef.ens_gust_110kmh.clone();
        }
    }
    // GEFS is 3-hourly; the deterministic GFS now carries hourly leads 0-6 h.
    // Linearly interpolate each ensemble fraction between its two bracketing
    // GEFS steps so every hourly frame has a probability instead of silently
    // falling back to the deterministic proxy. No extrapolation is attempted.
    interpolate_ensemble_frame_gaps(&mut base.frames, &ens.frames);
    interpolate_ensemble_frame_gaps(&mut base.py_frames, &ens.py_frames);
    if !base.source.contains("GEFS") {
        base.source = format!("{} + GEFS {}", base.source, ens.cycle_utc);
    }
    true
}

/// Linear interpolation of one optional ensemble field at a fractional step.
/// `None` in either bracketing frame means "no data", never zero.
fn interpolate_ens_field(lo: &Option<Vec<f32>>, hi: &Option<Vec<f32>>, t: f32) -> Option<Vec<f32>> {
    let (Some(lo), Some(hi)) = (lo, hi) else {
        return None;
    };
    if lo.len() != hi.len() {
        return None;
    }
    Some(
        lo.iter()
            .zip(hi.iter())
            .map(|(a, b)| a + (b - a) * t)
            .collect(),
    )
}

fn interpolate_ensemble_frame_gaps(
    base_frames: &mut BTreeMap<String, HourlyFrame>,
    ens_frames: &BTreeMap<String, HourlyFrame>,
) {
    let mut ens_by_lead: BTreeMap<u32, &HourlyFrame> = BTreeMap::new();
    for (key, frame) in ens_frames {
        if let Ok(lead) = key.parse::<u32>() {
            ens_by_lead.insert(lead, frame);
        }
    }
    let leads: Vec<u32> = ens_by_lead.keys().copied().collect();
    if leads.len() < 2 {
        return;
    }
    for (key, frame) in base_frames.iter_mut() {
        let Ok(lead) = key.parse::<u32>() else {
            continue;
        };
        let Some(lo_lead) = leads.iter().copied().filter(|h| *h < lead).max() else {
            continue;
        };
        let Some(hi_lead) = leads.iter().copied().filter(|h| *h > lead).min() else {
            continue;
        };
        let (Some(lo), Some(hi)) = (
            ens_by_lead.get(&lo_lead).copied(),
            ens_by_lead.get(&hi_lead).copied(),
        ) else {
            continue;
        };
        let t = (lead - lo_lead) as f32 / (hi_lead - lo_lead) as f32;
        if frame.ens_rain_1mm.is_none() {
            frame.ens_rain_1mm = interpolate_ens_field(&lo.ens_rain_1mm, &hi.ens_rain_1mm, t);
        }
        if frame.ens_rain_15mm.is_none() {
            frame.ens_rain_15mm = interpolate_ens_field(&lo.ens_rain_15mm, &hi.ens_rain_15mm, t);
        }
        if frame.ens_rain_30mm.is_none() {
            frame.ens_rain_30mm = interpolate_ens_field(&lo.ens_rain_30mm, &hi.ens_rain_30mm, t);
        }
        if frame.ens_gust_70kmh.is_none() {
            frame.ens_gust_70kmh = interpolate_ens_field(&lo.ens_gust_70kmh, &hi.ens_gust_70kmh, t);
        }
        if frame.ens_gust_90kmh.is_none() {
            frame.ens_gust_90kmh = interpolate_ens_field(&lo.ens_gust_90kmh, &hi.ens_gust_90kmh, t);
        }
        if frame.ens_gust_110kmh.is_none() {
            frame.ens_gust_110kmh =
                interpolate_ens_field(&lo.ens_gust_110kmh, &hi.ens_gust_110kmh, t);
        }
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

    if needs_fetch && script_available("scripts/fetch_nwp_gefs.R") {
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
    let merged = if let Some(ref mut gfs) = *guard {
        merge_ensemble(gfs, &parsed)
    } else {
        *guard = Some(parsed);
        true
    };
    let base_cycle = guard.as_ref().map(|d| d.cycle_utc.clone());
    drop(guard);

    let mut s_guard = sources.write().await;
    if let Some(st) = s_guard.get_mut("nwp_gefs") {
        st.last_attempt_utc = Some(format_epoch_utc(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        ));
        st.last_bytes = bytes.len();
        if merged {
            st.status = "live".into();
            st.last_ok_utc = Some(cycle);
            st.last_error = None;
            if n_frames > 0 {
                st.snapshots_saved += 1;
            }
        } else {
            st.status = "degraded".into();
            st.last_error = Some(format!(
                "GEFS cycle {cycle} does not match the live base cycle {}; not merged",
                base_cycle.as_deref().unwrap_or("(none)")
            ));
        }
    }
}

// --- ECMWF Open Data: deterministic field blend ---------------------------
//
// `scripts/fetch_nwp_ecmwf_open.R --fetch` writes `ecmwf_open_latest.json`
// (highest lead only) plus immutable per-lead snapshots under
// `ecmwf_open/ecmwf_open_<cycle>_<NNNh>.json`. This module consumes those JSON
// artifacts to *blend deterministic fields* onto the live GFS/GEFS dataset:
//
//   * `10fg`  (m/s)  -> `gust_kmh`  (x 3.6)
//   * `msl`   (hPa)  -> `qnh_hpa`
//   * `mucape`(J/kg) -> `cape_jkg`
//   * `tp`    (mm accumulated from start) -> de-accumulated mm/h interval rate,
//     blended 50/50 with the GFS hourly `rain_mmh` when the previous 3-hour
//     lead of the same cycle is available (otherwise its lead mean).
//
// It is **not** an ECMWF product, not a forecast replacement and not a
// substitute for the GEFS ensemble: GEFS probabilities always win when they
// exist, and `ens_gust_70kmh` only receives a normalized single-model gust
// proxy when GEFS has not filled it. Open Data `tp` has no GRIB unit string;
// the R producer records the documented IFS m -> mm conversion before this
// consumer accepts it (docs/ECMWF_OPEN_DATA.md).
// The source is also not an alert authority: DMH-DINAC remains the official
// authority and the product stays in shadow mode.

/// Leads the blend is allowed to touch (the artifact's requested leads).
const ECMWF_BLEND_LEADS: [u32; 7] = [0, 3, 6, 9, 12, 15, 18];
/// Two 6 h cycles. Older artifacts are still blended (a stale deterministic
/// field is better than none) but the source is reported as `degraded`.
const ECMWF_MAX_AGE_SEC: u64 = 12 * 3_600;
/// Unit tokens after `normalize_unit` (lower case, spaces removed).
const ECMWF_GUST_UNITS: &[&str] = &["m/s", "ms-1", "ms**-1", "m*s**-1"];
const ECMWF_PRESSURE_UNITS: &[&str] = &["hpa", "mb", "mbar", "hectopascal"];
const ECMWF_CAPE_UNITS: &[&str] = &["j/kg", "jkg-1", "jkg**-1", "m**2s**-2", "m2s-2"];

/// One field inside an ECMWF Open Data artifact. `values` are row-major
/// north-to-south on the artifact grid and may carry `null` cells.
#[derive(Debug, Clone, Deserialize)]
struct EcmwfField {
    #[serde(default)]
    status: String,
    #[serde(default)]
    unit: Option<String>,
    /// The R producer writes `step` as a string (`"6"`), so both forms are
    /// accepted here.
    #[serde(default, deserialize_with = "opt_u32_from_any")]
    step: Option<u32>,
    /// The R producer writes `values: null` for a failed field; that must not
    /// invalidate the whole artifact and discard the other usable fields.
    #[serde(default, deserialize_with = "ecmwf_values_or_empty")]
    values: Vec<Option<f64>>,
}

fn ecmwf_values_or_empty<'de, D>(deserializer: D) -> Result<Vec<Option<f64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<Vec<Option<f64>>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Tolerate `6`, `"6"` and `null` for a lead/step number.
fn opt_u32_from_any<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Number(n) => n.as_u64().map(|v| v as u32),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

/// ECMWF Open Data artifact (`ecmwf_open_latest.json`) or one per-lead
/// snapshot. Only the keys this blend consumes are typed; the rest of the
/// contract (`terra`, `archive`, `lead_results`, ...) is ignored so the R
/// producer can grow without breaking the server.
#[derive(Debug, Clone, Deserialize)]
struct EcmwfArtifact {
    #[serde(default)]
    model: String,
    #[serde(default)]
    cycle_utc: Option<String>,
    /// Lead of the artifact. The latest artifact carries its highest lead and
    /// each snapshot carries exactly one; a per-field `step` is the fallback.
    #[serde(default, deserialize_with = "opt_u32_from_any")]
    step_hours: Option<u32>,
    #[serde(default)]
    bbox: Option<[f64; 4]>,
    #[serde(default)]
    nx: Option<usize>,
    #[serde(default)]
    ny: Option<usize>,
    /// `None` entries are `null` fields (e.g. `lead_missing`), which are simply
    /// not mapped.
    #[serde(default)]
    fields: BTreeMap<String, Option<EcmwfField>>,
}

impl EcmwfArtifact {
    fn lead_hours(&self) -> Option<u32> {
        self.step_hours
            .or_else(|| self.fields.values().flatten().find_map(|f| f.step))
    }
}

#[derive(Debug, Default)]
struct EcmwfBlendSummary {
    /// Cycle of the base dataset after the blend. It is always the GFS/GEFS
    /// cycle; ECMWF artifacts are aligned to that cycle by valid time.
    cycle_utc: Option<String>,
    /// Human-readable reasons for leads that produced nothing.
    skipped: Vec<String>,
    fields_applied: usize,
}

/// Lower-case the unit and drop spaces so `"m s**-1"`, `"m/s"` and `"m s-1"`
/// compare equal. Missing/empty units return `None` (never guessed).
fn normalize_unit(unit: Option<&str>) -> Option<String> {
    let unit = unit?.trim().to_ascii_lowercase().replace(' ', "");
    if unit.is_empty() {
        None
    } else {
        Some(unit)
    }
}

fn unit_allowed(unit: Option<&str>, allowed: &[&str]) -> bool {
    match normalize_unit(unit) {
        Some(u) => allowed.iter().any(|a| *a == u),
        None => false,
    }
}

fn same_bbox(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 1e-9)
}

fn ecmwf_grid_matches(grid: &GridSpec, bbox: [f64; 4], nx: usize, ny: usize) -> bool {
    grid.nx == nx && grid.ny == ny && same_bbox(grid.bbox, bbox)
}

/// Select a field only when it is `ok`, has the declared grid length and
/// carries a unit this blend can verify. Everything else is ignored instead
/// of guessed.
fn ecmwf_field<'a>(
    artifact: &'a EcmwfArtifact,
    key: &str,
    n_cells: usize,
    allowed_units: &[&str],
) -> Option<&'a EcmwfField> {
    let field = artifact.fields.get(key)?.as_ref()?;
    if !field.status.eq_ignore_ascii_case("ok") {
        return None;
    }
    if field.values.len() != n_cells {
        return None;
    }
    if !unit_allowed(field.unit.as_deref(), allowed_units) {
        return None;
    }
    Some(field)
}

/// Copy finite artifact cells (scaled) and keep the deterministic value that
/// is already in the frame for `null`/non-finite cells. Nothing is zero-filled.
fn ecmwf_map_f32(values: &[Option<f64>], scale: f64, fallback: Option<&Vec<f32>>) -> Vec<f32> {
    values
        .iter()
        .enumerate()
        .map(|(i, v)| match v {
            Some(x) if x.is_finite() => (x * scale) as f32,
            _ => fallback
                .and_then(|f| f.get(i))
                .copied()
                .filter(|x| x.is_finite())
                .unwrap_or(f32::NAN),
        })
        .collect()
}

/// CAPE is stored as `i32` in `HourlyFrame`; round and saturate explicitly.
fn ecmwf_map_cape(values: &[Option<f64>], fallback: Option<&Vec<i32>>) -> Vec<i32> {
    values
        .iter()
        .enumerate()
        .map(|(i, v)| match v {
            Some(x) if x.is_finite() => x.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32,
            _ => fallback.and_then(|f| f.get(i)).copied().unwrap_or(0),
        })
        .collect()
}

/// Normalized single-model gust proxy P(gust >= 70 km/h), the same shape the
/// deterministic GFS fallback uses: `clamp((gust_kmh - 20) / 70)`.
fn ecmwf_gust_proxy(gust_kmh: &[f32], frame: &HourlyFrame) -> Vec<f32> {
    gust_kmh
        .iter()
        .enumerate()
        .map(|(i, g)| {
            if g.is_finite() {
                ((*g - 20.0) / 70.0).clamp(0.0, 1.0)
            } else {
                frame
                    .wind_gust
                    .get(i)
                    .map(|v| *v as f32 / 100.0)
                    .unwrap_or(0.0)
            }
        })
        .collect()
}

/// Blend one lead of one artifact into a frame. Returns the number of fields
/// written (0 means the frame was untouched).
fn merge_ecmwf_frame(
    frame: &mut HourlyFrame,
    artifact: &EcmwfArtifact,
    n_cells: usize,
    rain_rate: Option<&[f32]>,
) -> usize {
    let mut applied = 0usize;

    if let Some(field) = ecmwf_field(artifact, "10fg", n_cells, ECMWF_GUST_UNITS) {
        // m/s -> km/h, the unit `gust_kmh` is defined in.
        let gust_kmh = ecmwf_map_f32(&field.values, 3.6, frame.gust_kmh.as_ref());
        frame.gust_kmh = Some(gust_kmh.clone());
        applied += 1;
        // GEFS owns the ensemble slot when it is present: a real 31-member
        // fraction is never overwritten by this single-model proxy.
        if frame.ens_gust_70kmh.is_none() {
            let proxy = ecmwf_gust_proxy(&gust_kmh, frame);
            frame.ens_gust_70kmh = Some(proxy);
        }
    }

    if let Some(field) = ecmwf_field(artifact, "msl", n_cells, ECMWF_PRESSURE_UNITS) {
        frame.qnh_hpa = Some(ecmwf_map_f32(&field.values, 1.0, frame.qnh_hpa.as_ref()));
        applied += 1;
    }

    if let Some(field) = ecmwf_field(artifact, "mucape", n_cells, ECMWF_CAPE_UNITS) {
        frame.cape_jkg = Some(ecmwf_map_cape(&field.values, frame.cape_jkg.as_ref()));
        applied += 1;
    }

    // De-accumulated `tp` interval rate (mm/h), computed by the caller from
    // this lead and the previous 3-hour lead of the same cycle. Blend it with
    // the existing GFS hourly rate as a 50/50 multi-model deterministic QPF.
    if let Some(rate) = rain_rate {
        if rate.len() == n_cells {
            let mut blended = Vec::with_capacity(n_cells);
            let mut any = false;
            for i in 0..n_cells {
                let r = rate[i];
                let g = frame
                    .rain_mmh
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .copied()
                    .unwrap_or(f32::NAN);
                let value = match (g.is_finite(), r.is_finite()) {
                    (true, true) => {
                        any = true;
                        0.5 * (g + r)
                    }
                    (true, false) => g,
                    (false, true) => {
                        any = true;
                        r
                    }
                    (false, false) => f32::NAN,
                };
                blended.push(value);
            }
            if any {
                frame.rain_mmh = Some(blended);
                applied += 1;
            }
        }
    }

    applied
}

/// Apply one artifact to every frame map whose grid matches the artifact grid.
/// With the real artifact (165 x 165, national bbox) only `py_frames` matches;
/// the macro `frames` grid (96 x 138) is left untouched.
fn apply_ecmwf_artifact(
    base: &mut LiveNwpDataset,
    artifact: &EcmwfArtifact,
    summary: &mut EcmwfBlendSummary,
    rain_rate: Option<&[f32]>,
) -> usize {
    let Some(lead) = artifact.lead_hours() else {
        summary.skipped.push("artifact without step".into());
        return 0;
    };
    if !ECMWF_BLEND_LEADS.contains(&lead) {
        summary
            .skipped
            .push(format!("{lead}h outside the 3-hourly 0..18 h blend"));
        return 0;
    }
    // Leads are relative to their own cycle, so align by valid time:
    // artifact.cycle + artifact_lead == base.cycle + target_lead.
    // Example: GFS 06Z base with IFS 00Z f006 valid at 06Z maps to base +0h.
    // The payload cycle_utc stays the GFS/GEFS cycle; ECMWF never rewrites it.
    let Some(cycle) = artifact.cycle_utc.as_deref() else {
        summary
            .skipped
            .push(format!("{lead}h artifact without cycle_utc"));
        return 0;
    };
    let Some(artifact_epoch) = parse_utc_to_epoch(cycle) else {
        summary
            .skipped
            .push(format!("{lead}h cycle {cycle} has invalid cycle_utc"));
        return 0;
    };
    let Some(base_epoch) = parse_utc_to_epoch(&base.cycle_utc) else {
        summary.skipped.push(format!(
            "base cycle {} is not a valid UTC timestamp",
            base.cycle_utc
        ));
        return 0;
    };
    let Some(valid_epoch) = artifact_epoch.checked_add(u64::from(lead) * 3_600) else {
        summary
            .skipped
            .push(format!("{lead}h cycle {cycle} valid time overflow"));
        return 0;
    };
    if valid_epoch < base_epoch {
        summary.skipped.push(format!(
            "{lead}h cycle {cycle} valid time precedes base {}",
            base.cycle_utc
        ));
        return 0;
    }
    let delta_secs = valid_epoch - base_epoch;
    if delta_secs % 3_600 != 0 {
        summary.skipped.push(format!(
            "{lead}h cycle {cycle} is not aligned to whole hours from base {}",
            base.cycle_utc
        ));
        return 0;
    }
    let Ok(target_lead) = u32::try_from(delta_secs / 3_600) else {
        summary
            .skipped
            .push(format!("{lead}h cycle {cycle} target lead exceeds u32"));
        return 0;
    };
    let key = target_lead.to_string();
    if !base.py_frames.contains_key(&key) && !base.frames.contains_key(&key) {
        summary.skipped.push(format!(
            "{lead}h cycle {cycle} valid at base +{target_lead}h has no matching frame"
        ));
        return 0;
    }
    let (Some(bbox), Some(nx), Some(ny)) = (artifact.bbox, artifact.nx, artifact.ny) else {
        summary
            .skipped
            .push(format!("{lead}h artifact without grid metadata"));
        return 0;
    };
    if nx == 0 || ny == 0 {
        summary.skipped.push(format!("{lead}h degenerate grid"));
        return 0;
    }
    let n_cells = nx * ny;
    let py_grid = base.py_grid.clone();
    let macro_grid = base.grid.clone();

    let mut fields = 0usize;
    if ecmwf_grid_matches(&py_grid, bbox, nx, ny) {
        if let Some(frame) = base.py_frames.get_mut(&key) {
            fields += merge_ecmwf_frame(frame, artifact, n_cells, rain_rate);
        }
    }
    if ecmwf_grid_matches(&macro_grid, bbox, nx, ny) {
        if let Some(frame) = base.frames.get_mut(&key) {
            fields += merge_ecmwf_frame(frame, artifact, n_cells, rain_rate);
        }
    }

    if fields == 0 {
        summary
            .skipped
            .push(format!("{lead}h: no matching frame or usable field"));
    }
    fields
}

/// Provenance label appended to `LiveNwpDataset.source`, e.g.
/// `ECMWF IFS 0.25 2026-12-11T18:00:00Z`.
fn ecmwf_blend_label(artifact: &EcmwfArtifact) -> String {
    let model = artifact.model.trim();
    let model = if model.is_empty() {
        "IFS 0.25 deg Open Data"
    } else {
        model
    };
    match artifact.cycle_utc.as_deref() {
        Some(cycle) => format!("{model} {cycle}"),
        None => model.to_string(),
    }
}

/// Append the ECMWF provenance exactly once: re-running the blend every cycle
/// must not grow `source` without bound, and the GEFS marker must survive.
fn merge_ecmwf_provenance(source: &str, label: &str) -> String {
    let base = source
        .split(" + ECMWF ")
        .next()
        .unwrap_or(source)
        .trim_end();
    if base.is_empty() {
        format!("ECMWF {label}")
    } else {
        format!("{base} + ECMWF {label}")
    }
}

/// Blend all loaded artifacts and append ECMWF provenance.
///
/// `cycle_utc` is never changed here: the payload timestamp must stay the
/// GFS/GEFS cycle that defines the valid time of every frame. Artifacts are
/// aligned by valid time (see `apply_ecmwf_artifact`), so the label names the
/// run that actually contributed fields.
fn ecmwf_tp_values(artifact: &EcmwfArtifact) -> Option<Vec<Option<f64>>> {
    let nx = artifact.nx?;
    let ny = artifact.ny?;
    let n_cells = nx.checked_mul(ny)?;
    let field = ecmwf_field(artifact, "tp", n_cells, &["mm"])?;
    Some(field.values.clone())
}

/// Convert accumulated `tp` (mm, from forecast start) into a 3-hour interval
/// mean rate when the previous 3-hour lead of the same cycle is available;
/// otherwise use the accumulated mean over the lead window. Never divides a
/// 6h total by 3.
fn ecmwf_tp_interval_rate(
    values: &[Option<f64>],
    lead: u32,
    prev_same_cycle: Option<&[Option<f64>]>,
) -> Option<Vec<f32>> {
    if lead == 0 {
        return None;
    }
    let interval_h = if prev_same_cycle.is_some() { 3.0 } else { lead as f32 };
    let mut any = false;
    let rate = values
        .iter()
        .enumerate()
        .map(|(i, cur)| match cur.filter(|v| v.is_finite()) {
            Some(cur_mm) => {
                let base = prev_same_cycle
                    .and_then(|pv| pv.get(i).copied().flatten())
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0);
                let delta = if prev_same_cycle.is_some() {
                    (cur_mm - base).max(0.0)
                } else {
                    cur_mm.max(0.0)
                };
                let r = (delta as f32) / interval_h;
                if r.is_finite() {
                    any = true;
                }
                r
            }
            None => f32::NAN,
        })
        .collect::<Vec<f32>>();
    if any {
        Some(rate)
    } else {
        None
    }
}

fn blend_ecmwf_artifacts(
    base: &mut LiveNwpDataset,
    artifacts: &BTreeMap<u32, EcmwfArtifact>,
) -> EcmwfBlendSummary {
    let mut summary = EcmwfBlendSummary::default();
    let mut best: Option<&EcmwfArtifact> = None;
    let mut prev_tp: Option<(String, u32, Vec<Option<f64>>)> = None;

    for (map_lead, artifact) in artifacts {
        let lead = artifact.lead_hours().unwrap_or(*map_lead);
        let cycle = artifact.cycle_utc.clone().unwrap_or_default();
        let tp_vals = ecmwf_tp_values(artifact);
        let rain_rate = tp_vals.as_ref().and_then(|vals| {
            let prev = prev_tp
                .as_ref()
                .filter(|(pc, pl, _)| !cycle.is_empty() && *pc == cycle && pl.saturating_add(3) == lead)
                .map(|(_, _, pv)| pv.as_slice());
            ecmwf_tp_interval_rate(vals, lead, prev)
        });
        let applied = apply_ecmwf_artifact(base, artifact, &mut summary, rain_rate.as_deref());
        // A missing/unusable tp field breaks the accumulation chain; never
        // difference across a gap or across cycles.
        prev_tp = tp_vals.map(|vals| (cycle, lead, vals));
        if applied == 0 {
            continue;
        }
        summary.fields_applied += applied;
        let cycle = artifact.cycle_utc.as_deref().unwrap_or("");
        let best_cycle = best.and_then(|b| b.cycle_utc.as_deref()).unwrap_or("");
        if best.is_none() || cycle >= best_cycle {
            best = Some(artifact);
        }
    }

    if let Some(artifact) = best {
        base.source = merge_ecmwf_provenance(&base.source, &ecmwf_blend_label(artifact));
        summary.cycle_utc = Some(base.cycle_utc.clone());
    }

    summary
}

fn is_ecmwf_snapshot_name(name: &str) -> bool {
    name.starts_with("ecmwf_open_") && name.ends_with(".json") && !name.contains("latest")
}

/// Keep one artifact per lead, preferring the newest cycle. Snapshot file names
/// embed the cycle, so callers read them in chronological order.
fn insert_ecmwf_artifact(map: &mut BTreeMap<u32, EcmwfArtifact>, artifact: EcmwfArtifact) {
    let Some(lead) = artifact.lead_hours() else {
        return;
    };
    let newer = match map.get(&lead) {
        Some(current) => {
            artifact.cycle_utc.as_deref().unwrap_or("")
                >= current.cycle_utc.as_deref().unwrap_or("")
        }
        None => true,
    };
    if newer {
        map.insert(lead, artifact);
    }
}

/// Blend the deterministic ECMWF IFS 0.25° Open Data artifact onto the live
/// GFS/GEFS dataset.
///
/// The server only *reads* the JSON artifacts written by
/// `scripts/fetch_nwp_ecmwf_open.R --fetch` (latest + immutable per-lead
/// snapshots): no GRIB download and no second copy of the R script. If GEFS
/// already filled `ens_gust_70kmh`, that ensemble fraction is preserved.
/// Failures are reported through the `ecmwf_ifs` source status and never panic
/// or clear the live dataset.
pub async fn refresh_nwp_ecmwf(
    store: &ArchiveStore,
    sources: &SharedSources,
    nwp_data: &SharedNwp,
) {
    let nwp_dir = store.root.join("nwp");
    let latest_path = nwp_dir.join("ecmwf_open_latest.json");
    let snapshot_dir = nwp_dir.join("ecmwf_open");
    let now_utc = format_epoch_utc(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );

    let mut artifacts: BTreeMap<u32, EcmwfArtifact> = BTreeMap::new();
    let mut bytes_read = 0usize;
    let mut newest_mtime: Option<SystemTime> = None;

    let mut snapshot_paths: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&snapshot_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_ecmwf_snapshot_name(&name) {
                snapshot_paths.push(entry.path());
            }
        }
    }
    // Names carry the cycle (`..._20261211T1800Z_003h.json`), so lexical order
    // is chronological.
    snapshot_paths.sort();

    for path in &snapshot_paths {
        let Ok(bytes) = tokio::fs::read(path).await else {
            continue;
        };
        let Ok(artifact) = serde_json::from_slice::<EcmwfArtifact>(&bytes) else {
            continue;
        };
        bytes_read += bytes.len();
        if let Ok(mod_t) = std::fs::metadata(path).and_then(|m| m.modified()) {
            newest_mtime = Some(newest_mtime.map_or(mod_t, |t| t.max(mod_t)));
        }
        insert_ecmwf_artifact(&mut artifacts, artifact);
    }

    if let Ok(bytes) = tokio::fs::read(&latest_path).await {
        if let Ok(artifact) = serde_json::from_slice::<EcmwfArtifact>(&bytes) {
            bytes_read += bytes.len();
            if let Ok(mod_t) = std::fs::metadata(&latest_path).and_then(|m| m.modified()) {
                newest_mtime = Some(newest_mtime.map_or(mod_t, |t| t.max(mod_t)));
            }
            insert_ecmwf_artifact(&mut artifacts, artifact);
        }
    }

    if artifacts.is_empty() {
        let mut guard = sources.write().await;
        if let Some(st) = guard.get_mut("ecmwf_ifs") {
            st.last_attempt_utc = Some(now_utc);
            st.last_error =
                Some("no ECMWF Open Data artifact (ecmwf_open_latest.json or snapshots)".into());
            st.status = "degraded".into();
        }
        return;
    }

    let summary = {
        let mut guard = nwp_data.write().await;
        let Some(base) = guard.as_mut() else {
            drop(guard);
            let mut s_guard = sources.write().await;
            if let Some(st) = s_guard.get_mut("ecmwf_ifs") {
                st.last_attempt_utc = Some(now_utc.clone());
                st.last_error = Some("no live NWP base dataset to blend ECMWF fields into".into());
                st.status = "degraded".into();
            }
            return;
        };
        blend_ecmwf_artifacts(base, &artifacts)
    };

    let age_sec = newest_mtime
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_secs());
    let stale = age_sec.map(|a| a > ECMWF_MAX_AGE_SEC).unwrap_or(true);

    let mut guard = sources.write().await;
    if let Some(st) = guard.get_mut("ecmwf_ifs") {
        st.last_attempt_utc = Some(now_utc);
        st.last_bytes = bytes_read;
        if summary.fields_applied > 0 {
            if let Some(cycle) = summary.cycle_utc.clone() {
                st.last_ok_utc = Some(cycle);
            }
            if stale {
                st.status = "degraded".into();
                st.last_error = Some(format!(
                    "ECMWF artifact is {} h old; blending the last available fields",
                    age_sec.unwrap_or(0) / 3_600
                ));
            } else {
                st.status = "live".into();
                st.last_error = None;
            }
        } else {
            st.status = "degraded".into();
            st.last_error = Some(if summary.skipped.is_empty() {
                "ECMWF artifact had no usable deterministic field".into()
            } else {
                format!("ECMWF fields not applied: {}", summary.skipped.join("; "))
            });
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
    let candidates = [
        "https://www.smn.gob.ar/radar",
        "https://www.smn.gob.ar/",
        "https://www.simepar.br/prognozweb/simepar/radar",
    ];
    let mut best_ok: Option<usize> = None;
    let mut last_err: Option<String> = None;
    for url in candidates {
        match fetch_url_bytes(url).await {
            Ok(b) if !b.is_empty() => {
                best_ok = Some(b.len());
                break;
            }
            Ok(_) => last_err = Some(format!("empty response from {url}")),
            Err(e) => last_err = Some(e),
        }
    }
    let mut s_guard = sources.write().await;
    if let Some(st) = s_guard.get_mut("sinarame_radar") {
        st.last_attempt_utc = Some(now_utc.clone());
        match best_ok {
            Some(bytes) => {
                st.status = "live".into();
                st.last_ok_utc = Some(now_utc);
                st.last_bytes = bytes;
                st.last_error = None;
            }
            None => {
                st.status = "degraded".into();
                st.last_error = last_err;
            }
        }
    }
}

pub async fn refresh_goes_live(store: &ArchiveStore) {
    let goes_dir = store.root.join("goes");
    let png_path = goes_dir.join("goes19_c13_sa_latest.png");
    let frames_count = std::fs::read_dir(goes_dir.join("frames"))
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|s| s.starts_with("c13_") && s.ends_with(".png"))
                .unwrap_or(false)
        })
        .count();
    let needs_fetch = frames_count < 6
        || match std::fs::metadata(&png_path).and_then(|m| m.modified()) {
            Ok(mod_t) => SystemTime::now()
                .duration_since(mod_t)
                .map(|d| d.as_secs() > 600)
                .unwrap_or(true),
            Err(_) => true,
        };
    if needs_fetch && script_available("scripts/fetch_goes_live.R") {
        let _ = Command::new("Rscript")
            .args(["scripts/fetch_goes_live.R", &goes_dir.to_string_lossy()])
            .output()
            .await;
    }
    archive_goes_frame(&goes_dir, &png_path);
}

fn archive_goes_frame(goes_dir: &std::path::Path, png_path: &std::path::Path) {
    let Ok(bytes) = std::fs::read(png_path) else {
        return;
    };
    if bytes.is_empty() {
        return;
    }
    let frames_dir = goes_dir.join("frames");
    if std::fs::create_dir_all(&frames_dir).is_err() {
        return;
    }
    let mut existing: Vec<std::path::PathBuf> = std::fs::read_dir(&frames_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.starts_with("c13_") && s.ends_with(".png"))
                .unwrap_or(false)
        })
        .collect();
    existing.sort();
    // Skip duplicate if identical to the most recent archived frame.
    if let Some(last) = existing.last() {
        if let Ok(last_bytes) = std::fs::read(last) {
            if last_bytes == bytes {
                return;
            }
        }
    }
    let ts = std::fs::metadata(png_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        });
    let target = frames_dir.join(format!("c13_{ts}.png"));
    if std::fs::write(&target, &bytes).is_ok() {
        existing.push(target);
        existing.sort();
        // Keep last 144 frames (~24h at 10-min GOES-19 ABI cadence).
        while existing.len() > 144 {
            let oldest = existing.remove(0);
            let _ = std::fs::remove_file(oldest);
        }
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
            // Refresh at the 10-min ABI cadence so the 20-min C13 freshness
            // gate in nowcast_inputs does not expire before the next product.
            .map(|d| d.as_secs() > 600)
            .unwrap_or(true),
        Err(_) => true,
    };
    if needs_fetch && script_available("scripts/fetch_goes_products.R") {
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
    if needs && script_available("scripts/nowcast_optical_flow.R") {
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

#[allow(clippy::too_many_arguments)]
pub fn spawn_ingest_scheduler(
    store: ArchiveStore,
    sources: SharedSources,
    live_stations: SharedLiveStations,
    history: SharedPressureHistory,
    rain_history: SharedRainHistory,
    nwp_data: SharedNwp,
    goes_numeric: SharedGoesNumeric,
    goes_motion: SharedGoesMotion,
) {
    tokio::spawn(async move {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        *rain_history.write().await = load_rain_history(&store, now_sec);
        *history.write().await = load_pressure_history(&store, now_sec);
        refresh_nwp_gfs(&store, &sources, &nwp_data).await;
        refresh_nwp_gefs(&store, &sources, &nwp_data).await;
        refresh_wrf_smn(&store, &sources, &nwp_data).await;
        refresh_nwp_ecmwf(&store, &sources, &nwp_data).await;
        refresh_goes_live(&store).await;
        refresh_goes_products(&store, &sources, &goes_numeric).await;
        refresh_optical_flow(&store, &goes_motion).await;
        run_ingest_cycle(&store, &sources, &live_stations, &history, &rain_history).await;
        check_border_radars(&sources).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        let mut ticks = 0u64;
        loop {
            interval.tick().await;
            ticks += 1;
            run_ingest_cycle(&store, &sources, &live_stations, &history, &rain_history).await;
            check_border_radars(&sources).await;
            refresh_goes_live(&store).await;
            refresh_goes_products(&store, &sources, &goes_numeric).await;
            refresh_optical_flow(&store, &goes_motion).await;
            if ticks.is_multiple_of(18) {
                refresh_nwp_gfs(&store, &sources, &nwp_data).await;
                refresh_nwp_gefs(&store, &sources, &nwp_data).await;
                refresh_wrf_smn(&store, &sources, &nwp_data).await;
                // The GFS refresh replaces the whole dataset, so the ECMWF
                // deterministic blend is re-applied right after it. That keeps
                // the blend inside the 6 h ECMWF cadence (it is refreshed
                // every 3 h, never staler than one cycle).
                refresh_nwp_ecmwf(&store, &sources, &nwp_data).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- ECMWF Open Data blend (synthetic 3 x 3 artifacts) ----------------

    const PY_BBOX: [f64; 4] = [-63.5, -28.5, -53.5, -19.0];

    /// `HourlyFrame` has no `Default` (the wire contract is explicit), so the
    /// tests spell the neutral frame out once.
    fn blank_frame(n: usize) -> HourlyFrame {
        HourlyFrame {
            rain: vec![0; n],
            rain_any: None,
            rain_torrential: None,
            storm: vec![0; n],
            wind_gust: vec![0; n],
            hail_proxy: vec![0; n],
            flash_flood: vec![0; n],
            rain_mmh: None,
            gust_kmh: None,
            sallj_kmh: None,
            sallj_flag: None,
            qnh_hpa: None,
            cape_jkg: None,
            cin_jkg: None,
            shear_0_6km_ms: None,
            freezing_level_m: None,
            lapse_700_500_c_km: None,
            pwat_mm: None,
            soil_moisture_0_10cm: None,
            ens_rain_1mm: None,
            ens_rain_15mm: None,
            ens_rain_30mm: None,
            wrf_rain_mmh: None,
            ens_gust_70kmh: None,
            ens_gust_90kmh: None,
            ens_gust_110kmh: None,
            u_mean_850_300: None,
            v_mean_850_300: None,
            u_mean_850_500: None,
            v_mean_850_500: None,
            corfidi_u: None,
            corfidi_v: None,
            corfidi_speed_kmh: None,
            corfidi_dir_to_deg: None,
            polygons: Vec::new(),
        }
    }

    fn seeded_frame(n: usize) -> HourlyFrame {
        let mut frame = blank_frame(n);
        frame.gust_kmh = Some(vec![1.0; n]);
        frame.qnh_hpa = Some(vec![1000.0; n]);
        frame.cape_jkg = Some(vec![100; n]);
        frame
    }

    #[test]
    fn test_rain_history_persists_and_prunes() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("ara_rain_test_{}_{}", std::process::id(), nanos));
        let store = ArchiveStore::new(root.join("archive"));
        let t = 1_797_000_000u64;
        let mut rain = RainHistory::default();
        rain.record("CEN01", t - 3_600, 7.5);
        persist_rain_history(&store, &rain);
        let loaded = load_rain_history(&store, t);
        assert_eq!(loaded.total_24h("CEN01", t), Some(7.5));
        // 80 h later the sample is inside the 120 h retention but outside the
        // 24 h sum window: it is kept and must not be counted as rain today.
        let kept = load_rain_history(&store, t + 80 * 3_600);
        assert_eq!(kept.samples_5d("CEN01", t + 80 * 3_600), 1);
        assert!(kept.total_24h("CEN01", t + 80 * 3_600).is_none());
        // 130 h later it is outside the retention and is pruned.
        let old = load_rain_history(&store, t + 130 * 3_600);
        assert_eq!(old.samples_5d("CEN01", t + 130 * 3_600), 0);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn test_wrf_artifact_freshness_gate() {
        let t = parse_utc_to_epoch("2026-12-12T03:00:00Z").unwrap();
        assert!(wrf_artifact_fresh(
            Some("2026-12-12T03:00:00Z"),
            t + 3 * 3_600
        ));
        assert!(!wrf_artifact_fresh(
            Some("2026-12-12T03:00:00Z"),
            t + 7 * 3_600
        ));
        assert!(!wrf_artifact_fresh(None, t));
        assert!(!wrf_artifact_fresh(Some("not-a-time"), t));
        assert!(!wrf_artifact_fresh(
            Some("2026-12-12T03:00:00Z"),
            t - 4 * 3_600
        ));
    }

    #[test]
    fn test_wrf_smn_merges_at_the_matching_lead() {
        let mut nwp = synthetic_nwp(2, 2);
        let artifact = WrfSmnArtifact {
            product: "wrf_smn_precip".into(),
            cycle_utc: Some("2026-12-11T18:00:00Z".into()),
            valid_utc: Some("2026-12-11T21:00:00Z".into()),
            lead_hours: 3,
            bbox: Some(PY_BBOX),
            nx: Some(3),
            ny: Some(3),
            rain_mmh: vec![
                Some(1.0),
                None,
                Some(12.0),
                Some(0.0),
                Some(5.0),
                Some(7.0),
                Some(2.0),
                Some(3.0),
                Some(4.0),
            ],
        };
        assert!(apply_wrf_smn(&mut nwp, &artifact));
        let values = nwp.py_frames["3"].wrf_rain_mmh.as_ref().unwrap();
        assert_eq!(values.len(), 9);
        assert_eq!(values[1], 0.0); // null -> no bonus
        assert_eq!(values[2], 12.0);

        let wrong_lead = WrfSmnArtifact {
            lead_hours: 6,
            ..artifact.clone()
        };
        assert!(!apply_wrf_smn(&mut nwp, &wrong_lead));
        let wrong_cycle = WrfSmnArtifact {
            cycle_utc: Some("2026-12-12T00:00:00Z".into()),
            ..artifact.clone()
        };
        assert!(!apply_wrf_smn(&mut nwp, &wrong_cycle));
        let wrong_product = WrfSmnArtifact {
            product: "other".into(),
            ..artifact
        };
        assert!(!apply_wrf_smn(&mut nwp, &wrong_product));
    }

    #[test]
    fn test_live_nwp_accepts_null_soil_moisture_cells() {
        // GFS writes null over masked/water cells; the old `Vec<f32>` field
        // would reject the whole dataset. Null must survive as "no data".
        let json = r#"{
          "source": "test",
          "cycle_utc": "2026-12-12T00:00:00Z",
          "grid": {"bbox": [-82.0, -56.0, -34.0, 13.0], "nx": 2, "ny": 1},
          "py_grid": {"bbox": [-63.5, -28.5, -53.5, -19.0], "nx": 2, "ny": 1},
          "frames": {"0": {
            "rain": [0, 0], "storm": [0, 0], "wind_gust": [0, 0],
            "hail_proxy": [0, 0], "flash_flood": [0, 0],
            "soil_moisture_0_10cm": [0.3, null]
          }},
          "py_frames": {"0": {
            "rain": [0, 0], "storm": [0, 0], "wind_gust": [0, 0],
            "hail_proxy": [0, 0], "flash_flood": [0, 0],
            "soil_moisture_0_10cm": [0.3, null]
          }}
        }"#;
        let parsed: LiveNwpDataset = serde_json::from_str(json).unwrap();
        let sm = parsed.frames["0"].soil_moisture_0_10cm.as_ref().unwrap();
        assert_eq!(sm.len(), 2);
        assert_eq!(sm[0], Some(0.3));
        assert_eq!(sm[1], None);
    }

    fn synthetic_nwp(macro_nx: usize, macro_ny: usize) -> LiveNwpDataset {
        let py_grid = GridSpec {
            bbox: PY_BBOX,
            nx: 3,
            ny: 3,
        };
        let macro_grid = GridSpec {
            bbox: [-82.0, -56.0, -34.0, 13.0],
            nx: macro_nx,
            ny: macro_ny,
        };
        let mut frames = BTreeMap::new();
        let mut py_frames = BTreeMap::new();
        frames.insert("3".to_string(), seeded_frame(macro_nx * macro_ny));
        py_frames.insert("3".to_string(), seeded_frame(9));
        LiveNwpDataset {
            source: "NOAA GFS 0.25 deg (NOMADS public domain) cycle 2026-12-11T18:00:00Z".into(),
            cycle_utc: "2026-12-11T18:00:00Z".into(),
            grid: macro_grid,
            py_grid,
            frames,
            py_frames,
        }
    }

    fn nine(v: f64) -> Vec<Option<f64>> {
        vec![Some(v); 9]
    }

    fn ok_field(unit: &str, values: Vec<Option<f64>>) -> Option<EcmwfField> {
        Some(EcmwfField {
            status: "ok".into(),
            unit: Some(unit.into()),
            step: Some(3),
            values,
        })
    }

    fn synthetic_artifact(cycle: &str) -> EcmwfArtifact {
        let mut fields = BTreeMap::new();
        fields.insert("10fg".to_string(), ok_field("m/s", nine(10.0)));
        fields.insert("msl".to_string(), ok_field("hPa", nine(1005.0)));
        fields.insert("mucape".to_string(), ok_field("J/kg", nine(1200.5)));
        // Accumulated total precipitation: present, `ok`, and still ignored.
        fields.insert(
            "tp".to_string(),
            Some(EcmwfField {
                status: "ok".into(),
                unit: None,
                step: Some(3),
                values: nine(3.0),
            }),
        );
        EcmwfArtifact {
            model: "IFS 0.25".into(),
            cycle_utc: Some(cycle.into()),
            step_hours: Some(3),
            bbox: Some(PY_BBOX),
            nx: Some(3),
            ny: Some(3),
            fields,
        }
    }

    fn blend_one(nwp: &mut LiveNwpDataset, artifact: EcmwfArtifact) -> EcmwfBlendSummary {
        let mut artifacts = BTreeMap::new();
        artifacts.insert(artifact.step_hours.unwrap_or(3), artifact);
        blend_ecmwf_artifacts(nwp, &artifacts)
    }

    #[test]
    fn test_gefs_merge_requires_matching_cycle() {
        let mut base = synthetic_nwp(6, 9);
        let mut ens = synthetic_nwp(6, 9);
        ens.cycle_utc = "2026-12-12T00:00:00Z".into();
        {
            let f = ens.py_frames.get_mut("3").unwrap();
            f.ens_rain_1mm = Some(vec![0.5; 9]);
            f.ens_rain_15mm = Some(vec![0.3; 9]);
            f.ens_rain_30mm = Some(vec![0.2; 9]);
            f.ens_gust_70kmh = Some(vec![0.4; 9]);
            f.ens_gust_90kmh = Some(vec![0.2; 9]);
            f.ens_gust_110kmh = Some(vec![0.1; 9]);
        }

        assert!(
            !merge_ensemble(&mut base, &ens),
            "a 00Z ensemble must not be merged into an 18Z base"
        );
        assert!(base.py_frames["3"].ens_rain_1mm.is_none());
        assert!(base.py_frames["3"].ens_gust_70kmh.is_none());
        assert!(
            !base.source.contains("+ GEFS"),
            "no provenance when skipped"
        );
        assert_eq!(base.cycle_utc, "2026-12-11T18:00:00Z");

        ens.cycle_utc = base.cycle_utc.clone();
        assert!(merge_ensemble(&mut base, &ens));
        assert_eq!(base.py_frames["3"].ens_rain_1mm.as_ref().unwrap()[0], 0.5);
        assert_eq!(base.py_frames["3"].ens_gust_70kmh.as_ref().unwrap()[0], 0.4);
        assert_eq!(base.py_frames["3"].ens_gust_90kmh.as_ref().unwrap()[0], 0.2);
        assert_eq!(
            base.py_frames["3"].ens_gust_110kmh.as_ref().unwrap()[0],
            0.1
        );
        assert!(base.source.contains("+ GEFS 2026-12-11T18:00:00Z"));
    }

    #[test]
    fn test_gefs_merge_interpolates_hourly_leads() {
        let mut base = synthetic_nwp(3, 3);
        base.frames.clear();
        base.py_frames.clear();
        for lead in [0u32, 1, 2, 3, 4, 5, 6, 12] {
            base.frames.insert(lead.to_string(), seeded_frame(9));
            base.py_frames.insert(lead.to_string(), seeded_frame(9));
        }

        let mut ens = synthetic_nwp(3, 3);
        ens.frames.clear();
        ens.py_frames.clear();
        for (lead, value) in [(0u32, 0.0f32), (3, 0.3), (6, 0.6)] {
            let mut frame = seeded_frame(9);
            frame.ens_rain_1mm = Some(vec![value; 9]);
            frame.ens_rain_15mm = Some(vec![value / 2.0; 9]);
            frame.ens_gust_70kmh = Some(vec![value; 9]);
            ens.frames.insert(lead.to_string(), frame.clone());
            ens.py_frames.insert(lead.to_string(), frame);
        }

        assert!(merge_ensemble(&mut base, &ens));
        for lead in [0u32, 1, 2, 3, 4, 5, 6] {
            let want = lead as f32 * 0.1;
            let frame = &base.py_frames[&lead.to_string()];
            let got = frame.ens_rain_1mm.as_ref().unwrap()[0];
            assert!(
                (got - want).abs() < 1e-5,
                "lead {lead}: expected {want}, got {got}"
            );
            let gust = frame.ens_gust_70kmh.as_ref().unwrap()[0];
            assert!((gust - want).abs() < 1e-5);
        }
        assert!(
            base.py_frames["12"].ens_rain_1mm.is_none(),
            "no extrapolation beyond the bracketing GEFS steps"
        );
    }

    #[test]
    fn test_ecmwf_blend_maps_deterministic_fields_and_provenance() {
        let mut nwp = synthetic_nwp(6, 9);
        let summary = blend_one(&mut nwp, synthetic_artifact("2026-12-11T18:00:00Z"));

        assert_eq!(
            summary.fields_applied, 3,
            "10fg, msl and mucape are mapped; tp must never be used"
        );

        let frame = &nwp.py_frames["3"];
        let gust = frame.gust_kmh.as_ref().unwrap();
        assert_eq!(gust.len(), 9);
        assert!(
            gust.iter().all(|g| (g - 36.0).abs() < 1e-4),
            "10fg in m/s is converted to km/h (10 m/s -> 36 km/h)"
        );
        assert!(frame
            .qnh_hpa
            .as_ref()
            .unwrap()
            .iter()
            .all(|q| (*q - 1005.0).abs() < 1e-4));
        assert!(frame.cape_jkg.as_ref().unwrap().iter().all(|c| *c == 1201));
        assert!(
            frame.rain_mmh.is_none(),
            "tp is accumulated precipitation, never an hourly rate"
        );

        let proxy = frame.ens_gust_70kmh.as_ref().unwrap();
        assert!(
            proxy
                .iter()
                .all(|p| (*p - (36.0 - 20.0) / 70.0).abs() < 1e-6),
            "no GEFS -> normalized single-model gust proxy"
        );

        // The macro grid is 96 x 138 in production; here 6 x 9. The artifact
        // is 3 x 3, so the macro frame must stay untouched.
        let macro_frame = &nwp.frames["3"];
        assert_eq!(macro_frame.gust_kmh.as_ref().unwrap()[0], 1.0);
        assert_eq!(macro_frame.qnh_hpa.as_ref().unwrap()[0], 1000.0);
        assert!(macro_frame.ens_gust_70kmh.is_none());

        assert!(nwp.source.contains("+ ECMWF IFS 0.25 2026-12-11T18:00:00Z"));
        assert!(nwp.source.contains("NOAA GFS"), "GFS provenance is kept");
        assert_eq!(
            nwp.cycle_utc, "2026-12-11T18:00:00Z",
            "the blend must never move the payload cycle"
        );
    }

    #[test]
    fn test_ecmwf_blend_never_overwrites_gefs_gust_fraction() {
        let mut nwp = synthetic_nwp(6, 9);
        nwp.py_frames.get_mut("3").unwrap().ens_gust_70kmh = Some(vec![0.42; 9]);

        let summary = blend_one(&mut nwp, synthetic_artifact("2026-12-11T18:00:00Z"));

        assert_eq!(summary.fields_applied, 3);
        assert_eq!(
            nwp.py_frames["3"].ens_gust_70kmh.as_ref().unwrap(),
            &vec![0.42f32; 9],
            "a real GEFS ensemble fraction always wins over the ECMWF proxy"
        );
    }

    #[test]
    fn test_ecmwf_blend_ignores_invalid_length_and_non_ok_status() {
        let mut nwp = synthetic_nwp(6, 9);
        let mut artifact = synthetic_artifact("2026-12-11T18:00:00Z");
        // Truncated field: 5 values cannot fill a 3 x 3 grid.
        artifact
            .fields
            .insert("10fg".to_string(), ok_field("m/s", vec![Some(99.0); 5]));
        // Producer reported a failure: values exist but must not be trusted.
        artifact.fields.insert(
            "msl".to_string(),
            Some(EcmwfField {
                status: "download_failed".into(),
                unit: Some("hPa".into()),
                step: Some(3),
                values: nine(900.0),
            }),
        );

        let summary = blend_one(&mut nwp, artifact);

        assert_eq!(summary.fields_applied, 1, "only mucape survives");
        let frame = &nwp.py_frames["3"];
        assert_eq!(frame.gust_kmh.as_ref().unwrap()[0], 1.0);
        assert_eq!(frame.qnh_hpa.as_ref().unwrap()[0], 1000.0);
        assert_eq!(frame.cape_jkg.as_ref().unwrap()[0], 1201);
        assert!(
            frame.ens_gust_70kmh.is_none(),
            "an ignored gust field must not create a proxy"
        );
    }

    #[test]
    fn test_ecmwf_blend_deaccumulates_tp_and_drops_unblended_leads() {
        let mut nwp = synthetic_nwp(6, 9);

        // A single tp lead has no previous 3-hour lead, so use the accumulated
        // mean over the lead window: 12 mm / 3 h = 4 mm/h.
        let mut only_tp = synthetic_artifact("2026-12-11T18:00:00Z");
        only_tp.fields.clear();
        only_tp
            .fields
            .insert("tp".to_string(), ok_field("mm", nine(12.0)));
        let summary = blend_one(&mut nwp, only_tp);

        assert_eq!(summary.fields_applied, 1);
        assert_eq!(nwp.py_frames["3"].rain_mmh.as_ref().unwrap()[0], 4.0);
        assert!(nwp.py_frames["3"].ens_gust_70kmh.is_none());
        assert!(nwp.source.contains("+ ECMWF"));

        // Lead 24 h is outside the 3-hourly 0..18 h blend even if valid.
        let mut lead24 = synthetic_artifact("2026-12-11T18:00:00Z");
        lead24.step_hours = Some(24);
        let summary = blend_one(&mut nwp, lead24);

        assert_eq!(summary.fields_applied, 0);
        assert!(summary.skipped.iter().any(|s| s.contains("outside")));
    }

    #[test]
    fn test_ecmwf_tp_interval_uses_previous_same_cycle_lead() {
        let mut nwp = synthetic_nwp(6, 9);
        for lead in ["6", "9"] {
            let mut frame = seeded_frame(9);
            frame.rain_mmh = Some(vec![0.0; 9]);
            nwp.py_frames.insert(lead.to_string(), frame);
        }
        let mut artifacts = BTreeMap::new();
        let mut lead6 = synthetic_artifact("2026-12-11T18:00:00Z");
        lead6.step_hours = Some(6);
        lead6.fields.clear();
        lead6
            .fields
            .insert("tp".to_string(), ok_field("mm", nine(6.0)));
        let mut lead9 = synthetic_artifact("2026-12-11T18:00:00Z");
        lead9.step_hours = Some(9);
        lead9.fields.clear();
        lead9
            .fields
            .insert("tp".to_string(), ok_field("mm", nine(12.0)));
        artifacts.insert(6, lead6);
        artifacts.insert(9, lead9);

        let summary = blend_ecmwf_artifacts(&mut nwp, &artifacts);
        assert_eq!(summary.fields_applied, 2);
        // Lead 6 has no previous tp on this cycle -> 6 mm / 6 h = 1 mm/h,
        // averaged with the 0 mm/h GFS frame -> 0.5 mm/h.
        assert_eq!(nwp.py_frames["6"].rain_mmh.as_ref().unwrap()[0], 0.5);
        // Lead 9 differences against lead 6: (12 - 6) / 3 = 2 mm/h -> mean 1.
        assert_eq!(nwp.py_frames["9"].rain_mmh.as_ref().unwrap()[0], 1.0);
    }

    #[test]
    fn test_ecmwf_blend_requires_verified_units() {
        let mut nwp = synthetic_nwp(6, 9);
        let mut artifact = synthetic_artifact("2026-12-11T18:00:00Z");
        // "km/h" would need a division before km/h is stored: the blend does
        // not guess, it ignores the field.
        artifact
            .fields
            .insert("10fg".to_string(), ok_field("km/h", nine(36.0)));

        let summary = blend_one(&mut nwp, artifact);

        assert_eq!(summary.fields_applied, 2);
        assert_eq!(nwp.py_frames["3"].gust_kmh.as_ref().unwrap()[0], 1.0);
    }

    #[test]
    fn test_ecmwf_blend_skips_newer_artifact_whose_valid_lead_is_missing() {
        let mut nwp = synthetic_nwp(6, 9);
        // The newer IFS 00Z f003 is valid at 03Z, which maps to GFS base +9h.
        // The synthetic base only carries +3h, so the artifact is skipped and
        // must not shift fields or rewrite the payload cycle.
        let summary = blend_one(&mut nwp, synthetic_artifact("2026-12-12T00:00:00Z"));

        assert_eq!(summary.fields_applied, 0);
        assert!(
            summary
                .skipped
                .iter()
                .any(|s| s.contains("no matching frame")),
            "the reason must name the missing base frame"
        );
        assert_eq!(nwp.py_frames["3"].gust_kmh.as_ref().unwrap()[0], 1.0);
        assert!((nwp.py_frames["3"].qnh_hpa.as_ref().unwrap()[0] - 1000.0).abs() < 1e-4);
        assert!(
            !nwp.source.contains("+ ECMWF"),
            "a skipped blend must not add provenance"
        );
        assert_eq!(
            nwp.cycle_utc, "2026-12-11T18:00:00Z",
            "the GFS/GEFS cycle is the only time origin of the payload"
        );
    }

    #[test]
    fn test_ecmwf_blend_aligns_cycles_by_valid_time() {
        let mut nwp = synthetic_nwp(6, 9);
        // Extend the base horizon so the valid time of IFS 00Z f006 (06Z)
        // maps to GFS 18Z base +12h.
        nwp.py_frames.insert("12".to_string(), seeded_frame(9));
        nwp.frames.insert("12".to_string(), seeded_frame(6 * 9));

        let mut artifact = synthetic_artifact("2026-12-12T00:00:00Z");
        artifact.step_hours = Some(6);
        let summary = blend_one(&mut nwp, artifact);

        assert_eq!(
            summary.fields_applied, 3,
            "valid-time aligned artifact must apply 10fg, msl and mucape"
        );
        let target = &nwp.py_frames["12"];
        assert!((target.gust_kmh.as_ref().unwrap()[0] - 36.0).abs() < 1e-4);
        assert!((target.qnh_hpa.as_ref().unwrap()[0] - 1005.0).abs() < 1e-4);
        assert_eq!(target.cape_jkg.as_ref().unwrap()[0], 1201);
        // Unrelated lead remains untouched.
        assert_eq!(nwp.py_frames["3"].gust_kmh.as_ref().unwrap()[0], 1.0);
        assert_eq!(
            nwp.cycle_utc, "2026-12-11T18:00:00Z",
            "the payload cycle must stay the GFS/GEFS cycle"
        );
        assert!(
            nwp.source.contains("+ ECMWF IFS 0.25 2026-12-12T00:00:00Z"),
            "provenance names the artifact cycle that contributed"
        );
    }

    #[test]
    fn test_ecmwf_blend_skips_artifact_valid_before_base_cycle() {
        let mut nwp = synthetic_nwp(6, 9);
        // IFS 12Z f003 is valid at 15Z, before the GFS 18Z base.
        let summary = blend_one(&mut nwp, synthetic_artifact("2026-12-11T12:00:00Z"));

        assert_eq!(summary.fields_applied, 0);
        assert!(
            summary.skipped.iter().any(|s| s.contains("precedes base")),
            "the reason must say the valid time precedes the base cycle"
        );
        assert_eq!(nwp.py_frames["3"].gust_kmh.as_ref().unwrap()[0], 1.0);
        assert!(!nwp.source.contains("+ ECMWF"));
        assert_eq!(nwp.cycle_utc, "2026-12-11T18:00:00Z");
    }

    #[test]
    fn test_ecmwf_artifact_parses_the_r_writer_contract() {
        // The R producer writes `step` as a string and `null` fields for a
        // missing lead/field; both must parse without panicking.
        let json = r#"{
            "model": "IFS 0.25",
            "cycle_utc": "2026-12-11T18:00:00Z",
            "step_hours": "3",
            "bbox": [-63.5, -28.5, -53.5, -19.0],
            "nx": 3, "ny": 3,
            "status": "fetch_ok",
            "fields": {
                "10fg": {"status": "ok", "unit": "m/s", "step": "3",
                         "values": [10, 10, 10, 10, 10, 10, 10, 10, null]},
                "2t": {"status": "download_failed", "unit": null, "step": "3",
                       "values": null},
                "msl": null
            }
        }"#;
        let artifact: EcmwfArtifact = serde_json::from_str(json).unwrap();
        assert_eq!(artifact.lead_hours(), Some(3));
        assert!(artifact.fields["msl"].is_none(), "null field is skipped");

        let mut nwp = synthetic_nwp(6, 9);
        let summary = blend_one(&mut nwp, artifact);
        assert_eq!(summary.fields_applied, 1, "only the 10fg field is usable");
        let gust = nwp.py_frames["3"].gust_kmh.as_ref().unwrap();
        assert!((gust[0] - 36.0).abs() < 1e-4);
        assert_eq!(
            gust[8], 1.0,
            "a null cell keeps the deterministic fallback, never zero-filled"
        );
    }

    #[test]
    fn test_ecmwf_provenance_suffix_is_idempotent() {
        let once = merge_ecmwf_provenance(
            "NOAA GFS 0.25 deg cycle 2026-12-11T18:00:00Z + GEFS 2026-12-11T18:00:00Z",
            "IFS 0.25 2026-12-12T00:00:00Z",
        );
        let twice = merge_ecmwf_provenance(&once, "IFS 0.25 2026-12-12T00:00:00Z");
        assert_eq!(once, twice);
        assert!(twice.contains("GEFS"), "the GEFS marker must survive");
        assert_eq!(twice.matches(" + ECMWF ").count(), 1);
    }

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
