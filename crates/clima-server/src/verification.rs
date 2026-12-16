//! Shadow-verification summary.
//!
//! The contingency counters come from the temporally joined
//! `live_station_verification.json` artifact (forecast `valid_utc` matched to
//! the nearest ASOS/METAR observation), not from comparing active alerts with
//! simultaneous current observations. This is still a descriptive counter, not
//! the pre-registered seasonal verification report.

use axum::Json;
use serde::Serialize;
use std::path::PathBuf;

use crate::AppState;

#[derive(Serialize)]
pub(crate) struct ShadowMetrics {
    hits: usize,
    misses: usize,
    false_alarms: usize,
    /// Total department-level comparisons in this live counter.
    sample_size: usize,
    /// True when sample_size < 30; metrics are withheld as descriptive-only.
    descriptive_only: bool,
    pod: Option<f64>,
    far: Option<f64>,
    csi: Option<f64>,
    note: &'static str,
}

#[derive(Serialize)]
pub(crate) struct VerificationSummary {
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
    negative_controls_count: usize,
    shadow_metrics: ShadowMetrics,
}

async fn load_live_station_verification() -> Option<serde_json::Value> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("ARA_LIVE_STATION_VERIFICATION") {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(dir) = std::env::var("ARA_ARTIFACTS_DIR") {
        candidates.push(PathBuf::from(dir).join("live_station_verification.json"));
    }
    if let Ok(dir) = std::env::var("ARA_WEB_DIR") {
        candidates.push(
            PathBuf::from(dir)
                .join("data")
                .join("live_station_verification.json"),
        );
    }
    candidates.push(PathBuf::from("artifacts/live_station_verification.json"));
    candidates.push(PathBuf::from(
        "web/public/data/live_station_verification.json",
    ));
    candidates.push(PathBuf::from("datos/outputs/live_station_verification.json"));
    for path in candidates {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                return Some(value);
            }
        }
    }
    None
}

fn json_count(value: &serde_json::Value, key: &str) -> usize {
    value.get(key).and_then(|v| v.as_u64()).unwrap_or(0) as usize
}

pub(crate) async fn get_verification(
    state: axum::extract::State<AppState>,
) -> Json<VerificationSummary> {
    let (
        live_stations_count,
        live_storm_reports,
        wake_low_triggered,
        wake_low_status,
        pressure_network_active,
        pressure_network_expected,
    ) = {
        let live = state.live_stations.read().await;
        (
            live.n_stations,
            live.n_storm_wx,
            live.wake_low_triggered,
            live.wake_low_status.clone(),
            live.pressure_network_active,
            live.pressure_network_expected,
        )
    };
    let archive_recent = state.store.list_recent(200).len();
    let (citizen_reports_count, negative_controls_count) = {
        let reports = state.reports.read().await;
        let neg = reports.iter().filter(|r| r.hazard == "sin_raudal").count();
        (reports.len(), neg)
    };

    let artifact = load_live_station_verification().await;
    let contingency = artifact
        .as_ref()
        .and_then(|value| value.get("temporal_contingency"));

    let (hits, misses, false_alarms, correct_negatives) = match contingency {
        Some(value) => (
            json_count(value, "hits"),
            json_count(value, "misses"),
            json_count(value, "false_alarms"),
            json_count(value, "correct_negatives"),
        ),
        None => (0, 0, 0, 0),
    };
    let sample_size = contingency
        .map(|value| json_count(value, "sample_size"))
        .filter(|value| *value > 0)
        .unwrap_or(hits + misses + false_alarms + correct_negatives);
    let descriptive_only = contingency.is_none() || sample_size < 30;

    // Below 30 matched station-lead events the protocol says descriptive only.
    // Above that threshold this remains a provisional descriptive counter on
    // the uncalibrated hazard index, not the seasonal verification report.
    let (pod, far, csi) = if descriptive_only {
        (None, None, None)
    } else {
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
        let denominator = hits + misses + false_alarms;
        let csi = if denominator > 0 {
            Some((hits as f64) / (denominator as f64))
        } else {
            None
        };
        (pod, far, csi)
    };

    let note = if contingency.is_none() {
        "No temporally joined live_station_verification artifact yet; the old simultaneous-state counter is disabled. Not a verification report."
    } else if sample_size < 30 {
        "Temporal station-lead join from live_station_verification.json; sample_size < 30, so skill metrics are withheld. Not a verification report."
    } else {
        "Temporal station-lead join from live_station_verification.json; provisional descriptive counter on the uncalibrated wind index, not the pre-registered seasonal verification report."
    };

    Json(VerificationSummary {
        protocol: "VERIFICATION_PROTOCOL.md (protocol written; SAP freeze and pre-registration pending)",
        shadow_mode: crate::runtime::shadow_mode(),
        targets: serde_json::json!({
            "pod_min": 0.60,
            "far_max": 0.30,
            "lead_time_min": {
                "organised_mcs": 60,
                "wake_low": 45,
                "isolated_cell": 30
            }
        }),
        live_stations_count,
        live_storm_reports,
        wake_low_triggered,
        wake_low_status,
        pressure_network_active,
        pressure_network_expected,
        archive_entries_recent: archive_recent,
        citizen_reports_count,
        negative_controls_count,
        shadow_metrics: ShadowMetrics {
            hits,
            misses,
            false_alarms,
            sample_size,
            descriptive_only,
            pod,
            far,
            csi,
            note,
        },
    })
}
