//! Read-only artifact routes for GOES-19 and ECMWF Open Data.
//!
//! The numeric/optical-flow products are written by the out-of-process R
//! fetchers into `datos/archive/`; these handlers only serve the latest file.

use axum::{
    extract::{Path, Query},
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};

use crate::{archive::format_epoch_utc, current_epoch_secs, AppState};
use serde::Deserialize;

pub(crate) async fn get_goes_c13_png(state: axum::extract::State<AppState>) -> impl IntoResponse {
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

#[derive(Deserialize, Default)]
pub(crate) struct GoesFramesQuery {
    cadence_min: Option<u32>,
}

/// Thin a chronological playlist to approximately `cadence_min` spacing,
/// always anchoring on the latest scan so the loop ends on the newest image.
/// The tolerance absorbs the few seconds of scan/scheduler jitter around
/// GOES-19's 10-minute cadence. Raw 10-minute frames stay on disk.
fn select_goes_frames(entries: Vec<(u64, String)>, cadence_min: u32) -> Vec<(u64, String)> {
    let cadence = cadence_min.clamp(10, 60);
    if cadence <= 10 || entries.len() <= 1 {
        return entries;
    }
    let target = u64::from(cadence) * 60;
    let min_gap = target.saturating_mul(5) / 6;
    let mut selected_rev = Vec::new();
    let mut last_ts: Option<u64> = None;
    for entry in entries.into_iter().rev() {
        match last_ts {
            None => {
                last_ts = Some(entry.0);
                selected_rev.push(entry);
            }
            Some(prev) => {
                if prev.saturating_sub(entry.0) >= min_gap {
                    last_ts = Some(entry.0);
                    selected_rev.push(entry);
                }
            }
        }
    }
    selected_rev.reverse();
    selected_rev
}

pub(crate) async fn get_goes_frames_json(
    state: axum::extract::State<AppState>,
    Query(q): Query<GoesFramesQuery>,
) -> impl IntoResponse {
    let cadence_min = match q.cadence_min {
        Some(v) if (10..=60).contains(&v) => v,
        _ => 30,
    };
    let goes_dir = state.store.root.join("goes");
    let frames_dir = goes_dir.join("frames");
    let mut entries: Vec<(u64, String)> = Vec::new();
    if let Ok(mut dir) = tokio::fs::read_dir(&frames_dir).await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(stem) = name.strip_prefix("c13_").and_then(|s| s.strip_suffix(".png")) {
                if let Ok(ts) = stem.parse::<u64>() {
                    entries.push((ts, name));
                }
            }
        }
    }
    entries.sort_by_key(|(ts, _)| *ts);
    let raw_count = entries.len();
    let entries = select_goes_frames(entries, cadence_min);
    let mut frames: Vec<serde_json::Value> = entries
        .into_iter()
        .map(|(ts, name)| {
            let dt = format_epoch_utc(ts);
            serde_json::json!({
                "id": name,
                "timestamp_utc": dt,
                "url": format!("/api/goes/frames/{name}")
            })
        })
        .collect();
    if frames.is_empty() && goes_dir.join("goes19_c13_sa_latest.png").exists() {
        frames.push(serde_json::json!({
            "id": "latest",
            "timestamp_utc": format_epoch_utc(current_epoch_secs()),
            "url": "/api/goes/c13.png"
        }));
    }
    Json(serde_json::json!({
        "frames": frames,
        "count": frames.len(),
        "cadence_min": cadence_min,
        "raw_count": raw_count,
        "raw_cadence_min": 10
    }))
}

pub(crate) async fn get_goes_frame_png(
    state: axum::extract::State<AppState>,
    Path(name): Path<String>,
) -> impl IntoResponse {
    let valid = name.starts_with("c13_")
        && name.ends_with(".png")
        && name[4..name.len() - 4].chars().all(|c| c.is_ascii_digit());
    if !valid {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = state.store.root.join("goes").join("frames").join(name);
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=3600"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) async fn get_goes_glm_json(state: axum::extract::State<AppState>) -> impl IntoResponse {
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

pub(crate) async fn get_goes_products_json(
    state: axum::extract::State<AppState>,
) -> impl IntoResponse {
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

pub(crate) async fn get_goes_motion_json(
    state: axum::extract::State<AppState>,
) -> impl IntoResponse {
    let path = state
        .store
        .root
        .join("goes")
        .join("goes19_motion_latest.json");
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
            br#"{"status":"pending","note":"No optical-flow motion artifact yet."}"#.to_vec(),
        )
            .into_response(),
    }
}

pub(crate) async fn get_ecmwf_numeric_json(
    state: axum::extract::State<AppState>,
) -> impl IntoResponse {
    let path = state.store.root.join("nwp").join("ecmwf_open_latest.json");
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
            br#"{"status":"pending","note":"No ECMWF Open Data artifact yet."}"#.to_vec(),
        )
            .into_response(),
    }
}

pub(crate) async fn get_goes_numeric_json(
    state: axum::extract::State<AppState>,
) -> impl IntoResponse {
    let path = state
        .store
        .root
        .join("goes")
        .join("goes19_numeric_latest.json");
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
            br#"{"status":"pending","note":"No quantitative GOES numeric grid yet."}"#.to_vec(),
        )
            .into_response(),
    }
}


#[cfg(test)]
mod tests {
    use super::select_goes_frames;

    #[test]
    fn select_goes_frames_samples_30_min_spacing_and_keeps_latest() {
        // 144 raw frames every ~10m15s (24 h retention).
        let mut raw = Vec::new();
        let base = 1_797_450_000u64;
        for i in 0..144u64 {
            raw.push((base + i * 615, format!("c13_{}.png", base + i * 615)));
        }
        let latest = raw.last().cloned().unwrap();
        let sampled = select_goes_frames(raw.clone(), 30);
        assert!(sampled.len() < raw.len());
        assert!(sampled.len() >= 40 && sampled.len() <= 50, "count={}", sampled.len());
        assert_eq!(sampled.last().cloned(), Some(latest));
        for pair in sampled.windows(2) {
            assert!(pair[1].0 > pair[0].0);
            assert!(pair[1].0 - pair[0].0 >= 1500);
        }
        // 10-minute requests keep the raw playlist.
        assert_eq!(select_goes_frames(raw.clone(), 10).len(), raw.len());
        assert!(select_goes_frames(raw, 30).len() < 144);
    }
}
