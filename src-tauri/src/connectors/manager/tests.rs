use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use rmcp::model::{ElicitRequestParams, ElicitResult, ElicitationAction};
use serde_json::json;

use super::calls::Nobody;
use super::*;
use crate::connectors::confirm::{Asked, Asker, CallAnswer};
use crate::connectors::model::AuthKind;
use crate::connectors::oauth::mock::{FakeBrowser, Follow};
use crate::connectors::test_support::{MemoryStore, MockConfig, MockMode, MockServer, run};
use crate::connectors::validate;
use crate::permissions::Risk;

mod apps;
pub(crate) mod authorization;
mod sets;

const FAST: Backoff = Backoff {
    initial: Duration::from_millis(20),
    max: Duration::from_millis(80),
    error_after: 3,
};

type Hook = Arc<StdMutex<Option<Box<dyn FnOnce() + Send>>>>;

type Migration = Arc<StdMutex<Option<MigrateFn>>>;

/// Every connector as the app shows it.
#[derive(Debug, Serialize)]
pub(crate) struct Snapshot {
    pub(crate) connectors: Vec<ConnectorView>,
}

impl Snapshot {
    /// How many tools the connected connectors offer.
    fn enabled_tools(&self) -> usize {
        let connected = self.connectors.iter();
        let connected = connected.filter(|c| c.enabled && c.status == Status::Connected);
        let tools = connected.flat_map(|c| &c.tools);
        tools.filter(|tool| tool.enabled).count()
    }
}

pub(crate) struct Harness {
    pub(crate) manager: Manager,
    pub(crate) vault: &'static MemoryStore,
    pub(crate) active: Arc<StdMutex<Option<RealmRef>>>,
    notified: Arc<AtomicUsize>,
    browser: FakeBrowser,
    /// Runs once, after the active realm is read and before it is used.
    after_realm: Hook,
    /// What turns the connectors into plugins. Nothing until it is set.
    pub(crate) migrate: Migration,
    /// The OAuth settings the app comes with, for every server.
    built_in: Arc<StdMutex<Option<crate::connectors::oauth::ClientSettings>>>,
    pub(crate) realm_a: tempfile::TempDir,
    realm_b: tempfile::TempDir,
}

impl Harness {
    pub(crate) fn new() -> Self {
        Self::with_http(Some(client::http_client().unwrap()))
    }

