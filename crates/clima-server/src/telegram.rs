//! Telegram bot: webhook, menus, subscribe flow and per-department now-cards.
//!
//! The bot is read-only for public fields (it never dispatches beyond the
//! configured shadow chat while `shadow_mode` is true). It shares the same
//! `AppState`, subscriber store and notifier as the HTTP API.

use axum::{
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;

use crate::{
    cached_live_mvp, compact_utc_stamp, current_epoch_secs, feeds, format_epoch_utc, notifier,
    reports::CitizenReport, runtime, subscribers, AppState,
};

#[derive(Deserialize)]
pub(crate) struct TelegramUpdate {
    #[serde(default)]
    message: Option<TelegramMessage>,
    #[serde(default)]
    callback_query: Option<TelegramCallbackQuery>,
}

#[derive(Deserialize)]
struct TelegramChat {
    id: i64,
}

#[derive(Deserialize)]
struct TelegramUser {
    #[serde(default)]
    language_code: Option<String>,
}

#[derive(Deserialize)]
struct TelegramMessage {
    chat: TelegramChat,
    #[serde(default)]
    message_id: Option<i64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    from: Option<TelegramUser>,
}

#[derive(Deserialize)]
struct TelegramCallbackQuery {
    id: String,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    message: Option<TelegramMessage>,
}

fn webhook_secret_ok(headers: &HeaderMap) -> bool {
    let Ok(expected) = std::env::var("TELEGRAM_WEBHOOK_SECRET") else {
        return true;
    };
    let expected = expected.trim();
    if expected.is_empty() {
        return true;
    }
    headers
        .get("x-telegram-bot-api-secret-token")
        .and_then(|v| v.to_str().ok())
        .map(|value| value.trim() == expected)
        .unwrap_or(false)
}

fn fmt_local_hhmm(epoch_sec: u64) -> String {
    let local = (epoch_sec as i64 - 3 * 3600).rem_euclid(86_400);
    format!("{:02}:{:02} Hs", local / 3600, (local % 3600) / 60)
}

fn normalize_lang(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("es") => "es".into(),
        Some("en") => "en".into(),
        Some("gn") => "gn".into(),
        _ => "es".into(),
    }
}

fn help_text() -> String {
    "🤖 <b>Ára Alert</b>\n\
     <i>Experimental</i>\n\n\
     <b>Comandos</b>\n\
     • /start — elegir zona y nivel\n\
     • /ahora — estado de tu zona\n\
     • /historial — últimos avisos\n\
     • /zona CEN — cambiar depto\n\
     • /silencio 23 6 — pausar horas\n\
     • /pausa 24 — silencio temporal\n\
     • /estado — ver suscripción\n\
     • /stop — dar de baja"
        .to_string()
}

fn btn(text: &str, data: &str) -> serde_json::Value {
    serde_json::json!({ "text": text, "callback_data": data })
}

pub(crate) fn main_menu_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("📍 Mi zona", "menu:now"), btn("⚙️ Ajustes", "menu:start")],
            [btn("🕘 Historial", "menu:history"), btn("📤 Compartir", "menu:share")],
            [btn("🔕 Pausar 24 h", "menu:snooze")]
        ]
    })
}

fn settings_markup(sub: Option<&subscribers::TelegramSubscriber>) -> serde_json::Value {
    let daily = sub.map(|s| s.daily_summary).unwrap_or(false);
    serde_json::json!({
        "inline_keyboard": [
            [btn("📍 Zona", "menu:dept"), btn("🔔 Nivel", "menu:level:menu")],
            [btn("🌩 Amenazas", "menu:hazards"), btn("🌙 Silencio", "menu:quiet")],
            [btn(
                if daily { "📅 Resumen diario: sí" } else { "📅 Resumen diario: no" },
                "menu:daily"
            ), btn("🗣 Idioma", "menu:lang")],
            [btn("👤 Audiencia", "menu:audience"), btn("🧪 Probar aviso", "menu:test")],
            [btn("← Volver", "menu:home")]
        ]
    })
}

