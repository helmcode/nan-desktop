//! A plugin's folder, wherever it is: reading it whole, checking it, its
//! content hash, and replacing it in one step.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::Serialize;

use super::manifest::{Manifest, PLUGIN_JSON};
use super::store::SkillState;
use super::{MAX_PLUGIN_BYTES, MAX_SKILLS, PluginError, disk, invalid};
use crate::skills::store::{FileEntry, Quarantine, is_quarantined, skill_md_extras, sync_dir};
use crate::skills::{
    BundleFile, MAX_DESCRIPTION_CHARS, ReferenceFile, SKILL_MD, Skill, SkillError, hash_parts,
    is_valid_id, is_valid_name, layout, parse_skill_md_strict, refuse_secret,
    without_order_heading,
};

pub const SKILLS_DIR: &str = "skills";
/// Bounds on the walk of a folder, far above what a valid plugin needs.
const MAX_ENTRIES: usize = 4000;
const MAX_DEPTH: usize = 12;

/// Who else reads the folder, and so how strictly it is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// Only this person, in the app. A connector may keep a credential in
    /// its URL, and the files a skill carries are checked when they are used.
    Own,
    /// Other people: a project's folder, an import or an export.
    Shared,
}

/// One skill of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillPiece {
    /// Its folder name.
    pub name: String,
    pub title: String,
    pub description: String,
    pub instructions: String,
    /// `disable-model-invocation: true`: only the user can pick it.
    pub manual: bool,
    /// Its files other than SKILL.md that the app can load.
    pub files: Vec<FileEntry>,
}

impl SkillPiece {
    /// The skill as the rest of the app takes it.
    pub fn to_skill(&self, state: &SkillState, references: Vec<ReferenceFile>) -> Skill {
        Skill {
            id: state.id.clone(),
            name: self.name.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            instructions: self.instructions.clone(),
            references,
            created_at: state.created_at,
            updated_at: state.updated_at,
        }
    }
}

/// A plugin's folder, read once: what is checked, hashed and used are the
/// same bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Contents {
    pub manifest: Manifest,
    /// Sorted by name.
    pub skills: Vec<SkillPiece>,
    /// Hex SHA-256 of every path and its bytes.
    pub hash: String,
    /// Every file, sorted by path.
    files: Vec<BundleFile>,
}

/// A change to a plugin's files, or a new plugin.
#[derive(Debug, Clone)]
pub struct Edit {
    pub manifest: Manifest,
    /// The manifest as it was read and its bytes, which are written back as
    /// they are when nothing in it changed.
    original: Option<(Manifest, Vec<u8>)>,
    /// Every file except `plugin.json`.
    files: Vec<BundleFile>,
    /// The paths to mark as downloaded, besides the ones that already are.
    marked: Vec<String>,
}

impl Edit {
    pub fn new(manifest: Manifest) -> Self {
        Self {
            manifest,
            original: None,
            files: Vec::new(),
            marked: Vec::new(),
        }
    }

    /// Put `files` (paths relative to the skill) in place of the skill `name`.
    pub fn set_skill(&mut self, name: &str, files: Vec<BundleFile>) {
        self.remove_skill(name);
        self.files.extend(files.into_iter().map(|file| BundleFile {
            path: format!("{SKILLS_DIR}/{name}/{}", file.path),
            bytes: file.bytes,
        }));
    }

    pub fn remove_skill(&mut self, name: &str) {
        let prefix = skill_prefix(name);
        self.files.retain(|file| !file.path.starts_with(&prefix));
    }

    /// Every file of the skill `name`, with paths relative to it.
    pub fn skill(&self, name: &str) -> Vec<BundleFile> {
        let prefix = skill_prefix(name);
        self.files
            .iter()
            .filter_map(|file| {
                Some(BundleFile {
                    path: file.path.strip_prefix(&prefix)?.to_owned(),
                    bytes: file.bytes.clone(),
                })
            })
            .collect()
    }

    /// Mark `paths` of the skill `name` as downloaded.
    pub fn mark(&mut self, name: &str, paths: impl IntoIterator<Item = String>) {
        let prefix = skill_prefix(name);
        self.marked
            .extend(paths.into_iter().map(|path| format!("{prefix}{path}")));
    }

    pub fn marked(&self) -> &[String] {
        &self.marked
    }

    /// Whether it has no skill and no connector.
    pub fn is_empty(&self) -> bool {
        let is_skill = |file: &BundleFile| split_skill_path(&file.path).is_some();
        self.manifest.connectors.is_empty() && !self.files.iter().any(is_skill)
    }

