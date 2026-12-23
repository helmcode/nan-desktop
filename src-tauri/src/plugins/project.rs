//! The plugins of a project: `<root>/.nan/plugins/<dir>/`, and the skills of
//! `<root>/.nan/skills/<name>/`, each read as a plugin with that one skill.
//!
//! Whoever can write to the folder can add a plugin, so one gives nothing
//! until the person approves its exact files. What they approved, and what is
//! personal about it, is in `<realm>/plugins/.nan/projects/<state-id>/`:
//! `state.json`, and in `approved/` a copy of the files, only to show later
//! what changed. Nothing about it is written to the project.
//!
//! The app also writes plugins there: the ones the person creates, edits or
//! deletes. What they write is approved for them, and for nobody else.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::folder::{
    self, Audience, Contents, Edit, Leftover, SKILLS_DIR, SkillPiece, split_skill_path,
};
use super::manifest::Manifest;
use super::store::{self, Plugin, Prefs, RESERVED_DIR, Sidecar, State};
use super::{PluginError, disk, invalid};
use crate::connectors::model::ConnectorDef;
use crate::skills::scope::Scope;
use crate::skills::store::{Quarantine, is_quarantined};
use crate::skills::{
    BundleFile, SKILL_MD, hash_parts, is_valid_id, is_valid_name, layout, project as legacy,
};
use crate::tools::grants;

const STATE: &str = "state.json";
const APPROVED: &str = "approved";
/// The state of a plugin that is being deleted.
const DELETED: &str = "deleted.json";
/// The most plugins never approved that are read in one project.
pub const MAX_NEW: usize = 100;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long the state of a plugin is kept without its folder being seen.
const UNSEEN_MS: i64 = 30 * DAY_MS;

/// A project's folder, as the person has it now.
#[derive(Debug, Clone)]
pub struct Place {
    pub project: String,
    /// Canonical, and one that the person gave access to.
    pub root: PathBuf,
    /// The skills of `.nan/skills` approved in this place before they were
    /// plugins: by name, the id of what was approved and its switch.
    pub legacy: BTreeMap<String, (String, bool)>,
}

/// Where the projects of an account are.
#[derive(Default)]
pub struct Places {
    pub known: Vec<Place>,
    /// The projects with a folder that cannot be used now.
    pub unknown: Vec<String>,
}

impl Place {
    /// The folder of the project `scope`. `None` if the chat does not use one.
    pub fn open(realm: &Path, profile: &str, scope: &Scope) -> Result<Option<Self>, PluginError> {
        if scope.grant_id.is_none() {
            return Ok(None);
        }
        let (conn, root) = scope
            .resolve(realm, profile)
            .map_err(|_| PluginError::NoFolder)?;
        Self::at(&conn, &scope.project_id, root).map(Some)
    }

    /// The folder of `project`, as the account of `realm` has it.
    pub fn of(realm: &Path, project: &str) -> Result<Self, PluginError> {
        let profiles = crate::profile::load_or_seed(crate::realm::root_of(realm));
        let profiles = profiles.map_err(|_| PluginError::Io)?;
        let (profile, _) = profiles.active_binding().ok_or(PluginError::NoFolder)?;
        let conn = crate::chat_store::open_db(realm).map_err(|_| PluginError::Io)?;
        let grant = crate::projects::resolve_folder(realm, &conn, profile, project)
            .map_err(|_| PluginError::NoFolder)?
            .ok_or(PluginError::NoFolder)?;
        Self::at(&conn, project, grant.canonical_path)
    }

    /// The folders of all the projects of the account. Fails when nobody is
    /// signed in: then there is no saying where they are.
    pub fn all(realm: &Path) -> Result<Places, PluginError> {
        let profiles = crate::profile::load_or_seed(crate::realm::root_of(realm));
        let profiles = profiles.map_err(|_| PluginError::Io)?;
        profiles.active_binding().ok_or(PluginError::NoFolder)?;
        let projects = crate::projects::with_folder(realm).map_err(|_| PluginError::Io)?;
        let mut places = Places::default();
        for project in projects {
            match Self::of(realm, &project) {
                Ok(place) => places.known.push(place),
                Err(_) => places.unknown.push(project),
            }
        }
        Ok(places)
    }

    fn at(conn: &rusqlite::Connection, project: &str, root: PathBuf) -> Result<Self, PluginError> {
        let legacy = legacy::approvals(conn, project, &root).map_err(|_| PluginError::Io)?;
        Ok(Self {
            project: project.to_owned(),
            root,
            legacy,
        })
    }

