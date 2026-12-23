//! The connector data model: what is stored in the realm and what the
//! renderer receives. Secrets never appear in any of these types.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Longest connector name the dialog accepts (in characters).
pub const MAX_NAME_LEN: usize = 50;
/// Longest URL the dialog accepts (in bytes).
pub const MAX_URL_LEN: usize = 2048;
/// Above this many enabled tools the section shows a soft warning.
pub const TOOL_WARNING_LIMIT: usize = 40;

/// Who a connector belongs to. Only `Mine` is created in this phase; the
/// other origins arrive with shared and organization connectors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    Mine,
    Shared,
    Org,
}

/// How the app authenticates to the server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    /// No credentials of the user's own. Connects when the server asks for
    /// none; a 401 means the server wants OAuth, authorized in the browser.
    #[default]
    Automatic,
    Bearer,
    Headers,
    None,
}

/// Per-connector preferences of the signed-in user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorPrefs {
    #[serde(default)]
    pub enabled: bool,
    /// The server requires credentials but authentication is set to None.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auth_blocked: bool,
    /// A new automatic connector awaiting its first authorization.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending_setup: bool,
    #[serde(default)]
    pub disabled_tools: BTreeSet<String>,
}

/// The whole `connectors.json` of one realm. Files written by development
/// builds may carry `default_mode` and per-connector `permission_mode`:
/// serde ignores them and they are not written back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorsFile {
    #[serde(default)]
    pub connectors: Vec<ConnectorDef>,
    #[serde(default)]
    pub prefs: BTreeMap<String, ConnectorPrefs>,
}

/// One connector as stored in `connectors.json`. Header names are kept
/// (lowercase) so the dialog can list them; their values are in the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorDef {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub origin: Origin,
    #[serde(default)]
    pub auth: AuthKind,
    #[serde(default)]
    pub header_names: Vec<String>,
    /// OAuth client settings from Advanced (automatic authentication only).
    #[serde(default, skip_serializing_if = "OAuthSettings::is_empty")]
    pub oauth: OAuthSettings,
}

/// The OAuth client a connector registers as. Empty means dynamic client
/// registration with the scopes the server suggests. The client secret
/// itself is in the vault; `has_secret` only says one is stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_secret: bool,
}

impl OAuthSettings {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Why a connector is in the error state. The renderer maps each to a
/// translated sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// "Can't reach the server": network, DNS, TLS, timeouts, 5xx.
    Unreachable,
    /// "The server rejected the credentials": 401/403.
    CredentialsRejected,
    /// "This URL is not an MCP server".
    NotMcp,
    /// A secret the connector needs is not in the vault (new device, vault
    /// reset, signed out of the connector).
    MissingCredentials,
    Other,
}

impl FailReason {
    /// Whether the manager keeps retrying with backoff.
    pub fn retryable(self) -> bool {
        matches!(self, Self::Unreachable | Self::Other)
    }
}

/// Connection state shown on the card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Off,
    /// On, in a project that is not in use.
    Idle,
    Connecting,
    Connected,
    NeedsAuthorization,
    Error {
        reason: FailReason,
    },
}

/// A tool as the dialog lists it after a successful test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolInfo {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
}

/// A tool on a card, with the user's switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolView {
    #[serde(flatten)]
    pub info: ToolInfo,
    pub enabled: bool,
}

/// One card of Settings → Connectors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectorView {
    pub id: String,
    pub name: String,
    pub url: String,
    pub origin: Origin,
    /// The signed-in user may edit and delete it.
    pub owner: bool,
    pub auth: AuthKind,
    pub header_names: Vec<String>,
    pub oauth: OAuthSettings,
    pub enabled: bool,
    pub status: Status,
    pub tools: Vec<ToolView>,
}

/// Everything the section renders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub connectors: Vec<ConnectorView>,
    /// Enabled tools of connected, enabled connectors.
    pub enabled_tools: usize,
    pub tool_warning_limit: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_reads_as_defaults() {
        let file: ConnectorsFile = serde_json::from_str("{}").unwrap();
        assert_eq!(file, ConnectorsFile::default());
    }

    #[test]
    fn an_old_file_with_modes_loads_and_never_writes_them_again() {
        let old = r#"{
            "connectors": [],
            "prefs": {"c1": {"enabled": true, "permission_mode": "allow", "disabled_tools": ["x"]}},
            "default_mode": "allow"
        }"#;
        let file: ConnectorsFile = serde_json::from_str(old).unwrap();
        let prefs = &file.prefs["c1"];
        assert!(prefs.enabled && prefs.disabled_tools.contains("x"));
        let written = serde_json::to_string(&file).unwrap();
        assert!(!written.contains("permission_mode") && !written.contains("default_mode"));
    }

    #[test]
    fn a_minimal_definition_defaults_to_mine_and_automatic() {
        let def: ConnectorDef =
            serde_json::from_str(r#"{"id":"a","name":"Docs","url":"https://x.test/mcp"}"#).unwrap();
        assert_eq!(def.origin, Origin::Mine);
        assert_eq!(def.auth, AuthKind::Automatic);
        assert!(def.header_names.is_empty());
        assert!(def.oauth.is_empty());
    }

    #[test]
    fn oauth_settings_are_stored_only_when_set() {
        let def: ConnectorDef =
            serde_json::from_str(r#"{"id":"a","name":"Docs","url":"https://x.test/mcp"}"#).unwrap();
        let stored = serde_json::to_value(&def).unwrap();
        assert!(stored.get("oauth").is_none());

        let def = ConnectorDef {
            oauth: OAuthSettings {
                client_id: Some("app".into()),
                scopes: vec!["read".into()],
                has_secret: true,
            },
            ..def
        };
        let stored = serde_json::to_value(&def).unwrap();
        assert_eq!(
            stored["oauth"],
            serde_json::json!({"client_id": "app", "scopes": ["read"], "has_secret": true})
        );
        let back: ConnectorDef = serde_json::from_value(stored).unwrap();
        assert_eq!(back, def);
    }

    #[test]
    fn status_serializes_with_a_state_tag() {
        let error = Status::Error {
            reason: FailReason::NotMcp,
        };
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({"state": "error", "reason": "not_mcp"})
        );
        assert_eq!(
            serde_json::to_value(Status::NeedsAuthorization).unwrap(),
            serde_json::json!({"state": "needs_authorization"})
        );
    }

    #[test]
    fn a_card_tool_serializes_flat() {
        let tool = ToolView {
            info: ToolInfo {
                name: "echo".into(),
                title: None,
                description: Some("Echo".into()),
            },
            enabled: false,
        };
        assert_eq!(
            serde_json::to_value(&tool).unwrap(),
            serde_json::json!({"name": "echo", "title": null, "description": "Echo", "enabled": false})
        );
    }

    #[test]
    fn only_network_failures_are_retried() {
        assert!(FailReason::Unreachable.retryable());
        assert!(FailReason::Other.retryable());
        assert!(!FailReason::CredentialsRejected.retryable());
        assert!(!FailReason::NotMcp.retryable());
        assert!(!FailReason::MissingCredentials.retryable());
    }
}
