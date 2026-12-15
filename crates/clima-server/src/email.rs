//! Email digest channel: double opt-in registry, confirmation/unsubscribe
//! pages and Resend-compatible HTTP delivery.
//!
//! Recipients are stored only in the private (0600, gitignored) subscriber
//! registry. Public alert digests obey `shadow_mode`; in shadow mode delivery
//! is allowed only to an explicit `ARA_EMAIL_SHADOW_TO` test address when
//! `ARA_EMAIL_SHADOW=1`.

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::feeds::{xml_escape, PublicAlert};
use crate::reports::ReportGuard;
use crate::subscribers::EmailSubscriber;
use crate::{current_epoch_secs, notifier, runtime, subscribers, AppState};

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn sha_hex(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_token() -> String {
    let mut buf = [0u8; 32];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        if file.read_exact(&mut buf).is_ok() {
            return hex_encode(&buf);
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    sha_hex(&[
        b"ara-email-token",
        &nanos.to_le_bytes(),
        &std::process::id().to_le_bytes(),
    ])
}

fn token_secret() -> String {
    env_nonempty("ARA_EMAIL_TOKEN_SECRET")
        .or_else(|| env_nonempty("ARA_ADMIN_TOKEN"))
        .unwrap_or_else(|| "ara-alert-email-v1".into())
}

pub fn hash_token(token: &str) -> String {
    sha_hex(&[token.trim().as_bytes()])
}

pub fn unsubscribe_token(email: &str) -> String {
    sha_hex(&[
        token_secret().as_bytes(),
        b"|unsub|",
        email.trim().to_ascii_lowercase().as_bytes(),
    ])
}

pub fn unsubscribe_url(email: &str) -> String {
    format!(
        "{}/api/alerts/email/unsubscribe?token={}",
        public_url(),
        unsubscribe_token(email)
    )
}

fn public_url() -> String {
    env_nonempty("ARA_EMAIL_PUBLIC_URL")
        .unwrap_or_else(|| "https://www.ara-alert.com".into())
        .trim_end_matches('/')
        .to_string()
}

pub fn email_configured() -> bool {
    env_nonempty("ARA_EMAIL_API_KEY").is_some()
}

fn email_shadow_allowed() -> bool {
    std::env::var("ARA_EMAIL_SHADOW")
        .ok()
        .map(|v| runtime::parse_bool(&v))
        .unwrap_or(false)
}

pub fn email_delivery_allowed(email: &str) -> bool {
    if runtime::kill_switch_active() || !email_configured() {
        return false;
    }
    if !runtime::shadow_mode() {
        return true;
    }
    if !email_shadow_allowed() {
        return false;
    }
    env_nonempty("ARA_EMAIL_SHADOW_TO")
        .map(|to| to.eq_ignore_ascii_case(email.trim()))
        .unwrap_or(false)
}

pub(crate) fn normalize_email(raw: &str) -> Option<String> {
    let email = raw.trim().to_ascii_lowercase();
    if email.len() < 6 || email.len() > 254 {
        return None;
    }
    if email
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '<' || c == '>')
    {
        return None;
    }
    let mut parts = email.split('@');
    let local = parts.next()?;
    let domain = parts.next()?;
    if parts.next().is_some() || local.is_empty() || local.len() > 64 || domain.len() < 3 {
        return None;
    }
    if !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return None;
    }
    if !local
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-'))
    {
        return None;
    }
    if !domain
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    Some(email)
}

fn html_escape(input: &str) -> String {
    xml_escape(input)
        .replace("&apos;", "&#39;")
}

fn hazard_label(hazard: &str) -> &'static str {
    match hazard {
        "severe_wind" => "Viento severo",
        "torrential_rain" => "Lluvia torrencial",
        "compound" => "Tormenta severa",
        "hail" => "Granizo",
        "flash_flood" => "Raudal",
        _ => "Tiempo severo",
    }
}

fn level_label(level: &str) -> &'static str {
    match level {
        "rojo" => "Alerta roja",
        "naranja" => "Alerta naranja",
        "amarillo" => "Alerta amarilla",
        _ => "Aviso informativo",
    }
}

fn json_response(status: StatusCode, body: serde_json::Value) -> Response {
    (status, Json(body)).into_response()
}

