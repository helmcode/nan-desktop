//! Read-only discovery of project skills. The caller supplies the current,
//! authorized canonical project root and the active account's database.
//! Only the bytes reviewed in that project can be used after approval.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::{
    BundleFile, MAX_DESCRIPTION_CHARS, MAX_TITLE_CHARS, SKILL_MD, Skill,
    context::PROJECT_PREFIX,
    hash_parts, import, is_valid_name, layout, parse_skill_md_strict, refuse_secret,
    store::{FileEntry, LocalSkill, skill_md_extras},
    to_nfc, without_order_heading,
};
use crate::tools::grants;

const UNAVAILABLE: &str = "project_skill_unavailable";

#[derive(Debug, Serialize)]
pub struct ProjectSkill {
    /// Until approval, connected is only the suggested switch position.
    #[serde(flatten)]
    pub local: LocalSkill,
    pub approved: bool,
}

pub fn skills_dir(root: &Path) -> PathBuf {
    root.join(".nan").join("skills")
}

fn ensure_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_skill_approvals (
        project TEXT NOT NULL, root BLOB NOT NULL, name TEXT NOT NULL,
        skill_id TEXT NOT NULL, connected INTEGER NOT NULL,
        PRIMARY KEY(project, root, name)
    )",
    )
    .map_err(|e| e.to_string())
}

/// What an approval is for: these files, in this place.
pub(super) fn identity(project: &str, root: &Path, name: &str, files: &[BundleFile]) -> String {
    let place = [
        project.as_bytes(),
        root.as_os_str().as_encoded_bytes(),
        name.as_bytes(),
    ];
    let files = files
        .iter()
        .flat_map(|file| [file.path.as_bytes(), &file.bytes]);
    format!(
        "{PROJECT_PREFIX}{}",
        hash_parts(place.into_iter().chain(files))
    )
}

/// Never follow a symlink in the project prefix, skill folder or resources.
fn snapshot(root: &Path, name: &str) -> Option<Vec<BundleFile>> {
    if !is_valid_name(name) || !layout::is_valid_segment(name) {
        return None;
    }
    let dir = skills_dir(root).join(name);
    grants::reject_symlink_components(&dir).ok()?;
    let mut files = import::read_folder(&dir).ok()?;
    grants::verify_stable(root, &dir).ok()?;
    layout::check_files(&files).ok()?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Some(files)
}

fn inspect(project: &str, root: &Path, name: &str) -> Option<LocalSkill> {
    let files = snapshot(root, name)?;
    let manifest = files.iter().find(|f| f.path == SKILL_MD)?;
    let text = std::str::from_utf8(&manifest.bytes).ok()?;
    let (slug, description, body) = parse_skill_md_strict(text).ok()?;
    if slug != name || description.chars().count() > MAX_DESCRIPTION_CHARS {
        return None;
    }
    let extras = skill_md_extras(text);
    let title = extras.title.as_deref().unwrap_or(name);
    refuse_secret(&description, SKILL_MD).ok()?;
    refuse_secret(title, SKILL_MD).ok()?;
    let skill = Skill {
        id: identity(project, root, name, &files),
        name: slug,
        title: to_nfc(title).chars().take(MAX_TITLE_CHARS).collect(),
        description: to_nfc(&description),
        instructions: without_order_heading(&body).to_string(),
        references: Vec::new(),
        created_at: 0,
        updated_at: 0,
    };
    let mut index = Vec::new();
    for file in files.into_iter().filter(|file| file.path != SKILL_MD) {
        index.push(FileEntry {
            binary: layout::check_path(&file.path).ok()? == layout::Kind::Binary,
            path: file.path,
            bytes: file.bytes.len() as u64,
        });
    }
    Some(LocalSkill {
        skill,
        connected: !extras.disable_model_invocation,
        files: index,
        ignored: Vec::new(),
        migration_failed: None,
    })
}

