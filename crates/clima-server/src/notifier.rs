//! Multi-channel alert dispatcher (Telegram Bot/Channels, PWA Web Push registry,
//! and anti-fatigue state machine with 20-minute hysteresis).

use crate::feeds::{xml_escape, PublicAlert};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio::process::Command;

fn level_rank(level: &str) -> u8 {
    match level {
        "rojo" => 4,
        "naranja" => 3,
        "amarillo" => 2,
        "informativo" => 1,
        _ => 0,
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
    pub tracked_departments: BTreeMap<String, DeptAlertState>,
}

pub fn build_telegram_payload(alert: &PublicAlert, chat_id: &str) -> serde_json::Value {
    let badge = match alert.level.as_str() {
        "rojo" => "🔴 ALERTA ROJA",
        "naranja" => "🟠 ALERTA NARANJA",
        "amarillo" => "🟡 ALERTA AMARILLA",
        _ => "ℹ️ AVISO",
    };
    let text = format!(
        "<b>{badge} · {}</b>\n\n{}\n\n<b>Acción:</b> {}\n<b>Evidencia:</b> {}\n<i>Experimental · NO OFICIAL DMH</i>",
        xml_escape(&alert.area.dept_name),
        xml_escape(&alert.message.es),
        xml_escape(&alert.impact_action),
        xml_escape(&alert.why),
    );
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

pub async fn dispatch_telegram_if_configured(alert: &PublicAlert) -> bool {
    if crate::runtime::kill_switch_active() {
        return false;
    }
    let Ok(token) = std::env::var("TELEGRAM_BOT_TOKEN") else {
        return false;
    };
    if token.trim().is_empty() {
        return false;
    }
    let shadow_mode = crate::runtime::shadow_mode();
    let chat_id = if shadow_mode {
        std::env::var("TELEGRAM_SHADOW_CHAT_ID").ok()
    } else {
        std::env::var("TELEGRAM_CHAT_ID")
            .ok()
            .or_else(|| std::env::var("TELEGRAM_SHADOW_CHAT_ID").ok())
    };
    let Some(chat_id) = chat_id.filter(|s| !s.trim().is_empty()) else {
        return false;
    };

    let url = format!("https://api.telegram.org/bot{}/sendMessage", token.trim());
    let body = build_telegram_payload(alert, chat_id.trim()).to_string();

    let res = Command::new("curl")
        .args([
            "-fsS",
            "--max-time",
            "6",
            "-H",
            "Content-Type: application/json",
            "-d",
            &body,
            &url,
        ])
        .output()
        .await;

    matches!(res, Ok(o) if o.status.success())
}

pub async fn dispatch_web_push_if_configured(
    alert: &PublicAlert,
    subs: &mut Vec<WebPushSubscription>,
) -> usize {
    if crate::runtime::kill_switch_active() {
        return 0;
    }
    let pub_key = std::env::var("VAPID_PUBLIC_KEY").unwrap_or_default();
    let priv_key = std::env::var("VAPID_PRIVATE_KEY").unwrap_or_default();
    if pub_key.trim().is_empty() || priv_key.trim().is_empty() || subs.is_empty() {
        return 0;
    }
    let worker_path = std::env::var("ARA_PUSH_WORKER")
        .unwrap_or_else(|_| "scripts/push_worker.mjs".into());

    let push_payload = serde_json::json!({
        "title": format!("Ára Alert · {} ({})", alert.area.dept_name, alert.level.to_ascii_uppercase()),
        "body": format!("{} {}", alert.message.es, alert.impact_action),
        "tag": format!("ara-{}-{}", alert.area.dept_id, alert.hazard),
        "url": format!("/?dept={}", alert.area.dept_id),
        "renotify": alert.level == "rojo" || alert.level == "naranja",
    });

    let mut sent = 0usize;
    let mut keep = Vec::with_capacity(subs.len());

    for sub in subs.drain(..) {
        let stdin_json = serde_json::json!({
            "subscription": sub,
            "payload": push_payload,
        })
        .to_string();

        let mut child = match Command::new("node")
            .arg(&worker_path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => {
                keep.push(sub);
                continue;
            }
        };

        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(stdin_json.as_bytes()).await;
        }

        let mut gone = false;
        if let Ok(out) = child.wait_with_output().await {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                if v.get("ok").and_then(|x| x.as_bool()) == Some(true) {
                    sent += 1;
                }
                if v.get("gone").and_then(|x| x.as_bool()) == Some(true) {
                    gone = true;
                }
            }
        }
        if !gone {
            keep.push(sub);
        }
    }

    *subs = keep;
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feeds::{AlertArea, AlertMessage};

    fn sample_alert(level: &str) -> PublicAlert {
        PublicAlert {
            alert_id: "ara-20261211T2000Z-cen001".into(),
            issued_at_utc: "2026-12-11T20:00:00Z".into(),
            valid_from_utc: "2026-12-11T20:00:00Z".into(),
            valid_to_utc: "2026-12-11T23:00:00Z".into(),
            level: level.into(),
            hazard: "severe_wind".into(),
            probability: 0.85,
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
}
