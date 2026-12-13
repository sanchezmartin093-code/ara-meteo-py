//! Read-only artifact routes for GOES-19 and ECMWF Open Data.
//!
//! The numeric/optical-flow products are written by the out-of-process R
//! fetchers into `datos/archive/`; these handlers only serve the latest file.

use axum::{
    http::{header, StatusCode},
    response::IntoResponse,
};

use crate::AppState;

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