/// Includes valid but unapproved skills for the review UI. The model's
/// catalog must filter to approved rows even for an explicit selection.
pub fn list(conn: &Connection, project: &str, root: &Path) -> Result<Vec<ProjectSkill>, String> {
    let dir = skills_dir(root);
    grants::reject_symlink_components(&dir).map_err(|_| UNAVAILABLE)?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    ensure_table(conn)?;
    let mut lookup = conn
        .prepare(
            "SELECT connected FROM project_skill_approvals
         WHERE project=?1 AND root=?2 AND name=?3 AND skill_id=?4",
        )
        .map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| UNAVAILABLE)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(mut local) = inspect(project, root, &name) else {
            continue;
        };
        let connected = lookup
            .query_row(
                params![
                    project,
                    root.as_os_str().as_encoded_bytes(),
                    name,
                    local.skill.id
                ],
                |row| row.get::<_, bool>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(value) = connected {
            local.connected = value;
        }
        rows.push(ProjectSkill {
            local,
            approved: connected.is_some(),
        });
    }
    rows.sort_by(|a, b| a.local.skill.name.cmp(&b.local.skill.name));
    Ok(rows)
}

/// Re-scan on confirmation. The ID from a stale review cannot approve an edit.
pub fn approve(
    conn: &Connection,
    project: &str,
    root: &Path,
    id: &str,
    connected: bool,
) -> Result<(), String> {
    let row = list(conn, project, root)?
        .into_iter()
        .find(|row| row.local.skill.id == id)
        .ok_or(UNAVAILABLE)?;
    let enabled = connected && (row.approved || row.local.connected);
    conn.execute(
        "INSERT OR REPLACE INTO project_skill_approvals (project,root,name,skill_id,connected)
         VALUES (?1,?2,?3,?4,?5)",
        params![
            project,
            root.as_os_str().as_encoded_bytes(),
            row.local.skill.name,
            id,
            enabled
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// What was approved in this place, by skill name: the id and the switch.
pub(crate) fn approvals(
    conn: &Connection,
    project: &str,
    root: &Path,
) -> Result<BTreeMap<String, (String, bool)>, String> {
    let read = || -> rusqlite::Result<_> {
        conn.prepare(
            "SELECT name, skill_id, connected FROM project_skill_approvals
             WHERE project=?1 AND root=?2",
        )?
        .query_map(
            params![project, root.as_os_str().as_encoded_bytes()],
            |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))),
        )?
        .collect()
    };
    ensure_table(conn)?;
    read().map_err(|e| e.to_string())
}

/// The id that an approval of the skill `name` with the files `files`, as
/// they are on disk, was given.
pub(crate) fn approval_id(project: &str, root: &Path, name: &str, files: &[BundleFile]) -> String {
    let mut files = files.to_vec();
    files.retain(|file| !file.path.split('/').any(layout::is_junk));
    files.sort_by(|a, b| a.path.cmp(&b.path));
    identity(project, root, name, &files)
}

/// The approved version and its bytes are read together. A changed
/// resource invalidates the approval for both loading and exporting.
pub(super) fn approved_files(
    conn: &Connection,
    project: &str,
    root: &Path,
    id: &str,
) -> Result<(String, Vec<BundleFile>), String> {
    ensure_table(conn)?;
    let name: String = conn
        .query_row(
            "SELECT name FROM project_skill_approvals WHERE project=?1 AND root=?2 AND skill_id=?3",
            params![project, root.as_os_str().as_encoded_bytes(), id],
            |row| row.get(0),
        )
        .map_err(|_| UNAVAILABLE)?;
    let files = snapshot(root, &name).ok_or(UNAVAILABLE)?;
    if identity(project, root, &name, &files) != id {
        return Err(UNAVAILABLE.into());
    }
    Ok((name, files))
}

/// Return the exact bytes hashed on this read, never reopen a resource after checking it.
pub fn read_file(
    conn: &Connection,
    project: &str,
    root: &Path,
    id: &str,
    path: &str,
) -> Result<Vec<u8>, String> {
    if path == SKILL_MD {
        return Err(UNAVAILABLE.into());
    }
    let (_, files) = approved_files(conn, project, root, id)?;
    files
        .into_iter()
        .find(|file| file.path == path)
        .map(|file| file.bytes)
        .ok_or_else(|| UNAVAILABLE.into())
}

#[cfg(test)]
mod tests;
