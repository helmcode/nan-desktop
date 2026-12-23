//! Creating, editing and deleting the plugins of the app: the work behind the
//! commands. A change goes to the plugin's folder first, then to the running
//! connectors, and last the credentials that it left without use are deleted.
//!
//! Locks are taken in this order: `editing`, the connector manager's own, the
//! one of the plugins folder. Nothing waits for the network or for the user
//! while holding `editing`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

use super::folder::{Edit, SkillPiece};
use super::manifest::ConnectorSpec;
use super::runtime::connectors_of;
use super::store::{self, ConnectorState, Plugin, SkillState, State, Unreadable};
use super::{PluginError, drafts, migrate};
use crate::connectors::manager::{Manager, RealmRef, SaveRequest, Scope, TestResult};
use crate::connectors::model::{AuthKind, ConnectorDef, ConnectorView};
use crate::connectors::secrets::{self, Secrets};
use crate::connectors::validate::{self, Draft, Invalid};
use crate::skills::store::{FileEntry, is_quarantined};
use crate::skills::{
    BundleFile, SKILL_MD, SkillError, SkillInput, edit as skill, layout, now_millis,
};

/// The plugin a change is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum Owner {
    /// One of the app's.
    App { id: String },
    /// One that is being created.
    Draft { id: String },
}

/// A plugin as its screen shows it. An empty draft has no `base`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub owner: Owner,
    /// What the next change has to say it was made on.
    pub base: Option<String>,
    pub dir: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub connectors: Vec<ConnectorView>,
    pub skills: Vec<SkillView>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillView {
    pub name: String,
    pub title: String,
    pub description: String,
    pub instructions: String,
    pub manual: bool,
    pub files: Vec<FileEntry>,
}