    pub(crate) fn with_http(http: Option<reqwest::Client>) -> Self {
        let vault: &'static MemoryStore = Box::leak(Box::default());
        let realm_a = tempfile::tempdir().unwrap();
        let realm_b = tempfile::tempdir().unwrap();
        let active = Arc::new(StdMutex::new(Some(RealmRef {
            hash: "realmA".into(),
            dir: realm_a.path().to_path_buf(),
        })));
        let notified = Arc::new(AtomicUsize::new(0));
        let realm_source = Arc::clone(&active);
        let counter = Arc::clone(&notified);
        let browser = FakeBrowser::new(Follow::Redirects);
        let after_realm = Hook::default();
        let hook = Arc::clone(&after_realm);
        let migrate: Migration = Arc::default();
        let moving = Arc::clone(&migrate);
        let built_in = Arc::new(StdMutex::new(None));
        let settings = Arc::clone(&built_in);
        let manager = Manager::new(Deps {
            http,
            vault: Box::new(move || Ok(vault as &'static dyn CredentialStore)),
            realm: Box::new(move || {
                let realm = realm_source.lock().unwrap().clone();
                if let Some(hook) = hook.lock().unwrap().take() {
                    hook();
                }
                realm
            }),
            load: Box::new(|realm| store::load(&realm.dir)),
            migrate: Box::new(move |realm, own| match &*moving.lock().unwrap() {
                Some(migrate) => migrate(realm, own),
                None => own,
            }),
            load_plugins: Box::new(|realm| live::load(&realm.dir)),
            save: Box::new(|realm, id, file| store::save_one(&realm.dir, id, file)),
            save_in_plugin: Box::new(|realm, id, file| live::save(&realm.dir, id, file)),
            notify: Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
            backoff: FAST,
            browser: browser.browser(Duration::from_secs(3)),
            built_in: Box::new(move |_| settings.lock().unwrap().clone()),
        });
        Self {
            manager,
            vault,
            active,
            notified,
            browser,
            after_realm,
            migrate,
            built_in,
            realm_a,
            realm_b,
        }
    }

    fn realm_b(&self) -> RealmRef {
        RealmRef {
            hash: "realmB".into(),
            dir: self.realm_b.path().to_path_buf(),
        }
    }

    pub(crate) fn use_realm_b(&self) {
        *self.active.lock().unwrap() = Some(self.realm_b());
    }

    pub(crate) fn use_realm_a(&self) {
        *self.active.lock().unwrap() = Some(RealmRef {
            hash: "realmA".into(),
            dir: self.realm_a.path().to_path_buf(),
        });
    }

    pub(crate) async fn reload_realm_a(&self) {
        self.use_realm_b();
        self.manager.sync().await;
        self.use_realm_a();
        self.manager.sync().await;
    }

    /// Store `draft` as a connector that is in no plugin, on and with the
    /// credentials it types. Returns its id.
    pub(crate) async fn add(&self, draft: Draft) -> String {
        let def = validate::to_def(&draft, store::new_id(), None);
        let id = def.id.clone();
        self.edit(&id, move |realm, vault, file| {
            Secrets::new(vault, &realm.hash).save(&def, &draft).unwrap();
            let prefs = file.prefs.entry(def.id.clone()).or_default();
            prefs.enabled = true;
            file.connectors.push(def);
        })
        .await;
        id
    }

    /// What a chat that uses every connector gets.
    async fn offer(&self) -> calls::ReplyTools {
        let all = self.all().await.connectors;
        let ids = all.into_iter().map(|connector| connector.id).collect();
        self.manager.reply_tools(&ids).await
    }

    async fn set_enabled(&self, id: &str, enabled: bool) -> Snapshot {
        self.edit(id, |_, _, file| {
            file.prefs.get_mut(id).unwrap().enabled = enabled;
        })
        .await
    }

    async fn remove(&self, id: &str) -> Snapshot {
        let realm = self.active.lock().unwrap().clone().unwrap();
        let def = find_def(&store::load(&realm.dir), id).unwrap();
        let gone = def.clone();
        let snapshot = self
            .edit(id, |_, _, file| {
                file.connectors.retain(|def| def.id != id);
                file.prefs.remove(id);
            })
            .await;
        let deleted =
            self.manager
                .delete_credentials(&realm, std::slice::from_ref(&def), move |secrets| {
                    secrets.delete_all(&gone)
                });
        deleted.await.unwrap().unwrap();
        snapshot
    }

    /// Change the connector `id` in the file of the ones in no plugin, and
    /// give them to the manager again.
    async fn edit(
        &self,
        id: &str,
        change: impl FnOnce(&RealmRef, &'static MemoryStore, &mut ConnectorsFile),
    ) -> Snapshot {
        let realm = self.active.lock().unwrap().clone().unwrap();
        let mut file = store::load(&realm.dir);
        change(&realm, self.vault, &mut file);
        store::save_one(&realm.dir, id, &file).unwrap();
        self.manager.supply(&realm, Scope::Own, file).await;
        self.all().await
    }

    pub(crate) async fn change(&self, change: Change) -> Snapshot {
        self.manager.change(change).await.unwrap();
        self.all().await
    }

    pub(crate) fn sign_out(&self) {
        *self.active.lock().unwrap() = None;
    }

    /// The connectors of every set.
    pub(crate) async fn all(&self) -> Snapshot {
        let file = self.manager.inner.state.lock().await.file.clone();
        Snapshot {
            connectors: self.manager.views(&file).await,
        }
    }

    /// Poll the snapshot until `done` holds (5 s at most).
    pub(crate) async fn wait_for(&self, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        for _ in 0..250 {
            let snapshot = self.all().await;
            if done(&snapshot) {
                return snapshot;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("timed out: {:?}", self.all().await)
    }
}

pub(crate) fn draft(name: &str, url: &str) -> Draft {
    Draft {
        name: name.into(),
        url: url.into(),
        auth: AuthKind::None,
        ..Draft::default()
    }
}

pub(crate) fn bearer(name: &str, url: &str, token: &str) -> Draft {
    Draft {
        auth: AuthKind::Bearer,
        bearer: Some(token.into()),
        ..draft(name, url)
    }
}

fn status_of(snapshot: &Snapshot, index: usize) -> Option<Status> {
    snapshot.connectors.get(index).map(|c| c.status.clone())
}

#[test]
fn backoff_doubles_up_to_the_cap() {
    let backoff = Backoff::DEFAULT;
    assert_eq!(backoff.delay(1), Duration::from_secs(1));
    assert_eq!(backoff.delay(2), Duration::from_secs(2));
    assert_eq!(backoff.delay(4), Duration::from_secs(8));
    assert_eq!(backoff.delay(30), Duration::from_secs(60));
}

#[test]
fn a_connector_that_is_on_connects_and_lists_its_tools() {
    let server =
        MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["search", "fetch"]));
    let h = Harness::new();
    run(async {
        h.add(draft("Docs", &server.url)).await;
        let snapshot = h
            .wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let card = &snapshot.connectors[0];
        assert!(card.enabled);
        assert_eq!(card.origin, Origin::Mine);
        assert_eq!(card.tools.len(), 2);
        assert_eq!(snapshot.enabled_tools(), 2);
        assert!(h.notified.load(Ordering::SeqCst) > 0);

        let stored = store::load(h.realm_a.path());
        assert_eq!(stored.connectors.len(), 1);
        assert!(stored.prefs[&card.id].enabled);
    });
}

#[test]
fn an_unreachable_server_recovers_when_it_comes_back() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    server.set_down(true);
    let url = server.url.clone();
    let h = Harness::new();
    run(async {
        h.add(draft("Later", &url)).await;
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::Unreachable,
                })
        })
        .await;
        server.set_down(false);
        let snapshot = h
            .wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        assert_eq!(snapshot.connectors[0].tools.len(), 1);
    });
}

