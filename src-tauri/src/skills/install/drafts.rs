//! Keep reviewed bytes in the signed-in session. The renderer can select a
//! destination and a name, but cannot supply another path or different files.
use super::{
    BundleFile, SkillError, SkillInput, from_input, import, install, layout, manifest, store,
};
use crate::skills::{blocking, scope::Scope, without_order_heading};
use crate::tools::ToolsState;

#[path = "chat/mod.rs"]
pub(crate) mod chat;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

#[cfg(test)]
#[path = "drafts_tests.rs"]
mod tests;

const TTL: Duration = Duration::from_secs(15 * 60);
const MAX_DRAFTS: usize = 4;

enum Origin {
    Folder(PathBuf),
    Archive(PathBuf),
    Chat(std::sync::Arc<chat::Proof>),
    FormChat(i64),
}

impl Origin {
    fn read(&self, chat: Option<(&ToolsState, i64)>) -> Result<Vec<BundleFile>, SkillError> {
        let mut files = match self {
            Self::FormChat(_) => return Err(SkillError::NotFound),
            Self::Folder(path) => import::read_folder(path)?,
            Self::Archive(path) => import::read_zip(path)?,
            Self::Chat(proof) => {
                let (tools, _) = chat
                    .filter(|(_, id)| *id == proof.conversation())
                    .ok_or(SkillError::NotFound)?;
                proof.read(tools).ok_or(SkillError::NotFound)?
            }
        };
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }
}

fn live_chat(dir: &Path, id: i64) -> bool {
    crate::chat_store::open_db(dir)
        .ok()
        .and_then(|db| crate::chat_store::conversation_get(&db, id).ok().flatten())
        .is_some()
}

struct Pending {
    dir: PathBuf,
    created: Instant,
    files: Vec<BundleFile>,
    origin: Option<Origin>,
}

#[derive(Default)]
struct State {
    generation: u64,
    drafts: HashMap<String, Pending>,
    chats: chat::Index,
}

#[derive(Default)]
pub(crate) struct Registry(Mutex<State>);

#[derive(Serialize)]
pub(crate) struct Review {
    draft_id: String,
    name: String,
    title: String,
    description: String,
    instructions: String,
    files: Vec<store::FileEntry>,
    connected: bool,
}

impl Registry {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn clear(&self) {
        let mut state = self.lock();
        state.drafts.clear();
        state.chats.clear();
        // Invalidate native dialogs still open during an account switch.
        state.generation = state.generation.wrapping_add(1);
    }

    fn prepare(
        &self,
        dir: &Path,
        generation: u64,
        files: Vec<BundleFile>,
        origin: Option<Origin>,
    ) -> Result<Review, SkillError> {
        let parsed = manifest(&files)?;
        let review = Review {
            draft_id: uuid::Uuid::new_v4().simple().to_string(),
            name: parsed.name,
            title: parsed.title,
            description: parsed.description,
            instructions: without_order_heading(&parsed.body).to_string(),
            connected: !parsed.disabled,
            files: files
                .iter()
                .map(|file| {
                    Ok(store::FileEntry {
                        path: file.path.clone(),
                        bytes: file.bytes.len() as u64,
                        binary: layout::check_path(&file.path)? == layout::Kind::Binary,
                    })
                })
                .collect::<Result<_, SkillError>>()?,
        };
        let mut state = self.lock();
        if state.generation != generation {
            return Err(SkillError::Io);
        }
        state
            .drafts
            .retain(|_, draft| draft.created.elapsed() < TTL);
        if state.drafts.len() >= MAX_DRAFTS
            && let Some(oldest) = state
                .drafts
                .iter()
                .min_by_key(|(_, d)| d.created)
                .map(|(key, _)| key.clone())
        {
            state.drafts.remove(&oldest);
        }
        state.drafts.insert(
            review.draft_id.clone(),
            Pending {
                dir: dir.to_owned(),
                created: Instant::now(),
                files,
                origin,
            },
        );
        Ok(review)
    }

    fn discard(&self, dir: &Path, id: &str) {
        self.lock()
            .drafts
            .retain(|key, draft| key != id || draft.dir != dir);
    }