fn level_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("🟡 Desde amarillo (todo)", "menu:level:amarillo")],
            [btn("🟠 Solo naranja/rojo", "menu:level:naranja")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn quiet_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("🌙 23:00–06:00", "menu:quiet:default")],
            [btn("🔔 No silenciar", "menu:quiet:none")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn audience_markup() -> serde_json::Value {
    serde_json::json!({
        "inline_keyboard": [
            [btn("🏠 Hogar", "menu:audience:hogar"), btn("🏫 Escuela", "menu:audience:escuela")],
            [btn("🚗 Auto", "menu:audience:auto"), btn("🐕 Mascotas", "menu:audience:mascotas")],
            [btn("🏥 Hospital", "menu:audience:hospital"), btn("👤 General", "menu:audience:general")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

fn hazards_markup(sub: Option<&subscribers::TelegramSubscriber>) -> serde_json::Value {
    let marks = |id: &str| -> String {
        let on = sub
            .map(|s| s.hazards.iter().any(|h| h == id))
            .unwrap_or(false);
        format!("{} {}", if on { "✅" } else { "⬜" }, id)
    };
    serde_json::json!({
        "inline_keyboard": [
            [btn(&marks("severe_wind").replace("severe_wind", "Viento"), "haz:severe_wind")],
            [btn(&marks("torrential_rain").replace("torrential_rain", "Lluvia"), "haz:torrential_rain")],
            [btn(&marks("hail").replace("hail", "Granizo"), "haz:hail")],
            [btn(&marks("flash_flood").replace("flash_flood", "Raudal"), "haz:flash_flood")],
            [btn("← Volver", "menu:start")]
        ]
    })
}

pub(crate) fn digest_min_gap_sec() -> u64 {
    std::env::var("ARA_DIGEST_MIN_GAP_MIN")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30)
        .clamp(5, 1_440)
        * 60
}

pub(crate) fn digest_max_per_day() -> u8 {
    std::env::var("ARA_DIGEST_MAX_PER_DAY")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        .unwrap_or(4)
        .clamp(1, 24)
}

pub(crate) fn channel_min_rank() -> u8 {
    let level = std::env::var("ARA_CHANNEL_MIN_LEVEL").unwrap_or_else(|_| "naranja".into());
    notifier::level_rank(level.trim())
}

pub(crate) fn audience_tip(audience: &str) -> &'static str {
    match audience {
        "hogar" => "Hogar: asegurá techo, ventanas y objetos sueltos.",
        "escuela" => "Escuela: resguardá patios y toldos; seguí el protocolo.",
        "auto" => "Auto: evitá árboles y calles anegadas.",
        "mascotas" => "Mascotas: refugio, agua y correa.",
        "hospital" => "Hospital: verificá generador y suministros.",
        _ => "",
    }
}

async fn send_now_card(state: &AppState, chat: &str, dept: &str) {
    let label = subscribers::dept_label(dept);
    let mvp = cached_live_mvp(state).await;
    let alerts = feeds::evaluate_public_alerts(
        &mvp.meta.py_grid,
        &mvp.py_frames,
        &mvp.meta.data_mode,
        current_epoch_secs(),
        Some(dept),
    );
    if let Some(alert) = alerts.iter().find(|a| a.level != "informativo") {
        notifier::dispatch_telegram_to(alert, chat).await;
    } else {
        let next = fmt_local_hhmm(current_epoch_secs() + 600);
        notifier::send_telegram_text(
            chat,
            &format!(
                "✅ <b>Sin alertas</b>\n\n• Zona: {label}\n• Próxima actualización: {next}\n• Monitoreo: GOES-19, GFS y estaciones\n\nEl mapa muestra el detalle por capas.",
            ),
            Some(serde_json::json!({
                "inline_keyboard": [[
                    { "text": "🗺 Abrir mapa", "url": format!("https://www.ara-alert.com/?dept={dept}") }
                ]]
            })),
        )
        .await;
    }
}

async fn handle_telegram_callback(
    state: &AppState,
    cb: TelegramCallbackQuery,
) -> (StatusCode, Json<serde_json::Value>) {
    let chat_id = cb.message.as_ref().map(|m| m.chat.id);
    let message_id = cb.message.as_ref().and_then(|m| m.message_id);

    if let Some(data) = cb.data.as_deref() {
        if data == "menu:start" {
            if let Some(chat_id) = chat_id {
                let sub = state.subs.telegram_subscriber(chat_id);
                let (dept, level, muted) = sub
                    .as_ref()
                    .map(|s| {
                        (
                            s.dept_id.clone(),
                            s.min_level.clone(),
                            s.muted_until_sec > current_epoch_secs(),
                        )
                    })
                    .unwrap_or_else(|| ("CEN".into(), "amarillo".into(), false));
                let _ = notifier::answer_telegram_callback(&cb.id, "Ajustes").await;
                let text = format!(
                    "⚙️ <b>Ajustes</b>\n\n• <b>Zona:</b> {}\n• <b>Nivel:</b> {}\n• <b>Pausa:</b> {}\n\nTocá una opción 👇",
                    subscribers::dept_label(&dept),
                    level,
                    if muted { "activa" } else { "no" }
                );
                let markup = Some(settings_markup(sub.as_ref()));
                if let Some(mid) = message_id {
                    let _ = notifier::edit_telegram_text(&chat_id.to_string(), mid, &text, markup)
                        .await;
                } else {
                    let _ = notifier::send_telegram_text(&chat_id.to_string(), &text, markup).await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:dept" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Elegí tu departamento").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "📍 <b>Elegí tu departamento</b>\n\n• Podés cambiarlo cuando quieras\n• Se guarda solo tu código de depto",
                    Some(notifier::departments_reply_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(level) = data.strip_prefix("menu:level:") {
            if level == "menu" {
                if let Some(chat_id) = chat_id {
                    let _ = notifier::answer_telegram_callback(&cb.id, "Nivel").await;
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        "🔔 <b>Nivel mínimo</b>\n\n• Amarillo: todo\n• Naranja/rojo: solo lo importante",
                        Some(level_markup()),
                    )
                    .await;
                }
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            }
            if let Some(chat_id) = chat_id {
                let now_sec = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now_sec)
                });
                sub.min_level = if level == "naranja" {
                    "naranja".into()
                } else {
                    "amarillo".into()
                };
                sub.active = true;
                let onboarding = sub.onboard_step == 1 || sub.onboard_step == 2;
                if onboarding {
                    sub.onboard_step = 3;
                }
                state.subs.upsert_telegram(sub);
                let label = if level == "naranja" {
                    "solo naranja y rojo"
                } else {
                    "desde amarillo"
                };
                let _ = notifier::answer_telegram_callback(&cb.id, label).await;
                if onboarding {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!(
                            "✅ <b>Nivel:</b> {label}\n\n<b>Paso 3/3</b>\n• ¿Cuándo no querés recibir avisos?\n\nRojo siempre avisa 👇"
                        ),
                        Some(quiet_markup()),
                    )
                    .await;
                } else {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!("✅ <b>Nivel:</b> {label}\n\n¿Qué más querés ajustar?"),
                        Some(settings_markup(
                            state.subs.telegram_subscriber(chat_id).as_ref(),
                        )),
                    )
                    .await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:quiet" || data.starts_with("menu:quiet:") {
            if data == "menu:quiet" {
                if let Some(chat_id) = chat_id {
                    let _ = notifier::answer_telegram_callback(&cb.id, "Silencio").await;
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        "🌙 <b>Silencio</b>\n\n• Elegí una opción\n• Rojo siempre suena",
                        Some(quiet_markup()),
                    )
                    .await;
                }
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            }
            if let Some(chat_id) = chat_id {
                let now_sec = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now_sec)
                });
                if data != "menu:quiet" {
                    let quiet = data != "menu:quiet:none";
                    sub.quiet_start_h = if quiet { 23 } else { 0 };
                    sub.quiet_end_h = if quiet { 6 } else { 0 };
                }
                sub.active = true;
                let onboarding = sub.onboard_step == 3;
                if onboarding {
                    sub.onboard_step = 0;
                }
                let dept = sub.dept_id.clone();
                let level = sub.min_level.clone();
                let (qs, qe) = (sub.quiet_start_h, sub.quiet_end_h);
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, "Silencio guardado").await;
                if onboarding {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!(
                            "🎉 <b>Listo</b>\n\n• <b>Zona:</b> {}\n• <b>Nivel:</b> {}\n• <b>Silencio:</b> {:02}:00–{:02}:00\n\nTe aviso solo si hay riesgo.",
                            subscribers::dept_label(&dept),
                            level,
                            qs,
                            qe
                        ),
                        Some(serde_json::json!({
                            "inline_keyboard": [
                                [{ "text": "🧪 Probar aviso", "callback_data": "menu:test" }],
                                [
                                    { "text": "📍 Mi zona", "callback_data": "menu:now" },
                                    { "text": "⚙️ Ajustes", "callback_data": "menu:start" }
                                ]
                            ]
                        })),
                    )
                    .await;
                } else {
                    let _ = notifier::send_telegram_text(
                        &chat_id.to_string(),
                        &format!(
                            "🌙 <b>Silencio</b>\n\n• {:02}:00–{:02}:00\n• Rojo siempre suena",
                            qs, qe
                        ),
                        Some(settings_markup(
                            state.subs.telegram_subscriber(chat_id).as_ref(),
                        )),
                    )
                    .await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:status" {
            if let Some(chat_id) = chat_id {
                let sub = state.subs.telegram_subscriber(chat_id);
                let text = match sub {
                    Some(sub) => format!(
                        "ℹ️ <b>Tu suscripción</b>\n\n• <b>Zona:</b> {} ({})\n• <b>Nivel:</b> {}\n• <b>Silencio:</b> {:02}:00–{:02}:00\n• <b>Modo:</b> sombra",
                        subscribers::dept_label(&sub.dept_id),
                        sub.dept_id,
                        sub.min_level,
                        sub.quiet_start_h,
                        sub.quiet_end_h
                    ),
                    None => "ℹ️ <b>Sin suscripción</b>\n\n• Enviá /start para elegir tu zona".into(),
                };
                let _ = notifier::answer_telegram_callback(&cb.id, "Estado").await;
                let _ = notifier::send_telegram_text(&chat_id.to_string(), &text, None).await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:now" {
            if let Some(chat_id) = chat_id {
                let dept = state
                    .subs
                    .telegram_subscriber(chat_id)
                    .map(|s| s.dept_id)
                    .unwrap_or_else(|| "CEN".into());
                let _ = notifier::answer_telegram_callback(&cb.id, "Estado actual").await;
                send_now_card(state, &chat_id.to_string(), &dept).await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:history" {
            if let Some(chat_id) = chat_id {
                let sub = state.subs.telegram_subscriber(chat_id);
                let text = match sub {
                    Some(sub) if !sub.history.is_empty() => {
                        let mut lines = vec!["🕘 <b>Últimos avisos</b>".to_string(), String::new()];
                        for item in sub.history.iter().take(5) {
                            lines.push(format!(
                                "• {} · {} · {}",
                                item.level.to_ascii_uppercase(),
                                subscribers::dept_label(&item.dept_id),
                                fmt_local_hhmm(item.sent_at_sec)
                            ));
                        }
                        lines.join("\n")
                    }
                    _ => "🕘 <b>Sin historial</b>\n\n• Todavía no se enviaron avisos a este chat"
                        .into(),
                };
                let _ = notifier::answer_telegram_callback(&cb.id, "Historial").await;
                let _ = notifier::send_telegram_text(&chat_id.to_string(), &text, None).await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:share" {
            if let Some(chat_id) = chat_id {
                let dept = state
                    .subs
                    .telegram_subscriber(chat_id)
                    .map(|s| s.dept_id)
                    .unwrap_or_else(|| "CEN".into());
                let url = notifier::share_url(&dept);
                let _ = notifier::answer_telegram_callback(&cb.id, "Compartir").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "📤 <b>Compartir Ára Alert</b>\n\n• Enviá el mapa a tu grupo o familia\n• No requiere cuenta ni instalar nada",
                    Some(serde_json::json!({
                        "inline_keyboard": [[{ "text": "Compartir por Telegram", "url": url }]]
                    })),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:snooze" {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.muted_until_sec = now + 24 * 3600;
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, "Pausa 24 h").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🔕 <b>Pausa 24 h</b>\n\n• Sin avisos por 24 horas\n• Rojo siempre suena\n• Reactivá con /start",
                    None,
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:home" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Menú").await;
                let text =
                    "🏠 <b>Ára Alert</b>\n\n• Mi zona: estado actual\n• Ajustes: zona, nivel y más";
                let markup = Some(main_menu_markup());
                if let Some(mid) = message_id {
                    let _ =
                        notifier::edit_telegram_text(&chat_id.to_string(), mid, text, markup).await;
                } else {
                    let _ = notifier::send_telegram_text(&chat_id.to_string(), text, markup).await;
                }
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:daily" {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.daily_summary = !sub.daily_summary;
                let on = sub.daily_summary;
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(
                    &cb.id,
                    if on {
                        "Resumen diario: sí"
                    } else {
                        "Resumen diario: no"
                    },
                )
                .await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "📅 <b>Resumen diario</b>\n\n• Estado: {}\n• Hora: 07:00\n• Solo si está activo",
                        if on { "activado" } else { "desactivado" }
                    ),
                    Some(settings_markup(state.subs.telegram_subscriber(chat_id).as_ref())),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:lang" {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.lang = if sub.lang == "gn" {
                    "es".into()
                } else {
                    "gn".into()
                };
                let lang = sub.lang.clone();
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, &lang).await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "🗣 <b>Idioma</b>\n\n• Actual: {}\n• Los avisos usan el texto en ese idioma",
                        if lang == "gn" { "guaraní" } else { "español" }
                    ),
                    Some(settings_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:audience" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Audiencia").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "👤 <b>Tu perfil</b>\n\n• Ajusta la recomendación de “Qué hacer”\n• No cambia el nivel de alerta",
                    Some(audience_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(audience) = data.strip_prefix("menu:audience:") {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                sub.audience = audience.to_string();
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, audience).await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "👤 <b>Perfil:</b> {}\n\n• {}",
                        audience,
                        audience_tip(audience)
                    ),
                    Some(settings_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:hazards" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Amenazas").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🌩 <b>Amenazas</b>\n\n• Tocá para activar o desactivar\n• Viento y lluvia están activos por defecto",
                    Some(hazards_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(hazard) = data.strip_prefix("haz:") {
            if let Some(chat_id) = chat_id {
                let now = current_epoch_secs();
                let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                    subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now)
                });
                if let Some(pos) = sub.hazards.iter().position(|h| h == hazard) {
                    sub.hazards.remove(pos);
                } else {
                    sub.hazards.push(hazard.to_string());
                }
                state.subs.upsert_telegram(sub);
                let _ = notifier::answer_telegram_callback(&cb.id, hazard).await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🌩 <b>Amenazas actualizadas</b>\n\n• Tocá otra para cambiar\n• Los cambios se aplican al próximo aviso",
                    Some(hazards_markup(
                        state.subs.telegram_subscriber(chat_id).as_ref(),
                    )),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if data == "menu:test" {
            if let Some(chat_id) = chat_id {
                let _ = notifier::answer_telegram_callback(&cb.id, "Prueba").await;
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    "🧪 <b>Aviso de prueba</b>\n\n• Nivel: amarillo\n• Zona: tu departamento\n• Esto es solo una demostración\n\nAsí se verá un aviso real.",
                    Some(main_menu_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            );
        }

        if let Some(raw_dept) = data.strip_prefix("dept:") {
            let Some(chat_id) = chat_id else {
                let _ =
                    notifier::answer_telegram_callback(&cb.id, "No pude identificar el chat").await;
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            };
            let Some(dept) = subscribers::normalize_dept(raw_dept) else {
                let _ = notifier::answer_telegram_callback(&cb.id, "Departamento inválido").await;
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "ok": true, "recorded": false })),
                );
            };
            let now_sec = current_epoch_secs();
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, dept.clone(), now_sec)
            });
            sub.dept_id = dept.clone();
            sub.active = true;
            let onboarding = sub.onboard_step <= 1;
            if onboarding {
                sub.onboard_step = 2;
            }
            let saved = state.subs.upsert_telegram(sub);
            let label = subscribers::dept_label(&dept);
            let _ = notifier::answer_telegram_callback(&cb.id, &format!("Zona: {label}")).await;
            if onboarding {
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "✅ <b>Zona:</b> {label}\n\n<b>Paso 2/3</b>\n• ¿Qué nivel querés recibir?\n\nElegí una opción 👇"
                    ),
                    Some(level_markup()),
                )
                .await;
            } else {
                let _ = notifier::send_telegram_text(
                    &chat_id.to_string(),
                    &format!(
                        "✅ <b>Zona actualizada</b>\n\n• <b>Departamento:</b> {label} ({dept})\n\n¿Qué más querés ajustar?"
                    ),
                    Some(main_menu_markup()),
                )
                .await;
            }
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "dept_id": dept,
                    "saved": saved,
                })),
            );
        }

        if let Some((dept_id, hazard, note)) = notifier::parse_telegram_callback(data) {
            let now_sec = current_epoch_secs();
            let rep = CitizenReport {
                id: format!("tg-{}", compact_utc_stamp(now_sec)),
                timestamp_utc: format_epoch_utc(now_sec),
                dept_id,
                locality: "Telegram Bot".into(),
                hazard,
                severity: "moderado".into(),
                water_depth_cm: None,
                impassable: false,
                note,
                approx_lat: None,
                approx_lon: None,
                verified_status: "telegram_field_confirm".into(),
                moderation_status: "pending".into(),
            };
            if let Ok(bytes) = serde_json::to_vec(&rep) {
                let fname = format!("rep_tg_{}_{}.json", rep.dept_id, compact_utc_stamp(now_sec));
                let _ = state
                    .store
                    .write_snapshot("reports", &fname, "telegram_cb", &bytes, "ok");
            }
            state.reports.write().await.insert(0, rep);
            let _ = notifier::answer_telegram_callback(&cb.id, "Reporte registrado").await;
            return (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": true })),
            );
        }
    }

    let _ = notifier::answer_telegram_callback(&cb.id, "Acción no reconocida").await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "recorded": false })),
    )
}