    /// The SHA-256 that an approval of these files in the folder `dir` covers.
    fn sha256(&self, dir: &str, contents: &Contents) -> String {
        approval_hash(
            &self.project,
            self.root.as_os_str().as_encoded_bytes(),
            dir,
            contents,
        )
    }

    fn state_id(&self, dir: &str) -> String {
        state_id(&self.project, dir)
    }
}

fn approval_hash(project: &str, root: &[u8], dir: &str, contents: &Contents) -> String {
    let place = [project.as_bytes(), root, dir.as_bytes()];
    let files = contents.files().iter();
    hash_parts(
        place
            .into_iter()
            .chain(files.flat_map(|file| [file.path.as_bytes(), &file.bytes])),
    )
}

fn state_id(project: &str, dir: &str) -> String {
    let mut id = hash_parts([project.as_bytes(), dir.as_bytes()]);
    id.truncate(32);
    id
}

/// Which folder of the project a plugin is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Plugins,
    /// `.nan/skills`. Older versions of the app read it too, so a plugin
    /// leaves it only when the person edits or deletes it.
    Skills,
}

impl Origin {
    /// The folder that has the plugin `dir`.
    fn of(root: &Path, dir: &str) -> Self {
        match folder::is_there(&Self::Plugins.parent(root).join(dir)) {
            true => Self::Plugins,
            false => Self::Skills,
        }
    }

    /// Where the skills of the plugin `dir` are.
    fn skills(self, root: &Path, dir: &str) -> PathBuf {
        match self {
            Self::Plugins => self.parent(root).join(dir).join(SKILLS_DIR),
            Self::Skills => self.parent(root),
        }
    }

    fn parent(self, root: &Path) -> PathBuf {
        match self {
            Self::Plugins => root.join(".nan").join("plugins"),
            Self::Skills => legacy::skills_dir(root),
        }
    }

    /// The same, if there is no link on the way.
    fn checked_parent(self, root: &Path) -> Result<PathBuf, PluginError> {
        let parent = self.parent(root);
        grants::reject_symlink_components(&parent).map_err(|_| PluginError::PathInvalid {
            path: ".nan".into(),
        })?;
        Ok(parent)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// The project's folder, to read and to check the copy.
    pub root: String,
    pub sha256: String,
    pub at: i64,
}

/// The file `state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub project: String,
    /// The plugin's folder name.
    pub dir: String,
    pub approved: Approval,
    /// When its folder was last there, to the day.
    pub seen_at: i64,
    #[serde(flatten)]
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Never approved in this folder.
    New,
    /// Not what was approved.
    Changed,
    Approved,
}

/// One plugin of the project.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub dir: String,
    pub origin: Origin,
    /// What an approval of `contents` covers.
    pub sha256: String,
    pub contents: Contents,
    pub status: Status,
    /// What the person has set, if they ever approved it.
    pub record: Option<Record>,
}

impl Found {
    /// The plugin, if it is approved, with the folder that has its skills.
    fn approved(self, place: &Place) -> Option<(PathBuf, Plugin)> {
        if self.status != Status::Approved {
            return None;
        }
        let skills = self.origin.skills(&place.root, &self.dir);
        Some((skills, self.into_plugin(place, 0)))
    }

    /// The plugin as an approval would leave it, to show it. One that is not
    /// approved must not run.
    pub fn into_plugin(self, place: &Place, now: i64) -> Plugin {
        let known = self.status == Status::Approved;
        let state = match self.record {
            Some(record) if known => record.state,
            record => next_state(record.map(|record| record.state), &self.contents, now),
        };
        Plugin {
            sidecar: Sidecar {
                id: place.state_id(&self.dir),
                dir: self.dir,
                state,
            },
            contents: self.contents,
        }
    }
}

/// What is personal of a plugin once `contents` is approved.
fn next_state(previous: Option<State>, contents: &Contents, now: i64) -> State {
    let mut state = previous.unwrap_or_else(|| State::new(now));
    state.prune(contents);
    state.adopt(contents, now);
    state.updated_at = now;
    state
}

/// A plugin of the project that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub dir: String,
    pub reason: PluginError,
}

// ------------------------------------------------------------ the folder --

/// Whether `dir` can be the folder name of a plugin.
fn check_dir(dir: &str) -> Result<(), PluginError> {
    if !is_valid_name(dir) || !layout::is_valid_segment(dir) {
        return Err(PluginError::PathInvalid { path: dir.into() });
    }
    if dir == RESERVED_DIR {
        return Err(invalid("dir", "reserved"));
    }
    Ok(())
}

