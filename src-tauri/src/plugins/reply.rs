//! The plugins of one reply of the chat, read when it starts.

use std::ops::Deref;
use std::path::Path;

use tauri::{AppHandle, Manager as _};

use super::editor::{Editor, Plugins, blocking};
use super::open_projects::Hold;
use super::runtime::{Installed, ReplyPlugins};
use crate::connectors::manager::Manager;
use crate::skills::SkillError;
use crate::skills::catalog::{self, TeamRead};
use crate::skills::context::ActiveSkill;
use crate::skills::scope::Scope;
use crate::skills::team::TEAM_PREFIX;

/// What a reply can use. The connectors of the chat's project keep running
/// until it is dropped.
#[derive(Default)]
pub struct Reply {
    plugins: ReplyPlugins,
    _running: Option<Hold>,
}

impl Deref for Reply {
    type Target = ReplyPlugins;

    fn deref(&self) -> &ReplyPlugins {
        &self.plugins
    }
}

/// The plugins for a reply in the account of `realm`, with the ones approved
/// in the project `scope` of its chat.
pub async fn open(app: &AppHandle, realm: &Path, profile_id: &str, scope: Option<&Scope>) -> Reply {
    let (Some(manager), Some(plugins)) = (app.try_state::<Manager>(), app.try_state::<Plugins>())
    else {
        return Reply::default();
    };
    let editor = Editor {
        manager: &manager,
        plugins: &plugins,
    };
    // Asking for the realm finishes turning what it had into plugins.
    let active = manager.realm().await.filter(|active| active.dir == realm);
    let mut running = None;
    let project = match scope.filter(|scope| scope.grant_id.is_some()) {
        None => None,
        Some(scope) => {
            let (at, profile, of) = (realm.to_owned(), profile_id.to_owned(), scope.clone());
            let read = move || Installed::project(&at, &profile, &of).unwrap_or_default();
            match &active {
                Some(active) => {
                    let (found, hold) = editor.open_project(active, &scope.project_id, read).await;
                    running = Some(hold);
                    Some(found)
                }
                None => blocking(move || Ok(read())).await.ok(),
            }
        }
    };
    let at = realm.to_owned();
    let app = blocking(move || Ok(Installed::app(&at))).await;
    let app = app.unwrap_or_else(|_| Installed::unavailable());
    Reply {
        plugins: ReplyPlugins::of(&app, project.as_ref()),
        _running: running,
    }
}

/// The skill `id` that the user picked for a message: one of the team, or one
/// of the plugins of the app or of the project `scope`.
pub fn picked(
    realm: &Path,
    profile_id: &str,
    id: &str,
    scope: Option<&Scope>,
) -> Result<ActiveSkill, String> {
    if let Some(id) = id.strip_prefix(TEAM_PREFIX) {
        let project = scope.map(|scope| scope.project_id.as_str());
        let team = TeamRead::of(catalog::team_dir(realm, profile_id).as_deref(), project);
        return team
            .pick(id)
            .ok_or_else(|| SkillError::NotFound.to_string());
    }
    let project = scope.and_then(|scope| Installed::project(realm, profile_id, scope));
    ReplyPlugins::of(&Installed::app(realm), project.as_ref())
        .pick(id)
        .ok_or_else(|| SkillError::NotFound.to_string())
}
