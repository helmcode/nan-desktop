//! The plugins of the whole app: `<realm>/plugins/<dir>/`, each with a
//! sidecar `.nan/<id>.json` for what is personal: the switch, the ids of its
//! connectors and skills, and the preferences of each connector.
//!
//! A write that spans the folder and the sidecar leaves `.nan/<id>.next`
//! while it lasts: the next sidecar and the hashes of the folder before and
//! after. After a crash, [`recover`] finishes the write if the new folder is
//! in place and undoes it otherwise. A deletion starts by renaming the
//! sidecar to `.nan/<id>.gone`, and a crash after that finishes it.
//!
//! The vault cannot take part in that, so no write changes or deletes stored
//! credentials: new ones come with a new connector id. Every id that an
//! update brings, and every id that an update, a read or a deletion drops, is
//! noted in `.nan/<connector-id>.forget`, and [`sweep`] deletes the
//! credentials of those that no plugin has in the end.
//!
//! An id is for one server and one way to sign in to it. The sidecar keeps
//! the definition that each id was given for, and a connector that
//! `plugin.json` now sends somewhere else gets a new id when it is read, so
//! editing that file cannot send stored credentials to another server.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::folder::{self, Audience, Contents, Edit, Leftover};
use super::manifest::ConnectorSpec;
use super::{PluginError, disk, invalid, project};
use crate::connectors::model::ConnectorDef;
use crate::connectors::secrets::credentials_kept;
pub use crate::connectors::store::new_id;
use crate::skills::store::Quarantine;
use crate::skills::{is_valid_id, is_valid_name, layout, slug_or, unique_name};

pub(super) const SIDECAR_DIR: &str = ".nan";
/// A plugin's folder names its skills when two share a name, and `team:` is
/// how the team's skills are named.
pub(super) const RESERVED_DIR: &str = "team";

const MAX_SIDECAR_BYTES: usize = 1024 * 1024;

/// What a file of the sidecars folder is, by its extension.
const SIDECAR: &str = "json";
const NEXT: &str = "next";
/// The sidecar of a plugin being deleted.
const GONE: &str = "gone";
/// A connector whose credentials may have to be deleted.
const FORGET: &str = "forget";

/// What this person set on one connector.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    /// The server requires credentials but authentication is set to None.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auth_blocked: bool,
    /// An automatic connector awaiting its first authorization.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending_setup: bool,
    /// Their vault holds an OAuth client secret for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_secret: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_tools: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always_load: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorState {
    /// Names its credentials, permissions and history.
    pub id: String,
    /// The definition that `id` was given for.
    pub spec: ConnectorSpec,
    #[serde(default)]
    pub prefs: Prefs,
}

impl ConnectorState {
    pub fn new(spec: &ConnectorSpec) -> Self {
        Self {
            id: new_id(),
            spec: spec.clone(),
            prefs: Prefs::default(),
        }
    }

    /// Give it a new id, for new credentials to use with `spec`. Only the
    /// tool switches stay.
    pub fn renew(&mut self, spec: &ConnectorSpec) {
        let always_load = self.prefs.always_load;
        let disabled_tools = std::mem::take(&mut self.prefs.disabled_tools);
        *self = Self::new(spec);
        self.prefs.disabled_tools = disabled_tools;
        self.prefs.always_load = always_load;
    }

