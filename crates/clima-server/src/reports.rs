//! Citizen field reports (ESWD-style) and their abuse protection.
//!
//! The public POST endpoint stores only department-level, privacy-rounded
//! coordinates. `ReportGuard` combines a per-IP window, a global ceiling and a
//! short duplicate window; moderation stays behind `crate::admin_guard`.

use axum::{
    extract::{Path, Query},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::{admin_guard, compact_utc_stamp, current_epoch_secs, format_epoch_utc, AppState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CitizenReport {
    pub(crate) id: String,
    pub(crate) timestamp_utc: String,
    pub(crate) dept_id: String,
    #[serde(default)]
    pub(crate) locality: String,
    pub(crate) hazard: String, // "granizo" | "raudal" | "viento_fuerte" | "tormenta" | "sin_energia" | "arbol_caido"
    #[serde(default = "default_severity")]
    pub(crate) severity: String, // "leve" | "moderado" | "severo"
    /// Raudal-only: estimated water depth in cm. `None` means not reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) water_depth_cm: Option<u8>,
    /// Raudal-only: crossing impassable / vehicle stalled or swept.
    #[serde(default)]
    pub(crate) impassable: bool,
    pub(crate) note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) approx_lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) approx_lon: Option<f64>,
    pub(crate) verified_status: String, // "unverified_eswd_draft" | "accepted_eswd"
    #[serde(default = "default_moderation_status")]
    pub(crate) moderation_status: String, // "pending" | "accepted" | "rejected"
}

fn default_severity() -> String {
    "moderado".into()
}

fn default_moderation_status() -> String {
    "pending".into()
}

#[derive(Deserialize)]
pub(crate) struct NewReportReq {
    dept_id: String,
    #[serde(default)]
    locality: Option<String>,
    hazard: String,
    #[serde(default)]
    severity: Option<String>,
    /// Raudal-only: estimated water depth in cm (0..300).
    #[serde(default)]
    water_depth_cm: Option<u16>,
    /// Raudal-only: crossing impassable / vehicle stalled or swept.
    #[serde(default)]
    impassable: bool,
    note: String,
    #[serde(default)]
    lat: Option<f64>,
    #[serde(default)]
    lon: Option<f64>,
    /// Honeypot field: humans never fill it, simple bots do.
    #[serde(default)]
    website: String,
}

#[derive(Deserialize)]
pub(crate) struct ReportsQuery {
    dept: Option<String>,
    format: Option<String>,
    status: Option<String>,
}

/// Rate-limit + dedup + anti-spam guard for the open citizen-report endpoint.
///
/// The endpoint is intentionally public, so abuse protection is a hard requirement:
/// a flood of fake reports would poison the field-verification layer and the
/// shadow-season archive. Limits are per client IP (behind the reverse proxy) plus
/// a global ceiling, with a short duplicate window for copy/paste spam.
#[derive(Clone)]
pub(crate) struct ReportGuard {
    pub(crate) per_ip: Arc<Mutex<HashMap<String, Vec<u64>>>>,
    pub(crate) global: Arc<Mutex<Vec<u64>>>,
    pub(crate) recent: Arc<Mutex<HashMap<String, u64>>>,
    pub(crate) per_ip_limit: usize,
    pub(crate) per_ip_window_sec: u64,
    pub(crate) global_limit: usize,
    pub(crate) global_window_sec: u64,
    pub(crate) dedup_window_sec: u64,
}