#[test]
fn automatic_auth_reports_needs_authorization() {
    let server = MockServer::start(MockConfig::new(MockMode::Challenge));
    let h = Harness::new();
    run(async {
        let automatic = Draft {
            auth: AuthKind::Automatic,
            ..draft("OAuth", &server.url)
        };
        h.add(automatic).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
        assert!(h.browser.opened().is_empty());
    });
}

#[test]
fn secrets_go_to_the_vault_under_the_realm_and_never_to_the_file() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer s3cret"),
    );
    let h = Harness::new();
    run(async {
        let id = h.add(bearer("Api", &server.url, "s3cret")).await;
        assert_eq!(
            h.vault
                .get(&format!("connector:realmA:{id}:bearer"))
                .unwrap()
                .as_deref(),
            Some("s3cret")
        );
        let file = std::fs::read_to_string(h.realm_a.path().join("connectors.json")).unwrap();
        assert!(!file.contains("s3cret"));
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
    });
}

#[test]
fn another_account_sees_only_its_own_connectors() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        h.add(draft("Mine", &server.url)).await;
        h.use_realm_b();
        h.manager.sync().await;
        assert!(h.all().await.connectors.is_empty());
        h.add(draft("Mine", &server.url)).await;
        h.use_realm_a();
        h.manager.sync().await;
        assert_eq!(h.all().await.connectors.len(), 1);
    });
}

