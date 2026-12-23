//! Creating, editing and deleting plugins, of the app and of a project, and
//! approving a project's: the work behind the commands. A change goes to the
//! plugin's folder first, then to the running connectors, and last the
//! credentials that it left without use are deleted.
//!
//! Locks are taken in this order: `editing`, the connector manager's own, the
//! one of the plugins folder. Nothing waits for the network or for the user
//! while holding `editing`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

use super::diff::{self, Review};
use super::export::{self, Archive};
use super::folder::{Edit, SKILLS_DIR, SkillPiece, split_skill_path};
use super::import::{self, Imports, Preview, Session};
use super::manifest::ConnectorSpec;
use super::migrate::{self, Failed};
use super::open_projects::{Hold, OpenProjects};
use super::project::{self, Found, Origin, Place, Refused, Status};
use super::runtime::{Installed, connectors_of};
use super::start::Start;
use super::store::{self, ConnectorState, Plugin, SkillState, State, Unreadable};
use super::{PluginError, drafts};
use crate::connectors::manager::{Manager, RealmRef, SaveRequest, Scope, TestResult};
use crate::connectors::model::{AuthKind, ConnectorDef, ConnectorView};
use crate::connectors::secrets::{self, Secrets};
use crate::connectors::validate::{self, Draft, Invalid};
use crate::skills::context::PROJECT_PREFIX;
use crate::skills::store::{FileEntry, Quarantine, is_quarantined, quarantined_paths};
use crate::skills::{
    BundleFile, SKILL_MD, SkillError, SkillInput, edit as skill, layout, now_millis,
};

/// The plugin a change is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum Owner {
    /// One of the app's.
    App { id: String },
    /// One of a project's, by its folder name.
    Project { project: String, dir: String },
    /// One that is being created.
    Draft { id: String },
}

impl Owner {
    /// Of `plugin`, which is in `project` or in the app.
    fn of(project: Option<String>, plugin: &Plugin) -> Self {
        match project {
            Some(project) => Self::Project {
                project,
                dir: plugin.sidecar.dir.clone(),
            },
            None => Self::App {
                id: plugin.sidecar.id.clone(),
            },
        }
    }
}

/// A plugin as its screen shows it. An empty draft has no `base`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub owner: Owner,
    /// What the next change has to say it was made on.
    pub base: Option<String>,
    /// The name of its folder.
    pub folder: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    /// Only [`Status::Approved`] ones work. The app's own always are.
    pub approval: Status,
    /// It is in the folder that older versions read, until it is edited.
    pub legacy: bool,
    pub connectors: Vec<ConnectorView>,
    pub skills: Vec<SkillView>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillView {
    /// What a chat picks it by. One of a plugin that is not in use may have none.
    pub id: Option<String>,
    pub name: String,
    pub title: String,
    pub description: String,
    pub instructions: String,
    pub manual: bool,
    pub files: Vec<FileEntry>,
}

impl SkillView {
    fn new(piece: SkillPiece, id: Option<String>) -> Self {
        Self {
            id,
            name: piece.name,
            title: piece.title,
            description: piece.description,
            instructions: piece.instructions,
            manual: piece.manual,
            files: piece.files,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listed {
    pub plugins: Vec<View>,
    pub unreadable: Vec<Unreadable>,
    /// The connectors and skills of older versions that are not plugins yet.
    pub failed: Vec<Failed>,
    /// Whether some of the plugins were connectors and skills of older versions.
    pub migrated: bool,
}

/// The plugins of one project, approved or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InProject {
    pub project: String,
    pub plugins: Vec<View>,
    pub unreadable: Vec<Refused>,
    /// Why its folder could not be read at all.
    pub error: Option<PluginError>,
}

/// What came of adding or editing a connector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ConnectorSaved {
    Saved {
        id: String,
        test: TestResult,
        plugin: Box<View>,
    },
    Invalid {
        errors: Vec<Invalid>,
    },
    /// The test did not connect; nothing was stored.
    NotSaved {
        test: TestResult,
    },
}

/// A skill to put in a plugin.
pub enum SkillChange {
    /// What the form says. `name` is set when editing.
    Form {
        name: Option<String>,
        input: SkillInput,
        /// `(file name, bytes)`.
        added: Vec<(String, Vec<u8>)>,
        /// Paths relative to the skill.
        removed: Vec<String>,
    },
    /// The files of a folder or a zip.
    Import(Vec<BundleFile>),
    /// The files of a card in a chat of the account whose realm folder is
    /// `realm`: only for its plugins.
    Offered {
        realm: PathBuf,
        files: Vec<BundleFile>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Piece {
    Connector { id: String },
    Skill { name: String },
}

/// A reviewed plugin to install.
#[derive(Debug, Deserialize)]
pub struct Import {
    /// Of the [`Preview`].
    pub id: String,
    pub name: String,
    pub description: String,
    /// When to use each skill that does not say, by name.
    #[serde(default)]
    pub when: BTreeMap<String, String>,
    /// `None` for the whole app.
    pub project: Option<String>,
}

#[derive(Default)]
pub struct Plugins {
    /// Serializes the edits, and knows for which realm the drafts are.
    editing: Mutex<Option<RealmRef>>,
    pub(crate) start: Start,
    open: Arc<OpenProjects>,
    pub(super) imports: Imports,
}

impl Plugins {
    /// Forget what the account that leaves was importing.
    pub fn forget_imports(&self) {
        self.imports.clear();
    }
}

#[derive(Clone, Copy)]
pub struct Editor<'a> {
    pub manager: &'a Manager,
    pub plugins: &'a Plugins,
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PluginError> + Send + 'static,
) -> Result<T, PluginError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| PluginError::Io)?
}

