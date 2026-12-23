//! The connector manager: the realm's connectors, one supervisor task per
//! enabled connector, and the operations behind the Tauri commands.
//!
//! A supervisor connects in the background, lists the tools, waits for the
//! session to end, for `tools/list_changed` or for "Refresh tools", and
//! reconnects with exponential backoff. Every state change emits
//! `connectors://changed`.
//!
//! The connectors come in sets, one per [`Scope`], and a connector is kept
//! alive while some set has it. The app's set is read through `Deps::load`
//! when the realm changes; [`Manager::supply`] replaces any set. `Deps::save`
//! stores what the manager itself changes.
//!
//! The `writing` lock serializes changes to the connectors. User edits take
//! effect after a successful write. Authentication outcomes apply even when
//! their markers cannot be saved.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use std::future::Future;
use std::pin::Pin;

use rmcp::model::Tool;
use rmcp::service::{Peer, RoleClient};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager as _};
use tokio::sync::{Mutex, MutexGuard, mpsc, watch};

use crate::credentials::{CredError, CredentialStore};
use crate::plugins::editor::Plugins;
use crate::plugins::live;

use super::client::{self, ConnectError, Target};
use super::model::{
    AuthKind, ConnectorDef, ConnectorPrefs, ConnectorView, ConnectorsFile, FailReason, Origin,
    Snapshot, Status, TOOL_WARNING_LIMIT, ToolInfo, ToolView,
};
use super::oauth;
use super::secrets::{self, Credentials, Secrets};
use super::store;
use super::validate::{self, Draft, Invalid};

/// Emitted to the main window whenever the snapshot may have changed.
pub const CHANGED_EVENT: &str = "connectors://changed";
/// Longest any `tools/list` may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
const NOT_FOUND: &str = "This connector no longer exists.";
const SIGNED_OUT: &str = "Sign in to manage connectors.";

/// The realm the manager works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealmRef {
    /// Realm folder name; scopes the vault accounts.
    pub hash: String,
    pub dir: PathBuf,
}

/// Reconnect timing.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub initial: Duration,
    pub max: Duration,
    /// Consecutive failures before the card shows the error (retries go on).
    pub error_after: u32,
}

impl Backoff {
    pub const DEFAULT: Self = Self {
        initial: Duration::from_secs(1),
        max: Duration::from_secs(60),
        error_after: 3,
    };

    /// Wait before retry number `failures` (1-based): doubling, capped.
    fn delay(&self, failures: u32) -> Duration {
        let exponent = failures.saturating_sub(1).min(16);
        self.initial.saturating_mul(1 << exponent).min(self.max)
    }
}

type VaultFn = Box<dyn Fn() -> Result<&'static dyn CredentialStore, CredError> + Send + Sync>;
type RealmFn = Box<dyn Fn() -> Option<RealmRef> + Send + Sync>;
type LoadFn = Box<dyn Fn(&RealmRef) -> ConnectorsFile + Send + Sync>;
type MigrateFn = Box<dyn Fn(&RealmRef, ConnectorsFile) -> ConnectorsFile + Send + Sync>;
type SaveFn = Box<dyn Fn(&RealmRef, &str, &ConnectorsFile) -> Result<(), String> + Send + Sync>;
type NotifyFn = Box<dyn Fn() + Send + Sync>;

/// Who needs a set of connectors running.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// The connectors that are in no plugin (`connectors.json`), while their
    /// realm is active.
    Own,
    /// The plugins of the app, while their realm is active.
    App,
    /// One project, by a key of the caller's choice.
    Project(String),
    /// A plugin being created, by its id.
    Draft(String),
}

/// What the manager needs from the app; tests pass their own.
pub struct Deps {
    /// `None` when the HTTP client could not be built: nothing connects.
    pub http: Option<reqwest::Client>,
    pub vault: VaultFn,
    pub realm: RealmFn,
    /// The connectors of [`Scope::Own`] in a realm.
    pub load: LoadFn,
    /// Turn the connectors of [`Scope::Own`] into plugins, each time a realm
    /// becomes the active one. Returns the ones that stay in that set.
    pub migrate: MigrateFn,
    /// The connectors of [`Scope::App`] in a realm.
    pub load_plugins: LoadFn,
    /// Store connector `id`, of [`Scope::Own`], as it is in the given
    /// connectors, or remove it when it is not there.
    pub save: SaveFn,
    /// Store what the user chose for connector `id` in the plugin that has
    /// it. Fails when no plugin does.
    pub save_in_plugin: SaveFn,
    pub notify: NotifyFn,
    pub backoff: Backoff,
    pub browser: oauth::Browser,
}

/// The Add/Edit dialog's request. `force` is "Save anyway": skip the test.
#[derive(Deserialize)]
pub struct SaveRequest {
    pub draft: Draft,
    #[serde(default)]
    pub force: bool,
}

/// The result of a test connection in the dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TestResult {
    Connected {
        tools: Vec<ToolInfo>,
    },
    NeedsAuthorization,
    Failed {
        reason: FailReason,
    },
    /// "Save anyway": no test ran.
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum SaveOutcome {
    Saved {
        id: String,
        test: TestResult,
    },
    Invalid {
        errors: Vec<Invalid>,
    },
    /// The test did not connect; nothing was stored.
    NotSaved {
        test: TestResult,
    },
}

/// A change from a card or the section header.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    SetEnabled {
        id: String,
        enabled: bool,
    },
    SetTool {
        id: String,
        tool: String,
        enabled: bool,
    },
    Reconnect {
        id: String,
    },
    RefreshTools {
        id: String,
    },
    SignOut {
        id: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Inner>,
}

