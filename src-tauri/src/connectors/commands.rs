//! Tauri commands of Settings → Connectors. All async: connecting and the
//! vault never run on the main thread.

use serde::Deserialize;
use tauri::State;

use super::manager::{Change, Manager, SaveOutcome, SaveRequest};
use super::model::Snapshot;
use super::oauth::AuthorizeOutcome;

/// The connector to authorize, or to stop authorizing.
#[derive(Deserialize)]
pub struct AuthorizeRequest {
    pub id: String,
}

/// The active realm's connectors with their live status and tools.
#[tauri::command]
pub async fn connectors_list(manager: State<'_, Manager>) -> Result<Snapshot, String> {
    manager.sync().await;
    Ok(manager.snapshot().await)
}

/// Add or edit a connector: validate, test the connection, then store it
/// and turn it on (`force` skips the test).
#[tauri::command]
pub async fn connectors_save(
    manager: State<'_, Manager>,
    request: SaveRequest,
) -> Result<SaveOutcome, String> {
    manager.save(request).await
}

/// One change from a card or the section header.
#[tauri::command]
pub async fn connectors_change(
    manager: State<'_, Manager>,
    change: Change,
) -> Result<Snapshot, String> {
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
