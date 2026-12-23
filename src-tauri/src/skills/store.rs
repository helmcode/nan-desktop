//! The local skill store. Each skill is a standard folder
//! `<realm>/skills/<name>/` (SKILL.md plus `references/`, `scripts/`,
//! `assets/`) and a sidecar `<realm>/skills/.nan/<id>.json` with the app's
//! own data. A folder without a sidecar is not an app skill and is never
//! touched. Every write builds the new folder in a hidden sibling and renames
//! it into place; records in the single-file format (`<id>.json`) are moved
//! into folders the first time the store sees them, and are served
//! read-only from that record while they cannot be moved.
//!
//! Reading is lenient: a folder's entries that do not fit the layout are
//! listed as ignored and never read. Writing is strict: every file written
//! passes [`layout::check_files`].

use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::layout::{self, Kind};
use super::{
    BODY_ORDER_HEADING, BundleFile, MAX_BUNDLE_BYTES, MAX_REFERENCE_BYTES, MAX_REFERENCES,
    MAX_SKILL_MD_BYTES, MAX_TITLE_CHARS, REFERENCE_EXTENSIONS, REFERENCES_DIR, ReferenceFile,
    SKILL_MD, Skill, SkillError, SkillInput, build, build_with_name, extension, is_valid_id,
    is_valid_name, name_kept, now_millis, one_line, ordered_body, parse_skill_md_strict, slugify,
    to_nfc, unique_name, unique_title, unquote, write_atomic,
};

/// The folder, inside the skills folder, that holds the sidecars.
pub const SIDECAR_DIR: &str = ".nan";
/// The extended attribute macOS reads to warn before opening a downloaded file.
#[cfg(target_os = "macos")]
const QUARANTINE_ATTR: &str = "com.apple.quarantine";
/// Build folders and superseded set-aside folders younger than this (ms)
/// are left alone by [`recover`]: another app process may be writing them.
const SWEEP_AFTER_MS: i64 = 10 * 60 * 1000;

/// A single-file record that failed on I/O is tried again once this many ms
/// have passed.
const RETRY_IO_AFTER_MS: i64 = 60 * 1000;

/// One store operation at a time in this process: two windows saving at
/// once never interleave their renames.
static STORE_LOCK: Mutex<()> = Mutex::new(());
/// Single-file records this process could not move because they do not
/// pass the store's checks, and why. Those are tried once per process.
static FAILED: Mutex<Vec<(PathBuf, SkillError)>> = Mutex::new(Vec::new());
/// Single-file records whose move failed on I/O, and when (unix ms).
static IO_FAILED: Mutex<Vec<(PathBuf, i64)>> = Mutex::new(Vec::new());

/// The app's own data about a skill folder, stored at `.nan/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub id: String,
    /// The folder name under the skills folder (the SKILL.md `name`).
    pub dir: String,
    /// Whether the model is told about the skill. Imports that ask for
    /// `disable-model-invocation: true` start disconnected.
    #[serde(default = "connected_by_default")]
    pub connected: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

fn connected_by_default() -> bool {
    true
}

/// One file of a skill folder, relative to the folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileEntry {
    pub path: String,
    pub bytes: u64,
    pub binary: bool,
}

/// A local skill as the renderer sees it: the editable fields, the
/// sidecar's `connected` flag, and the files the form does not edit (every
/// file except SKILL.md and the references shown in the form).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalSkill {
    #[serde(flatten)]
    pub skill: Skill,
    pub connected: bool,
    pub files: Vec<FileEntry>,
    /// Entries of the folder that do not fit the layout: never read or
    /// shared, and kept as they are when the skill is written again.
    pub ignored: Vec<String>,
    /// Set on a single-file record that could not be moved into a folder:
    /// it is served read-only from that record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migration_failed: Option<SkillError>,
}

/// A skill the store knows of but cannot read, or a folder in the skills
/// folder that no skill owns. Deleting a skill by id removes what is left
/// of it; a folder without an id is shown for information only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnreadableSkill {
    /// The skill's id; `None` for a folder no sidecar points at.
    pub id: Option<String>,
    /// The folder name, when it is known.
    pub name: Option<String>,
    pub reason: SkillError,
}

/// Run a store job off the async runtime's worker threads.
pub(crate) async fn blocking<T, F>(job: F) -> Result<T, SkillError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, SkillError> + Send + 'static,
{
    super::blocking(job, || SkillError::Io).await
}

pub(super) fn lock() -> MutexGuard<'static, ()> {
    STORE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Any I/O failure, as the renderer sees it.
pub(crate) fn io<E>(_: E) -> SkillError {
    SkillError::Io
}

/// Read at most `cap` bytes from `reader`; more is `FileTooLarge` for
/// `path`, the file's path inside the skill.
pub(crate) fn read_capped(
    reader: impl std::io::Read,
    cap: usize,
    path: &str,
) -> Result<Vec<u8>, SkillError> {
    let limit = u64::try_from(cap).map_err(io)?.saturating_add(1);
    let mut bytes = Vec::new();
    reader.take(limit).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() > cap {
        return Err(SkillError::FileTooLarge {
            path: path.to_string(),
        });
    }
    Ok(bytes)
}

/// Read the file `rel` of the skill folder `root`, at most `cap` bytes.
fn read_in(root: &Path, rel: &str, cap: usize) -> Result<Vec<u8>, SkillError> {
    let file = std::fs::File::open(root.join(rel)).map_err(io)?;
    read_capped(file, cap, rel)
}

/// Flush a folder's entries after a rename, where the platform lets a
/// folder be opened.
pub(crate) fn sync_dir(dir: &Path) {
    if let Ok(handle) = std::fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

/// A hidden sibling for a write in progress: `.tmp-<id>-<ms>-<uuid>` for a
/// folder being built, `.old-<id>-<ms>-<uuid>` for one set aside.
fn staging_dir(dir: &Path, kind: &str, id: &str) -> PathBuf {
    dir.join(format!(
        ".{kind}-{id}-{}-{}",
        now_millis(),
        uuid::Uuid::new_v4().simple()
    ))
}

/// The kind (`tmp` or `old`), id and start time (unix ms) in a staging
/// folder's name.
fn staging_parts(name: &str) -> Option<(&str, &str, i64)> {
    let rest = name.strip_prefix('.')?;
    let (kind, rest) = rest.split_once('-')?;
    let mut parts = rest.split('-');
    let id = parts.next()?;
    let started = parts.next()?.parse().ok()?;
    ((kind == "tmp" || kind == "old") && is_valid_id(id)).then_some((kind, id, started))
}

/// The staging folders of the skill `id`, of either kind.
fn staged(dir: &Path, id: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(staging_parts)
                .is_some_and(|(_, owner, _)| owner == id)
        })
        .map(|entry| entry.path())
        .collect()
}

/// Whether `path` is a folder (not a link to one).
fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// What `path` is, links not followed; `None` when there is nothing there.
fn metadata(path: &Path) -> Result<Option<std::fs::Metadata>, SkillError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io(err)),
    }
}

fn sidecar_path(dir: &Path, id: &str) -> Result<PathBuf, SkillError> {
    if !is_valid_id(id) {
        return Err(SkillError::NotFound);
    }
    Ok(dir.join(SIDECAR_DIR).join(format!("{id}.json")))
}

fn read_sidecar(dir: &Path, id: &str) -> Result<Sidecar, SkillError> {
    let raw = std::fs::read(sidecar_path(dir, id)?).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => SkillError::NotFound,
        _ => SkillError::Io,
    })?;
    let sidecar: Sidecar = serde_json::from_slice(&raw).map_err(|_| SkillError::NotFound)?;
    if sidecar.id != id || !is_valid_name(&sidecar.dir) {
        return Err(SkillError::NotFound);
    }
    Ok(sidecar)
}

fn write_sidecar(dir: &Path, sidecar: &Sidecar) -> Result<(), SkillError> {
    let raw = serde_json::to_vec_pretty(sidecar).map_err(io)?;
    write_atomic(&sidecar_path(dir, &sidecar.id)?, &raw).map_err(io)
}

/// The ids of every sidecar file, readable or not, sorted.
fn sidecar_ids(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir.join(SIDECAR_DIR)) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name().into_string().ok()?;
            let id = file_name.strip_suffix(".json")?;
            is_valid_id(id).then(|| id.to_string())
        })
        .collect();
    ids.sort();
    ids
}

/// Every readable sidecar, sorted by id.
fn sidecars(dir: &Path) -> Vec<Sidecar> {
    sidecar_ids(dir)
        .iter()
        .filter_map(|id| read_sidecar(dir, id).ok())
        .collect()
}

/// The names no other skill may take: every folder on disk (lowercased, so
/// a case-insensitive file system never sees two that clash), every
/// sidecar's folder, the name of every single-file record other than
/// `record` (the one being moved) and the names Windows reserves, except
/// `own`.
fn taken_names(dir: &Path, own: Option<&str>, record: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| !name.starts_with('.'))
                .map(|name| name.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    names.extend(sidecars(dir).into_iter().map(|sidecar| sidecar.dir));
    names.extend(
        legacy_records(dir)
            .iter()
            .filter(|(id, _)| Some(id.as_str()) != record)
            .filter_map(|(id, path)| read_legacy(path, id).ok())
            .map(|legacy| legacy.name.to_ascii_lowercase()),
    );
    names.extend(
        layout::WINDOWS_RESERVED
            .iter()
            .map(|reserved| reserved.to_ascii_lowercase()),
    );
    names.retain(|name| Some(name.as_str()) != own);
    names
}

// ------------------------------------------------------------ reading --

/// What a skill folder holds: the files that fit the layout, and the
/// entries that do not.
#[derive(Debug, Default)]
struct Index {
    files: Vec<FileEntry>,
    /// The entries that do not fit, as the renderer shows them (at most
    /// [`layout::MAX_FILES`]).
    ignored: Vec<String>,
    /// Every entry that does not fit, as its path relative to the folder.
    /// A save moves these into the new folder as they are.
    carry: Vec<PathBuf>,
}

impl Index {
    fn ignore(&mut self, rel: String, path: PathBuf) {
        if self.ignored.len() < layout::MAX_FILES {
            self.ignored.push(rel);
        }
        self.carry.push(path);
    }
}

/// Index the folder `root`. Symlinks, devices, paths the layout refuses,
/// folders deeper than the layout allows, case duplicates and files past
/// the count cap are ignored, never followed or read; what tools leave
/// behind ([`layout::is_junk`]) is skipped without a word.
fn scan(root: &Path) -> Result<Index, SkillError> {
    let meta = std::fs::symlink_metadata(root).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => SkillError::NotFound,
        _ => SkillError::Io,
    })?;
    if !meta.is_dir() {
        return Err(SkillError::NotFound);
    }
    let mut index = Index::default();
    let mut seen = HashSet::new();
    walk(root, "", 0, &mut index, &mut seen)?;
    index.files.sort_by(|a, b| a.path.cmp(&b.path));
    index.ignored.sort();
    Ok(index)
}

/// Index the entries of `dir`, the folder at `prefix` inside the skill
/// folder (`""` for the root). Only folders whose names are valid segments
/// are walked, so `prefix` is also their path relative to the root.
fn walk(
    dir: &Path,
    prefix: &str,
    depth: usize,
    index: &mut Index,
    seen: &mut HashSet<String>,
) -> Result<(), SkillError> {
    let mut entries: Vec<std::fs::DirEntry> =
        std::fs::read_dir(dir).map_err(io)?.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let raw = entry.file_name();
        let name = raw.to_string_lossy().into_owned();
        if layout::is_junk(&name) {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let rel_path = Path::new(prefix).join(&raw);
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            index.ignore(rel, rel_path);
            continue;
        };
        if meta.is_dir() {
            // A folder that cannot hold a layout path is ignored as a
            // whole, so a save carries it over in one piece.
            let inside = depth + 2 <= layout::MAX_SEGMENTS
                && raw.to_str().is_some_and(layout::is_valid_segment)
                && (depth > 0 || layout::ROOTS.contains(&rel.as_str()));
            if !inside || walk(&entry.path(), &rel, depth + 1, index, seen).is_err() {
                index.ignore(format!("{rel}/"), rel_path);
            }
            continue;
        }
        let kind = if meta.is_file() && raw.to_str().is_some() {
            layout::check_path(&rel).ok()
        } else {
            None
        };
        match kind {
            Some(kind)
                if index.files.len() < layout::MAX_FILES
                    && seen.insert(rel.to_ascii_lowercase()) =>
            {
                index.files.push(FileEntry {
                    path: rel,
                    bytes: meta.len(),
                    binary: kind == Kind::Binary,
                });
            }
            _ => index.ignore(rel, rel_path),
        }
    }
    Ok(())
}