    pub fn build(self, audience: Audience) -> Result<Contents, PluginError> {
        let bytes = match self.original {
            Some((manifest, bytes)) if manifest == self.manifest => bytes,
            _ => self.manifest.to_bytes()?,
        };
        let mut files = self.files;
        files.push(BundleFile {
            path: PLUGIN_JSON.to_owned(),
            bytes,
        });
        Contents::parse(files, audience)
    }
}

/// The skill folder that the file `path` of a plugin is in, and its path there.
pub(super) fn split_skill_path(path: &str) -> Option<(&str, &str)> {
    path.strip_prefix(SKILLS_DIR)?
        .strip_prefix('/')?
        .split_once('/')
}

impl Contents {
    /// Read the folder `root`.
    pub fn read(root: &Path, audience: Audience) -> Result<Self, PluginError> {
        Self::parse(read_files(root)?, audience)
    }

    /// Check a whole plugin, given every file with its path in the folder.
    pub fn parse(mut files: Vec<BundleFile>, audience: Audience) -> Result<Self, PluginError> {
        files.retain(|file| !file.path.split('/').any(is_ignored));
        files.sort_by(|a, b| a.path.cmp(&b.path));
        check_tree(&files)?;
        let manifest = files
            .iter()
            .find(|file| file.path == PLUGIN_JSON)
            .ok_or_else(|| invalid(PLUGIN_JSON, "required"))?;
        let manifest = Manifest::parse(&manifest.bytes)?;
        match audience {
            Audience::Own => manifest.without_urls().refuse_secrets()?,
            Audience::Shared => manifest.refuse_secrets()?,
        }
        let mut by_skill: BTreeMap<String, Vec<BundleFile>> = BTreeMap::new();
        for file in &files {
            if let Some((name, path)) = split_skill_path(&file.path) {
                by_skill
                    .entry(name.to_owned())
                    .or_default()
                    .push(BundleFile {
                        path: path.to_owned(),
                        bytes: file.bytes.clone(),
                    });
            }
        }
        by_skill.retain(|_, files| files.iter().any(|file| file.path == SKILL_MD));
        if by_skill.len() > MAX_SKILLS {
            return Err(invalid(SKILLS_DIR, "too_many"));
        }
        if by_skill.is_empty() && manifest.connectors.is_empty() {
            return Err(invalid("pieces", "required"));
        }
        let skills = by_skill
            .into_iter()
            .map(|(name, files)| {
                read_skill(&name, files, audience)
                    .map_err(|error| PluginError::Skill { name, error })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            manifest,
            skills,
            hash: hash(&files),
            files,
        })
    }

    pub fn files(&self) -> &[BundleFile] {
        &self.files
    }

    /// The files of the skill `name` that the app can load, SKILL.md
    /// included, with paths relative to the skill.
    pub fn skill_files(&self, name: &str) -> Vec<BundleFile> {
        let prefix = skill_prefix(name);
        self.files
            .iter()
            .filter_map(|file| {
                let path = file.path.strip_prefix(&prefix)?;
                layout::check_path(path).ok()?;
                Some(BundleFile {
                    path: path.to_owned(),
                    bytes: file.bytes.clone(),
                })
            })
            .collect()
    }

    /// The files of its skills that carry the quarantine mark in `skills`, the
    /// folder that holds them on disk.
    pub(super) fn quarantined(&self, skills: &Path) -> Vec<String> {
        let marked = |path: &&String| {
            split_skill_path(path)
                .is_some_and(|(name, rest)| is_quarantined(&skills.join(name).join(rest)))
        };
        let paths = self.files.iter().map(|file| &file.path);
        paths.filter(marked).cloned().collect()
    }

    /// The files of the skill `name`, checked for other people.
    pub fn shared_skill(&self, name: &str) -> Result<Vec<BundleFile>, PluginError> {
        if !self.skills.iter().any(|skill| skill.name == name) {
            return Err(PluginError::NotFound);
        }
        let files = self.skill_files(name);
        let checked = read_skill(name, files.clone(), Audience::Shared);
        checked.map_err(|error| PluginError::Skill {
            name: name.to_owned(),
            error,
        })?;
        Ok(files)
    }

    pub fn edit(&self) -> Edit {
        let (manifest, files): (Vec<_>, Vec<_>) = self
            .files
            .iter()
            .cloned()
            .partition(|file| file.path == PLUGIN_JSON);
        Edit {
            manifest: self.manifest.clone(),
            original: manifest
                .into_iter()
                .next()
                .map(|file| (self.manifest.clone(), file.bytes)),
            files,
            marked: Vec::new(),
        }
    }
}