/// The name of a folder, with what makes it unusable.
type Name = (String, Result<(), PluginError>);

/// The names in the folder of `origin`, sorted.
fn names(root: &Path, origin: Origin) -> Result<Vec<Name>, PluginError> {
    let parent = origin.checked_parent(root)?;
    let entries = match std::fs::read_dir(&parent) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(PluginError::Io),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| PluginError::Io)?;
        let shown = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().map_err(|_| PluginError::Io)?;
        // Hidden ones are writes in progress and what other tools leave.
        if shown.starts_with('.') || kind.is_file() {
            continue;
        }
        let checked = match kind.is_dir() {
            true => check_dir(&shown),
            false => Err(PluginError::PathInvalid {
                path: shown.clone(),
            }),
        };
        if origin == Origin::Skills && matches!(checked, Err(PluginError::PathInvalid { .. })) {
            continue;
        }
        names.push((shown, checked));
    }
    names.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(names)
}

/// Read the plugin `dir` once. A folder of `.nan/skills` that is not a skill
/// is [`PluginError::NotFound`].
fn read(
    place: &Place,
    origin: Origin,
    dir: &str,
) -> Result<(Contents, Vec<BundleFile>), PluginError> {
    let path = origin.parent(&place.root).join(dir);
    let refused = |_| PluginError::PathInvalid { path: dir.into() };
    grants::reject_symlink_components(&path).map_err(refused)?;
    let files = folder::read_files(&path)?;
    grants::verify_stable(&place.root, &path).map_err(refused)?;
    match origin {
        Origin::Plugins => Ok((Contents::parse(files, Audience::Shared)?, Vec::new())),
        Origin::Skills => Ok((as_plugin(dir, &files)?, files)),
    }
}

/// The skill `name`, with the files `files`, as a plugin.
fn as_plugin(name: &str, files: &[BundleFile]) -> Result<Contents, PluginError> {
    if !files.iter().any(|file| file.path == SKILL_MD) {
        return Err(PluginError::NotFound);
    }
    let mut edit = Edit::new(Manifest::new(name, None));
    edit.set_skill(name, files.to_vec());
    let plain = edit.clone().build(Audience::Shared)?;
    if let Some(SkillPiece {
        title, description, ..
    }) = plain.skills.first()
    {
        edit.manifest = Manifest::for_piece(title, Some(description));
    }
    edit.build(Audience::Shared)
}

/// The plugin `dir`, read from the folder that has it.
fn find(plugins: &Path, place: &Place, dir: &str, now: i64) -> Result<Found, PluginError> {
    check_dir(dir).map_err(|_| PluginError::NotFound)?;
    load(plugins, place, Origin::of(&place.root, dir), dir, now)
}

fn load(
    plugins: &Path,
    place: &Place,
    origin: Origin,
    dir: &str,
    now: i64,
) -> Result<Found, PluginError> {
    let (contents, files) = read(place, origin, dir).map_err(|err| match err {
        PluginError::MissingFolder => PluginError::NotFound,
        err => err,
    })?;
    let sha256 = place.sha256(dir, &contents);
    let mut record = read_record(plugins, &place.state_id(dir)).ok();
    if record.is_none()
        && origin == Origin::Skills
        && let Some((id, on)) = place.legacy.get(dir)
        && legacy::approval_id(&place.project, &place.root, dir, &files) == *id
    {
        let mut state = State::new(now);
        // The switch of a skill that only the user picks was always off.
        state.enabled = *on || contents.skills.iter().any(|skill| skill.manual);
        state.adopt(&contents, now);
        record = Some(keep(plugins, place, dir, &contents, state, now)?);
    }
    let status = match &record {
        Some(record) if record.approved.sha256 == sha256 => Status::Approved,
        Some(record) if record.approved.root == place.root.to_string_lossy() => Status::Changed,
        _ => Status::New,
    };
    Ok(Found {
        dir: dir.to_owned(),
        origin,
        sha256,
        contents,
        status,
        record,
    })
}

// ------------------------------------------------------------ the state --

/// Where the states of the plugins of every project are.
fn projects(plugins: &Path) -> PathBuf {
    plugins.join(store::SIDECAR_DIR).join("projects")
}

/// Where the state `id` is, and where a deletion that did not end leaves it.
fn state_files(plugins: &Path, id: &str) -> [PathBuf; 2] {
    let home = projects(plugins).join(id);
    [STATE, DELETED].map(|name| home.join(name))
}