impl ReportGuard {
    pub(crate) fn from_env() -> Self {
        fn num(key: &str, default: usize) -> usize {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v| *v > 0)
                .unwrap_or(default)
        }
        fn secs(key: &str, default: u64) -> u64 {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v| *v > 0)
                .unwrap_or(default)
        }
        Self {
            per_ip: Arc::new(Mutex::new(HashMap::new())),
            global: Arc::new(Mutex::new(Vec::new())),
            recent: Arc::new(Mutex::new(HashMap::new())),
            per_ip_limit: num("ARA_REPORTS_PER_IP", 4),
            per_ip_window_sec: secs("ARA_REPORTS_PER_IP_WINDOW_SEC", 600),
            global_limit: num("ARA_REPORTS_GLOBAL", 60),
            global_window_sec: secs("ARA_REPORTS_GLOBAL_WINDOW_SEC", 60),
            dedup_window_sec: secs("ARA_REPORTS_DEDUP_WINDOW_SEC", 900),
        }
    }

    pub(crate) fn client_ip(headers: &HeaderMap) -> String {
        for name in ["cf-connecting-ip", "x-real-ip", "x-forwarded-for"] {
            if let Some(value) = headers.get(name).and_then(|v| v.to_str().ok()) {
                let first = value.split(',').next().unwrap_or("").trim();
                if !first.is_empty() {
                    return first.to_string();
                }
            }
        }
        "unknown".to_string()
    }

    pub(crate) fn check(
        &self,
        ip: &str,
        now: u64,
    ) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
        {
            let mut per_ip = self.per_ip.lock().unwrap_or_else(|e| e.into_inner());
            if per_ip.len() > 4096 {
                per_ip.retain(|_, v| {
                    v.iter()
                        .any(|t| now.saturating_sub(*t) < self.per_ip_window_sec)
                });
            }
            let entry = per_ip.entry(ip.to_string()).or_default();
            entry.retain(|t| now.saturating_sub(*t) < self.per_ip_window_sec);
            if entry.len() >= self.per_ip_limit {
                let oldest = *entry.first().unwrap_or(&now);
                return Err(rate_limited(
                    self.per_ip_window_sec
                        .saturating_sub(now.saturating_sub(oldest)),
                ));
            }
            entry.push(now);
        }

        let mut global = self.global.lock().unwrap_or_else(|e| e.into_inner());
        global.retain(|t| now.saturating_sub(*t) < self.global_window_sec);
        if global.len() >= self.global_limit {
            let oldest = *global.first().unwrap_or(&now);
            return Err(rate_limited(
                self.global_window_sec
                    .saturating_sub(now.saturating_sub(oldest)),
            ));
        }
        global.push(now);
        Ok(())
    }

    pub(crate) fn duplicate_key(
        dept: &str,
        hazard: &str,
        note: &str,
        lat: Option<f64>,
        lon: Option<f64>,
    ) -> String {
        let normalized = note.split_whitespace().collect::<Vec<_>>().join(" ");
        format!(
            "{dept}|{hazard}|{}|{lat:?}|{lon:?}",
            normalized.to_lowercase()
        )
    }

    /// Atomically record a new report key. Returns `false` when the same key is
    /// already inside the dedup window, so concurrent retries cannot both pass.
    pub(crate) fn claim(&self, key: &str, now: u64) -> bool {
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        recent.retain(|_, t| now.saturating_sub(*t) < self.dedup_window_sec);
        if recent.contains_key(key) {
            false
        } else {
            recent.insert(key.to_string(), now);
            true
        }
    }
}

fn rate_limited(retry_after_sec: u64) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(serde_json::json!({
            "ok": false,
            "error": "rate_limited",
            "retry_after_sec": retry_after_sec.max(1),
        })),
    )
}

fn bad_request(error: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "ok": false, "error": error })),
    )
}

fn sanitize_hazard(raw: &str) -> String {
    match raw.trim() {
        "granizo"
        | "raudal"
        | "sin_raudal"
        | "viento_fuerte"
        | "tormenta"
        | "sin_energia"
        | "arbol_caido" => {
            raw.trim().to_string()
        }
        _ => "tormenta".to_string(),
    }
}

fn sanitize_severity(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim()).unwrap_or("moderado") {
        "leve" | "moderado" | "severo" => raw.unwrap().trim().to_string(),
        _ => "moderado".to_string(),
    }
}