async fn send_email(to: &str, subject: &str, html: &str, text: &str) -> Result<(), String> {
    let api_key = env_nonempty("ARA_EMAIL_API_KEY").ok_or_else(|| "email_not_configured".to_string())?;
    let from = env_nonempty("ARA_EMAIL_FROM")
        .unwrap_or_else(|| "Ára Alert <alertas@ara-alert.com>".into());
    let url = env_nonempty("ARA_EMAIL_API_URL")
        .unwrap_or_else(|| "https://api.resend.com/emails".into());
    let body = serde_json::json!({
        "from": from,
        "to": [to],
        "subject": subject,
        "html": html,
        "text": text,
    });
    let response = crate::http::client()
        .post(&url)
        .bearer_auth(api_key)
        .timeout(std::time::Duration::from_secs(10))
        .json(&body)
        .send()
        .await
        .map_err(|err| format!("email_network_error: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("email_http_{}", response.status().as_u16()));
    }
    Ok(())
}

fn confirmation_email(confirm_url: &str) -> (String, String, String) {
    let subject = "Confirmá tu suscripción al resumen de Ára Alert".to_string();
    let text = format!(
        "Ára Alert — Confirmación de suscripción\n\n\
         Abrí este enlace para confirmar que querés recibir el resumen por correo:\n\
         {confirm_url}\n\n\
         Si no fuiste vos, ignorá este mensaje.\n\
         Experimental · NO OFICIAL DMH-DINAC.\n"
    );
    let html = format!(
        "<div style=\"font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;line-height:1.5;color:#0f172a;max-width:560px;margin:0 auto;\">\
         <h2 style=\"margin:0 0 8px;\">Ára Alert · Confirmá tu correo</h2>\
         <p style=\"margin:0 0 16px;\">Recibí este mensaje porque pediste un resumen experimental de tormentas, viento y lluvia para Paraguay.</p>\
         <p style=\"margin:0 0 18px;\"><a href=\"{link}\" style=\"display:inline-block;background:#0891b2;color:#ffffff;text-decoration:none;padding:10px 16px;border-radius:8px;font-weight:700;\">Confirmar suscripción</a></p>\
         <p style=\"margin:0 0 8px;font-size:12px;color:#475569;\">Si no fuiste vos, ignorá este mensaje. Enlace de un solo uso.</p>\
         <p style=\"margin:0;font-size:11px;color:#64748b;\">Experimental · NO OFICIAL DMH-DINAC. La autoridad competente es la DMH-DINAC. En emergencias seguí los avisos oficiales y a la SEN.</p>\
         </div>",
        link = html_escape(confirm_url)
    );
    (subject, html, text)
}

/// Build a consolidated alert digest for one confirmed email subscriber.
pub fn build_alert_digest(
    alerts: &[&PublicAlert],
    email: &str,
) -> (String, String, String) {
    let mut sorted = alerts.to_vec();
    sorted.sort_by_key(|alert| std::cmp::Reverse(notifier::level_rank(&alert.level)));
    let top_level = sorted.first().map(|a| a.level.as_str()).unwrap_or("");
    let top_dept = sorted
        .first()
        .map(|a| a.area.dept_name.as_str())
        .unwrap_or("Paraguay");
    let subject = if sorted.len() == 1 {
        format!("Ára Alert · {} en {}", level_label(top_level), top_dept)
    } else {
        format!(
            "Ára Alert · {} · {} zonas",
            level_label(top_level),
            sorted.len()
        )
    };
    let unsub = unsubscribe_url(email);
    let map_url = sorted
        .first()
        .map(|a| format!("{}/?dept={}", public_url(), a.area.dept_id))
        .unwrap_or_else(|| format!("{}/", public_url()));

    let mut text = format!(
        "Ára Alert · Resumen experimental\nNO OFICIAL DMH-DINAC\n\n"
    );
    let mut rows = String::new();
    for alert in sorted.iter().take(8) {
        let dept = html_escape(&alert.area.dept_name);
        let hazard = hazard_label(&alert.hazard);
        let msg = html_escape(&alert.message.es);
        let action = html_escape(&alert.impact_action);
        let why = html_escape(&alert.why);
        text.push_str(&format!(
            "- {} · {} · {} · {}: {}. {} ({})\n",
            level_label(&alert.level),
            alert.area.dept_name,
            hazard,
            alert.valid_to_utc,
            alert.message.es,
            alert.impact_action,
            alert.why
        ));
        rows.push_str(&format!(
            "<section style=\"border-left:4px solid #f97316;background:#f8fafc;padding:12px 14px;margin:0 0 12px;border-radius:8px;\">\
             <div style=\"font-size:12px;font-weight:700;color:#ea580c;text-transform:uppercase;letter-spacing:.04em;\">{level} · {dept}</div>\
             <h3 style=\"margin:4px 0 6px;font-size:17px;color:#0f172a;\">{hazard}</h3>\
             <p style=\"margin:0 0 8px;color:#1e293b;\">{msg}</p>\
             <p style=\"margin:0 0 6px;color:#0f172a;font-weight:600;\">Qué hacer: {action}</p>\
             <p style=\"margin:0;font-size:12px;color:#475569;\">Por qué: {why}</p>\
             </section>",
            level = level_label(&alert.level),
            dept = dept,
            hazard = hazard,
            msg = msg,
            action = action,
            why = why
        ));
    }
    if sorted.len() > 8 {
        rows.push_str(&format!(
            "<p style=\"font-size:12px;color:#475569;\">… y {} zona(s) más. Abrí el mapa para ver el detalle.</p>",
            sorted.len() - 8
        ));
    }
    text.push_str(&format!("\nMapa: {map_url}\nBaja: {unsub}\n\nExperimental · NO OFICIAL DMH-DINAC.\n"));
    let html = format!(
        "<div style=\"font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;line-height:1.5;color:#0f172a;max-width:600px;margin:0 auto;\">\
         <div style=\"background:#0b0f17;color:#f8fafc;padding:14px 16px;border-radius:10px;margin-bottom:14px;\">\
         <div style=\"font-size:11px;color:#fbbf24;font-weight:700;letter-spacing:.04em;\">EXPERIMENTAL · NO OFICIAL DMH-DINAC</div>\
         <h2 style=\"margin:4px 0 0;font-size:20px;\">Ára Alert · Resumen de alertas</h2></div>\
         {rows}\
         <p style=\"margin:14px 0 8px;\"><a href=\"{map}\" style=\"display:inline-block;background:#0891b2;color:#fff;text-decoration:none;padding:10px 16px;border-radius:8px;font-weight:700;\">Abrir mapa en vivo</a></p>\
         <p style=\"font-size:11px;color:#64748b;margin:12px 0 0;\">Generado en modo sombra/experimental. No es un aviso oficial. En emergencias seguí los avisos de DMH-DINAC y SEN.</p>\
         <p style=\"font-size:11px;color:#64748b;margin:6px 0 0;\"><a href=\"{unsub}\" style=\"color:#64748b;\">Darme de baja de este correo</a></p>\
         </div>",
        rows = rows,
        map = html_escape(&map_url),
        unsub = html_escape(&unsub)
    );
    (subject, html, text)
}

/// Build the optional 07:00 PY daily summary for one email subscriber.
pub fn build_daily_digest(
    email: &str,
    dept_id: &str,
    dept_name: &str,
    current_level: &str,
) -> (String, String, String) {
    let unsub = unsubscribe_url(email);
    let map_url = format!("{}/?dept={}", public_url(), dept_id);
    let subject = format!("Ára Alert · resumen matinal · {dept_name}");
    let level_text = if current_level == "sin alerta" {
        "Sin alerta activa sobre tu zona en este momento.".to_string()
    } else {
        format!("Nivel actual en tu departamento: {current_level}.")
    };
    let text = format!(
        "Ára Alert · Resumen matinal ({dept_name})\n\n\
         {level_text}\n\
         Mirá el pronóstico y las capas en: {map_url}\n\
         Baja: {unsub}\n\n\
         Experimental · NO OFICIAL DMH-DINAC. En emergencias seguí los avisos oficiales.\n"
    );
    let html = format!(
        "<div style=\"font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;line-height:1.5;color:#0f172a;max-width:560px;margin:0 auto;\">\
         <div style=\"background:#0b0f17;color:#f8fafc;padding:14px 16px;border-radius:10px;margin-bottom:14px;\">\
         <div style=\"font-size:11px;color:#fbbf24;font-weight:700;letter-spacing:.04em;\">EXPERIMENTAL · NO OFICIAL DMH-DINAC</div>\
         <h2 style=\"margin:4px 0 0;font-size:20px;\">Buen día · {dept}</h2></div>\
         <p style=\"margin:0 0 10px;\">{level_text}</p>\
         <p style=\"margin:0 0 16px;\">Revisá el pronóstico de las próximas horas y las capas de lluvia, viento, tormenta y raudal.</p>\
         <p style=\"margin:0 0 10px;\"><a href=\"{map}\" style=\"display:inline-block;background:#0891b2;color:#fff;text-decoration:none;padding:10px 16px;border-radius:8px;font-weight:700;\">Abrir mapa en vivo</a></p>\
         <p style=\"font-size:11px;color:#64748b;margin:12px 0 0;\">Recibís este resumen porque confirmaste tu correo. No es un aviso oficial.</p>\
         <p style=\"font-size:11px;color:#64748b;margin:6px 0 0;\"><a href=\"{unsub}\" style=\"color:#64748b;\">Darme de baja de este correo</a></p>\
         </div>",
        dept = html_escape(dept_name),
        level_text = html_escape(&level_text),
        map = html_escape(&map_url),
        unsub = html_escape(&unsub)
    );
    (subject, html, text)
}

pub async fn dispatch_email_alert_digest(
    sub: &EmailSubscriber,
    alerts: &[&PublicAlert],
) -> bool {
    if !sub.active || !sub.confirmed || alerts.is_empty() || !email_delivery_allowed(&sub.email) {
        return false;
    }
    let (subject, html, text) = build_alert_digest(alerts, &sub.email);
    send_email(&sub.email, &subject, &html, &text).await.is_ok()
}

pub async fn dispatch_email_daily(sub: &EmailSubscriber, current_level: &str) -> bool {
    if !sub.active || !sub.confirmed || !email_delivery_allowed(&sub.email) {
        return false;
    }
    let dept = subscribers::dept_label(&sub.dept_id);
    let (subject, html, text) = build_daily_digest(&sub.email, &sub.dept_id, dept, current_level);
    send_email(&sub.email, &subject, &html, &text).await.is_ok()
}

#[derive(Deserialize)]
pub(crate) struct EmailSubscribeReq {
    email: String,
    dept_id: String,
    #[serde(default)]
    min_level: Option<String>,
    #[serde(default)]
    hazards: Option<Vec<String>>,
    #[serde(default)]
    quiet_start_h: Option<u8>,
    #[serde(default)]
    quiet_end_h: Option<u8>,
    /// Honeypot: humans leave this empty.
    #[serde(default)]
    website: String,
}

#[derive(Serialize)]
struct EmailSubscribeRes {
    ok: bool,
    confirmed: bool,
    message: String,
}

fn allowed_min_level(raw: Option<&str>) -> String {
    match raw.map(str::trim).unwrap_or("amarillo") {
        "naranja" => "naranja".into(),
        "rojo" => "rojo".into(),
        _ => "amarillo".into(),
    }
}

fn allowed_hazards(raw: Option<Vec<String>>) -> Vec<String> {
    let Some(list) = raw else {
        return vec!["severe_wind".into(), "torrential_rain".into()];
    };
    let mut out = Vec::new();
    for item in list {
        let normalized = item.trim().to_ascii_lowercase();
        if matches!(
            normalized.as_str(),
            "severe_wind" | "torrential_rain" | "compound" | "hail" | "flash_flood"
        ) && !out.contains(&normalized)
        {
            out.push(normalized);
        }
    }
    out
}

pub(crate) async fn subscribe_email(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<EmailSubscribeReq>,
) -> Response {
    if !req.website.trim().is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "ok": false, "error": "invalid_request" }),
        );
    }
    let now = current_epoch_secs();
    let ip = ReportGuard::client_ip(&headers);
    if state.email_guard.check(&ip, now).is_err() {
        return json_response(
            StatusCode::TOO_MANY_REQUESTS,
            serde_json::json!({ "ok": false, "error": "rate_limited", "retry_after_sec": 600 }),
        );
    }
    let Some(email) = normalize_email(&req.email) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "ok": false, "error": "invalid_email" }),
        );
    };
    let Some(dept_id) = subscribers::normalize_dept(&req.dept_id) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "ok": false, "error": "invalid_department" }),
        );
    };
    if !email_configured() {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            serde_json::json!({
                "ok": false,
                "error": "email_not_configured",
                "note": "El canal de correo requiere configurar ARA_EMAIL_API_KEY y ARA_EMAIL_FROM en el servidor."
            }),
        );
    }
    let existing = state.subs.email_subscriber(&email);
    let min_level = allowed_min_level(req.min_level.as_deref());
    let hazards = allowed_hazards(req.hazards);
    let quiet_start_h = req.quiet_start_h.unwrap_or(23).min(23);
    let quiet_end_h = req.quiet_end_h.unwrap_or(6).min(23);

    if let Some(prev) = existing.as_ref().filter(|s| s.confirmed && s.active) {
        let updated = EmailSubscriber {
            email: email.clone(),
            dept_id,
            min_level,
            hazards,
            lang: prev.lang.clone(),
            quiet_start_h,
            quiet_end_h,
            active: true,
            confirmed: true,
            created_at_sec: prev.created_at_sec,
            confirmed_at_sec: prev.confirmed_at_sec,
            confirm_token_hash: String::new(),
            unsubscribe_token_hash: prev.unsubscribe_token_hash.clone(),
        };
        if !state.subs.upsert_email(updated) {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                serde_json::json!({ "ok": false, "error": "store_failed" }),
            );
        }
        return json_response(
            StatusCode::OK,
            serde_json::json!(EmailSubscribeRes {
                ok: true,
                confirmed: true,
                message: "Preferencias de correo actualizadas.".into(),
            }),
        );
    }

    let raw_token = random_token();
    let confirm_url = format!(
        "{}/api/alerts/email/confirm?token={}",
        public_url(),
        raw_token
    );
    let (subject, html, text) = confirmation_email(&confirm_url);
    if let Err(error) = send_email(&email, &subject, &html, &text).await {
        eprintln!("email: confirmation send failed ({error})");
        return json_response(
            StatusCode::BAD_GATEWAY,
            serde_json::json!({
                "ok": false,
                "error": "email_send_failed",
                "note": "No se pudo enviar el correo de confirmación. Intentá más tarde."
            }),
        );
    }
    let sub = EmailSubscriber {
        email: email.clone(),
        dept_id,
        min_level,
        hazards,
        lang: existing
            .as_ref()
            .map(|s| s.lang.clone())
            .unwrap_or_else(|| "es".into()),
        quiet_start_h,
        quiet_end_h,
        active: false,
        confirmed: false,
        created_at_sec: existing
            .as_ref()
            .map(|s| s.created_at_sec)
            .filter(|s| *s > 0)
            .unwrap_or(now),
        confirmed_at_sec: 0,
        confirm_token_hash: hash_token(&raw_token),
        unsubscribe_token_hash: hash_token(&unsubscribe_token(&email)),
    };
    if !state.subs.upsert_email(sub) {
        return json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({ "ok": false, "error": "store_failed" }),
        );
    }
    json_response(
        StatusCode::OK,
        serde_json::json!(EmailSubscribeRes {
            ok: true,
            confirmed: false,
            message: "Te enviamos un correo para confirmar la suscripción. Revisá tu bandeja y spam.".into(),
        }),
    )
}

