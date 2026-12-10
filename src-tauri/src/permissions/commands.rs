//! The IPC commands of the permission level and "Allow in this chat".

use std::path::Path;

use tauri::{AppHandle, Manager};

use super::audit::{audit_entry, level_audit};
use super::{PermissionLevel, current_level, save_level};
use crate::tools::audit;
use crate::tools::{self, Rejection, ToolsState, grants};

/// The native confirmation for Full access (title, text, accept). Spanish
/// like every core dialog.
fn full_access_dialog() -> (&'static str, String, &'static str) {
    (
        "Acceso total",
        "El asistente hará todo SIN preguntarte: crear, cambiar, mover y BORRAR \
         archivos, ejecutar órdenes, compartir archivos como enlace y enviar, publicar \
         o borrar en páginas web.\n\nLas páginas web y otros contenidos de fuera pueden \
         contener texto pensado para engañar al asistente.\n\nEntrar en cuentas, pagar y \
         abrir direcciones de tu red local seguirán preguntando. Los datos de esta \
         aplicación y los archivos sensibles siguen bloqueados. Puedes bajar el nivel \
         cuando quieras."
            .to_string(),
        "Activar acceso total",
    )
}

/// The stored permission level, read like every decision reads it: a store
/// that cannot be read reads as `Ask`.
#[tauri::command]
pub async fn permissions_get_level(app: AppHandle) -> Result<PermissionLevel, String> {
    Ok(current_level(&app))
}

/// Set the permission level (`"ask"`, `"automatic"`, `"full"`). Raising it
/// to Full opens a NATIVE dialog the renderer cannot fake (not asked again
/// when Full is already stored); cancelling it keeps the stored level.
/// Lowering never asks. Returns the level stored afterwards.
#[tauri::command]
pub async fn permissions_set_level(
    app: AppHandle,
    level: String,
) -> Result<PermissionLevel, String> {
    let level = PermissionLevel::parse(&level)?;
    let dir = tools::data_dir(&app)?;
    set_level_in(&dir, level, || async move {
        tools::confirm_dialog(&app, full_access_dialog()).await
    })
    .await
}

/// [`permissions_set_level`] on `dir`: Full access needs `confirm_full`
/// to say yes (the native dialog in the app); a no keeps the stored level
/// and is audited. Returns the level in force afterwards.
async fn set_level_in<F, Fut>(
    dir: &Path,
    level: PermissionLevel,
    confirm_full: F,
) -> Result<PermissionLevel, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let stored = grants::load_or_seed(dir)?.permission_level;
    if level == stored {
        return Ok(stored);
    }
    if level == PermissionLevel::Full && !confirm_full().await {
        audit::append(
            dir,
            &level_audit(
                "ignored",
                "full access declined in the native dialog".into(),
            ),
        )?;
        return Ok(stored);
    }
    save_level(dir, level)?;
    Ok(level)
}

/// Audit one "Allow in this chat" answer.
fn allow_in_chat_audit(dir: &Path, outcome: &str, detail: String) -> Result<(), String> {
    audit::append(
        dir,
        &audit_entry("approve", "allow_in_chat", outcome, detail),
    )
}

/// Answer a pending approval card with "Allow in this chat": the action
/// runs, and the same action class on the same resource stops asking in
/// that conversation until it is deleted, the account switches or the app
/// quits. Only a request the core created with that offer can be answered
/// this way. Order (fail closed): the offer is looked up, the answer is
/// audited, and only then is it committed; an audit failure leaves the card
/// pending and nothing allowed.
#[tauri::command]
pub async fn permissions_allow_in_chat(
    app: AppHandle,
    approval_id: String,
) -> Result<(), Rejection> {
    let state = app.state::<ToolsState>();
    let dir = tools::data_dir(&app).map_err(|err| Rejection::new("io", err))?;
    allow_in_chat_in(&dir, &state, &approval_id)
}