fn skill_prefix(name: &str) -> String {
    format!("{SKILLS_DIR}/{name}/")
}

/// `text` with the characters that YAML writes as `\xNN`, `\uNNNN` or
/// `\UNNNNNNNN`, wherever they are: a credential written like that is not seen
/// otherwise.
fn unescaped(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        plain.push_str(before);
        let digits = match after.as_bytes().first() {
            Some(b'x') => 2,
            Some(b'u') => 4,
            Some(b'U') => 8,
            _ => 0,
        };
        let code = after
            .get(1..=digits)
            .and_then(|code| u32::from_str_radix(code, 16).ok());
        if let Some(shown) = code.and_then(char::from_u32) {
            plain.push(shown);
            rest = after.get(1 + digits..).unwrap_or_default();
        } else {
            plain.push('\\');
            rest = after;
        }
    }
    plain.push_str(rest);
    plain
}

/// Check the skill in the folder `name`. Files whose path or type does not
/// fit a skill are left out: the app never loads them.
fn read_skill(
    name: &str,
    mut files: Vec<BundleFile>,
    audience: Audience,
) -> Result<SkillPiece, SkillError> {
    if !is_valid_name(name) {
        return Err(SkillError::NameInvalid);
    }
    files.retain(|file| layout::check_path(&file.path).is_ok());
    if audience == Audience::Shared {
        layout::check_files(&files)?;
    }
    let mut manifest = None;
    let mut entries = Vec::new();
    for file in files {
        if file.path == SKILL_MD {
            manifest = Some(file.bytes);
            continue;
        }
        entries.push(FileEntry {
            binary: layout::check_path(&file.path)? == layout::Kind::Binary,
            path: file.path,
            bytes: file.bytes.len() as u64,
        });
    }
    let text = String::from_utf8(manifest.ok_or(SkillError::NotFound)?).map_err(|_| {
        SkillError::NotUtf8 {
            path: SKILL_MD.to_owned(),
        }
    })?;
    let (declared, description, body) = parse_skill_md_strict(&text)?;
    if audience == Audience::Shared {
        if declared != name {
            return Err(SkillError::NameInvalid);
        }
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            return Err(SkillError::DescriptionTooLong);
        }
    }
    let extras = skill_md_extras(&text);
    if audience == Audience::Shared {
        refuse_secret(&unescaped(&text), SKILL_MD)?;
    }
    Ok(SkillPiece {
        name: name.to_owned(),
        title: extras.title.unwrap_or_else(|| name.to_owned()),
        description,
        instructions: without_order_heading(&body).to_owned(),
        manual: extras.disable_model_invocation,
        files: entries,
    })
}

/// `path` as a file system that ignores case, and how an accent is written,
/// tells it from others.
fn same_name(path: &str) -> String {
    let composed = ComposingNormalizerBorrowed::new_nfc().normalize(path);
    composed.to_lowercase()
}

/// Refuse a tree that [`read_files`] would not read back, and one that not
/// every file system can hold: two paths that are the [`same_name`], a file
/// where another path has a folder, a name with a colon, which on Windows can
/// point elsewhere, or one with a control character, which could disguise what
/// a review shows.
pub(super) fn check_tree(files: &[BundleFile]) -> Result<(), PluginError> {
    let refuse = |path: &str| PluginError::PathInvalid {
        path: path.to_owned(),
    };
    let mut total = 0usize;
    let mut paths = HashSet::with_capacity(files.len());
    // Each folder by its [`same_name`], with the spelling first seen.
    let mut folders: BTreeMap<String, &str> = BTreeMap::new();
    for file in files {
        let path = file.path.as_str();
        let plain = path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':']))
            && !path.contains(char::is_control);
        if !plain || !paths.insert(same_name(path)) {
            return Err(refuse(path));
        }
        for (end, _) in path.match_indices('/') {
            let folder = path.get(..end).unwrap_or(path);
            if *folders.entry(same_name(folder)).or_insert(folder) != folder {
                return Err(refuse(path));
            }
        }
        total = total.saturating_add(file.bytes.len());
        if total > MAX_PLUGIN_BYTES
            || path.split('/').count() > MAX_DEPTH
            || paths.len() + folders.len() > MAX_ENTRIES
        {
            return Err(PluginError::TooLarge {
                path: path.to_owned(),
            });
        }
    }
    match folders.keys().find(|folder| paths.contains(*folder)) {
        Some(folder) => Err(refuse(folder)),
        None => Ok(()),
    }
}

fn hash(files: &[BundleFile]) -> String {
    hash_parts(
        files
            .iter()
            .flat_map(|file| [file.path.as_bytes(), &file.bytes]),
    )
}

