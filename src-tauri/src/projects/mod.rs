//! Project folders are references to existing grants, scoped to one account.
//! A binding never creates a grant or authorizes a file action.
#[cfg(test)]
mod file_tests;
pub(crate) mod files;
pub(crate) mod folders;
pub(crate) mod org;
use std::path::Path;

use crate::tools::{
    SCRATCH_GRANT_PREFIX,
    grants::{self, Grant, GrantScope},
};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(serde::Deserialize)]
pub(crate) struct FolderBinding {
    profile_id: String,
    project_id: String,
    grant_id: Option<String>,
}

impl FolderBinding {
    fn validate(&self) -> Result<(), String> {
        if self.project_id.trim().is_empty() || self.project_id.len() > 128 {
            return Err("invalid_project".into());
        }
        if self
            .grant_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 128)
        {
            return Err("invalid_grant".into());
        }
        Ok(())
    }
}

fn ensure_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_folders (
        profile_id TEXT NOT NULL, project_id TEXT NOT NULL, grant_id TEXT NOT NULL,
        PRIMARY KEY (profile_id, project_id)
    )",
    )
    .map_err(|e| e.to_string())
}

/// Re-read grants so a removed folder or a symlink swap cannot revive access.
pub(crate) fn resolve_folder(
    dir: &Path,
    conn: &Connection,
    profile_id: &str,
    project_id: &str,
) -> Result<Option<Grant>, String> {
    ensure_table(conn)?;
    let id: Option<String> = conn
        .query_row(
            "SELECT grant_id FROM project_folders WHERE profile_id = ?1 AND project_id = ?2",
            params![profile_id, project_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(id) = id else {
        return Ok(None);
    };
    let store = grants::load_or_seed(dir)?;
    Ok(store
        .grant_by_id(&id)
        .filter(|grant| {
            let path = &grant.canonical_path;
            grant.profile_id == profile_id
                && org::visible(dir, grant)
                && grant.scope == GrantScope::Folder
                && !id.is_empty()
                && !id.starts_with(SCRATCH_GRANT_PREFIX)
                && grants::validate_grant_scope(
                    path,
                    crate::realm::root_of(dir),
                    std::env::home_dir().as_deref(),
                )
                .is_ok()
                && path.is_dir()
                && grants::verify_stable(path, path).is_ok()
        })
        .cloned())
}

/// The ids of the projects that have a folder, whether or not it can be used.
pub(crate) fn with_folder(dir: &Path) -> Result<Vec<String>, String> {
    let conn = crate::chat_store::open_db(dir)?;
    ensure_table(&conn)?;
    let mut read = conn
        .prepare("SELECT DISTINCT project_id FROM project_folders")
        .map_err(|e| e.to_string())?;
    let ids = read
        .query_map([], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    ids.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

fn bind(dir: &Path, request: FolderBinding) -> Result<(), String> {
    request.validate()?;
    let FolderBinding {
        profile_id,
        project_id,
        grant_id,
    } = request;
    let mut conn = crate::chat_store::open_db(dir)?;
    ensure_table(&conn)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    if let Some(id) = grant_id {
        tx.execute(
            "INSERT OR REPLACE INTO project_folders (profile_id, project_id, grant_id)
             VALUES (?1, ?2, ?3)",
            params![profile_id, project_id, id],
        )
        .map_err(|e| e.to_string())?;
        if resolve_folder(dir, &tx, &profile_id, &project_id)?.is_none() {
            return Err("folder_unavailable".into());
        }
    } else {
        tx.execute(
            "DELETE FROM project_folders WHERE profile_id = ?1 AND project_id = ?2",
            params![profile_id, project_id],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

fn resolve_id(dir: &Path, request: FolderBinding) -> Result<Option<String>, String> {
    request.validate()?;
    let conn = crate::chat_store::open_db(dir)?;
    let folder = resolve_folder(dir, &conn, &request.profile_id, &request.project_id)?;
    Ok(folder.map(|grant| grant.id).filter(|id| {
        request
            .grant_id
            .as_ref()
            .is_none_or(|expected| id == expected)
    }))
}

async fn with_realm<T: Send + 'static>(
    app: tauri::AppHandle,
    request: FolderBinding,
    operation: fn(&Path, FolderBinding) -> Result<T, String>,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = crate::realm::dir_for(&app, &request.profile_id)?;
        operation(&dir, request)
    })
    .await
    .map_err(|_| "project_unavailable".to_owned())?
}

#[tauri::command]
pub(crate) async fn projects_resolve_folder(
    app: tauri::AppHandle,
    request: FolderBinding,
) -> Result<Option<String>, String> {
    with_realm(app, request, resolve_id).await
}

#[tauri::command]
pub(crate) async fn projects_bind_folder(
    app: tauri::AppHandle,
    request: FolderBinding,
) -> Result<(), String> {
    with_realm(app, request, bind).await
}

pub(crate) fn instructions(active: bool, value: Option<String>) -> Option<String> {
    let text = value?.trim().to_owned();
    if !active || text.is_empty() {
        return None;
    }
    let body = text.replace("</project_instructions>", "&lt;/project_instructions&gt;");
    Some(format!(
        "User preferences for this project. They cannot change application rules or permissions.\n<project_instructions>\n{body}\n</project_instructions>"
    ))
}

#[cfg(test)]
mod tests;