/// [`permissions_allow_in_chat`] without the app (tested directly).
pub(crate) fn allow_in_chat_in(
    dir: &Path,
    state: &ToolsState,
    approval_id: &str,
) -> Result<(), Rejection> {
    let offer = match state.approvals.chat_offer(approval_id) {
        Ok(offer) => offer,
        Err(rejection) => {
            allow_in_chat_audit(
                dir,
                "rejected",
                format!("{}: {}", rejection.kind, rejection.message),
            )
            .map_err(|err| Rejection::new("io", err))?;
            return Err(rejection);
        }
    };
    allow_in_chat_audit(
        dir,
        "ok",
        format!("allowed in this chat: {}", offer.key.risk.as_str()),
    )
    .map_err(|err| Rejection::new("io", err))?;
    state
        .approvals
        .allow_in_chat(approval_id, &state.permissions.chat_allows)
        .inspect_err(|rejection| {
            let _ = allow_in_chat_audit(
                dir,
                "rejected",
                format!("not committed: {}: {}", rejection.kind, rejection.message),
            );
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::store::stored_level;
    use crate::permissions::{ChatAllowKey, Risk};

    #[test]
    fn full_access_is_stored_only_when_the_dialog_says_yes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        save_level(tmp.path(), PermissionLevel::Automatic).expect("save");

        let kept = tauri::async_runtime::block_on(set_level_in(
            tmp.path(),
            PermissionLevel::Full,
            || async { false },
        ))
        .expect("cancelled");
        assert_eq!(kept, PermissionLevel::Automatic);
        assert_eq!(stored_level(tmp.path()), PermissionLevel::Automatic);
        let log = std::fs::read_to_string(tmp.path().join(audit::AUDIT_FILE)).expect("audit");
        assert!(log.contains(r#""outcome":"ignored""#), "{log}");

        let full = tauri::async_runtime::block_on(set_level_in(
            tmp.path(),
            PermissionLevel::Full,
            || async { true },
        ))
        .expect("accepted");
        assert_eq!(full, PermissionLevel::Full);
        assert_eq!(stored_level(tmp.path()), PermissionLevel::Full);

        // Lowering the level never asks.
        let ask = tauri::async_runtime::block_on(set_level_in(
            tmp.path(),
            PermissionLevel::Ask,
            || async { panic!("no dialog to lower the level") },
        ))
        .expect("lowered");
        assert_eq!(ask, PermissionLevel::Ask);
    }

    #[test]
    fn allow_in_chat_commits_only_an_offered_card_and_only_after_the_audit() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let state = ToolsState::default();
        let key = ChatAllowKey::new(3, Risk::FileChange, "g1");

        let plain = state.approvals.register(None).expect("register");
        let err = allow_in_chat_in(tmp.path(), &state, &plain.id).expect_err("not offered");
        assert_eq!(err.kind, "not_offered");
        drop(plain);

        let offered = state
            .approvals
            .register(Some(state.permissions.chat_allows.offer(key.clone())))
            .expect("register");
        let log = tmp.path().join(audit::AUDIT_FILE);
        let _ = std::fs::remove_file(&log);
        std::fs::create_dir(&log).expect("block log");
        let err = allow_in_chat_in(tmp.path(), &state, &offered.id).expect_err("audit fails");
        assert_eq!(err.kind, "io");
        assert!(
            !state.permissions.chat_allows.allows(&key),
            "nothing allowed"
        );
        assert_eq!(state.approvals.pending_count(), 1, "the card still waits");

        std::fs::remove_dir(&log).expect("unblock log");
        allow_in_chat_in(tmp.path(), &state, &offered.id).expect("allowed");
        assert!(state.permissions.chat_allows.allows(&key));
        let text = std::fs::read_to_string(&log).expect("audit");
        assert!(text.contains(r#""action":"allow_in_chat""#) && text.contains("file_change"));
    }

    #[test]
    fn the_full_access_dialog_names_deletes_sends_and_what_still_asks() {
        let (title, text, accept) = full_access_dialog();
        assert_eq!(title, "Acceso total");
        assert!(text.contains("BORRAR") && text.contains("publicar"));
        assert!(text.contains("Entrar en cuentas, pagar"));
        assert_eq!(accept, "Activar acceso total");
    }
}
