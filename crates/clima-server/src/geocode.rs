//! Nominatim geocoding endpoints (forward + reverse).
//!
//! Uses the shared `reqwest` client held in `AppState`; no external `curl`
//! process is spawned per request. Nominatim asks for a descriptive
//! `User-Agent` and a hard timeout, both configured in `crate::http`.

use std::time::Duration;

use axum::{
    extract::{Query, State},
    Json,
};
use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Deserialize)]
pub(crate) struct ReverseQuery {
    lat: f64,
    lon: f64,
}

#[derive(Serialize)]
pub(crate) struct ReverseRes {
    label: String,
    cached: bool,
}

pub(crate) async fn reverse_geocode(
    State(state): State<AppState>,
    Query(q): Query<ReverseQuery>,
) -> Json<ReverseRes> {
    let key = format!("{:.3},{:.3}", q.lat, q.lon);
    {
        let cache = state.reverse_cache.read().await;
        if let Some(hit) = cache.get(&key) {
            return Json(ReverseRes {
                label: hit.clone(),
                cached: true,
            });
        }
    }

    let url = format!(
        "https://nominatim.openstreetmap.org/reverse?format=jsonv2&lat={:.5}&lon={:.5}&zoom=16&addressdetails=1&accept-language=es",
        q.lat, q.lon
    );
    let response = state
        .http
        .get(&url)
        .timeout(Duration::from_secs(5))
        .send()
        .await;

    let mut label = format!("{:.2}°, {:.2}°", q.lat, q.lon);
    if let Ok(response) = response {
        if response.status().is_success() {
            if let Ok(v) = response.json::<serde_json::Value>().await {
                if let Some(addr) = v.get("address") {
                    let road = addr.get("road").and_then(|x| x.as_str());
                    let hood = addr
                        .get("neighbourhood")
                        .or_else(|| addr.get("suburb"))
                        .or_else(|| addr.get("quarter"))
                        .and_then(|x| x.as_str());
                    let city = addr
                        .get("city")
                        .or_else(|| addr.get("town"))
                        .or_else(|| addr.get("village"))
                        .or_else(|| addr.get("municipality"))
                        .and_then(|x| x.as_str());
                    let dept = addr
                        .get("state")
                        .or_else(|| addr.get("region"))
                        .and_then(|x| x.as_str());
                    let country = addr.get("country").and_then(|x| x.as_str());

                    let mut parts: Vec<String> = Vec::new();
                    for item in [road, hood, city, dept, country].into_iter().flatten() {
                        if !item.is_empty() && !parts.iter().any(|p| p == item) {
                            parts.push(item.to_string());
                        }
                        if parts.len() == 4 {
                            break;
                        }
                    }
                    if !parts.is_empty() {
                        label = parts.join(", ");
                    }
                }
            }
        }
    }

    let mut cache = state.reverse_cache.write().await;
    if cache.len() > 500 {
        cache.clear();
    }
    cache.insert(key, label.clone());
    Json(ReverseRes {
        label,
        cached: false,
    })
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
}

#[derive(Serialize)]
pub(crate) struct SearchHit {
    label: String,
    lat: f64,
    lon: f64,
}

pub(crate) async fn search_place(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Json<Vec<SearchHit>> {
    let query = q.q.trim();
    if query.len() < 2 {
        return Json(Vec::new());
    }
    let encoded: String = query
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect();
    let url = format!(
        "https://nominatim.openstreetmap.org/search?format=jsonv2&q={encoded},+Paraguay&limit=5&accept-language=es"
    );
    let response = state
        .http
        .get(&url)
        .timeout(Duration::from_secs(5))
        .send()
        .await;

    let mut hits = Vec::new();
    if let Ok(response) = response {
        if response.status().is_success() {
            if let Ok(arr) = response.json::<Vec<serde_json::Value>>().await {
                for item in arr.into_iter().take(5) {
                    let label = item
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split(',')
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(",");
                    let lat = item
                        .get("lat")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<f64>().ok());
                    let lon = item
                        .get("lon")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<f64>().ok());
                    if let (Some(la), Some(lo)) = (lat, lon) {
                        if !label.is_empty() {
                            hits.push(SearchHit {
                                label,
                                lat: la,
                                lon: lo,
                            });
                        }
                    }
                }
            }
        }
    }
    Json(hits)
}
