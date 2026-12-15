//! Persistent registry for Telegram and PWA Web Push subscriptions.
//!
//! The whole registry is a single JSON document stored at
//! `ARA_SUBSCRIBERS_PATH` (default `datos/private/subscribers.json`). Writes are
//! atomic (temp file + `rename`) and the file is chmod 0600 on Unix. Loading is
//! fail-soft: a missing, unreadable or corrupt file yields an empty registry and
//! a stderr note instead of crashing the server.
//!
//! No personal data is ever written to Git: the default path lives under the
//! git-ignored `datos/private/` directory.

use crate::notifier::{PushSubscriptionKeys, WebPushSubscription};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Canonical Paraguay department identifiers, matching `web/src/lib/departments.js`.
pub const PY_DEPT_IDS: [&str; 18] = [
    "ASU", "CEN", "COR", "PAR", "GUA", "CAA", "CAZ", "NEE", "MIS", "ITA", "APA", "SPE", "CAN",
    "CON", "AMA", "PHA", "BOQ", "APY",
];

/// Human readable labels used by the Telegram department keyboard.
pub const DEPT_LABELS: [(&str, &str); 18] = [
    ("ASU", "Asunción"),
    ("CEN", "Central"),
    ("COR", "Cordillera"),
    ("PAR", "Paraguarí"),
    ("GUA", "Guairá"),
    ("CAA", "Caaguazú"),
    ("CAZ", "Caazapá"),
    ("NEE", "Ñeembucú"),
    ("MIS", "Misiones"),
    ("ITA", "Itapúa"),
    ("APA", "Alto Paraná"),
    ("SPE", "San Pedro"),
    ("CAN", "Canindeyú"),
    ("CON", "Concepción"),
    ("AMA", "Amambay"),
    ("PHA", "Pdte. Hayes"),
    ("BOQ", "Boquerón"),
    ("APY", "Alto Paraguay"),
];

/// Normalise and validate a department id. Returns `None` for unknown values.
pub fn normalize_dept(raw: &str) -> Option<String> {
    let id = raw.trim().to_ascii_uppercase();
    if PY_DEPT_IDS.contains(&id.as_str()) {
        Some(id)
    } else {
        None
    }
}

/// Label for a department id (falls back to the raw id).
pub fn dept_label(id: &str) -> &str {
    DEPT_LABELS
        .iter()
        .find(|(dep, _)| *dep == id)
        .map(|(_, label)| *label)
        .unwrap_or(id)
}

fn default_dept() -> String {
    "CEN".into()
}
fn default_min_level() -> String {
    "amarillo".into()
}
fn default_hazards() -> Vec<String> {
    vec!["severe_wind".into(), "torrential_rain".into()]
}
fn default_lang() -> String {
    "es".into()
}
fn default_quiet_start() -> u8 {
    23
}
fn default_quiet_end() -> u8 {
    6
}
fn default_active() -> bool {
    true
}
fn default_audience() -> String {
    "general".into()
}

