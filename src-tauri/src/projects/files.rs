//! Native selections are short-lived capabilities. The webview never supplies a source path.
use super::{FolderBinding, grants, resolve_folder};
use crate::attachments::{is_read_secret, open_no_follow};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::Emitter;
use tauri_plugin_dialog::DialogExt;

#[derive(Clone, serde::Serialize)]
pub(crate) struct Item {
    token: String,
    name: String,
    size: u64,
    #[serde(skip)]
    realm: PathBuf,
    #[serde(skip)]
    org: Option<uuid::Uuid>,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    modified: Option<std::time::SystemTime>,
}
static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());

fn inspect(realm: &Path, path: &Path) -> Result<fs::Metadata, String> {
    let home = std::env::home_dir();
    if path.is_symlink()
        || grants::is_protected(crate::realm::root_of(realm), path)
        || grants::is_sensitive_write_target(home.as_deref(), path)
        || is_read_secret(home.as_deref(), path)
        || path.canonicalize().as_deref().ok() != Some(path)
    {
        return Err("unavailable".into());
    }
    let meta = fs::metadata(path).map_err(|_| "unavailable")?;
    if !meta.is_file() {
        return Err("unavailable".into());
    }
    Ok(meta)
}

pub(super) fn stage(realm: &Path, paths: Vec<PathBuf>) -> Result<Vec<Item>, String> {
    if paths.len() > 512 {
        return Err("too_many".into());
    }
    let org = super::org::current(realm);
    let mut batch = Vec::new();
    for path in paths {
        if path.is_symlink() {
            return Err("unavailable".into());
        }
        let path = path.canonicalize().map_err(|_| "unavailable")?;
        let meta = inspect(realm, &path)?;
        batch.push(Item {
            token: uuid::Uuid::new_v4().to_string(),
            name: path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("invalid_name")?
                .to_owned(),
            size: meta.len(),
            realm: realm.into(),
            org,
            path,
            modified: meta.modified().ok(),
        });
    }
    let mut items = ITEMS.lock().map_err(|_| "busy")?;
    items.extend(batch.clone());
    let excess = items.len().saturating_sub(1024);
    items.drain(..excess);
    Ok(batch)
}

