//! Shadow-verification summary computed from live alerts, stations and reports.
//!
//! This is a live counter, not the pre-registered seasonal verification report
//! (served from `datos/outputs/verification_report.json`).

use axum::Json;
use serde::Serialize;

use crate::{cached_live_mvp, current_epoch_secs, feeds, AppState};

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
    shadow_metrics: ShadowMetrics,
}

pub(crate) async fn get_verification(
    state: axum::extract::State<AppState>,
) -> Json<VerificationSummary> {
    let mvp = cached_live_mvp(&state).await;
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

    let sample_size = hits + misses + false_alarms;
    let descriptive_only = sample_size < 30;
    // Below 30 events the protocol says descriptive only. Do not publish
    // POD/FAR/CSI from a tiny live counter without a sample size; the raw
    // counts stay visible with n and an explicit reason.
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
        let csi = if sample_size > 0 {
            Some((hits as f64) / (sample_size as f64))
        } else {
            None
        };
        (pod, far, csi)
    };

    Json(VerificationSummary {
        protocol: "VERIFICATION_PROTOCOL.md (protocol written; SAP freeze and pre-registration pending)",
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
            sample_size,
            descriptive_only,
            pod,
            far,
            csi,
            note: if descriptive_only {
                "Live department-level counter only; sample_size < 30, so skill metrics are withheld. Not a verification report."
            } else {
                "Live department-level counter; provisional and descriptive, not the pre-registered seasonal verification report."
            },
        },
    })
}
