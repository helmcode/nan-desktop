//! Reading and writing the stored [`PermissionLevel`].

use std::path::Path;

use tauri::AppHandle;

use super::PermissionLevel;
use crate::tools::audit::{self, AuditEntry};
use crate::tools::{self, grants};

/// The stored level of the account whose tools store is in `dir`. A store
/// that cannot be read reads as `Ask` (fail closed).
pub fn stored_level(dir: &Path) -> PermissionLevel {
    grants::load_or_seed(dir).map_or(PermissionLevel::Ask, |store| store.permission_level)
}

/// [`stored_level`] for the running app.
pub fn current_level(app: &AppHandle) -> PermissionLevel {
    tools::data_dir(app).map_or(PermissionLevel::Ask, |dir| stored_level(&dir))
}

/// An audit line of this module: `event`/`action` with its outcome and
/// detail.
pub(super) fn audit_entry(event: &str, action: &str, outcome: &str, detail: String) -> AuditEntry {
    AuditEntry {
        ts: audit::timestamp_now_rfc3339(),
        event: event.into(),
        action: action.into(),
        outcome: outcome.into(),
        grant_id: None,
        profile_id: None,
        detail: Some(detail),
    }
}

/// The audit line of a level change.
pub(super) fn level_audit(outcome: &str, detail: String) -> AuditEntry {
    audit_entry("settings", "permission_level", outcome, detail)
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
}