struct Inner {
    deps: Deps,
    state: Mutex<State>,
    /// Held while the realm or its connectors change.
    writing: Mutex<()>,
}

#[derive(Default)]
struct State {
    realm: Option<RealmRef>,
    /// The connectors of every set.
    file: ConnectorsFile,
    /// The connector ids of each set.
    sets: BTreeMap<Scope, BTreeSet<String>>,
    live: HashMap<String, Live>,
    /// The `stop` of the supervisors that were turned off, by connector: they
    /// last while a call has it.
    draining: Vec<(String, Weak<watch::Sender<()>>)>,
    /// The tools each connector listed last, to show them while it is off.
    listed: HashMap<String, Vec<Tool>>,
    next_generation: u64,
    authorizations: authorize::Authorizations,
}

impl State {
    /// Whether connector `id` is only in plugins.
    fn in_plugin(&self, id: &str) -> bool {
        let has = |set: &BTreeSet<String>| set.contains(id);
        self.sets.values().any(has) && !self.sets.get(&Scope::Own).is_some_and(has)
    }

    /// The connectors of [`Scope::Own`].
    fn own(&self) -> ConnectorsFile {
        let mut file = self.file.clone();
        file.connectors.retain(|def| !self.in_plugin(&def.id));
        file.prefs.retain(|id, _| !self.in_plugin(id));
        file
    }

    fn forget(&mut self, id: &str) {
        self.file.connectors.retain(|def| def.id != id);
        self.file.prefs.remove(id);
        self.cut(id);
        self.listed.remove(id);
        self.authorizations.cancel(id);
    }

    /// Stop every supervisor of `id`, with the calls they have.
    fn cut(&mut self, id: &str) {
        self.cut_live(id);
        self.draining.retain(|(of, stop)| {
            if of == id
                && let Some(stop) = stop.upgrade()
            {
                let _ = stop.send(());
            }
            of != id
        });
    }

    /// Stop the supervisor of `id` that is on, with the calls it has.
    fn cut_live(&mut self, id: &str) {
        if let Some(live) = self.live.remove(id) {
            let _ = live.stop.send(());
        }
    }

    /// Stop the supervisor of `id` once the calls it has are answered. There
    /// are no new ones.
    fn turn_off(&mut self, id: &str) {
        self.draining.retain(|(_, stop)| stop.strong_count() > 0);
        if let Some(live) = self.live.remove(id) {
            let stop = Arc::downgrade(&live.stop);
            self.draining.push((id.to_owned(), stop));
        }
    }

    /// Stop everything of the account and forget it.
    fn leave(&mut self) {
        let draining = self.draining.iter().filter_map(|(_, stop)| stop.upgrade());
        for stop in self
            .live
            .values()
            .map(|live| Arc::clone(&live.stop))
            .chain(draining)
        {
            let _ = stop.send(());
        }
        *self = Self {
            next_generation: self.next_generation,
            ..Self::default()
        };
    }
}

/// A running supervisor. It stops when `stop` sends, or when nobody has it:
/// each call in flight keeps one.
struct Live {
    generation: u64,
    status: Status,
    tools: Vec<Tool>,
    /// The connected session, for tool calls.
    peer: Option<Peer<RoleClient>>,
    /// Asks the supervisor to list the tools again.
    refresh: mpsc::UnboundedSender<()>,
    stop: Arc<watch::Sender<()>>,
}

/// How a session ended.
enum SessionEnd {
    /// The supervisor was stopped or replaced.
    Stopped,
    /// The connection dropped after the session was connected.
    Lost,
    /// Connecting or listing the tools failed.
    Failed(ConnectError),
}

impl Manager {
    pub fn new(deps: Deps) -> Self {
        Self {
            inner: Arc::new(Inner {
                deps,
                state: Mutex::new(State::default()),
                writing: Mutex::new(()),
            }),
        }
    }

    /// Follow the active realm: on a change, stop every session, load the
    /// new realm's connectors and start the enabled ones. Cheap when the
    /// realm is unchanged.
    pub async fn sync(&self) {
        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
    }

    /// Replace the connectors of `scope`: start the ones that are on and not
    /// running or whose definition changed, and stop the ones that no set
    /// has or that are off. The others keep their session. A connector that
    /// goes to another server or signs in another way needs a new id.
    /// Ignored when `realm` is no longer the active one.
    pub async fn supply(&self, realm: &RealmRef, scope: Scope, connectors: ConnectorsFile) {
        self.supply_keeping(realm, scope, connectors, &[]).await;
    }

    /// Like [`Manager::supply`], and the connectors `kept` that `scope` has and
    /// are not in `connectors` stay as they are now.
    pub async fn supply_keeping(
        &self,
        realm: &RealmRef,
        scope: Scope,
        mut connectors: ConnectorsFile,
        kept: &[String],
    ) {
        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
        let mut state = self.inner.state.lock().await;
        if state.realm.as_ref() != Some(realm) {
            return;
        }
        let has = |id: &String| state.sets.get(&scope).is_some_and(|set| set.contains(id));
        for id in kept.iter().filter(|id| has(id)) {
            let def = state.file.connectors.iter().find(|def| def.id == *id);
            if let Some(def) = def
                && connectors.connectors.iter().all(|new| new.id != *id)
            {
                let prefs = state.file.prefs.get(id).cloned().unwrap_or_default();
                connectors.connectors.push(def.clone());
                connectors.prefs.insert(id.clone(), prefs);
            }
        }
        let changed = self.inner.apply(&mut state, scope, connectors);
        drop(state);
        if changed {
            (self.inner.deps.notify)();
        }
    }