#[test]
fn after_a_vault_reset_connectors_stay_but_need_credentials() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = h.add(bearer("Api", &server.url, "tok")).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.vault.clear();
        h.change(Change::Reconnect { id }).await;
        let snapshot = h
            .wait_for(|s| {
                status_of(s, 0)
                    == Some(Status::Error {
                        reason: FailReason::MissingCredentials,
                    })
            })
            .await;
        assert_eq!(snapshot.connectors.len(), 1);
    });
}

#[test]
fn sign_out_forgets_the_credentials_and_keeps_the_connector() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = h.add(bearer("Api", &server.url, "tok")).await;
        h.change(Change::SignOut { id }).await;
        assert!(h.vault.is_empty());
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::MissingCredentials,
                })
        })
        .await;
    });
}

#[test]
fn switches_are_stored_in_the_realm() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["a", "b"]));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 2).await;
        let snapshot = h
            .change(Change::SetTool {
                id: id.clone(),
                tool: "a".into(),
                enabled: false,
            })
            .await;
        assert_eq!(snapshot.enabled_tools(), 1);
        assert!(!snapshot.connectors[0].tools[0].enabled);
        let stored = store::load(h.realm_a.path());
        assert!(stored.prefs[&id].disabled_tools.contains("a"));
    });
}

#[test]
fn turning_a_connector_off_ends_its_session() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let snapshot = h.set_enabled(&id, false).await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::Off));
        assert!(!snapshot.connectors[0].tools.is_empty(), "the tools it had");
        assert_eq!(snapshot.enabled_tools(), 0);
        h.set_enabled(&id, true).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
    });
}

#[test]
fn refresh_lists_the_tools_again() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["a"]));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        server.set_tools(&["a", "b", "c"]);
        h.change(Change::RefreshTools { id }).await;
        h.wait_for(|s| s.enabled_tools() == 3).await;
    });
}

#[test]
fn a_tools_list_changed_notification_refreshes_the_tools() {
    let server = MockServer::start(MockConfig::new(MockMode::LegacySse).tools(&["a"]));
    let h = Harness::new();
    run(async {
        h.add(draft("Legacy", &server.sse_url())).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected) && s.enabled_tools() == 1)
            .await;
        server.set_tools(&["a", "b"]);
        server.notify_tools_changed();
        h.wait_for(|s| s.enabled_tools() == 2).await;
    });
}

#[test]
fn signed_out_there_is_nothing_to_manage() {
    let h = Harness::new();
    *h.active.lock().unwrap() = None;
    run(async {
        h.manager.sync().await;
        assert!(h.all().await.connectors.is_empty());
        assert!(
            h.manager
                .change(Change::Reconnect { id: "docs".into() })
                .await
                .is_err()
        );
    });
}

/// Poll `done` for up to 5 s.
pub(crate) async fn eventually(done: impl Fn() -> bool) {
    for _ in 0..250 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition never held");
}

#[cfg(unix)]
#[test]
fn a_failed_write_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;

    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = h.add(bearer("Api", &server.url, "tok")).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let before = h.offer().await.tools.len();
        assert!(before > 0);
        let dir = h.realm_a.path();
        let stored = std::fs::read_to_string(dir.join("connectors.json")).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();

        let off = Change::SetTool {
            id: id.clone(),
            tool: "echo".into(),
            enabled: false,
        };
        assert!(h.manager.change(off).await.is_err());
        let snapshot = h.all().await;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(snapshot.connectors.len(), 1);
        assert!(snapshot.connectors[0].tools.iter().all(|tool| tool.enabled));
        assert_eq!(h.offer().await.tools.len(), before);
        assert_eq!(
            std::fs::read_to_string(dir.join("connectors.json")).unwrap(),
            stored
        );
        assert!(
            h.vault
                .get(&format!("connector:realmA:{id}:bearer"))
                .unwrap()
                .is_some()
        );
    });
}

#[test]
fn a_hanging_tools_changed_refresh_does_not_keep_the_session_alive() {
    let server = MockServer::start(MockConfig::new(MockMode::LegacySse).hang_lists_after(1));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Legacy", &server.sse_url())).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        server.notify_tools_changed();
        eventually(|| server.lists() == 2).await;
        h.set_enabled(&id, false).await;
        eventually(|| server.streams_closed() == 1).await;
    });
}

