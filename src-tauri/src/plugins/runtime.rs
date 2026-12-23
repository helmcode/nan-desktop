//! What a reply can use of the plugins (`docs/PLUGINS.md`, section 8).
//!
//! The plugins are read once, when the reply starts, and that one read says
//! both which connectors' tools and which skills it has. A plugin that is off
//! gives nothing. A plugin's name and description are for the user: nothing
//! here passes them on.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::Connection;

use super::PluginError;
use super::folder::{SKILLS_DIR, SkillPiece};
use super::store::{self, Plugin};
use crate::skills::catalog::{self, Candidate, Catalog, TeamRead};
use crate::skills::context::{ActiveSkill, PluginSource};
use crate::skills::scope::Scope;
use crate::skills::session::ReplySkills;
use crate::skills::{Skill, now_millis};

/// What the id of a project plugin's skill starts with in a reply.
const PROJECT_PREFIX: &str = "project:";

/// Plugins of one place, read once.
pub struct Installed<'a> {
    /// The folder that holds their folders.
    pub root: &'a Path,
    /// The ones that could be read.
    pub plugins: Vec<Plugin>,
    /// Whether any could not. What a conversation loaded from the missing ones
    /// is kept until they can be read again.
    pub incomplete: bool,
}

/// The pieces of the plugins that one reply can use.
#[derive(Debug, Clone, Default)]
pub struct ReplyPlugins {
    connectors: BTreeSet<String>,
    /// The skills of the plugins that are on. One that only the user can pick
    /// is not connected.
    skills: Vec<Candidate>,
    /// The ids of every skill in the app, also of the plugins that are off.
    app_skills: BTreeSet<String>,
    app_incomplete: bool,
    project_incomplete: bool,
}

impl ReplyPlugins {
    /// The plugins of a chat outside any project.
    pub fn build(realm: &Path) -> Self {
        let root = store::dir_in(realm);
        let read = store::list(&root, now_millis());
        let incomplete = !matches!(&read, Ok((_, unreadable)) if unreadable.is_empty());
        let app = Installed {
            root: &root,
            plugins: read.map(|(plugins, _)| plugins).unwrap_or_default(),
            incomplete,
        };
        Self::of(app, None)
    }

    /// The pieces of the `app`'s plugins and of the ones approved in the
    /// chat's `project`. A project plugin that is on replaces the app's plugin
    /// with the same folder name.
    pub fn of(app: Installed<'_>, project: Option<Installed<'_>>) -> Self {
        let mut reply = Self {
            app_incomplete: app.incomplete,
            project_incomplete: project.as_ref().is_some_and(|p| p.incomplete),
            ..Self::default()
        };
        let mut replaced = BTreeSet::new();
        if let Some(project) = project {
            for plugin in project.plugins.iter().filter(|p| is_on(p)) {
                replaced.insert(plugin.sidecar.dir.clone());
                reply.add(project.root, plugin, PROJECT_PREFIX);
            }
        }
        for plugin in &app.plugins {
            let ids = plugin.sidecar.state.skills.values();
            reply.app_skills.extend(ids.map(|state| state.id.clone()));
            if is_on(plugin) && !replaced.contains(&plugin.sidecar.dir) {
                reply.add(app.root, plugin, "");
            }
        }
        reply
    }

    fn add(&mut self, root: &Path, plugin: &Plugin, prefix: &str) {
        let connectors = plugin.sidecar.state.connectors.values();
        self.connectors
            .extend(connectors.map(|state| state.id.clone()));
        self.skills.extend(
            plugin
                .contents
                .skills
                .iter()
                .filter_map(|piece| candidate(root, plugin, piece, prefix)),
        );
    }

    /// The ids of the connectors whose tools the reply can use.
    pub fn connectors(&self) -> &BTreeSet<String> {
        &self.connectors
    }

    /// The skill `id`, for the user to pick.
    pub fn pick(&self, id: &str) -> Option<ActiveSkill> {
        self.skills
            .iter()
            .map(|candidate| &candidate.skill)
            .find(|skill| skill.skill.id == id)
            .cloned()
    }

    /// The skills of the reply: those of the plugins, the team's and the ones
    /// loaded before in the conversation. A `picked` skill that is not the
    /// team's has to be in these plugins.
    pub fn skills(
        &self,
        realm: &Path,
        conn: &Connection,
        profile_id: &str,
        conversation_id: i64,
        picked: Option<ActiveSkill>,
        scope: Option<Scope>,
    ) -> ReplySkills {
        let picked = picked.and_then(|skill| match skill.is_team() {
            true => Some(skill),
            false => self.pick(&skill.skill.id),
        });
        let team = TeamRead::of(
            catalog::team_dir(realm, profile_id).as_deref(),
            scope.as_ref().map(|scope| scope.project_id.as_str()),
        );
        let mut catalog = Catalog::with_team(self.skills.clone(), &self.app_skills, team);
        catalog.local_failed = self.app_incomplete;
        catalog.project_failed = self.project_incomplete;
        let mut reply = ReplySkills::from_catalog(catalog, conn, conversation_id, picked);
        reply.scope = scope;
        reply
    }
}

fn is_on(plugin: &Plugin) -> bool {
    plugin.sidecar.state.enabled
}

/// The skill `piece` of `plugin`, whose folder is in `root`.
fn candidate(root: &Path, plugin: &Plugin, piece: &SkillPiece, prefix: &str) -> Option<Candidate> {
    let state = plugin.sidecar.state.skills.get(&piece.name)?;
    let dir = &plugin.sidecar.dir;
    let skill = Skill {
        id: format!("{prefix}{}", state.id),
        name: piece.name.clone(),
        title: piece.title.clone(),
        description: piece.description.clone(),
        instructions: piece.instructions.clone(),
        references: Vec::new(),
        created_at: state.created_at,
        updated_at: state.updated_at,
    };
    Some(Candidate {
        connected: !piece.manual,
        skill: ActiveSkill::local(skill)
            .with_folder(
                root.join(dir).join(SKILLS_DIR).join(&piece.name),
                piece.files.clone(),
            )
            .with_plugin(PluginSource {
                id: plugin.sidecar.id.clone(),
                dir: dir.clone(),
            }),
    })
}

/// The skill `id` of the plugin `source` as it is now; `None` if the plugin
/// is off.
pub fn skill(
    realm: &Path,
    source: &PluginSource,
    id: &str,
) -> Result<Option<Candidate>, PluginError> {
    let root = store::dir_in(realm);
    let plugin = store::get(&root, &source.id, now_millis())?;
    if !is_on(&plugin) {
        return Ok(None);
    }
    plugin
        .contents
        .skills
        .iter()
        .filter_map(|piece| candidate(&root, &plugin, piece, ""))
        .find(|candidate| candidate.skill.skill.id == id)
        .map(Some)
        .ok_or(PluginError::NotFound)
}

/// The bytes of the file `path` of the skill `name` as they are now.
pub fn file(
    realm: &Path,
    source: &PluginSource,
    name: &str,
    path: &str,
) -> Result<Vec<u8>, PluginError> {
    let plugin = store::get(&store::dir_in(realm), &source.id, now_millis())?;
    plugin
        .contents
        .skill_files(name)
        .into_iter()
        .find(|file| file.path == path)
        .map(|file| file.bytes)
        .ok_or(PluginError::NotFound)
}
