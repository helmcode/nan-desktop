//! Tauri commands for the connectors of plugins. All async: connecting and the
//! vault never run on the main thread.

use serde::Deserialize;
use tauri::State;

use super::manager::{Change, Manager};
use super::oauth::AuthorizeOutcome;

/// The connector to authorize, or to stop authorizing.
#[derive(Deserialize)]
pub struct AuthorizeRequest {
    pub id: String,
}

/// Change one connector.
#[tauri::command]
pub async fn connectors_change(manager: State<'_, Manager>, change: Change) -> Result<(), String> {
    manager.change(change).await
}

/// Authorize a connector in the browser. Runs until the browser comes back,
/// five minutes pass or the user cancels.
#[tauri::command]
pub async fn connectors_authorize(
    manager: State<'_, Manager>,
    request: AuthorizeRequest,
) -> Result<AuthorizeOutcome, String> {
    manager.authorize(&request.id).await
}

/// Cancel the authorization of a connector that is waiting for the browser.
#[tauri::command]
pub async fn connectors_authorize_cancel(
    manager: State<'_, Manager>,
    request: AuthorizeRequest,
) -> Result<(), String> {
    manager.cancel_authorization(&request.id).await;
    Ok(())
}

/// The chat window's language, so that servers can write in it.
#[tauri::command]
pub async fn connectors_set_language(
    manager: State<'_, Manager>,
    language: String,
) -> Result<(), String> {
    manager.set_language(&language);
    Ok(())
}