fn folder(realm: &RealmRef) -> PathBuf {
    store::dir_in(&realm.dir)
}

fn read(realm: &RealmRef, owner: &Owner, now: i64) -> Result<Option<Plugin>, PluginError> {
    match owner {
        Owner::App { id } => store::get(&folder(realm), id, now).map(Some),
        Owner::Project { project, dir } => {
            let place = Place::of(&realm.dir, project)?;
            project::own(&realm.dir, &place, dir, now).map(|(_, plugin)| Some(plugin))
        }
        Owner::Draft { id } => drafts::read(&folder(realm), id, now),
    }
}

/// The plugin `owner`, which is not a draft, in its version `base`.
fn installed(realm: &RealmRef, owner: &Owner, base: &str, now: i64) -> Result<Plugin, PluginError> {
    if matches!(owner, Owner::Draft { .. }) {
        return Err(PluginError::NotFound);
    }
    let plugin = read(realm, owner, now)?.ok_or(PluginError::NotFound)?;
    match plugin.contents.hash == base {
        true => Ok(plugin),
        false => Err(PluginError::Stale),
    }
}

/// A plugin to show, with whether it is approved and is in `.nan/skills`.
type Shown = (Status, bool, Plugin);

fn shown(found: Found, place: &Place, now: i64) -> Shown {
    let legacy = found.origin == Origin::Skills;
    (found.status, legacy, found.into_plugin(place, now))
}

/// The folder that has the skills of `owner`, if it is not empty.
fn skills_dir(realm: &RealmRef, owner: &Owner, now: i64) -> Result<Option<PathBuf>, PluginError> {
    let plugins = match owner {
        Owner::App { .. } => folder(realm),
        Owner::Project { project, dir } => {
            let place = Place::of(&realm.dir, project)?;
            return project::own(&realm.dir, &place, dir, now).map(|(skills, _)| Some(skills));
        }
        Owner::Draft { id } => drafts::dir_of(&folder(realm), id)?,
    };
    let plugin = read(realm, owner, now)?;
    Ok(plugin.map(|plugin| plugins.join(plugin.sidecar.dir).join(SKILLS_DIR)))
}

/// Edit the plugin of `owner` as it was at `base`, or put the first piece in
/// an empty draft. Returns the connectors it had before too.
fn edit(
    realm: &RealmRef,
    owner: &Owner,
    base: Option<&str>,
    now: i64,
    change: impl FnOnce(&mut Edit, &mut State) -> Result<(), PluginError>,
    secure: impl FnOnce() -> Result<(), PluginError>,
) -> Result<(Vec<ConnectorDef>, Plugin), PluginError> {
    let plugins = folder(realm);
    let (dir, id) = match owner {
        Owner::App { id } => (plugins, id),
        Owner::Project { project, dir } => {
            let place = Place::of(&realm.dir, project)?;
            let base = base.ok_or(PluginError::Stale)?;
            return project::update(&realm.dir, &place, dir, base, now, change, secure);
        }
        Owner::Draft { id } => {
            if base.is_none() {
                return match drafts::read(&plugins, id, now)? {
                    Some(_) => Err(PluginError::Stale),
                    None => drafts::start(&plugins, id, now, change, secure)
                        .map(|plugin| (Vec::new(), plugin)),
                };
            }
            (drafts::dir_of(&plugins, id)?, id)
        }
    };
    let base = base.ok_or(PluginError::Stale)?;
    let updated = store::update(&dir, id, base, now, change, |_, _| secure())?;
    Ok((updated.before.sidecar.state.defs(), updated.after))
}

/// Put a skill in `edit`. `skills` is the folder on disk of the ones it has.
fn put_skill(
    edit: &mut Edit,
    state: &mut State,
    skills: Option<PathBuf>,
    change: SkillChange,
    now: i64,
) -> Result<(), PluginError> {
    let names = |except: Option<&str>| -> Vec<String> {
        let names = state.skills.keys();
        names
            .filter(|name| Some(name.as_str()) != except)
            .cloned()
            .collect()
    };
    match change {
        SkillChange::Import(files) | SkillChange::Offered { files, .. } => {
            let made =
                skill::from_import(files, &names(None)).map_err(|error| failed("", error))?;
            let paths: Vec<String> = made.files.iter().map(|file| file.path.clone()).collect();
            edit.set_skill(&made.name, made.files);
            edit.mark(&made.name, paths);
        }
        SkillChange::Form {
            name,
            input,
            added,
            removed,
        } => {
            let own = name.as_deref();
            let report = |error| failed(own.unwrap_or(&input.title), error);
            let current = own
                .map(|name| {
                    let mut files = edit.skill(name);
                    files.retain(|file| file.path == SKILL_MD || !removed.contains(&file.path));
                    match files.is_empty() {
                        true => Err(PluginError::NotFound),
                        false => Ok((name, files)),
                    }
                })
                .transpose()?;
            let mut made = skill::from_form(&input, current, &names(own)).map_err(report)?;
            skill::add_files(&mut made.files, added, layout::folder_for).map_err(report)?;
            if let Some(own) = own.filter(|own| *own != made.name) {
                // Only the files that stay in their folder keep their mark.
                if let Some(old) = skills.map(|skills| skills.join(own)) {
                    let paths = made.files.iter().map(|file| file.path.as_str());
                    edit.mark(&made.name, quarantined_paths(&old, paths));
                }
                edit.remove_skill(own);
            }
            let state_of = own.and_then(|own| state.skills.remove(own));
            let state_of = SkillState {
                updated_at: now,
                ..state_of.unwrap_or_else(|| SkillState::new(now))
            };
            state.skills.insert(made.name.clone(), state_of);
            edit.set_skill(&made.name, made.files);
        }
    }
    Ok(())
}

