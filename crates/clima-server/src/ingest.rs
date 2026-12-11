//! Live meteorological ingestion scheduler (Phase 1) for Ára Alert.
//! Fetches DMH EMAs, METAR/SPECI (SGAS, SGES, SARP, SARC, SARE), and OMBG UNA,
//! archives raw snapshots via `ArchiveStore`, and tracks per-source freshness.

use crate::archive::{compact_utc_stamp, format_epoch_utc, ArchiveStore};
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
                status: if id == "goes19" || id == "nwp_gefs" {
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

pub async fn run_ingest_cycle(store: &ArchiveStore, sources: &SharedSources) {
    let targets = [
        (
            "dmh_emas",
            "https://www.meteorologia.gov.py/emas/data.json",
            "dmh_emas",
            "json",
        ),
        (
            "metar",
            "https://aviationweather.gov/api/data/metar?ids=SGAS,SGES,SARP,SARC,SARE&format=raw&hours=2",
            "metar",
            "txt",
        ),
        (
            "ombg_una",
            "https://ombg.pol.una.py/api/observations/latest",
            "ombg",
            "json",
        ),
    ];

    for (id, url, prefix, ext) in targets {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let now_utc = format_epoch_utc(now_sec);
        let stamp = compact_utc_stamp(now_sec);

        match fetch_url_bytes(url).await {
            Ok(bytes) if !bytes.is_empty() => {
                let fname = format!("{prefix}_{stamp}.{ext}");
                let saved = store.write_snapshot("surface", &fname, id, &bytes, "ok");
                let mut guard = sources.write().await;
                if let Some(st) = guard.get_mut(id) {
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
            Ok(_) => {
                let mut guard = sources.write().await;
                if let Some(st) = guard.get_mut(id) {
                    st.last_attempt_utc = Some(now_utc);
                    st.last_error = Some("empty response".into());
                    st.status = "degraded".into();
                }
            }
            Err(err) => {
                let mut guard = sources.write().await;
                if let Some(st) = guard.get_mut(id) {
                    st.last_attempt_utc = Some(now_utc);
                    st.last_error = Some(err);
                    st.status = "degraded".into();
                }
            }
        }
    }
}

pub fn spawn_ingest_scheduler(store: ArchiveStore, sources: SharedSources) {
    tokio::spawn(async move {
        // Initial non-blocking cycle on startup
        run_ingest_cycle(&store, &sources).await;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            interval.tick().await;
            run_ingest_cycle(&store, &sources).await;
        }
    });
}