    /// Read the connectors of [`Scope::App`] again, after a change made in
    /// their files. Ignored when `realm` is no longer the active one.
    pub async fn reload(&self, realm: &RealmRef) {
        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
        let (inner, read) = (Arc::clone(&self.inner), realm.clone());
        let load = tauri::async_runtime::spawn_blocking(move || (inner.deps.load_plugins)(&read));
        let Ok(file) = load.await else { return };
        let mut state = self.inner.state.lock().await;
        if state.realm.as_ref() != Some(realm) {
            return;
        }
        let changed = self.inner.apply(&mut state, Scope::App, file);
        drop(state);
        if changed {
            (self.inner.deps.notify)();
        }
    }

    /// End the sessions and the authorizations of the connectors `ids` and
    /// forget them until their set is read again.
    pub async fn stop(&self, realm: &RealmRef, ids: &[String]) {
        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
        let mut state = self.inner.state.lock().await;
        if state.realm.as_ref() != Some(realm) {
            return;
        }
        for id in ids {
            state.sets.values_mut().for_each(|set| {
                set.remove(id);
            });
            state.forget(id);
        }
    }

    /// The active realm, if someone is signed in.
    pub async fn realm(&self) -> Option<RealmRef> {
        self.sync().await;
        self.inner.state.lock().await.realm.clone()
    }

