//! The Chrome extension is the assistant's browser but cannot act: not
//! installed, Chrome closed, or a version the app does not speak.
//!
//! The model gets an error that says which case it is, with the
//! extension's name and its Chrome Web Store address, so it can tell the
//! user what to do. The chat gets [`EVENT`] and shows a card with the
//! store link and a shortcut to Settings > Browser.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::tools;
use crate::native_host::protocol::Update;
use crate::native_host::{EXTENSION_NAME, ExtensionStatus, store_url};

/// Sent to the main window when a browser action finds no usable
/// extension.
pub const EVENT: &str = "browser://extension-missing";

#[derive(Debug, Clone, Serialize)]
struct Missing<'a> {
    conversation_id: i64,
    #[serde(flatten)]
    status: &'a ExtensionStatus,
}

/// Whether the extension cannot take a request now. Pure.
pub fn unavailable(status: &ExtensionStatus) -> bool {
    !matches!(status, ExtensionStatus::Connected { .. })
}

/// Tell the chat of `conversation_id` that its browser action found no
/// usable extension.
pub fn notify(app: &AppHandle, conversation_id: i64, status: &ExtensionStatus) {
    let _ = app.emit_to(
        super::MAIN_LABEL,
        EVENT,
        Missing {
            conversation_id,
            status,
        },
    );
}

/// The tool error for the model, by what the app knows about the
/// extension. Pure.
pub fn error_for_model(status: &ExtensionStatus) -> String {
    let settings =
        "or to switch the assistant's browser back to the in-app one in Settings > Browser";
    let stop = "Do not use the browser again in this answer.";
    let store = store_url();
    match status {
        ExtensionStatus::NotInstalled => tools::error(
            "extension_not_installed",
            &format!(
                "The NaN browser extension is not installed in the user's Chrome, so the browser \
                 tools cannot work. Ask the user to install the Chrome extension called \
                 \"{EXTENSION_NAME}\" from the Chrome Web Store ({store}) and keep the NaN app \
                 open (it connects by itself), {settings}. Give them that address as it is. {stop}"
            ),
        ),
        ExtensionStatus::Disconnected => tools::error(
            "extension_not_connected",
            &format!(
                "The NaN extension is installed but not connected to the app: Chrome is probably \
                 closed. Ask the user to open Chrome (the extension \"{EXTENSION_NAME}\" connects \
                 by itself while the NaN app is open), {settings}. {stop}"
            ),
        ),
        ExtensionStatus::Incompatible {
            update: Update::Extension,
            ..
        } => tools::error(
            "extension_outdated",
            &format!(
                "The NaN extension in the user's Chrome is too old for this app. Chrome usually \
                 updates it by itself; ask the user to update the extension \"{EXTENSION_NAME}\" \
                 from the Chrome Web Store ({store}), {settings}. {stop}"
            ),
        ),
        ExtensionStatus::Incompatible {
            update: Update::App,
            ..
        } => tools::error(
            "app_outdated",
            &format!(
                "The NaN extension in the user's Chrome is newer than this app. Ask the user to \
                 update the NaN app, {settings}. {stop}"
            ),
        ),
        ExtensionStatus::Connected { .. } => tools::error(
            "extension_not_connected",
            "The connection with the NaN extension in Chrome was lost during the action. Try \
             once more; if it fails again, ask the user to check that Chrome is open.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn incompatible(update: Update) -> ExtensionStatus {
        ExtensionStatus::Incompatible {
            ext_version: "0.1.0".into(),
            update,
        }
    }

    fn code(text: &str) -> String {
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(value["ok"], false);
        value["error"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_missing_extension_tells_the_model_its_name_and_where_to_install_it() {
        let text = error_for_model(&ExtensionStatus::NotInstalled);
        assert_eq!(code(&text), "extension_not_installed");
        assert!(text.contains(&store_url()), "{text}");
        assert!(text.contains(r#"\"NaN\""#), "{text}");
        assert!(text.contains("Settings > Browser"), "{text}");
        assert!(text.contains("Do not use the browser again"), "{text}");
    }

    #[test]
    fn an_installed_extension_without_chrome_asks_to_open_chrome_not_to_install() {
        let text = error_for_model(&ExtensionStatus::Disconnected);
        assert_eq!(code(&text), "extension_not_connected");
        assert!(text.contains("open Chrome"), "{text}");
        assert!(!text.contains(&store_url()), "{text}");
        assert!(!text.contains("install the"), "{text}");
    }

    #[test]
    fn a_version_mismatch_names_the_side_to_update() {
        let old_extension = error_for_model(&incompatible(Update::Extension));
        assert_eq!(code(&old_extension), "extension_outdated");
        assert!(old_extension.contains(&store_url()));
        let old_app = error_for_model(&incompatible(Update::App));
        assert_eq!(code(&old_app), "app_outdated");
        assert!(old_app.contains("update the NaN app"));
        assert!(!old_app.contains(&store_url()));
    }

    #[test]
    fn a_connection_lost_mid_action_may_be_retried() {
        let text = error_for_model(&ExtensionStatus::Connected {
            ext_version: "1.0.0".into(),
        });
        assert_eq!(code(&text), "extension_not_connected");
        assert!(text.contains("Try once more"), "{text}");
    }

    #[test]
    fn only_a_connected_extension_is_available() {
        assert!(unavailable(&ExtensionStatus::NotInstalled));
        assert!(unavailable(&ExtensionStatus::Disconnected));
        assert!(unavailable(&incompatible(Update::App)));
        assert!(!unavailable(&ExtensionStatus::Connected {
            ext_version: "1.0.0".into()
        }));
    }

    #[test]
    fn the_chat_event_carries_the_conversation_and_the_extension_state() {
        let missing = |status: &ExtensionStatus| {
            serde_json::to_value(Missing {
                conversation_id: 4,
                status,
            })
            .unwrap()
        };
        assert_eq!(
            missing(&ExtensionStatus::NotInstalled),
            serde_json::json!({"conversation_id": 4, "state": "not_installed"})
        );
        assert_eq!(
            missing(&incompatible(Update::Extension)),
            serde_json::json!({
                "conversation_id": 4,
                "state": "incompatible",
                "ext_version": "0.1.0",
                "update": "extension",
            })
        );
    }
}