impl From<SkillPiece> for SkillView {
    fn from(piece: SkillPiece) -> Self {
        Self {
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
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Piece {
    Connector { id: String },
    Skill { name: String },
}

/// Serializes the edits, and knows for which realm the drafts are.
#[derive(Default)]
pub struct Plugins {
    editing: Mutex<Option<RealmRef>>,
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
        Owner::Draft { id } => drafts::read(&folder(realm), id, now),
    }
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

/// Put a skill in `edit`. `root` is the folder of the plugin on disk.
fn put_skill(
    edit: &mut Edit,
    state: &mut State,
    root: Option<PathBuf>,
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
        SkillChange::Import(files) => {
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
                if let Some(old) = root.map(|root| root.join(super::folder::SKILLS_DIR).join(own)) {
                    let paths = made.files.iter().map(|file| file.path.clone());
                    let marked: Vec<String> = paths
                        .filter(|path| is_quarantined(&old.join(path)))
                        .collect();
                    edit.mark(&made.name, marked);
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
            for realm in last.iter().chain(&realm) {
                let plugins = folder(realm);
                let _ = blocking(move || {
                    for id in drafts::ids(&plugins) {
                        drafts::remove(&plugins, &id, now_millis())?;
                    }
                    Ok(())
                })
                .await;
                self.sweep(realm).await;
            }
            *last = realm.clone();
        }
        Ok((last, realm.ok_or(PluginError::NotFound)?))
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
        for def in gone.iter().filter(|def| def.auth == AuthKind::Automatic) {
            self.manager.revoke(realm, def).await;
        }
    }

    /// Have the manager run the connectors of `owner` as they are now.
    async fn run(self, realm: &RealmRef, owner: &Owner, plugin: Option<&Plugin>) {
        match owner {
            Owner::App { .. } => self.manager.reload(realm).await,
            Owner::Draft { id } => {
                let connectors = connectors_of(plugin);
                let scope = Scope::Draft(id.clone());
                self.manager.supply(realm, scope, connectors).await;
            }
        }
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
                dir: None,
                name: String::new(),
                description: None,
                enabled: true,
                connectors: Vec::new(),
                skills: Vec::new(),
                created_at: 0,
                updated_at: 0,
            };
        };
        let named = matches!(owner, Owner::App { .. });
        View {
            owner,
            base: Some(contents.hash),
            dir: Some(sidecar.dir),
            name: match named {
                true => contents.manifest.name,
                false => String::new(),
            },
            description: contents.manifest.description,
            enabled: sidecar.state.enabled,
            connectors: self.manager.views(&connectors).await,
            skills: contents.skills.into_iter().map(SkillView::from).collect(),
            created_at: sidecar.state.created_at,
            updated_at: sidecar.state.updated_at,
        }
    }

    /// The app's plugins, by name. One that can no longer be read stops.
    pub async fn list(self) -> Result<Listed, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let plugins = folder(&realm);
        let read = blocking(move || store::list(&plugins, now_millis()));
        let (found, unreadable) = read.await?;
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
        })
    }

    /// The plugin or draft `owner`, which stops if it can no longer be read.
    pub async fn get(self, owner: Owner) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (at, of) = (realm.clone(), owner.clone());
        match blocking(move || read(&at, &of, now_millis())).await {
            Ok(plugin) => Ok(self.view(owner, plugin).await),
            Err(err) => {
                self.run(&realm, &owner, None).await;
                Err(err)
            }
        }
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
        self.settle(realm, &owner, had?, None).await;
        Ok(())
    }

    /// Throw the draft `id` away, with the credentials typed for it.
    pub async fn discard_draft(self, id: &str) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        self.drop_draft(&realm, id).await
    }

    /// Create the plugin that the draft `id` describes. It starts on, and its
    /// connectors go on running.
    pub async fn commit_draft(
        self,
        id: &str,
        name: String,
        description: String,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (plugins, draft) = (folder(&realm), id.to_owned());
        let made =
            blocking(move || drafts::commit(&plugins, &draft, &name, &description, now_millis()));
        let plugin = made.await?;
        let owner = Owner::App { id: id.to_owned() };
        self.run(&realm, &owner, None).await;
        // The plugin exists: a draft that stays is removed the next time.
        let (plugins, draft) = (folder(&realm), id.to_owned());
        let _ = blocking(move || drafts::remove(&plugins, &draft, now_millis())).await;
        let draft = Owner::Draft { id: id.to_owned() };
        self.run(&realm, &draft, None).await;
        self.sweep(&realm).await;
        Ok(self.view(owner, Some(plugin)).await)
    }

    /// Change the name and the description.
    pub async fn describe(
        self,
        id: String,
        base: String,
        name: String,
        description: String,
    ) -> Result<View, PluginError> {
        let (_editing, realm) = self.begin().await?;
        let owner = Owner::App { id };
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
        let of = owner.clone();
        let written = blocking(move || {
            let now = now_millis();
            let plugins = match &of {
                Owner::App { .. } => folder(&realm),
                Owner::Draft { id } => drafts::dir_of(&folder(&realm), id)?,
            };
            let root = read(&realm, &of, now)?.map(|plugin| plugins.join(plugin.sidecar.dir));
            let change =
                |edit: &mut Edit, state: &mut State| put_skill(edit, state, root, change, now);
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
    pub async fn set_enabled(self, id: String, enabled: bool) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        let plugins = folder(&realm);
        blocking(move || store::update_state(&plugins, &id, |state| state.enabled = enabled))
            .await?;
        self.manager.reload(&realm).await;
        Ok(())
    }

    /// Delete a plugin, readable or not. Its connectors stop and their
    /// credentials go first: if the vault refuses, the plugin stays.
    pub async fn delete(self, id: String) -> Result<(), PluginError> {
        let (_editing, realm) = self.begin().await?;
        let (plugins, of) = (folder(&realm), id.clone());
        let had = blocking(move || store::connectors_of(&plugins, &of)).await?;
        let ids: Vec<String> = had.iter().map(|def| def.id.clone()).collect();
        self.manager.stop(&realm, &ids).await;
        let done = self.erase(&realm, id, had).await;
        // What is still there goes on.
        self.manager.reload(&realm).await;
        self.sweep(&realm).await;
        done
    }

    /// Delete the plugin with the credentials of the connectors `had`.
    async fn erase(
        self,
        realm: &RealmRef,
        id: String,
        had: Vec<ConnectorDef>,
    ) -> Result<(), PluginError> {
        let (at, plugins) = (realm.dir.clone(), folder(realm));
        if had.is_empty() {
            return blocking(move || {
                store::delete_with(&plugins, &id, |_| migrate::delete_original(&at, &id))
            })
            .await;
        }
        let delete = move |secrets: &Secrets<'_>| {
            store::delete_with(&plugins, &id, |defs| {
                let forgotten = secrets.delete_every(defs);
                forgotten.map_err(|_| PluginError::Vault)?;
                // Without its credentials the plugin goes in any case.
                let _ = migrate::delete_original(&at, &id);
                Ok(())
            })
        };
        let done = self.manager.delete_credentials(realm, &had, delete).await;
        done.map_err(|_| PluginError::Vault)?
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
