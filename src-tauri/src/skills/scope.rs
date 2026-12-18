//! Project skills are available only in the selected, authorized project folder.
use std::path::{Path, PathBuf};

use super::{
    catalog::{Candidate, local_candidate},
    project::{self, ProjectSkill},
};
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

    pub fn approved(&self, dir: &Path, profile: &str) -> Vec<Candidate> {
        self.try_approved(dir, profile).unwrap_or_default()
    }

    pub fn try_approved(&self, dir: &Path, profile: &str) -> Result<Vec<Candidate>, String> {
        if self.grant_id.is_none() {
            return Ok(Vec::new());
        }
        let (conn, root) = self.resolve(dir, profile)?;
        let folder = project::skills_dir(&root);
        Ok(project::list(&conn, &self.project_id, &root)?
            .into_iter()
            .filter(|row| row.approved)
            .map(|row| local_candidate(&folder, row.local))
            .collect())
    }

    pub fn read_file(
        &self,
        dir: &Path,
        profile: &str,
        id: &str,
        path: &str,
    ) -> Result<Vec<u8>, String> {
        let (conn, root) = self.resolve(dir, profile)?;
        project::read_file(&conn, &self.project_id, &root, id, path)
    }

    pub(crate) fn active(&self, app: &tauri::AppHandle) -> Result<(Connection, PathBuf), String> {
        let dir = crate::realm::active_dir(app)?;
        let store = crate::profile::load_or_seed(crate::realm::root_of(&dir))?;
        let (profile, user) = store.active_binding().ok_or("signed_out")?;
        if dir.file_name().and_then(|p| p.to_str()) != Some(user.realm.as_str()) {
            return Err("signed_out".into());
        }
        self.resolve(&dir, profile)
    }
}

#[tauri::command]
pub async fn skills_project_list(
    app: tauri::AppHandle,
    request: Scope,
) -> Result<Vec<ProjectSkill>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (conn, root) = request.active(&app)?;
        project::list(&conn, &request.project_id, &root)
    })
    .await
    .map_err(|_| "project_unavailable".to_owned())?
}

#[derive(Deserialize)]
pub struct Approval {
    #[serde(flatten)]
    scope: Scope,
    id: String,
    connected: bool,
}

#[tauri::command]
pub async fn skills_project_approve(
    app: tauri::AppHandle,
    request: Approval,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (conn, root) = request.scope.active(&app)?;
        project::approve(
            &conn,
            &request.scope.project_id,
            &root,
            &request.id,
            request.connected,
        )
    })
    .await
    .map_err(|_| "project_unavailable".to_owned())?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_selected_project_grant_can_reach_local_skills() {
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