fn cap_for(entry: &FileEntry) -> usize {
    if entry.path == SKILL_MD {
        MAX_SKILL_MD_BYTES
    } else if entry.binary {
        layout::MAX_BINARY_BYTES
    } else {
        layout::MAX_TEXT_BYTES
    }
}

/// What SKILL.md says beyond `name` and `description`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SkillMdExtras {
    /// `metadata.title`: the title the app shows.
    pub title: Option<String>,
    /// `disable-model-invocation: true`.
    pub disable_model_invocation: bool,
}

/// Read `metadata.title` and `disable-model-invocation` from SKILL.md's
/// front matter. Anything it cannot read is left at its default.
pub fn skill_md_extras(text: &str) -> SkillMdExtras {
    let mut extras = SkillMdExtras::default();
    let mut in_metadata = false;
    let front = super::split_skill_md(text)
        .map(|(front, _)| front)
        .unwrap_or_default();
    for line in front.lines() {
        let indented = line.starts_with([' ', '\t']);
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if !indented {
            in_metadata = key == "metadata";
            if key == "disable-model-invocation" {
                extras.disable_model_invocation = value.eq_ignore_ascii_case("true");
            }
        } else if in_metadata && key == "title" {
            let title = one_line(&unquote(value));
            if !title.is_empty() {
                extras.title = Some(title);
            }
        }
    }
    extras
}

/// The front-matter lines SKILL.md keeps when the store writes it again:
/// every top-level key other than `name`, `description` and `metadata`
/// with the lines under it, and every `metadata` entry other than `title`
/// (re-indented by two spaces).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct KeptFrontMatter {
    top: Vec<String>,
    metadata: Vec<String>,
}

/// The lines of SKILL.md's front matter the store keeps, as is.
pub fn kept_front_matter(text: &str) -> KeptFrontMatter {
    let mut kept = KeptFrontMatter::default();
    let mut keep_top = false;
    let mut in_metadata = false;
    let mut child_indent: Option<usize> = None;
    let mut keep_child = false;
    let front = super::split_skill_md(text)
        .map(|(front, _)| front)
        .unwrap_or_default();
    for line in front.lines() {
        // A blank line belongs to the key above it.
        if line.trim().is_empty() {
            if keep_top {
                kept.top.push(String::new());
            } else if in_metadata && keep_child {
                kept.metadata.push(String::new());
            }
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            let key = line.split_once(':').map_or(line, |(key, _)| key).trim();
            in_metadata = key == "metadata";
            keep_top = !in_metadata && key != "name" && key != "description";
            child_indent = None;
            if keep_top {
                kept.top.push(line.to_string());
            }
        } else if in_metadata {
            let level = *child_indent.get_or_insert(indent);
            if indent <= level {
                let key = line.trim_start().split_once(':').map_or("", |(key, _)| key);
                keep_child = key.trim() != "title";
            }
            if keep_child {
                kept.metadata.push(format!(
                    "  {}",
                    line.get(level.min(indent)..).unwrap_or(line)
                ));
            }
        } else if keep_top {
            kept.top.push(line.to_string());
        }
    }
    kept
}

/// A skill folder read from disk.
struct Loaded {
    sidecar: Sidecar,
    root: PathBuf,
    skill: Skill,
    /// The front-matter lines a rewrite keeps.
    kept: KeptFrontMatter,
    /// Whether the body starts with [`BODY_ORDER_HEADING`]: a form save
    /// writes the heading only into a body that has it.
    ordered: bool,
    /// Every indexed file, SKILL.md included.
    all: Vec<FileEntry>,
    /// The indexed files the form does not edit.
    others: Vec<FileEntry>,
    ignored: Vec<String>,
    /// The entries a save moves into the new folder ([`Index::carry`]).
    carry: Vec<PathBuf>,
}

/// Read the folder a sidecar points at. The references the form edits are
/// the text files directly under `references/` that the team library could
/// carry (extension, size, count and bundle total); every other file is
/// listed but not opened.
fn load(dir: &Path, sidecar: Sidecar) -> Result<Loaded, SkillError> {
    let root = dir.join(&sidecar.dir);
    let index = scan(&root)?;
    if !index.files.iter().any(|entry| entry.path == SKILL_MD) {
        return Err(SkillError::PathInvalid {
            path: SKILL_MD.to_string(),
        });
    }
    let raw = read_in(&root, SKILL_MD, MAX_SKILL_MD_BYTES)?;
    let text = String::from_utf8(raw).map_err(|_| SkillError::NotUtf8 {
        path: SKILL_MD.to_string(),
    })?;
    let (_, description, body) = parse_skill_md_strict(&text)?;
    let extras = skill_md_extras(&text);
    let mut skill = Skill {
        id: sidecar.id.clone(),
        name: sidecar.dir.clone(),
        title: extras.title.unwrap_or_else(|| sidecar.dir.clone()),
        description,
        instructions: super::without_order_heading(&body).to_string(),
        references: Vec::new(),
        created_at: sidecar.created_at,
        updated_at: sidecar.updated_at,
    };
    let mut total = super::bundle_files(&skill)
        .first()
        .map_or(0, |file| file.bytes.len());
    let mut others = Vec::new();
    for entry in &index.files {
        if entry.path == SKILL_MD {
            continue;
        }
        match editable_reference(&root, entry, skill.references.len(), total) {
            Some(reference) => {
                total = total.saturating_add(reference.content.len());
                skill.references.push(reference);
            }
            None => others.push(entry.clone()),
        }
    }
    Ok(Loaded {
        sidecar,
        root,
        skill,
        kept: kept_front_matter(&text),
        ordered: body.trim().starts_with(BODY_ORDER_HEADING),
        all: index.files,
        others,
        ignored: index.ignored,
        carry: index.carry,
    })
}

/// `entry` as a form reference, when it is one the team bundle can carry.
fn editable_reference(
    root: &Path,
    entry: &FileEntry,
    count: usize,
    total: usize,
) -> Option<ReferenceFile> {
    let name = entry.path.strip_prefix(&format!("{REFERENCES_DIR}/"))?;
    let ext = extension(name)?;
    let size = usize::try_from(entry.bytes).ok()?;
    if name.contains('/')
        || !REFERENCE_EXTENSIONS.contains(&ext.as_str())
        || size > MAX_REFERENCE_BYTES
        || count >= MAX_REFERENCES
        || total.saturating_add(size) > MAX_BUNDLE_BYTES
    {
        return None;
    }
    let bytes = read_in(root, &entry.path, MAX_REFERENCE_BYTES).ok()?;
    let content = String::from_utf8(bytes).ok()?;
    (!content.contains('\0')).then(|| ReferenceFile {
        name: name.to_string(),
        content,
    })
}

fn load_by_id(dir: &Path, id: &str) -> Result<Loaded, SkillError> {
    load(dir, read_sidecar(dir, id)?)
}

fn local(loaded: Loaded) -> LocalSkill {
    LocalSkill {
        skill: loaded.skill,
        connected: loaded.sidecar.connected,
        files: loaded.others,
        ignored: loaded.ignored,
        migration_failed: None,
    }
}

/// The bytes of `entries`, read from `root`.
fn read_entries(root: &Path, entries: &[FileEntry]) -> Result<Vec<BundleFile>, SkillError> {
    entries
        .iter()
        .map(|entry| {
            Ok(BundleFile {
                path: entry.path.clone(),
                bytes: read_in(root, &entry.path, cap_for(entry))?,
            })
        })
        .collect()
}

// ------------------------------------------------------ legacy records --

fn legacy_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Every single-file record (`<id>.json`, a regular file) in the skills
/// folder, sorted by id.
fn legacy_records(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut records: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name().into_string().ok()?;
            let id = file_name.strip_suffix(".json")?.to_string();
            let path = entry.path();
            let is_file = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
            (is_valid_id(&id) && is_file).then_some((id, path))
        })
        .collect();
    records.sort();
    records
}

fn read_legacy(path: &Path, id: &str) -> Result<Skill, SkillError> {
    let invalid = || SkillError::PathInvalid {
        path: format!("{id}.json"),
    };
    let raw = std::fs::read(path).map_err(io)?;
    let record: Skill = serde_json::from_slice(&raw).map_err(|_| invalid())?;
    if record.id != id {
        return Err(invalid());
    }
    Ok(record)
}

fn failed(path: &Path) -> Option<SkillError> {
    FAILED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(seen, _)| seen == path)
        .map(|(_, err)| err.clone())
}

/// Whether the move of the record at `path` failed on I/O less than
/// `retry_after` ms ago.
fn failed_on_io_within(path: &Path, retry_after: i64) -> bool {
    let now = now_millis();
    IO_FAILED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|(seen, at)| seen == path && now.saturating_sub(*at) <= retry_after)
}

/// Report a record that could not be moved. A failed check is remembered
/// for the rest of the process; an I/O failure is remembered with its time,
/// so the move is tried again later.
fn record_failure(path: &Path, err: SkillError) {
    eprintln!(
        "[skills] could not move {} into a folder: {err}",
        path.display()
    );
    if err == SkillError::Io {
        let mut io_failed = IO_FAILED.lock().unwrap_or_else(PoisonError::into_inner);
        io_failed.retain(|(seen, _)| seen != path);
        io_failed.push((path.to_path_buf(), now_millis()));
    } else {
        FAILED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path.to_path_buf(), err));
    }
}

/// A record that is still on disk, served read-only as it is.
fn legacy_local(id: &str, path: &Path) -> Option<LocalSkill> {
    let skill = read_legacy(path, id).ok()?;
    Some(LocalSkill {
        skill,
        connected: true,
        files: Vec::new(),
        ignored: Vec::new(),
        migration_failed: Some(failed(path).unwrap_or(SkillError::Io)),
    })
}

// ------------------------------------------------------------ writing --