fn read_record(plugins: &Path, id: &str) -> Result<Record, PluginError> {
    let [state, deleted] = state_files(plugins, id);
    let record: Record = match store::read_json(&state, STATE) {
        Err(PluginError::NotFound) => store::read_json(&deleted, STATE)?,
        read => read?,
    };
    if state_id(&record.project, &record.dir) != id || !record.state.has_valid_ids() {
        return Err(invalid(STATE, "invalid"));
    }
    Ok(record)
}

fn write_record(plugins: &Path, record: &Record) -> Result<(), PluginError> {
    let id = state_id(&record.project, &record.dir);
    store::write_json(&projects(plugins).join(id).join(STATE), STATE, record)
}

/// Write the approval of `contents`: its copy first. A failure or a crash in
/// between leaves the previous approval, if any, without a copy of its files.
fn keep(
    plugins: &Path,
    place: &Place,
    dir: &str,
    contents: &Contents,
    state: State,
    now: i64,
) -> Result<Record, PluginError> {
    let record = Record {
        project: place.project.clone(),
        dir: dir.to_owned(),
        approved: Approval {
            root: place.root.to_string_lossy().into_owned(),
            sha256: place.sha256(dir, contents),
            at: now,
        },
        seen_at: now,
        state,
    };
    let home = projects(plugins).join(place.state_id(dir));
    folder::recover(&home, |_, _, _| Leftover::Remove);
    store::remove_unfinished_files(&home);
    if let Some(previous) = folder::set_aside(&home, APPROVED, "")? {
        previous.discard();
    }
    let none = Quarantine::Paths(&[]);
    folder::place(&home, APPROVED, contents, none, || {
        write_record(plugins, &record)
    })?;
    Ok(record)
}

/// The files that were approved, if their copy is whole.
pub fn approved_copy(realm: &Path, record: &Record) -> Option<Contents> {
    let id = state_id(&record.project, &record.dir);
    let copy = projects(&store::dir_in(realm)).join(id).join(APPROVED);
    let contents = Contents::read(&copy, Audience::Shared).ok()?;
    let root = record.approved.root.as_bytes();
    let sha256 = approval_hash(&record.project, root, &record.dir, &contents);
    (sha256 == record.approved.sha256).then_some(contents)
}

/// The ids of the states and their folders. Anything else that is there, like
/// a file of the system, is not one.
fn homes(plugins: &Path) -> Vec<(String, PathBuf)> {
    let entries = std::fs::read_dir(projects(plugins)).into_iter().flatten();
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .filter(|(id, _)| is_valid_id(id))
        .collect()
}

/// Every state, or the error of the first one that is damaged. A folder
/// without one is what a crash left of an approval or of a removal.
pub(super) fn records(plugins: &Path) -> Result<Vec<Record>, PluginError> {
    homes(plugins)
        .iter()
        .map(|(id, _)| read_record(plugins, id))
        .filter(|record| !matches!(record, Err(PluginError::NotFound)))
        .collect()
}

/// Remove the states for which `unwanted` says so, and what a crash left.
/// The credentials are left noted for [`store::sweep`]. One that cannot be
/// removed does not stop the rest: the first error is returned at the end.
fn remove_states(
    plugins: &Path,
    unwanted: impl Fn(&Path, &Result<Record, PluginError>) -> bool,
) -> Result<(), PluginError> {
    let _lock = store::open(plugins)?;
    let mut result = Ok(());
    for (id, home) in homes(plugins) {
        let record = read_record(plugins, &id);
        if !matches!(record, Err(PluginError::NotFound)) {
            if !unwanted(&home, &record) {
                continue;
            }
            if let Err(err) = remove_state(plugins, &home, record.ok()) {
                result = result.and(Err(err));
                continue;
            }
        }
        // Without its file, what is left now is removed the next time.
        let _ = disk::remove_dir_all(&home);
    }
    result
}

