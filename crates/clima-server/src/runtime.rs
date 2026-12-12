//! Runtime flags for safe operation (shadow mode and kill switch).

/// Parse common truthy environment values.
pub fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Read a boolean environment variable with a safe default.
pub fn env_bool(name: &str, default: bool) -> bool {
    std::env::var(name)
        .ok()
        .map(|value| parse_bool(&value))
        .unwrap_or(default)
}

/// Shadow mode defaults to ON: the system must fail closed.
pub fn shadow_mode() -> bool {
    env_bool("SHADOW_MODE", true)
}

/// Kill switch defaults to OFF, but when ON no alerts are emitted.
pub fn kill_switch_active() -> bool {
    env_bool("ARA_KILL_SWITCH", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bool_accepts_truthy_values() {
        for value in ["1", "true", "TRUE", "yes", "on", " On "] {
            assert!(parse_bool(value), "{value}");
        }
        for value in ["0", "false", "no", "off", "", "maybe"] {
            assert!(!parse_bool(value), "{value}");
        }
    }
}