fn failed(name: &str, error: SkillError) -> PluginError {
    PluginError::Skill {
        name: name.to_owned(),
        error,
    }
}

/// Whether `draft` brings a credential, not only settings.
fn types_secret(draft: &Draft) -> bool {
    match draft.auth {
        AuthKind::None => false,
        AuthKind::Bearer => validate::filled(&draft.bearer).is_some(),
        AuthKind::Headers => draft
            .headers
            .iter()
            .any(|header| validate::filled(&header.value).is_some()),
        AuthKind::Automatic => validate::filled(&draft.oauth_client_secret).is_some(),
    }
}

/// The connector that `draft` edits, if it edits one, and the others.
fn editing(
    plugin: Option<&Plugin>,
    draft: &Draft,
) -> Result<(Option<ConnectorDef>, Vec<ConnectorDef>), PluginError> {
    let defs = plugin.map_or_else(Vec::new, |plugin| plugin.sidecar.state.defs());
    let (own, others): (Vec<_>, Vec<_>) = defs
        .into_iter()
        .partition(|def| Some(&def.id) == draft.id.as_ref());
    match (own.into_iter().next(), &draft.id) {
        (None, Some(_)) => Err(PluginError::NotFound),
        (own, _) => Ok((own, others)),
    }
}

impl<'a> Editor<'a> {
    /// Wait for the other edits and make sure the active realm has no drafts
    /// of an earlier session: nobody can see them, and they hold credentials.
    async fn begin(self) -> Result<(MutexGuard<'a, Option<RealmRef>>, RealmRef), PluginError> {
        let mut last = self.plugins.editing.lock().await;
        let realm = self.manager.realm().await;
        if *last != realm {
            let active = &realm;
            for realm in last.iter().chain(active) {
                let plugins = folder(realm);
                let _ = blocking(move || {
                    for id in drafts::ids(&plugins) {
                        drafts::remove(&plugins, &id, now_millis())?;
                    }
                    Ok(())
                })
                .await;
                // Only the account that is active says where its projects are.
                if active.as_ref() == Some(realm) {
                    self.forget_unseen(realm).await;
                }
                self.sweep(realm).await;
            }
            let of = realm.as_ref().map(|realm| realm.dir.as_path());
            self.plugins.imports.keep_only(of);
            *last = realm.clone();
        }
        Ok((last, realm.ok_or(PluginError::NotFound)?))
    }

    /// Forget the project plugins of `realm` that are gone for a long time.
    async fn forget_unseen(self, realm: &RealmRef) {
        let at = realm.dir.clone();
        let Ok(places) = blocking(move || Place::all(&at)).await else {
            return;
        };
        // The places are the ones of the account that was active meanwhile.
        if self.manager.realm().await.as_ref() == Some(realm) {
            let at = realm.dir.clone();
            let work = move || project::forget_unseen(&at, &places, now_millis());
            let _ = blocking(work).await;
        }
    }

    /// Get the plugins of the active realm ready.
    pub async fn open_realm(self) {
        let _ = self.begin().await;
    }

    /// Run disk work that needs the vault too.
    async fn with_vault<T: Send + 'static>(
        self,
        realm: &RealmRef,
        work: impl FnOnce(&Secrets<'_>) -> Result<T, PluginError> + Send + 'static,
    ) -> Result<T, PluginError> {
        let done = self
            .manager
            .with_secrets(realm, move |secrets| Ok(work(secrets)));
        done.await.map_err(|_| PluginError::Vault)?
    }

    /// Delete the credentials that no plugin uses. What fails is tried again
    /// the next time.
    async fn sweep(self, realm: &RealmRef) {
        let plugins = folder(realm);
        if !store::has_notes(&plugins) {
            return;
        }
        let _ = self
            .with_vault(realm, move |secrets| {
                store::sweep(&plugins, |def| {
                    secrets.delete_all(def).map_err(|_| PluginError::Vault)
                })
            })
            .await;
    }

    /// Revoke the tokens of the connectors `gone`, before they are deleted.
    async fn revoke(self, realm: &RealmRef, gone: &[ConnectorDef]) {
        for def in gone {
            self.manager.revoke(realm, def).await;
        }
    }

    /// Have the manager run the connectors of `owner` as they are now.
    async fn run(self, realm: &RealmRef, owner: &Owner, plugin: Option<&Plugin>) {
        match owner {
            Owner::App { .. } => self.manager.reload(realm).await,
            Owner::Project { project, dir } => {
                self.plugins.open.let_go(realm, project, dir);
                self.run_project(realm, project).await;
            }
            Owner::Draft { id } => {
                let connectors = connectors_of(plugin);
                let scope = Scope::Draft(id.clone());
                self.manager.supply(realm, scope, connectors).await;
            }
        }
    }

    /// Have the manager run the connectors of the approved plugins of
    /// `project`, as they are now. They stop some time after the last
    /// [`Hold`] is dropped.
    async fn run_project(self, realm: &RealmRef, project: &str) -> Hold {
        let hold = OpenProjects::hold(&self.plugins.open, self.manager, realm, project);
        let open = &self.plugins.open;
        open.refresh(self.manager, realm, project).await;
        hold
    }