/// Delivery preferences shared by every channel.
pub trait DeliveryPrefs {
    fn dept_id(&self) -> &str;
    fn min_level(&self) -> &str;
    fn hazards(&self) -> &[String];
    fn quiet_hours(&self) -> (u8, u8);
    fn muted_until_sec(&self) -> u64 {
        0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushSubscriber {
    pub endpoint: String,
    pub keys: PushSubscriptionKeys,
    #[serde(default = "default_dept")]
    pub dept_id: String,
    #[serde(default = "default_min_level")]
    pub min_level: String,
    #[serde(default = "default_hazards")]
    pub hazards: Vec<String>,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_quiet_start")]
    pub quiet_start_h: u8,
    #[serde(default = "default_quiet_end")]
    pub quiet_end_h: u8,
    #[serde(default)]
    pub created_at_sec: u64,
}

impl DeliveryPrefs for PushSubscriber {
    fn dept_id(&self) -> &str {
        &self.dept_id
    }
    fn min_level(&self) -> &str {
        &self.min_level
    }
    fn hazards(&self) -> &[String] {
        &self.hazards
    }
    fn quiet_hours(&self) -> (u8, u8) {
        (self.quiet_start_h, self.quiet_end_h)
    }
}

impl PushSubscriber {
    /// Convert to the wire format expected by `scripts/push_worker.mjs`.
    pub fn as_web_push(&self) -> WebPushSubscription {
        WebPushSubscription {
            endpoint: self.endpoint.clone(),
            keys: self.keys.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramSubscriber {
    pub chat_id: i64,
    #[serde(default = "default_dept")]
    pub dept_id: String,
    #[serde(default = "default_min_level")]
    pub min_level: String,
    #[serde(default = "default_hazards")]
    pub hazards: Vec<String>,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_quiet_start")]
    pub quiet_start_h: u8,
    #[serde(default = "default_quiet_end")]
    pub quiet_end_h: u8,
    #[serde(default)]
    pub created_at_sec: u64,
    #[serde(default = "default_active")]
    pub active: bool,
    #[serde(default)]
    pub muted_until_sec: u64,
    #[serde(default)]
    pub daily_summary: bool,
    #[serde(default = "default_audience")]
    pub audience: String,
    #[serde(default)]
    pub onboard_step: u8,
    #[serde(default)]
    pub history: Vec<AlertHistoryItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertHistoryItem {
    pub alert_id: String,
    pub level: String,
    pub hazard: String,
    pub dept_id: String,
    pub sent_at_sec: u64,
}

impl DeliveryPrefs for TelegramSubscriber {
    fn dept_id(&self) -> &str {
        &self.dept_id
    }
    fn min_level(&self) -> &str {
        &self.min_level
    }
    fn hazards(&self) -> &[String] {
        &self.hazards
    }
    fn quiet_hours(&self) -> (u8, u8) {
        (self.quiet_start_h, self.quiet_end_h)
    }
    fn muted_until_sec(&self) -> u64 {
        self.muted_until_sec
    }
}

/// Email digest subscriber. Stored only in the private, 0600, gitignored
/// registry with double opt-in; never exposed by public APIs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailSubscriber {
    pub email: String,
    #[serde(default = "default_dept")]
    pub dept_id: String,
    #[serde(default = "default_min_level")]
    pub min_level: String,
    #[serde(default = "default_hazards")]
    pub hazards: Vec<String>,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_quiet_start")]
    pub quiet_start_h: u8,
    #[serde(default = "default_quiet_end")]
    pub quiet_end_h: u8,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub created_at_sec: u64,
    #[serde(default)]
    pub confirmed_at_sec: u64,
    #[serde(default)]
    pub confirm_token_hash: String,
    #[serde(default)]
    pub unsubscribe_token_hash: String,
}

impl DeliveryPrefs for EmailSubscriber {
    fn dept_id(&self) -> &str {
        &self.dept_id
    }
    fn min_level(&self) -> &str {
        &self.min_level
    }
    fn hazards(&self) -> &[String] {
        &self.hazards
    }
    fn quiet_hours(&self) -> (u8, u8) {
        (self.quiet_start_h, self.quiet_end_h)
    }
}

impl TelegramSubscriber {
    /// Defaults used by `/start`: Central, amarillo, wind + rain, es, 23–6.
    pub fn defaults(chat_id: i64, dept_id: String, created_at_sec: u64) -> Self {
        Self {
            chat_id,
            dept_id,
            min_level: default_min_level(),
            hazards: default_hazards(),
            lang: default_lang(),
            quiet_start_h: default_quiet_start(),
            quiet_end_h: default_quiet_end(),
            created_at_sec,
            active: true,
            muted_until_sec: 0,
            daily_summary: false,
            audience: default_audience(),
            onboard_step: 0,
            history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SubscriberDb {
    #[serde(default)]
    pub push: Vec<PushSubscriber>,
    #[serde(default)]
    pub telegram: Vec<TelegramSubscriber>,
    #[serde(default)]
    pub email: Vec<EmailSubscriber>,
}

#[derive(Debug, Clone, Copy, Serialize, Default)]
pub struct SubscriberCounts {
    pub push_total: usize,
    pub telegram_total: usize,
    pub telegram_active: usize,
    pub email_total: usize,
    pub email_active: usize,
    pub email_confirmed: usize,
}

/// Thread-safe, file-backed subscriber registry.
#[derive(Clone)]
pub struct SubscriberStore {
    path: Arc<PathBuf>,
    db: Arc<Mutex<SubscriberDb>>,
}

impl Default for SubscriberStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SubscriberStore {
    /// Load from `ARA_SUBSCRIBERS_PATH` (default `datos/private/subscribers.json`).
    pub fn new() -> Self {
        let path = std::env::var("ARA_SUBSCRIBERS_PATH")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("datos/private/subscribers.json"));
        Self::load_from(path)
    }

    /// Explicit path, used by tests and tooling.
    #[allow(dead_code)] // exercised by unit tests
    pub fn new_at(path: PathBuf) -> Self {
        Self::load_from(path)
    }

    fn load_from(path: PathBuf) -> Self {
        let db = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<SubscriberDb>(&bytes) {
                Ok(db) => db,
                Err(err) => {
                    eprintln!(
                        "subscribers: ignoring corrupt registry at {}: {err}",
                        path.display()
                    );
                    SubscriberDb::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                eprintln!(
                    "subscribers: no registry at {} yet, starting empty",
                    path.display()
                );
                SubscriberDb::default()
            }
            Err(err) => {
                eprintln!(
                    "subscribers: cannot read {} ({err}), starting empty",
                    path.display()
                );
                SubscriberDb::default()
            }
        };
        Self {
            path: Arc::new(path),
            db: Arc::new(Mutex::new(db)),
        }
    }

    pub fn push_subscribers(&self) -> Vec<PushSubscriber> {
        self.db.lock().map(|db| db.push.clone()).unwrap_or_default()
    }

    pub fn telegram_subscribers(&self) -> Vec<TelegramSubscriber> {
        self.db
            .lock()
            .map(|db| db.telegram.clone())
            .unwrap_or_default()
    }

    pub fn telegram_subscriber(&self, chat_id: i64) -> Option<TelegramSubscriber> {
        self.db
            .lock()
            .ok()
            .and_then(|db| db.telegram.iter().find(|s| s.chat_id == chat_id).cloned())
    }

    pub fn email_subscribers(&self) -> Vec<EmailSubscriber> {
        self.db
            .lock()
            .map(|db| db.email.clone())
            .unwrap_or_default()
    }

    pub fn email_subscriber(&self, email: &str) -> Option<EmailSubscriber> {
        self.db.lock().ok().and_then(|db| {
            db.email
                .iter()
                .find(|s| s.email.eq_ignore_ascii_case(email))
                .cloned()
        })
    }

    pub fn counts(&self) -> SubscriberCounts {
        let Ok(db) = self.db.lock() else {
            return SubscriberCounts::default();
        };
        SubscriberCounts {
            push_total: db.push.len(),
            telegram_total: db.telegram.len(),
            telegram_active: db.telegram.iter().filter(|s| s.active).count(),
            email_total: db.email.len(),
            email_active: db.email.iter().filter(|s| s.active).count(),
            email_confirmed: db.email.iter().filter(|s| s.active && s.confirmed).count(),
        }
    }

    /// Insert or replace a Web Push subscriber keyed by endpoint.
    /// Returns `true` when the registry was persisted successfully.
    pub fn upsert_push(&self, sub: PushSubscriber) -> bool {
        let Ok(mut db) = self.db.lock() else {
            return false;
        };
        if let Some(existing) = db.push.iter_mut().find(|s| s.endpoint == sub.endpoint) {
            let created = if sub.created_at_sec == 0 {
                existing.created_at_sec
            } else {
                sub.created_at_sec
            };
            *existing = PushSubscriber {
                created_at_sec: created,
                ..sub
            };
        } else {
            db.push.push(sub);
        }
        self.persist(&db)
    }

    /// Insert or replace an email subscriber keyed by normalized address.
    pub fn upsert_email(&self, sub: EmailSubscriber) -> bool {
        let Ok(mut db) = self.db.lock() else {
            return false;
        };
        if let Some(existing) = db
            .email
            .iter_mut()
            .find(|s| s.email.eq_ignore_ascii_case(&sub.email))
        {
            let created = if sub.created_at_sec == 0 {
                existing.created_at_sec
            } else {
                sub.created_at_sec
            };
            *existing = EmailSubscriber {
                created_at_sec: created,
                ..sub
            };
        } else {
            db.email.push(sub);
        }
        self.persist(&db)
    }

    /// Confirm a pending email subscriber by the hash of its single-use token.
    pub fn confirm_email(&self, token_hash: &str, now_sec: u64) -> Option<EmailSubscriber> {
        let mut db = self.db.lock().ok()?;
        let sub = db
            .email
            .iter_mut()
            .find(|s| !s.confirm_token_hash.is_empty() && s.confirm_token_hash == token_hash)?;
        sub.active = true;
        sub.confirmed = true;
        sub.confirmed_at_sec = now_sec;
        sub.confirm_token_hash.clear();
        let updated = sub.clone();
        self.persist(&db);
        Some(updated)
    }

    /// Deactivate an email subscriber via its unsubscribe token hash.
    pub fn unsubscribe_email(&self, token_hash: &str) -> Option<EmailSubscriber> {
        let mut db = self.db.lock().ok()?;
        let sub = db
            .email
            .iter_mut()
            .find(|s| !s.unsubscribe_token_hash.is_empty() && s.unsubscribe_token_hash == token_hash)?;
        sub.active = false;
        let updated = sub.clone();
        self.persist(&db);
        Some(updated)
    }

    /// Insert or replace a Telegram subscriber keyed by chat id.
    pub fn upsert_telegram(&self, sub: TelegramSubscriber) -> bool {
        let Ok(mut db) = self.db.lock() else {
            return false;
        };
        if let Some(existing) = db.telegram.iter_mut().find(|s| s.chat_id == sub.chat_id) {
            let created = if sub.created_at_sec == 0 {
                existing.created_at_sec
            } else {
                sub.created_at_sec
            };
            *existing = TelegramSubscriber {
                created_at_sec: created,
                ..sub
            };
        } else {
            db.telegram.push(sub);
        }
        self.persist(&db)
    }

    /// Keep the last five alerts sent to a chat (no content, only metadata).
    pub fn record_history(&self, chat_id: i64, item: AlertHistoryItem) -> bool {
        let Ok(mut db) = self.db.lock() else {
            return false;
        };
        let Some(sub) = db.telegram.iter_mut().find(|s| s.chat_id == chat_id) else {
            return false;
        };
        sub.history.insert(0, item);
        sub.history.truncate(5);
        self.persist(&db)
    }

    /// Remove a Web Push subscriber by endpoint.
    pub fn remove_push(&self, endpoint: &str) -> bool {
        let Ok(mut db) = self.db.lock() else {
            return false;
        };
        let before = db.push.len();
        db.push.retain(|s| s.endpoint != endpoint);
        if db.push.len() == before {
            return false;
        }
        self.persist(&db);
        true
    }

    /// Soft-deactivate a Telegram subscriber (keeps history for reactivation).
    pub fn deactivate_telegram(&self, chat_id: i64) -> bool {
        let Ok(mut db) = self.db.lock() else {
            return false;
        };
        let Some(sub) = db.telegram.iter_mut().find(|s| s.chat_id == chat_id) else {
            return false;
        };
        if !sub.active {
            return false;
        }
        sub.active = false;
        self.persist(&db);
        true
    }

    /// Web Push subscribers that should receive `(dept, level, hazard)` right now.
    /// Returns the matched subscribers plus the number of prefs-filtered ones.
    pub fn matching_push(
        &self,
        dept_id: &str,
        level: &str,
        hazard: &str,
        utc_sec: u64,
    ) -> (Vec<PushSubscriber>, usize) {
        let subs = self.push_subscribers();
        let mut skipped = 0;
        let matched: Vec<PushSubscriber> = subs
            .into_iter()
            .filter(|sub| {
                let ok = sub.dept_id().eq_ignore_ascii_case(dept_id)
                    && crate::notifier::should_deliver(sub, level, hazard, utc_sec);
                if !ok {
                    skipped += 1;
                }
                ok
            })
            .collect();
        (matched, skipped)
    }

    /// Active Telegram subscribers that should receive `(dept, level, hazard)`.
    #[cfg(test)]
    pub fn matching_telegram(
        &self,
        dept_id: &str,
        level: &str,
        hazard: &str,
        utc_sec: u64,
    ) -> (Vec<TelegramSubscriber>, usize) {
        let subs = self.telegram_subscribers();
        let mut skipped = 0;
        let matched: Vec<TelegramSubscriber> = subs
            .into_iter()
            .filter(|sub| {
                let ok = sub.active
                    && sub.dept_id().eq_ignore_ascii_case(dept_id)
                    && crate::notifier::should_deliver(sub, level, hazard, utc_sec);
                if !ok {
                    skipped += 1;
                }
                ok
            })
            .collect();
        (matched, skipped)
    }

    fn persist(&self, db: &SubscriberDb) -> bool {
        let path = self.path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(err) = fs::create_dir_all(parent) {
                    eprintln!("subscribers: cannot create {} ({err})", parent.display());
                    return false;
                }
            }
        }
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        let bytes = match serde_json::to_vec_pretty(db) {
            Ok(bytes) => bytes,
            Err(err) => {
                eprintln!("subscribers: cannot serialise registry ({err})");
                return false;
            }
        };
        let write = || -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
            }
            fs::rename(&tmp, path)?;
            Ok(())
        };
        match write() {
            Ok(()) => true,
            Err(err) => {
                eprintln!("subscribers: cannot persist {} ({err})", path.display());
                let _ = fs::remove_file(&tmp);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "ara_subscribers_{tag}_{}_{nanos}.json",
            std::process::id()
        ))
    }

    fn push(endpoint: &str, dept: &str) -> PushSubscriber {
        PushSubscriber {
            endpoint: endpoint.into(),
            keys: PushSubscriptionKeys {
                p256dh: "p256".into(),
                auth: "auth".into(),
            },
            dept_id: dept.into(),
            min_level: "amarillo".into(),
            hazards: vec!["severe_wind".into()],
            lang: "es".into(),
            quiet_start_h: 23,
            quiet_end_h: 6,
            created_at_sec: 100,
        }
    }

    #[test]
    fn upsert_replaces_and_remove_works() {
        let path = unique_path("upsert");
        let store = SubscriberStore::new_at(path.clone());
        assert!(store.upsert_push(push("e1", "CEN")));
        assert!(store.upsert_push(push("e1", "ASU")));
        assert_eq!(store.push_subscribers().len(), 1);
        assert_eq!(store.push_subscribers()[0].dept_id, "ASU");

        assert!(store.remove_push("e1"));
        assert!(store.push_subscribers().is_empty());
        assert!(!store.remove_push("e1"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn telegram_upsert_and_deactivate() {
        let path = unique_path("telegram");
        let store = SubscriberStore::new_at(path.clone());
        assert!(store.upsert_telegram(TelegramSubscriber::defaults(42, "CEN".into(), 100)));
        assert!(store.upsert_telegram(TelegramSubscriber::defaults(42, "SPE".into(), 0)));
        let subs = store.telegram_subscribers();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].dept_id, "SPE");
        assert_eq!(subs[0].created_at_sec, 100, "created_at preserved");
        assert_eq!(store.counts().telegram_active, 1);

        assert!(store.deactivate_telegram(42));
        assert!(!store.telegram_subscribers()[0].active);
        assert_eq!(store.counts().telegram_active, 0);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn persists_and_reloads_from_disk() {
        let path = unique_path("reload");
        {
            let store = SubscriberStore::new_at(path.clone());
            assert!(store.upsert_push(push("endpoint-abc", "ITA")));
            assert!(store.upsert_telegram(TelegramSubscriber::defaults(7, "APY".into(), 5)));
        }
        let reloaded = SubscriberStore::new_at(path.clone());
        assert_eq!(reloaded.push_subscribers().len(), 1);
        assert_eq!(reloaded.telegram_subscribers().len(), 1);
        assert_eq!(reloaded.telegram_subscribers()[0].dept_id, "APY");
        let counts = reloaded.counts();
        assert_eq!(counts.push_total, 1);
        assert_eq!(counts.telegram_total, 1);

        let _ = fs::remove_file(&path);
    }

    #[cfg(unix)]
    #[test]
    fn file_is_chmod_0600() {
        use std::os::unix::fs::PermissionsExt;
        let path = unique_path("mode");
        let store = SubscriberStore::new_at(path.clone());
        assert!(store.upsert_push(push("e", "CEN")));
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn corrupt_file_starts_empty_without_panicking() {
        let path = unique_path("corrupt");
        fs::write(&path, b"{not valid json").unwrap();
        let store = SubscriberStore::new_at(path.clone());
        assert!(store.push_subscribers().is_empty());
        assert!(store.telegram_subscribers().is_empty());
        // Still writable after corruption.
        assert!(store.upsert_push(push("e", "CEN")));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn matching_filters_by_dept_level_hazard_and_quiet_hours() {
        let path = unique_path("matching");
        let store = SubscriberStore::new_at(path.clone());
        // 15:00 UTC == 12:00 Asunción (outside quiet hours).
        let noon_local = 15 * 3600;
        let mut cen = push("e1", "CEN");
        cen.min_level = "naranja".into();
        let mut asu = push("e2", "ASU");
        asu.hazards.clear();
        assert!(store.upsert_push(cen));
        assert!(store.upsert_push(asu));

        let (matched, skipped) = store.matching_push("CEN", "amarillo", "severe_wind", noon_local);
        assert!(matched.is_empty(), "min_level must filter amarillo");
        assert_eq!(skipped, 2, "wrong dept + low level");

        let (matched, _) = store.matching_push("CEN", "naranja", "severe_wind", noon_local);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].endpoint, "e1");

        let (matched, _) = store.matching_push("CEN", "naranja", "hail", noon_local);
        assert!(matched.is_empty(), "hazard list must filter");

        let (matched, _) = store.matching_push("ASU", "amarillo", "hail", noon_local);
        assert_eq!(matched.len(), 1, "empty hazard list means all hazards");

        // 02:00 UTC == 23:00 Asunción, inside quiet hours for amarillo.
        let night_local = 2 * 3600;
        let (matched, _) = store.matching_push("ASU", "amarillo", "severe_wind", night_local);
        assert!(matched.is_empty(), "quiet hours suppress amarillo");
        let (matched, _) = store.matching_push("ASU", "rojo", "severe_wind", night_local);
        assert_eq!(matched.len(), 1, "rojo bypasses quiet hours");

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn telegram_filtering_skips_inactive() {
        let path = unique_path("tg-filter");
        let store = SubscriberStore::new_at(path.clone());
        let mut sub = TelegramSubscriber::defaults(11, "CEN".into(), 0);
        sub.active = false;
        assert!(store.upsert_telegram(sub));
        let (matched, skipped) = store.matching_telegram("CEN", "rojo", "severe_wind", 15 * 3600);
        assert!(matched.is_empty());
        assert_eq!(skipped, 1);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn email_subscriber_confirm_and_unsubscribe_tokens() {
        let path = unique_path("email");
        let store = SubscriberStore::new_at(path.clone());
        let sub = EmailSubscriber {
            email: "vecino@example.com".into(),
            dept_id: "CEN".into(),
            min_level: "amarillo".into(),
            hazards: vec!["severe_wind".into(), "torrential_rain".into()],
            lang: "es".into(),
            quiet_start_h: 23,
            quiet_end_h: 6,
            active: false,
            confirmed: false,
            created_at_sec: 100,
            confirmed_at_sec: 0,
            confirm_token_hash: "confirm-hash".into(),
            unsubscribe_token_hash: "unsub-hash".into(),
        };
        assert!(store.upsert_email(sub));
        assert_eq!(store.counts().email_total, 1);
        assert_eq!(store.counts().email_confirmed, 0);
        assert!(!store.email_subscribers()[0].active);

        let confirmed = store.confirm_email("confirm-hash", 200).expect("confirm");
        assert!(confirmed.active && confirmed.confirmed);
        assert_eq!(confirmed.confirmed_at_sec, 200);
        assert!(confirmed.confirm_token_hash.is_empty(), "token is single-use");
        assert_eq!(store.counts().email_confirmed, 1);
        assert!(store.confirm_email("confirm-hash", 201).is_none());

        let removed = store.unsubscribe_email("unsub-hash").expect("unsubscribe");
        assert!(!removed.active);
        assert_eq!(store.counts().email_confirmed, 0);
        assert!(store.unsubscribe_email("unknown").is_none());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn department_ids_are_canonical() {
        assert_eq!(PY_DEPT_IDS.len(), 18);
        assert_eq!(normalize_dept("apy").as_deref(), Some("APY"));
        assert_eq!(normalize_dept("APA").as_deref(), Some("APA"));
        assert!(normalize_dept("XYZ").is_none());
        assert_eq!(dept_label("APY"), "Alto Paraguay");
    }
}
