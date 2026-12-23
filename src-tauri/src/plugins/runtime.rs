//! What a reply can use of the plugins (`docs/PLUGINS.md`, section 8).
//!
//! The plugins are read once, when the reply starts, and that one read says
//! both which connectors' tools and which skills it has. A plugin that is off
//! gives nothing. A plugin's name and description are for the user: nothing
//! here passes them on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::PluginError;
use super::folder::{SKILLS_DIR, SkillPiece};
use super::project::{self, Place};
use super::store::{self, Plugin};
use crate::connectors::model::{ConnectorPrefs, ConnectorsFile};
use crate::skills::catalog::{self, Candidate, Catalog, TeamRead};
use crate::skills::context::{ActiveSkill, PROJECT_PREFIX, PluginSource};
use crate::skills::scope::Scope;
use crate::skills::session::ReplySkills;
use crate::skills::{Skill, now_millis};

/// Plugins of one place, read once.
#[derive(Debug, Default)]
pub struct Installed {
    /// The ones that could be read, each with the folder that has its skills.
    pub plugins: Vec<(PathBuf, Plugin)>,
    /// Whether any could not. What a conversation loaded from the missing ones
    /// is kept until they can be read again.
    pub incomplete: bool,
}

impl Installed {
    /// The plugins of the whole app.
    pub fn app(realm: &Path) -> Self {
        let root = store::dir_in(realm);
        let Ok((plugins, unreadable)) = store::list(&root, now_millis()) else {
            return Self::unavailable();
        };
        let plugins = plugins.into_iter();
        Self {
            plugins: plugins.map(|p| (skills_dir(&root, &p), p)).collect(),
            incomplete: !unreadable.is_empty(),
        }
    }

    /// The approved plugins of the project of a chat, if it uses its folder.
    pub fn project(realm: &Path, profile_id: &str, scope: &Scope) -> Option<Self> {
        let read = Place::open(realm, profile_id, scope).and_then(|place| {
            place
                .map(|place| project::approved(realm, &place, now_millis()))
                .transpose()
        });
        match read {
            Ok(read) => read.map(|(plugins, incomplete)| Self {
                plugins,
                incomplete,
            }),
            Err(_) => Some(Self::unavailable()),
        }
    }

    /// The approved plugins of `project`, whatever the chat uses. A folder
    /// that cannot be read has none.
    pub fn of_project(realm: &Path, project: &str) -> Self {
        let read = Place::of(realm, project)
            .and_then(|place| project::approved(realm, &place, now_millis()));
        match read {
            Ok((plugins, incomplete)) => Self {
                plugins,
                incomplete,
            },
            Err(_) => Self::unavailable(),
        }
    }

    pub(super) fn unavailable() -> Self {
        Self {
            plugins: Vec::new(),
            incomplete: true,
        }
    }

    /// The connectors, for the manager to run.
    pub fn connectors(&self) -> ConnectorsFile {
        connectors_of(self.plugins.iter().map(|(_, plugin)| plugin))
    }
}

/// The connectors of `plugins`, for the manager to run: the ones of a plugin
/// that is off are off, and so is one that its server refused without
/// credentials.
pub fn connectors_of<'a>(plugins: impl IntoIterator<Item = &'a Plugin>) -> ConnectorsFile {
    let mut file = ConnectorsFile::default();
    for plugin in plugins {
        for state in plugin.sidecar.state.connectors.values() {
            file.connectors.push(state.def());
            file.prefs.insert(
                state.id.clone(),
                ConnectorPrefs {
                    enabled: is_on(plugin) && !state.prefs.auth_blocked,
                    auth_blocked: state.prefs.auth_blocked,
                    pending_setup: state.prefs.pending_setup,
                    disabled_tools: state.prefs.disabled_tools.clone(),
                },
            );
        }
    }
    file
}

/// The pieces of the plugins that one reply can use.
#[derive(Debug, Clone, Default)]
pub struct ReplyPlugins {
    connectors: BTreeSet<String>,
    /// The name of the plugin of each connector.
    names: BTreeMap<String, String>,
    /// The skills of the plugins that are on. One that only the user can pick
    /// is not connected.
    skills: Vec<Candidate>,
    /// The ids of every skill in the app, also of the plugins that are off.
    app_skills: BTreeSet<String>,
    app_incomplete: bool,
    project_incomplete: bool,
}

impl ReplyPlugins {
    /// The pieces of the `app`'s plugins and of the ones approved in the
    /// chat's `project`. A project plugin that is on replaces the app's plugin
    /// with the same folder name.
    pub fn of(app: &Installed, project: Option<&Installed>) -> Self {
        let mut reply = Self {
            app_incomplete: app.incomplete,
            project_incomplete: project.is_some_and(|p| p.incomplete),
            ..Self::default()
        };
        let mut replaced = BTreeSet::new();
        if let Some(project) = project {
            for (skills, plugin) in project.plugins.iter().filter(|(_, p)| is_on(p)) {
                replaced.insert(plugin.sidecar.dir.clone());
                reply.add(skills, plugin, PROJECT_PREFIX);
            }
        }
        for (skills, plugin) in &app.plugins {
            let ids = plugin.sidecar.state.skills.values();
            reply.app_skills.extend(ids.map(|state| state.id.clone()));
            if is_on(plugin) && !replaced.contains(&plugin.sidecar.dir) {
                reply.add(skills, plugin, "");
            }
        }
        reply
    }