fn round_coord_privacy(val: Option<f64>, min: f64, max: f64) -> Option<f64> {
    val.and_then(|v| {
        if v.is_finite() && v >= min && v <= max {
            // Round to 2 decimals (~1.1 km) to protect home-level privacy
            Some((v * 100.0).round() / 100.0)
        } else {
            None
        }
    })
}

pub(crate) async fn submit_report(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Json(req): Json<NewReportReq>,
) -> Result<Json<CitizenReport>, (StatusCode, Json<serde_json::Value>)> {
    // Honeypot: a filled hidden field is a bot signal; reject without hinting why.
    if !req.website.trim().is_empty() {
        return Err(bad_request("invalid_request"));
    }

    let now_sec = current_epoch_secs();
    let ip = ReportGuard::client_ip(&headers);
    state.reports_guard.check(&ip, now_sec)?;

    let dept_id: String = req
        .dept_id
        .trim()
        .to_ascii_uppercase()
        .chars()
        .take(6)
        .collect();
    let hazard = sanitize_hazard(&req.hazard);
    let water_depth_cm = if hazard == "raudal" {
        req.water_depth_cm
            .filter(|v| *v > 0)
            .map(|v| v.min(300) as u8)
    } else {
        None
    };
    let impassable = hazard == "raudal" && req.impassable;
    let note: String = req.note.trim().chars().take(160).collect();
    if note.chars().count() < 3 {
        return Err(bad_request("note_too_short"));
    }
    let approx_lat = round_coord_privacy(req.lat, -28.5, -19.0);
    let approx_lon = round_coord_privacy(req.lon, -63.5, -53.5);

    let dedup_key = ReportGuard::duplicate_key(&dept_id, &hazard, &note, approx_lat, approx_lon);
    if !state.reports_guard.claim(&dedup_key, now_sec) {
        return Err((
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "ok": false,
                "error": "duplicate_recent",
                "message": "Reporte idéntico recibido hace menos de 15 minutos.",
            })),
        ));
    }

    let mut hasher = Sha256::new();
    hasher.update(dedup_key.as_bytes());
    let digest = hasher.finalize();
    let id_suffix = format!("{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2]);

    let rep = CitizenReport {
        id: format!("eswd-{}-{}", compact_utc_stamp(now_sec), id_suffix),
        timestamp_utc: format_epoch_utc(now_sec),
        dept_id,
        locality: req
            .locality
            .unwrap_or_default()
            .trim()
            .chars()
            .take(64)
            .collect(),
        hazard,
        severity: sanitize_severity(req.severity.as_deref()),
        water_depth_cm,
        impassable,
        note,
        approx_lat,
        approx_lon,
        verified_status: "unverified_eswd_draft".into(),
        moderation_status: "pending".into(),
    };
    if let Ok(bytes) = serde_json::to_vec(&rep) {
        let stamp = rep.id.strip_prefix("eswd-").unwrap_or(&rep.id);
        let fname = format!("rep_{}_{}.json", rep.dept_id, stamp);
        let _ = state
            .store
            .write_snapshot("reports", &fname, "citizen_eswd", &bytes, "ok");
    }
    let mut guard = state.reports.write().await;
    guard.insert(0, rep.clone());
    if guard.len() > 100 {
        guard.truncate(100);
    }
    Ok(Json(rep))
}

#[derive(Deserialize)]
pub(crate) struct ModerateReportReq {
    status: String,
}

