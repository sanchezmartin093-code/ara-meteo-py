-- Ára Alert public assistant database (SQLite WAL).
-- Mirrors the AMPARAL pattern of keeping conversation content separate from
-- append-only usage telemetry and guardrail audit events.
--
-- Privacy: messages are free text and may contain personal data if a user
-- types it. They live only in the private DB file (0600, outside Git) and are
-- pruned by ARA_ASSISTANT_RETENTION_DAYS. No IP addresses are stored here.

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS assistant_sessions (
    session_id TEXT PRIMARY KEY,
    created_epoch INTEGER NOT NULL,
    updated_epoch INTEGER NOT NULL,
    locale TEXT NOT NULL DEFAULT '',
    last_source TEXT NOT NULL DEFAULT '',
    message_count INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_assistant_sessions_updated
    ON assistant_sessions (updated_epoch);

CREATE TABLE IF NOT EXISTS assistant_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES assistant_sessions(session_id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT '',
    created_utc TEXT NOT NULL,
    created_epoch INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assistant_messages_session
    ON assistant_messages (session_id, id);

CREATE TABLE IF NOT EXISTS assistant_usage_events (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    feature TEXT NOT NULL DEFAULT 'PUBLIC_ASSISTANT',
    model TEXT NOT NULL DEFAULT '',
    model_role TEXT NOT NULL DEFAULT 'fast',
    status TEXT NOT NULL DEFAULT 'OK',
    source TEXT NOT NULL DEFAULT '',
    fallback_reason TEXT NOT NULL DEFAULT '',
    guardrail_action TEXT NOT NULL DEFAULT '',
    guardrail_flags TEXT NOT NULL DEFAULT '',
    used_context INTEGER NOT NULL DEFAULT 0,
    prompt_tokens INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    total_tokens INTEGER NOT NULL DEFAULT 0,
    cost_usd REAL,
    allowance_usd REAL,
    billing_source TEXT NOT NULL DEFAULT '',
    duration_ms INTEGER NOT NULL DEFAULT 0,
    created_utc TEXT NOT NULL,
    created_epoch INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assistant_usage_events_session
    ON assistant_usage_events (session_id, created_epoch DESC);
CREATE INDEX IF NOT EXISTS idx_assistant_usage_events_created
    ON assistant_usage_events (created_epoch);

CREATE TABLE IF NOT EXISTS assistant_guard_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL DEFAULT '',
    event_type TEXT NOT NULL,
    severity TEXT NOT NULL DEFAULT 'warn',
    detail TEXT NOT NULL DEFAULT '',
    created_utc TEXT NOT NULL,
    created_epoch INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assistant_guard_events_created
    ON assistant_guard_events (created_epoch);
CREATE INDEX IF NOT EXISTS idx_assistant_guard_events_session
    ON assistant_guard_events (session_id, id);

CREATE TABLE IF NOT EXISTS assistant_feedback (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    rating TEXT NOT NULL CHECK (rating IN ('up', 'down')),
    reason TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    created_utc TEXT NOT NULL,
    created_epoch INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assistant_feedback_session
    ON assistant_feedback (session_id, created_epoch DESC);