    /// Run work that needs the vault off the async runtime. Fails without
    /// running it if the vault does not open.
    pub async fn with_secrets<T, F>(&self, realm: &RealmRef, work: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&Secrets<'_>) -> Result<T, CredError> + Send + 'static,
    {
        self.inner.vault_task(realm, work).await
    }

    /// Ask the authorization server to revoke the tokens of `def`, which are
    /// about to be deleted. Best effort.
    pub async fn revoke(&self, realm: &RealmRef, def: &ConnectorDef) {
        self.inner.revoke(realm, def).await;
    }

    /// Run `delete`, which deletes the credentials of `gone`, and then revoke
    /// their tokens, best effort: if it fails, what the vault keeps is valid.
    pub async fn delete_credentials<E: Send + 'static>(
        &self,
        realm: &RealmRef,
        gone: &[ConnectorDef],
        delete: impl FnOnce(&Secrets<'_>) -> Result<(), E> + Send + 'static,
    ) -> Result<Result<(), E>, String> {
        let mut revocations = Vec::new();
        for def in gone {
            revocations.extend(self.inner.revocation(realm, def).await);
        }
        let work = move |secrets: &Secrets<'_>| Ok(delete(secrets));
        let done = self.inner.vault_task(realm, work).await?;
        if done.is_ok()
            && let Some(http) = &self.inner.deps.http
        {
            for revocation in revocations {
                revocation.send(http).await;
            }
        }
        Ok(done)
    }

    /// Connect once to `def` with what `draft` types and, for the rest, what
    /// is stored for its id. `keeps_tokens` also tries its OAuth tokens.
    pub async fn test(
        &self,
        realm: &RealmRef,
        def: &ConnectorDef,
        draft: &Draft,
        keeps_tokens: bool,
    ) -> Result<TestResult, String> {
        let (test_def, test_draft) = (def.clone(), draft.clone());
        let credentials = self
            .inner
            .vault_task(realm, move |secrets| {
                secrets.credentials(&test_def, Some(&test_draft))
            })
            .await?;
        let login = keeps_tokens.then(|| self.inner.login(realm, def)).flatten();
        Ok(match credentials {
            Some(credentials) => self.inner.test_connection(def, credentials, login).await,
            None => TestResult::Failed {
                reason: FailReason::MissingCredentials,
            },
        })
    }

    /// The connectors of `connectors.json`. The ones of a plugin are shown
    /// with it: see [`Self::views`].
    pub async fn snapshot(&self) -> Snapshot {
        let state = self.inner.state.lock().await;
        snapshot_of(&state, &state.own())
    }

    /// How the connectors of `file` are doing, whichever set they are in.
    pub async fn views(&self, file: &ConnectorsFile) -> Vec<ConnectorView> {
        let state = self.inner.state.lock().await;
        let views = file.connectors.iter();
        views.map(|def| view_of(&state, file, def)).collect()
    }

    /// Add or edit a connector from the dialog. A new connector starts on.
    pub async fn save(&self, request: SaveRequest) -> Result<SaveOutcome, String> {
        self.sync().await;
        let SaveRequest { draft, force } = request;
        let (realm, current, others) = {
            let state = self.inner.state.lock().await;
            let realm = state.realm.clone().ok_or(SIGNED_OUT)?;
            let (current, others) = editing(&state.own(), &draft)?;
            (realm, current, others)
        };
        if let Err(errors) = validate::validate(&draft, &others, current.as_ref()) {
            return Ok(SaveOutcome::Invalid { errors });
        }
        let id = current
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_else(store::new_id);
        let def = validate::to_def(&draft, id.clone(), current.as_ref());

        let test = if force {
            TestResult::Skipped
        } else {
            let keeps_tokens = secrets::tokens_kept(&def, current.as_ref());
            let test = self.test(&realm, &def, &draft, keeps_tokens).await?;
            // An automatic connector is saved first and authorized after.
            let authorize_next =
                def.auth == AuthKind::Automatic && test == TestResult::NeedsAuthorization;
            if !matches!(test, TestResult::Connected { .. }) && !authorize_next {
                return Ok(SaveOutcome::NotSaved { test });
            }
            test
        };

        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
        let (mut next, own) = {
            let state = self.inner.state.lock().await;
            if state.realm.as_ref() != Some(&realm) {
                return Err(SIGNED_OUT.into());
            }
            (state.file.clone(), state.own())
        };
        let (current, others) = editing(&own, &draft)?;
        if let Err(errors) = validate::validate(&draft, &others, current.as_ref()) {
            return Ok(SaveOutcome::Invalid { errors });
        }
        match next.connectors.iter_mut().find(|c| c.id == id) {
            Some(slot) => *slot = def.clone(),
            None => next.connectors.push(def.clone()),
        }
        let prefs = next
            .prefs
            .entry(def.id.clone())
            .or_insert_with(|| ConnectorPrefs {
                enabled: true,
                ..ConnectorPrefs::default()
            });
        prefs.pending_setup =
            (current.is_none() || prefs.pending_setup) && test == TestResult::NeedsAuthorization;
        if def.auth != AuthKind::None
            || matches!(test, TestResult::Connected { .. })
            || current.as_ref().is_some_and(|old| old.url != def.url)
        {
            prefs.auth_blocked = false;
        }
        let enabled = prefs.enabled;

        let (stored_def, stored_draft, previous) = (def.clone(), draft, current.clone());
        let stored = self
            .inner
            .vault_task(&realm, move |secrets| {
                secrets.save(&stored_def, &stored_draft, previous.as_ref())
            })
            .await;
        stored?;
        let mut state = match self.inner.commit(&realm, &id, next).await {
            Ok(state) => state,
            Err(error) => {
                // The vault may already hold the new secrets while the file
                // keeps the old definition, so neither set is trusted: both
                // are deleted and the card asks for them again.
                let (written, stored) = (def.clone(), current.clone());
                let _ = self
                    .inner
                    .vault_task(&realm, move |secrets| {
                        secrets.delete_all(&written)?;
                        stored.map_or(Ok(()), |stored| secrets.delete_all(&stored))
                    })
                    .await;
                self.inner.state.lock().await.authorizations.cancel(&id);
                if current.is_some() {
                    let mut state = self.inner.state.lock().await;
                    if is_enabled(&state.file, &id) {
                        self.inner.start(&mut state, &id);
                    }
                    drop(state);
                    (self.inner.deps.notify)();
                }
                return Err(error);
            }
        };
        let (saved, previous) = (def.clone(), current.clone());
        // The generation moves even if deleting the old tokens fails, and
        // tokens stored for another URL are never read for this one.
        let _ = self
            .inner
            .vault_task(&realm, move |secrets| {
                secrets.saved(&saved, previous.as_ref())
            })
            .await;
        state.authorizations.cancel(&id);
        if enabled {
            self.inner.start(&mut state, &id);
        } else {
            state.turn_off(&id);
        }
        drop(state);
        (self.inner.deps.notify)();
        Ok(SaveOutcome::Saved { id, test })
    }

    /// Apply a change from the section and return the new snapshot.
    pub async fn change(&self, change: Change) -> Result<Snapshot, String> {
        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
        let (realm, mut next) = {
            let state = self.inner.state.lock().await;
            // A plugin is turned off and deleted as a whole.
            if let Change::SetEnabled { id, .. } | Change::Delete { id } = &change {
                find_def(&state.own(), id)?;
            }
            (state.realm.clone().ok_or(SIGNED_OUT)?, state.file.clone())
        };
        let mut cleanup = Ok(());
        let state = match change {
            Change::SetEnabled { id, enabled } => {
                let prefs = prefs_mut(&mut next, &id)?;
                if enabled && prefs.auth_blocked {
                    return Ok(self.snapshot().await);
                }
                prefs.enabled = enabled;
                let mut state = self.inner.commit(&realm, &id, next).await?;
                if enabled {
                    self.inner.start(&mut state, &id);
                } else {
                    state.turn_off(&id);
                }
                state
            }
            Change::SetTool { id, tool, enabled } => {
                let prefs = prefs_mut(&mut next, &id)?;
                if enabled {
                    prefs.disabled_tools.remove(&tool);
                } else {
                    prefs.disabled_tools.insert(tool);
                }
                self.inner.commit(&realm, &id, next).await?
            }
            Change::Reconnect { id } => {
                let mut state = self.inner.state.lock().await;
                find_def(&state.file, &id)?;
                if is_enabled(&state.file, &id) {
                    self.inner.start(&mut state, &id);
                }
                state
            }
            Change::RefreshTools { id } => {
                let mut state = self.inner.state.lock().await;
                find_def(&state.file, &id)?;
                let connected = state
                    .live
                    .get(&id)
                    .filter(|live| live.status == Status::Connected);
                match connected {
                    Some(live) => {
                        let _ = live.refresh.send(());
                    }
                    None if is_enabled(&state.file, &id) => self.inner.start(&mut state, &id),
                    None => {}
                }
                state
            }
            Change::SignOut { id } => {
                let def = find_def(&next, &id)?;
                self.inner.revoke(&realm, &def).await;
                self.inner
                    .vault_task(&realm, move |secrets| secrets.sign_out(&def))
                    .await?;
                let mut state = self.inner.state.lock().await;
                state.authorizations.cancel(&id);
                if is_enabled(&state.file, &id) {
                    self.inner.start(&mut state, &id);
                }
                state
            }
            Change::Delete { id } => {
                let def = find_def(&next, &id)?;
                if def.origin != Origin::Mine {
                    return Err("Only the owner can delete this connector.".into());
                }
                next.connectors.retain(|c| c.id != id);
                next.prefs.remove(&id);
                let mut state = self.inner.commit(&realm, &id, next).await?;
                state.cut(&id);
                state.authorizations.cancel(&id);
                drop(state);
                self.inner.revoke(&realm, &def).await;
                cleanup = self
                    .inner
                    .vault_task(&realm, move |secrets| secrets.delete_all(&def))
                    .await;
                self.inner.state.lock().await
            }
        };
        let snapshot = snapshot_of(&state, &state.own());
        drop(state);
        (self.inner.deps.notify)();
        cleanup.map(|()| snapshot)
    }
}

impl Inner {
    /// The active realm. `None` if it could not be read, which says nothing
    /// about it: that is not a sign-out.
    async fn active_realm(self: &Arc<Self>) -> Option<Option<RealmRef>> {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn_blocking(move || (inner.deps.realm)())
            .await
            .ok()
    }

