//! Native host transport to the Chrome extension (SPEC §4.1, phase F1).
//!
//! Chrome launches this same executable as a native messaging host (D01:
//! no extra binary); that relay process (`relay`) forwards framed messages
//! to the ONE IPC server inside the running app (`ipc`, D03), which
//! authenticates it with a per-launch token (D02). `host_manifest` keeps
//! Chrome's host manifest pointing at this executable.
//!
//! F1 is transport only: handshake, keepalive, status. The browser tools
//! that use it arrive in F2.

pub mod framing;
pub mod ipc;
pub mod protocol;

use serde::Serialize;

/// What the app knows about the extension (`extension_status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ExtensionStatus {
    /// No extension has ever completed a handshake with this app.
    NotInstalled,
    /// An extension connected before, none is connected now.
    Disconnected,
    Connected {
        ext_version: String,
    },
    /// The last extension that tried speaks an incompatible protocol;
    /// `update` says which side to update.
    Incompatible {
        ext_version: String,
        update: protocol::Update,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_status_serializes_with_a_state_tag() {
        assert_eq!(
            serde_json::to_value(ExtensionStatus::NotInstalled).unwrap(),
            json!({"state": "not_installed"})
        );
        assert_eq!(
            serde_json::to_value(ExtensionStatus::Disconnected).unwrap(),
            json!({"state": "disconnected"})
        );
        assert_eq!(
            serde_json::to_value(ExtensionStatus::Connected {
                ext_version: "0.1.0".into()
            })
            .unwrap(),
            json!({"state": "connected", "ext_version": "0.1.0"})
        );
        assert_eq!(
            serde_json::to_value(ExtensionStatus::Incompatible {
                ext_version: "0.1.0".into(),
                update: protocol::Update::Extension
            })
            .unwrap(),
            json!({"state": "incompatible", "ext_version": "0.1.0", "update": "extension"})
        );
    }
}