#[derive(Deserialize)]
pub(crate) struct EmailTokenQuery {
    token: Option<String>,
}

fn status_page(title: &str, message: &str, ok: bool) -> Html<String> {
    let color = if ok { "#16a34a" } else { "#dc2626" };
    Html(format!(
        "<!doctype html><html lang=\"es-PY\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title} — Ára Alert</title></head>\
         <body style=\"margin:0;background:#0b0f17;color:#e2e8f0;font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;display:grid;place-items:center;min-height:100vh;padding:24px;\">\
         <main style=\"max-width:520px;background:#0f172a;border:1px solid rgba(148,163,184,.3);border-radius:14px;padding:22px;\">\
         <div style=\"font-size:11px;font-weight:700;color:#fbbf24;letter-spacing:.05em;\">EXPERIMENTAL · NO OFICIAL DMH-DINAC</div>\
         <h1 style=\"font-size:22px;margin:8px 0 10px;color:{color};\">{title}</h1>\
         <p style=\"line-height:1.5;color:#cbd5e1;\">{message}</p>\
         <p style=\"margin-top:18px;\"><a href=\"/\" style=\"color:#38bdf8;\">Volver al mapa de Ára Alert</a></p>\
         </main></body></html>",
        title = html_escape(title),
        message = html_escape(message),
        color = color
    ))
}