/// Remove the file of a state, with its credentials noted first.
fn remove_state(plugins: &Path, home: &Path, record: Option<Record>) -> Result<(), PluginError> {
    if let Some(record) = record {
        store::note(plugins, &record.state, None)?;
    }
    // The one in use goes last, since the other would take its place.
    for file in [DELETED, STATE] {
        match disk::remove_file(&home.join(file)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Remove the states of the plugins of `project`, which is no longer in the
/// app.
pub fn forget_project(realm: &Path, project: &str) -> Result<(), PluginError> {
    remove_states(&store::dir_in(realm), |_, record| {
        record
            .as_ref()
            .is_ok_and(|record| record.project == project)
    })
}

/// Remove the states of the plugins whose folder has not been seen for a long
/// time, and the damaged ones that are as old. The plugins are looked for in
/// `places` first: one that is there is seen, even if nobody opened its
/// project for months. Where a folder is unknown, nothing is said to be gone;
/// a damaged state can be of any project.
pub fn forget_unseen(realm: &Path, places: &Places, now: i64) -> Result<(), PluginError> {
    let plugins = store::dir_in(realm);
    see(&plugins, &places.known, now)?;
    remove_states(&plugins, |home, record| {
        let unknown = match record {
            Ok(record) => places.unknown.contains(&record.project),
            Err(_) => !places.unknown.is_empty(),
        };
        if unknown {
            return false;
        }
        let seen = match record {
            Ok(record) => Some(record.seen_at),
            Err(_) => std::fs::metadata(home.join(STATE))
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|age| i64::try_from(age.as_millis()).ok()),
        };
        seen.is_some_and(|seen| now.saturating_sub(seen) > UNSEEN_MS)
    })
}

/// Note which of the plugins with a state have their folder in `places`.
fn see(plugins: &Path, places: &[Place], now: i64) -> Result<(), PluginError> {
    let _lock = store::open(plugins)?;
    for (id, _) in homes(plugins) {
        let Ok(record) = read_record(plugins, &id) else {
            continue;
        };
        let there = |place: &Place| {
            place.project == record.project
                && [Origin::Plugins, Origin::Skills]
                    .iter()
                    .any(|origin| folder::is_there(&origin.parent(&place.root).join(&record.dir)))
        };
        if places.iter().any(there) {
            mark_seen(plugins, &id, now);
        }
    }
    Ok(())
}

// ------------------------------------------------------------- the reads --

/// The plugins of the project, for the person to see: approved or not, and
/// the ones that cannot be read.
pub fn list(
    realm: &Path,
    place: &Place,
    now: i64,
) -> Result<(Vec<Found>, Vec<Refused>), PluginError> {
    scan(&store::dir_in(realm), place, now, true)
}

/// The approved plugins of the project, each with the folder that has its
/// skills, and whether any that was approved cannot be read. Only the folders
/// that were ever approved are read.
pub fn approved(
    realm: &Path,
    place: &Place,
    now: i64,
) -> Result<(Vec<(PathBuf, Plugin)>, bool), PluginError> {
    let plugins = store::dir_in(realm);
    let (found, refused) = scan(&plugins, place, now, false)?;
    let approved = found.into_iter().filter_map(|found| found.approved(place));
    Ok((approved.collect(), !refused.is_empty()))
}

/// Whether the plugin `dir` was ever approved, with these files or others.
fn was_approved(plugins: &Path, place: &Place, dir: &str) -> bool {
    let states = state_files(plugins, &place.state_id(dir));
    place.legacy.contains_key(dir) || states.iter().any(|state| state.exists())
}

/// The approved plugin `dir` as it is now, with the folder that has its
/// skills. One that is not approved any more is [`PluginError::NotFound`].
pub fn get(
    realm: &Path,
    place: &Place,
    dir: &str,
    now: i64,
) -> Result<(PathBuf, Plugin), PluginError> {
    let found = inspect(realm, place, dir, now)?;
    found.approved(place).ok_or(PluginError::NotFound)
}

/// The plugin `dir`, approved or not, for the person to review.
pub fn inspect(realm: &Path, place: &Place, dir: &str, now: i64) -> Result<Found, PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    find(&plugins, place, dir, now)
}

/// Read the plugins of the project. Unless `all`, only the ones that were ever
/// approved are read, returned or refused.
fn scan(
    plugins: &Path,
    place: &Place,
    now: i64,
    all: bool,
) -> Result<(Vec<Found>, Vec<Refused>), PluginError> {
    let _lock = store::open(plugins)?;
    let _writing = recover(plugins, place)?;
    let mut found: Vec<Found> = Vec::new();
    let mut refused: Vec<Refused> = Vec::new();
    let mut new = 0;
    // The names in `.nan/plugins`, which the skills cannot have.
    let mut taken: Vec<String> = Vec::new();
    for origin in [Origin::Plugins, Origin::Skills] {
        for (dir, checked) in names(&place.root, origin)? {
            match origin {
                Origin::Plugins => taken.push(dir.clone()),
                Origin::Skills if taken.contains(&dir) => continue,
                Origin::Skills => {}
            }
            let known = was_approved(plugins, place, &dir);
            if !known && !all {
                continue;
            }
            new += usize::from(!known);
            let read = checked.and_then(|()| {
                if !known && new > MAX_NEW {
                    return Err(PluginError::TooLarge { path: dir.clone() });
                }
                load(plugins, place, origin, &dir, now)
            });
            match read {
                Ok(plugin) => found.push(plugin),
                // It went away, or it is not a skill.
                Err(PluginError::NotFound) => continue,
                Err(reason) => refused.push(Refused {
                    dir: dir.clone(),
                    reason,
                }),
            }
            mark_seen(plugins, &place.state_id(&dir), now);
        }
    }
    found.sort_by_cached_key(|plugin| {
        let name = plugin.contents.manifest.name.to_lowercase();
        (name, plugin.dir.clone())
    });
    Ok((found, refused))
}

/// Note that the folder of a plugin is there, at most once a day. If it
/// cannot be written, the next read tries again.
fn mark_seen(plugins: &Path, id: &str, now: i64) {
    if let Ok(mut record) = read_record(plugins, id)
        && now.saturating_sub(record.seen_at) >= DAY_MS
    {
        record.seen_at = now;
        let _ = write_record(plugins, &record);
    }
}

// ------------------------------------------------------------ the writes --

/// Approve the plugin `dir` with the files that `sha256` covers, which are the
/// ones the person saw. A new one is turned on; the others keep their switch.
pub fn approve(
    realm: &Path,
    place: &Place,
    dir: &str,
    sha256: &str,
    now: i64,
) -> Result<Record, PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    let found = find(&plugins, place, dir, now)?;
    if found.sha256 != sha256 {
        return Err(PluginError::Stale);
    }
    let previous = match found.record {
        Some(record) if found.status == Status::Approved => return Ok(record),
        record => record.map(|record| record.state),
    };
    let state = next_state(previous.clone(), &found.contents, now);
    if let Some(previous) = &previous {
        store::note(&plugins, previous, Some(&state))?;
    }
    keep(&plugins, place, dir, &found.contents, state, now)
}