    /// The connector as this person has it.
    pub fn def(&self) -> ConnectorDef {
        self.spec.to_def(&self.id, self.prefs.has_secret)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillState {
    pub id: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl SkillState {
    pub fn new(now: i64) -> Self {
        Self {
            id: new_id(),
            created_at: now,
            updated_at: now,
        }
    }
}

/// What is personal about a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub enabled: bool,
    /// By the connector's slug in `plugin.json`.
    #[serde(default)]
    pub connectors: BTreeMap<String, ConnectorState>,
    /// By the skill's folder name.
    #[serde(default)]
    pub skills: BTreeMap<String, SkillState>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl State {
    pub fn new(now: i64) -> Self {
        Self {
            enabled: true,
            connectors: BTreeMap::new(),
            skills: BTreeMap::new(),
            created_at: now,
            updated_at: now,
        }
    }

    /// The preferences of the connector `id`, if it is one of the plugin's.
    pub(super) fn prefs_of(&mut self, id: &str) -> Option<&mut Prefs> {
        let mut connectors = self.connectors.values_mut();
        let state = connectors.find(|state| state.id == id)?;
        Some(&mut state.prefs)
    }

    /// Follow `contents`: a piece without an id gets one, and so does a
    /// connector whose stored credentials are not for its definition.
    /// Returns whether anything changed.
    pub fn adopt(&mut self, contents: &Contents, now: i64) -> bool {
        let mut changed = false;
        for (slug, spec) in &contents.manifest.connectors {
            let state = self.connectors.entry(slug.clone()).or_insert_with(|| {
                changed = true;
                ConnectorState::new(spec)
            });
            if state.spec != *spec {
                changed = true;
                let def = spec.to_def(&state.id, state.prefs.has_secret);
                if credentials_kept(&def, &state.def()) {
                    state.spec = spec.clone();
                } else {
                    state.renew(spec);
                }
            }
        }
        for skill in &contents.skills {
            self.skills.entry(skill.name.clone()).or_insert_with(|| {
                changed = true;
                SkillState::new(now)
            });
        }
        changed
    }

    /// Its connectors as this person has them.
    pub fn defs(&self) -> Vec<ConnectorDef> {
        self.connectors.values().map(ConnectorState::def).collect()
    }

    pub(super) fn has_valid_ids(&self) -> bool {
        let connectors = self.connectors.values().map(|state| &state.id);
        let mut ids = connectors.chain(self.skills.values().map(|state| &state.id));
        ids.all(|id| is_valid_id(id))
    }

    /// Forget the pieces that `contents` does not have.
    pub fn prune(&mut self, contents: &Contents) {
        self.connectors
            .retain(|slug, _| contents.manifest.connectors.contains_key(slug));
        self.skills
            .retain(|name, _| contents.skills.iter().any(|skill| skill.name == *name));
    }
}

/// The file `.nan/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub id: String,
    /// The plugin's folder name.
    pub dir: String,
    #[serde(flatten)]
    pub state: State,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plugin {
    pub sidecar: Sidecar,
    pub contents: Contents,
}

impl Plugin {
    /// The state of the connectors its folder has. One taken out of
    /// `plugin.json` by hand keeps its state in case it comes back, but it is
    /// not part of the plugin meanwhile.
    pub fn connectors(&self) -> impl Iterator<Item = &ConnectorState> {
        let defined = &self.contents.manifest.connectors;
        self.sidecar
            .state
            .connectors
            .iter()
            .filter(|(slug, _)| defined.contains_key(*slug))
            .map(|(_, state)| state)
    }
}

/// A plugin the app knows of but cannot read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unreadable {
    pub id: String,
    /// `None` when the sidecar is damaged too.
    pub dir: Option<String>,
    pub reason: PluginError,
}

/// A plugin before and after an edit.
#[derive(Debug, Clone, PartialEq)]
pub struct Updated {
    pub before: Plugin,
    pub after: Plugin,
}

/// A write in progress.
#[derive(Serialize, Deserialize)]
struct Next {
    /// The hash of the folder before, if there was one.
    base: Option<String>,
    /// The hash of the folder that `sidecar` describes.
    hash: String,
    sidecar: Sidecar,
}

impl Next {
    /// Whether the new folder is in place, even if it was edited outside the
    /// app since or cannot be read now.
    fn is_placed(&self, plugins: &Path) -> bool {
        let dir = &self.sidecar.dir;
        let target = plugins.join(dir);
        match folder::hash_of(&target) {
            Some(hash) if hash == self.hash => true,
            Some(hash) if Some(&hash) == self.base.as_ref() => false,
            _ => {
                folder::is_there(&target) && (self.base.is_none() || folder::is_aside(plugins, dir))
            }
        }
    }
}

/// The plugins folder of the account whose realm is `realm`.
pub fn dir_in(realm: &Path) -> PathBuf {
    realm.join("plugins")
}

fn personal_path(plugins: &Path, id: &str, kind: &str) -> Result<PathBuf, PluginError> {
    if !is_valid_id(id) {
        return Err(PluginError::NotFound);
    }
    Ok(plugins.join(SIDECAR_DIR).join(format!("{id}.{kind}")))
}

fn damaged() -> PluginError {
    invalid(SIDECAR_DIR, "invalid")
}

/// Read the file `path`, which `rel` names in errors.
pub(super) fn read_json<T: DeserializeOwned>(path: &Path, rel: &str) -> Result<T, PluginError> {
    let raw = disk::read(path, MAX_SIDECAR_BYTES, rel)?;
    serde_json::from_slice(&raw).map_err(|_| invalid(rel, "invalid"))
}

/// Write the file `path`, which `rel` names in errors.
pub(super) fn write_json(
    path: &Path,
    rel: &str,
    value: &impl Serialize,
) -> Result<(), PluginError> {
    let raw = serde_json::to_vec_pretty(value).map_err(|_| PluginError::Io)?;
    if raw.len() > MAX_SIDECAR_BYTES {
        return Err(PluginError::TooLarge { path: rel.into() });
    }
    Ok(disk::write(path, &raw)?)
}

fn read_personal<T: DeserializeOwned>(
    plugins: &Path,
    id: &str,
    kind: &str,
) -> Result<T, PluginError> {
    read_json(&personal_path(plugins, id, kind)?, SIDECAR_DIR)
}

fn write_personal(
    plugins: &Path,
    id: &str,
    kind: &str,
    value: &impl Serialize,
) -> Result<(), PluginError> {
    write_json(&personal_path(plugins, id, kind)?, SIDECAR_DIR, value)
}

fn read_sidecar(plugins: &Path, id: &str) -> Result<Sidecar, PluginError> {
    let sidecar: Sidecar = read_personal(plugins, id, SIDECAR)?;
    if sidecar.id != id || !is_valid_name(&sidecar.dir) || !sidecar.state.has_valid_ids() {
        return Err(damaged());
    }
    Ok(sidecar)
}

fn write_sidecar(plugins: &Path, sidecar: &Sidecar) -> Result<(), PluginError> {
    write_personal(plugins, &sidecar.id, SIDECAR, sidecar)
}

/// The ids with a file of `kind`, readable or not, sorted: of connectors for
/// [`FORGET`], of plugins for the others.
fn ids_of(plugins: &Path, kind: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(plugins.join(SIDECAR_DIR)) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (id, extension) = name.split_once('.')?;
            (extension == kind && is_valid_id(id)).then(|| id.to_owned())
        })
        .collect();
    ids.sort();
    ids
}

