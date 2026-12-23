//! The plugins of a project: `<root>/.nan/plugins/<dir>/`, and the skills of
//! `<root>/.nan/skills/<name>/`, each read as a plugin with that one skill.
//!
//! Whoever can write to the folder can add a plugin, so one gives nothing
//! until the person approves its exact files. What they approved, and what is
//! personal about it, is in `<realm>/plugins/.nan/projects/<state-id>/`:
//! `state.json`, and in `approved/` a copy of the files, only to show later
//! what changed. Nothing about it is written to the project.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::folder::{self, Audience, Contents, SKILLS_DIR, SkillPiece};
use super::manifest::Manifest;
use super::store::{self, Plugin, RESERVED_DIR, Sidecar, State};
use super::{PluginError, disk, invalid};
use crate::skills::scope::Scope;
use crate::skills::store::Quarantine;
use crate::skills::{
    BundleFile, SKILL_MD, hash_parts, is_valid_id, is_valid_name, layout, project as legacy,
};
use crate::tools::grants;

const STATE: &str = "state.json";
const APPROVED: &str = "approved";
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

impl Place {
    /// The folder of the project `scope`. `None` if the chat does not use one.
    pub fn open(realm: &Path, profile: &str, scope: &Scope) -> Result<Option<Self>, PluginError> {
        if scope.grant_id.is_none() {
            return Ok(None);
        }
        let (conn, root) = scope
            .resolve(realm, profile)
            .map_err(|_| PluginError::NoFolder)?;
        let project = scope.project_id.clone();
        let legacy = legacy::approvals(&conn, &project, &root).map_err(|_| PluginError::Io)?;
        Ok(Some(Self {
            project,
            root,
            legacy,
        }))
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
    /// `.nan/skills`, which the app reads and never writes.
    Skills,
}

impl Origin {
    fn parent(self, root: &Path) -> PathBuf {
        root.join(".nan").join(match self {
            Self::Plugins => "plugins",
            Self::Skills => SKILLS_DIR,
        })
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
        let parent = self.origin.parent(&place.root);
        let skills = match self.origin {
            Origin::Plugins => parent.join(&self.dir).join(SKILLS_DIR),
            Origin::Skills => parent,
        };
        let sidecar = Sidecar {
            id: place.state_id(&self.dir),
            dir: self.dir,
            state: self.record?.state,
        };
        let contents = self.contents;
        Some((skills, Plugin { sidecar, contents }))
    }
}

/// A plugin of the project that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub dir: String,
    pub reason: PluginError,
}

// ------------------------------------------------------------ the folder --

/// The names in the folder of `origin`, sorted, with what makes one unusable.
fn names(root: &Path, origin: Origin) -> Result<Vec<Result<String, Refused>>, PluginError> {
    let parent = origin.parent(root);
    let refused = |dir: String| {
        let reason = PluginError::PathInvalid { path: dir.clone() };
        Refused { dir, reason }
    };
    grants::reject_symlink_components(&parent).map_err(|_| PluginError::PathInvalid {
        path: ".nan".into(),
    })?;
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
        let valid = kind.is_dir() && is_valid_name(&shown) && layout::is_valid_segment(&shown);
        names.push(match (valid, origin) {
            (true, _) if shown == RESERVED_DIR => Err(Refused {
                reason: invalid("dir", "reserved"),
                dir: shown,
            }),
            (true, _) => Ok(shown),
            (false, Origin::Plugins) => Err(refused(shown)),
            (false, Origin::Skills) => continue,
        });
    }
    names.sort_by_cached_key(|entry| match entry {
        Ok(name) => name.clone(),
        Err(refused) => refused.dir.clone(),
    });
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
    let mut edit = folder::Edit::new(Manifest::new(name, None));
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
    if !is_valid_name(dir) || dir == RESERVED_DIR {
        return Err(PluginError::NotFound);
    }
    let origin = match folder::is_there(&Origin::Plugins.parent(&place.root).join(dir)) {
        true => Origin::Plugins,
        false => Origin::Skills,
    };
    load(plugins, place, origin, dir, now)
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