#[test]
fn a_hanging_refresh_does_not_keep_the_session_alive() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).hang_lists_after(1));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.change(Change::RefreshTools { id: id.clone() }).await;
        eventually(|| server.lists() == 2).await;
        h.set_enabled(&id, false).await;
        eventually(|| server.abandoned() == 1).await;
    });
}

#[test]
fn a_stateless_server_that_went_away_is_noticed_on_refresh() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        server.set_down(true);
        h.change(Change::RefreshTools { id }).await;
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::Unreachable,
                })
        })
        .await;
        server.set_down(false);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
    });
}

#[test]
fn authorization_asked_on_tools_list_is_not_retried() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).lists_unauthorized(true));
    let h = Harness::new();
    run(async {
        let automatic = Draft {
            auth: AuthKind::Automatic,
            ..draft("OAuth", &server.url)
        };
        h.add(automatic).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
        let lists = server.lists();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(server.lists(), lists);
    });
}

#[test]
fn signing_out_of_the_app_ends_every_session() {
    let server = MockServer::start(MockConfig::new(MockMode::LegacySse));
    let h = Harness::new();
    run(async {
        h.add(draft("Legacy", &server.sse_url())).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.sign_out();
        h.manager.sync().await;
        assert!(h.all().await.connectors.is_empty());
        eventually(|| server.streams_closed() == 1).await;
    });
}

#[test]
fn without_an_http_client_nothing_connects() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::with_http(None);
    run(async {
        h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::Other,
                })
        })
        .await;
        assert_eq!(server.posts_to("/mcp"), 0);
    });
}

#[test]
fn a_session_that_drops_at_once_backs_off_to_an_error() {
    let server = MockServer::start(MockConfig::new(MockMode::LegacySse).hang_up_after_lists());
    let h = Harness::new();
    run(async {
        h.add(draft("Legacy", &server.sse_url())).await;
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::Unreachable,
                })
        })
        .await;
        assert!(server.lists() >= FAST.error_after as usize);
    });
}

#[test]
fn an_unreadable_vault_is_retried_and_not_reported_as_missing_credentials() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = h.add(bearer("Api", &server.url, "tok")).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.vault.set_failing(true);
        h.change(Change::Reconnect { id }).await;
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::Other,
                })
        })
        .await;
        h.vault.set_failing(false);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
    });
}

#[test]
fn a_no_auth_challenge_disables_only_the_current_session_and_survives_reload() {
    let h = Harness::with_http(None);
    run(async {
        let draft = draft("Docs", "https://example.test/mcp");
        let id = h.add(draft).await;
        let inner = &h.manager.inner;
        let state = inner.state.lock().await;
        let def = state.file.connectors[0].clone();
        let generation = state.live[&id].generation;
        drop(state);
        h.change(Change::Reconnect { id: id.clone() }).await;
        inner.needs_authorization(&def, generation).await;
        assert!(h.all().await.connectors[0].enabled);

        let current = inner.state.lock().await.live[&id].generation;
        inner.needs_authorization(&def, current).await;
        assert!(!store::load(h.realm_a.path()).prefs[&id].enabled);
        assert!(h.offer().await.unavailable.is_empty());
        h.reload_realm_a().await;
        let snapshot = h.all().await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::NeedsAuthorization));
        assert!(!snapshot.connectors[0].enabled);
        assert!(!inner.state.lock().await.live.contains_key(&id));
    });
}