    fn add(&mut self, skills: &Path, plugin: &Plugin, prefix: &str) {
        for state in plugin.sidecar.state.connectors.values() {
            self.connectors.insert(state.id.clone());
            let name = plugin.contents.manifest.name.clone();
            self.names.insert(state.id.clone(), name);
        }
        self.skills.extend(
            plugin
                .contents
                .skills
                .iter()
                .filter_map(|piece| candidate(skills, plugin, piece, prefix)),
        );
    }

    /// The ids of the connectors whose tools the reply can use.
    pub fn connectors(&self) -> &BTreeSet<String> {
        &self.connectors
    }

    /// The name of the plugin of each connector, by its id. Only for the user.
    pub fn names(&self) -> &BTreeMap<String, String> {
        &self.names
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
    /// loaded before in the conversation. The `picked` one has to be among
    /// the first two, and is used as it is now.
    pub fn skills(
        &self,
        realm: &Path,
        conn: &Connection,
        profile_id: &str,
        conversation_id: i64,
        picked: Option<ActiveSkill>,
        scope: Option<Scope>,
    ) -> ReplySkills {
        let team = TeamRead::of(
            catalog::team_dir(realm, profile_id).as_deref(),
            scope.as_ref().map(|scope| scope.project_id.as_str()),
        );
        let picked = picked.and_then(|skill| match skill.is_team() {
            true => team.pick(&skill.skill.id),
            false => self.pick(&skill.skill.id),
        });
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

/// The folder with the skills of an app's `plugin`, whose own is in `root`.
fn skills_dir(root: &Path, plugin: &Plugin) -> PathBuf {
    root.join(&plugin.sidecar.dir).join(SKILLS_DIR)
}

/// The skill `piece` of `plugin`, whose folder is in `skills`.
fn candidate(
    skills: &Path,
    plugin: &Plugin,
    piece: &SkillPiece,
    prefix: &str,
) -> Option<Candidate> {
    let state = plugin.sidecar.state.skills.get(&piece.name)?;
    let skill = Skill {
        id: format!("{prefix}{}", state.id),
        ..piece.to_skill(state, Vec::new())
    };
    Some(Candidate {
        connected: !piece.manual,
        skill: ActiveSkill::local(skill)
            .with_folder(skills.join(&piece.name), piece.files.clone())
            .with_plugin(PluginSource {
                id: plugin.sidecar.id.clone(),
                dir: plugin.sidecar.dir.clone(),
            }),
    })
}

/// Where a reply looks for its plugins again.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub realm: &'a Path,
    pub profile_id: &'a str,
    pub scope: Option<&'a Scope>,
}

impl Source<'_> {
    /// The plugin that `skill` came from as it is now, with the folder that
    /// has its skills. One of a project has to be still approved in it.
    fn plugin(&self, skill: &ActiveSkill) -> Result<(PathBuf, Plugin), PluginError> {
        let source = skill.plugin.as_ref().ok_or(PluginError::NotFound)?;
        if !skill.is_project() {
            let root = store::dir_in(self.realm);
            let plugin = store::get(&root, &source.id, now_millis())?;
            return Ok((skills_dir(&root, &plugin), plugin));
        }
        let scope = self.scope.ok_or(PluginError::NotFound)?;
        let place = Place::open(self.realm, self.profile_id, scope)?;
        let place = place.ok_or(PluginError::NotFound)?;
        project::get(self.realm, &place, &source.dir, now_millis())
    }

    /// `skill` as it is now; `None` if its plugin is off.
    pub fn skill(&self, skill: &ActiveSkill) -> Result<Option<Candidate>, PluginError> {
        let (skills, plugin) = self.plugin(skill)?;
        if !is_on(&plugin) {
            return Ok(None);
        }
        let prefix = if skill.is_project() {
            PROJECT_PREFIX
        } else {
            ""
        };
        plugin
            .contents
            .skills
            .iter()
            .filter_map(|piece| candidate(&skills, &plugin, piece, prefix))
            .find(|candidate| candidate.skill.skill.id == skill.skill.id)
            .map(Some)
            .ok_or(PluginError::NotFound)
    }

    /// The bytes of the file `path` of `skill` as they are now.
    pub fn file(&self, skill: &ActiveSkill, path: &str) -> Result<Vec<u8>, PluginError> {
        let (_, plugin) = self.plugin(skill)?;
        plugin
            .contents
            .skill_files(&skill.skill.name)
            .into_iter()
            .find(|file| file.path == path)
            .map(|file| file.bytes)
            .ok_or(PluginError::NotFound)
    }
}
