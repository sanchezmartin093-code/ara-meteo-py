//! Alert feeds, preview, subscriptions, push status and dispatch triggers.
//!
//! CAP/RSS/JSON responses share one ETag helper. Dispatch is fail-closed: a
//! demo/fallback field never reaches Telegram or Web Push.

use axum::{
    extract::Query,
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

use clima_core::{
    assess_impacts, evaluate_alert_rules, AlertPreferences, CapAlertPreview, CivilProtectionLevel,
    HazardSeverity,
};
use sha2::{Digest, Sha256};

use crate::telegram::{
    audience_tip, channel_min_rank, digest_max_per_day, digest_min_gap_sec, main_menu_markup,
};
use crate::{
    admin_guard, cached_live_mvp, compact_utc_stamp, current_epoch_secs, email, feeds,
    format_epoch_utc, notifier, runtime, subscribers, AppState,
};

#[derive(Deserialize)]
pub(crate) struct AlertsFeedQuery {
    dept: Option<String>,
    mode: Option<String>,
}

pub(crate) fn etag_for(body: &str) -> String {
    let digest = Sha256::digest(body.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Conditional GET for public feeds: stable ETag + short cache, 304 on match.
pub(crate) fn feed_response(
    headers: &HeaderMap,
    body: String,
    content_type: &'static str,
) -> axum::response::Response {
    use axum::body::Body;
    let etag = etag_for(&body);
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(',').any(|candidate| candidate.trim() == etag))
        .unwrap_or(false);
    let builder = axum::http::Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ETAG, etag)
        .header(
            header::CACHE_CONTROL,
            "public, max-age=60, stale-while-revalidate=120",
        );
    if not_modified {
        builder
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NOT_MODIFIED.into_response())
    } else {
        builder
            .status(StatusCode::OK)
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
    }
}

pub(crate) async fn get_alerts_json(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AlertsFeedQuery>,
) -> axum::response::Response {
    let mvp = cached_live_mvp(&state).await;
    let now_sec = current_epoch_secs();
    let empty_frames = std::collections::BTreeMap::new();
    let mut feed = if runtime::shadow_mode() {
        // Shadow mode never exposes public warning items. The envelope stays
        // valid and machine-readable, but the alert list is explicitly
        // withheld until the public-alert gate (G2/G3) is passed.
        let mut feed = feeds::build_alerts_json(
            &mvp.meta.py_grid,
            &empty_frames,
            &mvp.meta.data_mode,
            &mvp.meta.generated_utc,
            now_sec,
            q.dept.as_deref(),
        );
        feed.shadow_mode = true;
        feed.public_feeds_withheld = true;
        feed.withheld_reason = Some(
            "shadow_mode: public alert feeds are withheld until the public-alert gate (G2/G3) is passed"
                .into(),
        );
        feed
    } else {
        feeds::build_alerts_json(
            &mvp.meta.py_grid,
            &mvp.py_frames,
            &mvp.meta.data_mode,
            &mvp.meta.generated_utc,
            now_sec,
            q.dept.as_deref(),
        )
    };
    feed.alerts_count = feed.alerts.len();
    let body = serde_json::to_string(&feed).unwrap_or_else(|_| "{}".into());
    feed_response(&headers, body, "application/json; charset=utf-8")
}

pub(crate) async fn get_alerts_cap_xml(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AlertsFeedQuery>,
) -> axum::response::Response {
    let xml = if runtime::shadow_mode() {
        feeds::build_withheld_cap_xml(current_epoch_secs())
    } else {
        let mvp = cached_live_mvp(&state).await;
        feeds::build_alerts_cap_xml(
            &mvp.meta.py_grid,
            &mvp.py_frames,
            &mvp.meta.data_mode,
            current_epoch_secs(),
            q.dept.as_deref(),
            q.mode.as_deref() == Some("cb"),
        )
    };
    feed_response(&headers, xml, "application/cap+xml; charset=utf-8")
}

pub(crate) async fn get_alerts_rss(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AlertsFeedQuery>,
) -> axum::response::Response {
    let rss = if runtime::shadow_mode() {
        feeds::build_withheld_rss(current_epoch_secs())
    } else {
        let mvp = cached_live_mvp(&state).await;
        feeds::build_alerts_rss(
            &mvp.meta.py_grid,
            &mvp.py_frames,
            &mvp.meta.data_mode,
            current_epoch_secs(),
            q.dept.as_deref(),
        )
    };
    feed_response(&headers, rss, "application/rss+xml; charset=utf-8")
}