/// The store's front matter, including the newline after the closing delimiter.
fn stored_front_matter(skill: &Skill, kept: &KeptFrontMatter) -> Result<String, SkillError> {
    let description = serde_json::to_string(&skill.description).map_err(io)?;
    let title = serde_json::to_string(&skill.title).map_err(io)?;
    let mut text = format!("---\nname: {}\ndescription: {description}\n", skill.name);
    for line in &kept.top {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("metadata:\n  title: ");
    text.push_str(&title);
    text.push('\n');
    for line in &kept.metadata {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("---\n");
    Ok(text)
}

/// The files of `skill`: its SKILL.md (with `body`), its form references
/// and `others`.
fn skill_files(
    skill: &Skill,
    kept: &KeptFrontMatter,
    body: &str,
    others: Vec<BundleFile>,
) -> Result<Vec<BundleFile>, SkillError> {
    let front = stored_front_matter(skill, kept)?;
    let mut files = vec![BundleFile {
        path: SKILL_MD.to_string(),
        bytes: format!("{front}\n{}\n", body.trim()).into_bytes(),
    }];
    files.extend(skill.references.iter().map(|reference| BundleFile {
        path: format!("{REFERENCES_DIR}/{}", reference.name),
        bytes: reference.content.clone().into_bytes(),
    }));
    files.extend(others);
    Ok(files)
}

/// A file name the layout accepts: `name` itself when it is valid,
/// otherwise its slug plus its lowercase extension. Either way it does not
/// clash, ignoring case, with `taken`, which it joins.
pub fn safe_segment(name: &str, taken: &mut Vec<String>) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let (stem, ext) = match extension(name) {
        Some(ext) => (
            name.get(..name.len().saturating_sub(ext.len() + 1))
                .unwrap_or(name),
            ext,
        ),
        None => (name, String::new()),
    };
    let with_ext = |stem: &str| {
        if ext.is_empty() {
            stem.to_string()
        } else {
            format!("{stem}.{ext}")
        }
    };
    let slug = with_ext(&slugify(stem));
    let base = if layout::is_valid_segment(name) {
        name.to_string()
    } else if layout::is_valid_segment(&slug) {
        slug
    } else {
        with_ext(&format!("{}-file", slugify(stem)))
    };
    let folded: Vec<String> = taken.iter().map(|name| name.to_ascii_lowercase()).collect();
    let mut candidate = base.clone();
    let mut counter = 2;
    while folded.contains(&candidate.to_ascii_lowercase()) {
        let stem = base
            .get(
                ..base
                    .len()
                    .saturating_sub(if ext.is_empty() { 0 } else { ext.len() + 1 }),
            )
            .unwrap_or(&base);
        candidate = with_ext(&format!("{stem}-{counter}"));
        counter += 1;
    }
    taken.push(candidate.clone());
    candidate
}

/// The references with names the layout accepts and without a leading
/// BOM, and the names that changed as `(old, new)`.
fn safe_references(references: &[ReferenceFile]) -> (Vec<ReferenceFile>, Vec<(String, String)>) {
    let mut taken = Vec::new();
    let mut renames = Vec::new();
    let safe = references
        .iter()
        .map(|reference| {
            let name = safe_segment(&to_nfc(&reference.name), &mut taken);
            if name != reference.name {
                renames.push((reference.name.clone(), name.clone()));
            }
            ReferenceFile {
                name,
                content: reference
                    .content
                    .strip_prefix('\u{feff}')
                    .unwrap_or(&reference.content)
                    .to_string(),
            }
        })
        .collect();
    (safe, renames)
}

/// `text` with every exact occurrence of an old name replaced by its new
/// name, in a single left-to-right pass (the longest old name wins).
fn renamed_in(text: &str, renames: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let hit = renames
            .iter()
            .filter(|(old, _)| !old.is_empty() && rest.starts_with(old.as_str()))
            .max_by_key(|(old, _)| old.len());
        match hit {
            Some((old, new)) => {
                out.push_str(new);
                rest = rest.get(old.len()..).unwrap_or_default();
            }
            None => {
                let mut chars = rest.chars();
                if let Some(c) = chars.next() {
                    out.push(c);
                }
                rest = chars.as_str();
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn quarantine(path: &Path) -> std::io::Result<()> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let value = format!("0081;{seconds:x};NaN;");
    xattr::set(path, QUARANTINE_ATTR, value.as_bytes())
}

#[cfg(not(target_os = "macos"))]
fn quarantine(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Whether a file carries the macOS quarantine attribute.
#[cfg(target_os = "macos")]
pub fn is_quarantined(path: &Path) -> bool {
    matches!(xattr::get(path, QUARANTINE_ATTR), Ok(Some(_)))
}

/// Whether a file carries the macOS quarantine attribute.
#[cfg(not(target_os = "macos"))]
pub fn is_quarantined(_path: &Path) -> bool {
    false
}

/// The paths of `entries` that carry the quarantine attribute in `root`.
fn quarantined_paths(root: &Path, entries: &[FileEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| is_quarantined(&root.join(&entry.path)))
        .map(|entry| entry.path.clone())
        .collect()
}

/// Which files [`write_tree`] marks with the quarantine attribute.
#[derive(Debug, Clone, Copy)]
pub enum Quarantine<'a> {
    /// Only these bundle paths.
    Paths(&'a [String]),
    /// Every file: the whole bundle came from someone else.
    All,
}

impl Quarantine<'_> {
    fn covers(self, path: &str) -> bool {
        match self {
            Quarantine::Paths(paths) => paths.iter().any(|marked| marked == path),
            Quarantine::All => true,
        }
    }
}

/// Write `files` under the new folder `tmp`: every file created fresh,
/// mode 0644 and synced. The files `quarantine` covers get the quarantine
/// attribute; a file system that refuses it does not stop the write.
pub(crate) fn write_tree(
    tmp: &Path,
    files: &[BundleFile],
    quarantine_files: Quarantine<'_>,
) -> std::io::Result<()> {
    std::fs::create_dir(tmp)?;
    for file in files {
        let mut target = tmp.to_path_buf();
        for segment in file.path.split('/') {
            target.push(segment);
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o644);
        }
        let mut handle = options.open(&target)?;
        handle.write_all(&file.bytes)?;
        handle.sync_all()?;
        if quarantine_files.covers(&file.path) {
            let _ = quarantine(&target);
        }
    }
    Ok(())
}

/// Put `files` in place as the folder `sidecar.dir` and write the sidecar.
/// `previous` is the skill's current folder, if it has one, and `carry` the
/// entries of it that the store does not write ([`Index::carry`]): they are
/// moved into the new folder as they are. Nothing visible changes until the
/// new folder is complete, and a failure removes only what this call
/// created.
fn commit(
    dir: &Path,
    sidecar: &Sidecar,
    previous: Option<&str>,
    files: &[BundleFile],
    quarantined: &[String],
    carry: &[PathBuf],
) -> Result<(), SkillError> {
    commit_checked(dir, sidecar, previous, files, quarantined, carry, None)
}

fn commit_checked(
    dir: &Path,
    sidecar: &Sidecar,
    previous: Option<&str>,
    files: &[BundleFile],
    quarantined: &[String],
    carry: &[PathBuf],
    expected: Option<(&Sidecar, &[BundleFile])>,
) -> Result<(), SkillError> {
    layout::check_files(files)?;
    if !is_valid_name(&sidecar.dir) {
        return Err(SkillError::NameInvalid);
    }
    std::fs::create_dir_all(dir).map_err(io)?;
    let tmp = staging_dir(dir, "tmp", &sidecar.id);
    if let Err(err) = write_tree(&tmp, files, Quarantine::Paths(quarantined)).map_err(io) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(err);
    }
    let target = dir.join(&sidecar.dir);
    let placed = if previous == Some(sidecar.dir.as_str()) {
        replace_in_place(dir, sidecar, &tmp, &target, carry, expected)
    } else {
        place_new(dir, sidecar, previous, &tmp, &target, carry)
    };
    if placed.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    sync_dir(dir);
    placed
}

/// Swap the built folder `tmp` for the skill's folder `target` of the same
/// name: the current one is set aside, the new one renamed in, the sidecar
/// written, the `carry` entries moved over, and only then the set-aside
/// folder removed. On a failure the set-aside folder goes back and the new
/// one returns to `tmp`; a set-aside folder that cannot go back is restored
/// by [`recover`].
fn replace_in_place(
    dir: &Path,
    sidecar: &Sidecar,
    tmp: &Path,
    target: &Path,
    carry: &[PathBuf],
    expected: Option<(&Sidecar, &[BundleFile])>,
) -> Result<(), SkillError> {
    let old = staging_dir(dir, "old", &sidecar.id);
    std::fs::rename(target, &old).map_err(io)?;
    // A user can edit the skill outside the app while its replacement is
    // staged. Check the actual set-aside folder before retiring anything.
    if let Some((metadata, files)) = expected
        && (!read_sidecar(dir, &sidecar.id).is_ok_and(|current| &current == metadata)
            || !super::install::snapshot(&old, &sidecar.dir).is_ok_and(|current| current == files))
    {
        let _ = std::fs::rename(&old, target);
        return Err(SkillError::Io);
    }
    if let Err(err) = std::fs::rename(tmp, target) {
        let _ = std::fs::rename(&old, target);
        return Err(io(err));
    }
    if let Err(err) = write_sidecar(dir, sidecar) {
        let _ = std::fs::rename(target, tmp);
        let _ = std::fs::rename(&old, target);
        return Err(err);
    }
    retire(&old, target, carry, false);
    Ok(())
}

/// Move the `carry` entries of the replaced folder `old` into `new`, then
/// remove `old`. An entry is renamed, never read or followed; one whose
/// path `new` already has is not moved and goes with `old`. When an entry
/// cannot be moved, `old` stays: a set-aside folder whole, for [`recover`]
/// to try again; a renamed skill's previous folder (`prune`) without the
/// files the store indexes, so only the entries that were not moved
/// remain and it shows as a folder no skill owns.
fn retire(old: &Path, new: &Path, carry: &[PathBuf], prune: bool) {
    let mut moved = true;
    for rel in carry {
        let to = new.join(rel);
        if std::fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        let ok = to
            .parent()
            .is_some_and(|parent| std::fs::create_dir_all(parent).is_ok())
            && std::fs::rename(old.join(rel), &to).is_ok();
        if !ok {
            eprintln!(
                "[skills] could not keep {} in {}",
                rel.display(),
                new.display()
            );
            moved = false;
        }
    }
    if moved {
        let _ = std::fs::remove_dir_all(old);
    } else if prune {
        remove_indexed(old);
    }
}

/// Remove from the folder `root` the files the store indexes and the
/// folders they leave empty.
fn remove_indexed(root: &Path) {
    let Ok(index) = scan(root) else {
        return;
    };
    for entry in &index.files {
        let path = root.join(&entry.path);
        let _ = std::fs::remove_file(&path);
        let mut parent = path.parent();
        while let Some(folder) = parent
            && folder != root
            && std::fs::remove_dir(folder).is_ok()
        {
            parent = folder.parent();
        }
    }
}

/// Put the built folder `tmp` in place under a free name. A new skill gets
/// its sidecar first, so its folder never stands without one ([`recover`]
/// removes a sidecar whose folder never arrived once its build folder is
/// old). A renamed skill gets its
/// new folder first, then the sidecar pointing at it, and its old folder
/// goes last, after the `carry` entries are moved out of it.
fn place_new(
    dir: &Path,
    sidecar: &Sidecar,
    previous: Option<&str>,
    tmp: &Path,
    target: &Path,
    carry: &[PathBuf],
) -> Result<(), SkillError> {
    if std::fs::symlink_metadata(target).is_ok() {
        return Err(SkillError::Io);
    }
    match previous {
        None => {
            write_sidecar(dir, sidecar)?;
            if let Err(err) = std::fs::rename(tmp, target) {
                let _ = std::fs::remove_file(sidecar_path(dir, &sidecar.id)?);
                return Err(io(err));
            }
        }
        Some(previous) => {
            std::fs::rename(tmp, target).map_err(io)?;
            if let Err(err) = write_sidecar(dir, sidecar) {
                let _ = std::fs::rename(target, tmp);
                return Err(err);
            }
            retire(&dir.join(previous), target, carry, true);
        }
    }
    Ok(())
}

// ------------------------------------------------- recovery, migration --

/// Undo what an interrupted write left. Runs at the start of every store
/// operation and costs one listing of the skills folder plus the sidecars.
///
/// - A set-aside folder (`.old-<id>-*`) goes back as its skill's folder as
///   soon as nothing is at that path, whatever its age. One whose skill has
///   no sidecar comes back as a skill of its own ([`adopt_set_aside`]). One
///   whose skill's folder is in place is retired once older than `after`
///   ms: the entries a save keeps move into the folder, and it is removed
///   only when all of them moved. Any other is left as it is.
/// - A build folder (`.tmp-*`) is removed once older than `after` ms.
/// - A sidecar whose folder is missing is removed only beside such an old
///   build folder of its skill (an interrupted create), and never while a
///   set-aside folder of its skill remains. Any other stays, and the skill
///   is listed by [`unreadable`].
fn recover(dir: &Path, after: i64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = now_millis();
    let mut changed = false;
    let mut set_aside: Vec<String> = Vec::new();
    let mut interrupted: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some((kind, id, started)) = staging_parts(&name) else {
            continue;
        };
        let path = entry.path();
        if !is_folder(&path) {
            continue;
        }
        let old_enough = now.saturating_sub(started) > after;
        if kind == "tmp" {
            if old_enough {
                changed |= std::fs::remove_dir_all(&path).is_ok();
                interrupted.push(id.to_string());
            }
            continue;
        }
        match read_sidecar(dir, id) {
            Ok(sidecar) => {
                let target = dir.join(&sidecar.dir);
                if std::fs::symlink_metadata(&target).is_err() {
                    changed |= std::fs::rename(&path, &target).is_ok();
                } else if old_enough
                    && is_folder(&target)
                    && let Ok(index) = scan(&path)
                {
                    retire(&path, &target, &index.carry, false);
                    changed = true;
                }
            }
            Err(_) if sidecar_path(dir, id).is_ok_and(|file| !file.exists()) => {
                changed |= adopt_set_aside(dir, &path, id).is_ok();
            }
            Err(_) => {}
        }
        if std::fs::symlink_metadata(&path).is_ok() {
            set_aside.push(id.to_string());
        }
    }
    for sidecar in sidecars(dir) {
        if is_folder(&dir.join(&sidecar.dir))
            || set_aside.contains(&sidecar.id)
            || !interrupted.contains(&sidecar.id)
        {
            continue;
        }
        if let Ok(file) = sidecar_path(dir, &sidecar.id) {
            changed |= std::fs::remove_file(&file).is_ok();
        }
    }
    if changed {
        sync_dir(dir);
    }
}

