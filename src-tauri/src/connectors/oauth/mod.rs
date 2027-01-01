//! OAuth for connectors with automatic authentication. Discovery, dynamic
//! client registration, PKCE, the resource indicator and token refresh come
//! from rmcp's `auth` module; this module adds the vault-backed token store,
//! the loopback redirect, the hand-off to the browser and a per-connector
//! limit on failed attempts. Tokens and client secrets live only in the
//! vault and only travel to the connector's own authorization server.

mod clients;
mod flow;
mod identity;
mod limit;
mod loopback;
#[cfg(test)]
pub mod mock;
mod storage;

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

pub use clients::built_in;
pub(super) use flow::secure_page;
pub use flow::{Authorization, ClientSettings, Login, Revocation, authorize};
pub use limit::Limiter;
pub use storage::{forget, generation};

/// How long the user has to finish in the browser.
pub const AUTHORIZE_TIMEOUT: Duration = Duration::from_secs(300);

/// How long signing out or deleting waits for the server to revoke tokens.
pub const REVOKE_TIMEOUT: Duration = Duration::from_secs(5);

/// How an authorization ended. The dialog shows one message per case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum AuthorizeOutcome {
    Authorized,
    Cancelled,
    TimedOut,
    /// The user or the authorization server refused (`access_denied`).
    Rejected,
    /// The authorization server answered with another OAuth error code,
    /// such as `invalid_request` for a redirect URI it does not accept.
    Refused {
        error: String,
    },
    /// The server registers no clients and no client ID is set.
    NoRegistration,
    /// Discovery, the browser, the token exchange or the vault failed.
    Failed,
    /// Too many failed attempts in a row: wait `retry_after_secs`.
    Limited {
        retry_after_secs: u64,
    },
}

type OpenFn = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Opens an authorization page and says how long to wait for it.
#[derive(Clone)]
pub struct Browser {
    open: OpenFn,
    pub timeout: Duration,
}

impl Browser {
    pub fn new(
        open: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static,
        timeout: Duration,
    ) -> Self {
        Self {
            open: Arc::new(open),
            timeout,
        }
    }

    /// The system browser.
    pub fn system(app: tauri::AppHandle) -> Self {
        Self::new(
            move |url| {
                use tauri_plugin_opener::OpenerExt;
                app.opener()
                    .open_url(url, None::<String>)
                    .map_err(|e| e.to_string())
            },
            AUTHORIZE_TIMEOUT,
        )
    }

    pub fn open(&self, url: &str) -> Result<(), String> {
        (self.open)(url)
    }
}