fn read_record(plugins: &Path, id: &str) -> Result<Record, PluginError> {
    let path = projects(plugins).join(id).join(STATE);
    let raw = disk::read(&path, store::MAX_SIDECAR_BYTES, STATE)?;
    let record: Record = serde_json::from_slice(&raw).map_err(|_| invalid(STATE, "invalid"))?;
    if state_id(&record.project, &record.dir) != id || !record.state.has_valid_ids() {
        return Err(invalid(STATE, "invalid"));
    }
    Ok(record)
}

fn write_record(plugins: &Path, record: &Record) -> Result<(), PluginError> {
    let raw = serde_json::to_vec_pretty(record).map_err(|_| PluginError::Io)?;
    if raw.len() > store::MAX_SIDECAR_BYTES {
        return Err(PluginError::TooLarge { path: STATE.into() });
    }
    let id = state_id(&record.project, &record.dir);
    Ok(disk::write(&projects(plugins).join(id).join(STATE), &raw)?)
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
    folder::recover(&home, |_| false);
    store::remove_unfinished_files(&home);
    if let Some(previous) = folder::set_aside(&home, APPROVED)? {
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
    Ok(disk::remove_file(&home.join(STATE))?)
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
/// time, and the damaged ones that are as old. `places` are the folders of all
/// the projects of the app, where the plugins are looked for first: one that
/// is there is seen, even if nobody opened its project for months.
pub fn forget_unseen(realm: &Path, places: &[Place], now: i64) -> Result<(), PluginError> {
    let plugins = store::dir_in(realm);
    see(&plugins, places, now)?;
    remove_states(&plugins, |home, record| {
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
    let incomplete = refused
        .iter()
        .any(|refused| was_approved(&plugins, place, &refused.dir));
    Ok((approved.collect(), incomplete))
}

/// Whether the plugin `dir` was ever approved, with these files or others.
fn was_approved(plugins: &Path, place: &Place, dir: &str) -> bool {
    let home = projects(plugins).join(place.state_id(dir));
    place.legacy.contains_key(dir) || home.join(STATE).exists()
}

/// The approved plugin `dir` as it is now, with the folder that has its
/// skills. One that is not approved any more is [`PluginError::NotFound`].
pub fn get(
    realm: &Path,
    place: &Place,
    dir: &str,
    now: i64,
) -> Result<(PathBuf, Plugin), PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    find(&plugins, place, dir, now)?
        .approved(place)
        .ok_or(PluginError::NotFound)
}

/// The plugin `dir`, approved or not, for the person to review.
pub fn inspect(realm: &Path, place: &Place, dir: &str, now: i64) -> Result<Found, PluginError> {
    let plugins = store::dir_in(realm);
    let _lock = store::open(&plugins)?;
    find(&plugins, place, dir, now)
}

/// Read the plugins of the project, with the ones never approved if `all`.
fn scan(
    plugins: &Path,
    place: &Place,
    now: i64,
    all: bool,
) -> Result<(Vec<Found>, Vec<Refused>), PluginError> {
    let _lock = store::open(plugins)?;
    let mut found: Vec<Found> = Vec::new();
    let mut refused: Vec<Refused> = Vec::new();
    let mut new = 0;
    // The names in `.nan/plugins`, which the skills cannot have.
    let mut taken: Vec<String> = Vec::new();
    for origin in [Origin::Plugins, Origin::Skills] {
        for name in names(&place.root, origin)? {
            let dir = match &name {
                Ok(dir) => dir.clone(),
                Err(refused) => refused.dir.clone(),
            };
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
            let read = match name {
                Err(refused) => Err(refused.reason),
                Ok(_) if !known && new > MAX_NEW => {
                    Err(PluginError::TooLarge { path: dir.clone() })
                }
                Ok(_) => load(plugins, place, origin, &dir, now),
            };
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
    let mut state = previous.clone().unwrap_or_else(|| State::new(now));
    state.prune(&found.contents);
    state.adopt(&found.contents, now);
    state.updated_at = now;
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
