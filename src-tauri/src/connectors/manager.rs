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
use tokio::sync::{Mutex, MutexGuard, RwLock, RwLockWriteGuard, mpsc, watch};

use crate::credentials::{CredError, CredentialStore};
use crate::plugins::editor::Plugins;
use crate::plugins::live;

use super::client::{self, ConnectError, Target};
use super::confirm::Calls;
use super::language::Language;
use super::model::{
    AuthKind, ConnectorDef, ConnectorPrefs, ConnectorView, ConnectorsFile, FailReason, Origin,
    Status, ToolInfo, ToolView,
};
use super::oauth;
use super::secrets::{self, Credentials, Secrets};
use super::store;
use super::validate::Draft;

/// Emitted to the main window whenever the connectors or their status may have
/// changed.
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
type BuiltInFn = Box<dyn Fn(&str) -> Option<oauth::ClientSettings> + Send + Sync>;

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
    /// The OAuth client and scopes the app comes with for a server URL.
    pub built_in: BuiltInFn,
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

/// A change of one connector.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    SetAlwaysLoad {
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
}

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Inner>,
}

struct Inner {
    deps: Deps,
    language: Language,
    state: Mutex<State>,
    /// Held while the realm or its connectors change.
    writing: Mutex<()>,
    /// Account changes exclude connector handshakes, including dialog tests.
    account: RwLock<()>,
    interrupt: watch::Sender<()>,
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
    /// The calls running on the session.
    calls: Calls,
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
                language: Language::default(),
                state: Mutex::new(State::default()),
                writing: Mutex::new(()),
                account: RwLock::new(()),
                interrupt: watch::channel(()).0,
            }),
        }
    }

    /// The app's language, for what the servers write for the user.
    pub fn set_language(&self, tag: &str) {
        self.inner.language.set(tag);
    }

    /// Hold through the login or logout write. Queue the writer first so
    /// new readers cannot miss the interrupt and delay sign-out.
    pub(crate) async fn changing_account(&self) -> RwLockWriteGuard<'_, ()> {
        let change = self.inner.account.write();
        tokio::pin!(change);
        if let std::task::Poll::Ready(guard) = futures_util::poll!(&mut change) {
            return guard;
        }
        self.inner.interrupt.send_replace(());
        change.await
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
            Some(credentials) => self
                .inner
                .while_active(realm, self.inner.test_connection(def, credentials, login))
                .await
                .ok_or(SIGNED_OUT)?,
            None => TestResult::Failed {
                reason: FailReason::MissingCredentials,
            },
        })
    }

    /// How the connectors of `file` are doing, whichever set they are in.
    pub async fn views(&self, file: &ConnectorsFile) -> Vec<ConnectorView> {
        let state = self.inner.state.lock().await;
        let views = file.connectors.iter();
        views.map(|def| view_of(&state, file, def)).collect()
    }

    /// Apply `change` to its connector.
    pub async fn change(&self, change: Change) -> Result<(), String> {
        let _writing = self.inner.writing.lock().await;
        self.inner.sync_locked().await;
        let (realm, mut next) = {
            let state = self.inner.state.lock().await;
            (state.realm.clone().ok_or(SIGNED_OUT)?, state.file.clone())
        };
        let state = match change {
            Change::SetAlwaysLoad { id, enabled } => {
                prefs_mut(&mut next, &id)?.always_load = enabled;
                self.inner.commit(&realm, &id, next).await?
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
        };
        drop(state);
        (self.inner.deps.notify)();
        Ok(())
    }
}

impl Inner {
    /// Subscribe before taking the read lock. A switch cancels both the
    /// final account check and the network attempt, without waiting for a
    /// slow server. Never hold the lock for the lifetime of a live session.
    async fn while_active<T>(
        self: &Arc<Self>,
        realm: &RealmRef,
        attempt: impl Future<Output = T>,
    ) -> Option<T> {
        let mut interrupt = self.interrupt.subscribe();
        let _account = self.account.read().await;
        tokio::select! {
            biased;
            _ = interrupt.changed() => None,
            result = async {
                if self.active_realm().await.flatten().as_ref() != Some(realm) {
                    return None;
                }
                Some(attempt.await)
            } => result,
        }
    }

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
    /// On a failed write the state is unchanged. The caller holds `writing`.
    async fn commit(
        self: &Arc<Self>,
        realm: &RealmRef,
        id: &str,
        next: ConnectorsFile,
    ) -> Result<MutexGuard<'_, State>, String> {
        self.persist(realm, id, next.clone()).await?;
        let mut state = self.state.lock().await;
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
                calls: Calls::default(),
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
            let error = match credentials {
                None => ConnectError::Failed(FailReason::Other),
                Some(credentials) => {
                    let target = Target {
                        url: sup.def.url.clone(),
                        auth: sup.def.auth,
                        credentials,
                        oauth: self.login(&sup.realm, &sup.def),
                        must_authorize: self.must_authorize(&sup.def),
                        language: self.language.clone(),
                    };
                    let connect = client::connect(&http, &target, sup.changed.clone());
                    let attempt = tokio::select! {
                        biased;
                        _ = sup.stopped.changed() => return,
                        result = self.while_active(&sup.realm, connect) => {
                            result.unwrap_or(Err(ConnectError::Failed(FailReason::Other)))
                        }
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
        let calls = session.service().calls().clone();
        let auth = sup.def.auth;
        let waiting = session.waiting();
        tokio::pin!(waiting);
        let tools = match list_or_end(&peer, auth, waiting.as_mut(), &mut sup.stopped).await {
            Ok(tools) => tools,
            Err(end) => return end,
        };
        let connected = self.set_connected(&sup.def.id, sup.generation, tools, peer.clone(), calls);
        if !connected.await {
            return SessionEnd::Stopped;
        }
        let forward = sup.changed.clone();
        let following = client::follow_tool_changes(&peer, &forward);
        tokio::pin!(following);
        loop {
            tokio::select! {
                _ = waiting.as_mut() => return SessionEnd::Lost,
                _ = sup.stopped.changed() => return SessionEnd::Stopped,
                () = following.as_mut() => {}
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
            must_authorize: self.must_authorize(def),
            language: self.language.clone(),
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
        calls: Calls,
    ) -> bool {
        self.update_live(id, generation, |live| {
            live.status = Status::Connected;
            live.tools = tools;
            live.peer = Some(peer);
            live.calls = calls;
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
        auth: def.auth,
        header_names: def.header_names.clone(),
        oauth: def.oauth.clone(),
        enabled: prefs.enabled,
        always_load: prefs.always_load,
        status,
        tools,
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
        built_in: Box::new(oauth::built_in),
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
