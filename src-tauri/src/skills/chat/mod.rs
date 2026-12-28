//! Session-only proof of what the assistant wrote and presented. The renderer
//! may select a recorded artifact, never authorize reading a path on its own.
use super::edit::from_import;
use super::{BundleFile, SKILL_MD, blocking, import, layout, store};
use crate::{
    chat_store::{self, Artifact, ArtifactKind},
    tools::{ToolsState, Writes, show_files},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tauri::{AppHandle, Manager};

#[cfg(test)]
mod tests;

const MAX_CARDS: usize = 24;
const MAX_CHECKS_PER_TURN: usize = 6;
type Fingerprints = BTreeMap<String, [u8; 32]>;

#[derive(Default)]
struct State {
    generation: u64,
    chats: VecDeque<Arc<Proof>>,
}

/// The skills offered by the chats of the signed-in session.
#[derive(Default)]
pub(crate) struct Registry(Mutex<State>);

#[derive(Clone)]
pub(crate) struct Owner {
    pub dir: PathBuf,
    pub profile: String,
    pub conversation_id: i64,
    pub message_id: i64,
}

impl Owner {
    fn live(&self) -> bool {
        let Ok(conn) = chat_store::open_db(&self.dir) else {
            return false;
        };
        chat_store::message_in_conversation(&conn, self.conversation_id, self.message_id)
            == Ok(true)
            && chat_store::conversation_get(&conn, self.conversation_id)
                .ok()
                .flatten()
                .is_some_and(|c| c.profile_id == self.profile)
    }

    fn same_chat(&self, other: &Self) -> bool {
        self.dir == other.dir
            && self.profile == other.profile
            && self.conversation_id == other.conversation_id
    }

    fn authorized(&self, state: &ToolsState, writes: &Writes) -> bool {
        show_files::verified_outputs(
            &self.dir,
            state,
            &self.profile,
            self.conversation_id,
            writes,
        )
    }
}

pub(crate) struct Turn {
    pub owner: Owner,
    pub generation: u64,
    pub artifacts: Vec<Artifact>,
    pub writes: Writes,
}

fn is_manifest(path: &Path) -> bool {
    path.file_name().and_then(|v| v.to_str()) == Some(SKILL_MD)
}

fn eligible(path: &Path) -> bool {
    is_manifest(path)
        || path
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("skill"))
}

impl Turn {
    pub(crate) async fn remember(self, app: &AppHandle) {
        if self.writes.is_empty()
            || !self
                .artifacts
                .iter()
                .any(|a| a.kind == ArtifactKind::File && eligible(Path::new(&a.path)))
        {
            return;
        }
        let app = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if crate::realm::active_dir(&app).is_ok_and(|dir| dir == self.owner.dir) {
                self.record(&app.state::<Registry>(), &app.state::<ToolsState>());
            }
        })
        .await;
    }

    fn record(self, registry: &Registry, tools: &ToolsState) {
        if !self.owner.live() {
            return;
        }
        for path in self
            .artifacts
            .iter()
            .filter(|a| a.kind == ArtifactKind::File)
            .map(|a| Path::new(&a.path))
            .filter(|path| eligible(path) && self.writes.contains_key(*path))
            .take(MAX_CHECKS_PER_TURN)
        {
            let previous = registry
                .lock()
                .chats
                .iter()
                .rev()
                .find(|proof| proof.owner.same_chat(&self.owner) && proof.path == path)
                .cloned();
            let Some(proof) = self.capture(tools, path, previous.as_deref()) else {
                continue;
            };
            let mut state = registry.lock();
            if state.generation != self.generation {
                return;
            }
            state
                .chats
                .retain(|other| !other.owner.same_chat(&self.owner) || other.path != path);
            if state.chats.len() >= MAX_CARDS {
                state.chats.pop_front();
            }
            state.chats.push_back(Arc::new(proof));
        }
    }

    fn capture(&self, tools: &ToolsState, path: &Path, previous: Option<&Proof>) -> Option<Proof> {
        let mut writes = Writes::from([(path.to_owned(), self.writes.get(path)?.clone())]);
        if !self.owner.authorized(tools, &writes) {
            return None;
        }
        let mut inherited = Vec::new();
        if is_manifest(path) {
            for (file, relative) in resources(path.parent()?)? {
                let version = if let Some(current) = self.writes.get(&file) {
                    current
                } else {
                    inherited.push(relative);
                    previous?.writes.get(&file)?
                };
                writes.insert(file, version.clone());
            }
        }
        let files = read(&self.owner, tools, path, &writes)?;
        let name = from_import(files.clone(), &[]).ok()?.name;
        let hashes = fingerprints(&files);
        if !inherited.is_empty() {
            let prior = previous?;
            if !prior.owner.live()
                || prior.name != name
                || inherited
                    .iter()
                    .any(|key| prior.hashes.get(key) != hashes.get(key))
            {
                return None;
            }
        }
        Some(Proof {
            owner: self.owner.clone(),
            path: path.to_owned(),
            writes,
            name,
            hashes,
        })
    }
}

fn fingerprints(files: &[BundleFile]) -> Fingerprints {
    files
        .iter()
        .map(|file| (file.path.clone(), Sha256::digest(&file.bytes).into()))
        .collect()
}