#[derive(Deserialize)]
pub(crate) struct PreviewQuery {
    dept_name: Option<String>,
    wind_pct: Option<u8>,
    rain_pct: Option<u8>,
    raudal_pct: Option<u8>,
    eta_window: Option<String>,
    local_hour: Option<u8>,
    min_wind_pct: Option<u8>,
    min_rain_pct: Option<u8>,
    min_raudal_pct: Option<u8>,
    quiet_start_h: Option<u8>,
    quiet_end_h: Option<u8>,
}

pub(crate) async fn preview_alert(Query(q): Query<PreviewQuery>) -> Json<CapAlertPreview> {
    let prefs = AlertPreferences {
        dept_id: "CEN".into(),
        min_wind_pct: q.min_wind_pct.unwrap_or(70),
        min_rain_pct: q.min_rain_pct.unwrap_or(75),
        min_raudal_pct: q.min_raudal_pct.unwrap_or(60),
        quiet_start_h: q.quiet_start_h.unwrap_or(23),
        quiet_end_h: q.quiet_end_h.unwrap_or(6),
        max_per_day: 4,
    };
    let preview = evaluate_alert_rules(
        q.dept_name.as_deref().unwrap_or("Central"),
        q.wind_pct.unwrap_or(84),
        q.rain_pct.unwrap_or(91),
        q.raudal_pct.unwrap_or(48),
        q.eta_window.as_deref().unwrap_or("+0h · Ahora"),
        q.local_hour.unwrap_or(18),
        0,
        60,
        &prefs,
    );
    Json(preview)
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ShadowSubscribeReq {
    dept_id: String,
    channel: String, // "web_push_shadow" | "web_push" | "telegram_shadow"
    min_wind_pct: u8,
    min_rain_pct: u8,
    min_raudal_pct: u8,
    quiet_start_h: u8,
    quiet_end_h: u8,
    #[serde(default)]
    push_subscription: Option<notifier::WebPushSubscription>,
}

#[derive(Serialize)]
pub(crate) struct ShadowSubscribeRes {
    saved: bool,
    push_registered: bool,
    shadow_mode: bool,
    note: &'static str,
}

pub(crate) async fn subscribe_shadow(
    state: axum::extract::State<AppState>,
    Json(req): Json<ShadowSubscribeReq>,
) -> Json<ShadowSubscribeRes> {
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let live = cached_live_mvp(&state).await;
    if !live.meta.data_mode.starts_with("live_gfs") {
        return Json(ShadowSubscribeRes {
            saved: false,
            push_registered: false,
            shadow_mode: true,
            note: "Datos demo: suscripciones deshabilitadas hasta que haya GFS live.",
        });
    }
    let dept_id = subscribers::normalize_dept(&req.dept_id).unwrap_or_else(|| "CEN".into());

    let mut push_registered = false;
    if let Some(ref sub) = req.push_subscription {
        // Reject junk endpoints early: Web Push services are always HTTPS and bounded in size.
        let valid_endpoint = sub.endpoint.starts_with("https://") && sub.endpoint.len() <= 2048;
        if valid_endpoint && !sub.keys.p256dh.trim().is_empty() && !sub.keys.auth.trim().is_empty()
        {
            // Map optional threshold sliders onto hazard filters; zero keeps all.
            let mut hazards = Vec::new();
            if req.min_wind_pct > 0 {
                hazards.push("severe_wind".to_string());
            }
            if req.min_rain_pct > 0 || req.min_raudal_pct > 0 {
                hazards.push("torrential_rain".to_string());
            }
            let subscriber = subscribers::PushSubscriber {
                endpoint: sub.endpoint.clone(),
                keys: sub.keys.clone(),
                dept_id: dept_id.clone(),
                min_level: "amarillo".into(),
                hazards,
                lang: "es".into(),
                quiet_start_h: req.quiet_start_h.min(23),
                quiet_end_h: req.quiet_end_h.min(23),
                created_at_sec: now_sec,
            };
            state.subs.upsert_push(subscriber);

            let mut guard = state.push_subs.write().await;
            if !guard.iter().any(|s| s.endpoint == sub.endpoint) {
                guard.push(sub.clone());
            }
            push_registered = true;
        }
    }

    let bytes = serde_json::to_vec(&req).unwrap_or_default();
    let fname = format!("sub_{}_{}.json", dept_id, compact_utc_stamp(now_sec));
    let ok = state
        .store
        .write_snapshot(
            "subscribers_shadow",
            &fname,
            &req.channel,
            &bytes,
            "shadow_saved",
        )
        .is_ok();
    let shadow = runtime::shadow_mode();
    Json(ShadowSubscribeRes {
        saved: ok,
        push_registered,
        shadow_mode: shadow,
        note: if shadow {
            "Preferencias guardadas sin GPS exacto (Ley 7593/2025). Sin envíos públicos mientras shadow_mode = true."
        } else {
            "Preferencias guardadas sin GPS exacto (Ley 7593/2025). Avisos públicos habilitados en el servidor."
        },
    })
}

#[derive(Deserialize)]
pub(crate) struct UnsubscribePushReq {
    endpoint: String,
}

/// Remove one Web Push subscription. Idempotent: a missing endpoint is not an error.
pub(crate) async fn unsubscribe_push(
    state: axum::extract::State<AppState>,
    Json(req): Json<UnsubscribePushReq>,
) -> Json<serde_json::Value> {
    let endpoint = req.endpoint.trim();
    if endpoint.is_empty() {
        return Json(
            serde_json::json!({ "ok": false, "removed": false, "error": "endpoint required" }),
        );
    }
    let removed = state.subs.remove_push(endpoint);
    let mut guard = state.push_subs.write().await;
    guard.retain(|s| s.endpoint != endpoint);
    Json(serde_json::json!({ "ok": true, "removed": removed }))
}

#[derive(Deserialize)]
pub(crate) struct ResubscribePushReq {
    old_endpoint: String,
    subscription: notifier::WebPushSubscription,
}

/// Browser-driven resubscription (`pushsubscriptionchange`): keep the user's
/// preferences, replace the endpoint and keys.
pub(crate) async fn resubscribe_push(
    state: axum::extract::State<AppState>,
    Json(req): Json<ResubscribePushReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    let old_endpoint = req.old_endpoint.trim();
    let new_endpoint = req.subscription.endpoint.trim().to_string();
    if new_endpoint.is_empty()
        || !new_endpoint.starts_with("https://")
        || new_endpoint.len() > 2048
        || req.subscription.keys.p256dh.trim().is_empty()
        || req.subscription.keys.auth.trim().is_empty()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "invalid subscription" })),
        );
    }
    let previous = state
        .subs
        .push_subscribers()
        .into_iter()
        .find(|s| s.endpoint == old_endpoint);
    let Some(prev) = previous else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "old_endpoint not found" })),
        );
    };
    let now_sec = current_epoch_secs();
    let updated = subscribers::PushSubscriber {
        endpoint: new_endpoint.clone(),
        keys: req.subscription.keys.clone(),
        dept_id: prev.dept_id,
        min_level: prev.min_level,
        hazards: prev.hazards,
        lang: prev.lang,
        quiet_start_h: prev.quiet_start_h,
        quiet_end_h: prev.quiet_end_h,
        created_at_sec: if prev.created_at_sec == 0 {
            now_sec
        } else {
            prev.created_at_sec
        },
    };
    let saved = state.subs.upsert_push(updated.clone());
    if old_endpoint != new_endpoint {
        state.subs.remove_push(old_endpoint);
    }
    let mut guard = state.push_subs.write().await;
    guard.retain(|s| s.endpoint != old_endpoint && s.endpoint != new_endpoint);
    guard.push(updated.as_web_push());
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": saved, "resubscribed": saved })),
    )
}

