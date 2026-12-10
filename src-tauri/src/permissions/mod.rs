//! The global permission level (issue #112): ONE setting decides when the
//! assistant asks before acting, for files, commands, the browser and
//! sharing, based on how risky each action is.
//!
//! - [`PermissionLevel`]: `ask`, `automatic` (the default) or `full`,
//!   stored per account in `tools.json` (`GrantsStore::permission_level`).
//! - [`Risk`]: the risk class of an action.
//! - [`decide`]: the pure decision table every caller goes through.
//! - [`ChatAllows`]: "Allow in this chat", in memory only.
//!
//! What no level changes stays where it is enforced today: the sensitive
//! deny-lists and the app data folder (`tools::grants`), typing passwords,
//! codes or card numbers (`browser::policy`), and the folders, connectors
//! and switches the user turned on.

mod chat_allow;
mod decide;
mod level;
mod risk;

pub use chat_allow::{ChatAllowKey, ChatAllows, ChatOffer, CommitError};
pub use decide::{AskReason, Context, Decision, decide};
pub use level::PermissionLevel;
pub use risk::Risk;

use std::path::Path;

use tauri::{AppHandle, Manager};

use crate::tools::audit::{self, AuditEntry};
use crate::tools::{self, Rejection, ToolsState, grants};

/// The stored level of the account whose tools store is in `dir`. A store
/// that cannot be read reads as `Ask` (fail closed).
pub fn stored_level(dir: &Path) -> PermissionLevel {
    grants::load_or_seed(dir).map_or(PermissionLevel::Ask, |store| store.permission_level)
}

/// [`stored_level`] for the running app.
pub fn current_level(app: &AppHandle) -> PermissionLevel {
    tools::data_dir(app).map_or(PermissionLevel::Ask, |dir| stored_level(&dir))
}

fn level_audit(outcome: &str, detail: String) -> AuditEntry {
    AuditEntry {
        ts: audit::timestamp_now_rfc3339(),
        event: "settings".into(),
        action: "permission_level".into(),
        outcome: outcome.into(),
        grant_id: None,
        profile_id: None,
        detail: Some(detail),
    }
}

/// Store `level` (an explicit choice: the migration marker is set). The
/// change is audited FIRST: if the audit log cannot be written, the level
/// is not changed. The Full-access confirmation happens before, in the
/// command.
pub fn save_level(dir: &Path, level: PermissionLevel) -> Result<(), String> {
    let mut store = grants::load_or_seed(dir)?;
    audit::append(dir, &level_audit("ok", level.as_str().to_string()))?;
    store.permission_level = level;
    store.permission_level_promoted = true;
    grants::save(dir, &store).inspect_err(|err| {
        // Best effort: the line above said it changed; say it did not.
        let _ = audit::append(dir, &level_audit("error", format!("not saved: {err}")));
    })
}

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

/// The stored permission level.
#[tauri::command]
pub async fn permissions_get_level(app: AppHandle) -> Result<PermissionLevel, String> {
    let dir = tools::data_dir(&app)?;
    Ok(grants::load_or_seed(&dir)?.permission_level)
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
        let (title, text, accept) = full_access_dialog();
        tools::off_main_thread(move || tools::native_confirm(&app, title, text, accept, "Cancelar"))
            .await
            .unwrap_or(false)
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

fn allow_in_chat_audit(outcome: &str, detail: String) -> AuditEntry {
    AuditEntry {
        ts: audit::timestamp_now_rfc3339(),
        event: "approve".into(),
        action: "allow_in_chat".into(),
        outcome: outcome.into(),
        grant_id: None,
        profile_id: None,
        detail: Some(detail),
    }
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
            audit::append(
                dir,
                &allow_in_chat_audit(
                    "rejected",
                    format!("{}: {}", rejection.kind, rejection.message),
                ),
            )
            .map_err(|err| Rejection::new("io", err))?;
            return Err(rejection);
        }
    };
    audit::append(
        dir,
        &allow_in_chat_audit(
            "ok",
            format!("allowed in this chat: {}", offer.key.risk.as_str()),
        ),
    )
    .map_err(|err| Rejection::new("io", err))?;
    state
        .approvals
        .allow_in_chat(approval_id, &state.chat_allows)
        .inspect_err(|rejection| {
            let _ = audit::append(
                dir,
                &allow_in_chat_audit(
                    "rejected",
                    format!("not committed: {}: {}", rejection.kind, rejection.message),
                ),
            );
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_is_saved_with_its_marker_and_a_broken_store_reads_as_ask() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(stored_level(tmp.path()), PermissionLevel::Automatic);
        save_level(tmp.path(), PermissionLevel::Full).expect("save");
        let store = grants::load_or_seed(tmp.path()).expect("load");
        assert_eq!(store.permission_level, PermissionLevel::Full);
        assert!(store.permission_level_promoted);
        assert_eq!(stored_level(tmp.path()), PermissionLevel::Full);
        let log = std::fs::read_to_string(tmp.path().join(audit::AUDIT_FILE)).expect("audit");
        assert!(
            log.contains(r#""action":"permission_level""#) && log.contains(r#""detail":"full""#)
        );

        std::fs::write(tmp.path().join(grants::STORE_FILE), "{not json").expect("write");
        assert_eq!(stored_level(tmp.path()), PermissionLevel::Ask);
    }

    #[test]
    fn an_unwritable_audit_log_leaves_the_level_unchanged() {
        let tmp = tempfile::tempdir().expect("tempdir");
        save_level(tmp.path(), PermissionLevel::Ask).expect("save");
        // A directory where the log file should be makes every append fail.
        let log = tmp.path().join(audit::AUDIT_FILE);
        let _ = std::fs::remove_file(&log);
        std::fs::create_dir(&log).expect("block log");
        assert!(save_level(tmp.path(), PermissionLevel::Full).is_err());
        assert_eq!(stored_level(tmp.path()), PermissionLevel::Ask);
    }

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
            .register(Some(state.chat_allows.offer(key.clone())))
            .expect("register");
        let log = tmp.path().join(audit::AUDIT_FILE);
        let _ = std::fs::remove_file(&log);
        std::fs::create_dir(&log).expect("block log");
        let err = allow_in_chat_in(tmp.path(), &state, &offered.id).expect_err("audit fails");
        assert_eq!(err.kind, "io");
        assert!(!state.chat_allows.allows(&key), "nothing allowed");
        assert_eq!(state.approvals.pending_count(), 1, "the card still waits");

        std::fs::remove_dir(&log).expect("unblock log");
        allow_in_chat_in(tmp.path(), &state, &offered.id).expect("allowed");
        assert!(state.chat_allows.allows(&key));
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
