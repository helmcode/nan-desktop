//! The approvals of project skills that a version without plugins gave: who
//! reads them turns them into approvals of plugins.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use super::{BundleFile, context::PROJECT_PREFIX, hash_parts, layout};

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