/// Take the lock of `plugins` and settle what a crash left half done.
pub(super) fn open(plugins: &Path) -> Result<disk::Lock, PluginError> {
    let lock = disk::lock(&plugins.join(SIDECAR_DIR))?;
    recover(plugins)?;
    Ok(lock)
}

fn recover(plugins: &Path) -> Result<(), PluginError> {
    remove_unfinished_files(&plugins.join(SIDECAR_DIR));
    for id in ids_of(plugins, NEXT) {
        if let Ok(next) = read_personal::<Next>(plugins, &id, NEXT)
            && next.sidecar.id == id
            && is_valid_name(&next.sidecar.dir)
            && next.is_placed(plugins)
        {
            write_sidecar(plugins, &next.sidecar)?;
        }
        disk::remove_file(&personal_path(plugins, &id, NEXT)?)?;
    }
    // A damaged sidecar may be the one that names a folder.
    let sidecars = sidecars(plugins);
    for id in ids_of(plugins, GONE) {
        if let Ok(sidecar) = read_personal::<Sidecar>(plugins, &id, GONE)
            && is_valid_name(&sidecar.dir)
        {
            let Ok(sidecars) = &sidecars else { continue };
            let taken = sidecars.iter().any(|other| other.dir == sidecar.dir);
            if !taken && !remove_folder(&plugins.join(&sidecar.dir)) {
                continue;
            }
        }
        let _ = disk::remove_file(&personal_path(plugins, &id, GONE)?);
    }
    folder::recover(plugins, |dir, _, _| {
        // What took its place is in use: the edits above were finished.
        let replaced = folder::is_there(&plugins.join(dir));
        let owned = match &sidecars {
            Ok(sidecars) => sidecars.iter().any(|sidecar| sidecar.dir == dir),
            Err(_) => true,
        };
        match owned && !replaced {
            true => Leftover::Restore,
            false => Leftover::Remove,
        }
    });
    Ok(())
}

/// Remove what `write_atomic` leaves in `dir` when the app dies in it.
pub(super) fn remove_unfinished_files(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|name| name.starts_with('.') && name.ends_with(".tmp"))
        {
            let _ = disk::remove_file(&entry.path());
        }
    }
}

