//! Reading, writing and migrating the stored [`PermissionLevel`].

use std::path::Path;

use tauri::AppHandle;

use super::PermissionLevel;
use super::audit::level_audit;
use crate::tools;
use crate::tools::audit;
use crate::tools::grants::{self, GrantsStore};

/// The stored level of the account whose tools store is in `dir`. A store
/// that cannot be read reads as `Ask` (fail closed).
pub fn stored_level(dir: &Path) -> PermissionLevel {
    grants::load_or_seed(dir).map_or(PermissionLevel::Ask, |store| store.permission_level)
}

/// [`stored_level`] for the running app.
pub fn current_level(app: &AppHandle) -> PermissionLevel {
    tools::data_dir(app).map_or(PermissionLevel::Ask, |dir| stored_level(&dir))
}

/// The one-shot level migration, run on load while
/// `permission_level_promoted` is unset: every store written before the
/// level existed starts at `Automatic`, and the marker makes a later
/// explicit choice stick. A stored level this version does not know stays
/// `Ask` (fail closed). `raw` is the stored JSON the store was parsed from.
pub fn migrate_level(store: &mut GrantsStore, raw: &serde_json::Value) {
    if store.permission_level_promoted {
        return;
    }
    if !has_unknown_level(raw) {
        store.permission_level = PermissionLevel::Automatic;
    }
    store.permission_level_promoted = true;
}

/// The stored `permission_level` is present but not one this version
/// knows (it then loads as `Ask`).
fn has_unknown_level(raw: &serde_json::Value) -> bool {
    raw.get("permission_level").is_some_and(|level| {
        level
            .as_str()
            .and_then(PermissionLevel::from_name)
            .is_none()
    })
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
    use crate::tools::grants::{STORE_VERSION, parse_store};

    #[test]
    fn every_old_store_is_moved_to_automatic_once_and_an_explicit_choice_sticks() {
        let old = |extra: &str| {
            format!(
                r#"{{"version":{STORE_VERSION},"tools_allow_run_command":true,"run_command_promoted":true,{extra}"grants":[{{"id":"g1","canonical_path":"/tmp/a","granted_at":"t","profile_id":"nan","mode":"ask"}},{{"id":"cw","canonical_path":"/Users/a","granted_at":"t","profile_id":"nan","scope":"computer_wide","mode":"allow"}}]}}"#
            )
        };
        for extra in [
            "",
            r#""browser_mode":"ask","browser_mode_promoted":true,"#,
            r#""browser_mode":"allow","browser_mode_promoted":true,"browser_guard":false,"#,
            r#""permission_level":"ask","#,
            r#""permission_level":"full","#,
        ] {
            let store = parse_store(&old(extra)).expect(extra);
            assert_eq!(
                store.permission_level,
                PermissionLevel::Automatic,
                "{extra}"
            );
            assert!(store.permission_level_promoted, "{extra}");
            assert_eq!(store.grants.len(), 2, "{extra}");
        }
        let mut chosen = parse_store(&old("")).expect("old");
        chosen.permission_level = PermissionLevel::Ask;
        let json = serde_json::to_string(&chosen).expect("json");
        assert_eq!(
            parse_store(&json).expect("reload").permission_level,
            PermissionLevel::Ask
        );
    }

    #[test]
    fn an_unknown_level_loads_as_ask_with_or_without_the_marker() {
        for value in [r#""yolo""#, r#""FULL""#, "3", "null", "{}"] {
            for marker in [
                "",
                r#","permission_level_promoted":false"#,
                r#","permission_level_promoted":true"#,
            ] {
                let raw = format!(
                    r#"{{"version":{STORE_VERSION},"permission_level":{value}{marker},"grants":[]}}"#
                );
                let store = parse_store(&raw).expect("load");
                assert_eq!(
                    store.permission_level,
                    PermissionLevel::Ask,
                    "{value} {marker}"
                );
                assert!(store.permission_level_promoted, "{value} {marker}");
            }
        }
    }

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
    fn the_migration_runs_once_and_leaves_a_marked_store_alone() {
        let mut store = grants::default_store();
        store.permission_level = PermissionLevel::Full;
        store.permission_level_promoted = false;
        migrate_level(
            &mut store,
            &serde_json::json!({ "permission_level": "full" }),
        );
        assert_eq!(store.permission_level, PermissionLevel::Automatic);
        assert!(store.permission_level_promoted);

        store.permission_level = PermissionLevel::Full;
        migrate_level(
            &mut store,
            &serde_json::json!({ "permission_level": "full" }),
        );
        assert_eq!(
            store.permission_level,
            PermissionLevel::Full,
            "marked: kept"
        );

        let mut unknown = grants::default_store();
        unknown.permission_level = PermissionLevel::Ask;
        unknown.permission_level_promoted = false;
        migrate_level(
            &mut unknown,
            &serde_json::json!({ "permission_level": "yolo" }),
        );
        assert_eq!(unknown.permission_level, PermissionLevel::Ask);
        assert!(unknown.permission_level_promoted);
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