/// Bring back the set-aside folder `path` of the skill `id`, which has no
/// sidecar: under the `name` its SKILL.md gives (`skill` when it has none),
/// made free, with a new sidecar. The sidecar is written first, so a
/// failed rename leaves a sidecar whose set-aside folder [`recover`]
/// renames on the next operation.
fn adopt_set_aside(dir: &Path, path: &Path, id: &str) -> Result<(), SkillError> {
    let index = scan(path)?;
    let named = index
        .files
        .iter()
        .any(|entry| entry.path == SKILL_MD)
        .then(|| read_in(path, SKILL_MD, MAX_SKILL_MD_BYTES).ok())
        .flatten()
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|text| parse_skill_md_strict(&text).ok())
        .map(|(name, _, _)| name);
    let base = named.unwrap_or_else(|| "skill".to_string());
    let name = unique_name(&base, &taken_names(dir, None, None));
    let now = now_millis();
    write_sidecar(
        dir,
        &Sidecar {
            id: id.to_string(),
            dir: name.clone(),
            connected: true,
            created_at: now,
            updated_at: now,
        },
    )?;
    std::fs::rename(path, dir.join(name)).map_err(io)
}

/// Move every single-file record into a skill folder, except those that
/// already failed a check in this process and those whose move failed on
/// I/O less than `retry_after` ms ago. A record is removed only once its
/// folder reads back; one that cannot be moved stays where it is and is
/// served read-only.
fn migrate(dir: &Path, retry_after: i64) {
    for (id, path) in legacy_records(dir) {
        if failed(&path).is_some() || failed_on_io_within(&path, retry_after) {
            continue;
        }
        if let Err(err) = migrate_record(dir, &path, &id) {
            record_failure(&path, err);
        }
    }
}

fn migrate_record(dir: &Path, path: &Path, id: &str) -> Result<(), SkillError> {
    let record = read_legacy(path, id)?;
    if let Ok(sidecar) = read_sidecar(dir, id) {
        // A record whose sidecar exists goes once its folder reads back.
        load(dir, sidecar)?;
        return std::fs::remove_file(path).map_err(io);
    }
    let base = if is_valid_name(&record.name) {
        record.name.clone()
    } else {
        slugify(&record.title)
    };
    let (references, renames) = safe_references(&record.references);
    let instructions = renamed_in(&record.instructions, &renames);
    let skill = Skill {
        name: base.clone(),
        references,
        instructions,
        ..record
    };
    let kept = KeptFrontMatter::default();
    let body = ordered_body(&skill.instructions);
    let sidecar = Sidecar {
        id: id.to_string(),
        dir: base.clone(),
        connected: true,
        created_at: skill.created_at,
        updated_at: skill.updated_at,
    };
    let files = skill_files(&skill, &kept, &body, Vec::new())?;
    let owned = sidecars(dir).iter().any(|other| other.dir == base);
    if !owned && layout::is_valid_segment(&base) && folder_holds(&dir.join(&base), &files) {
        // A folder left by an interrupted move holds exactly this record:
        // it is adopted instead of taking a second name.
        write_sidecar(dir, &sidecar)?;
    } else {
        let name = unique_name(&base, &taken_names(dir, None, Some(id)));
        let skill = Skill {
            name: name.clone(),
            ..skill
        };
        let sidecar = Sidecar {
            dir: name,
            ..sidecar
        };
        commit(
            dir,
            &sidecar,
            None,
            &skill_files(&skill, &kept, &body, Vec::new())?,
            &[],
            &[],
        )?;
    }
    load_by_id(dir, id)?;
    std::fs::remove_file(path).map_err(io)
}

/// Whether the folder at `root` holds exactly `files`, byte for byte.
fn folder_holds(root: &Path, files: &[BundleFile]) -> bool {
    let Ok(index) = scan(root) else {
        return false;
    };
    index.ignored.is_empty()
        && index.files.len() == files.len()
        && files.iter().all(|file| {
            index.files.iter().any(|entry| entry.path == file.path)
                && read_in(root, &file.path, file.bytes.len())
                    .is_ok_and(|bytes| bytes == file.bytes)
        })
}

/// Recover from interrupted writes, then move the single-file records.
/// Runs under the store lock at the start of every operation, so a realm
/// claimed while the app runs is migrated on its next use.
fn prepare(dir: &Path) {
    recover(dir, SWEEP_AFTER_MS);
    migrate(dir, RETRY_IO_AFTER_MS);
}

// --------------------------------------------------------- operations --

fn list_unlocked(dir: &Path) -> Vec<LocalSkill> {
    let mut seen: Vec<String> = Vec::new();
    let mut skills: Vec<LocalSkill> = sidecars(dir)
        .into_iter()
        .filter(|sidecar| {
            let first = !seen.contains(&sidecar.dir);
            seen.push(sidecar.dir.clone());
            first
        })
        .filter_map(|sidecar| load(dir, sidecar).ok().map(local))
        .collect();
    let listed: Vec<String> = skills.iter().map(|local| local.skill.id.clone()).collect();
    skills.extend(
        legacy_records(dir)
            .into_iter()
            .filter(|(id, _)| !listed.contains(id))
            .filter_map(|(id, path)| legacy_local(&id, &path)),
    );
    skills.sort_by(|a, b| {
        b.skill
            .updated_at
            .cmp(&a.skill.updated_at)
            .then_with(|| a.skill.title.cmp(&b.skill.title))
    });
    skills
}

/// Every local skill, newest edit first, including the single-file records
/// that could not be moved yet. A skill that cannot be read is left out
/// here and reported by [`unreadable`].
pub fn list_local(dir: &Path) -> Result<Vec<LocalSkill>, SkillError> {
    let _guard = lock();
    prepare(dir);
    Ok(list_unlocked(dir))
}

/// One local skill, or the single-file record with that id.
pub fn get_local(dir: &Path, id: &str) -> Result<LocalSkill, SkillError> {
    let _guard = lock();
    prepare(dir);
    load_by_id(dir, id).map(local).or_else(|err| {
        is_valid_id(id)
            .then(|| legacy_local(id, &legacy_path(dir, id)))
            .flatten()
            .ok_or(err)
    })
}

