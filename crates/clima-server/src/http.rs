//! Shared HTTP client for outbound requests.
//!
//! The server used to shell out to `curl` for every reverse-geocode, search,
//! Telegram and ingest request. A single `reqwest::Client` keeps a connection
//! pool, enforces connect/read timeouts, and fails with typed errors instead of
//! depending on an external binary being installed in the container.
//!
//! `AppState` holds a clone of this client (clones share the same pool) so HTTP
//! handlers can use `state.http`, while background workers call [`client`].

use std::sync::OnceLock;
use std::time::Duration;

use reqwest::Client;

static CLIENT: OnceLock<Client> = OnceLock::new();

/// Build (once) the process-wide pooled client.
pub fn client() -> &'static Client {
    CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent("AraAlert/0.2 (www.ara-alert.com)")
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(8)
            .build()
            .expect("reqwest client configuration is valid")
    })
}