/// Change only what is personal of the plugin `dir`: the switch or a
/// connector's preferences.
pub fn update_state(
    realm: &Path,
    project: &str,
    dir: &str,
    change: impl FnOnce(&mut State),
) -> Result<Record, PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    let mut record = read_record(&plugins, &state_id(project, dir))?;
    change(&mut record.state);
    write_record(&plugins, &record)?;
    Ok(record)
}

/// The lock that every account of the app takes to write in the folder of a
/// project, which they can share. It goes after the one of `plugins`.
fn lock_projects(plugins: &Path) -> Result<disk::Lock, PluginError> {
    let realm = plugins.parent().ok_or(PluginError::Io)?;
    disk::lock(crate::realm::root_of(realm))
}

/// Who writes the plugin `dir` of the project: the state that says what was
/// saved. The folder can have others, of another project or account.
fn author(plugins: &Path, place: &Place, dir: &str) -> String {
    let id = place.state_id(dir);
    let parts = [plugins.as_os_str().as_encoded_bytes(), id.as_bytes()];
    let mut tag = hash_parts(parts);
    tag.truncate(16);
    tag
}

/// What to do with the folder `old` that a write of the plugin `dir` of
/// `origin` left aside. If something took its place, only its author can tell
/// whether that was saved, so the others leave it there.
fn settle(
    plugins: &Path,
    place: &Place,
    origin: Origin,
    dir: &str,
    by: &str,
    old: &Path,
) -> Leftover {
    let there = [Origin::Plugins, origin]
        .map(|origin| (origin, origin.parent(&place.root).join(dir)))
        .into_iter()
        .find(|(_, path)| folder::is_there(path));
    let Some((now, path)) = there else {
        return Leftover::Restore;
    };
    if by != author(plugins, place, dir) {
        return Leftover::Keep;
    }
    let Ok(record) = read_record(plugins, &place.state_id(dir)) else {
        return Leftover::Keep;
    };
    let approved = |origin: Origin, path: &Path| {
        contents_in(origin, dir, path)
            .is_some_and(|contents| place.sha256(dir, &contents) == record.approved.sha256)
    };
    if approved(now, &path) {
        return Leftover::Remove;
    }
    if !approved(origin, old) {
        return Leftover::Keep;
    }
    // An edit that moved a skill, and that was not saved.
    if now != origin {
        match folder::set_aside(&now.parent(&place.root), dir, by) {
            Ok(Some(edit)) => edit.discard(),
            Ok(None) => true,
            Err(_) => return Leftover::Keep,
        };
    }
    Leftover::Restore
}