    /// `sync` for a caller that holds `writing`. What the account that was
    /// left had stops first: getting the new one ready can take a while, and
    /// the account can change again meanwhile.
    async fn sync_locked(self: &Arc<Self>) {
        loop {
            let Some(realm) = self.active_realm().await else {
                return;
            };
            {
                let mut state = self.state.lock().await;
                if state.realm == realm {
                    return;
                }
                state.leave();
            }
            (self.deps.notify)();
            let Some(realm) = realm else {
                return;
            };
            let (inner, of) = (Arc::clone(self), realm.clone());
            let load = tauri::async_runtime::spawn_blocking(move || {
                let own = (inner.deps.migrate)(&of, inner.load_realm(&of));
                (own, (inner.deps.load_plugins)(&of))
            });
            let Ok((own, plugins)) = load.await else {
                return;
            };
            if self.active_realm().await.flatten().as_ref() != Some(&realm) {
                continue;
            }
            let mut state = self.state.lock().await;
            state.realm = Some(realm);
            self.apply(&mut state, Scope::Own, own);
            self.apply(&mut state, Scope::App, plugins);
            drop(state);
            (self.deps.notify)();
            return;
        }
    }

    /// Make `file` the set of `scope` and start and stop sessions to
    /// match. The vault keeps credentials by connector id, so a known id
    /// stays with its server: a definition that would take its credentials
    /// somewhere else is not used. Returns whether anything changed.
    fn apply(self: &Arc<Self>, state: &mut State, scope: Scope, file: ConnectorsFile) -> bool {
        let ConnectorsFile {
            connectors,
            mut prefs,
        } = file;
        let ids = connectors.iter().map(|c| c.id.clone()).collect();
        let previous = state.sets.insert(scope, ids).unwrap_or_default();
        let mut any = false;
        for id in previous {
            if !state.sets.values().any(|set| set.contains(&id)) {
                state.forget(&id);
                any = true;
            }
        }
        for def in connectors {
            let id = def.id.clone();
            let wanted = prefs.remove(&id).unwrap_or_default();
            any |= state.file.prefs.get(&id) != Some(&wanted);
            state.file.prefs.insert(id.clone(), wanted);
            let changed = match state.file.connectors.iter_mut().find(|c| c.id == id) {
                Some(slot) if *slot == def || !secrets::credentials_kept(&def, slot) => false,
                Some(slot) => {
                    *slot = def;
                    state.authorizations.cancel(&id);
                    true
                }
                None => {
                    state.file.connectors.push(def);
                    true
                }
            };
            any |= changed;
            if changed {
                state.cut(&id);
            }
            if !is_enabled(&state.file, &id) {
                state.turn_off(&id);
            } else if changed || !state.live.contains_key(&id) {
                self.start(state, &id);
                any = true;
            }
        }
        any
    }

    /// Discard interrupted additions before starting supervisors. Tokens can
    /// reach the vault just before the completion flag reaches the file.
    fn load_realm(&self, realm: &RealmRef) -> ConnectorsFile {
        let mut file = (self.deps.load)(realm);
        if !file.prefs.values().any(|prefs| prefs.pending_setup) {
            return file;
        }
        let Ok(vault) = (self.deps.vault)() else {
            return file;
        };
        let secrets = Secrets::new(vault, &realm.hash);
        let mut settled = Vec::new();
        file.connectors.retain(|def| {
            let Some(prefs) = file.prefs.get_mut(&def.id) else {
                return true;
            };
            if !prefs.pending_setup || def.origin != Origin::Mine || def.auth != AuthKind::Automatic
            {
                return true;
            }
            match vault.get(&secrets.oauth_account(&def.id)) {
                Ok(Some(_)) => {
                    prefs.pending_setup = false;
                    settled.push(def.id.clone());
                }
                Ok(None) if secrets.delete_all(def).is_ok() => {
                    settled.push(def.id.clone());
                    file.prefs.remove(&def.id);
                    return false;
                }
                _ => {}
            }
            true
        });
        // A failed write leaves the marker in place for the next load.
        for id in settled {
            let _ = (self.deps.save)(realm, &id, &file);
        }
        file
    }

    /// Store connector `id` as it is in `next`, then make `next` the state.
    /// On a failed write the state is unchanged. A connector that no set has
    /// joins [`Scope::Own`]. The caller holds `writing`.
    async fn commit(
        self: &Arc<Self>,
        realm: &RealmRef,
        id: &str,
        next: ConnectorsFile,
    ) -> Result<MutexGuard<'_, State>, String> {
        self.persist(realm, id, next.clone()).await?;
        let mut state = self.state.lock().await;
        if !next.connectors.iter().any(|c| c.id == id) {
            state.sets.values_mut().for_each(|set| {
                set.remove(id);
            });
        } else if !state.sets.values().any(|set| set.contains(id)) {
            let own = state.sets.entry(Scope::Own).or_default();
            own.insert(id.to_owned());
        }
        state.file = next;
        Ok(state)
    }

