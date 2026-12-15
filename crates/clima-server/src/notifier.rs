//! Multi-channel alert dispatcher (Telegram Bot/Channels, PWA Web Push registry,
//! and anti-fatigue state machine with 20-minute hysteresis).

use crate::feeds::{xml_escape, PublicAlert};
use crate::subscribers::{DeliveryPrefs, PushSubscriber};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;

/// Maximum Telegram message length (API limit is 4096). Keep a small margin.
const TELEGRAM_TEXT_LIMIT: usize = 4000;

/// Upper bound of Web Push deliveries per alert dispatch (MVP back-pressure).
const PUSH_BATCH_CAP: usize = 32;

pub fn level_rank(level: &str) -> u8 {
    match level {
        "rojo" => 4,
        "naranja" => 3,
        "amarillo" => 2,
        "informativo" => 1,
        _ => 0,
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Asunción local hour for a UTC epoch (fixed UTC-3, no DST since 2024).
pub fn local_hour_asuncion(utc_sec: u64) -> u8 {
    (((utc_sec / 3_600) % 24) as u8 + 21) % 24
}

/// Quiet window check; `start == end` disables the window. Handles midnight wrap.
pub fn in_quiet_hours(start_h: u8, end_h: u8, local_hour: u8) -> bool {
    if start_h == end_h {
        return false;
    }
    if start_h < end_h {
        local_hour >= start_h && local_hour < end_h
    } else {
        local_hour >= start_h || local_hour < end_h
    }
}

/// Decide whether a subscriber accepts this alert right now.
///
/// Rules: alert rank must reach `min_level`; a non-empty hazard list must
/// contain the alert hazard; quiet hours (America/Asunción, fixed UTC-3)
/// suppress `amarillo`/`naranja` but never `rojo` (life safety).
pub fn should_deliver<P: DeliveryPrefs + ?Sized>(
    sub: &P,
    level: &str,
    hazard: &str,
    utc_sec: u64,
) -> bool {
    let rank = level_rank(level);
    if rank == 0 {
        return false;
    }
    if rank < level_rank(sub.min_level()) {
        return false;
    }
    let hazards = sub.hazards();
    if !hazards.is_empty() {
        let exact = hazards
            .iter()
            .any(|h| h.eq_ignore_ascii_case(hazard.trim()));
        // A compound storm is both wind and rain: keep the user's choice meaningful.
        let compound = hazard == "compound"
            && hazards
                .iter()
                .any(|h| h == "severe_wind" || h == "torrential_rain");
        if !exact && !compound {
            return false;
        }
    }
    if rank >= 4 {
        return true;
    }
    if sub.muted_until_sec() > utc_sec {
        return false;
    }
    let (start, end) = sub.quiet_hours();
    !in_quiet_hours(start, end, local_hour_asuncion(utc_sec))
}

fn truncate_chars(input: &str, max: usize) -> String {
    if input.chars().count() <= max {
        return input.to_string();
    }
    let mut out: String = input.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[derive(Debug, Clone, Default)]
pub struct DigestState {
    pub last_sent_sec: u64,
    pub max_rank: u8,
    pub alert_ids: Vec<String>,
    pub day: String,
    pub count: u8,
}

/// Per-chat notification gate: a chat only receives a digest on a new event or
/// an escalation. Persistent alerts are not re-sent every cycle.
#[derive(Debug, Default)]
pub struct DigestGate {
    pub by_chat: BTreeMap<String, DigestState>,
}

impl DigestGate {
    pub fn allow(
        &mut self,
        chat: &str,
        alerts: &[&PublicAlert],
        now: u64,
        min_gap_sec: u64,
        max_per_day: u8,
    ) -> bool {
        if alerts.is_empty() {
            return false;
        }
        let rank = alerts
            .iter()
            .map(|alert| level_rank(&alert.level))
            .max()
            .unwrap_or(0);
        let day = ((now as i64 - 10_800).div_euclid(86_400)).to_string();
        let mut ids: Vec<String> = alerts.iter().map(|alert| alert.alert_id.clone()).collect();
        ids.sort();
        ids.dedup();

        let state = self.by_chat.entry(chat.to_string()).or_default();
        if state.day != day {
            *state = DigestState {
                day,
                ..DigestState::default()
            };
        }
        let elapsed = now.saturating_sub(state.last_sent_sec);
        let first = state.last_sent_sec == 0;
        let escalated = rank > state.max_rank;
        let new_ids = ids.iter().any(|id| !state.alert_ids.contains(id));
        let quiet_repeat = !first && !escalated && !new_ids;
        if quiet_repeat {
            return false;
        }
        // New areas respect a small anti-spam gap; escalations and rojo bypass it.
        if first {
            // Always allow the first digest of the day.
        } else if !escalated && rank < 4 && elapsed < min_gap_sec {
            return false;
        }
        if state.count >= max_per_day && rank < 4 {
            return false;
        }
        state.last_sent_sec = now;
        state.max_rank = state.max_rank.max(rank);
        state.alert_ids = ids;
        state.count = state.count.saturating_add(1);
        true
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeptAlertState {
    pub level: String,
    pub last_notified_sec: u64,
}

#[derive(Debug, Default)]
pub struct AlertStateTracker {
    pub by_dept: BTreeMap<String, DeptAlertState>,
}

impl AlertStateTracker {
    /// Returns true only on new threshold entry (>= amarillo), severity escalation,
    /// or sustained alert after 30 minutes (1800s). Enforces 20-minute hysteresis.
    pub fn should_notify(&mut self, dept_id: &str, level: &str, now_sec: u64) -> bool {
        let new_rank = level_rank(level);
        if new_rank < 2 {
            return false;
        }
        if let Some(prev) = self.by_dept.get(dept_id) {
            let prev_rank = level_rank(&prev.level);
            let elapsed = now_sec.saturating_sub(prev.last_notified_sec);
            if new_rank > prev_rank {
                self.by_dept.insert(
                    dept_id.to_string(),
                    DeptAlertState {
                        level: level.to_string(),
                        last_notified_sec: now_sec,
                    },
                );
                return true;
            }
            if elapsed >= 1800 {
                self.by_dept.insert(
                    dept_id.to_string(),
                    DeptAlertState {
                        level: level.to_string(),
                        last_notified_sec: now_sec,
                    },
                );
                return true;
            }
            return false;
        }

        self.by_dept.insert(
            dept_id.to_string(),
            DeptAlertState {
                level: level.to_string(),
                last_notified_sec: now_sec,
            },
        );
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushSubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebPushSubscription {
    pub endpoint: String,
    pub keys: PushSubscriptionKeys,
}

#[derive(Debug, Clone, Serialize)]
pub struct VapidPublicRes {
    pub configured: bool,
    pub public_key: Option<String>,
    pub shadow_mode: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelsStatus {
    pub shadow_mode: bool,
    pub cap_cell_broadcast_ready: bool,
    pub telegram_configured: bool,
    pub web_push_vapid_configured: bool,
    pub web_push_subscribers_session: usize,
    pub push_total: usize,
    pub telegram_total: usize,
    pub email_configured: bool,
    pub email_total: usize,
    pub email_confirmed: usize,
    pub last_dispatch_utc: Option<String>,
    pub tracked_departments: BTreeMap<String, DeptAlertState>,
}

fn sentence_bullets(text: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = text
        .split(['.', ';', '\n'])
        .map(str::trim)
        .filter(|part| part.chars().count() >= 4)
        .take(max)
        .map(|part| format!("• {}", xml_escape(part)))
        .collect();
    if out.is_empty() && !text.trim().is_empty() {
        out.push(format!("• {}", xml_escape(text.trim())));
    }
    out
}

pub fn build_telegram_payload(alert: &PublicAlert, chat_id: &str) -> serde_json::Value {
    let badge = match alert.level.as_str() {
        "rojo" => "🔴 ALERTA ROJA",
        "naranja" => "🟠 ALERTA NARANJA",
        "amarillo" => "🟡 ALERTA AMARILLA",
        _ => "ℹ️ AVISO",
    };
    let actions = sentence_bullets(&alert.impact_action, 3).join("\n");
    let text = format!(
        "<b>{badge}</b>\n<i>{dept} · {hazard}</i>\n\n\
         <b>Dónde y cuándo</b>\n• Hasta {until}\n\n\
         <b>Qué pasa</b>\n• {what}\n\n\
         <b>Qué hacer</b>\n{actions}\n\n\
         <b>Por qué</b>\n• {why}\n\n\
         <i>Experimental</i>",
        dept = xml_escape(&alert.area.dept_name),
        hazard = hazard_label(&alert.hazard),
        until = short_local(&alert.valid_to_utc),
        what = xml_escape(&alert.message.es),
        why = xml_escape(&alert.why),
    );
    let text = truncate_chars(&text, TELEGRAM_TEXT_LIMIT);
    let cb_confirm = format!("rep:{}:{}", alert.area.dept_id, alert.hazard);
    let cb_clear = format!("ok:{}", alert.area.dept_id);
    let map_url = format!("https://www.ara-alert.com/?dept={}", alert.area.dept_id);

    serde_json::json!({
        "chat_id": chat_id,
        "text": text,
        "parse_mode": "HTML",
        "disable_web_page_preview": true,
        "reply_markup": {
            "inline_keyboard": [
                [
                    { "text": "✅ Confirmo aquí", "callback_data": cb_confirm },
                    { "text": "🌤 Todo tranquilo", "callback_data": cb_clear }
                ],
                [
                    { "text": "🗺 Abrir mapa en vivo", "url": map_url }
                ]
            ]
        }
    })
}

fn short_local(iso: &str) -> String {
    let hhmm = iso.get(11..16).unwrap_or("");
    let mut parts = hhmm.split(':');
    let hour = parts.next().and_then(|v| v.parse::<i32>().ok());
    let minute = parts.next().and_then(|v| v.parse::<i32>().ok());
    match (hour, minute) {
        (Some(h), Some(m)) => {
            // Paraguay is fixed UTC-3 (no DST since 2024).
            let total = (h * 60 + m - 180).rem_euclid(24 * 60);
            format!("{:02}:{:02} Hs", total / 60, total % 60)
        }
        _ => iso.to_string(),
    }
}

fn hazard_label(hazard: &str) -> &'static str {
    match hazard {
        "severe_wind" => "viento severo",
        "torrential_rain" => "lluvia torrencial",
        "compound" => "tormenta",
        "hail" => "granizo",
        "flash_flood" => "raudal",
        _ => "tiempo severo",
    }
}

/// One message per chat and cycle: a digest of every alert that passed the
/// hysteresis filter, instead of one message per department.
#[cfg(test)]
pub fn build_telegram_digest(alerts: &[&PublicAlert], chat_id: &str) -> serde_json::Value {
    build_telegram_digest_ctx(alerts, chat_id, None, 0, "es")
}

/// `audience_tip` is a short action tailored to the subscriber profile;
/// `social` is the number of nearby citizen reports.
pub fn build_telegram_digest_ctx(
    alerts: &[&PublicAlert],
    chat_id: &str,
    audience_tip: Option<&str>,
    social: usize,
    lang: &str,
) -> serde_json::Value {
    let mut sorted = alerts.to_vec();
    sorted.sort_by_key(|alert| std::cmp::Reverse(level_rank(&alert.level)));
    let top = sorted.first().copied();
    let badge = match top.map(|a| a.level.as_str()).unwrap_or("") {
        "rojo" => "🔴 ALERTA ROJA",
        "naranja" => "🟠 ALERTA NARANJA",
        "amarillo" => "🟡 ALERTA AMARILLA",
        _ => "ℹ️ AVISO",
    };

    let subtitle = if sorted.len() == 1 {
        let alert = sorted[0];
        format!(
            "{} · {}",
            xml_escape(&alert.area.dept_name),
            hazard_label(&alert.hazard)
        )
    } else {
        format!("{} zonas con aviso", sorted.len())
    };
    let mut lines = vec![format!("<b>{badge}</b>"), format!("<i>{subtitle}</i>")];

    lines.push(String::new());
    lines.push("<b>Dónde y cuándo</b>".into());
    for alert in sorted.iter().take(6) {
        lines.push(format!(
            "• <b>{}</b> — {} · hasta {}",
            xml_escape(&alert.area.dept_name),
            hazard_label(&alert.hazard),
            short_local(&alert.valid_to_utc)
        ));
    }
    if sorted.len() > 6 {
        lines.push(format!("• … y {} zona(s) más", sorted.len() - 6));
    }

    if sorted.len() == 1 {
        lines.push(String::new());
        lines.push("<b>Qué pasa</b>".into());
        let text = if lang == "gn" {
            &sorted[0].message.gn
        } else {
            &sorted[0].message.es
        };
        lines.push(format!("• {}", xml_escape(text)));
    }

    if let Some(alert) = top {
        lines.push(String::new());
        lines.push("<b>Qué hacer</b>".into());
        lines.extend(sentence_bullets(&alert.impact_action, 3));
        if let Some(tip) = audience_tip.filter(|tip| !tip.trim().is_empty()) {
            lines.push(format!("• {}", xml_escape(tip)));
        }
        lines.push(String::new());
        lines.push("<b>Por qué</b>".into());
        lines.push(format!("• {}", xml_escape(&alert.why)));
        if social > 0 {
            lines.push(format!("• {social} reporte(s) de vecinos"));
        }
    }
    lines.push(String::new());
    lines.push("<i>Experimental</i>".into());
    let text = truncate_chars(&lines.join("\n"), TELEGRAM_TEXT_LIMIT);

    let mut keyboard = Vec::new();
    if let Some(alert) = top {
        let map_url = format!(
            "https://www.ara-alert.com/?dept={}&layer={}",
            alert.area.dept_id, alert.hazard
        );
        keyboard.push(vec![serde_json::json!({
            "text": "🗺 Abrir mapa",
            "url": map_url
        })]);
        keyboard.push(vec![
            serde_json::json!({
                "text": "✅ Confirmo",
                "callback_data": format!("rep:{}:{}", alert.area.dept_id, alert.hazard)
            }),
            serde_json::json!({
                "text": "🌤 Tranquilo",
                "callback_data": format!("ok:{}", alert.area.dept_id)
            }),
        ]);
        keyboard.push(vec![
            serde_json::json!({
                "text": "📤 Compartir",
                "url": share_url(&alert.area.dept_id)
            }),
            serde_json::json!({
                "text": "🔕 Pausar 24 h",
                "callback_data": "menu:snooze"
            }),
        ]);
    }
    keyboard.push(vec![serde_json::json!({
        "text": "⚙️ Ajustes",
        "callback_data": "menu:start"
    })]);

    serde_json::json!({
        "chat_id": chat_id,
        "text": text,
        "parse_mode": "HTML",
        "disable_web_page_preview": true,
        "reply_markup": { "inline_keyboard": keyboard }
    })
}

/// Send a single digest for a chat. Honours the kill switch.
pub async fn dispatch_telegram_digest(chat_id: &str, alerts: &[&PublicAlert]) -> bool {
    dispatch_telegram_digest_ctx(chat_id, alerts, None, 0, "es").await
}

pub async fn dispatch_telegram_digest_ctx(
    chat_id: &str,
    alerts: &[&PublicAlert],
    audience_tip: Option<&str>,
    social: usize,
    lang: &str,
) -> bool {
    if crate::runtime::kill_switch_active() || alerts.is_empty() || chat_id.trim().is_empty() {
        return false;
    }
    let body = build_telegram_digest_ctx(alerts, chat_id.trim(), audience_tip, social, lang);
    post_telegram_method("sendMessage", &body).await
}

/// Compact menu used by `/start`: one generic message, the user chooses.
#[cfg(test)]
pub fn start_reply_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [{ "text": "📍 Elegir departamento", "callback_data": "menu:dept" }],
            [{ "text": "🔔 Solo naranja/rojo", "callback_data": "menu:level:naranja" }],
            [{ "text": "🌙 Silencio 23–06", "callback_data": "menu:quiet" }],
            [{ "text": "ℹ️ Mi estado", "callback_data": "menu:status" }]
        ]
    })
}

pub fn parse_telegram_callback(data: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = data.trim().split(':').collect();
    if parts.len() >= 3 && parts[0] == "rep" {
        let dept = parts[1].to_ascii_uppercase();
        let hazard = match parts[2] {
            "severe_wind" => "viento_fuerte",
            "torrential_rain" => "raudal",
            "compound" => "tormenta",
            other => other,
        };
        return Some((
            dept,
            hazard.to_string(),
            "Confirmación ciudadana vía Telegram Bot".to_string(),
        ));
    }
    None
}

/// Parsed bot command. Departments are already validated (unknown => `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelegramCommand {
    Start(Option<String>),
    Zone(Option<String>),
    Silence(u8, u8),
    Stop,
    Status,
    Now,
    History,
    Share,
    Snooze(u32),
    Help,
}

fn parse_dept_arg(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    let stripped = raw
        .strip_prefix("dept_")
        .or_else(|| raw.strip_prefix("dept:"))
        .unwrap_or(raw);
    crate::subscribers::normalize_dept(stripped)
}

/// Minimal Telegram command parser (`/cmd@BotName args` supported).
pub fn parse_telegram_command(text: &str) -> TelegramCommand {
    let mut parts = text.split_whitespace();
    let Some(head) = parts.next() else {
        return TelegramCommand::Help;
    };
    let cmd = head.split('@').next().unwrap_or(head).to_ascii_lowercase();
    match cmd.as_str() {
        "/start" => TelegramCommand::Start(parse_dept_arg(parts.next())),
        "/zona" | "/departamento" | "/dept" => TelegramCommand::Zone(parse_dept_arg(parts.next())),
        "/silencio" | "/quiet" => {
            let start = parts.next().and_then(|s| s.parse::<u8>().ok());
            let end = parts.next().and_then(|s| s.parse::<u8>().ok());
            match (start, end) {
                (Some(a), Some(b)) if a < 24 && b < 24 => TelegramCommand::Silence(a, b),
                _ => TelegramCommand::Help,
            }
        }
        "/stop" | "/baja" => TelegramCommand::Stop,
        "/estado" | "/status" => TelegramCommand::Status,
        "/ahora" | "/now" => TelegramCommand::Now,
        "/historial" | "/history" => TelegramCommand::History,
        "/compartir" | "/share" => TelegramCommand::Share,
        "/pausa" | "/snooze" => {
            let hours = parts
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(24)
                .clamp(1, 72);
            TelegramCommand::Snooze(hours)
        }
        _ => TelegramCommand::Help,
    }
}

/// Inline keyboard with every canonical Paraguayan department.
pub fn departments_reply_markup() -> serde_json::Value {
    let buttons: Vec<serde_json::Value> = crate::subscribers::DEPT_LABELS
        .iter()
        .map(|(id, label)| {
            serde_json::json!({
                "text": label,
                "callback_data": format!("dept:{id}")
            })
        })
        .collect();
    let rows: Vec<Vec<serde_json::Value>> = buttons.chunks(3).map(|c| c.to_vec()).collect();
    serde_json::json!({ "inline_keyboard": rows })
}

fn telegram_token() -> Option<String> {
    std::env::var("TELEGRAM_BOT_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn split_channels(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Telegram broadcast targets. In shadow mode only `TELEGRAM_SHADOW_CHAT_ID`.
/// Outside shadow mode: `TELEGRAM_CHANNELS` (comma-separated) + legacy
/// `TELEGRAM_CHAT_ID`, falling back to the shadow chat when nothing is set.
pub fn configured_telegram_chats() -> Vec<String> {
    let shadow_chat = std::env::var("TELEGRAM_SHADOW_CHAT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut chats: Vec<String> = Vec::new();
    if crate::runtime::shadow_mode() {
        chats.extend(shadow_chat);
    } else {
        if let Ok(raw) = std::env::var("TELEGRAM_CHANNELS") {
            chats.extend(split_channels(&raw));
        }
        if let Ok(legacy) = std::env::var("TELEGRAM_CHAT_ID") {
            chats.extend(split_channels(&legacy));
        }
        if chats.is_empty() {
            chats.extend(shadow_chat);
        }
    }

    let mut seen = HashSet::new();
    chats.retain(|chat| seen.insert(chat.clone()));
    chats
}

fn push_shadow_allowed() -> bool {
    std::env::var("ARA_PUSH_SHADOW")
        .ok()
        .map(|v| crate::runtime::parse_bool(&v))
        .unwrap_or(false)
}

async fn post_telegram_method(method: &str, body: &serde_json::Value) -> bool {
    let Some(token) = telegram_token() else {
        return false;
    };
    let url = format!("https://api.telegram.org/bot{token}/{method}");
    let res = crate::http::client()
        .post(&url)
        .timeout(std::time::Duration::from_secs(6))
        .json(body)
        .send()
        .await;
    matches!(res, Ok(r) if r.status().is_success())
}

async fn send_alert_message(alert: &PublicAlert, chat_id: &str) -> bool {
    let body = build_telegram_payload(alert, chat_id);
    post_telegram_method("sendMessage", &body).await
}

/// Send an alert to a single chat. Honours the kill switch.
pub async fn dispatch_telegram_to(alert: &PublicAlert, chat_id: &str) -> bool {
    if crate::runtime::kill_switch_active() {
        return false;
    }
    if chat_id.trim().is_empty() {
        return false;
    }
    send_alert_message(alert, chat_id.trim()).await
}

/// Broadcast an alert to all configured chats. Returns the number sent.
#[allow(dead_code)] // kept for external callers / future scheduler variants
pub async fn dispatch_telegram_if_configured(alert: &PublicAlert) -> usize {
    if crate::runtime::kill_switch_active() {
        return 0;
    }
    let mut sent = 0;
    for chat in configured_telegram_chats() {
        if dispatch_telegram_to(alert, &chat).await {
            sent += 1;
        }
    }
    sent
}

/// Send plain text (optionally with an inline keyboard) to a chat.
pub async fn send_telegram_text(
    chat_id: &str,
    text: &str,
    reply_markup: Option<serde_json::Value>,
) -> bool {
    let mut body = serde_json::json!({
        "chat_id": chat_id,
        "text": truncate_chars(text, TELEGRAM_TEXT_LIMIT),
        "parse_mode": "HTML",
        "disable_web_page_preview": true,
    });
    if let Some(markup) = reply_markup {
        body["reply_markup"] = markup;
    }
    post_telegram_method("sendMessage", &body).await
}

/// Edit an existing bot message (keeps the conversation clean).
pub async fn edit_telegram_text(
    chat_id: &str,
    message_id: i64,
    text: &str,
    reply_markup: Option<serde_json::Value>,
) -> bool {
    let mut body = serde_json::json!({
        "chat_id": chat_id,
        "message_id": message_id,
        "text": truncate_chars(text, TELEGRAM_TEXT_LIMIT),
        "parse_mode": "HTML",
        "disable_web_page_preview": true,
    });
    if let Some(markup) = reply_markup {
        body["reply_markup"] = markup;
    }
    post_telegram_method("editMessageText", &body).await
}

pub fn share_url(dept_id: &str) -> String {
    let target = format!("https://www.ara-alert.com/?dept={dept_id}");
    format!(
        "https://t.me/share/url?url={}&text={}",
        urlencode(&target),
        urlencode("Mirá el nowcast de Ára Alert")
    )
}

fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Acknowledge a callback query (stops the client spinner).
pub async fn answer_telegram_callback(callback_id: &str, text: &str) -> bool {
    let body = serde_json::json!({ "callback_query_id": callback_id, "text": text });
    post_telegram_method("answerCallbackQuery", &body).await
}

fn build_push_payload(alert: &PublicAlert) -> serde_json::Value {
    serde_json::json!({
        "title": format!("Ára Alert · {} ({})", alert.area.dept_name, alert.level.to_ascii_uppercase()),
        "body": format!("{} {}", alert.message.es, alert.impact_action),
        "tag": format!("ara-{}-{}", alert.area.dept_id, alert.hazard),
        "url": format!("/?dept={}", alert.area.dept_id),
        "renotify": alert.level == "rojo" || alert.level == "naranja",
    })
}

fn push_worker_path() -> String {
    std::env::var("ARA_PUSH_WORKER").unwrap_or_else(|_| "scripts/push_worker.mjs".into())
}

fn vapid_configured() -> bool {
    let pub_key = std::env::var("VAPID_PUBLIC_KEY").unwrap_or_default();
    let priv_key = std::env::var("VAPID_PRIVATE_KEY").unwrap_or_default();
    !pub_key.trim().is_empty() && !priv_key.trim().is_empty()
}

/// Run `scripts/push_worker.mjs` for one subscription.
/// Returns `(sent, gone)` where `gone` marks an expired endpoint.
async fn send_web_push(
    worker_path: &str,
    payload: &serde_json::Value,
    sub: &WebPushSubscription,
) -> (bool, bool) {
    let stdin_json = serde_json::json!({
        "subscription": sub,
        "payload": payload,
    })
    .to_string();

    let mut child = match Command::new("node")
        .arg(worker_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return (false, false),
    };

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(stdin_json.as_bytes()).await;
    }

    let mut sent = false;
    let mut gone = false;
    if let Ok(out) = child.wait_with_output().await {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            if v.get("ok").and_then(|x| x.as_bool()) == Some(true) {
                sent = true;
            }
            if v.get("gone").and_then(|x| x.as_bool()) == Some(true) {
                gone = true;
            }
        }
    }
    (sent, gone)
}

/// Legacy dispatcher: sends to an in-memory list, pruning expired endpoints.
/// Web Push is disabled in shadow mode unless `ARA_PUSH_SHADOW=1`.
#[allow(dead_code)] // legacy in-memory path, persisted dispatch uses `dispatch_web_push_filtered`
pub async fn dispatch_web_push_if_configured(
    alert: &PublicAlert,
    subs: &mut Vec<WebPushSubscription>,
) -> usize {
    if crate::runtime::kill_switch_active() {
        return 0;
    }
    if crate::runtime::shadow_mode() && !push_shadow_allowed() {
        return 0;
    }
    if !vapid_configured() || subs.is_empty() {
        return 0;
    }
    let worker_path = push_worker_path();
    let push_payload = build_push_payload(alert);

    let mut sent = 0usize;
    let mut keep = Vec::with_capacity(subs.len());
    let mut targets: Vec<WebPushSubscription> = Vec::new();
    for (index, sub) in std::mem::take(subs).into_iter().enumerate() {
        if index < PUSH_BATCH_CAP {
            targets.push(sub);
        } else {
            // Deferred to the next dispatch to bound process spawning.
            keep.push(sub);
        }
    }

    for sub in targets.drain(..) {
        let (ok, gone) = send_web_push(&worker_path, &push_payload, &sub).await;
        if ok {
            sent += 1;
        }
        if !gone {
            keep.push(sub);
        }
    }

    *subs = keep;
    sent
}

/// Dispatch to persisted subscribers that accept this alert right now.
/// Returns `(sent_count, gone_endpoints)` so the caller can prune the store.
pub async fn dispatch_web_push_filtered(
    alert: &PublicAlert,
    subs: &[PushSubscriber],
) -> (usize, Vec<String>) {
    if crate::runtime::kill_switch_active() {
        return (0, Vec::new());
    }
    if crate::runtime::shadow_mode() && !push_shadow_allowed() {
        return (0, Vec::new());
    }
    if !vapid_configured() || subs.is_empty() {
        return (0, Vec::new());
    }

    let worker_path = push_worker_path();
    let push_payload = build_push_payload(alert);
    let now = now_secs();
    let mut seen = HashSet::new();
    let targets: Vec<&PushSubscriber> = subs
        .iter()
        .filter(|sub| sub.dept_id.eq_ignore_ascii_case(&alert.area.dept_id))
        .filter(|sub| should_deliver(*sub, &alert.level, &alert.hazard, now))
        .filter(|sub| seen.insert(sub.endpoint.clone()))
        .take(PUSH_BATCH_CAP)
        .collect();

    let mut sent = 0usize;
    let mut gone = Vec::new();
    for sub in targets {
        let (ok, is_gone) = send_web_push(&worker_path, &push_payload, &sub.as_web_push()).await;
        if ok {
            sent += 1;
        }
        if is_gone {
            gone.push(sub.endpoint.clone());
        }
    }
    (sent, gone)
}

/// Explicit admin test delivery. Bypasses channel lists and shadow routing on
/// purpose: it only ever targets the chat/endpoint the operator names.
pub async fn dispatch_test_alert(
    alert: &PublicAlert,
    telegram_chat: Option<&str>,
    push_sub: Option<&PushSubscriber>,
) -> (usize, usize) {
    let mut telegram_sent = 0;
    if let Some(chat) = telegram_chat.map(str::trim).filter(|c| !c.is_empty()) {
        if send_alert_message(alert, chat).await {
            telegram_sent = 1;
        }
    }

    let mut push_sent = 0;
    if let Some(sub) = push_sub {
        if vapid_configured() {
            let push_payload = build_push_payload(alert);
            let (ok, _gone) =
                send_web_push(&push_worker_path(), &push_payload, &sub.as_web_push()).await;
            if ok {
                push_sent = 1;
            }
        }
    }
    (telegram_sent, push_sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feeds::{AlertArea, AlertMessage};
    use crate::subscribers::TelegramSubscriber;

    fn sample_alert(level: &str) -> PublicAlert {
        use clima_core::{assess_impacts, CivilProtectionLevel, HazardSeverity};
        let peak = match level {
            "rojo" => 90u8,
            "naranja" => 75,
            "amarillo" => 60,
            _ => 40,
        };
        let impact = assess_impacts("severe_wind", peak, 10, 5);
        let severity = HazardSeverity::from_peak_pct(peak);
        let action = CivilProtectionLevel::from_impact(impact.level);
        PublicAlert {
            alert_id: "ara-20261211T2000Z-cen001".into(),
            issued_at_utc: "2026-12-11T20:00:00Z".into(),
            valid_from_utc: "2026-12-11T20:00:00Z".into(),
            valid_to_utc: "2026-12-11T23:00:00Z".into(),
            level: action.as_str().into(),
            hazard: "severe_wind".into(),
            hazard_severity: severity.as_str().into(),
            civil_protection_level: action.as_str().into(),
            impact,
            sectoral_impacts: crate::feeds::build_sectoral_impacts(0, 0, 0, 0, 0, "low", 0.0, 0.0),
            hazard_index: peak,
            probability_calibrated: None,
            affected_area_fraction: 1.0,
            area: AlertArea {
                dept_id: "CEN".into(),
                dept_name: "Central".into(),
                lon: -57.5,
                lat: -25.45,
            },
            triggers: vec!["wind_gust_proxy>=85%".into(), "nowcast_window=+0h".into()],
            sources: vec!["nwp:test".into(), "goes19:abi_glm".into()],
            confidence: "medium".into(),
            impact_action: "Asegurá objetos sueltos.".into(),
            why: "GFS + GOES-19".into(),
            shadow: true,
            cap_url: "https://www.ara-alert.com/api/alerts.cap.xml".into(),
            message: AlertMessage {
                es: "Alerta prueba".into(),
                gn: "Techaukaha".into(),
                en: "Test alert".into(),
            },
        }
    }

    fn subscriber(min_level: &str, hazards: Vec<String>, quiet: (u8, u8)) -> TelegramSubscriber {
        let mut sub = TelegramSubscriber::defaults(1, "CEN".into(), 0);
        sub.min_level = min_level.into();
        sub.hazards = hazards;
        sub.quiet_start_h = quiet.0;
        sub.quiet_end_h = quiet.1;
        sub
    }

    #[test]
    fn tracker_deduplicates_and_escalates() {
        let mut t = AlertStateTracker::default();
        assert!(!t.should_notify("CEN", "informativo", 1000));
        assert!(t.should_notify("CEN", "amarillo", 1000));
        assert!(!t.should_notify("CEN", "amarillo", 1300)); // suppressed within 30m
        assert!(t.should_notify("CEN", "naranja", 1300)); // escalation allowed immediately
        assert!(t.should_notify("CEN", "naranja", 3200)); // re-notify after 30m
    }

    #[test]
    fn telegram_payload_and_callback_parse() {
        let a = sample_alert("rojo");
        let p = build_telegram_payload(&a, "-100123");
        assert_eq!(p["chat_id"], "-100123");
        let parsed = parse_telegram_callback("rep:CEN:severe_wind").unwrap();
        assert_eq!(parsed.0, "CEN");
        assert_eq!(parsed.1, "viento_fuerte");
    }

    #[test]
    fn telegram_payload_is_truncated_below_api_limit() {
        let mut a = sample_alert("rojo");
        a.message.es = "x".repeat(10_000);
        let p = build_telegram_payload(&a, "1");
        let text = p["text"].as_str().unwrap();
        assert!(text.chars().count() <= TELEGRAM_TEXT_LIMIT);
        assert!(text.chars().count() < 4096);
    }

    #[test]
    fn quiet_hours_cross_midnight() {
        assert!(in_quiet_hours(23, 6, 23));
        assert!(in_quiet_hours(23, 6, 0));
        assert!(in_quiet_hours(23, 6, 5));
        assert!(!in_quiet_hours(23, 6, 6));
        assert!(!in_quiet_hours(23, 6, 12));
        assert!(in_quiet_hours(13, 15, 14));
        assert!(!in_quiet_hours(13, 15, 15));
        assert!(
            !in_quiet_hours(8, 8, 8),
            "empty window disables quiet hours"
        );
    }

    #[test]
    fn asuncion_local_hour_offset() {
        assert_eq!(local_hour_asuncion(2 * 3600), 23);
        assert_eq!(local_hour_asuncion(9 * 3600), 6);
        assert_eq!(local_hour_asuncion(15 * 3600), 12);
        assert_eq!(local_hour_asuncion(3 * 3600 + 1800), 0);
    }

    #[test]
    fn level_rank_is_ordered() {
        assert!(level_rank("rojo") > level_rank("naranja"));
        assert!(level_rank("naranja") > level_rank("amarillo"));
        assert!(level_rank("amarillo") > level_rank("informativo"));
        assert_eq!(level_rank("desconocido"), 0);
    }

    #[test]
    fn should_deliver_respects_level_hazard_and_quiet() {
        let noon_utc = 15 * 3600; // 12:00 Asunción
        let night_utc = 2 * 3600; // 23:00 Asunción

        let amarillo = subscriber("amarillo", vec!["severe_wind".into()], (23, 6));
        assert!(should_deliver(
            &amarillo,
            "amarillo",
            "severe_wind",
            noon_utc
        ));
        assert!(!should_deliver(
            &amarillo,
            "informativo",
            "severe_wind",
            noon_utc
        ));
        assert!(!should_deliver(&amarillo, "amarillo", "hail", noon_utc));

        // Compound storms match either wind or rain preferences.
        assert!(should_deliver(&amarillo, "amarillo", "compound", noon_utc));
        let rain = subscriber("amarillo", vec!["torrential_rain".into()], (23, 6));
        assert!(should_deliver(&rain, "amarillo", "compound", noon_utc));
        let hail = subscriber("amarillo", vec!["hail".into()], (23, 6));
        assert!(!should_deliver(&hail, "amarillo", "compound", noon_utc));

        let naranja = subscriber("naranja", vec!["severe_wind".into()], (23, 6));
        assert!(!should_deliver(
            &naranja,
            "amarillo",
            "severe_wind",
            noon_utc
        ));
        assert!(should_deliver(&naranja, "naranja", "severe_wind", noon_utc));

        let all_hazards = subscriber("amarillo", vec![], (23, 6));
        assert!(should_deliver(&all_hazards, "amarillo", "hail", noon_utc));

        assert!(!should_deliver(
            &amarillo,
            "amarillo",
            "severe_wind",
            night_utc
        ));
        assert!(!should_deliver(
            &naranja,
            "naranja",
            "severe_wind",
            night_utc
        ));
        assert!(should_deliver(&naranja, "rojo", "severe_wind", night_utc));
    }

    #[test]
    fn command_parser_handles_arguments() {
        assert_eq!(
            parse_telegram_command("/start dept_CEN"),
            TelegramCommand::Start(Some("CEN".into()))
        );
        assert_eq!(
            parse_telegram_command("/start@AraAlertBot apy"),
            TelegramCommand::Start(Some("APY".into()))
        );
        assert_eq!(
            parse_telegram_command("/start"),
            TelegramCommand::Start(None)
        );
        assert_eq!(
            parse_telegram_command("/zona ITA"),
            TelegramCommand::Zone(Some("ITA".into()))
        );
        assert_eq!(
            parse_telegram_command("/zona XYZ"),
            TelegramCommand::Zone(None)
        );
        assert_eq!(
            parse_telegram_command("/silencio 22 7"),
            TelegramCommand::Silence(22, 7)
        );
        assert_eq!(
            parse_telegram_command("/silencio 99 7"),
            TelegramCommand::Help
        );
        assert_eq!(parse_telegram_command("/stop"), TelegramCommand::Stop);
        assert_eq!(parse_telegram_command("/estado"), TelegramCommand::Status);
        assert_eq!(parse_telegram_command("hola"), TelegramCommand::Help);
    }

    #[test]
    fn department_keyboard_uses_canonical_ids() {
        let kb = departments_reply_markup();
        let rows = kb["inline_keyboard"].as_array().unwrap();
        let flat: Vec<&serde_json::Value> =
            rows.iter().flat_map(|r| r.as_array().unwrap()).collect();
        assert_eq!(flat.len(), 18);
        assert!(flat.iter().any(|b| b["callback_data"] == "dept:APY"));
        assert!(flat.iter().any(|b| b["callback_data"] == "dept:APA"));
    }

    #[test]
    fn digest_aggregates_departments_in_one_message() {
        let a = sample_alert("amarillo");
        let mut b = sample_alert("naranja");
        b.alert_id = "ara-20261211T2000Z-ita001".into();
        b.area.dept_id = "ITA".into();
        b.area.dept_name = "Itapúa".into();
        b.hazard = "torrential_rain".into();
        let payload = build_telegram_digest(&[&a, &b], "-100123");
        let text = payload["text"].as_str().unwrap();
        assert!(text.contains("2 zonas con aviso"));
        assert!(text.contains("Central"));
        assert!(text.contains("Itapúa"));
        assert!(text.contains("lluvia torrencial"));
        assert_eq!(payload["chat_id"], "-100123");
    }

    #[test]
    fn start_menu_offers_generic_choices() {
        let menu = start_reply_markup();
        let raw = menu.to_string();
        assert!(raw.contains("menu:dept"));
        assert!(raw.contains("menu:level:naranja"));
        assert!(raw.contains("menu:quiet"));
        assert!(raw.contains("menu:status"));
    }

    #[test]
    fn local_time_is_utc_minus_three() {
        assert_eq!(short_local("2026-12-11T23:00:00Z"), "20:00 Hs");
        assert_eq!(short_local("2026-12-12T02:30:00Z"), "23:30 Hs");
        assert_eq!(short_local("2026-12-12T03:00:00Z"), "00:00 Hs");
    }

    #[test]
    fn digest_gate_sends_first_and_escalation_only() {
        let mut gate = DigestGate::default();
        let amarillo = sample_alert("amarillo");
        let mut naranja = sample_alert("naranja");
        naranja.alert_id = "ara-20261211T2100Z-cen002".into();

        assert!(gate.allow("-1", &[&amarillo], 1_000, 1_800, 4));
        // Same alert in the next cycle: no new message.
        assert!(!gate.allow("-1", &[&amarillo], 1_600, 1_800, 4));
        // Escalation is immediate, even inside the anti-spam gap.
        assert!(gate.allow("-1", &[&naranja], 1_700, 1_800, 4));
        // Sustained naranja: still quiet.
        assert!(!gate.allow("-1", &[&naranja], 5_000, 1_800, 4));
    }

    #[test]
    fn digest_gate_respects_daily_cap() {
        let mut gate = DigestGate::default();
        let alert = sample_alert("amarillo");
        let mut now = 0u64;
        for i in 0..4 {
            let mut a = alert.clone();
            a.alert_id = format!("a{i}");
            now += 1_801;
            assert!(gate.allow("c", &[&a], now, 1_800, 4));
        }
        let mut extra = alert.clone();
        extra.alert_id = "extra".into();
        now += 1_801;
        assert!(!gate.allow("c", &[&extra], now, 1_800, 4));
    }
}