/// The folder where the app writes the plugins of the project, with the lock
/// to do it. What an interrupted write left there, or in the folder of the
/// skills, is settled first. The caller holds the lock of `plugins`.
fn recover(plugins: &Path, place: &Place) -> Result<(disk::Lock, PathBuf), PluginError> {
    let lock = lock_projects(plugins)?;
    let parent = Origin::Plugins.checked_parent(&place.root)?;
    folder::recover(&parent, |dir, by, old| {
        settle(plugins, place, Origin::Plugins, dir, by, old)
    });
    if let Ok(skills) = Origin::Skills.checked_parent(&place.root) {
        folder::recover(&skills, |dir, by, old| {
            settle(plugins, place, Origin::Skills, dir, by, old)
        });
    }
    Ok((lock, parent))
}

/// Write the new plugin `edit`, called `name`, in the project. The person who
/// creates it has approved it. `state` has its connectors.
pub fn create(
    realm: &Path,
    place: &Place,
    name: &str,
    edit: Edit,
    state: State,
    marked: Quarantine<'_>,
) -> Result<Plugin, PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    let (_writing, parent) = recover(&plugins, place)?;
    // The state of a plugin whose folder is away is not for another one.
    let mut taken: Vec<String> = homes(&plugins)
        .iter()
        .filter_map(|(id, _)| read_record(&plugins, id).ok())
        .filter(|record| record.project == place.project)
        .map(|record| record.dir)
        .collect();
    for (name, _) in names(&place.root, Origin::Skills)? {
        taken.push(name.to_ascii_lowercase());
    }
    let dir = store::free_dir(&parent, name, &taken);
    let contents = edit.build(Audience::Shared)?;
    let now = state.updated_at;
    let state = next_state(Some(state), &contents, now);
    folder::place(&parent, &dir, &contents, marked, || {
        keep(&plugins, place, &dir, &contents, state.clone(), now).map(drop)
    })?;
    let sidecar = Sidecar {
        id: place.state_id(&dir),
        dir,
        state,
    };
    Ok(Plugin { sidecar, contents })
}

/// The approved plugin `dir`, to change it, with the folder that has its
/// skills. One that has to be reviewed first is [`PluginError::Stale`].
pub fn own(
    realm: &Path,
    place: &Place,
    dir: &str,
    now: i64,
) -> Result<(PathBuf, Plugin), PluginError> {
    let found = inspect(realm, place, dir, now)?;
    found.approved(place).ok_or(PluginError::Stale)
}

/// Edit the approved plugin `dir`, whose content hash must still be `base`,
/// and approve the result. One in `.nan/skills` moves to `.nan/plugins`.
/// `secure` stores the credentials before anything is written. Returns the
/// connectors it had before too.
pub fn update(
    realm: &Path,
    place: &Place,
    dir: &str,
    base: &str,
    now: i64,
    change: impl FnOnce(&mut Edit, &mut State) -> Result<(), PluginError>,
    secure: impl FnOnce() -> Result<(), PluginError>,
) -> Result<(Vec<ConnectorDef>, Plugin), PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    let (_writing, parent) = recover(&plugins, place)?;
    let found = find(&plugins, place, dir, now)?;
    let origin = found.origin;
    let (skills, before) = found.approved(place).ok_or(PluginError::Stale)?;
    if before.contents.hash != base {
        return Err(PluginError::Stale);
    }
    let mut edit = before.contents.edit();
    let old = &before.sidecar.state;
    let mut state = old.clone();
    change(&mut edit, &mut state)?;
    let mut marked = edit.marked().to_vec();
    let contents = edit.build(Audience::Shared)?;
    let state = next_state(Some(state), &contents, now);
    store::note(&plugins, &state, Some(old))?;
    store::note(&plugins, old, Some(&state))?;
    secure()?;
    let approve = || keep(&plugins, place, dir, &contents, state.clone(), now).map(drop);
    let by = author(&plugins, place, dir);
    match origin {
        Origin::Plugins => folder::replace(&parent, dir, base, &contents, &marked, &by, approve)?,
        Origin::Skills => {
            marked.extend(contents.files().iter().filter_map(|file| {
                let (name, rest) = split_skill_path(&file.path)?;
                is_quarantined(&skills.join(name).join(rest)).then(|| file.path.clone())
            }));
            let marked = Quarantine::Paths(&marked);
            let aside = folder::set_aside(&skills, dir, &by)?.ok_or(PluginError::Stale)?;
            let placed = match hash_in(origin, dir, aside.path()).as_deref() == Some(base) {
                true => folder::place(&parent, dir, &contents, marked, approve),
                false => Err(PluginError::Stale),
            };
            match placed {
                Ok(()) => aside.discard(),
                Err(err) => {
                    // If the new one could not be taken away, the skill waits
                    // aside for [`settle`].
                    if !folder::is_there(&parent.join(dir)) {
                        aside.put_back();
                    }
                    return Err(err);
                }
            };
        }
    }
    let after = Plugin {
        sidecar: Sidecar {
            state,
            ..before.sidecar.clone()
        },
        contents,
    };
    Ok((before.sidecar.state.defs(), after))
}

