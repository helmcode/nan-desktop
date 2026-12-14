//! The grants one conversation's tool actions validate against, shared by
//! every proposal and by `show_files`, so a file the assistant shows is
//! checked exactly as `read_file` would check it.

use std::path::{Path, PathBuf};

use super::grants::GrantsStore;
use super::{
    Rejection, SCRATCH_GRANT_PREFIX, ToolAction, ToolsState, Validated, effective_store,
    load_store, reject_protected, validate_action, with_session_scratch,
};

/// The grants a conversation's tool actions validate against: its selected
/// grants only. The protected-removal roots stay the FULL set (an unselected
/// grant root is still never deletable) plus the session temp folder.
pub(super) struct ActionScope {
    store: GrantsStore,
    protect: GrantsStore,
}

impl ActionScope {
    pub(super) fn new(
        full: GrantsStore,
        state: &ToolsState,
        profile_id: &str,
        conversation_id: Option<i64>,
        with_scratch: bool,
    ) -> Result<Self, Rejection> {
        let store =
            effective_store(&full, state, profile_id, conversation_id).and_then(|store| {
                with_session_scratch(store, state, profile_id, conversation_id, with_scratch)
            })?;
        let mut protect = full;
        let scratch = store
            .grants
            .iter()
            .filter(|g| g.id.starts_with(SCRATCH_GRANT_PREFIX));
        protect.grants.extend(scratch.cloned());
        Ok(ActionScope { store, protect })
    }

    /// The scope `read_file` uses in this conversation.
    pub(super) fn for_reading(
        dir: &Path,
        state: &ToolsState,
        profile_id: &str,
        conversation_id: i64,
    ) -> Result<Self, Rejection> {
        ActionScope::new(
            load_store(dir)?,
            state,
            profile_id,
            Some(conversation_id),
            false,
        )
    }

    pub(super) fn validate(
        &self,
        dir: &Path,
        profile_id: &str,
        action: &ToolAction,
    ) -> Result<Validated, Rejection> {
        reject_protected(
            dir,
            &self.protect,
            validate_action(&self.store, profile_id, action)?,
        )
    }

    /// Check `path` exactly as a `read_file` proposal would. Returns the
    /// root of the grant that covers it and the canonical path.
    pub(super) fn authorize_read(
        &self,
        dir: &Path,
        profile_id: &str,
        path: &str,
    ) -> Result<(PathBuf, PathBuf), Rejection> {
        let validated = self.validate(
            dir,
            profile_id,
            &ToolAction::ReadFile {
                path: path.to_string(),
            },
        )?;
        let grant = validated
            .grant_id
            .as_deref()
            .and_then(|id| self.store.grant_by_id(id));
        match (grant, validated.canonical_path) {
            (Some(grant), Some(canonical)) => Ok((grant.canonical_path.clone(), canonical)),
            _ => Err(Rejection::new("no_grant", "no grant covers this path")),
        }
    }
}
