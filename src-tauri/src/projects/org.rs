//! Only the native /auth/me reply can unlock enterprise project folders.
//! The grant store itself remains complete for revocation and protected roots.
use super::Grant;
use crate::profile::HELMCODE_ID;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

static ACTIVE: Mutex<Option<(PathBuf, Uuid)>> = Mutex::new(None);

pub(crate) fn update(identity: Option<(PathBuf, Uuid)>) {
    if let Ok(mut active) = ACTIVE.lock() {
        *active = identity.filter(|(_, org)| !org.is_nil());
    }
}

pub(super) fn current(dir: &Path) -> Option<Uuid> {
    ACTIVE
        .lock()
        .ok()?
        .as_ref()
        .filter(|(root, _)| root == dir)
        .map(|(_, id)| *id)
}

pub(super) fn prefix(dir: &Path, profile: &str) -> Result<String, String> {
    if profile != HELMCODE_ID {
        return Ok("project-folder-local-".into());
    }
    let org = current(dir).ok_or("unverified_organization")?;
    Ok(format!("project-folder-{org}-"))
}

pub(crate) fn visible(dir: &Path, grant: &Grant) -> bool {
    !grant.id.starts_with("project-folder-")
        || prefix(dir, &grant.profile_id).is_ok_and(|prefix| grant.id.starts_with(&prefix))
}

// Tool execution has already resolved the active account's store.
pub(crate) fn selected(grant: &Grant) -> bool {
    grant.profile_id != HELMCODE_ID
        || !grant.id.starts_with("project-folder-")
        || ACTIVE.lock().is_ok_and(|active| {
            active
                .as_ref()
                .is_some_and(|(_, org)| grant.id.starts_with(&format!("project-folder-{org}-")))
        })
}