pub(crate) async fn confirm_email(
    State(state): State<AppState>,
    Query(q): Query<EmailTokenQuery>,
) -> Response {
    let Some(token) = q.token.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            status_page("Enlace inválido", "Falta el token de confirmación.", false),
        )
            .into_response();
    };
    let hash = hash_token(token);
    let now = current_epoch_secs();
    if state.subs.confirm_email(&hash, now).is_some() {
        (
            StatusCode::OK,
            status_page(
                "Correo confirmado",
                "Tu suscripción quedó confirmada. Recibirás el resumen experimental cuando el canal esté habilitado; podés darte de baja desde cualquier correo.",
                true,
            ),
        )
            .into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            status_page(
                "Enlace inválido o vencido",
                "Este enlace ya fue usado o no corresponde a una suscripción pendiente.",
                false,
            ),
        )
            .into_response()
    }
}

pub(crate) async fn unsubscribe_email(
    State(state): State<AppState>,
    Query(q): Query<EmailTokenQuery>,
) -> Response {
    let Some(token) = q.token.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            status_page("Enlace inválido", "Falta el token de baja.", false),
        )
            .into_response();
    };
    let hash = hash_token(token);
    if state.subs.unsubscribe_email(&hash).is_some() {
        (
            StatusCode::OK,
            status_page(
                "Suscripción dada de baja",
                "Ya no recibirás correos de Ára Alert en esta dirección.",
                true,
            ),
        )
            .into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            status_page(
                "Enlace inválido",
                "No encontramos una suscripción asociada a este enlace.",
                false,
            ),
        )
            .into_response()
    }
}