/// Whether nothing is left at `path`.
fn remove_folder(path: &Path) -> bool {
    match disk::remove_dir_all(path) {
        Ok(()) => true,
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Every sidecar, or the error of the first one that is damaged.
fn sidecars(plugins: &Path) -> Result<Vec<Sidecar>, PluginError> {
    ids_of(plugins, SIDECAR)
        .iter()
        .map(|id| read_sidecar(plugins, id))
        .collect()
}

/// Note the connectors of `state` whose ids `other` does not have.
pub(super) fn note(
    plugins: &Path,
    state: &State,
    other: Option<&State>,
) -> Result<(), PluginError> {
    let kept: BTreeSet<&str> = other
        .into_iter()
        .flat_map(|other| other.connectors.values())
        .map(|state| state.id.as_str())
        .collect();
    for state in state.connectors.values() {
        if !kept.contains(state.id.as_str()) {
            write_personal(plugins, &state.id, FORGET, &state.spec)?;
        }
    }
    Ok(())
}

/// Pass every noted connector that no plugin, of the app or of a project, has
/// to `forget`, which deletes its credentials. The ones it refuses, whatever
/// it deleted of them, are tried again the next time.
pub fn sweep(
    plugins: &Path,
    mut forget: impl FnMut(&ConnectorDef) -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    let _lock = open(plugins)?;
    let sidecars = sidecars(plugins)?;
    let records = project::records(plugins)?;
    let owned: BTreeSet<&str> = sidecars
        .iter()
        .map(|sidecar| &sidecar.state)
        .chain(records.iter().map(|record| &record.state))
        .flat_map(|state| state.connectors.values())
        .map(|state| state.id.as_str())
        .collect();
    for id in ids_of(plugins, FORGET) {
        if !owned.contains(id.as_str())
            && let Ok(spec) = read_personal::<ConnectorSpec>(plugins, &id, FORGET)
            && forget(&spec.to_def(&id, true)).is_err()
        {
            continue;
        }
        let _ = disk::remove_file(&personal_path(plugins, &id, FORGET)?);
    }
    Ok(())
}

/// Whether [`sweep`] has something to do.
pub fn has_notes(plugins: &Path) -> bool {
    !ids_of(plugins, FORGET).is_empty()
}

/// Take over what is noted for [`sweep`] in `other`, another plugins folder,
/// except the connectors `kept`, which it goes on using.
pub(super) fn take_notes(
    plugins: &Path,
    other: &Path,
    kept: &[ConnectorDef],
) -> Result<(), PluginError> {
    let _lock = open(plugins)?;
    for id in ids_of(other, FORGET) {
        if kept.iter().any(|def| def.id == id) {
            continue;
        }
        if let Ok(spec) = read_personal::<ConnectorSpec>(other, &id, FORGET) {
            write_personal(plugins, &id, FORGET, &spec)?;
        }
        disk::remove_file(&personal_path(other, &id, FORGET)?)?;
    }
    Ok(())
}

/// Change the preferences of the connector `id` in the plugin that has it.
/// Returns whether one does.
pub(super) fn update_prefs(
    plugins: &Path,
    id: &str,
    change: impl FnOnce(&mut Prefs),
) -> Result<bool, PluginError> {
    let _lock = open(plugins)?;
    for plugin in ids_of(plugins, SIDECAR) {
        let Ok(mut sidecar) = read_sidecar(plugins, &plugin) else {
            continue;
        };
        if let Some(prefs) = sidecar.state.prefs_of(id) {
            change(prefs);
            write_sidecar(plugins, &sidecar)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Run `write`, which puts the folder of `sidecar` in place with `hash` and
/// then writes the sidecar, so that a crash in between can be recovered.
/// `base` is the hash of the folder before, if there was one.
fn transact(
    plugins: &Path,
    sidecar: &Sidecar,
    base: Option<&str>,
    hash: &str,
    write: impl FnOnce() -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    let next = Next {
        base: base.map(str::to_owned),
        hash: hash.to_owned(),
        sidecar: sidecar.clone(),
    };
    write_personal(plugins, &sidecar.id, NEXT, &next)?;
    let written = write();
    if written.is_err() && base != Some(hash) && next.is_placed(plugins) {
        // The folder could not go back: the next `recover` finishes the write.
        return written;
    }
    let _ = disk::remove_file(&personal_path(plugins, &sidecar.id, NEXT)?);
    written
}

/// A folder name for a plugin called `name` that is not in `reserved` and that
/// nothing in `plugins` uses, not even a sidecar whose folder is missing.
/// A `name` that is already a folder name is kept as it is if it is free.
pub fn free_dir(plugins: &Path, name: &str, reserved: &[String]) -> String {
    let mut taken: Vec<String> = std::fs::read_dir(plugins)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .map(|name| name.to_ascii_lowercase())
        .collect();
    taken.extend(
        ids_of(plugins, SIDECAR)
            .iter()
            .filter_map(|id| read_sidecar(plugins, id).ok())
            .map(|sidecar| sidecar.dir),
    );
    taken.extend(layout::WINDOWS_RESERVED.map(str::to_ascii_lowercase));
    taken.push(RESERVED_DIR.to_owned());
    taken.extend_from_slice(reserved);
    if is_valid_name(name) {
        unique_name(name, &taken)
    } else {
        unique_name(&slug_or(name, "plugin"), &taken)
    }
}

/// Read the plugin of `sidecar`, which takes in here any edit made by hand in
/// the folder.
fn load(plugins: &Path, mut sidecar: Sidecar, now: i64) -> Result<Plugin, PluginError> {
    let contents = Contents::read(&plugins.join(&sidecar.dir), Audience::Own)?;
    let known = sidecar.state.clone();
    if sidecar.state.adopt(&contents, now) {
        note(plugins, &known, Some(&sidecar.state))?;
        write_sidecar(plugins, &sidecar)?;
    }
    Ok(Plugin { sidecar, contents })
}

fn load_by_id(plugins: &Path, id: &str, now: i64) -> Result<Plugin, PluginError> {
    let unreadable = |reason| PluginError::Unreadable {
        reason: Box::new(reason),
    };
    let sidecar = read_sidecar(plugins, id).map_err(|err| match err {
        PluginError::NotFound => PluginError::NotFound,
        err => unreadable(err),
    })?;
    load(plugins, sidecar, now).map_err(unreadable)
}

/// Every plugin of the app, by name, and the ones that cannot be read.
/// Folders without a sidecar are not the app's: they are left alone.
pub fn list(plugins: &Path, now: i64) -> Result<(Vec<Plugin>, Vec<Unreadable>), PluginError> {
    let _lock = open(plugins)?;
    let mut readable = Vec::new();
    let mut unreadable = Vec::new();
    for id in ids_of(plugins, SIDECAR) {
        let (dir, plugin) = match read_sidecar(plugins, &id) {
            Ok(sidecar) => (Some(sidecar.dir.clone()), load(plugins, sidecar, now)),
            Err(err) => (None, Err(err)),
        };
        match plugin {
            Ok(plugin) => readable.push(plugin),
            Err(reason) => unreadable.push(Unreadable { id, dir, reason }),
        }
    }
    readable.sort_by_cached_key(|plugin| {
        let name = plugin.contents.manifest.name.to_lowercase();
        (name, plugin.sidecar.dir.clone())
    });
    Ok((readable, unreadable))
}

pub fn get(plugins: &Path, id: &str, now: i64) -> Result<Plugin, PluginError> {
    let _lock = open(plugins)?;
    load_by_id(plugins, id, now)
}

/// Where the plugin `id` is, or the folder of all of them if its sidecar
/// cannot say.
pub fn folder_of(plugins: &Path, id: &str) -> Result<PathBuf, PluginError> {
    match read_sidecar(plugins, id) {
        Ok(sidecar) => Ok(plugins.join(sidecar.dir)),
        Err(PluginError::NotFound) => Err(PluginError::NotFound),
        Err(_) => Ok(plugins.to_owned()),
    }
}

/// Create the plugin `id` in a folder named after `base`, but not one of
/// `reserved` ([`free_dir`]). `state` holds the ids its pieces already have;
/// the others get one. If it fails, the credentials stored for those ids are
/// the caller's to delete.
pub fn create(
    plugins: &Path,
    id: &str,
    base: &str,
    reserved: &[String],
    edit: Edit,
    mut state: State,
    quarantine: Quarantine<'_>,
) -> Result<Plugin, PluginError> {
    let _lock = open(plugins)?;
    let contents = edit.build(Audience::Own)?;
    state.prune(&contents);
    state.adopt(&contents, state.created_at);
    let sidecar = Sidecar {
        id: id.to_owned(),
        dir: free_dir(plugins, base, reserved),
        state,
    };
    if personal_path(plugins, id, SIDECAR)?.exists() {
        return Err(PluginError::Io);
    }
    transact(plugins, &sidecar, None, &contents.hash, || {
        folder::place(plugins, &sidecar.dir, &contents, quarantine, || {
            write_sidecar(plugins, &sidecar)
        })
    })?;
    Ok(Plugin { sidecar, contents })
}

/// Change the files of the plugin `id`, which must still have the content
/// hash `base`. Once the result of `change` is valid, `secure` receives the
/// plugin before and after and stores the credentials of the connectors with
/// a new id ([`ConnectorState::renew`]), never of the others. [`sweep`] then
/// deletes the credentials that no plugin uses, whatever the result.
pub fn update(
    plugins: &Path,
    id: &str,
    base: &str,
    now: i64,
    change: impl FnOnce(&mut Edit, &mut State) -> Result<(), PluginError>,
    secure: impl FnOnce(&Plugin, &Plugin) -> Result<(), PluginError>,
) -> Result<Updated, PluginError> {
    let _lock = open(plugins)?;
    let before = load_by_id(plugins, id, now)?;
    if before.contents.hash != base {
        return Err(PluginError::Stale);
    }
    let mut edit = before.contents.edit();
    let mut sidecar = before.sidecar.clone();
    change(&mut edit, &mut sidecar.state)?;
    let marked = edit.marked().to_vec();
    let contents = edit.build(Audience::Own)?;
    sidecar.state.prune(&contents);
    sidecar.state.adopt(&contents, now);
    sidecar.state.updated_at = now;
    let after = Plugin { sidecar, contents };
    let (old, new) = (&before.sidecar.state, &after.sidecar.state);
    note(plugins, new, Some(old))?;
    note(plugins, old, Some(new))?;
    secure(&before, &after)?;
    let Plugin { sidecar, contents } = &after;
    transact(plugins, sidecar, Some(base), &contents.hash, || {
        folder::replace(plugins, &sidecar.dir, base, contents, &marked, "", || {
            write_sidecar(plugins, sidecar)
        })
    })?;
    Ok(Updated { before, after })
}

/// Change only what is personal: the switch or a connector's preferences.
pub fn update_state(
    plugins: &Path,
    id: &str,
    change: impl FnOnce(&mut State),
) -> Result<Sidecar, PluginError> {
    let _lock = open(plugins)?;
    let mut sidecar = read_sidecar(plugins, id)?;
    change(&mut sidecar.state);
    write_sidecar(plugins, &sidecar)?;
    Ok(sidecar)
}

/// The connectors of the plugin `id`, which its folder may no longer say.
/// None if the app's own record of it is damaged.
pub fn stored_defs(plugins: &Path, id: &str) -> Result<Vec<ConnectorDef>, PluginError> {
    let _lock = open(plugins)?;
    match read_sidecar(plugins, id) {
        Ok(sidecar) => Ok(sidecar.state.defs()),
        Err(PluginError::NotFound) => Err(PluginError::NotFound),
        Err(_) => Ok(Vec::new()),
    }
}

/// Delete the plugin `id`, readable or not, leaving its credentials to
/// [`sweep`].
pub fn delete(plugins: &Path, id: &str) -> Result<(), PluginError> {
    delete_with(plugins, id, |_| Ok(()))
}

/// Delete the plugin `id`, readable or not, with what `forget` deletes of its
/// connectors. The plugin is out of its place by then: it comes back if
/// `forget` refuses, and if the app dies [`recover`] finishes the deletion,
/// so that it never stays without its credentials. They are also noted for
/// [`sweep`], which can try again. If its sidecar is damaged, only the
/// sidecar goes: nothing else says which folder and which ids were its own.
pub fn delete_with(
    plugins: &Path,
    id: &str,
    forget: impl FnOnce(&[ConnectorDef]) -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    let _lock = open(plugins)?;
    let sidecar = match read_sidecar(plugins, id) {
        Err(PluginError::NotFound) => return Err(PluginError::NotFound),
        read => read.ok(),
    };
    if let Some(sidecar) = &sidecar {
        note(plugins, &sidecar.state, None)?;
    }
    let kept = personal_path(plugins, id, SIDECAR)?;
    let gone = personal_path(plugins, id, GONE)?;
    disk::rename(&kept, &gone)?;
    let aside = match &sidecar {
        Some(sidecar) => folder::set_aside(plugins, &sidecar.dir, ""),
        None => Ok(None),
    };
    let aside = aside.inspect_err(|_| {
        let _ = disk::rename(&gone, &kept);
    })?;
    let defs = sidecar.map_or_else(Vec::new, |sidecar| sidecar.state.defs());
    if let Err(err) = forget(&defs) {
        if let Some(aside) = aside {
            aside.put_back();
        }
        let _ = disk::rename(&gone, &kept);
        return Err(err);
    }
    // What cannot be removed now is removed by the next `recover`.
    if aside.is_none_or(folder::Aside::discard) {
        let _ = disk::remove_file(&gone);
    }
    Ok(())
}
