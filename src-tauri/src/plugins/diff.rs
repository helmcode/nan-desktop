//! What the person sees before approving a project's plugin: all of it, or
//! what changed since they approved it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use super::PluginError;
use super::folder::{Contents, SkillPiece, split_skill_path};
use super::manifest::{ConnectorSpec, PLUGIN_JSON};
use super::project::{self, Place, Status};
use crate::skills::{BundleFile, layout};
use crate::tools::diff::{diff_line_counts, unified_diff};

/// The largest text shown. It is the most a skill can load, so only files
/// that the app does not use are shown by their size alone.
const MAX_SHOWN_BYTES: usize = layout::MAX_TEXT_BYTES;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Review {
    pub dir: String,
    /// To send back to approve exactly this.
    pub sha256: String,
    pub status: Status,
    pub name: String,
    pub description: Option<String>,
    /// By slug.
    pub connectors: BTreeMap<String, ConnectorSpec>,
    pub skills: Vec<SkillPiece>,
    /// Every file of the plugin.
    pub files: Vec<FileView>,
    /// `None` shows the whole plugin, as the first time: it was never
    /// approved here, it has not changed, or the approved files are lost.
    pub changes: Option<Changes>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileView {
    pub path: String,
    pub role: Role,
    pub bytes: u64,
    /// `None` for a binary file or one too long to show.
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Manifest,
    /// Of a skill, which can load it.
    Skill,
    /// Of a skill, in its `scripts` folder.
    Script,
    /// The app does not use it.
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Changes {
    /// The connectors that now go somewhere else.
    pub urls: Vec<UrlChange>,
    /// Every piece, before or now, also the ones that did not change.
    pub pieces: Vec<PieceChange>,
    /// The files that changed and are not of a skill, `plugin.json` included.
    pub files: Vec<FileChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UrlChange {
    pub connector: String,
    pub name: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    New,
    Modified,
    Removed,
    Unchanged,
}

impl Change {
    /// `None` if there is neither.
    fn between<T: PartialEq>(before: Option<T>, after: Option<T>) -> Option<Self> {
        match (before, after) {
            (None, None) => None,
            (None, Some(_)) => Some(Self::New),
            (Some(_), None) => Some(Self::Removed),
            (before, after) if before == after => Some(Self::Unchanged),
            _ => Some(Self::Modified),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PieceChange {
    Connector {
        slug: String,
        name: String,
        change: Change,
        before: Option<Box<ConnectorSpec>>,
        after: Option<Box<ConnectorSpec>>,
    },
    Skill {
        name: String,
        title: String,
        change: Change,
        /// The ones that changed.
        files: Vec<FileChange>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub path: String,
    pub change: Change,
    #[serde(flatten)]
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "body", rename_all = "snake_case")]
pub enum Body {
    Text {
        diff: String,
        added: usize,
        removed: usize,
    },
    /// A binary file, or one too long to show: its size before and now.
    Size {
        before: Option<u64>,
        after: Option<u64>,
    },
}

/// The plugin `dir` of the project, as it is now, to approve or not.
pub fn review(realm: &Path, place: &Place, dir: &str, now: i64) -> Result<Review, PluginError> {
    let found = project::inspect(realm, place, dir, now)?;
    let approved = found.record.as_ref();
    let approved = approved.filter(|_| found.status == Status::Changed);
    let approved = approved.and_then(|record| project::approved_copy(realm, record));
    let after = &found.contents;
    let changes = approved.map(|before| changes(&before, after));
    Ok(Review {
        files: files_of(after),
        name: after.manifest.name.clone(),
        description: after.manifest.description.clone(),
        connectors: after.manifest.connectors.clone(),
        skills: after.skills.clone(),
        dir: found.dir,
        sha256: found.sha256,
        status: found.status,
        changes,
    })
}

/// Every file of `contents`, to show it.
pub(super) fn files_of(contents: &Contents) -> Vec<FileView> {
    let view = |file: &BundleFile| FileView {
        path: file.path.clone(),
        role: role(contents, &file.path),
        bytes: file.bytes.len() as u64,
        text: shown(&file.bytes).map(str::to_owned),
    };
    contents.files().iter().map(view).collect()
}

fn shown(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|text| text.len() <= MAX_SHOWN_BYTES && !text.contains('\0'))
}

/// The skill of `contents` that has the file `path`, and its path in it.
fn skill_of<'a>(contents: &Contents, path: &'a str) -> Option<(&'a str, &'a str)> {
    let (name, rest) = split_skill_path(path)?;
    let known = contents.skills.iter().any(|skill| skill.name == name);
    known.then_some((name, rest))
}

fn role(contents: &Contents, path: &str) -> Role {
    if path == PLUGIN_JSON {
        return Role::Manifest;
    }
    match skill_of(contents, path) {
        Some((_, rest)) if layout::check_path(rest).is_err() => Role::Other,
        Some((_, rest)) if rest.split('/').next() == Some(layout::SCRIPTS_DIR) => Role::Script,
        Some(_) => Role::Skill,
        None => Role::Other,
    }
}

/// What changed from `before` to `after`, with every changed file once.
pub fn changes(before: &Contents, after: &Contents) -> Changes {
    let mut by_skill: BTreeMap<&str, Vec<FileChange>> = BTreeMap::new();
    let mut files = Vec::new();
    let (old, new) = (bytes_by_path(before), bytes_by_path(after));
    for &path in union(&old, &new) {
        let (old, new) = (old.get(path).copied(), new.get(path).copied());
        let Some(change) = Change::between(old, new).filter(|c| *c != Change::Unchanged) else {
            continue;
        };
        let file = FileChange {
            path: path.to_owned(),
            change,
            body: body(path, old, new),
        };
        match skill_of(after, path).or_else(|| skill_of(before, path)) {
            Some((name, _)) => by_skill.entry(name).or_default().push(file),
            None => files.push(file),
        }
    }

    let (old, new) = (&before.manifest.connectors, &after.manifest.connectors);
    let mut urls = Vec::new();
    let mut pieces = Vec::new();
    for slug in union(old, new) {
        let (old, new) = (old.get(slug), new.get(slug));
        let (Some(change), Some(spec)) = (Change::between(old, new), new.or(old)) else {
            continue;
        };
        if let (Some(old), Some(new)) = (old, new)
            && old.url != new.url
        {
            urls.push(UrlChange {
                connector: slug.clone(),
                name: new.name.clone(),
                before: old.url.clone(),
                after: new.url.clone(),
            });
        }
        pieces.push(PieceChange::Connector {
            slug: slug.clone(),
            name: spec.name.clone(),
            change,
            before: old.cloned().map(Box::new),
            after: new.cloned().map(Box::new),
        });
    }
    let (old, new) = (skills_by_name(before), skills_by_name(after));
    for name in union(&old, &new) {
        let Some(skill) = new.get(name).or(old.get(name)) else {
            continue;
        };
        let files = by_skill.remove(name).unwrap_or_default();
        pieces.push(PieceChange::Skill {
            name: skill.name.clone(),
            title: skill.title.clone(),
            change: match (old.contains_key(name), new.contains_key(name)) {
                (false, _) => Change::New,
                (_, false) => Change::Removed,
                _ if files.is_empty() => Change::Unchanged,
                _ => Change::Modified,
            },
            files,
        });
    }
    Changes {
        urls,
        pieces,
        files,
    }
}

fn bytes_by_path(contents: &Contents) -> BTreeMap<&str, &[u8]> {
    let files = contents.files().iter();
    files
        .map(|file| (file.path.as_str(), file.bytes.as_slice()))
        .collect()
}

fn skills_by_name(contents: &Contents) -> BTreeMap<&str, &SkillPiece> {
    let skills = contents.skills.iter();
    skills.map(|skill| (skill.name.as_str(), skill)).collect()
}

fn union<'a, K: Ord, V>(before: &'a BTreeMap<K, V>, after: &'a BTreeMap<K, V>) -> BTreeSet<&'a K> {
    before.keys().chain(after.keys()).collect()
}

fn body(path: &str, before: Option<&[u8]>, after: Option<&[u8]>) -> Body {
    let text = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) => shown(bytes).map(str::to_owned),
        None => Some(String::new()),
    };
    let size = |bytes: Option<&[u8]>| bytes.map(|bytes| bytes.len() as u64);
    match (text(before), text(after)) {
        (Some(old), Some(new)) => {
            let diff = unified_diff(path, &old, &new);
            let (added, removed) = diff_line_counts(&diff);
            Body::Text {
                diff,
                added,
                removed,
            }
        }
        _ => Body::Size {
            before: size(before),
            after: size(after),
        },
    }
}