#[test]
fn a_no_auth_401_stays_off_across_reload_even_when_the_server_opens() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable)
            .require("x-key", "k")
            .tools(&["search"]),
    );
    let h = Harness::new();
    run(async {
        let draft = draft("Locked", &server.url);
        let id = h.add(draft.clone()).await;
        let snapshot = h
            .wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
        assert!(!snapshot.connectors[0].enabled);
        assert!(h.offer().await.unavailable.is_empty());

        server.allow_anonymous();
        h.reload_realm_a().await;
        let snapshot = h.change(Change::Reconnect { id: id.clone() }).await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::NeedsAuthorization));
        assert!(!snapshot.connectors[0].enabled);
        assert!(!h.manager.inner.state.lock().await.live.contains_key(&id));
        let offer = h.offer().await;
        assert!(
            offer.tools.is_empty() && offer.connecting.is_empty() && offer.unavailable.is_empty()
        );
        assert_eq!(server.lists(), 0);
    });
}

#[test]
fn the_chat_gets_the_enabled_tools_of_connected_connectors() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&[
        "search",
        "delete_all",
        "hidden",
    ]));
    let down = MockServer::start(MockConfig::new(MockMode::Streamable).require("x-key", "k"));
    let pending = MockServer::start(MockConfig::new(MockMode::Streamable).hang_lists_after(0));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 3).await;
        h.change(Change::SetTool {
            id: id.clone(),
            tool: "hidden".into(),
            enabled: false,
        })
        .await;
        let automatic = Draft {
            auth: AuthKind::Automatic,
            ..draft("Locked", &down.url)
        };
        h.add(automatic).await;
        h.wait_for(|s| status_of(s, 1) == Some(Status::NeedsAuthorization))
            .await;

        let offer = h.offer().await;
        let names: Vec<&str> = offer.tools.iter().map(|t| t.tool.name.as_ref()).collect();
        assert_eq!(names, ["search", "delete_all"]);
        assert!(
            offer
                .tools
                .iter()
                .all(|t| t.connector == "Docs" && t.connector_id == id)
        );
        assert_eq!(offer.unavailable, ["Locked"]);
        assert!(offer.connecting.is_empty());
        assert_eq!(offer.audit_dir.as_deref(), Some(h.realm_a.path()));
        // The risk class is read from the current listing.
        let risk = |tool: &'static str| {
            let manager = h.manager.clone();
            let id = id.clone();
            async move { manager.target(&id, tool).await.and_then(|t| t.risk) }
        };
        assert_eq!(risk("delete_all").await, Some(Risk::ConnectorDestructive));
        assert_eq!(risk("search").await, Some(Risk::ConnectorWrite));
        assert_eq!(risk("nope").await, None);

        h.add(draft("Pending", &pending.url)).await;
        h.wait_for(|s| status_of(s, 2) == Some(Status::Connecting))
            .await;
        assert_eq!(h.offer().await.connecting, ["Pending"]);
    });
}

#[test]
fn tool_calls_reach_the_server_and_errors_come_back() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).tools(&["echo", "fail", "boom", "off"]),
    );
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 4).await;
        let timeout = Duration::from_secs(5);
        let mut arguments = rmcp::model::JsonObject::new();
        arguments.insert("q".into(), "hello".into());

        let echoed = h.manager.call_tool(&id, "echo", arguments, timeout).await;
        let text = echoed.ok().and_then(|r| {
            r.content
                .first()
                .and_then(|c| c.as_text().map(|t| t.text.clone()))
        });
        assert_eq!(text.as_deref(), Some("echo: {\"q\":\"hello\"}"));

        let failed = h
            .manager
            .call_tool(&id, "fail", Default::default(), timeout)
            .await;
        assert_eq!(failed.ok().and_then(|r| r.is_error), Some(true));

        let boom = h
            .manager
            .call_tool(&id, "boom", Default::default(), timeout)
            .await;
        assert_eq!(
            boom,
            Err(CallError::Server("boom: the server failed".into()))
        );

        let unknown = h
            .manager
            .call_tool(&id, "nope", Default::default(), timeout)
            .await;
        assert_eq!(unknown, Err(CallError::Unavailable));

        h.change(Change::SetTool {
            id: id.clone(),
            tool: "off".into(),
            enabled: false,
        })
        .await;
        let off = h
            .manager
            .call_tool(&id, "off", Default::default(), timeout)
            .await;
        assert_eq!(off, Err(CallError::Unavailable));

        h.set_enabled(&id, false).await;
        let disabled = h
            .manager
            .call_tool(&id, "echo", Default::default(), timeout)
            .await;
        assert_eq!(disabled, Err(CallError::Unavailable));
    });
}