pub(crate) fn email_status_fields(state: &AppState) -> (bool, usize, usize) {
    let counts = state.subs.counts();
    (email_configured(), counts.email_total, counts.email_confirmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_rejects_bad_emails() {
        assert_eq!(
            normalize_email("  Persona+Alertas@Example.COM "),
            Some("persona+alertas@example.com".into())
        );
        for bad in [
            "",
            "not-an-email",
            "a@b",
            "a@@b.com",
            "a b@example.com",
            "<script>@example.com",
            "a@example",
            "a@example..com",
        ] {
            assert!(normalize_email(bad).is_none(), "must reject {bad:?}");
        }
    }

    #[test]
    fn tokens_are_hashed_and_subscription_links_are_present() {
        let raw = "abc123token";
        let hash = hash_token(raw);
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, raw);
        let email = "vecino@example.com";
        let unsub = unsubscribe_token(email);
        assert_eq!(unsub, unsubscribe_token(&email.to_ascii_lowercase()));
        assert!(unsubscribe_url(email).contains("token="));
        let (subject, html, text) = confirmation_email(&unsubscribe_url(email));
        assert!(subject.contains("Confirmá"));
        assert!(html.contains("Confirmar suscripción"));
        assert!(text.contains("http"));
        assert!(html.contains("NO OFICIAL DMH-DINAC"));
    }

    #[test]
    fn hazard_and_level_labels_cover_core_values() {
        assert_eq!(hazard_label("severe_wind"), "Viento severo");
        assert_eq!(hazard_label("torrential_rain"), "Lluvia torrencial");
        assert_eq!(level_label("rojo"), "Alerta roja");
        assert_eq!(level_label("naranja"), "Alerta naranja");
        assert_eq!(level_label("amarillo"), "Alerta amarilla");
    }

    #[test]
    fn daily_digest_includes_unsubscribe_and_disclaimer() {
        let (subject, html, text) = build_daily_digest(
            "vecino@example.com",
            "CEN",
            "Central",
            "sin alerta",
        );
        assert!(subject.contains("Central"));
        assert!(html.contains("Darme de baja"));
        assert!(text.contains("NO OFICIAL DMH-DINAC"));
    }
}