/// The skills the store knows of but cannot read: a sidecar that does not
/// parse, a sidecar whose folder is gone (`not_found`), a folder without a
/// readable SKILL.md, and a single-file record that does not parse. A skill
/// whose folder is missing while a staging folder of it exists is not
/// listed: it is set aside, which [`recover`] puts back, or being built.
/// Last, every folder no readable sidecar points at, without an id.
pub fn unreadable(dir: &Path) -> Vec<UnreadableSkill> {
    let _guard = lock();
    prepare(dir);
    let records = legacy_records(dir);
    let has_record = |id: &str| records.iter().any(|(record, _)| record == id);
    let mut out = Vec::new();
    for id in sidecar_ids(dir) {
        let (name, reason) = match read_sidecar(dir, &id) {
            Err(_) => (
                None,
                SkillError::PathInvalid {
                    path: format!("{SIDECAR_DIR}/{id}.json"),
                },
            ),
            Ok(sidecar) => match load(dir, sidecar.clone()) {
                Ok(_) => continue,
                Err(_) if has_record(&id) => continue,
                Err(_) if !staged(dir, &id).is_empty() && !is_folder(&dir.join(&sidecar.dir)) => {
                    continue;
                }
                Err(err) => (Some(sidecar.dir), err),
            },
        };
        out.push(UnreadableSkill {
            id: Some(id),
            name,
            reason,
        });
    }
    for (id, path) in &records {
        let listed = out.iter().any(|skill| skill.id.as_ref() == Some(id));
        if let (Err(err), false) = (read_legacy(path, id), listed) {
            out.push(UnreadableSkill {
                id: Some(id.clone()),
                name: None,
                reason: failed(path).unwrap_or(err),
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.extend(
        unowned_folders(dir)
            .into_iter()
            .map(|name| UnreadableSkill {
                id: None,
                name: Some(name),
                reason: SkillError::NotFound,
            }),
    );
    out
}

/// The folders in the skills folder that no readable sidecar points at,
/// sorted. The store never writes into them or removes them.
fn unowned_folders(dir: &Path) -> Vec<String> {
    let owned: Vec<String> = sidecars(dir)
        .into_iter()
        .map(|sidecar| sidecar.dir.to_ascii_lowercase())
        .collect();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| is_folder(&entry.path()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.') && !owned.contains(&name.to_ascii_lowercase()))
        .collect();
    names.sort();
    names
}

/// The same title, reference normalization and ordered body as the creation form.
pub(super) fn form_files(input: &SkillInput) -> Result<Vec<BundleFile>, SkillError> {
    let (references, renames) = safe_references(&input.references);
    let skill = build(
        &SkillInput {
            instructions: renamed_in(&input.instructions, &renames),
            references,
            ..input.clone()
        },
        "",
        &[],
        0,
        0,
    )?;
    let body = ordered_body(&skill.instructions);
    skill_files(&skill, &KeptFrontMatter::default(), &body, Vec::new())
}

/// Files must be sorted by path. Distribution checks cover only bytes and
/// names. Replacement tokens cover mutable account preferences as well.
pub(super) fn fingerprint(files: &[BundleFile], state: Option<(i64, bool)>) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    if let Some((updated_at, connected)) = state {
        hash.update(updated_at.to_be_bytes());
        hash.update([u8::from(connected)]);
    }
    for file in files {
        hash.update((file.path.len() as u64).to_be_bytes());
        hash.update(file.path.as_bytes());
        hash.update((file.bytes.len() as u64).to_be_bytes());
        hash.update(&file.bytes);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Install without implicit renaming. The version token covers the whole
/// destination because a global ID survives edits to the skill and its files.
pub(super) fn install_global(
    dir: &Path,
    name: &str,
    files: &[BundleFile],
    connected: bool,
    replace_id: Option<&str>,
) -> Result<LocalSkill, String> {
    use super::install::{check_replacement, snapshot};
    let _guard = lock();
    if std::fs::symlink_metadata(dir).is_ok_and(|m| !m.is_dir())
        || std::fs::symlink_metadata(dir.join(SIDECAR_DIR)).is_ok_and(|m| !m.is_dir())
    {
        return Err("unmanaged".into());
    }
    prepare(dir);
    let mut existing = sidecars(dir).into_iter().filter(|item| item.dir == name);
    let now = now_millis();
    let (metadata, previous) = if let Some(mut item) = existing.next() {
        if existing.next().is_some() {
            return Err("unmanaged".into());
        }
        let current = snapshot(&dir.join(name), name)?;
        let digest = fingerprint(&current, Some((item.updated_at, item.connected)));
        check_replacement(Some(&format!("{}@{digest}", item.id)), replace_id)?;
        let before = item.clone();
        item.connected = connected;
        item.updated_at = now;
        (item, Some((before, current)))
    } else {
        if taken_names(dir, None, None)
            .iter()
            .any(|taken| taken == name)
        {
            return Err("unmanaged".into());
        }
        check_replacement(None, replace_id)?;
        (
            Sidecar {
                id: uuid::Uuid::new_v4().simple().to_string(),
                dir: name.to_string(),
                connected,
                created_at: now,
                updated_at: now,
            },
            None,
        )
    };
    let quarantine: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    commit_checked(
        dir,
        &metadata,
        previous.as_ref().map(|_| name),
        files,
        &quarantine,
        &[],
        previous
            .as_ref()
            .map(|(before, files)| (before, files.as_slice())),
    )
    .map_err(|e| e.to_string())?;
    load(dir, metadata).map(local).map_err(|e| e.to_string())
}

/// Create a skill from the form at `now` (unix ms). A title another skill
/// already shows becomes `Title 2`, `Title 3`...
pub fn create_local(dir: &Path, input: &SkillInput, now: i64) -> Result<LocalSkill, SkillError> {
    let _guard = lock();
    prepare(dir);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let titles: Vec<String> = list_unlocked(dir)
        .into_iter()
        .map(|local| local.skill.title)
        .collect();
    let (references, renames) = safe_references(&input.references);
    let input = SkillInput {
        title: unique_title(&to_nfc(&one_line(&input.title)), &titles),
        instructions: renamed_in(&input.instructions, &renames),
        references,
        ..input.clone()
    };
    let skill = build(&input, &id, &taken_names(dir, None, None), now, now)?;
    let sidecar = Sidecar {
        id: id.clone(),
        dir: skill.name.clone(),
        connected: true,
        created_at: now,
        updated_at: now,
    };
    let body = ordered_body(&skill.instructions);
    let files = skill_files(&skill, &KeptFrontMatter::default(), &body, Vec::new())?;
    commit(dir, &sidecar, None, &files, &[], &[])?;
    load_by_id(dir, &id).map(local)
}

/// Save the edited form over a skill at `now` (unix ms). The files the form
/// does not show, the entries that do not fit the layout, the front-matter
/// keys it does not edit and the quarantine attribute are kept as they are
/// on disk. The body gets [`BODY_ORDER_HEADING`] only when it had it.
pub fn update_local(
    dir: &Path,
    id: &str,
    input: &SkillInput,
    now: i64,
) -> Result<LocalSkill, SkillError> {
    let _guard = lock();
    prepare(dir);
    let current = load_by_id(dir, id)?;
    let own = current.sidecar.dir.clone();
    let (references, renames) = safe_references(&input.references);
    let input = SkillInput {
        instructions: renamed_in(&input.instructions, &renames),
        references,
        ..input.clone()
    };
    let skill = build_with_name(
        &input,
        id,
        &taken_names(dir, Some(&own), None),
        current.sidecar.created_at,
        now,
        name_kept(&own, &slugify(&input.title)).as_deref(),
    )?;
    let others = read_entries(&current.root, &current.others)?;
    let sidecar = Sidecar {
        dir: skill.name.clone(),
        updated_at: now,
        ..current.sidecar.clone()
    };
    let body = if current.ordered {
        ordered_body(&skill.instructions)
    } else {
        skill.instructions.clone()
    };
    let files = skill_files(&skill, &current.kept, &body, others)?;
    let quarantined = quarantined_paths(&current.root, &current.all);
    commit(
        dir,
        &sidecar,
        Some(&own),
        &files,
        &quarantined,
        &current.carry,
    )?;
    load_by_id(dir, id).map(local)
}

/// Delete a skill: its staging folders, its folder (unless another sidecar
/// points at it too), its sidecar, and a single-file record with its id.
pub fn delete(dir: &Path, id: &str) -> Result<(), SkillError> {
    let _guard = lock();
    prepare(dir);
    let sidecar_file = sidecar_path(dir, id)?;
    let record = legacy_path(dir, id);
    let has_sidecar = metadata(&sidecar_file)?.is_some();
    let has_record = metadata(&record)?.is_some_and(|meta| meta.is_file());
    if !has_sidecar && !has_record {
        return Err(SkillError::NotFound);
    }
    for path in staged(dir, id) {
        std::fs::remove_dir_all(&path).map_err(io)?;
    }
    match read_sidecar(dir, id) {
        Ok(sidecar) => {
            let root = dir.join(&sidecar.dir);
            let shared = sidecars(dir)
                .iter()
                .any(|other| other.id != id && other.dir == sidecar.dir);
            if !shared && metadata(&root)?.is_some_and(|meta| meta.is_dir()) {
                std::fs::remove_dir_all(&root).map_err(io)?;
            }
        }
        // Without a sidecar, or with a damaged one, no folder is known.
        Err(SkillError::NotFound) => {}
        Err(err) => return Err(err),
    }
    if has_sidecar {
        std::fs::remove_file(&sidecar_file).map_err(io)?;
    }
    if has_record {
        std::fs::remove_file(&record).map_err(io)?;
    }
    Ok(())
}

/// Turn the model's view of a skill on or off. Only the sidecar changes:
/// SKILL.md, the folder and the bundle hash stay as they are.
pub fn set_connected(dir: &Path, id: &str, connected: bool) -> Result<(), SkillError> {
    let _guard = lock();
    let mut sidecar = read_sidecar(dir, id)?;
    if sidecar.connected != connected {
        sidecar.connected = connected;
        write_sidecar(dir, &sidecar)?;
    }
    Ok(())
}

#[cfg(test)]
/// Test helper: [`list_local`] without the folder details.
pub fn list(dir: &Path) -> Result<Vec<Skill>, SkillError> {
    Ok(list_local(dir)?
        .into_iter()
        .map(|local| local.skill)
        .collect())
}

#[cfg(test)]
/// Test helper: one local skill without the folder details.
pub fn get(dir: &Path, id: &str) -> Result<Skill, SkillError> {
    get_local(dir, id).map(|local| local.skill)
}

/// The portable archive carries the exact on-disk manifest and resources.
/// Ignore unrelated top-level entries. Refuse incomplete resource trees
/// instead of silently omitting a symlink, duplicate, or over-limit file.
pub(super) fn portable_files(
    dir: &Path,
    id: &str,
) -> Result<(String, Vec<BundleFile>), SkillError> {
    let _guard = lock();
    if !is_folder(dir)
        || !is_folder(&dir.join(SIDECAR_DIR))
        || !std::fs::symlink_metadata(sidecar_path(dir, id)?).is_ok_and(|m| m.is_file())
    {
        return Err(SkillError::NotFound);
    }
    let metadata = read_sidecar(dir, id)?;
    let root = dir.join(&metadata.dir);
    let index = scan(&root)?;
    let root = root.canonicalize().map_err(io)?;
    if index
        .carry
        .iter()
        .any(|path| layout::ROOTS.iter().any(|name| path.starts_with(name)))
    {
        return Err(SkillError::Io);
    }
    let mut left = layout::MAX_SKILL_BYTES as u64;
    let mut files = Vec::new();
    for entry in &index.files {
        left = left
            .checked_sub(entry.bytes)
            .ok_or(SkillError::BundleTooLarge)?;
        let path = root.join(&entry.path);
        crate::tools::grants::reject_symlink_components(&path).map_err(io)?;
        let bytes = read_in(&root, &entry.path, cap_for(entry))?;
        crate::tools::grants::verify_stable(&root, &path).map_err(io)?;
        if bytes.len() as u64 != entry.bytes {
            return Err(SkillError::Io);
        }
        files.push(BundleFile {
            path: entry.path.clone(),
            bytes,
        });
    }
    Ok((metadata.dir, files))
}

/// A local skill as the team library carries it. A skill with files the
/// form does not edit (scripts, assets, other references) is
/// `NotShareable`.
pub fn bundle_local(dir: &Path, id: &str) -> Result<Skill, SkillError> {
    let local = get_local(dir, id)?;
    if !local.files.is_empty() {
        return Err(SkillError::NotShareable);
    }
    Ok(local.skill)
}

#[cfg(test)]
/// Test helper: [`create_local`] without the folder details.
pub fn create_at(dir: &Path, input: &SkillInput, now: i64) -> Result<Skill, SkillError> {
    create_local(dir, input, now).map(|local| local.skill)
}

#[cfg(test)]
/// Test helper: [`update_local`] without the folder details.
pub fn update_at(dir: &Path, id: &str, input: &SkillInput, now: i64) -> Result<Skill, SkillError> {
    update_local(dir, id, input, now).map(|local| local.skill)
}

/// Make room for a name suffix by omitting the optional blank line and
/// trailing newline. Keep the source spelling of all other fields.
pub(super) fn renamed_import(text: &str, name: &str, body: &str) -> Result<String, SkillError> {
    let (front, _) = super::split_skill_md(text)?;
    let mut result = String::from("---\n");
    let mut in_name = false;
    for line in front.lines() {
        if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
            in_name = line
                .split_once(':')
                .is_some_and(|(key, _)| key.trim() == "name");
            if in_name {
                result.push_str(&format!("name: {name}\n"));
            }
        }
        if !in_name {
            result.push_str(line);
            result.push('\n');
        }
    }
    result.push_str("---\n");
    result.push_str(body);
    Ok(result)
}

/// Store a new skill from the files of an imported folder or zip. SKILL.md
/// keeps its body and every front-matter key as written; only `name`
/// (made free), `description` and `metadata.title` are written by the
/// store. Every file is quarantined.
pub fn import_files(
    dir: &Path,
    mut files: Vec<BundleFile>,
    now: i64,
) -> Result<LocalSkill, SkillError> {
    layout::check_files(&files)?;
    let _guard = lock();
    prepare(dir);
    let skill_md = files
        .iter_mut()
        .find(|file| file.path == SKILL_MD)
        .ok_or_else(|| SkillError::PathInvalid {
            path: SKILL_MD.to_string(),
        })?;
    let text = std::str::from_utf8(&skill_md.bytes).map_err(io)?;
    let (original_name, description, body) = parse_skill_md_strict(text)?;
    if description.chars().count() > super::MAX_DESCRIPTION_CHARS {
        return Err(SkillError::DescriptionTooLong);
    }
    let extras = skill_md_extras(text);
    let name = unique_name(&original_name, &taken_names(dir, None, None));
    let original_title = extras.title.as_deref().unwrap_or(&name);
    // Escaped scalars can hide credentials from the source text check.
    super::refuse_secret(&description, SKILL_MD)?;
    super::refuse_secret(original_title, SKILL_MD)?;
    let title = to_nfc(original_title)
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect::<String>()
        .trim()
        .to_string();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let skill = Skill {
        id: id.clone(),
        name: name.clone(),
        title,
        description: to_nfc(&description),
        instructions: String::new(),
        references: Vec::new(),
        created_at: now,
        updated_at: now,
    };
    let front = stored_front_matter(&skill, &kept_front_matter(text))?;
    let compact_len = front.len() + body.len();
    // Omit optional newlines before falling back to the source spelling.
    // Required field changes still have to pass the size check in commit.
    if compact_len + 2 <= MAX_SKILL_MD_BYTES {
        skill_md.bytes = format!("{front}\n{body}\n").into_bytes();
    } else if compact_len <= MAX_SKILL_MD_BYTES
        || skill.title != original_title
        || skill.description != description
    {
        skill_md.bytes = format!("{front}{body}").into_bytes();
    } else if name != original_name {
        skill_md.bytes = renamed_import(text, &name, &body)?.into_bytes();
    }
    let sidecar = Sidecar {
        id: id.clone(),
        dir: name,
        connected: !extras.disable_model_invocation,
        created_at: now,
        updated_at: now,
    };
    let quarantined: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    commit(dir, &sidecar, None, &files, &quarantined, &[])?;
    load_by_id(dir, &id).map(local)
}

/// Add picked files (`(file name, bytes)`) to a skill: each goes to the
/// root folder its extension belongs to, under a name the layout accepts.
/// The user's own files are not quarantined.
pub fn add_files_local(
    dir: &Path,
    id: &str,
    picked: Vec<(String, Vec<u8>)>,
    now: i64,
) -> Result<LocalSkill, SkillError> {
    let _guard = lock();
    prepare(dir);
    let current = load_by_id(dir, id)?;
    let mut files = read_entries(&current.root, &current.all)?;
    for (file_name, bytes) in picked {
        let folder =
            layout::addable_folder(&file_name).ok_or_else(|| SkillError::ExtensionNotAllowed {
                path: file_name.clone(),
            })?;
        let mut taken: Vec<String> = files
            .iter()
            .filter_map(|file| file.path.strip_prefix(&format!("{folder}/")))
            .map(str::to_string)
            .collect();
        let segment = safe_segment(&to_nfc(&file_name), &mut taken);
        files.push(BundleFile {
            path: format!("{folder}/{segment}"),
            bytes,
        });
    }
    rewrite(dir, &current, &files, &current.all, now)
}

/// Remove one file (never SKILL.md) from a skill.
pub fn remove_file_local(
    dir: &Path,
    id: &str,
    path: &str,
    now: i64,
) -> Result<LocalSkill, SkillError> {
    let _guard = lock();
    prepare(dir);
    if path == SKILL_MD {
        return Err(SkillError::PathInvalid {
            path: path.to_string(),
        });
    }
    let current = load_by_id(dir, id)?;
    if !current.all.iter().any(|entry| entry.path == path) {
        return Err(SkillError::NotFound);
    }
    let kept: Vec<FileEntry> = current
        .all
        .iter()
        .filter(|entry| entry.path != path)
        .cloned()
        .collect();
    let files = read_entries(&current.root, &kept)?;
    rewrite(dir, &current, &files, &kept, now)
}

/// Write `files` as the new folder of the skill `current` at `now` (unix
/// ms), keeping its name, its entries outside the layout and the quarantine
/// attribute of the entries in `quarantine_from` that carry it.
fn rewrite(
    dir: &Path,
    current: &Loaded,
    files: &[BundleFile],
    quarantine_from: &[FileEntry],
    now: i64,
) -> Result<LocalSkill, SkillError> {
    let sidecar = Sidecar {
        updated_at: now,
        ..current.sidecar.clone()
    };
    let quarantined = quarantined_paths(&current.root, quarantine_from);
    commit(
        dir,
        &sidecar,
        Some(&current.sidecar.dir),
        files,
        &quarantined,
        &current.carry,
    )?;
    load_by_id(dir, &sidecar.id).map(local)
}

/// Every indexed file of a skill with its bytes, SKILL.md included. One over
/// the size the app loads is left out.
pub fn read_files(dir: &Path, id: &str) -> Result<Vec<BundleFile>, SkillError> {
    let _guard = lock();
    prepare(dir);
    let mut loaded = load_by_id(dir, id)?;
    loaded
        .all
        .retain(|entry| entry.bytes <= cap_for(entry) as u64);
    read_entries(&loaded.root, &loaded.all)
}

#[cfg(test)]
/// Every indexed file of a skill, SKILL.md included, with its size and
/// whether it is binary.
pub fn files(dir: &Path, id: &str) -> Result<Vec<FileEntry>, SkillError> {
    let _guard = lock();
    prepare(dir);
    load_by_id(dir, id).map(|loaded| loaded.all)
}

/// The bytes of one file of a skill, by its path inside the folder. The
/// path must be one the folder's index holds; the bytes are checked
/// against the layout rules before they are returned.
pub fn read_file(dir: &Path, id: &str, path: &str) -> Result<Vec<u8>, SkillError> {
    let _guard = lock();
    prepare(dir);
    layout::check_path(path)?;
    let loaded = load_by_id(dir, id)?;
    let entry = loaded
        .all
        .iter()
        .find(|entry| entry.path == path)
        .ok_or(SkillError::NotFound)?;
    let bytes = read_in(&loaded.root, &entry.path, cap_for(entry))?;
    layout::check_file(path, &bytes)?;
    Ok(bytes)
}

#[cfg(test)]
/// The folder of a skill.
pub fn skill_dir(dir: &Path, id: &str) -> Result<PathBuf, SkillError> {
    let _guard = lock();
    prepare(dir);
    load_by_id(dir, id).map(|loaded| loaded.root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn input(title: &str, references: Vec<ReferenceFile>) -> SkillInput {
        SkillInput {
            title: title.into(),
            description: "Writes the weekly report. Use when: weekly report.".into(),
            instructions: "Collect the numbers.\nWrite the summary.".into(),
            references,
        }
    }

    #[test]
    fn install_keeps_an_edit_made_during_staging() -> Result<(), Box<dyn std::error::Error>> {
        let temp = TempDir::new()?;
        let dir = temp.path();
        let local =
            create_local(dir, &input("Report", Vec::new()), 5).map_err(|e| e.to_string())?;
        let meta = read_sidecar(dir, &local.skill.id).map_err(|e| e.to_string())?;
        let folder = dir.join(&meta.dir);
        let before = super::super::install::snapshot(&folder, &meta.dir)?;
        let edit = folder.join("notes.txt");
        std::fs::write(&edit, "unrelated")?;
        assert!(
            commit_checked(
                dir,
                &meta,
                Some(&meta.dir),
                &before,
                &[],
                &[],
                Some((&meta, &before))
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(edit)?, "unrelated");
        assert_eq!(entries(dir).len(), 2);
        Ok(())
    }

    fn reference(name: &str, content: &str) -> ReferenceFile {
        ReferenceFile {
            name: name.into(),
            content: content.into(),
        }
    }

    fn file(path: &str, bytes: &[u8]) -> BundleFile {
        BundleFile {
            path: path.into(),
            bytes: bytes.to_vec(),
        }
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// A record in the single-file format, written the way that store did.
    fn legacy(
        dir: &Path,
        id: &str,
        name: &str,
        title: &str,
        references: Vec<ReferenceFile>,
    ) -> Skill {
        let record = Skill {
            id: id.into(),
            name: name.into(),
            title: title.into(),
            description: "Old one. Use when: old.".into(),
            instructions: "Do the old thing.".into(),
            references,
            created_at: 5,
            updated_at: 6,
        };
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join(format!("{id}.json")),
            serde_json::to_vec_pretty(&record).unwrap(),
        )
        .unwrap();
        record
    }

    const ID_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const ID_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const ID_C: &str = "cccccccccccccccccccccccccccccccc";

    #[test]
    fn migration_moves_records_into_folders_once() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let record = legacy(
            &dir,
            ID_A,
            "informe",
            "Informe",
            vec![
                reference("plantilla.md", "# Plantilla"),
                reference("my notes.txt", "n"),
            ],
        );
        let listed = list_local(&dir).unwrap();
        assert_eq!(listed.len(), 1);
        let skill = &listed[0].skill;
        assert_eq!(
            (skill.id.as_str(), skill.name.as_str(), skill.title.as_str()),
            (ID_A, "informe", "Informe")
        );
        assert_eq!((skill.created_at, skill.updated_at), (5, 6));
        assert_eq!(skill.instructions, record.instructions);
        assert_eq!(skill.description, record.description);
        let names: Vec<&str> = skill.references.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["my-notes.txt", "plantilla.md"]);
        assert!(listed[0].connected);
        assert!(listed[0].files.is_empty());
        assert_eq!(entries(&dir), [".nan", "informe"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("informe/references/plantilla.md")).unwrap(),
            "# Plantilla"
        );
        let sidecar: Sidecar =
            serde_json::from_slice(&std::fs::read(dir.join(format!(".nan/{ID_A}.json"))).unwrap())
                .unwrap();
        assert_eq!(sidecar.dir, "informe");
        assert!(sidecar.connected);

        let before = std::fs::read(dir.join("informe/SKILL.md")).unwrap();
        assert_eq!(list_local(&dir).unwrap(), listed);
        assert_eq!(std::fs::read(dir.join("informe/SKILL.md")).unwrap(), before);
        assert_eq!(entries(&dir), [".nan", "informe"]);
    }

    #[test]
    fn migration_takes_a_free_name_and_serves_failing_records() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        std::fs::create_dir_all(dir.join("informe")).unwrap();
        std::fs::write(dir.join("informe/notes.txt"), "not an app skill").unwrap();
        legacy(&dir, ID_A, "informe", "Informe", vec![]);
        legacy(
            &dir,
            ID_B,
            "secreto",
            "Secreto",
            vec![reference("key.md", &format!("sk-{}", "a".repeat(40)))],
        );
        std::fs::write(dir.join(format!("{ID_C}.json")), "{ not json").unwrap();

        let listed = list_local(&dir).unwrap();
        let names: Vec<&str> = listed.iter().map(|l| l.skill.name.as_str()).collect();
        assert_eq!(names, ["informe-2", "secreto"]);
        assert_eq!(listed[0].migration_failed, None);
        assert!(listed[1].migration_failed.is_some());
        assert_eq!(listed[1].skill.references.len(), 1);
        assert_eq!(get_local(&dir, ID_B).unwrap(), listed[1]);
        assert_eq!(
            update_local(&dir, ID_B, &input("Secreto", vec![]), 9),
            Err(SkillError::NotFound)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("informe/notes.txt")).unwrap(),
            "not an app skill"
        );
        assert!(dir.join(format!("{ID_B}.json")).exists());
        assert!(dir.join(format!("{ID_C}.json")).exists());
        assert!(!dir.join(format!("{ID_A}.json")).exists());
        assert!(!dir.join("secreto").exists());
        assert_eq!(list_local(&dir).unwrap(), listed);

        let taken = taken_names(&dir, None, None);
        assert!(taken.contains(&"secreto".to_string()));
        assert!(!taken_names(&dir, None, Some(ID_B)).contains(&"secreto".to_string()));
        let created = create_local(&dir, &input("Secreto", vec![]), 8).unwrap();
        assert_eq!(created.skill.name, "secreto-2");
        delete(&dir, &created.skill.id).unwrap();

        let broken = unreadable(&dir);
        assert_eq!(broken.len(), 2);
        assert_eq!(broken[0].id.as_deref(), Some(ID_C));
        assert_eq!(
            broken[0].reason,
            SkillError::PathInvalid {
                path: format!("{ID_C}.json")
            }
        );
        let unowned = UnreadableSkill {
            id: None,
            name: Some("informe".into()),
            reason: SkillError::NotFound,
        };
        assert_eq!(broken[1], unowned);
        delete(&dir, ID_C).unwrap();
        delete(&dir, ID_B).unwrap();
        assert_eq!(unreadable(&dir), [unowned]);
        assert_eq!(list_local(&dir).unwrap().len(), 1);
    }

    #[test]
    fn windows_reserved_names_get_a_suffix() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        legacy(&dir, ID_A, "aux", "Aux", vec![]);
        let created = create_local(&dir, &input("CON", vec![]), 1).unwrap();
        assert_eq!(created.skill.name, "con-2");
        assert_eq!(get_local(&dir, ID_A).unwrap().skill.name, "aux-2");
        assert_eq!(entries(&dir), [".nan", "aux-2", "con-2"]);
    }

    #[test]
    fn migration_rewrites_renamed_references_in_the_instructions() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let mut record = legacy(&dir, ID_A, "guia", "Guía", vec![reference("guía.md", "G")]);
        record.instructions = "Lee references/guía.md; guía.md manda.".into();
        std::fs::write(
            dir.join(format!("{ID_A}.json")),
            serde_json::to_vec_pretty(&record).unwrap(),
        )
        .unwrap();
        let migrated = get_local(&dir, ID_A).unwrap();
        assert_eq!(migrated.skill.references[0].name, "guia.md");
        assert_eq!(
            migrated.skill.instructions,
            "Lee references/guia.md; guia.md manda."
        );
    }

    #[test]
    fn migration_recovers_from_each_crash_window() {
        let tmp = TempDir::new().unwrap();
        // A sidecar without its folder beside an old build folder of the
        // same id (an interrupted create) is removed, and the record is
        // moved into a fresh folder.
        let dir = tmp.path().join("one");
        legacy(&dir, ID_A, "informe", "Informe", vec![]);
        std::fs::create_dir_all(dir.join(SIDECAR_DIR)).unwrap();
        let sidecar = Sidecar {
            id: ID_A.into(),
            dir: "informe".into(),
            connected: true,
            created_at: 5,
            updated_at: 6,
        };
        write_sidecar(&dir, &sidecar).unwrap();
        std::fs::create_dir(dir.join(format!(".tmp-{ID_A}-0-x"))).unwrap();
        assert_eq!(get_local(&dir, ID_A).unwrap().skill.name, "informe");
        assert_eq!(entries(&dir), [".nan", "informe"]);

        // With the folder and sidecar in place, only the record is removed.
        let dir = tmp.path().join("two");
        legacy(&dir, ID_A, "informe", "Informe", vec![]);
        list_local(&dir).unwrap();
        let record = legacy(&dir, ID_A, "informe", "Informe", vec![]);
        assert_eq!(list_local(&dir).unwrap()[0].skill.name, record.name);
        assert_eq!(entries(&dir), [".nan", "informe"]);

        // A folder without a sidecar that holds exactly the record is adopted.
        let dir = tmp.path().join("three");
        legacy(
            &dir,
            ID_A,
            "informe",
            "Informe",
            vec![reference("a.md", "A")],
        );
        list_local(&dir).unwrap();
        std::fs::remove_file(sidecar_path(&dir, ID_A).unwrap()).unwrap();
        legacy(
            &dir,
            ID_A,
            "informe",
            "Informe",
            vec![reference("a.md", "A")],
        );
        let fresh = tmp.path().join("three-again");
        std::fs::rename(&dir, &fresh).unwrap();
        assert_eq!(list_local(&fresh).unwrap()[0].skill.name, "informe");
        assert_eq!(entries(&fresh), [".nan", "informe"]);

        // A sidecar without its folder and without a build folder stays,
        // whatever its age, and is listed as unreadable with its id.
        let dir = tmp.path().join("four");
        write_sidecar(&dir, &sidecar).unwrap();
        list_local(&dir).unwrap();
        recover(&dir, -1);
        assert!(sidecar_path(&dir, ID_A).unwrap().exists());
        let listed = unreadable(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id.as_deref(), Some(ID_A));
        assert_eq!(listed[0].reason, SkillError::NotFound);
        delete(&dir, ID_A).unwrap();
        assert!(unreadable(&dir).is_empty());

        // Beside a young build folder (a create in progress) it stays and is
        // not listed; once the build folder is old, both go.
        write_sidecar(&dir, &sidecar).unwrap();
        let building = dir.join(format!(".tmp-{ID_A}-{}-x", now_millis()));
        std::fs::create_dir(&building).unwrap();
        recover(&dir, i64::MAX);
        assert!(sidecar_path(&dir, ID_A).unwrap().exists());
        assert!(unreadable(&dir).is_empty());
        recover(&dir, -1);
        assert!(!sidecar_path(&dir, ID_A).unwrap().exists());
        assert!(!building.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_failed_on_io_is_moved_on_a_later_call() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        legacy(&dir, ID_A, "informe", "Informe", vec![]);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let writable = std::fs::create_dir(dir.join("probe")).is_ok();
        if !writable {
            let listed = list_local(&dir).unwrap();
            assert_eq!(listed[0].migration_failed, Some(SkillError::Io));
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir(dir.join("probe"));
        if !writable {
            // Within a minute of the failure the move is not tried again.
            let listed = list_local(&dir).unwrap();
            assert_eq!(listed[0].migration_failed, Some(SkillError::Io));
            migrate(&dir, -1);
        }
        let listed = list_local(&dir).unwrap();
        assert_eq!(listed[0].migration_failed, None);
        assert_eq!(entries(&dir), [".nan", "informe"]);
    }

    #[test]
    fn migrated_text_skills_share_the_same_bundle() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let record = legacy(
            &dir,
            ID_A,
            "informe",
            "Informe",
            vec![reference("b.md", "B"), reference("a.yaml", "a: 1")],
        );
        let migrated = get_local(&dir, ID_A).unwrap();
        assert!(migrated.files.is_empty());
        assert_eq!(
            super::super::wire_bundle_as(&migrated.skill, None).unwrap(),
            super::super::wire_bundle_as(&record, None).unwrap()
        );
    }

    #[test]
    fn writes_are_atomic_and_0644() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("t", vec![reference("a.md", "A")]), 1).unwrap();
        assert_eq!(entries(&dir), [".nan", "t"]);
        let updated = update_local(&dir, &created.skill.id, &input("t2", vec![]), 2).unwrap();
        assert_eq!(updated.skill.name, "t2");
        assert_eq!(updated.skill.created_at, 1);
        assert_eq!(entries(&dir), [".nan", "t2"]);
        assert_eq!(entries(&dir.join("t2")), ["SKILL.md"]);
        assert_eq!(
            entries(&dir.join(SIDECAR_DIR)),
            [format!("{}.json", created.skill.id)]
        );
        let text = std::fs::read_to_string(dir.join("t2/SKILL.md")).unwrap();
        assert_eq!(
            text,
            "---\nname: t2\ndescription: \"Writes the weekly report. Use when: weekly report.\"\n\
             metadata:\n  title: \"t2\"\n---\n\n## Working order\n\nCollect the numbers.\n\
             Write the summary.\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir.join("t2/SKILL.md")), 0o644);
            assert_eq!(
                mode(&dir.join(format!(".nan/{}.json", created.skill.id))),
                0o600
            );
        }
    }

    #[test]
    fn edits_keep_the_files_the_form_does_not_show() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created =
            create_local(&dir, &input("Report", vec![reference("a.md", "A")]), 1).unwrap();
        let id = created.skill.id.clone();
        let added = add_files_local(
            &dir,
            &id,
            vec![
                ("build.py".into(), b"print(1)\n".to_vec()),
                ("Logo File.PNG".into(), super::super::layout::tests::png()),
                ("data.csv".into(), b"a,b\n".to_vec()),
            ],
            2,
        )
        .unwrap();
        let paths: Vec<&str> = added.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "assets/logo-file.png",
                "references/data.csv",
                "scripts/build.py"
            ]
        );
        assert!(added.files[0].binary);
        assert_eq!(added.files[2].bytes, 9);

        let renamed =
            update_local(&dir, &id, &input("Weekly", vec![reference("b.md", "B")]), 3).unwrap();
        assert_eq!(renamed.skill.name, "weekly");
        assert_eq!(renamed.files, added.files);
        let refs: Vec<&str> = renamed
            .skill
            .references
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(refs, ["b.md"]);
        assert_eq!(entries(&dir), [".nan", "weekly"]);
        assert_eq!(
            std::fs::read(dir.join("weekly/scripts/build.py")).unwrap(),
            b"print(1)\n"
        );

        let removed = remove_file_local(&dir, &id, "scripts/build.py", 4).unwrap();
        assert_eq!(removed.files.len(), 2);
        assert!(!dir.join("weekly/scripts").exists());
        assert_eq!(
            remove_file_local(&dir, &id, SKILL_MD, 5),
            Err(SkillError::PathInvalid {
                path: SKILL_MD.into()
            })
        );
        assert_eq!(
            remove_file_local(&dir, &id, "scripts/none.py", 5),
            Err(SkillError::NotFound)
        );
        assert!(matches!(
            add_files_local(&dir, &id, vec![("run.exe".into(), b"MZ".to_vec())], 5),
            Err(SkillError::ExtensionNotAllowed { .. })
        ));
        assert!(matches!(
            add_files_local(&dir, &id, vec![("logo.png".into(), b"MZ\0\0".to_vec())], 5),
            Err(SkillError::ContentMismatch { .. })
        ));
        assert_eq!(get_local(&dir, &id).unwrap(), removed);
    }

    #[test]
    fn only_a_skill_without_other_files_bundles() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let text = create_local(&dir, &input("Text", vec![reference("a.md", "A")]), 1).unwrap();
        let skill = bundle_local(&dir, &text.skill.id).unwrap();
        assert_eq!(skill, text.skill);

        let script = create_local(&dir, &input("Script", vec![]), 2).unwrap();
        add_files_local(
            &dir,
            &script.skill.id,
            vec![("build.py".into(), b"print(1)\n".to_vec())],
            3,
        )
        .unwrap();
        assert_eq!(
            bundle_local(&dir, &script.skill.id),
            Err(SkillError::NotShareable)
        );
    }

    #[test]
    fn imports_skill_md_at_the_byte_limit_with_either_description_style() -> Result<(), SkillError>
    {
        let tmp = TempDir::new().map_err(io)?;
        let dir = tmp.path().join("skills");
        for (prefix, source_name, description, name, expected) in [
            ("", "notes", "Write notes.", "notes", "Write notes."),
            ("", "notes", "\"Write notes.\"", "notes-2", "Write notes."),
            (" #\n", "notes", "Write notes.", "notes-3", "Write notes."),
            ("", "cafe", "Cafe\u{301}", "cafe", "Café"),
            ("", "cafe", "\"Cafe\u{301}\"", "cafe-2", "Café"),
            ("", "paths", r"Read a\b.", "paths", r"Read a\b."),
            ("", "paths", r"Read a\b.", "paths-2", r"Read a\b."),
        ] {
            let front = format!(
                "---\n{prefix}name: {source_name}\ndescription: {description}\nmetadata:\n  title: \"Notes\"\n---\n\n"
            );
            let body = "x".repeat(MAX_SKILL_MD_BYTES - front.len() - 1);
            let text = format!("{front}{body}\n");
            let imported = import_files(&dir, vec![file(SKILL_MD, text.as_bytes())], 1)?;
            assert_eq!(imported.skill.name, name);
            assert_eq!(imported.skill.title, "Notes");
            assert_eq!(imported.skill.description, expected);
            assert_eq!(imported.skill.instructions, body);
            let stored = std::fs::read_to_string(dir.join(name).join(SKILL_MD)).map_err(io)?;
            assert!(stored.len() <= MAX_SKILL_MD_BYTES);
            assert_eq!(
                parse_skill_md_strict(&stored)?,
                (name.into(), expected.into(), body)
            );
            assert!(matches!(
                import_files(&dir, vec![file(SKILL_MD, format!("{text}x").as_bytes())], 2),
                Err(SkillError::FileTooLarge { .. })
            ));
        }
        Ok(())
    }

    #[test]
    fn refuses_escaped_secrets_in_import_fields_at_the_byte_limit() -> Result<(), SkillError> {
        let tmp = TempDir::new().map_err(io)?;
        let dir = tmp.path().join("skills");
        let escaped = format!(r#""\u0073k-{}""#, "x".repeat(12));
        // Quoting the other field expands the file even without optional newlines.
        let path = r"one\two\three\four\five\six\seven\eight";
        for (description, title) in [(escaped.as_str(), path), (path, escaped.as_str())] {
            let front = format!(
                "---\nname: notes\ndescription: {description}\nmetadata:\n  title: {title}\n---\n\n"
            );
            let text = format!(
                "{front}{}\n",
                "x".repeat(MAX_SKILL_MD_BYTES - front.len() - 1)
            );
            let files = vec![file(SKILL_MD, text.as_bytes())];
            layout::check_files(&files)?;
            assert!(matches!(
                import_files(&dir, files, 1),
                Err(SkillError::SecretDetected { path }) if path == SKILL_MD
            ));
            assert!(!dir.join("notes").exists());
            assert!(list_local(&dir)?.is_empty());
        }
        Ok(())
    }

    #[test]
    fn imports_rewrite_skill_md_and_honor_disable_model_invocation() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        create_local(&dir, &input("pdf", vec![]), 1).unwrap();
        let skill_md = "---\nname: pdf\ndescription: Fills PDF forms. Use when: a PDF form.\n\
                        disable-model-invocation: true\nallowed-tools: Bash\nmetadata:\n  \
                        title: 'PDF forms'\n---\n\n# PDF\n\nRun scripts/fill.py.\n";
        let spaced = "---\nname: notes\ndescription: Takes notes. Use when: notes.\n\n\
                      license: |\n  MIT\n\n  See LICENSE.\n\nmetadata:\n  title: Notes\n\n  \
                      author: Ana\n---\n\nWrite it down.\n";
        let imported = import_files(
            &dir,
            vec![
                file(SKILL_MD, skill_md.as_bytes()),
                file("scripts/fill.py", b"print('fill')\n"),
                file("references/forms.md", b"# Forms"),
            ],
            7,
        )
        .unwrap();
        assert_eq!(imported.skill.name, "pdf-2");
        assert_eq!(imported.skill.title, "PDF forms");
        assert_eq!(imported.skill.instructions, "# PDF\n\nRun scripts/fill.py.");
        assert!(!imported.connected);
        assert_eq!(imported.skill.references.len(), 1);
        let stored = std::fs::read_to_string(dir.join("pdf-2/SKILL.md")).unwrap();
        assert!(stored.starts_with("---\nname: pdf-2\n"));
        assert!(stored.contains(
            "disable-model-invocation: true\nallowed-tools: Bash\nmetadata:\n  title: \"PDF forms\"\n---\n\n# PDF\n"
        ));
        #[cfg(target_os = "macos")]
        {
            assert!(is_quarantined(&dir.join("pdf-2/scripts/fill.py")));
            assert!(is_quarantined(&dir.join("pdf-2/SKILL.md")));
            let edited =
                update_local(&dir, &imported.skill.id, &input("pdf 2", vec![]), 8).unwrap();
            assert!(!edited.connected);
            assert!(is_quarantined(&dir.join("pdf-2/scripts/fill.py")));
        }
        #[cfg(target_os = "macos")]
        assert!(!is_quarantined(&dir.join("pdf/SKILL.md")));

        let notes = import_files(&dir, vec![file(SKILL_MD, spaced.as_bytes())], 9).unwrap();
        let stored = std::fs::read_to_string(dir.join("notes/SKILL.md")).unwrap();
        assert!(stored.contains(
            "\nlicense: |\n  MIT\n\n  See LICENSE.\n\nmetadata:\n  title: \"Notes\"\n  author: Ana\n---\n\nWrite it down.\n"
        ));
        let edited = update_local(
            &dir,
            &notes.skill.id,
            &SkillInput {
                instructions: "Write it all down.".into(),
                ..input("Notes", vec![])
            },
            10,
        )
        .unwrap();
        assert_eq!(edited.skill.instructions, "Write it all down.");
        let stored = std::fs::read_to_string(dir.join("notes/SKILL.md")).unwrap();
        assert!(stored.ends_with("---\n\nWrite it all down.\n"));
        assert!(stored.contains("license: |\n  MIT\n\n  See LICENSE.\n"));
    }

    #[test]
    fn form_saves_rename_references_in_the_instructions() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let form = SkillInput {
            instructions: "Read references/my notes.md first.".into(),
            ..input("Notes", vec![reference("my notes.md", "N")])
        };
        let created = create_local(&dir, &form, 1).unwrap();
        assert_eq!(
            created.skill.instructions,
            "Read references/my-notes.md first."
        );
        let form = SkillInput {
            instructions: "Then read guía.md.".into(),
            ..input("Notes", vec![reference("guía.md", "G")])
        };
        let updated = update_local(&dir, &created.skill.id, &form, 2).unwrap();
        assert_eq!(updated.skill.instructions, "Then read guia.md.");
    }

    #[test]
    fn imports_check_the_layout_before_writing() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let skill_md = "---\nname: x\ndescription: d\n---\n\nbody\n";
        for files in [
            vec![
                file(SKILL_MD, skill_md.as_bytes()),
                file("assets/logo.svg", b"<svg/>"),
            ],
            vec![
                file(SKILL_MD, skill_md.as_bytes()),
                file("../escape.md", b"x"),
            ],
            vec![file("references/a.md", b"no skill md")],
        ] {
            assert!(import_files(&dir, files, 1).is_err());
        }
        assert!(!dir.exists() || entries(&dir).is_empty());
    }

    #[test]
    fn reads_files_by_relative_path() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Read", vec![reference("a.md", "A")]), 1).unwrap();
        let id = created.skill.id;
        let index = files(&dir, &id).unwrap();
        let paths: Vec<&str> = index.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, [SKILL_MD, "references/a.md"]);
        assert_eq!(read_file(&dir, &id, "references/a.md").unwrap(), b"A");
        assert_eq!(
            read_file(&dir, &id, "references/b.md"),
            Err(SkillError::NotFound)
        );
        assert!(read_file(&dir, &id, "../x.md").is_err());
        assert_eq!(skill_dir(&dir, &id).unwrap(), dir.join("read"));
    }

    #[test]
    fn an_interrupted_update_is_recovered_at_once() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Keep", vec![]), 1).unwrap();
        let id = created.skill.id.clone();
        let now = now_millis();
        std::fs::rename(dir.join("keep"), dir.join(format!(".old-{id}-{now}-x"))).unwrap();
        std::fs::create_dir(dir.join(format!(".tmp-{id}-0-y"))).unwrap();
        let young = format!(".tmp-{id}-{now}-z");
        std::fs::create_dir(dir.join(&young)).unwrap();
        assert_eq!(get_local(&dir, &id).unwrap(), created);
        assert_eq!(entries(&dir), [".nan".to_string(), young, "keep".into()]);
        recover(&dir, -1);
        assert_eq!(entries(&dir), [".nan", "keep"]);

        // The skill's folder is in place: a young set-aside folder stays,
        // an old one goes, after the entries a save keeps move out of it.
        let set_aside = format!(".old-{id}-{now}-w");
        std::fs::create_dir_all(dir.join(&set_aside).join(".git")).unwrap();
        std::fs::write(dir.join(&set_aside).join(".git/HEAD"), "ref").unwrap();
        std::fs::write(dir.join(&set_aside).join(SKILL_MD), "old").unwrap();
        recover(&dir, i64::MAX);
        assert!(dir.join(&set_aside).exists());
        recover(&dir, -1);
        assert_eq!(entries(&dir), [".nan", "keep"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("keep/.git/HEAD")).unwrap(),
            "ref"
        );
        assert_ne!(
            std::fs::read_to_string(dir.join("keep/SKILL.md")).unwrap(),
            "old"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_previous_folder_that_keeps_an_entry_loses_only_the_store_files() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = TempDir::new().unwrap();
        let old = tmp.path().join("old");
        let new = tmp.path().join("new");
        std::fs::create_dir_all(old.join("references")).unwrap();
        std::fs::write(old.join(SKILL_MD), "x").unwrap();
        std::fs::write(old.join("references/a.md"), "a").unwrap();
        std::fs::write(old.join("README.md"), "r").unwrap();
        std::fs::create_dir(&new).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o555)).unwrap();
        let locked = std::fs::create_dir(new.join("probe")).is_err();
        let _ = std::fs::remove_dir(new.join("probe"));
        retire(&old, &new, &[PathBuf::from("README.md")], true);
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        if locked {
            assert_eq!(entries(&old), ["README.md"]);
        } else {
            assert!(!old.exists());
            assert!(new.join("README.md").exists());
        }
    }

    #[test]
    fn a_sidecar_stays_while_its_set_aside_folder_does() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Keep", vec![]), 1).unwrap();
        let id = created.skill.id.clone();
        // A failed rename back leaves the sidecar, no folder and the
        // set-aside folder.
        let set_aside = dir.join(format!(".old-{id}-{}-x", now_millis()));
        std::fs::rename(dir.join("keep"), &set_aside).unwrap();
        recover(&dir, i64::MAX);
        assert!(sidecar_path(&dir, &id).unwrap().exists());
        assert_eq!(entries(&dir), [".nan", "keep"]);

        // The sidecar's folder name is taken by a file, so the set-aside
        // folder cannot go back: the sidecar stays and the skill is not
        // listed as unreadable.
        std::fs::rename(dir.join("keep"), &set_aside).unwrap();
        std::fs::write(dir.join("keep"), "a file").unwrap();
        recover(&dir, -1);
        assert!(sidecar_path(&dir, &id).unwrap().exists());
        assert!(set_aside.exists());
        std::fs::remove_file(dir.join("keep")).unwrap();
        assert!(
            unreadable(&dir).is_empty(),
            "the set-aside folder went back"
        );
        assert_eq!(get_local(&dir, &id).unwrap(), created);
    }

    #[test]
    fn delete_removes_the_staging_folders_of_the_skill() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let gone = create_local(&dir, &input("Gone", vec![]), 1).unwrap();
        let kept = create_local(&dir, &input("Kept", vec![]), 1).unwrap();
        let now = now_millis();
        let id = &gone.skill.id;
        std::fs::create_dir(dir.join(format!(".old-{id}-{now}-x"))).unwrap();
        std::fs::create_dir(dir.join(format!(".tmp-{id}-{now}-y"))).unwrap();
        let other = format!(".tmp-{}-{now}-z", kept.skill.id);
        std::fs::create_dir(dir.join(&other)).unwrap();
        delete(&dir, id).unwrap();
        assert_eq!(entries(&dir), [".nan".to_string(), other, "kept".into()]);

        // The skill's folder is missing and only set aside: it comes back,
        // then the delete removes it.
        let back = create_local(&dir, &input("Back", vec![]), 1).unwrap();
        std::fs::rename(
            dir.join("back"),
            dir.join(format!(".old-{}-{now}-x", back.skill.id)),
        )
        .unwrap();
        delete(&dir, &back.skill.id).unwrap();
        assert!(!dir.join("back").exists());
        assert_eq!(list_local(&dir).unwrap().len(), 1);
        assert!(unreadable(&dir).is_empty());
    }

    #[test]
    fn a_set_aside_folder_without_a_sidecar_comes_back_as_a_skill() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Weekly", vec![]), 1).unwrap();
        let copy = dir.join(format!(".old-{ID_A}-0-x"));
        std::fs::create_dir(&copy).unwrap();
        std::fs::copy(dir.join("weekly/SKILL.md"), copy.join(SKILL_MD)).unwrap();
        let listed = list_local(&dir).unwrap();
        let mut names: Vec<&str> = listed.iter().map(|l| l.skill.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["weekly", "weekly-2"]);
        let back = get_local(&dir, ID_A).unwrap();
        assert_eq!(back.skill.instructions, created.skill.instructions);
        assert_eq!(entries(&dir), [".nan", "weekly", "weekly-2"]);
    }

    #[test]
    fn saves_keep_the_entries_outside_the_layout() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Repo", vec![]), 1).unwrap();
        let id = created.skill.id.clone();
        std::fs::write(dir.join("repo/README.md"), "# Repo").unwrap();
        std::fs::create_dir_all(dir.join("repo/.git/objects")).unwrap();
        std::fs::write(dir.join("repo/.git/HEAD"), "ref: main").unwrap();
        std::fs::create_dir_all(dir.join("repo/scripts")).unwrap();
        std::fs::write(dir.join("repo/scripts/tool.rb"), "puts 1").unwrap();
        let listed = get_local(&dir, &id).unwrap();
        assert_eq!(listed.ignored, [".git/", "README.md", "scripts/tool.rb"]);

        update_local(&dir, &id, &input("Repo", vec![]), 2).unwrap();
        let renamed = update_local(&dir, &id, &input("Project", vec![]), 3).unwrap();
        assert_eq!(renamed.ignored, listed.ignored);
        assert_eq!(entries(&dir), [".nan", "project"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("project/README.md")).unwrap(),
            "# Repo"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("project/.git/HEAD")).unwrap(),
            "ref: main"
        );
        assert!(dir.join("project/.git/objects").is_dir());
        assert_eq!(
            std::fs::read_to_string(dir.join("project/scripts/tool.rb")).unwrap(),
            "puts 1"
        );
        let added = add_files_local(
            &dir,
            &id,
            vec![("run.py".into(), b"print(1)\n".to_vec())],
            4,
        )
        .unwrap();
        assert_eq!(added.ignored, listed.ignored);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_and_stray_entries_are_ignored_not_followed() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Link", vec![]), 1).unwrap();
        let id = created.skill.id.clone();
        std::fs::create_dir_all(dir.join("link/references")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", dir.join("link/references/hosts.md")).unwrap();
        std::fs::create_dir_all(dir.join("link/scripts/__pycache__")).unwrap();
        std::fs::write(dir.join("link/scripts/__pycache__/x.pyc"), b"\0\0").unwrap();
        std::fs::write(dir.join("link/scripts/run.py"), b"print(1)\n").unwrap();
        std::fs::write(dir.join("link/notes.exe"), b"MZ").unwrap();
        std::fs::create_dir_all(dir.join("link/assets/empty")).unwrap();

        let listed = list_local(&dir).unwrap();
        assert_eq!(listed.len(), 1);
        let paths: Vec<&str> = listed[0].files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["scripts/run.py"]);
        assert_eq!(listed[0].ignored, ["notes.exe", "references/hosts.md"]);
        assert_eq!(
            read_file(&dir, &id, "scripts/run.py").unwrap(),
            b"print(1)\n"
        );
        assert_eq!(
            read_file(&dir, &id, "references/hosts.md"),
            Err(SkillError::NotFound)
        );

        let saved = update_local(&dir, &id, &input("Link", vec![]), 2).unwrap();
        assert_eq!(saved.ignored, listed[0].ignored);
        assert_eq!(
            entries(&dir.join("link")),
            ["SKILL.md", "notes.exe", "references", "scripts"]
        );
        assert_eq!(entries(&dir.join("link/scripts")), ["run.py"]);
        assert!(
            std::fs::symlink_metadata(dir.join("link/references/hosts.md"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn a_broken_skill_md_is_listed_as_unreadable_and_deletable() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Broken", vec![]), 1).unwrap();
        let id = created.skill.id;
        std::fs::write(dir.join("broken/SKILL.md"), "no front matter").unwrap();
        assert!(list_local(&dir).unwrap().is_empty());
        let broken = unreadable(&dir);
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].id.as_deref(), Some(id.as_str()));
        assert_eq!(broken[0].name.as_deref(), Some("broken"));
        delete(&dir, &id).unwrap();
        assert!(unreadable(&dir).is_empty());
        assert_eq!(entries(&dir), [".nan"]);
        assert!(entries(&dir.join(SIDECAR_DIR)).is_empty());

        std::fs::write(dir.join(format!("{SIDECAR_DIR}/{ID_A}.json")), "{").unwrap();
        assert_eq!(unreadable(&dir)[0].name, None);
        delete(&dir, ID_A).unwrap();
        assert!(unreadable(&dir).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn files_the_user_adds_are_not_quarantined() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Mine", vec![]), 1).unwrap();
        add_files_local(
            &dir,
            &created.skill.id,
            vec![("run.py".into(), b"print(1)\n".to_vec())],
            2,
        )
        .unwrap();
        assert!(!is_quarantined(&dir.join("mine/scripts/run.py")));
        assert!(!is_quarantined(&dir.join("mine/SKILL.md")));
    }

    #[test]
    fn safe_segments_are_valid_and_unique_ignoring_case() {
        let mut taken = vec!["notes.md".to_string()];
        assert_eq!(safe_segment("Notes.MD", &mut taken), "Notes-2.md");
        assert_eq!(safe_segment("my file (1).TXT", &mut taken), "my-file-1.txt");
        assert_eq!(
            safe_segment("my file (1).txt", &mut taken),
            "my-file-1-2.txt"
        );
        assert_eq!(safe_segment("con.md", &mut taken), "con-file.md");
        assert!(
            taken
                .iter()
                .all(|name| super::super::layout::is_valid_segment(name))
        );
    }

    #[test]
    fn toggling_connected_changes_only_the_sidecar() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let created = create_local(&dir, &input("Informe", vec![]), 1).unwrap();
        let id = created.skill.id.clone();
        let md = std::fs::read(dir.join("informe/SKILL.md")).unwrap();
        let bundle = super::super::bundle_files(&get(&dir, &id).unwrap());
        set_connected(&dir, &id, false).unwrap();
        assert!(!get_local(&dir, &id).unwrap().connected);
        assert_eq!(std::fs::read(dir.join("informe/SKILL.md")).unwrap(), md);
        assert_eq!(super::super::bundle_files(&get(&dir, &id).unwrap()), bundle);
        set_connected(&dir, &id, true).unwrap();
        assert!(get_local(&dir, &id).unwrap().connected);
        assert_eq!(
            set_connected(&dir, "0123456789abcdef0123456789abcdef", false),
            Err(SkillError::NotFound)
        );
    }
}