#[test]
fn turning_a_connector_off_lets_a_call_end_and_refuses_the_next() {
    let config = MockConfig::new(MockMode::Streamable).tools(&["held"]);
    let server = MockServer::start(config);
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 1).await;
        let timeout = Duration::from_secs(10);
        let call = || {
            h.manager
                .call_tool(&id, "held", Default::default(), timeout)
        };
        let off = async {
            while server.received("tools/call") == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            h.set_enabled(&id, false).await;
            let next = call().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            server.release();
            next
        };
        let (first, next) = tokio::join!(call(), off);
        assert!(first.is_ok(), "{first:?}");
        assert_eq!(next, Err(CallError::Unavailable));
    });
}

#[test]
fn deleting_a_connector_or_leaving_its_account_cuts_its_calls() {
    for (off, deleted) in [(false, true), (false, false), (true, true), (true, false)] {
        let config = MockConfig::new(MockMode::Streamable).tools(&["held"]);
        let server = MockServer::start(config);
        let h = Harness::new();
        run(async {
            let id = h.add(draft("Docs", &server.url)).await;
            h.wait_for(|s| s.enabled_tools() == 1).await;
            let timeout = Duration::from_secs(10);
            let call = h
                .manager
                .call_tool(&id, "held", Default::default(), timeout);
            let end = async {
                while server.received("tools/call") == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                if off {
                    h.set_enabled(&id, false).await;
                }
                if deleted {
                    h.remove(&id).await;
                } else {
                    h.use_realm_b();
                    h.manager.sync().await;
                }
            };
            let (cut, ()) = tokio::join!(call, end);
            assert_eq!(cut, Err(CallError::Lost), "off: {off}, deleted: {deleted}");
            server.release();
        });
    }
}

#[test]
fn the_account_left_stops_before_the_new_one_is_ready() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["held"]));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 1).await;
        let (started, starts) = std::sync::mpsc::channel();
        let (go, gone) = std::sync::mpsc::channel::<()>();
        let gone = StdMutex::new(gone);
        *h.migrate.lock().unwrap() = Some(Box::new(move |realm, own| {
            let _ = started.send(realm.hash.clone());
            let _ = gone.lock().unwrap().recv();
            own
        }));
        h.use_realm_b();
        let sync = h.manager.sync();
        let meanwhile = async {
            while starts.try_recv().is_err() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(!h.manager.inner.state.lock().await.live.contains_key(&id));
            // Back to the first one while the second gets ready.
            h.use_realm_a();
            go.send(()).unwrap();
            go.send(()).unwrap();
        };
        tokio::join!(sync, meanwhile);
        assert_eq!(starts.try_recv().as_deref(), Ok("realmA"));
        let state = h.manager.inner.state.lock().await;
        assert_eq!(state.realm.as_ref().unwrap().hash, "realmA");
        assert!(state.live.contains_key(&id));
    });
}

#[test]
fn a_dropped_call_is_cancelled_on_the_server() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["slow"]));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 1).await;
        let call = h
            .manager
            .call_tool(&id, "slow", Default::default(), Duration::from_secs(30));
        let stopped = tokio::time::timeout(Duration::from_millis(300), call).await;
        assert!(stopped.is_err(), "the call was still waiting");
        for _ in 0..250 {
            if server.received("notifications/cancelled") > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(server.received("notifications/cancelled"), 1);
    });
}