// An interrupted batch can leave complete files on disk before metadata is
// committed. A retry may adopt an identical copy, never a different file.
fn identical(source: &mut fs::File, target: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut existing = open_no_follow(target)?;
    let mut left = [0; 16384];
    let mut right = [0; 16384];
    loop {
        let n = source.read(&mut left)?;
        if n == 0 {
            return Ok(existing.read(&mut right)? == 0);
        }
        existing.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

pub(super) fn copy_batch(realm: &Path, work: &Path, files: &[Item]) -> Result<(), String> {
    let mut created = Vec::new();
    let result = files.iter().try_for_each(|file| -> Result<(), String> {
        if file.realm != realm || file.org != super::org::current(realm) {
            return Err("unavailable".into());
        }
        let meta = inspect(realm, &file.path)?;
        if meta.len() != file.size || meta.modified().ok() != file.modified {
            return Err("changed".into());
        }
        let target = work.join(&file.name);
        grants::verify_stable(work, work).map_err(|_| "folder_unavailable")?;
        grants::verify_writable(work, &target).map_err(|_| "unavailable")?;
        if grants::is_sensitive_write_target(std::env::home_dir().as_deref(), &target) {
            return Err("unavailable".into());
        }
        if file.path == target {
            return Ok(());
        }
        let mut reader = open_no_follow(&file.path).map_err(|_| "unavailable")?;
        if target.try_exists().map_err(|_| "unavailable")? {
            if inspect(realm, &target).is_ok_and(|m| m.len() == file.size)
                && identical(&mut reader, &target).unwrap_or(false)
            {
                return Ok(());
            }
            return Err("exists".into());
        }
        let mut writer = tempfile::NamedTempFile::new_in(work).map_err(|_| "copy_failed")?;
        if std::io::copy(&mut reader, &mut writer).map_err(|_| "copy_failed")? != file.size {
            return Err("changed".into());
        }
        writer.as_file().sync_all().map_err(|_| "copy_failed")?;
        grants::verify_stable(work, work).map_err(|_| "folder_unavailable")?;
        let copy = writer
            .persist_noclobber(&target)
            .map_err(|e| match e.error.kind() {
                std::io::ErrorKind::AlreadyExists => "exists",
                _ => "copy_failed",
            })?;
        let modified = copy.metadata().ok().and_then(|m| m.modified().ok());
        let identity = same_file::Handle::from_file(copy).map_err(|_| "copy_failed")?;
        created.push((target, identity, modified));
        Ok(())
    });
    if result.is_err() {
        for (path, identity, modified) in created {
            if grants::verify_stable(work, &path).is_ok()
                && modified.is_some()
                && fs::metadata(&path).ok().and_then(|m| m.modified().ok()) == modified
                && same_file::Handle::from_path(&path).is_ok_and(|now| now == identity)
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    result
}

#[tauri::command]
pub(crate) async fn projects_pick_files(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<Vec<Item>, String> {
    let realm = crate::realm::dir_for(&app, &profile_id)?;
    let org = super::org::current(&realm);
    tauri::async_runtime::spawn_blocking(move || {
        let paths = app
            .dialog()
            .file()
            .blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.into_path().map_err(|_| "unavailable"))
            .collect::<Result<Vec<_>, _>>()?;
        if org != super::org::current(&realm) {
            return Err("unavailable".into());
        }
        stage(&realm, paths)
    })
    .await
    .map_err(|_| "unavailable")?
}

#[tauri::command]
pub(crate) async fn projects_files(
    app: tauri::AppHandle,
    request: FolderBinding,
    tokens: Vec<String>,
    names: Vec<String>,
) -> Result<Vec<String>, String> {
    request.validate()?;
    let realm = crate::realm::dir_for(&app, &request.profile_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let conn = crate::chat_store::open_db(&realm)?;
        let grant = resolve_folder(&realm, &conn, &request.profile_id, &request.project_id)?
            .filter(|g| Some(&g.id) == request.grant_id.as_ref())
            .ok_or("folder_unavailable")?;
        let work = &grant.canonical_path;
        let batch = {
            let items = ITEMS.lock().map_err(|_| "busy")?;
            tokens
                .iter()
                .map(|t| {
                    items
                        .iter()
                        .find(|f| f.token == *t && f.realm == realm)
                        .cloned()
                        .ok_or("unavailable")
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        copy_batch(&realm, work, &batch)?;
        Ok(names
            .into_iter()
            .filter(|n| {
                let path = Path::new(n);
                path.file_name() == Some(path.as_os_str())
                    && !n.contains(['/', '\\', ':'])
                    && inspect(&realm, &work.join(path)).is_err()
            })
            .collect())
    })
    .await
    .map_err(|_| "unavailable")?
}

#[derive(Clone, serde::Deserialize)]
pub(crate) struct Target {
    id: String,
    profile: String,
    composer: Option<[f64; 4]>,
}

static DROP: Mutex<Option<Target>> = Mutex::new(None);

#[tauri::command]
pub(crate) async fn projects_drop_target(target: Option<Target>) {
    if let Ok(mut zone) = DROP.lock() {
        *zone = target;
    }
}

pub(crate) fn dropped(app: &tauri::AppHandle, paths: &[PathBuf], x: f64, y: f64) -> bool {
    let Some(zone) = DROP.lock().ok().and_then(|t| t.clone()) else {
        return false;
    };
    if zone.composer.is_some_and(|[left, top, right, bottom]| {
        x >= left && y >= top && x <= right && y <= bottom
    }) {
        return false;
    }
    let Ok(realm) = crate::realm::dir_for(app, &zone.profile) else {
        return true;
    };
    let paths = paths.to_vec();
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = stage(&realm, paths);
        let _ = app.emit_to("main", "projects://files", (zone.id, result.ok()));
    });
    true
}