pub(crate) async fn get_vapid_key() -> Json<notifier::VapidPublicRes> {
    let key = std::env::var("VAPID_PUBLIC_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let shadow_mode = runtime::shadow_mode();
    Json(notifier::VapidPublicRes {
        configured: key.is_some(),
        public_key: key,
        shadow_mode,
    })
}

pub(crate) async fn get_notifications_status(
    state: axum::extract::State<AppState>,
) -> Json<notifier::ChannelsStatus> {
    let shadow_mode = runtime::shadow_mode();
    let tg_ok = std::env::var("TELEGRAM_BOT_TOKEN")
        .ok()
        .is_some_and(|t| !t.trim().is_empty());
    let vapid_ok = std::env::var("VAPID_PUBLIC_KEY")
        .ok()
        .is_some_and(|k| !k.trim().is_empty());
    let subs_count = state.push_subs.read().await.len();
    let counts = state.subs.counts();
    let (email_configured, email_total, email_confirmed) = email::email_status_fields(&state);
    let tracker = state.alert_tracker.read().await.by_dept.clone();
    let last_dispatch_utc = state.last_dispatch_sec.read().await.map(format_epoch_utc);

    Json(notifier::ChannelsStatus {
        shadow_mode,
        cap_cell_broadcast_ready: true,
        telegram_configured: tg_ok,
        web_push_vapid_configured: vapid_ok,
        web_push_subscribers_session: subs_count,
        push_total: counts.push_total,
        telegram_total: counts.telegram_total,
        email_configured,
        email_total,
        email_confirmed,
        last_dispatch_utc,
        tracked_departments: tracker,
    })
}

#[derive(Serialize)]
pub(crate) struct DispatchSummary {
    evaluated_alerts: usize,
    dispatched_after_hysteresis: usize,
    telegram_sent: usize,
    web_push_sent: usize,
    email_sent: usize,
    skipped: usize,
}

/// Single dispatch path shared by the HTTP trigger and the background scheduler.
pub(crate) async fn run_dispatch(state: &AppState) -> DispatchSummary {
    let mvp = cached_live_mvp(state).await;
    let now_sec = current_epoch_secs();
    let alerts = feeds::evaluate_public_alerts(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        now_sec,
        None,
    );
    // Fail closed: never dispatch demo/fallback fields as public warnings.
    if !mvp.meta.data_mode.starts_with("live_gfs") {
        return DispatchSummary {
            evaluated_alerts: alerts.len(),
            dispatched_after_hysteresis: 0,
            telegram_sent: 0,
            web_push_sent: 0,
            email_sent: 0,
            skipped: alerts.len(),
        };
    }
    let to_dispatch: Vec<&feeds::PublicAlert> = {
        let mut tracker = state.alert_tracker.write().await;
        alerts
            .iter()
            .filter(|alert| tracker.should_notify(&alert.area.dept_id, &alert.level, now_sec))
            .collect()
    };
    let dispatched = to_dispatch.len();
    let mut tg_sent = 0usize;
    let mut push_sent = 0usize;
    let mut email_sent = 0usize;
    let mut skipped = 0usize;

    let mut sent_chats: std::collections::HashSet<String> = Default::default();

    // One digest per broadcast chat, and only for levels at/above the channel
    // threshold (default: naranja). Persistent alerts are not re-sent.
    let channel_min = channel_min_rank();
    let channel_alerts: Vec<&feeds::PublicAlert> = to_dispatch
        .iter()
        .copied()
        .filter(|alert| notifier::level_rank(&alert.level) >= channel_min)
        .collect();
    let min_gap = digest_min_gap_sec();
    let max_per_day = digest_max_per_day();
    for chat in notifier::configured_telegram_chats() {
        let allowed = {
            let mut gate = state.digest_gate.write().await;
            gate.allow(&chat, &channel_alerts, now_sec, min_gap, max_per_day)
        };
        if allowed
            && sent_chats.insert(chat.clone())
            && notifier::dispatch_telegram_digest(&chat, &channel_alerts).await
        {
            tg_sent += 1;
        }
    }

    // Per-subscriber Telegram deliveries: one digest with only their matches.
    // In shadow mode these are public recipients, so they are skipped entirely.
    if runtime::shadow_mode() {
        skipped += state
            .subs
            .telegram_subscribers()
            .iter()
            .filter(|sub| sub.active)
            .count();
    } else {
        for sub in state.subs.telegram_subscribers() {
            if !sub.active {
                continue;
            }
            let matches: Vec<&feeds::PublicAlert> = to_dispatch
                .iter()
                .copied()
                .filter(|alert| alert.area.dept_id.eq_ignore_ascii_case(&sub.dept_id))
                .filter(|alert| {
                    notifier::should_deliver(&sub, &alert.level, &alert.hazard, now_sec)
                })
                .collect();
            if matches.is_empty() {
                skipped += 1;
                continue;
            }
            let chat = sub.chat_id.to_string();
            let allowed = {
                let mut gate = state.digest_gate.write().await;
                gate.allow(&chat, &matches, now_sec, min_gap, max_per_day)
            };
            if !allowed {
                skipped += 1;
                continue;
            }
            let tip = audience_tip(&sub.audience);
            let social = state
                .reports
                .read()
                .await
                .iter()
                .filter(|r| r.dept_id.eq_ignore_ascii_case(&sub.dept_id))
                .count();
            let sent = notifier::dispatch_telegram_digest_ctx(
                &chat,
                &matches,
                if tip.is_empty() { None } else { Some(tip) },
                social,
                &sub.lang,
            )
            .await;
            if sent && sent_chats.insert(chat.clone()) {
                tg_sent += 1;
                if let Some(top) = matches.first() {
                    let _ = state.subs.record_history(
                        sub.chat_id,
                        subscribers::AlertHistoryItem {
                            alert_id: top.alert_id.clone(),
                            level: top.level.clone(),
                            hazard: top.hazard.clone(),
                            dept_id: top.area.dept_id.clone(),
                            sent_at_sec: now_sec,
                        },
                    );
                }
            }
        }
    }

    for alert in &to_dispatch {
        // Persisted Web Push subscribers, filtered by prefs and pruned if gone.
        let (push_targets, push_skipped) =
            state
                .subs
                .matching_push(&alert.area.dept_id, &alert.level, &alert.hazard, now_sec);
        skipped += push_skipped;
        let (sent, gone) = notifier::dispatch_web_push_filtered(alert, &push_targets).await;
        push_sent += sent;
        if !gone.is_empty() {
            for endpoint in &gone {
                state.subs.remove_push(endpoint);
            }
            let mut session_subs = state.push_subs.write().await;
            session_subs.retain(|s| !gone.iter().any(|endpoint| endpoint == &s.endpoint));
        }
    }

    // Email digests: one consolidated message per confirmed subscriber and
    // cycle, respecting their department, thresholds, hazards and quiet hours.
    for sub in state.subs.email_subscribers() {
        if !sub.active || !sub.confirmed {
            continue;
        }
        let matches: Vec<&feeds::PublicAlert> = to_dispatch
            .iter()
            .copied()
            .filter(|alert| alert.area.dept_id.eq_ignore_ascii_case(&sub.dept_id))
            .filter(|alert| notifier::should_deliver(&sub, &alert.level, &alert.hazard, now_sec))
            .collect();
        if matches.is_empty() {
            continue;
        }
        if !email::email_delivery_allowed(&sub.email) {
            skipped += 1;
            continue;
        }
        let gate_key = format!("email:{}", sub.email);
        let allowed = {
            let mut gate = state.digest_gate.write().await;
            gate.allow(&gate_key, &matches, now_sec, min_gap, max_per_day)
        };
        if !allowed {
            skipped += 1;
            continue;
        }
        if email::dispatch_email_alert_digest(&sub, &matches).await {
            email_sent += 1;
        } else {
            skipped += 1;
        }
    }

    // Opt-in daily summary at 07:00 America/Asuncion (10:00 UTC).
    // In shadow mode it is delivered only to the private shadow chat.
    {
        let local_hour = ((now_sec / 3600 + 21) % 24) as u8;
        let shadow_chat = std::env::var("TELEGRAM_SHADOW_CHAT_ID").ok();
        if local_hour == 7 {
            let day = ((now_sec as i64 - 10_800).div_euclid(86_400)).to_string();
            let subscribers: Vec<subscribers::TelegramSubscriber> = state
                .subs
                .telegram_subscribers()
                .into_iter()
                .filter(|s| s.active && s.daily_summary && s.muted_until_sec <= now_sec)
                .filter(|s| {
                    if !runtime::shadow_mode() {
                        return true;
                    }
                    let chat = s.chat_id.to_string();
                    shadow_chat.as_deref() == Some(chat.as_str())
                })
                .collect();
            for sub in subscribers {
                let already = state
                    .last_daily
                    .read()
                    .await
                    .get(&sub.chat_id)
                    .cloned()
                    .as_deref()
                    == Some(day.as_str());
                if already {
                    continue;
                }
                let level = state
                    .alert_tracker
                    .read()
                    .await
                    .by_dept
                    .get(&sub.dept_id)
                    .map(|s| s.level.clone())
                    .unwrap_or_else(|| "sin alerta".into());
                let _ = notifier::send_telegram_text(
                    &sub.chat_id.to_string(),
                    &format!(
                        "☀️ <b>Buen día</b>\n\n• <b>Zona:</b> {}\n• <b>Nivel:</b> {}\n• <b>Actualización:</b> cada 10 min\n\nTe aviso solo si hay riesgo.",
                        subscribers::dept_label(&sub.dept_id),
                        level
                    ),
                    Some(main_menu_markup()),
                )
                .await;
                state
                    .last_daily
                    .write()
                    .await
                    .insert(sub.chat_id, day.clone());
            }
            // Optional email morning digest at the same 07:00 PY window.
            let email_subs = state.subs.email_subscribers();
            for sub in email_subs {
                if !sub.active || !sub.confirmed {
                    continue;
                }
                if !email::email_delivery_allowed(&sub.email) {
                    continue;
                }
                let already = state
                    .last_email_daily
                    .read()
                    .await
                    .get(&sub.email)
                    .cloned()
                    .as_deref()
                    == Some(day.as_str());
                if already {
                    continue;
                }
                let level = state
                    .alert_tracker
                    .read()
                    .await
                    .by_dept
                    .get(&sub.dept_id)
                    .map(|s| s.level.clone())
                    .unwrap_or_else(|| "sin alerta".into());
                if email::dispatch_email_daily(&sub, &level).await {
                    state
                        .last_email_daily
                        .write()
                        .await
                        .insert(sub.email.clone(), day.clone());
                    email_sent += 1;
                }
            }
        }
    }

    let mut last = state.last_dispatch_sec.write().await;
    *last = Some(now_sec);

    DispatchSummary {
        evaluated_alerts: alerts.len(),
        dispatched_after_hysteresis: dispatched,
        telegram_sent: tg_sent,
        web_push_sent: push_sent,
        email_sent,
        skipped,
    }
}

pub(crate) async fn dispatch_notifications(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
) -> Result<Json<DispatchSummary>, (StatusCode, Json<serde_json::Value>)> {
    admin_guard(&headers)?;
    Ok(Json(run_dispatch(&state).await))
}

/// Synthetic alert for the authenticated admin test endpoint. Never public.
pub(crate) fn synthetic_test_alert() -> feeds::PublicAlert {
    let now_sec = current_epoch_secs();
    let issued = format_epoch_utc(now_sec);
    let peak = 86u8;
    let impact = assess_impacts("severe_wind", peak, 10, 5);
    let severity = HazardSeverity::from_peak_pct(peak);
    let action = CivilProtectionLevel::from_impact(impact.level);
    feeds::PublicAlert {
        alert_id: format!("ara-test-{}", compact_utc_stamp(now_sec)),
        issued_at_utc: issued.clone(),
        valid_from_utc: issued,
        valid_to_utc: format_epoch_utc(now_sec + 3600),
        level: action.as_str().into(),
        hazard: "severe_wind".into(),
        hazard_severity: severity.as_str().into(),
        civil_protection_level: action.as_str().into(),
        impact,
        sectoral_impacts: feeds::build_sectoral_impacts(0, 0, 0, 0, 0, "low", 0.0, 0.0),
        hazard_index: peak,
        probability_calibrated: None,
        affected_area_fraction: 1.0,
        area: feeds::AlertArea {
            dept_id: "CEN".into(),
            dept_name: "Central".into(),
            lon: -57.5,
            lat: -25.45,
        },
        triggers: vec!["admin_test".into()],
        sources: vec!["clima-server:test".into()],
        confidence: "test".into(),
        impact_action: "Prueba privada del canal de avisos.".into(),
        why: "Solicitud autenticada del operador.".into(),
        shadow: true,
        cap_url: "https://www.ara-alert.com/api/alerts.cap.xml".into(),
        message: feeds::AlertMessage {
            es: "Prueba privada de Ára Alert. No es una alerta real.".into(),
            gn: "Prueba privada.".into(),
            en: "Private Ára Alert test. Not a real alert.".into(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct TestAlertReq {
    #[serde(default)]
    push_endpoint: Option<String>,
}

pub(crate) async fn post_test_alert(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TestAlertReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err((status, body)) = admin_guard(&headers) {
        return (status, body);
    }

    // Explicit opt-in target only: the shadow chat and, optionally, one endpoint.
    let shadow_chat = std::env::var("TELEGRAM_SHADOW_CHAT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let requested_endpoint = req
        .push_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty());
    let push_sub = requested_endpoint.and_then(|endpoint| {
        state
            .subs
            .push_subscribers()
            .into_iter()
            .find(|s| s.endpoint == endpoint)
    });
    let push_endpoint_found = push_sub.is_some();

    let alert = synthetic_test_alert();
    let (telegram_sent, web_push_sent) =
        notifier::dispatch_test_alert(&alert, shadow_chat.as_deref(), push_sub.as_ref()).await;

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "telegram_sent": telegram_sent,
            "web_push_sent": web_push_sent,
            "telegram_target_configured": shadow_chat.is_some(),
            "push_endpoint_requested": requested_endpoint.is_some(),
            "push_endpoint_found": push_endpoint_found,
            "shadow_mode": runtime::shadow_mode(),
        })),
    )
}