    async fn persist(
        self: &Arc<Self>,
        realm: &RealmRef,
        id: &str,
        file: ConnectorsFile,
    ) -> Result<(), String> {
        let in_plugin = self.state.lock().await.in_plugin(id);
        let inner = Arc::clone(self);
        let (realm, id) = (realm.clone(), id.to_owned());
        tauri::async_runtime::spawn_blocking(move || {
            let save = match in_plugin {
                true => &inner.deps.save_in_plugin,
                false => &inner.deps.save,
            };
            save(&realm, &id, &file)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Run vault work off the async runtime.
    async fn vault_task<T, F>(&self, realm: &RealmRef, work: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&Secrets<'_>) -> Result<T, CredError> + Send + 'static,
    {
        let vault = (self.deps.vault)().map_err(|e| e.to_string())?;
        let hash = realm.hash.clone();
        tauri::async_runtime::spawn_blocking(move || work(&Secrets::new(vault, &hash)))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    /// (Re)start the supervisor of `id`, replacing any running one.
    fn start(self: &Arc<Self>, state: &mut State, id: &str) {
        let Some(realm) = state.realm.clone() else {
            return;
        };
        let Some(def) = state.file.connectors.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        state.next_generation += 1;
        let generation = state.next_generation;
        let (stop, stopped) = watch::channel(());
        let (refresh, refreshes) = mpsc::unbounded_channel();
        state.cut_live(id);
        state.live.insert(
            id.to_owned(),
            Live {
                generation,
                status: Status::Connecting,
                tools: Vec::new(),
                peer: None,
                refresh: refresh.clone(),
                stop: Arc::new(stop),
            },
        );
        let supervisor = Supervisor {
            realm,
            def,
            generation,
            stopped,
            changed: refresh,
            changes: refreshes,
        };
        tauri::async_runtime::spawn(Arc::clone(self).supervise(supervisor));
    }

    async fn supervise(self: Arc<Self>, mut sup: Supervisor) {
        let id = sup.def.id.clone();
        let generation = sup.generation;
        let Some(http) = self.deps.http.clone() else {
            let status = Status::Error {
                reason: FailReason::Other,
            };
            self.set_status(&id, generation, status).await;
            return;
        };
        let backoff = self.deps.backoff;
        let mut failures: u32 = 0;
        loop {
            let credentials = match self.credentials(&sup.realm, &sup.def).await {
                Ok(Some(credentials)) => Some(credentials),
                Ok(None) => {
                    let reason = FailReason::MissingCredentials;
                    self.set_status(&id, generation, Status::Error { reason })
                        .await;
                    return;
                }
                // An unreadable vault (a locked keychain) is retried.
                Err(()) => None,
            };
            // The account can change before the next `sync` stops this
            // connector, which must not start to connect meanwhile.
            let active = self.active_realm().await.flatten();
            let credentials = credentials.filter(|_| active.as_ref() == Some(&sup.realm));
            let error = match credentials {
                None => ConnectError::Failed(FailReason::Other),
                Some(credentials) => {
                    let target = Target {
                        url: sup.def.url.clone(),
                        auth: sup.def.auth,
                        credentials,
                        oauth: self.login(&sup.realm, &sup.def),
                    };
                    let attempt = tokio::select! {
                        result = client::connect(&http, &target, sup.changed.clone()) => result,
                        _ = sup.stopped.changed() => return,
                    };
                    match attempt {
                        Ok(session) => {
                            let began = Instant::now();
                            match self.run_session(&mut sup, session).await {
                                SessionEnd::Stopped => return,
                                SessionEnd::Lost => {
                                    // Only a session that held for a while
                                    // starts the backoff over; one that drops
                                    // at once counts as a failed attempt.
                                    if began.elapsed() >= backoff.max {
                                        failures = 0;
                                    }
                                    ConnectError::Failed(FailReason::Unreachable)
                                }
                                SessionEnd::Failed(error) => error,
                            }
                        }
                        Err(error) => error,
                    }
                }
            };
            let reason = match error {
                ConnectError::NeedsAuthorization => {
                    self.needs_authorization(&sup.def, generation).await;
                    return;
                }
                ConnectError::Failed(reason) if !reason.retryable() => {
                    self.set_status(&id, generation, Status::Error { reason })
                        .await;
                    return;
                }
                ConnectError::Failed(reason) => reason,
            };
            failures = failures.saturating_add(1);
            let status = if failures >= backoff.error_after {
                Status::Error { reason }
            } else {
                Status::Connecting
            };
            if !self.set_status(&id, generation, status).await {
                return;
            }
            tokio::select! {
                _ = tokio::time::sleep(backoff.delay(failures)) => {}
                _ = sup.stopped.changed() => return,
            }
        }
    }

    /// Serve one connected session until it ends. A transport failure while
    /// listing the tools again means the connection is gone.
    async fn run_session(&self, sup: &mut Supervisor, session: client::Session) -> SessionEnd {
        let peer = session.peer().clone();
        let auth = sup.def.auth;
        let waiting = session.waiting();
        tokio::pin!(waiting);
        let tools = match list_or_end(&peer, auth, waiting.as_mut(), &mut sup.stopped).await {
            Ok(tools) => tools,
            Err(end) => return end,
        };
        let connected = self.set_connected(&sup.def.id, sup.generation, tools, peer.clone());
        if !connected.await {
            return SessionEnd::Stopped;
        }
        loop {
            tokio::select! {
                _ = waiting.as_mut() => return SessionEnd::Lost,
                _ = sup.stopped.changed() => return SessionEnd::Stopped,
                Some(()) = sup.changes.recv() => {
                    match list_or_end(&peer, auth, waiting.as_mut(), &mut sup.stopped).await {
                        Ok(tools) => self.set_tools(&sup.def.id, sup.generation, tools).await,
                        Err(SessionEnd::Failed(ConnectError::Failed(FailReason::Unreachable))) => {
                            return SessionEnd::Lost;
                        }
                        Err(SessionEnd::Failed(ConnectError::Failed(
                            FailReason::NotMcp | FailReason::Other,
                        ))) => {}
                        Err(end) => return end,
                    }
                }
            }
        }
    }

    /// The stored credentials of `def`: `Ok(None)` when one is missing,
    /// `Err` when the vault cannot be read. The error text is dropped, so no
    /// vault detail reaches the status.
    async fn credentials(
        &self,
        realm: &RealmRef,
        def: &ConnectorDef,
    ) -> Result<Option<Credentials>, ()> {
        let def = def.clone();
        self.vault_task(realm, move |secrets| secrets.credentials(&def, None))
            .await
            .map_err(|_| ())
    }

    async fn test_connection(
        &self,
        def: &ConnectorDef,
        credentials: Credentials,
        oauth: Option<oauth::Login>,
    ) -> TestResult {
        let Some(http) = &self.deps.http else {
            return TestResult::Failed {
                reason: FailReason::Other,
            };
        };
        let (changed, _ignored) = mpsc::unbounded_channel();
        let target = Target {
            url: def.url.clone(),
            auth: def.auth,
            credentials,
            oauth,
        };
        let listed = match client::connect(http, &target, changed).await {
            Ok(session) => {
                let listed = tokio::time::timeout(
                    LIST_TIMEOUT,
                    client::list_tools(session.peer(), def.auth),
                )
                .await
                .unwrap_or(Err(ConnectError::Failed(FailReason::Unreachable)));
                let _ = session.cancel().await;
                listed
            }
            Err(error) => Err(error),
        };
        match listed {
            Ok(tools) => TestResult::Connected {
                tools: tools.iter().map(ToolInfo::from).collect(),
            },
            Err(ConnectError::NeedsAuthorization) => TestResult::NeedsAuthorization,
            Err(ConnectError::Failed(reason)) => TestResult::Failed { reason },
        }
    }

    /// Automatic connectors can authorize in the browser. A connector with
    /// no authentication stays off until its settings are corrected.
    async fn needs_authorization(self: &Arc<Self>, def: &ConnectorDef, generation: u64) {
        let id = &def.id;
        if def.auth != AuthKind::None {
            self.set_status(id, generation, Status::NeedsAuthorization)
                .await;
            return;
        }
        let _writing = self.writing.lock().await;
        let mut state = self.state.lock().await;
        if state
            .live
            .get(id)
            .is_none_or(|live| live.generation != generation)
        {
            return;
        }
        let Some(realm) = state.realm.clone() else {
            return;
        };
        let prefs = state.file.prefs.entry(id.clone()).or_default();
        prefs.enabled = false;
        prefs.auth_blocked = true;
        state.cut(id);
        let file = state.file.clone();
        drop(state);
        let _ = self.persist(&realm, id, file).await;
        (self.deps.notify)();
    }

    /// Update the status if `generation` is still the running one. Returns
    /// false for a stale supervisor.
    async fn set_status(&self, id: &str, generation: u64, status: Status) -> bool {
        self.update_live(id, generation, |live| {
            live.status = status;
            live.tools.clear();
            live.peer = None;
            true
        })
        .await
    }

    async fn set_connected(
        &self,
        id: &str,
        generation: u64,
        tools: Vec<Tool>,
        peer: Peer<RoleClient>,
    ) -> bool {
        self.update_live(id, generation, |live| {
            live.status = Status::Connected;
            live.tools = tools;
            live.peer = Some(peer);
            true
        })
        .await
    }

    /// Replace the tools of a session that is still connected.
    async fn set_tools(&self, id: &str, generation: u64, tools: Vec<Tool>) {
        self.update_live(id, generation, |live| {
            if live.status != Status::Connected {
                return false;
            }
            live.tools = tools;
            true
        })
        .await;
    }

    /// Apply `update` to the live entry of `id` if `generation` is still the
    /// running one, and notify when it reports a change. Returns false for a
    /// stale supervisor or an unchanged entry.
    async fn update_live(
        &self,
        id: &str,
        generation: u64,
        update: impl FnOnce(&mut Live) -> bool,
    ) -> bool {
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let live = state.live.get_mut(id);
        let live = live.filter(|live| live.generation == generation);
        let changed = live.is_some_and(|live| {
            let changed = update(live);
            if changed && live.status == Status::Connected {
                state.listed.insert(id.to_owned(), live.tools.clone());
            }
            changed
        });
        drop(guard);
        if changed {
            (self.deps.notify)();
        }
        changed
    }
}

/// What one supervisor task owns.
struct Supervisor {
    realm: RealmRef,
    def: ConnectorDef,
    generation: u64,
    stopped: watch::Receiver<()>,
    /// Handed to every connection, so `tools/list_changed` reaches `changes`.
    changed: mpsc::UnboundedSender<()>,
    /// `tools/list_changed` notifications and "Refresh tools" requests.
    changes: mpsc::UnboundedReceiver<()>,
}

/// List the tools, giving up when the session ends, the supervisor stops or
/// `LIST_TIMEOUT` passes (reported as unreachable).
async fn list_or_end<W: Future>(
    peer: &Peer<RoleClient>,
    auth: AuthKind,
    waiting: Pin<&mut W>,
    stopped: &mut watch::Receiver<()>,
) -> Result<Vec<Tool>, SessionEnd> {
    let listed = tokio::select! {
        listed = tokio::time::timeout(LIST_TIMEOUT, client::list_tools(peer, auth)) => listed,
        _ = waiting => return Err(SessionEnd::Lost),
        _ = stopped.changed() => return Err(SessionEnd::Stopped),
    };
    match listed {
        Ok(Ok(tools)) => Ok(tools),
        Ok(Err(error)) => Err(SessionEnd::Failed(error)),
        Err(_) => Err(SessionEnd::Failed(ConnectError::Failed(
            FailReason::Unreachable,
        ))),
    }
}

/// The stored version of the connector `draft` edits (only the user's own)
/// and every other connector. `NOT_FOUND` when the edited one is gone.
fn editing(
    file: &ConnectorsFile,
    draft: &Draft,
) -> Result<(Option<ConnectorDef>, Vec<ConnectorDef>), String> {
    let current = match &draft.id {
        Some(id) => Some(
            file.connectors
                .iter()
                .find(|c| &c.id == id && c.origin == Origin::Mine)
                .cloned()
                .ok_or(NOT_FOUND)?,
        ),
        None => None,
    };
    let others = file
        .connectors
        .iter()
        .filter(|c| Some(&c.id) != draft.id.as_ref())
        .cloned()
        .collect();
    Ok((current, others))
}

fn find_def(file: &ConnectorsFile, id: &str) -> Result<ConnectorDef, String> {
    file.connectors
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .ok_or_else(|| NOT_FOUND.to_string())
}

fn is_enabled(file: &ConnectorsFile, id: &str) -> bool {
    file.prefs.get(id).is_some_and(|p| p.enabled)
}

fn prefs_mut<'a>(file: &'a mut ConnectorsFile, id: &str) -> Result<&'a mut ConnectorPrefs, String> {
    find_def(file, id)?;
    Ok(file.prefs.entry(id.to_owned()).or_default())
}

/// How the connector `def` of `file` is doing.
fn view_of(state: &State, file: &ConnectorsFile, def: &ConnectorDef) -> ConnectorView {
    let prefs = file.prefs.get(&def.id).cloned().unwrap_or_default();
    let live = state.live.get(&def.id).filter(|_| prefs.enabled);
    let status = match live {
        Some(live) => live.status.clone(),
        None if prefs.auth_blocked => Status::NeedsAuthorization,
        None if !prefs.enabled => Status::Off,
        None if state.sets.values().any(|set| set.contains(&def.id)) => Status::Connecting,
        None => Status::Idle,
    };
    let listed = state.listed.get(&def.id).filter(|_| !prefs.enabled);
    let tools = live
        .map(|live| &live.tools)
        .or(listed)
        .map(|tools| {
            tools
                .iter()
                .map(|tool| ToolView {
                    info: ToolInfo::from(tool),
                    enabled: !prefs.disabled_tools.contains(tool.name.as_ref()),
                })
                .collect()
        })
        .unwrap_or_default();
    ConnectorView {
        id: def.id.clone(),
        name: def.name.clone(),
        url: def.url.clone(),
        origin: def.origin,
        owner: def.origin == Origin::Mine,
        auth: def.auth,
        header_names: def.header_names.clone(),
        oauth: def.oauth.clone(),
        enabled: prefs.enabled,
        status,
        tools,
    }
}

fn snapshot_of(state: &State, file: &ConnectorsFile) -> Snapshot {
    let views = file.connectors.iter().map(|def| view_of(state, file, def));
    let connectors: Vec<ConnectorView> = views.collect();
    let enabled_tools = connectors
        .iter()
        .filter(|c| c.enabled && c.status == Status::Connected)
        .map(|c| c.tools.iter().filter(|t| t.enabled).count())
        .sum();
    Snapshot {
        connectors,
        enabled_tools,
        tool_warning_limit: TOOL_WARNING_LIMIT,
    }
}

/// Register the manager and start following the active realm.
pub fn init(app: &AppHandle) {
    let realm_app = app.clone();
    let migrate_app = app.clone();
    let notify_app = app.clone();
    let http = match client::http_client() {
        Ok(http) => Some(http),
        Err(error) => {
            eprintln!("connectors: no HTTP client, nothing will connect: {error}");
            None
        }
    };
    let manager = Manager::new(Deps {
        http,
        vault: Box::new(crate::credentials::store),
        realm: Box::new(move || active_realm(&realm_app)),
        load: Box::new(|realm| store::load(&realm.dir)),
        migrate: Box::new(move |realm, own| {
            if let Some(plugins) = migrate_app.try_state::<Plugins>() {
                plugins.start.run(&realm.dir, &own);
            }
            ConnectorsFile::default()
        }),
        load_plugins: Box::new(|realm| live::load(&realm.dir)),
        save: Box::new(|realm, id, file| store::save_one(&realm.dir, id, file)),
        save_in_plugin: Box::new(|realm, id, file| live::save(&realm.dir, id, file)),
        notify: Box::new(move || {
            let _ = notify_app.emit_to("main", CHANGED_EVENT, ());
        }),
        backoff: Backoff::DEFAULT,
        browser: oauth::Browser::system(app.clone()),
    });
    app.manage(manager.clone());
    tauri::async_runtime::spawn(async move { manager.sync().await });
}

/// Re-read the active realm without blocking (after sign-in, sign-out and
/// profile switches).
pub fn sync_in_background(app: &AppHandle) {
    if let Some(manager) = app.try_state::<Manager>() {
        let manager = manager.inner().clone();
        tauri::async_runtime::spawn(async move { manager.sync().await });
    }
}

fn active_realm(app: &AppHandle) -> Option<RealmRef> {
    let root = app.path().app_data_dir().ok()?;
    let dir = crate::realm::active_dir_in(&root).ok()?;
    let hash = dir.file_name()?.to_str()?.to_owned();
    Some(RealmRef { hash, dir })
}

mod authorize;
mod calls;
#[cfg(test)]
pub(crate) mod tests;

pub use calls::{CallError, CallTarget, Listed};