/// Only inspect names in the three allowed resource trees. A sibling file
/// outside them is never imported. A resource without a write record makes
/// the source ambiguous, so the user must explicitly import that folder.
fn resources(root: &Path) -> Option<BTreeMap<PathBuf, String>> {
    let mut files = BTreeMap::new();
    let mut budget = layout::MAX_FILES * layout::MAX_SEGMENTS;
    for name in layout::ROOTS {
        let folder = root.join(name);
        match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            _ => return None,
        }
        let mut pending = vec![(folder, name.to_owned(), 1)];
        while let Some((folder, prefix, depth)) = pending.pop() {
            for entry in fs::read_dir(folder).ok()? {
                budget = budget.checked_sub(1)?;
                let entry = entry.ok()?;
                let leaf = entry.file_name().into_string().ok()?;
                let kind = entry.file_type().ok()?;
                if kind.is_symlink() {
                    return None;
                }
                if layout::is_junk(&leaf) {
                    continue;
                }
                let relative = format!("{prefix}/{leaf}");
                if kind.is_dir() && depth + 2 <= layout::MAX_SEGMENTS {
                    pending.push((entry.path(), relative, depth + 1));
                } else if kind.is_file() && files.len() + 1 < layout::MAX_FILES {
                    layout::check_path(&relative).ok()?;
                    files.insert(entry.path(), relative);
                } else {
                    return None;
                }
            }
        }
    }
    Some(files)
}

fn read(
    owner: &Owner,
    tools: &ToolsState,
    path: &Path,
    writes: &Writes,
) -> Option<Vec<BundleFile>> {
    if !owner.authorized(tools, writes) {
        return None;
    }
    let open_checked = |path: &Path| {
        let handle = fs::File::open(path).ok()?;
        let actual = crate::tools::FileVersion::from_metadata(handle.metadata().ok()?)?;
        (writes.get(path)? == &actual).then_some(handle)
    };
    let mut files = if is_manifest(path) {
        let mut paths = resources(path.parent()?)?;
        paths.insert(path.to_owned(), SKILL_MD.into());
        if !paths.keys().eq(writes.keys()) {
            return None;
        }
        let mut remaining = layout::MAX_SKILL_BYTES;
        let mut files = Vec::new();
        for (file, path) in paths {
            let bytes = store::read_capped(
                open_checked(&file)?,
                remaining.min(layout::MAX_BINARY_BYTES),
                &path,
            )
            .ok()?;
            remaining = remaining.checked_sub(bytes.len())?;
            files.push(BundleFile { path, bytes });
        }
        files
    } else {
        import::read_archive(open_checked(path)?).ok()?
    };
    if !owner.authorized(tools, writes) {
        return None;
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Some(files)
}

struct Proof {
    owner: Owner,
    path: PathBuf,
    writes: Writes,
    name: String,
    hashes: Fingerprints,
}

impl Proof {
    fn conversation(&self) -> i64 {
        self.owner.conversation_id
    }

    fn read(&self, tools: &ToolsState) -> Option<Vec<BundleFile>> {
        if !self.owner.live() {
            return None;
        }
        let files = read(&self.owner, tools, &self.path, &self.writes)?;
        (fingerprints(&files) == self.hashes).then_some(files)
    }
}

#[derive(Serialize)]
pub(crate) struct Card {
    message_id: i64,
    path: String,
    resources: Vec<String>,
}

impl Registry {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forget every offer: the account changes. A check that was running
    /// for the previous one is not stored.
    pub(crate) fn clear(&self) {
        let mut state = self.lock();
        state.chats.clear();
        state.generation = state.generation.wrapping_add(1);
    }

    pub(crate) fn generation(&self) -> u64 {
        self.lock().generation
    }

    fn find(&self, dir: &Path, conversation: i64, message: i64, path: &str) -> Option<Arc<Proof>> {
        self.lock()
            .chats
            .iter()
            .find(|proof| {
                proof.owner.dir == dir
                    && proof.conversation() == conversation
                    && proof.owner.message_id == message
                    && proof.path.to_str() == Some(path)
            })
            .cloned()
    }

    /// The files of the skill that a card of the chat offers. `None` if they
    /// are not the ones its reply wrote.
    pub(crate) fn offered(
        &self,
        tools: &ToolsState,
        dir: &Path,
        conversation: i64,
        message: i64,
        path: &str,
    ) -> Option<Vec<BundleFile>> {
        self.find(dir, conversation, message, path)?.read(tools)
    }

    fn cards(&self, tools: &ToolsState, dir: &Path, conversation: i64) -> Vec<Card> {
        let proofs = self.lock().chats.clone();
        proofs
            .iter()
            .filter(|proof| {
                proof.owner.dir == dir
                    && proof.conversation() == conversation
                    && proof.owner.live()
                    && proof.owner.authorized(tools, &proof.writes)
            })
            .map(|proof| Card {
                message_id: proof.owner.message_id,
                path: proof.path.display().to_string(),
                resources: proof
                    .writes
                    .keys()
                    .map(|p| p.display().to_string())
                    .collect(),
            })
            .collect()
    }
}

#[derive(Deserialize)]
pub(crate) struct Request {
    conversation_id: i64,
}

#[tauri::command]
pub(crate) async fn skills_chat_candidates(
    app: AppHandle,
    request: Request,
) -> Result<Vec<Card>, String> {
    blocking(
        move || {
            let dir = crate::realm::active_dir(&app)?;
            let registry = app.state::<Registry>();
            let generation = registry.generation();
            let cards = registry.cards(&app.state::<ToolsState>(), &dir, request.conversation_id);
            if generation != registry.generation() || dir != crate::realm::active_dir(&app)? {
                return Err("expired".into());
            }
            Ok(cards)
        },
        || "unavailable".into(),
    )
    .await
}
