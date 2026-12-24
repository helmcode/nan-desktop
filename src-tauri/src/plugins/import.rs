//! Importing a plugin from a folder or a zip that the user picks. What was
//! reviewed is kept in memory and is exactly what is installed: neither the
//! path nor the files ever come from the window.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use super::diff::{FileView, files_of};
use super::folder::{self, Audience, Contents, Edit, SkillPiece};
use super::import_claude::{self as claude, Converted, LeftOut, Notice};
use super::manifest::{ConnectorSpec, PLUGIN_JSON};
use super::{MAX_PLUGIN_BYTES, MAX_SKILLS, PluginError, invalid};
use crate::skills::import::{ZipLimits, open_plain, read_entries, top_folder};
use crate::skills::{BundleFile, SKILL_MD, SkillError, edit as skill, layout, one_line};

const CATALOG_JSON: &str = ".claude-plugin/marketplace.json";
/// How long a review can wait for the user.
const TTL: Duration = Duration::from_secs(15 * 60);
const MAX_WAITING: usize = 4;

const ZIP: ZipLimits = ZipLimits {
    // Files that do not compress, and the names of a full plugin.
    archive_bytes: MAX_PLUGIN_BYTES + 4 * 1024 * 1024,
    entries: 4 * layout::MAX_FILES * MAX_SKILLS,
    files: 4 * layout::MAX_FILES * MAX_SKILLS,
    file_bytes: MAX_PLUGIN_BYTES,
    total_bytes: MAX_PLUGIN_BYTES,
    skip: is_skipped,
};

/// What is not part of a plugin: what tools leave in a folder, its history and
/// the packages installed in it.
fn is_skipped(name: &str) -> bool {
    layout::is_junk(name) || matches!(name, ".git" | "node_modules")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A plugin of this app.
    Plugin,
    Claude,
    /// One skill on its own.
    Skill,
}

/// What a picked folder or zip has, to review it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    /// To send back to install it. `None` if nothing in it can be used.
    pub id: Option<String>,
    pub source: Source,
    pub name: String,
    pub description: Option<String>,
    /// By slug.
    pub connectors: BTreeMap<String, ConnectorSpec>,
    pub skills: Vec<SkillPiece>,
    pub files: Vec<FileView>,
    /// The skills, by name, that need the user to say when to use them.
    pub undescribed: Vec<String>,
    pub left_out: Vec<LeftOut>,
    pub notices: Vec<Notice>,
}