/// The connectors that the person has of the plugin `dir`, approved or not.
pub fn stored_defs(
    realm: &Path,
    project: &str,
    dir: &str,
) -> Result<Vec<ConnectorDef>, PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    match read_record(&plugins, &state_id(project, dir)) {
        Ok(record) => Ok(record.state.defs()),
        Err(PluginError::NotFound) => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

/// The content hash of the plugin `dir` of `origin` whose folder is at `path`
/// now. `None` if it cannot be read.
fn hash_in(origin: Origin, dir: &str, path: &Path) -> Option<String> {
    match origin {
        Origin::Plugins => folder::hash_of(path),
        Origin::Skills => Some(contents_in(origin, dir, path)?.hash),
    }
}

/// The plugin `dir` of `origin` whose folder is at `path` now, if it can be
/// read.
fn contents_in(origin: Origin, dir: &str, path: &Path) -> Option<Contents> {
    let files = folder::read_files(path).ok()?;
    match origin {
        Origin::Plugins => Contents::parse(files, Audience::Shared).ok(),
        Origin::Skills => as_plugin(dir, &files).ok(),
    }
}

/// Delete the approved plugin `dir`, whose content hash must still be `base`,
/// from the project, for everyone, with what is personal of it and what
/// `forget` deletes of its connectors, which is also noted for
/// [`store::sweep`]. If anything fails, the plugin comes back as it was.
pub fn delete(
    realm: &Path,
    place: &Place,
    dir: &str,
    base: &str,
    now: i64,
    forget: impl FnOnce(&[ConnectorDef]) -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    let _writing = recover(&plugins, place)?;
    let found = find(&plugins, place, dir, now)?;
    let Some(record) = found.record.filter(|_| {
        // Not one that somebody changed, or put there, after the person saw it.
        found.status == Status::Approved && found.contents.hash == base
    }) else {
        return Err(PluginError::Stale);
    };
    let parent = found.origin.parent(&place.root);
    let aside = folder::set_aside(&parent, dir, &author(&plugins, place, dir))?
        .ok_or(PluginError::NotFound)?;
    let id = place.state_id(dir);
    let [state, deleted] = state_files(&plugins, &id);
    let erase = || {
        if hash_in(found.origin, dir, aside.path()).as_deref() != Some(base) {
            return Err(PluginError::Stale);
        }
        store::note(&plugins, &record.state, None)?;
        // Renamed, so that bringing it back does not have to write it. If
        // that fails too, [`read_record`] finds it with this name.
        if state.exists() {
            disk::rename(&state, &deleted)?;
        }
        forget(&record.state.defs()).inspect_err(|_| {
            let _ = disk::rename(&deleted, &state);
        })
    };
    if let Err(err) = erase() {
        aside.put_back();
        return Err(err);
    }
    // Its file first: without it, what is left is removed the next time.
    let _ = disk::remove_file(&deleted);
    aside.discard();
    let _ = disk::remove_dir_all(&projects(&plugins).join(id));
    Ok(())
}

/// The folder of the plugin `dir`, readable or not.
pub fn folder_of(place: &Place, dir: &str) -> Result<PathBuf, PluginError> {
    let mut parts = Path::new(dir).components();
    let plain = matches!(parts.next(), Some(std::path::Component::Normal(_)));
    let path = Origin::of(&place.root, dir).parent(&place.root).join(dir);
    if !plain || parts.next().is_some() || !folder::is_there(&path) {
        return Err(PluginError::NotFound);
    }
    grants::reject_symlink_components(&path)
        .map_err(|_| PluginError::PathInvalid { path: dir.into() })?;
    Ok(path)
}

/// Change the preferences of the connector `id` in the project plugin that
/// has it. Returns whether one does.
pub(super) fn update_prefs(
    plugins: &Path,
    id: &str,
    change: impl FnOnce(&mut Prefs),
) -> Result<bool, PluginError> {
    let _lock = store::open(plugins)?;
    for (home, _) in homes(plugins) {
        let Ok(mut record) = read_record(plugins, &home) else {
            continue;
        };
        if let Some(prefs) = record.state.prefs_of(id) {
            change(prefs);
            write_record(plugins, &record)?;
            return Ok(true);
        }
    }
    Ok(false)
}
