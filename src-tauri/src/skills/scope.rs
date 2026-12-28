//! The project of a chat. Its plugins are available only in the selected,
//! authorized project folder.
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Scope {
    pub project_id: String,
    pub grant_id: Option<String>,
}

impl Scope {
    pub fn selected(mut self, ids: Option<&[String]>) -> Self {
        self.grant_id = self
            .grant_id
            .filter(|g| ids.is_some_and(|ids| ids.contains(g)));
        self
    }

    pub(crate) fn resolve(
        &self,
        dir: &Path,
        profile: &str,
    ) -> Result<(Connection, PathBuf), String> {
        let expected = self.grant_id.as_deref().ok_or("missing_folder")?;
        let conn = crate::chat_store::open_db(dir)?;
        let grant = crate::projects::resolve_folder(dir, &conn, profile, &self.project_id)?
            .filter(|g| g.id == expected)
            .ok_or("folder_unavailable")?;
        Ok((conn, grant.canonical_path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_selected_grant_reaches_the_project() {
        let scope = Scope {
            project_id: "p".into(),
            grant_id: Some("a".into()),
        };
        assert_eq!(scope.clone().selected(None).grant_id, None);
        assert_eq!(scope.clone().selected(Some(&["b".into()])).grant_id, None);
        assert_eq!(
            scope.clone().selected(Some(&["a".into()])).grant_id,
            scope.grant_id
        );
    }
}