    // Serialize confirmations and account resets. A conflict can be retried
    // with an explicit replacement token or another name.
    fn consume<T>(
        &self,
        dir: &Path,
        id: &str,
        chat: Option<(&ToolsState, i64)>,
        save: impl FnOnce(Vec<BundleFile>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut state = self.lock();
        state
            .drafts
            .retain(|_, draft| draft.created.elapsed() < TTL);
        let draft = state
            .drafts
            .get(id)
            .filter(|draft| draft.dir == dir)
            .ok_or("expired")?;
        let expected = match &draft.origin {
            Some(Origin::Chat(proof)) => Some(proof.conversation()),
            Some(Origin::FormChat(id)) => Some(*id),
            _ => None,
        };
        if expected != chat.map(|(_, id)| id) {
            return Err("expired".into());
        }
        let current = match &draft.origin {
            Some(Origin::FormChat(id)) => live_chat(dir, *id),
            Some(origin) => origin.read(chat).is_ok_and(|files| files == draft.files),
            None => true,
        };
        if !current {
            state.drafts.remove(id);
            return Err("stale".into());
        }
        let saved = save(draft.files.clone())?;
        state.drafts.remove(id);
        Ok(saved)
    }
}

#[derive(Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Prepare {
    Form {
        input: SkillInput,
        conversation_id: Option<i64>,
    },
    Chat {
        conversation_id: i64,
        message_id: i64,
        path: String,
    },
    Default {
        name: String,
    },
    Folder,
    Zip,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Confirm {
    draft_id: String,
    conversation_id: Option<i64>,
    #[serde(deserialize_with = "Option::deserialize")]
    project: Option<Scope>,
    connected: bool,
    rename: Option<String>,
    replace_id: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Discard {
    draft_id: String,
}

#[tauri::command]
pub(crate) async fn skills_prepare_install(
    app: AppHandle,
    request: Prepare,
) -> Result<Option<Review>, SkillError> {
    let generation = app.state::<Registry>().lock().generation;
    let dir = crate::realm::active_dir(&app).map_err(store::io)?;
    store::blocking(move || {
        let (files, origin) = match request {
            Prepare::Form {
                input,
                conversation_id,
            } => {
                if conversation_id.is_some_and(|id| !live_chat(&dir, id)) {
                    return Err(SkillError::NotFound);
                }
                (from_input(&input)?, conversation_id.map(Origin::FormChat))
            }
            Prepare::Chat {
                conversation_id,
                message_id,
                path,
            } => {
                let proof = app
                    .state::<Registry>()
                    .find(&dir, conversation_id, message_id, &path)
                    .ok_or(SkillError::NotFound)?;
                let origin = Origin::Chat(proof);
                (
                    origin.read(Some((&app.state::<ToolsState>(), conversation_id)))?,
                    Some(origin),
                )
            }
            Prepare::Default { name } => (crate::skills::defaults::bundled(&name)?, None),
            Prepare::Folder | Prepare::Zip => {
                let dialog = app.dialog().file();
                let picked = match request {
                    Prepare::Folder => dialog.blocking_pick_folder(),
                    _ => dialog
                        .add_filter("Skill", &["zip", "skill"])
                        .blocking_pick_file(),
                };
                let Some(picked) = picked else {
                    return Ok(None);
                };
                let path = picked.into_path().map_err(store::io)?;
                let origin = if matches!(request, Prepare::Folder) {
                    Origin::Folder(path)
                } else {
                    Origin::Archive(path)
                };
                (origin.read(None)?, Some(origin))
            }
        };
        if crate::realm::active_dir(&app).map_err(store::io)? != dir {
            return Err(SkillError::Io);
        }
        app.state::<Registry>()
            .prepare(&dir, generation, files, origin)
            .map(Some)
    })
    .await
}

#[tauri::command]
pub(crate) async fn skills_confirm_install(
    app: AppHandle,
    request: Confirm,
) -> Result<store::LocalSkill, String> {
    blocking(
        move || {
            let dir = crate::realm::active_dir(&app)?;
            let tools = app.state::<ToolsState>();
            let chat = request.conversation_id.map(|id| (tools.inner(), id));
            app.state::<Registry>()
                .consume(&dir, &request.draft_id, chat, |files| {
                    if crate::realm::active_dir(&app)? != dir {
                        return Err("expired".into());
                    }
                    let replace = request.replace_id.as_deref();
                    let rename = request.rename.as_deref();
                    let Some(scope) = &request.project else {
                        return install(&dir, files, None, request.connected, replace, rename);
                    };
                    let (_, root) = scope.active(&app).map_err(|_| "folder_unavailable")?;
                    super::install_checked(
                        &dir,
                        files,
                        Some((&scope.project_id, &root)),
                        request.connected,
                        replace,
                        rename,
                        |conn| authorize(&dir, conn, scope, &root),
                    )
                })
        },
        || "install_failed".into(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn skills_discard_install(app: AppHandle, request: Discard) -> Result<(), String> {
    let dir = crate::realm::active_dir(&app)?;
    app.state::<Registry>().discard(&dir, &request.draft_id);
    Ok(())
}

/// Recheck the project under the transaction that approves the reviewed bytes.
pub(crate) fn authorize(
    dir: &Path,
    conn: &rusqlite::Connection,
    scope: &Scope,
    root: &Path,
) -> Result<(), String> {
    let store = crate::profile::load_or_seed(crate::realm::root_of(dir))?;
    let (profile, user) = store.active_binding().ok_or("expired")?;
    if dir.file_name().and_then(|p| p.to_str()) != Some(user.realm.as_str()) {
        return Err("expired".into());
    }
    crate::projects::resolve_folder(dir, conn, profile, &scope.project_id)?
        .filter(|g| Some(&g.id) == scope.grant_id.as_ref() && g.canonical_path == root)
        .map(|_| ())
        .ok_or_else(|| "folder_unavailable".into())
}
