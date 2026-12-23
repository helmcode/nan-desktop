//! Plugins being created. A connector is authorized as soon as it is added,
//! before its plugin exists, so a draft is on disk: a plugins folder of its
//! own, inside the real one, with at most one plugin, whose id is the draft's.
//! Every connector id that a draft ever had stays noted in it, so removing it
//! at any moment, even after a crash, loses track of no credentials.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::folder::{Audience, Edit};
use super::manifest::Manifest;
use super::store::{self, Plugin, SIDECAR_DIR, State};
use super::{PluginError, disk, invalid};
use crate::connectors::model::ConnectorDef;
use crate::skills::is_valid_id;
use crate::skills::store::{Quarantine, is_quarantined};

/// How many can exist at once. The oldest one goes when another is opened.
pub const MAX_DRAFTS: usize = 4;
const DRAFTS_DIR: &str = "drafts";
/// The name in `plugin.json` until the plugin is created.
const PLACEHOLDER: &str = "draft";

fn parent(plugins: &Path) -> PathBuf {
    plugins.join(SIDECAR_DIR).join(DRAFTS_DIR)
}

/// The plugins folder of the draft `id`.
pub fn dir_of(plugins: &Path, id: &str) -> Result<PathBuf, PluginError> {
    let dir = parent(plugins).join(id);
    if !is_valid_id(id) || !dir.is_dir() {
        return Err(PluginError::NotFound);
    }
    Ok(dir)
}

/// The ids of the drafts, the one changed last at the end.
pub fn ids(plugins: &Path) -> Vec<String> {
    let mut drafts: Vec<(SystemTime, String)> = std::fs::read_dir(parent(plugins))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let changed = entry.metadata().and_then(|meta| meta.modified());
            is_valid_id(&id).then(|| (changed.unwrap_or(SystemTime::UNIX_EPOCH), id))
        })
        .collect();
    drafts.sort();
    drafts.into_iter().map(|(_, id)| id).collect()
}

/// Open an empty draft. The caller makes room for it first.
pub fn open(plugins: &Path) -> Result<String, PluginError> {
    let id = store::new_id();
    std::fs::create_dir_all(parent(plugins).join(&id))?;
    Ok(id)
}

/// The plugin of the draft `id`, or `None` while it has no pieces.
pub fn read(plugins: &Path, id: &str, now: i64) -> Result<Option<Plugin>, PluginError> {
    match store::get(&dir_of(plugins, id)?, id, now) {
        Ok(plugin) => Ok(Some(plugin)),
        Err(PluginError::NotFound) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Put the first piece in the draft `id`. `secure` stores its credentials.
pub fn start(
    plugins: &Path,
    id: &str,
    now: i64,
    change: impl FnOnce(&mut Edit, &mut State) -> Result<(), PluginError>,
    secure: impl FnOnce() -> Result<(), PluginError>,
) -> Result<Plugin, PluginError> {
    let dir = dir_of(plugins, id)?;
    let mut edit = Edit::new(Manifest::new(PLACEHOLDER, None));
    let mut state = State::new(now);
    change(&mut edit, &mut state)?;
    edit.clone().build(Audience::Own)?;
    {
        let _lock = store::open(&dir)?;
        store::note(&dir, &state, None)?;
    }
    secure()?;
    let marked = edit.marked().to_vec();
    let marked = Quarantine::Paths(&marked);
    store::create(&dir, id, PLACEHOLDER, &[], edit, state, marked)
}

/// Leave to [`store::sweep`] the credentials of the connectors that the
/// draft `id` had, other than the ones it has now, `kept`.
pub fn let_go(plugins: &Path, id: &str, kept: &[ConnectorDef]) -> Result<(), PluginError> {
    store::take_notes(plugins, &dir_of(plugins, id)?, kept)
}

/// Remove the draft `id`, leaving its credentials to [`store::sweep`].
/// Returns the connectors it had.
pub fn remove(plugins: &Path, id: &str, now: i64) -> Result<Vec<ConnectorDef>, PluginError> {
    let dir = dir_of(plugins, id)?;
    let connectors = match store::get(&dir, id, now) {
        Ok(plugin) => plugin.sidecar.state.defs(),
        Err(_) => Vec::new(),
    };
    store::take_notes(plugins, &dir, &[])?;
    disk::remove_dir_all(&dir)?;
    Ok(connectors)
}

/// Turn the draft `id` into the plugin `id`, with the same connectors. The
/// draft stays for the caller to [`remove`].
pub fn commit(
    plugins: &Path,
    id: &str,
    name: &str,
    description: &str,
    now: i64,
) -> Result<Plugin, PluginError> {
    let draft = read(plugins, id, now)?.ok_or_else(|| invalid("pieces", "required"))?;
    let root = dir_of(plugins, id)?.join(&draft.sidecar.dir);
    let marked: Vec<String> = draft
        .contents
        .files()
        .iter()
        .filter(|file| is_quarantined(&root.join(&file.path)))
        .map(|file| file.path.clone())
        .collect();
    let mut edit = draft.contents.edit();
    edit.manifest.describe(name, Some(description));
    let state = State {
        created_at: now,
        updated_at: now,
        ..draft.sidecar.state
    };
    let marked = Quarantine::Paths(&marked);
    store::create(plugins, id, name, &[], edit, state, marked)
}