/// The files in `path`, a folder or a zip, and the name of their folder.
pub(super) fn read(path: &Path, is_folder: bool) -> Result<(Vec<BundleFile>, String), PluginError> {
    let named = |name: Option<&std::ffi::OsStr>| {
        name.map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if is_folder {
        let files = folder::read_tree(path, is_skipped)?;
        folder::check_tree(&files)?;
        return Ok((files, named(path.file_name())));
    }
    let mut top = None;
    let root = |paths: &[String]| {
        // These two are already part of the plugin. A skill can be called
        // `skills` too.
        top = top_folder(paths).filter(|top| match top.trim_end_matches('/') {
            folder::SKILLS_DIR => paths.contains(&format!("{top}{SKILL_MD}")),
            name => name != ".claude-plugin",
        });
        top.clone()
    };
    let file = open_plain(path).map_err(|_| PluginError::Io)?;
    let file = file.ok_or_else(|| invalid("source", "archive"))?;
    let files = read_entries(file, &ZIP, root).map_err(of_archive)?;
    folder::check_tree(&files)?;
    let name = top.map(|top| top.trim_end_matches('/').to_owned());
    Ok((files, name.unwrap_or_else(|| named(path.file_stem()))))
}

fn of_archive(error: SkillError) -> PluginError {
    match error {
        SkillError::PathInvalid { path } => PluginError::PathInvalid { path },
        SkillError::FileTooLarge { path } => PluginError::TooLarge { path },
        SkillError::BundleTooLarge | SkillError::TooManyFiles => PluginError::TooLarge {
            path: String::new(),
        },
        SkillError::ArchiveInvalid => invalid("source", "archive"),
        _ => PluginError::Io,
    }
}

fn source_of(files: &[BundleFile]) -> Result<Source, PluginError> {
    let has = |path: &str| files.iter().any(|file| file.path == path);
    let own = files.iter().find(|file| file.path == PLUGIN_JSON);
    // One that cannot be read says so, instead of losing its connectors.
    let is_own = own.is_some_and(|file| match serde_json::from_slice::<Value>(&file.bytes) {
        Ok(manifest) => manifest.get("format").is_some(),
        Err(_) => !has(claude::CLAUDE_JSON),
    });
    let skills = |file: &BundleFile| file.path.split('/').next() == Some(folder::SKILLS_DIR);
    if is_own {
        Ok(Source::Plugin)
    } else if has(claude::CLAUDE_JSON) || has(claude::MCP_JSON) || files.iter().any(skills) {
        Ok(Source::Claude)
    } else if has(SKILL_MD) {
        Ok(Source::Skill)
    } else if has(CATALOG_JSON) {
        Err(invalid("source", "catalog"))
    } else {
        Err(invalid("source", "nothing"))
    }
}

/// Whether a picked folder or zip, given what it has, is a whole plugin.
pub(super) fn is_plugin(has: impl Fn(&str) -> bool) -> bool {
    [PLUGIN_JSON, claude::CLAUDE_JSON, claude::MCP_JSON]
        .into_iter()
        .any(&has)
        || (has(folder::SKILLS_DIR) && !has(SKILL_MD))
}

struct Waiting {
    /// The account it was picked for.
    realm: PathBuf,
    since: Instant,
    contents: Arc<Contents>,
    undescribed: Vec<String>,
}

/// Each time somebody signs in or out starts another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Session(u64);

#[derive(Default)]
struct Kept {
    session: Session,
    waiting: HashMap<String, Waiting>,
}

/// The plugins that were reviewed and not installed yet.
#[derive(Default)]
pub(super) struct Imports(Mutex<Kept>);

impl Imports {
    fn kept(&self, now: Instant) -> MutexGuard<'_, Kept> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let is_recent = |one: &Waiting| now.saturating_duration_since(one.since) < TTL;
        kept.waiting.retain(|_, one| is_recent(one));
        kept
    }

    /// The session to pick a plugin in.
    pub fn session(&self) -> Session {
        self.kept(Instant::now()).session
    }

    /// Forget every plugin, also the ones that are still being picked.
    pub fn clear(&self) {
        let mut kept = self.kept(Instant::now());
        kept.waiting.clear();
        kept.session = Session(kept.session.0.wrapping_add(1));
    }

    /// Read what `files` have, and keep it for the account `realm`, if the
    /// session they were picked in goes on.
    pub fn review(
        &self,
        session: Session,
        realm: &Path,
        files: Vec<BundleFile>,
        folder: &str,
        now: Instant,
    ) -> Result<Preview, PluginError> {
        let source = source_of(&files)?;
        let made = match source {
            Source::Plugin => Converted::whole(Contents::parse(files, Audience::Shared)?.edit()),
            Source::Claude | Source::Skill => claude::convert(&files, folder)?,
        };
        let Converted {
            edit,
            undescribed,
            left_out,
            notices,
            ..
        } = made;
        let mut preview = Preview {
            id: None,
            source,
            name: edit.manifest.name.clone(),
            description: edit.manifest.description.clone(),
            connectors: edit.manifest.connectors.clone(),
            skills: Vec::new(),
            files: Vec::new(),
            undescribed: undescribed.clone(),
            left_out,
            notices,
        };
        if edit.is_empty() {
            return Ok(preview);
        }
        let contents = edit.build(Audience::Shared)?;
        preview.skills = contents.skills.clone();
        for skill in &mut preview.skills {
            if undescribed.contains(&skill.name) {
                skill.description.clear();
            }
        }
        preview.files = files_of(&contents);
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut kept = self.kept(now);
        if kept.session != session {
            return Err(PluginError::NotFound);
        }
        let waiting = &mut kept.waiting;
        if waiting.len() >= MAX_WAITING {
            let oldest = waiting.iter().min_by_key(|(_, one)| one.since);
            if let Some(oldest) = oldest.map(|(id, _)| id.clone()) {
                waiting.remove(&oldest);
            }
        }
        let one = Waiting {
            realm: realm.to_owned(),
            since: now,
            contents: Arc::new(contents),
            undescribed,
        };
        waiting.insert(id.clone(), one);
        preview.id = Some(id);
        Ok(preview)
    }

    /// The plugin `id` as it was reviewed for the account `realm`, with the
    /// texts of the user. `when` says when to use each skill that did not say.
    pub fn take(
        &self,
        realm: &Path,
        id: &str,
        name: &str,
        description: &str,
        when: &BTreeMap<String, String>,
        now: Instant,
    ) -> Result<Edit, PluginError> {
        let (contents, undescribed) = {
            let kept = self.kept(now);
            let one = kept.waiting.get(id).filter(|one| one.realm == realm);
            let one = one.ok_or(PluginError::NotFound)?;
            (Arc::clone(&one.contents), one.undescribed.clone())
        };
        let mut edit = contents.edit();
        for name in undescribed {
            let text = when.get(&name).map(|text| one_line(text));
            let text = text.unwrap_or_default();
            let files = described(edit.skill(&name), &name, &text).map_err(|error| {
                let name = name.clone();
                PluginError::Skill { name, error }
            })?;
            edit.set_skill(&name, files);
        }
        edit.manifest.describe(name, Some(description));
        Ok(edit)
    }

    /// Forget the plugin `id`, once it is installed.
    pub fn done(&self, id: &str) {
        self.kept(Instant::now()).waiting.remove(id);
    }

    /// Forget every plugin that is not for the account `realm`.
    pub fn keep_only(&self, realm: Option<&Path>) {
        let mut kept = self.kept(Instant::now());
        kept.waiting
            .retain(|_, one| Some(one.realm.as_path()) == realm);
    }
}

/// The `files` of the skill `name` with `description` as its description.
fn described(
    mut files: Vec<BundleFile>,
    name: &str,
    description: &str,
) -> Result<Vec<BundleFile>, SkillError> {
    if description.is_empty() {
        return Err(SkillError::DescriptionEmpty);
    }
    for file in files.iter_mut().filter(|file| file.path == SKILL_MD) {
        let text = std::str::from_utf8(&file.bytes).map_err(|_| SkillError::NotUtf8 {
            path: SKILL_MD.to_owned(),
        })?;
        file.bytes = skill::adapt(text, name, Some(description))?
            .text
            .into_bytes();
    }
    Ok(skill::from_import(files, &[])?.files)
}