/// The content hash of the folder `root`, if it can be read.
pub fn hash_of(root: &Path) -> Option<String> {
    let mut files = read_files(root).ok()?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Some(hash(&files))
}

/// What the operating system leaves in a folder on its own.
fn is_ignored(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db")
}

/// Every file under `root`, read without following a symlink.
pub fn read_files(root: &Path) -> Result<Vec<BundleFile>, PluginError> {
    read_tree(root, is_ignored)
}

/// [`read_files`] without the files and folders whose name is one to `skip`.
pub(super) fn read_tree(
    root: &Path,
    skip: fn(&str) -> bool,
) -> Result<Vec<BundleFile>, PluginError> {
    match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(PluginError::PathInvalid { path: ".".into() }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(PluginError::MissingFolder);
        }
        Err(_) => return Err(PluginError::Io),
    }
    let mut files = Vec::new();
    let mut total = 0usize;
    let mut entries = 0usize;
    let mut pending: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 1)];
    while let Some((dir, prefix, depth)) = pending.pop() {
        // Here and not only in [`check_tree`], which sees no empty folder.
        let mut names = HashSet::new();
        for entry in std::fs::read_dir(&dir).map_err(|_| PluginError::Io)? {
            let entry = entry.map_err(|_| PluginError::Io)?;
            let raw = entry.file_name();
            let rel = format!("{prefix}{}", raw.to_string_lossy());
            let refused = || PluginError::PathInvalid { path: rel.clone() };
            let name = raw.to_str().ok_or_else(refused)?;
            if skip(name) {
                continue;
            }
            if !names.insert(same_name(name)) {
                return Err(refused());
            }
            entries += 1;
            if entries > MAX_ENTRIES || depth > MAX_DEPTH {
                return Err(PluginError::TooLarge { path: rel });
            }
            let meta = std::fs::symlink_metadata(entry.path()).map_err(|_| PluginError::Io)?;
            if meta.is_dir() {
                pending.push((entry.path(), format!("{rel}/"), depth + 1));
                continue;
            }
            let bytes = disk::read(&entry.path(), MAX_PLUGIN_BYTES - total, &rel)?;
            total += bytes.len();
            files.push(BundleFile { path: rel, bytes });
        }
    }
    Ok(files)
}

// ------------------------------------------------------------ writing --

/// A hidden sibling for a write in progress, `.<kind>-<dir>.<uuid>[-<by>]`:
/// `tmp` for a folder being built, `old` for one set aside. `by` is who writes
/// it, if somebody else could find it.
fn staging(parent: &Path, kind: &str, dir: &str, by: &str) -> PathBuf {
    let unique = uuid::Uuid::new_v4().simple();
    let by = match by {
        "" => String::new(),
        by => format!("-{by}"),
    };
    parent.join(format!(".{kind}-{dir}.{unique}{by}"))
}

/// The kind, the plugin folder and who set it aside, in a staging folder's
/// name.
fn staging_parts(name: &str) -> Option<(&str, &str, &str)> {
    let (kind, rest) = name.strip_prefix('.')?.split_once('-')?;
    let (dir, unique) = rest.split_once('.')?;
    let (unique, by) = unique.split_once('-').unwrap_or((unique, ""));
    let known = matches!(kind, "tmp" | "old") && is_valid_name(dir) && is_valid_id(unique);
    known.then_some((kind, dir, by))
}

/// Whether something is at `path`, a dangling link included.
pub fn is_there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Whether a write that replaces `parent/dir` has the previous one aside.
pub fn is_aside(parent: &Path, dir: &str) -> bool {
    std::fs::read_dir(parent).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            let parts = name.to_str().and_then(staging_parts);
            parts.is_some_and(|(kind, of, _)| (kind, of) == ("old", dir))
        })
    })
}

/// What to do with a plugin folder that a write left aside.
pub enum Leftover {
    /// Back to its place, instead of what is there.
    Restore,
    Remove,
    Keep,
}

/// Undo what an interrupted write left in `parent`: `settle` says what
/// happens to each folder set aside, given its name, who did it and where it
/// is now. Everything else left over is removed. The caller holds the lock of
/// `parent`, so no write is in progress.
pub fn recover(parent: &Path, settle: impl Fn(&str, &str, &Path) -> Leftover) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some((kind, dir, by)) = name.to_str().and_then(staging_parts) else {
            continue;
        };
        if kind != "old" {
            let _ = disk::remove_dir_all(&entry.path());
            continue;
        }
        let aside = Aside {
            target: parent.join(dir),
            old: entry.path(),
            out: staging(parent, "tmp", dir, ""),
        };
        match settle(dir, by, aside.path()) {
            Leftover::Keep => {}
            Leftover::Remove => {
                aside.discard();
            }
            Leftover::Restore => match set_aside(parent, dir, by) {
                Ok(Some(instead)) if disk::rename(&aside.old, &aside.target).is_ok() => {
                    instead.discard();
                }
                Ok(Some(instead)) => instead.put_back(),
                Ok(None) => aside.put_back(),
                Err(_) => {}
            },
        }
    }
}