    /// Have the manager run the connectors of the plugins of `project` that
    /// `read` finds, and return them. The reply that asks for them has them
    /// until the [`Hold`] is dropped, even if their files change.
    pub(super) async fn open_project(
        self,
        realm: &RealmRef,
        project: &str,
        read: impl FnOnce() -> Installed + Send + 'static,
    ) -> (Installed, Hold) {
        let hold = OpenProjects::hold(&self.plugins.open, self.manager, realm, project);
        // Whoever reads last supplies last.
        let _running = self.plugins.open.running.lock().await;
        let found = blocking(move || Ok(read())).await;
        let found = found.unwrap_or_else(|_| Installed::unavailable());
        self.plugins.open.keep(&hold, &found);
        let open = &self.plugins.open;
        open.supply(self.manager, realm, project, &found).await;
        (found, hold)
    }

    /// Keep the connectors of `projects`, the ones on screen, running.
    pub async fn show_projects(self, projects: Vec<String>) {
        let mut shown = Vec::new();
        if let Some(realm) = self.manager.realm().await {
            for project in projects {
                shown.push(self.run_project(&realm, &project).await);
            }
        }
        self.plugins.open.show(shown);
    }

    /// Forget everything about `project`, which is no longer in the app.
    pub async fn forget_project(self, project: String) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        self.plugins
            .open
            .close(self.manager, &realm, &project)
            .await;
        let at = realm.dir.clone();
        let done = blocking(move || project::forget_project(&at, &project)).await;
        self.sweep(&realm).await;
        done
    }

    /// Finish an edit that left `plugin`, which had the connectors `before`.
    async fn settle(
        self,
        realm: &RealmRef,
        owner: &Owner,
        before: Vec<ConnectorDef>,
        plugin: Option<&Plugin>,
    ) {
        self.run(realm, owner, plugin).await;
        let kept = plugin.map_or_else(Vec::new, |plugin| plugin.sidecar.state.defs());
        let gone: Vec<ConnectorDef> = before
            .into_iter()
            .filter(|def| kept.iter().all(|kept| kept.id != def.id))
            .collect();
        self.revoke(realm, &gone).await;
        if let Owner::Draft { id } = owner {
            let (plugins, id) = (folder(realm), id.clone());
            let _ = blocking(move || drafts::let_go(&plugins, &id, &kept)).await;
        }
        self.sweep(realm).await;
    }

    async fn view(self, owner: Owner, plugin: Option<Plugin>) -> View {
        let connectors = connectors_of(&plugin);
        let Some(Plugin { sidecar, contents }) = plugin else {
            return View {
                owner,
                base: None,
                folder: None,
                name: String::new(),
                description: None,
                enabled: true,
                approval: Status::Approved,
                legacy: false,
                connectors: Vec::new(),
                skills: Vec::new(),
                created_at: 0,
                updated_at: 0,
            };
        };
        let named = !matches!(owner, Owner::Draft { .. });
        let prefix = match owner {
            Owner::Project { .. } => PROJECT_PREFIX,
            Owner::App { .. } | Owner::Draft { .. } => "",
        };
        let skills = contents.skills.into_iter().map(|piece| {
            let state = sidecar.state.skills.get(&piece.name);
            let id = state.map(|skill| format!("{prefix}{}", skill.id));
            SkillView::new(piece, id)
        });
        let skills = skills.collect();
        View {
            owner,
            base: Some(contents.hash),
            folder: Some(sidecar.dir),
            name: match named {
                true => contents.manifest.name,
                false => String::new(),
            },
            description: contents.manifest.description,
            enabled: sidecar.state.enabled,
            approval: Status::Approved,
            legacy: false,
            connectors: self.manager.views(&connectors).await,
            skills,
            created_at: sidecar.state.created_at,
            updated_at: sidecar.state.updated_at,
        }
    }

    /// The app's plugins, by name. One that can no longer be read stops.
    pub async fn list(self) -> Result<Listed, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let plugins = folder(&realm);
        let at = realm.dir.clone();
        let read = blocking(move || {
            let (found, unreadable) = store::list(&plugins, now_millis())?;
            Ok((found, unreadable, migrate::any_done(&at)))
        });
        let (found, unreadable, migrated) = read.await?;
        if !unreadable.is_empty() {
            self.manager.reload(&realm).await;
        }
        let mut plugins = Vec::new();
        for plugin in found {
            let id = plugin.sidecar.id.clone();
            plugins.push(self.view(Owner::App { id }, Some(plugin)).await);
        }
        plugins.sort_by_cached_key(|plugin| plugin.name.to_lowercase());
        Ok(Listed {
            plugins,
            unreadable,
            failed: self.plugins.start.failed(&realm.dir),
            migrated,
        })
    }

    /// The plugins of each of `projects` that has a folder. Reading them starts
    /// no connector of a project that is not in use.
    pub async fn in_projects(self, projects: Vec<String>) -> Result<Vec<InProject>, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let mut listed = Vec::new();
        for project in projects {
            let (at, of) = (realm.clone(), project.clone());
            let read = blocking(move || {
                let place = Place::of(&at.dir, &of)?;
                let now = now_millis();
                let (found, unreadable) = project::list(&at.dir, &place, now)?;
                let plugins = found.into_iter().map(|found| shown(found, &place, now));
                Ok((plugins.collect::<Vec<_>>(), unreadable))
            });
            let (found, unreadable, error) = match read.await {
                Ok((found, unreadable)) => (found, unreadable, None),
                Err(err) => (Vec::new(), Vec::new(), Some(err)),
            };
            let open = &self.plugins.open;
            open.refresh(self.manager, &realm, &project).await;
            if error == Some(PluginError::NoFolder) {
                continue;
            }
            let mut plugins = Vec::new();
            for (approval, legacy, plugin) in found {
                let owner = Owner::Project {
                    project: project.clone(),
                    dir: plugin.sidecar.dir.clone(),
                };
                plugins.push(View {
                    approval,
                    legacy,
                    ..self.view(owner, Some(plugin)).await
                });
            }
            listed.push(InProject {
                project,
                plugins,
                unreadable,
                error,
            });
        }
        Ok(listed)
    }

    /// What the person has to see before approving the plugin `dir`.
    pub async fn review(self, project: String, dir: String) -> Result<Review, PluginError> {
        let (_editing, realm) = self.begin().await?;
        blocking(move || {
            let place = Place::of(&realm.dir, &project)?;
            diff::review(&realm.dir, &place, &dir, now_millis())
        })
        .await
    }

    /// Approve the plugin `dir` with the files that `sha256` covers.
    pub async fn approve(
        self,
        project: String,
        dir: String,
        sha256: String,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, name, folder) = (realm.clone(), project.clone(), dir.clone());
        let approved = blocking(move || {
            let place = Place::of(&at.dir, &name)?;
            let before = project::stored_defs(&at.dir, &name, &folder).unwrap_or_default();
            let now = now_millis();
            project::approve(&at.dir, &place, &folder, &sha256, now)?;
            let found = project::inspect(&at.dir, &place, &folder, now)?;
            match shown(found, &place, now) {
                (Status::Approved, legacy, plugin) => Ok((before, legacy, plugin)),
                _ => Err(PluginError::Stale),
            }
        });
        let (before, legacy, plugin) = approved.await?;
        let owner = Owner::Project { project, dir };
        self.settle(&realm, &owner, before, Some(&plugin)).await;
        Ok(View {
            legacy,
            ..self.view(owner, Some(plugin)).await
        })
    }

    /// The plugin or draft `owner`, which stops if it can no longer be read or
    /// has to be reviewed.
    pub async fn get(self, owner: Owner) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, of) = (realm.clone(), owner.clone());
        let found = blocking(move || {
            let now = now_millis();
            let Owner::Project { project, dir } = &of else {
                let plugin = read(&at, &of, now)?;
                return Ok((Status::Approved, false, plugin));
            };
            let place = Place::of(&at.dir, project)?;
            let found = project::inspect(&at.dir, &place, dir, now)?;
            let (approval, legacy, plugin) = shown(found, &place, now);
            Ok((approval, legacy, Some(plugin)))
        });
        let found = found.await;
        if !matches!(found, Ok((Status::Approved, ..))) {
            match &owner {
                // Reading is not a change of the user: replies keep theirs.
                Owner::Project { project, .. } => drop(self.run_project(&realm, project).await),
                _ => self.run(&realm, &owner, None).await,
            }
        }
        let (approval, legacy, plugin) = found?;
        Ok(View {
            approval,
            legacy,
            ..self.view(owner, plugin).await
        })
    }

    /// Open an empty draft, making room for it if there are too many.
    pub async fn open_draft(self) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let plugins = folder(&realm);
        let ids = drafts::ids(&plugins);
        for id in ids.iter().rev().skip(drafts::MAX_DRAFTS - 1) {
            self.drop_draft(&realm, id).await?;
        }
        let id = blocking(move || drafts::open(&plugins)).await?;
        Ok(self.view(Owner::Draft { id }, None).await)
    }

    async fn drop_draft(self, realm: &RealmRef, id: &str) -> Result<(), PluginError> {
        let (plugins, draft) = (folder(realm), id.to_owned());
        let had = blocking(move || drafts::remove(&plugins, &draft, now_millis())).await;
        let owner = Owner::Draft { id: id.to_owned() };
        // Its connectors stop even if its files stay until the next start.
        self.run(realm, &owner, None).await;
        self.revoke(realm, &had?).await;
        self.sweep(realm).await;
        Ok(())
    }

    /// Throw the draft `id` away, with the credentials typed for it.
    pub async fn discard_draft(self, id: &str) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        self.drop_draft(&realm, id).await
    }

    /// Create the plugin that the draft `id` describes. It starts on, and its
    /// connectors go on running. It goes to the folder of `project`, or to the
    /// app without one.
    pub async fn commit_draft(
        self,
        id: &str,
        name: String,
        description: String,
        project: Option<String>,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, draft, into) = (realm.clone(), id.to_owned(), project.clone());
        let made = blocking(move || {
            let plugins = folder(&at);
            let place = into.map(|project| Place::of(&at.dir, &project));
            let place = place.transpose()?;
            let create = |edit: Edit, state: State, marked: Quarantine<'_>| match &place {
                Some(place) => project::create(&at.dir, place, &name, edit, state, marked),
                None => store::create(&plugins, &draft, &name, &[], edit, state, marked),
            };
            drafts::commit(&plugins, &draft, &name, &description, now_millis(), create)
        });
        let plugin = made.await?;
        let owner = Owner::of(project, &plugin);
        self.run(&realm, &owner, None).await;
        // The plugin exists: a draft that stays is removed the next time.
        let (plugins, draft) = (folder(&realm), id.to_owned());
        let _ = blocking(move || drafts::remove(&plugins, &draft, now_millis())).await;
        let draft = Owner::Draft { id: id.to_owned() };
        self.run(&realm, &draft, None).await;
        self.sweep(&realm).await;
        Ok(self.view(owner, Some(plugin)).await)
    }

    /// Read the plugin in `path`, a folder or a zip, to review it. `realm` is
    /// the account it was picked for, in `session`.
    pub(super) async fn review_import(
        self,
        session: Session,
        realm: RealmRef,
        path: PathBuf,
        is_folder: bool,
    ) -> Result<Preview, PluginError> {
        let read = blocking(move || import::read(&path, is_folder)).await?;
        let (_editing, active) = self.begin().await?;
        if active != realm {
            return Err(PluginError::NotFound);
        }
        let (files, folder) = read;
        let imports = &self.plugins.imports;
        imports.review(session, &realm.dir, files, &folder, Instant::now())
    }

    /// Install a plugin that was reviewed, exactly as it was then.
    pub async fn import(self, request: Import) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let Import {
            id,
            name,
            description,
            when,
            project,
        } = request;
        let imports = &self.plugins.imports;
        let edit = imports.take(&realm.dir, &id, &name, &description, &when, Instant::now())?;
        let (at, into) = (realm.clone(), project.clone());
        let made = blocking(move || {
            let name = edit.manifest.name.clone();
            let state = State::new(now_millis());
            let marked = Quarantine::All;
            match into {
                Some(project) => {
                    let place = Place::of(&at.dir, &project)?;
                    project::create(&at.dir, &place, &name, edit, state, marked)
                }
                None => {
                    let id = store::new_id();
                    store::create(&folder(&at), &id, &name, &[], edit, state, marked)
                }
            }
        });
        let plugin = made.await?;
        imports.done(&id);
        let owner = Owner::of(project, &plugin);
        self.run(&realm, &owner, None).await;
        Ok(self.view(owner, Some(plugin)).await)
    }

    /// The plugin `owner`, or its skill `skill`, to save it in a file, if its
    /// files are still those of the version `base`. `realm` is the account it
    /// was asked for.
    pub async fn archive(
        self,
        realm: &RealmRef,
        owner: Owner,
        base: String,
        skill: Option<String>,
    ) -> Result<Archive, PluginError> {
        let (_editing, active) = self.begin().await?;
        if active != *realm {
            return Err(PluginError::NotFound);
        }
        blocking(move || {
            let plugin = installed(&active, &owner, &base, now_millis())?;
            match skill {
                Some(name) => Archive::of_skill(&plugin.contents, &name),
                None => Archive::of_plugin(&plugin.sidecar.dir, &plugin.contents),
            }
        })
        .await
    }

    /// Save what [`Self::archive`] reads where `pick`, given its name and kind,
    /// says. `false` if the user cancels.
    pub async fn export<F, Picked>(
        self,
        realm: &RealmRef,
        owner: Owner,
        base: String,
        skill: Option<String>,
        pick: F,
    ) -> Result<bool, PluginError>
    where
        F: FnOnce(String, &'static str) -> Picked,
        Picked: Future<Output = Result<Option<PathBuf>, PluginError>>,
    {
        let read = || self.archive(realm, owner.clone(), base.clone(), skill.clone());
        let Archive { name, kind, .. } = read().await?;
        let Some(path) = pick(name, kind).await? else {
            return Ok(false);
        };
        // The plugin or the account may have changed while the user chose.
        let archive = read().await?;
        let root = crate::realm::root_of(&realm.dir).to_owned();
        blocking(move || archive.save(&root, &path)).await?;
        Ok(true)
    }

    /// Write the plugin `owner`, whose content hash must still be `base`, in
    /// `project` as a new one: its files, without credentials, switches or
    /// permissions.
    pub async fn copy_to_project(
        self,
        owner: Owner,
        base: String,
        project: String,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, into) = (realm.clone(), project.clone());
        let made = blocking(move || {
            let now = now_millis();
            let plugin = installed(&at, &owner, &base, now)?;
            let contents = export::portable(&plugin.contents)?;
            // What came from someone else stays marked in the copy.
            let skills = skills_dir(&at, &owner, now)?.ok_or(PluginError::NotFound)?;
            let in_skills = |path: &String| {
                split_skill_path(path)
                    .is_some_and(|(name, path)| is_quarantined(&skills.join(name).join(path)))
            };
            let paths = contents.files().iter().map(|file| file.path.clone());
            let marked: Vec<String> = paths.filter(in_skills).collect();
            let place = Place::of(&at.dir, &into)?;
            project::create(
                &at.dir,
                &place,
                &contents.manifest.name,
                contents.edit(),
                State::new(now),
                Quarantine::Paths(&marked),
            )
        });
        let plugin = made.await?;
        let dir = plugin.sidecar.dir.clone();
        let owner = Owner::Project { project, dir };
        self.run(&realm, &owner, None).await;
        Ok(self.view(owner, Some(plugin)).await)
    }

    /// Change the name and the description.
    pub async fn describe(
        self,
        owner: Owner,
        base: String,
        name: String,
        description: String,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let of = owner.clone();
        let written = blocking(move || {
            let change = |edit: &mut Edit, _: &mut State| {
                edit.manifest.describe(&name, Some(&description));
                Ok(())
            };
            edit(&realm, &of, Some(&base), now_millis(), change, || Ok(()))
        });
        let (_, plugin) = written.await?;
        Ok(self.view(owner, Some(plugin)).await)
    }

    /// Add or edit a connector: check it, connect once unless `force`, then
    /// store it. A connector that signs in with other credentials gets a new
    /// id, so the ones in use are intact until the change is written.
    pub async fn save_connector(
        self,
        owner: Owner,
        base: Option<String>,
        SaveRequest { mut draft, force }: SaveRequest,
    ) -> Result<ConnectorSaved, PluginError> {
        let (guard, realm) = self.begin().await?;
        drop(guard);
        let (at, of) = (realm.clone(), owner.clone());
        let plugin = blocking(move || read(&at, &of, now_millis())).await?;
        if plugin.as_ref().map(|plugin| &plugin.contents.hash) != base.as_ref() {
            return Err(PluginError::Stale);
        }
        let (current, others) = editing(plugin.as_ref(), &draft)?;
        if let Err(errors) = validate::validate(&draft, &others, current.as_ref()) {
            return Ok(ConnectorSaved::Invalid { errors });
        }
        let id = current.as_ref().map(|def| def.id.clone());
        let mut def = validate::to_def(&draft, id.unwrap_or_else(store::new_id), current.as_ref());
        let kept = current.as_ref().is_some_and(|current| {
            !types_secret(&draft) && secrets::credentials_kept(&def, current)
        });
        if let Some(previous) = current.clone().filter(|_| !kept) {
            draft = self
                .with_vault(&realm, move |secrets| {
                    let filled = secrets.fill(&mut draft, &previous);
                    filled.map(|()| draft).map_err(|_| PluginError::Vault)
                })
                .await?;
            def = validate::to_def(&draft, store::new_id(), None);
        }

        let test = match force {
            true => TestResult::Skipped,
            false => {
                let keeps_tokens = kept && secrets::tokens_kept(&def, current.as_ref());
                let test = self.manager.test(&realm, &def, &draft, keeps_tokens);
                test.await.map_err(|_| PluginError::Vault)?
            }
        };
        let passes = match &test {
            TestResult::Connected { .. } | TestResult::Skipped => true,
            // It is stored first and authorized after.
            TestResult::NeedsAuthorization => def.auth == AuthKind::Automatic,
            TestResult::Failed { .. } => false,
        };
        if !passes {
            return Ok(ConnectorSaved::NotSaved { test });
        }

        let (_editing, active) = self.begin().await?;
        if active != realm {
            return Err(PluginError::NotFound);
        }
        let moved = current.as_ref().is_some_and(|old| old.url != def.url);
        let unblocks =
            def.auth != AuthKind::None || moved || matches!(test, TestResult::Connected { .. });
        let old = current.map(|def| def.id);
        let (at, of, id) = (realm.clone(), owner.clone(), def.id.clone());
        let written = self.with_vault(&realm, move |secrets| {
            let change = |edit: &mut Edit, state: &mut State| {
                put_connector(edit, state, old.as_deref(), &def, unblocks)
            };
            let secure = || match kept {
                true => Ok(()),
                false => secrets
                    .save(&def, &draft, None)
                    .map_err(|_| PluginError::Vault),
            };
            edit(&at, &of, base.as_deref(), now_millis(), change, secure)
        });
        let (before, plugin) = match written.await {
            Ok(written) => written,
            Err(err) => {
                self.sweep(&realm).await;
                return Err(err);
            }
        };
        self.settle(&realm, &owner, before, Some(&plugin)).await;
        Ok(ConnectorSaved::Saved {
            id,
            test,
            plugin: Box::new(self.view(owner, Some(plugin)).await),
        })
    }

    /// Add or edit a skill.
    pub async fn save_skill(
        self,
        owner: Owner,
        base: Option<String>,
        change: SkillChange,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        if matches!(&change, SkillChange::Offered { realm: of, .. } if *of != realm.dir) {
            return Err(PluginError::NotFound);
        }
        let of = owner.clone();
        let written = blocking(move || {
            let now = now_millis();
            let skills = skills_dir(&realm, &of, now)?;
            let change =
                |edit: &mut Edit, state: &mut State| put_skill(edit, state, skills, change, now);
            edit(&realm, &of, base.as_deref(), now, change, || Ok(()))
        });
        let (_, plugin) = written.await?;
        Ok(self.view(owner, Some(plugin)).await)
    }

    /// Take a piece out. A draft can be left empty; a plugin cannot.
    pub async fn remove_piece(
        self,
        owner: Owner,
        base: String,
        piece: Piece,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, of) = (realm.clone(), owner.clone());
        let written = blocking(move || {
            let now = now_millis();
            if let Owner::Draft { id } = &of
                && let Some(plugin) = read(&at, &of, now)?
                && plugin.contents.manifest.connectors.len() + plugin.contents.skills.len() == 1
            {
                if plugin.contents.hash != base {
                    return Err(PluginError::Stale);
                }
                store::delete(&drafts::dir_of(&folder(&at), id)?, id)?;
                return Ok((plugin.sidecar.state.defs(), None));
            }
            let change = |edit: &mut Edit, state: &mut State| remove(edit, state, &piece);
            edit(&at, &of, Some(&base), now, change, || Ok(()))
                .map(|(before, plugin)| (before, Some(plugin)))
        });
        let (before, plugin) = written.await?;
        self.settle(&realm, &owner, before, plugin.as_ref()).await;
        Ok(self.view(owner, plugin).await)
    }

    /// Turn a plugin on or off, with all its pieces.
    pub async fn set_enabled(self, owner: Owner, enabled: bool) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, of) = (realm.clone(), owner.clone());
        blocking(move || {
            let switch = |state: &mut State| state.enabled = enabled;
            match &of {
                Owner::App { id } => store::update_state(&folder(&at), id, switch).map(drop),
                Owner::Project { project, dir } => {
                    project::update_state(&at.dir, project, dir, switch).map(drop)
                }
                Owner::Draft { .. } => Err(PluginError::NotFound),
            }
        })
        .await?;
        self.run(&realm, &owner, None).await;
        Ok(())
    }

    /// Delete a plugin: readable or not if it is the app's, approved if it is
    /// a project's, and then the one the person saw, with the hash `base`. Its
    /// connectors stop and their credentials go first: if the vault refuses,
    /// the plugin stays.
    pub async fn delete(self, owner: Owner, base: Option<String>) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, of, seen) = (realm.clone(), owner.clone(), base.clone());
        let had = blocking(move || match &of {
            Owner::App { id } => store::stored_defs(&folder(&at), id),
            Owner::Project { .. } => {
                let plugin = read(&at, &of, now_millis())?;
                let plugin = plugin.filter(|plugin| seen.as_ref() == Some(&plugin.contents.hash));
                Ok(plugin.ok_or(PluginError::Stale)?.sidecar.state.defs())
            }
            Owner::Draft { .. } => Err(PluginError::NotFound),
        });
        let had = had.await?;
        let ids: Vec<String> = had.iter().map(|def| def.id.clone()).collect();
        self.manager.stop(&realm, &ids).await;
        let done = self.erase(&realm, &owner, base, had).await;
        // What is still there goes on.
        self.run(&realm, &owner, None).await;
        self.sweep(&realm).await;
        done
    }

    /// Delete the plugin with the credentials of the connectors `had`.
    async fn erase(
        self,
        realm: &RealmRef,
        owner: &Owner,
        base: Option<String>,
        had: Vec<ConnectorDef>,
    ) -> Result<(), PluginError> {
        let (at, of) = (realm.clone(), owner.clone());
        if had.is_empty() {
            return blocking(move || delete(&at, &of, base, |_| Ok(()))).await;
        }
        let work = move |secrets: &Secrets<'_>| {
            delete(&at, &of, base, |defs| {
                let forgotten = secrets.delete_every(defs);
                forgotten.map_err(|_| PluginError::Vault)
            })
        };
        let done = self.manager.delete_credentials(realm, &had, work).await;
        done.map_err(|_| PluginError::Vault)?
    }
}

