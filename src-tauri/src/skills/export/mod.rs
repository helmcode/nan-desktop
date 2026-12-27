//! Portable skill archives. Paths come only from the active account's skill
//! store or the approved project and the native Save dialog.
use super::{
    BundleFile, blocking, install, layout, project, scope::Scope, skills_dir_in, store,
    write_atomic,
};
use crate::{realm, tools::grants};
use serde::Deserialize;
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    project: Option<Scope>,
}

#[derive(PartialEq, Eq)]
struct Package {
    name: String,
    files: Vec<BundleFile>,
}

impl Package {
    fn checked((name, files): (String, Vec<BundleFile>)) -> Result<Self, String> {
        let slug = install::validated_name(&files).map_err(|_| "invalid")?;
        if slug != name || !layout::is_valid_segment(&name) {
            return Err("invalid".into());
        }
        Ok(Self { name, files })
    }

    fn global(dir: &Path, id: &str) -> Result<Self, String> {
        Self::checked(store::portable_files(&skills_dir_in(dir), id).map_err(|_| "unavailable")?)
    }

    fn project(
        conn: &rusqlite::Connection,
        project: &str,
        root: &Path,
        id: &str,
    ) -> Result<Self, String> {
        Self::checked(project::approved_files(conn, project, root, id)?)
    }

    fn compress(&self) -> Result<Vec<u8>, String> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for file in &self.files {
            writer
                .start_file(format!("{}/{}", self.name, file.path), options)
                .map_err(|_| "archive")?;
            writer.write_all(&file.bytes).map_err(|_| "archive")?;
        }
        Ok(writer.finish().map_err(|_| "archive")?.into_inner())
    }
}

fn save(app_data: &Path, picked: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = picked
        .parent()
        .ok_or("destination")?
        .canonicalize()
        .map_err(|_| "destination")?;
    // Adding the archive to a project bundle would invalidate its approval.
    if folder.ancestors().any(|path| path.ends_with(".nan/skills")) {
        return Err("destination".into());
    }
    let mut target = folder.join(picked.file_name().ok_or("destination")?);
    let implicit = target.extension().is_none();
    if implicit {
        target.set_extension("skill");
    }
    if !target
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("skill"))
        || grants::is_protected(app_data, &target)
        || grants::is_sensitive_write_target(std::env::home_dir().as_deref(), &target)
    {
        return Err("destination".into());
    }
    match fs::symlink_metadata(&target) {
        Ok(meta) if !implicit && meta.is_file() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err("destination".into()),
    }
    write_atomic(&target, bytes).map_err(|_| "write_failed".into())
}

#[tauri::command]
pub(crate) async fn skills_export(app: AppHandle, request: Request) -> Result<bool, String> {
    let dir = realm::active_dir(&app)?;
    blocking(
        move || {
            let read = || {
                if realm::active_dir(&app)? != dir {
                    return Err("expired".into());
                }
                if let Some(scope) = &request.project {
                    let (conn, root) = scope.active(&app)?;
                    Package::project(&conn, &scope.project_id, &root, &request.id)
                } else {
                    Package::global(&dir, &request.id)
                }
            };
            let package = read()?;
            let Some(picked) = app
                .dialog()
                .file()
                .set_file_name(format!("{}.skill", package.name))
                .add_filter("Skill", &["skill"])
                .blocking_save_file()
            else {
                return Ok(false);
            };
            let path = picked.into_path().map_err(|_| "destination")?;
            let bytes = package.compress()?;
            if read()? != package || realm::active_dir(&app)? != dir {
                return Err("stale".into());
            }
            save(realm::root_of(&dir), &path, &bytes)?;
            Ok(true)
        },
        || "export_failed".into(),
    )
    .await
}
