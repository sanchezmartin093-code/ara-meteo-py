//! Live meteorological ingestion scheduler (Phase 1) for Ára Alert.
//! Fetches DMH EMAs, METAR/SPECI, OMBG UNA, and probes NOAA GOES-19 S3 availability,
//! archives raw snapshots via `ArchiveStore`, and updates live surface stations.

use crate::archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
use crate::surface::{
    build_live_snapshot, parse_dmh_emas, parse_metar_raw, LiveStation, LiveStationsSnapshot,
    PressureHistory,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::sync::RwLock;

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
        ("nwp_gefs", "NOAA GEFS / DWD ICON", 360),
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

pub fn spawn_ingest_scheduler(
    store: ArchiveStore,
    sources: SharedSources,
    live_stations: SharedLiveStations,
    history: SharedPressureHistory,
) {
    tokio::spawn(async move {
        run_ingest_cycle(&store, &sources, &live_stations, &history).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            interval.tick().await;
            run_ingest_cycle(&store, &sources, &live_stations, &history).await;
        }
    });
}