fn build(
    parent: &Path,
    dir: &str,
    contents: &Contents,
    quarantine: Quarantine<'_>,
) -> Result<PathBuf, PluginError> {
    if !is_valid_name(dir) {
        return Err(invalid("dir", "invalid"));
    }
    std::fs::create_dir_all(parent)?;
    let tmp = staging(parent, "tmp", dir, "");
    if let Err(err) = disk::write_tree(&tmp, &contents.files, quarantine) {
        let _ = disk::remove_dir_all(&tmp);
        return Err(err.into());
    }
    Ok(tmp)
}

/// Write a new plugin as `parent/dir`, then run `finish`. If either fails,
/// nothing is left.
pub fn place(
    parent: &Path,
    dir: &str,
    contents: &Contents,
    quarantine: Quarantine<'_>,
    finish: impl FnOnce() -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    let target = parent.join(dir);
    let tmp = build(parent, dir, contents, quarantine)?;
    let placed = if is_there(&target) {
        Err(PluginError::Io)
    } else {
        disk::rename(&tmp, &target).map_err(PluginError::from)
    };
    let placed = placed.and_then(|()| {
        sync_dir(parent);
        finish().inspect_err(|_| {
            let _ = disk::rename(&target, &tmp);
        })
    });
    if placed.is_err() {
        let _ = disk::remove_dir_all(&tmp);
    }
    placed
}

/// Replace `parent/dir`, whose content hash must still be `base`, then run
/// `finish`. If anything fails, the previous folder goes back in place, or
/// stays aside for [`recover`] if that fails too, set aside `by`.
pub fn replace(
    parent: &Path,
    dir: &str,
    base: &str,
    contents: &Contents,
    marked: &[String],
    by: &str,
    finish: impl FnOnce() -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    let target = parent.join(dir);
    let marked: Vec<String> = contents
        .files
        .iter()
        .filter(|file| marked.contains(&file.path) || is_quarantined(&target.join(&file.path)))
        .map(|file| file.path.clone())
        .collect();
    let tmp = build(parent, dir, contents, Quarantine::Paths(&marked))?;
    let swapped = set_aside(parent, dir, by).and_then(|aside| {
        let aside = aside.ok_or(PluginError::Stale)?;
        // Checked on the folder already set aside, so an edit made outside
        // the app a moment before is never lost.
        let placed = if hash_of(&aside.old).as_deref() == Some(base) {
            disk::rename(&tmp, &target).map_err(PluginError::from)
        } else {
            Err(PluginError::Stale)
        };
        let finished = placed.and_then(|()| {
            sync_dir(parent);
            finish().inspect_err(|_| {
                let _ = disk::rename(&target, &tmp);
            })
        });
        if finished.is_ok() {
            aside.discard();
        } else {
            aside.put_back();
        }
        finished
    });
    if swapped.is_err() {
        let _ = disk::remove_dir_all(&tmp);
    }
    swapped
}

/// A plugin folder out of its place, to be put back or removed.
pub struct Aside {
    target: PathBuf,
    old: PathBuf,
    out: PathBuf,
}

impl Aside {
    pub fn put_back(self) {
        // Otherwise [`recover`] puts it back.
        let _ = disk::rename(&self.old, &self.target);
    }

    /// Where it is meanwhile.
    pub fn path(&self) -> &Path {
        &self.old
    }

    /// Whether it is gone. Otherwise [`recover`] settles it.
    pub fn discard(self) -> bool {
        // Renamed first, so that one removed by halves never goes back.
        disk::rename(&self.old, &self.out).is_ok() && disk::remove_dir_all(&self.out).is_ok()
    }
}

/// Take `parent/dir` out of its place in one step. `None` if it is not there.
/// `by` says who does it, in letters and digits, where several can write.
pub fn set_aside(parent: &Path, dir: &str, by: &str) -> Result<Option<Aside>, PluginError> {
    let aside = Aside {
        target: parent.join(dir),
        old: staging(parent, "old", dir, by),
        out: staging(parent, "tmp", dir, ""),
    };
    match disk::rename(&aside.target, &aside.old) {
        Ok(()) => Ok(Some(aside)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}