/// Delete the plugin of `owner` with what `forget` deletes of its connectors:
/// if it refuses, the plugin stays.
fn delete(
    realm: &RealmRef,
    owner: &Owner,
    base: Option<String>,
    forget: impl FnOnce(&[ConnectorDef]) -> Result<(), PluginError>,
) -> Result<(), PluginError> {
    match owner {
        Owner::App { id } => store::delete_with(&folder(realm), id, |defs| {
            if !defs.is_empty() {
                migrate::keep_out(&realm.dir, id)?;
            }
            forget(defs)?;
            match migrate::delete_original(&realm.dir, id) {
                // Without its credentials the plugin goes in any case.
                Err(err) if defs.is_empty() => Err(err),
                _ => Ok(()),
            }
        }),
        Owner::Project { project, dir } => {
            let place = Place::of(&realm.dir, project)?;
            let base = base.ok_or(PluginError::Stale)?;
            project::delete(&realm.dir, &place, dir, &base, now_millis(), forget)
        }
        Owner::Draft { .. } => Err(PluginError::NotFound),
    }
}

/// Put the connector `def` in place of the one with the id `old`, or add it.
fn put_connector(
    edit: &mut Edit,
    state: &mut State,
    old: Option<&str>,
    def: &ConnectorDef,
    unblocks: bool,
) -> Result<(), PluginError> {
    let connectors = &mut edit.manifest.connectors;
    let slug = match old {
        Some(old) => {
            let slug = slug_of(state, old)?;
            connectors
                .get_mut(&slug)
                .ok_or(PluginError::NotFound)?
                .apply(def);
            slug
        }
        None => edit.manifest.add_connector(ConnectorSpec::from_def(def)),
    };
    let spec = edit
        .manifest
        .connectors
        .get(&slug)
        .ok_or(PluginError::NotFound)?;
    let slot = state
        .connectors
        .entry(slug)
        .or_insert_with(|| ConnectorState::new(spec));
    if slot.id != def.id {
        slot.renew(spec);
        slot.id = def.id.clone();
    }
    slot.spec = spec.clone();
    slot.prefs.has_secret = def.oauth.has_secret;
    slot.prefs.auth_blocked &= !unblocks;
    Ok(())
}

fn slug_of(state: &State, id: &str) -> Result<String, PluginError> {
    let mut connectors = state.connectors.iter();
    let found = connectors.find(|(_, state)| state.id == id);
    found
        .map(|(slug, _)| slug.clone())
        .ok_or(PluginError::NotFound)
}

fn remove(edit: &mut Edit, state: &mut State, piece: &Piece) -> Result<(), PluginError> {
    match piece {
        Piece::Connector { id } => {
            let slug = slug_of(state, id)?;
            edit.manifest.connectors.remove(&slug);
        }
        Piece::Skill { name } if state.skills.contains_key(name) => edit.remove_skill(name),
        Piece::Skill { .. } => return Err(PluginError::NotFound),
    }
    Ok(())
}