#[test]
fn a_current_server_announces_its_tool_changes() {
    let config = MockConfig::new(MockMode::Streamable).tools(&["a"]).modern();
    let server = MockServer::start(config);
    let h = Harness::new();
    run(async {
        h.add(draft("Docs", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 1).await;
        eventually(|| server.received("subscriptions/listen") == 1).await;
        server.set_tools(&["a", "b"]);
        server.notify_tools_changed();
        h.wait_for(|s| s.enabled_tools() == 2).await;
    });
}

#[test]
fn a_call_the_server_asks_about_is_repeated_with_the_answer() {
    let config = MockConfig::new(MockMode::Streamable).tools(&["confirmed"]);
    let server = MockServer::start(config.modern());
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Mail", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 1).await;
        let mut arguments = rmcp::model::JsonObject::new();
        arguments.insert("id".into(), "7".into());
        let call = |reply| {
            let timeout = Duration::from_secs(5);
            h.manager
                .call_once(&id, "confirmed", arguments.clone(), reply, &Nobody, timeout)
        };

        let Ok(CallAnswer::Asks(asked)) = call(None).await else {
            panic!("the server asks first");
        };
        let accepted = json!({"action": "accept", "content": {"choice": "ONCE"}});
        let reply = asked.reply([("approval".to_owned(), accepted)].into());
        let Ok(CallAnswer::Done(result)) = call(Some(reply)).await else {
            panic!("the server accepts the answer");
        };
        let text = &result.content[0].as_text().unwrap().text;
        for part in ["{\"id\":\"7\"}", "opaque-state", "\"choice\":\"ONCE\""] {
            assert!(text.contains(part), "{part} in {text}");
        }
    });
}

/// Answers every question with the same action, after a while.
struct Answers {
    action: Option<ElicitationAction>,
    after: Duration,
    asked: StdMutex<Vec<ElicitRequestParams>>,
}

impl Answers {
    fn new(action: Option<ElicitationAction>, after: u64) -> Self {
        Self {
            action,
            after: Duration::from_millis(after),
            asked: StdMutex::default(),
        }
    }
}

impl Asker for Answers {
    async fn ask(&self, asked: ElicitRequestParams) -> Asked {
        self.asked.lock().unwrap().push(asked);
        tokio::time::sleep(self.after).await;
        match &self.action {
            Some(action) => Asked::Answered(ElicitResult::new(action.clone())),
            None => Asked::Unsupported,
        }
    }
}

#[test]
fn a_server_with_the_earlier_protocol_asks_while_the_call_runs() {
    let config = MockConfig::new(MockMode::LegacySse).tools(&["asking", "echo"]);
    let server = MockServer::start(config);
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Mail", &server.sse_url())).await;
        h.wait_for(|s| s.enabled_tools() == 2).await;
        let call = async |asker: &Answers, timeout: u64| {
            let timeout = Duration::from_millis(timeout);
            let call = h
                .manager
                .call_once(&id, "asking", Default::default(), None, asker, timeout);
            match call.await {
                Ok(CallAnswer::Done(result)) => result.content[0].as_text().unwrap().text.clone(),
                other => panic!("{other:?}"),
            }
        };

        // The user may take longer than the call is given.
        let accepts = Answers::new(Some(ElicitationAction::Accept), 900);
        let text = call(&accepts, 600).await;
        assert!(text.contains("\"action\":\"accept\""), "{text}");
        assert_eq!(accepts.asked.lock().unwrap().len(), 1);

        let text = call(&Answers::new(None, 0), 5000).await;
        assert!(text.contains("-32602"), "{text}");
    });
}

#[test]
fn a_call_refused_until_a_page_is_visited_asks_for_it() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["login"]));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Mail", &server.url)).await;
        h.wait_for(|s| s.enabled_tools() == 1).await;
        let timeout = Duration::from_secs(5);
        let call = h
            .manager
            .call_once(&id, "login", Default::default(), None, &Nobody, timeout);
        let Ok(CallAnswer::Asks(pending)) = call.await else {
            panic!("the server asks for a page");
        };
        assert!(!pending.answers);
        assert_eq!(pending.requests.len(), 1);
    });
}
