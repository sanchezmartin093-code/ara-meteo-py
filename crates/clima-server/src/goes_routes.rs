//! Read-only artifact routes for GOES-19 and ECMWF Open Data.
//!
//! The numeric/optical-flow products are written by the out-of-process R
//! fetchers into `datos/archive/`; these handlers only serve the latest file.

use axum::{
    extract::Path,
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};

use crate::{archive::format_epoch_utc, current_epoch_secs, AppState};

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

pub(crate) async fn get_goes_frames_json(
    state: axum::extract::State<AppState>,
) -> impl IntoResponse {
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
        "cadence_min": 10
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