async fn handle_telegram_message(
    state: &AppState,
    msg: TelegramMessage,
) -> (StatusCode, Json<serde_json::Value>) {
    let chat_id = msg.chat.id;
    let chat = chat_id.to_string();
    let lang = normalize_lang(msg.from.as_ref().and_then(|f| f.language_code.as_deref()));
    let text = msg.text.unwrap_or_default();
    let now_sec = current_epoch_secs();

    match notifier::parse_telegram_command(&text) {
        notifier::TelegramCommand::Start(dept) => {
            let dept = dept.unwrap_or_else(|| "CEN".into());
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, dept.clone(), now_sec)
            });
            sub.dept_id = dept.clone();
            sub.active = true;
            sub.lang = lang.clone();
            sub.onboard_step = 1;
            state.subs.upsert_telegram(sub);
            notifier::send_telegram_text(
                &chat,
                "👋 <b>Ára Alert</b>\n<i>Experimental · No oficial DMH</i>\n\n<b>Qué es</b>\n• Nowcast de tormentas, viento y lluvia para Paraguay\n• Cobertura: los 18 departamentos\n• Avisos breves cuando hay riesgo en tu zona\n\n<b>Para qué sirve</b>\n• Anticipar 10–60 minutos\n• Decidir: asegurar techo, mover el auto, suspender clases\n\n<b>Cómo funciona</b>\n• Satélite: ve nubes y rayos\n• Pronóstico: estima viento y lluvia\n• Estaciones: confirman en el suelo\n• Se actualiza cada 10 minutos\n\n<b>Paso 1/3 · ¿Dónde estás?</b>\nElegí tu departamento 👇",
                Some(notifier::departments_reply_markup()),
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "dept_id": dept,
                    "active": true,
                })),
            )
        }
        notifier::TelegramCommand::Zone(Some(dept)) => {
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, dept.clone(), now_sec)
            });
            sub.dept_id = dept.clone();
            sub.active = true;
            let saved = state.subs.upsert_telegram(sub);
            let label = subscribers::dept_label(&dept);
            notifier::send_telegram_text(
                &chat,
                &format!("✅ Zona actualizada a {label} ({dept})."),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "dept_id": dept,
                    "saved": saved,
                })),
            )
        }
        notifier::TelegramCommand::Zone(None) => {
            notifier::send_telegram_text(
                &chat,
                "Elegí un departamento de la lista (o enviá /zona CEN):",
                Some(notifier::departments_reply_markup()),
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
        notifier::TelegramCommand::Silence(start_h, end_h) => {
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(chat_id, "CEN".into(), now_sec)
            });
            sub.quiet_start_h = start_h;
            sub.quiet_end_h = end_h;
            sub.lang = lang.clone();
            state.subs.upsert_telegram(sub);
            notifier::send_telegram_text(
                &chat,
                &format!(
                    "🌙 Horas silenciosas: {start_h:02}:00–{end_h:02}:00 (hora de Asunción).\nLas alertas rojas se envían igual."
                ),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "quiet_start_h": start_h,
                    "quiet_end_h": end_h,
                })),
            )
        }
        notifier::TelegramCommand::Stop => {
            let changed = state.subs.deactivate_telegram(chat_id);
            notifier::send_telegram_text(
                &chat,
                "🔕 <b>Avisos pausados</b>\n\n• No vas a recibir mensajes\n• Reactivá con /start",
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({"ok": true, "recorded": false, "deactivated": changed})),
            )
        }
        notifier::TelegramCommand::Now => {
            let sub = state.subs.telegram_subscriber(chat_id);
            let dept = sub
                .as_ref()
                .map(|s| s.dept_id.clone())
                .unwrap_or_else(|| "CEN".into());
            let label = subscribers::dept_label(&dept);
            let mvp = cached_live_mvp(state).await;
            let alerts = feeds::evaluate_public_alerts(
                &mvp.meta.py_grid,
                &mvp.py_frames,
                &mvp.meta.data_mode,
                current_epoch_secs(),
                Some(&dept),
            );
            if let Some(alert) = alerts.iter().find(|a| a.level != "informativo") {
                notifier::dispatch_telegram_to(alert, &chat).await;
            } else {
                let next = fmt_local_hhmm(current_epoch_secs() + 600);
                notifier::send_telegram_text(
                    &chat,
                    &format!(
                        "✅ <b>Sin alertas</b>\n\n• Zona: {label}\n• Próxima actualización: {next}\n• Monitoreo: GOES-19, GFS y estaciones\n\nEl mapa muestra el detalle por capas.",
                    ),
                    Some(serde_json::json!({
                        "inline_keyboard": [[
                            { "text": "🗺 Abrir mapa", "url": format!("https://www.ara-alert.com/?dept={dept}") }
                        ]]
                    })),
                )
                .await;
            }
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false, "dept_id": dept })),
            )
        }
        notifier::TelegramCommand::History => {
            let sub = state.subs.telegram_subscriber(chat_id);
            let text = match sub {
                Some(sub) if !sub.history.is_empty() => {
                    let mut lines = vec!["🕘 <b>Últimos avisos</b>".to_string(), String::new()];
                    for item in sub.history.iter().take(5) {
                        lines.push(format!(
                            "• {} · {} · {}",
                            item.level.to_ascii_uppercase(),
                            subscribers::dept_label(&item.dept_id),
                            fmt_local_hhmm(item.sent_at_sec)
                        ));
                    }
                    lines.join("\n")
                }
                _ => {
                    "🕘 <b>Sin historial</b>\n\n• Todavía no se enviaron avisos a este chat".into()
                }
            };
            notifier::send_telegram_text(&chat, &text, None).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
        notifier::TelegramCommand::Share => {
            let sub = state.subs.telegram_subscriber(chat_id);
            let dept = sub
                .as_ref()
                .map(|s| s.dept_id.clone())
                .unwrap_or_else(|| "CEN".into());
            let url = notifier::share_url(&dept);
            notifier::send_telegram_text(
                &chat,
                "📤 <b>Compartir Ára Alert</b>\n\n• Enviá el mapa a tu grupo o familia\n• No requiere cuenta ni instalar nada",
                Some(serde_json::json!({
                    "inline_keyboard": [[{ "text": "Compartir por Telegram", "url": url }]]
                })),
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
        notifier::TelegramCommand::Snooze(hours) => {
            let mut sub = state.subs.telegram_subscriber(chat_id).unwrap_or_else(|| {
                subscribers::TelegramSubscriber::defaults(
                    chat_id,
                    "CEN".into(),
                    current_epoch_secs(),
                )
            });
            sub.muted_until_sec = current_epoch_secs() + u64::from(hours) * 3600;
            state.subs.upsert_telegram(sub);
            notifier::send_telegram_text(
                &chat,
                &format!(
                    "🔕 <b>Pausa activada</b>\n\n• Sin avisos por {hours} h\n• Rojo siempre suena\n• Reactivá con /start"
                ),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false, "hours": hours })),
            )
        }
        notifier::TelegramCommand::Status => {
            let counts = state.subs.counts();
            let sub = state.subs.telegram_subscriber(chat_id);
            let dept = sub
                .as_ref()
                .map(|s| s.dept_id.clone())
                .unwrap_or_else(|| "—".into());
            let active = sub.as_ref().map(|s| s.active).unwrap_or(false);
            let level = if dept == "—" {
                None
            } else {
                let tracker = state.alert_tracker.read().await;
                tracker.by_dept.get(&dept).map(|state| state.level.clone())
            };
            let text = format!(
                "📊 <b>Estado</b>\n\n• <b>Modo:</b> {}\n• <b>Zona:</b> {} ({})\n• <b>Suscripción:</b> {}\n• <b>Nivel actual:</b> {}\n• <b>Push:</b> {}\n• <b>Telegram:</b> {} ({} activos)\n\n<i>Experimental</i>",
                if runtime::shadow_mode() { "sombra" } else { "público" },
                subscribers::dept_label(&dept),
                dept,
                if active { "activa" } else { "pausada" },
                level.unwrap_or_else(|| "sin alerta activa".into()),
                counts.push_total,
                counts.telegram_total,
                counts.telegram_active,
            );
            notifier::send_telegram_text(&chat, &text, None).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "recorded": false,
                    "shadow_mode": runtime::shadow_mode(),
                    "dept_id": dept,
                    "active": active,
                    "push_total": counts.push_total,
                    "telegram_total": counts.telegram_total,
                })),
            )
        }
        notifier::TelegramCommand::Help => {
            notifier::send_telegram_text(&chat, &help_text(), None).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "recorded": false })),
            )
        }
    }
}

pub(crate) async fn telegram_webhook(
    state: axum::extract::State<AppState>,
    headers: HeaderMap,
    Json(upd): Json<TelegramUpdate>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !webhook_secret_ok(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "unauthorized" })),
        );
    }
    if let Some(cb) = upd.callback_query {
        return handle_telegram_callback(&state, cb).await;
    }
    if let Some(msg) = upd.message {
        return handle_telegram_message(&state, msg).await;
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "recorded": false })),
    )
}
