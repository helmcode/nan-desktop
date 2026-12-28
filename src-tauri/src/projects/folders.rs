use super::{Grant, grants};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri_plugin_dialog::DialogExt;

fn component(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .take(100)
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let mut name = cleaned.trim_matches([' ', '.']).to_owned();
    while name.len() > 200 {
        name.pop();
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    if base.is_empty()
        || matches!(base.as_str(), "CON" | "NUL" | "PRN" | "AUX")
        || base.starts_with("COM")
        || base.starts_with("LPT")
    {
        name.insert(0, '_');
    }
    name
}

pub(super) fn allocate(home: &Path, title: &str) -> Result<PathBuf, String> {
    let mut parent = home.to_owned();
    for part in ["Helmcode", "Proyectos"] {
        parent.push(part);
        match fs::create_dir(&parent) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err("create_folder".into()),
        }
        if !parent.is_dir() || parent.is_symlink() || grants::verify_stable(home, &parent).is_err()
        {
            return Err("invalid_folder".into());
        }
    }
    let base = component(title);
    for n in 1..=10000 {
        let path = parent.join(if n == 1 {
            base.clone()
        } else {
            format!("{base} ({n})")
        });
        grants::verify_stable(home, &parent).map_err(|_| "invalid_folder")?;
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err("create_folder".into()),
        }
    }
    Err("folder_exists".into())
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct Picked {
    token: String,
    path: PathBuf,
    #[serde(skip)]
    realm: PathBuf,
    #[serde(skip)]
    prefix: String,
}

static PICKS: Mutex<Vec<Picked>> = Mutex::new(Vec::new());

#[tauri::command]
pub(crate) async fn projects_pick_folder(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<Option<Picked>, String> {
    let realm = crate::realm::dir_for(&app, &profile_id)?;
    let prefix = super::org::prefix(&realm, &profile_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = app.dialog().file().blocking_pick_folder() else {
            return Ok(None);
        };
        let path = picked
            .into_path()
            .map_err(|_| "invalid_folder")?
            .canonicalize()
            .map_err(|_| "invalid_folder")?;
        grants::validate_grant_scope(
            &path,
            crate::realm::root_of(&realm),
            std::env::home_dir().as_deref(),
        )
        .map_err(|_| "invalid_folder")?;
        let picked = Picked {
            prefix,
            path,
            realm,
            token: uuid::Uuid::new_v4().to_string(),
        };
        let mut picks = PICKS.lock().map_err(|_| "busy")?;
        if picks.len() >= 32 {
            picks.remove(0);
        }
        picks.push(picked.clone());
        Ok(Some(picked))
    })
    .await
    .map_err(|_| "invalid_folder")?
}

#[tauri::command]
pub(crate) async fn projects_prepare_folder(
    app: tauri::AppHandle,
    profile_id: String,
    title: String,
    token: Option<String>,
) -> Result<Grant, String> {
    let realm = crate::realm::dir_for(&app, &profile_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let prefix = super::org::prefix(&realm, &profile_id)?;
        let home = std::env::home_dir()
            .ok_or("no_home")?
            .canonicalize()
            .map_err(|_| "no_home")?;
        let path = if let Some(token) = token {
            PICKS
                .lock()
                .map_err(|_| "busy")?
                .iter()
                .find(|p| p.token == token && p.realm == realm && p.prefix == prefix)
                .ok_or("invalid_folder")?
                .path
                .clone()
        } else {
            allocate(&home, &title)?
        };
        grants::validate_grant_scope(&path, crate::realm::root_of(&realm), Some(&home))
            .map_err(|_| "invalid_folder")?;
        grants::verify_stable(&path, &path).map_err(|_| "invalid_folder")?;
        if !path.is_dir() {
            return Err("invalid_folder".into());
        }
        fs::read_dir(&path).map_err(|_| "folder_unavailable")?;
        tempfile::NamedTempFile::new_in(&path).map_err(|_| "folder_unavailable")?;
        let mut store = grants::load_or_seed(&realm)?;
        let grant = store.add_grant(
            format!("{prefix}{}", uuid::Uuid::new_v4()),
            &profile_id,
            path,
            crate::tools::audit::timestamp_now_rfc3339(),
        )?;
        grants::save(&realm, &store)?;
        Ok(grant)
    })
    .await
    .map_err(|_| "create_folder")?
}

/// Never revoke independent permissions or a folder still used by a project.
#[tauri::command]
pub(crate) async fn projects_release_folder(
    app: tauri::AppHandle,
    profile_id: String,
    grant_id: String,
) -> Result<(), String> {
    let dir = crate::realm::dir_for(&app, &profile_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        if !grant_id.starts_with("project-folder-") {
            return Ok(());
        }
        let conn = crate::chat_store::open_db(&dir)?;
        super::ensure_table(&conn)?;
        let used: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM project_folders WHERE grant_id=?1)",
                [&grant_id],
                |r| r.get(0),
            )
            .map_err(|_| "busy")?;
        let mut store = grants::load_or_seed(&dir)?;
        if !used
            && store
                .grant_by_id(&grant_id)
                .is_some_and(|g| g.profile_id == profile_id && super::org::visible(&dir, g))
        {
            store.revoke(&grant_id);
            grants::save(&dir, &store)?;
        }
        Ok(())
    })
    .await
    .map_err(|_| "busy")?
}