/// Authenticated moderation of a citizen report (`pending|accepted|rejected`).
pub(crate) async fn moderate_report(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ModerateReportReq>,
) -> Result<Json<CitizenReport>, (StatusCode, Json<serde_json::Value>)> {
    admin_guard(&headers)?;
    let status = match req.status.trim().to_ascii_lowercase().as_str() {
        "pending" | "accepted" | "rejected" => req.status.trim().to_ascii_lowercase(),
        _ => return Err(bad_request("invalid_moderation_status")),
    };
    let mut guard = state.reports.write().await;
    let rep = guard.iter_mut().find(|r| r.id == id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "report_not_found" })),
        )
    })?;
    rep.moderation_status = status.clone();
    rep.verified_status = if status == "accepted" {
        "accepted_eswd".into()
    } else {
        "unverified_eswd_draft".into()
    };
    Ok(Json(rep.clone()))
}

fn csv_escape(s: &str) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.contains(',') || clean.contains('"') {
        format!("\"{}\"", clean.replace('"', "\"\""))
    } else {
        clean
    }
}

pub(crate) async fn list_reports(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ReportsQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<serde_json::Value>)> {
    let is_admin = admin_guard(&headers).is_ok();
    let status_filter = q
        .status
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    match status_filter.as_deref() {
        Some("rejected") | Some("all") if !is_admin => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "ok": false,
                    "error": "admin_only",
                    "message": "Los reportes rechazados o el historial completo requieren token de administración.",
                })),
            ));
        }
        Some("pending") | Some("accepted") | Some("rejected") | Some("all") | None => {}
        Some(_) => return Err(bad_request("invalid_status")),
    }

    let guard = state.reports.read().await;
    let dept_filter = q.dept.as_deref().map(|s| s.trim().to_ascii_uppercase());
    let filtered: Vec<CitizenReport> = guard
        .iter()
        .filter(|r| match &dept_filter {
            Some(d) if !d.is_empty() => r.dept_id.eq_ignore_ascii_case(d),
            _ => true,
        })
        .filter(|r| match status_filter.as_deref() {
            Some("all") => true,
            Some(s) => r.moderation_status == s,
            None => r.moderation_status != "rejected",
        })
        .cloned()
        .collect();

    match q.format.as_deref() {
        Some("csv") => {
            let mut csv = String::from(
                "id,timestamp_utc,dept_id,locality,hazard,severity,approx_lat,approx_lon,verified_status,moderation_status,note,water_depth_cm,impassable\n",
            );
            for r in &filtered {
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                    csv_escape(&r.id),
                    csv_escape(&r.timestamp_utc),
                    csv_escape(&r.dept_id),
                    csv_escape(&r.locality),
                    csv_escape(&r.hazard),
                    csv_escape(&r.severity),
                    r.approx_lat.map(|v| format!("{v:.2}")).unwrap_or_default(),
                    r.approx_lon.map(|v| format!("{v:.2}")).unwrap_or_default(),
                    csv_escape(&r.verified_status),
                    csv_escape(&r.moderation_status),
                    csv_escape(&r.note),
                    r.water_depth_cm.map(|v| v.to_string()).unwrap_or_default(),
                    r.impassable,
                ));
            }
            Ok((
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
                csv,
            )
                .into_response())
        }
        Some("geojson") => {
            let features: Vec<serde_json::Value> = filtered
                .iter()
                .filter_map(|r| {
                    let (lat, lon) = (r.approx_lat?, r.approx_lon?);
                    Some(serde_json::json!({
                        "type": "Feature",
                        "geometry": { "type": "Point", "coordinates": [lon, lat] },
                        "properties": {
                            "id": r.id,
                            "timestamp_utc": r.timestamp_utc,
                            "dept_id": r.dept_id,
                            "locality": r.locality,
                            "hazard": r.hazard,
                            "severity": r.severity,
                            "water_depth_cm": r.water_depth_cm,
                            "impassable": r.impassable,
                            "note": r.note,
                            "verified_status": r.verified_status,
                            "moderation_status": r.moderation_status,
                        }
                    }))
                })
                .collect();
            Ok(Json(serde_json::json!({
                "type": "FeatureCollection",
                "features": features
            }))
            .into_response())
        }
        _ => Ok(Json(filtered).into_response()),
    }
}
