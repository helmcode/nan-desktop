use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::connectors::model::AuthKind;
use crate::connectors::oauth::mock::{FakeBrowser, Follow};
use crate::connectors::test_support::{MemoryStore, MockConfig, MockMode, MockServer, run};

mod apps;
mod authorization;

const FAST: Backoff = Backoff {
    initial: Duration::from_millis(20),
    max: Duration::from_millis(80),
    error_after: 3,
};

struct Harness {
    manager: Manager,
    vault: &'static MemoryStore,
    active: Arc<StdMutex<Option<RealmRef>>>,
    notified: Arc<AtomicUsize>,
    browser: FakeBrowser,
    realm_a: tempfile::TempDir,
    realm_b: tempfile::TempDir,
}

impl Harness {
    fn new() -> Self {
        Self::with_http(Some(client::http_client().unwrap()))
    }

    fn with_http(http: Option<reqwest::Client>) -> Self {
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
        let manager = Manager::new(Deps {
            http,
            vault: Box::new(move || Ok(vault as &'static dyn CredentialStore)),
            realm: Box::new(move || realm_source.lock().unwrap().clone()),
            notify: Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
            backoff: FAST,
            browser: browser.browser(Duration::from_secs(3)),
        });
        Self {
            manager,
            vault,
            active,
            notified,
            browser,
            realm_a,
            realm_b,
        }
    }

    fn use_realm_b(&self) {
        *self.active.lock().unwrap() = Some(RealmRef {
            hash: "realmB".into(),
            dir: self.realm_b.path().to_path_buf(),
        });
    }

    fn use_realm_a(&self) {
        *self.active.lock().unwrap() = Some(RealmRef {
            hash: "realmA".into(),
            dir: self.realm_a.path().to_path_buf(),
        });
    }

    async fn save(&self, draft: Draft, force: bool) -> SaveOutcome {
        self.manager
            .save(SaveRequest { draft, force }, |_| async { true })
            .await
            .unwrap()
    }

    async fn change(&self, change: Change) -> Snapshot {
        self.manager.change(change).await.unwrap()
    }

    fn sign_out(&self) {
        *self.active.lock().unwrap() = None;
    }

    /// Poll the snapshot until `done` holds (5 s at most).
    async fn wait_for(&self, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        for _ in 0..250 {
            let snapshot = self.manager.snapshot().await;
            if done(&snapshot) {
                return snapshot;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("timed out: {:?}", self.manager.snapshot().await)
    }
}

fn draft(name: &str, url: &str) -> Draft {
    Draft {
        name: name.into(),
        url: url.into(),
        auth: AuthKind::None,
        ..Draft::default()
    }
}

fn bearer(name: &str, url: &str, token: &str) -> Draft {
    Draft {
        auth: AuthKind::Bearer,
        bearer: Some(token.into()),
        ..draft(name, url)
    }
}

fn saved_id(outcome: &SaveOutcome) -> String {
    match outcome {
        SaveOutcome::Saved { id, .. } => id.clone(),
        other => panic!("not saved: {other:?}"),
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
fn saving_a_reachable_connector_turns_it_on_and_lists_its_tools() {
    let server =
        MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["search", "fetch"]));
    let h = Harness::new();
    run(async {
        let outcome = h.save(draft("Docs", &server.url), false).await;
        let SaveOutcome::Saved { test, .. } = &outcome else {
            panic!("not saved: {outcome:?}");
        };
        let TestResult::Connected { tools } = test else {
            panic!("not connected: {test:?}");
        };
        assert_eq!(tools.len(), 2);

        let snapshot = h
            .wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let card = &snapshot.connectors[0];
        assert!(card.enabled && card.owner);
        assert_eq!(card.origin, Origin::Mine);
        assert_eq!(card.permission_mode, PermissionMode::Ask);
        assert_eq!(card.tools.len(), 2);
        assert_eq!(snapshot.enabled_tools, 2);
        assert_eq!(snapshot.tool_warning_limit, TOOL_WARNING_LIMIT);
        assert!(h.notified.load(Ordering::SeqCst) > 0);

        let stored = store::load(h.realm_a.path());
        assert_eq!(stored.connectors.len(), 1);
        assert!(stored.prefs[&card.id].enabled);
    });
}

#[test]
fn invalid_drafts_come_back_as_field_errors() {
    let h = Harness::new();
    run(async {
        let outcome = h.save(draft("", "http://example.com"), false).await;
        let SaveOutcome::Invalid { errors } = outcome else {
            panic!("expected errors");
        };
        let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, vec!["name", "url"]);
        assert!(h.manager.snapshot().await.connectors.is_empty());
    });
}

#[test]
fn a_failed_test_saves_nothing_and_save_anyway_stores_it() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    server.set_down(true);
    let url = server.url.clone();
    let h = Harness::new();
    run(async {
        let outcome = h.save(draft("Down", &url), false).await;
        assert_eq!(
            outcome,
            SaveOutcome::NotSaved {
                test: TestResult::Failed {
                    reason: FailReason::Unreachable
                }
            }
        );
        assert!(h.manager.snapshot().await.connectors.is_empty());
        assert!(!h.realm_a.path().join("connectors.json").exists());

        let outcome = h.save(draft("Down", &url), true).await;
        assert!(matches!(
            outcome,
            SaveOutcome::Saved {
                test: TestResult::Skipped,
                ..
            }
        ));
        h.wait_for(|s| {
            status_of(s, 0)
                == Some(Status::Error {
                    reason: FailReason::Unreachable,
                })
        })
        .await;
    });
}

#[test]
fn an_unreachable_server_recovers_when_it_comes_back() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    server.set_down(true);
    let url = server.url.clone();
    let h = Harness::new();
    run(async {
        h.save(draft("Later", &url), true).await;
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
        let outcome = h.save(automatic, false).await;
        assert!(matches!(
            outcome,
            SaveOutcome::Saved {
                test: TestResult::NeedsAuthorization,
                ..
            }
        ));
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
        let id = saved_id(&h.save(bearer("Api", &server.url, "s3cret"), false).await);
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
fn a_wrong_token_is_reported_and_not_saved() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer right"),
    );
    let h = Harness::new();
    run(async {
        assert_eq!(
            h.save(bearer("Api", &server.url, "wrong"), false).await,
            SaveOutcome::NotSaved {
                test: TestResult::Failed {
                    reason: FailReason::CredentialsRejected
                }
            }
        );
        assert!(h.vault.is_empty());
    });
}

#[test]
fn another_account_sees_only_its_own_connectors() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        h.save(draft("Mine", &server.url), false).await;
        h.use_realm_b();
        h.manager.sync().await;
        assert!(h.manager.snapshot().await.connectors.is_empty());
        let outcome = h.save(draft("Mine", &server.url), false).await;
        assert!(matches!(outcome, SaveOutcome::Saved { .. }));
        h.use_realm_a();
        h.manager.sync().await;
        assert_eq!(h.manager.snapshot().await.connectors.len(), 1);
    });
}

#[test]
fn after_a_vault_reset_connectors_stay_but_need_credentials() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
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
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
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
fn editing_with_a_blank_token_keeps_the_stored_one() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
        let edit = Draft {
            id: Some(id.clone()),
            bearer: None,
            ..bearer("Api renamed", &server.url, "")
        };
        let outcome = h.save(edit, false).await;
        assert_eq!(saved_id(&outcome), id);
        let snapshot = h
            .wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        assert_eq!(snapshot.connectors[0].name, "Api renamed");
    });
}

#[test]
fn delete_removes_the_connector_and_its_secrets() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
        let snapshot = h.change(Change::Delete { id }).await;
        assert!(snapshot.connectors.is_empty());
        assert!(h.vault.is_empty());
        assert!(store::load(h.realm_a.path()).connectors.is_empty());
    });
}

#[test]
fn switches_and_modes_are_stored_in_the_realm() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["a", "b"]));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| s.enabled_tools == 2).await;
        let snapshot = h
            .change(Change::SetTool {
                id: id.clone(),
                tool: "a".into(),
                enabled: false,
            })
            .await;
        assert_eq!(snapshot.enabled_tools, 1);
        assert!(!snapshot.connectors[0].tools[0].enabled);
        h.change(Change::SetMode {
            id: id.clone(),
            mode: PermissionMode::Allow,
        })
        .await;
        h.change(Change::SetDefaultMode {
            mode: PermissionMode::Allow,
        })
        .await;
        let stored = store::load(h.realm_a.path());
        assert_eq!(stored.default_mode, PermissionMode::Allow);
        assert_eq!(stored.prefs[&id].permission_mode, PermissionMode::Allow);
        assert!(stored.prefs[&id].disabled_tools.contains("a"));

        let second = saved_id(&h.save(draft("Second", &server.url), false).await);
        assert_eq!(
            store::load(h.realm_a.path()).prefs[&second].permission_mode,
            PermissionMode::Allow
        );
    });
}

#[test]
fn turning_a_connector_off_ends_its_session() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let snapshot = h
            .change(Change::SetEnabled {
                id: id.clone(),
                enabled: false,
            })
            .await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::Off));
        assert!(snapshot.connectors[0].tools.is_empty());
        assert_eq!(snapshot.enabled_tools, 0);
        h.change(Change::SetEnabled { id, enabled: true }).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
    });
}

#[test]
fn refresh_lists_the_tools_again() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["a"]));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        server.set_tools(&["a", "b", "c"]);
        h.change(Change::RefreshTools { id }).await;
        h.wait_for(|s| s.enabled_tools == 3).await;
    });
}

#[test]
fn a_tools_list_changed_notification_refreshes_the_tools() {
    let server = MockServer::start(MockConfig::new(MockMode::LegacySse).tools(&["a"]));
    let h = Harness::new();
    run(async {
        h.save(draft("Legacy", &server.sse_url()), false).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected) && s.enabled_tools == 1)
            .await;
        server.set_tools(&["a", "b"]);
        server.notify_tools_changed();
        h.wait_for(|s| s.enabled_tools == 2).await;
    });
}

#[test]
fn signed_out_there_is_nothing_to_manage() {
    let h = Harness::new();
    *h.active.lock().unwrap() = None;
    run(async {
        h.manager.sync().await;
        assert!(h.manager.snapshot().await.connectors.is_empty());
        assert!(
            h.manager
                .save(
                    SaveRequest {
                        draft: draft("Docs", "https://a.test"),
                        force: true,
                    },
                    |_| async { true }
                )
                .await
                .is_err()
        );
    });
}

/// Poll `done` for up to 5 s.
async fn eventually(done: impl Fn() -> bool) {
    for _ in 0..250 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition never held");
}

#[test]
fn editing_to_a_new_origin_needs_the_secrets_again_and_never_sends_the_old_ones() {
    let first = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer old"),
    );
    let second = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(bearer("Api", &first.url, "old"), false).await);
        for force in [false, true] {
            let moved = Draft {
                id: Some(id.clone()),
                bearer: None,
                ..bearer("Api", &second.url, "")
            };
            let SaveOutcome::Invalid { errors } = h.save(moved, force).await else {
                panic!("a blank token was accepted for a new origin");
            };
            assert_eq!(errors[0].field, "bearer");
            assert_eq!(errors[0].code, "required");
        }
        assert!(second.header_values("authorization").is_empty());

        let moved = Draft {
            id: Some(id.clone()),
            ..bearer("Api", &second.url, "new")
        };
        assert_eq!(saved_id(&h.save(moved, false).await), id);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        assert!(
            second
                .header_values("authorization")
                .iter()
                .all(|v| v == "Bearer new")
        );
        assert_eq!(
            h.vault
                .get(&format!("connector:realmA:{id}:bearer"))
                .unwrap()
                .as_deref(),
            Some("new")
        );
    });
}

#[test]
fn editing_a_connector_that_is_off_keeps_it_off() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.change(Change::SetEnabled {
            id: id.clone(),
            enabled: false,
        })
        .await;
        // Requests the stopped session had already sent may still arrive.
        let mut before = server.posts_to("/mcp");
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let now = server.posts_to("/mcp");
            if now == before {
                break;
            }
            before = now;
        }
        let edit = Draft {
            id: Some(id.clone()),
            ..draft("Docs renamed", &server.url)
        };
        assert_eq!(saved_id(&h.save(edit, true).await), id);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let snapshot = h.manager.snapshot().await;
        assert_eq!(snapshot.connectors[0].name, "Docs renamed");
        assert!(!snapshot.connectors[0].enabled);
        assert_eq!(status_of(&snapshot, 0), Some(Status::Off));
        assert!(!store::load(h.realm_a.path()).prefs[&id].enabled);
        assert_eq!(server.posts_to("/mcp"), before);
    });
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
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
        let dir = h.realm_a.path();
        let stored = std::fs::read_to_string(dir.join("connectors.json")).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();

        let mode = Change::SetMode {
            id: id.clone(),
            mode: PermissionMode::Allow,
        };
        assert!(h.manager.change(mode).await.is_err());
        assert!(
            h.manager
                .change(Change::Delete { id: id.clone() })
                .await
                .is_err()
        );
        let snapshot = h.manager.snapshot().await;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(snapshot.connectors.len(), 1);
        assert_eq!(snapshot.connectors[0].permission_mode, PermissionMode::Ask);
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

#[cfg(unix)]
#[test]
fn a_failed_write_after_an_edit_never_sends_the_new_token_to_the_old_server() {
    use std::os::unix::fs::PermissionsExt;

    let first = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer old"),
    );
    let second = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(bearer("Api", &first.url, "old"), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let dir = h.realm_a.path();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();

        let moved = Draft {
            id: Some(id.clone()),
            ..bearer("Api", &second.url, "new")
        };
        let saved = h
            .manager
            .save(
                SaveRequest {
                    draft: moved,
                    force: false,
                },
                |_| async { true },
            )
            .await;
        let snapshot = h
            .wait_for(|s| {
                status_of(s, 0)
                    == Some(Status::Error {
                        reason: FailReason::MissingCredentials,
                    })
            })
            .await;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(saved.is_err());
        assert_eq!(snapshot.connectors[0].url, first.url);
        assert!(
            first
                .header_values("authorization")
                .iter()
                .all(|v| v == "Bearer old")
        );
        assert!(
            h.vault
                .get(&format!("connector:realmA:{id}:bearer"))
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn an_edit_of_a_connector_deleted_meanwhile_is_not_found() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable)
            .require("authorization", "Bearer tok")
            .delay_lists(400),
    );
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
        let edit = Draft {
            id: Some(id.clone()),
            ..bearer("Api renamed", &server.url, "tok")
        };
        let editing = h.manager.save(
            SaveRequest {
                draft: edit,
                force: false,
            },
            |_| async { true },
        );
        let deleting = async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            h.manager.change(Change::Delete { id: id.clone() }).await
        };
        let (edited, deleted) = tokio::join!(editing, deleting);
        assert!(deleted.is_ok());
        assert_eq!(edited.err().as_deref(), Some(NOT_FOUND));
        assert!(h.manager.snapshot().await.connectors.is_empty());
        assert!(store::load(h.realm_a.path()).connectors.is_empty());
        assert!(h.vault.is_empty());
    });
}

#[test]
fn two_saves_with_the_same_name_store_one_connector() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).delay_lists(200));
    let h = Harness::new();
    run(async {
        let (a, b) = tokio::join!(
            h.save(draft("Docs", &server.url), false),
            h.save(draft("docs", &server.url), false)
        );
        let saved = [&a, &b]
            .iter()
            .filter(|o| matches!(o, SaveOutcome::Saved { .. }))
            .count();
        assert_eq!(saved, 1, "{a:?} {b:?}");
        assert!([&a, &b].iter().any(|o| matches!(
            o,
            SaveOutcome::Invalid { errors } if errors[0].code == "taken"
        )));
        assert_eq!(store::load(h.realm_a.path()).connectors.len(), 1);
    });
}

#[test]
fn a_hanging_tools_changed_refresh_does_not_keep_the_session_alive() {
    let server = MockServer::start(MockConfig::new(MockMode::LegacySse).hang_lists_after(2));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Legacy", &server.sse_url()), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        server.notify_tools_changed();
        eventually(|| server.lists() == 3).await;
        h.change(Change::SetEnabled { id, enabled: false }).await;
        eventually(|| server.streams_closed() == 2).await;
    });
}

#[test]
fn a_hanging_refresh_does_not_keep_the_session_alive() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).hang_lists_after(2));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.change(Change::RefreshTools { id: id.clone() }).await;
        eventually(|| server.lists() == 3).await;
        h.change(Change::SetEnabled { id, enabled: false }).await;
        eventually(|| server.abandoned() == 1).await;
    });
}

#[test]
fn a_stateless_server_that_went_away_is_noticed_on_refresh() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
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
        assert!(matches!(
            h.save(automatic, false).await,
            SaveOutcome::Saved {
                test: TestResult::NeedsAuthorization,
                ..
            }
        ));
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
        h.save(draft("Legacy", &server.sse_url()), false).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.sign_out();
        h.manager.sync().await;
        assert!(h.manager.snapshot().await.connectors.is_empty());
        eventually(|| server.streams_closed() == 2).await;
    });
}

#[test]
fn without_an_http_client_nothing_connects() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::with_http(None);
    run(async {
        assert_eq!(
            h.save(draft("Docs", &server.url), false).await,
            SaveOutcome::NotSaved {
                test: TestResult::Failed {
                    reason: FailReason::Other
                }
            }
        );
        h.save(draft("Docs", &server.url), true).await;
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
        h.save(draft("Legacy", &server.sse_url()), true).await;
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
        let id = saved_id(&h.save(bearer("Api", &server.url, "tok"), false).await);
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
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| s.enabled_tools == 3).await;
        h.change(Change::SetTool {
            id: id.clone(),
            tool: "hidden".into(),
            enabled: false,
        })
        .await;
        h.save(draft("Locked", &down.url), true).await;
        h.wait_for(|s| status_of(s, 1) == Some(Status::NeedsAuthorization))
            .await;

        let offer = h.manager.chat_offer().await;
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
        // The destructive annotation is read from the current listing.
        let destructive = |tool: &'static str| {
            let manager = h.manager.clone();
            let id = id.clone();
            async move {
                manager
                    .permission(&id, tool)
                    .await
                    .and_then(|p| p.destructive)
            }
        };
        assert_eq!(destructive("delete_all").await, Some(true));
        assert_eq!(destructive("search").await, Some(false));
        assert_eq!(destructive("nope").await, None);

        h.save(draft("Pending", &pending.url), true).await;
        h.wait_for(|s| status_of(s, 2) == Some(Status::Connecting))
            .await;
        assert_eq!(h.manager.chat_offer().await.connecting, ["Pending"]);
    });
}

#[test]
fn tool_calls_reach_the_server_and_errors_come_back() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).tools(&["echo", "fail", "boom", "off"]),
    );
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| s.enabled_tools == 4).await;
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

        h.change(Change::SetEnabled {
            id: id.clone(),
            enabled: false,
        })
        .await;
        let disabled = h
            .manager
            .call_tool(&id, "echo", Default::default(), timeout)
            .await;
        assert_eq!(disabled, Err(CallError::Unavailable));
    });
}

#[test]
fn allow_for_session_lasts_until_ask_mode_or_another_realm() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        let permission = h.manager.permission(&id, "echo").await;
        assert_eq!(
            permission.map(|p| (p.mode, p.session_allowed)),
            Some((PermissionMode::Ask, false))
        );
        h.change(Change::AllowForSession { id: id.clone() }).await;
        assert_eq!(
            h.manager
                .permission(&id, "echo")
                .await
                .map(|p| p.session_allowed),
            Some(true)
        );
        // Never stored.
        let stored = store::load(h.realm_a.path());
        assert_eq!(stored.prefs[&id].permission_mode, PermissionMode::Ask);

        h.change(Change::SetMode {
            id: id.clone(),
            mode: PermissionMode::Ask,
        })
        .await;
        assert_eq!(
            h.manager
                .permission(&id, "echo")
                .await
                .map(|p| p.session_allowed),
            Some(false)
        );

        h.change(Change::AllowForSession { id: id.clone() }).await;
        h.use_realm_b();
        h.manager.sync().await;
        h.use_realm_a();
        h.manager.sync().await;
        assert_eq!(
            h.manager
                .permission(&id, "echo")
                .await
                .map(|p| p.session_allowed),
            Some(false)
        );
        let missing = h
            .manager
            .change(Change::AllowForSession { id: "nope".into() })
            .await;
        assert!(missing.is_err());
    });
}

#[test]
fn a_dropped_call_is_cancelled_on_the_server() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["slow"]));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.wait_for(|s| s.enabled_tools == 1).await;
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
fn allowing_a_connector_needs_the_native_confirmation_and_is_audited() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        let asked = StdMutex::new(Vec::new());
        let answer = |yes: bool| {
            let asked = &asked;
            move |confirmation: Confirmation| {
                asked.lock().unwrap().push(confirmation);
                std::future::ready(yes)
            }
        };
        let set_mode = |mode| Change::SetMode {
            id: id.clone(),
            mode,
        };
        let audited = || {
            crate::tools::audit::tail(h.realm_a.path(), 50)
                .unwrap_or_default()
                .into_iter()
                .filter(|e| e.event == "settings" && e.action == "connector_mode")
                .filter_map(|e| e.detail)
                .collect::<Vec<_>>()
        };

        let declined = h
            .manager
            .change_confirmed(set_mode(PermissionMode::Allow), answer(false))
            .await;
        assert_eq!(declined.err().as_deref(), Some("declined"));
        let session = h
            .manager
            .change_confirmed(Change::AllowForSession { id: id.clone() }, answer(false))
            .await;
        assert_eq!(session.err().as_deref(), Some("declined"));
        let permission = h.manager.permission(&id, "echo").await;
        assert_eq!(
            permission.map(|p| (p.mode, p.session_allowed)),
            Some((PermissionMode::Ask, false))
        );
        assert_eq!(
            store::load(h.realm_a.path()).prefs[&id].permission_mode,
            PermissionMode::Ask
        );
        assert!(audited().is_empty());
        assert_eq!(
            *asked.lock().unwrap(),
            [
                Confirmation {
                    connector: "Docs".into(),
                    session: false
                },
                Confirmation {
                    connector: "Docs".into(),
                    session: true
                }
            ]
        );

        h.manager
            .change_confirmed(set_mode(PermissionMode::Allow), answer(true))
            .await
            .unwrap();
        assert_eq!(
            store::load(h.realm_a.path()).prefs[&id].permission_mode,
            PermissionMode::Allow
        );
        assert_eq!(audited(), ["connector \"Docs\" (127.0.0.1): allow"]);

        // Already allowed, and back to asking: nothing to confirm.
        asked.lock().unwrap().clear();
        h.manager
            .change_confirmed(Change::AllowForSession { id: id.clone() }, answer(false))
            .await
            .unwrap();
        h.manager
            .change_confirmed(set_mode(PermissionMode::Ask), answer(false))
            .await
            .unwrap();
        assert!(asked.lock().unwrap().is_empty());
        assert_eq!(
            audited()[1..],
            [
                "connector \"Docs\" (127.0.0.1): allow for this session",
                "connector \"Docs\" (127.0.0.1): ask"
            ]
        );
    });
}

/// The `connector_mode` audit details written in `dir`.
fn mode_audit(dir: &std::path::Path) -> Vec<String> {
    crate::tools::audit::tail(dir, 50)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.event == "settings" && e.action == settings::AUDIT_ACTION)
        .filter_map(|e| e.detail)
        .collect()
}

#[test]
fn a_new_connector_starts_without_asking_only_after_the_native_confirmation() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        h.manager
            .change_confirmed(
                Change::SetDefaultMode {
                    mode: PermissionMode::Allow,
                },
                |_| async { panic!("the default mode needs no confirmation") },
            )
            .await
            .unwrap();
        assert_eq!(mode_audit(h.realm_a.path()), ["new connectors: allow"]);

        let asked = StdMutex::new(Vec::new());
        let answer = |yes: bool| {
            let asked = &asked;
            move |confirmation: Confirmation| {
                asked.lock().unwrap().push(confirmation);
                std::future::ready(yes)
            }
        };
        let save = |name: &str, yes: bool| {
            h.manager.save(
                SaveRequest {
                    draft: draft(name, &server.url),
                    force: false,
                },
                answer(yes),
            )
        };
        let declined = saved_id(&save("Docs", false).await.unwrap());
        let accepted = saved_id(&save("Wiki", true).await.unwrap());
        let prefs = store::load(h.realm_a.path()).prefs;
        assert_eq!(prefs[&declined].permission_mode, PermissionMode::Ask);
        assert_eq!(prefs[&accepted].permission_mode, PermissionMode::Allow);
        assert_eq!(
            *asked.lock().unwrap(),
            [
                Confirmation {
                    connector: "Docs".into(),
                    session: false
                },
                Confirmation {
                    connector: "Wiki".into(),
                    session: false
                }
            ]
        );
        assert_eq!(
            mode_audit(h.realm_a.path())[1..],
            ["connector \"Wiki\" (127.0.0.1): allow (new connector)"]
        );

        // An edit asks nothing and keeps the mode.
        asked.lock().unwrap().clear();
        let edit = Draft {
            id: Some(accepted.clone()),
            ..draft("Wiki renamed", &server.url)
        };
        h.manager
            .save(
                SaveRequest {
                    draft: edit,
                    force: false,
                },
                answer(false),
            )
            .await
            .unwrap();
        assert!(asked.lock().unwrap().is_empty());
        assert_eq!(
            store::load(h.realm_a.path()).prefs[&accepted].permission_mode,
            PermissionMode::Allow
        );
    });
}

#[test]
fn moving_a_connector_that_runs_without_asking_to_another_host_asks_again() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let other_port = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let allowed = saved_id(&h.save(draft("Docs", &server.url), false).await);
        let session = saved_id(&h.save(draft("Wiki", &server.url), false).await);
        h.change(Change::SetMode {
            id: allowed.clone(),
            mode: PermissionMode::Allow,
        })
        .await;
        h.change(Change::AllowForSession {
            id: session.clone(),
        })
        .await;

        // Another port of the same host keeps the mode.
        let same_host = Draft {
            id: Some(allowed.clone()),
            ..draft("Docs", &other_port.url)
        };
        h.save(same_host, false).await;
        assert_eq!(
            store::load(h.realm_a.path()).prefs[&allowed].permission_mode,
            PermissionMode::Allow
        );

        let moved = server.url.replace("127.0.0.1", "localhost");
        for id in [&allowed, &session] {
            let name = if *id == allowed { "Docs" } else { "Wiki" };
            let edit = Draft {
                id: Some(id.clone()),
                ..draft(name, &moved)
            };
            h.save(edit, true).await;
            let permission = h.manager.permission(id, "echo").await;
            assert_eq!(
                permission.map(|p| (p.mode, p.session_allowed)),
                Some((PermissionMode::Ask, false))
            );
            assert_eq!(
                store::load(h.realm_a.path()).prefs[id].permission_mode,
                PermissionMode::Ask
            );
        }
        let audit = mode_audit(h.realm_a.path());
        assert_eq!(
            audit[audit.len() - 2..],
            [
                "connector \"Docs\" (localhost): ask (its address moved to another host)",
                "connector \"Wiki\" (localhost): ask (its address moved to another host)"
            ]
        );
    });
}

#[test]
fn the_confirmation_is_decided_on_the_realm_that_is_active_now() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.change(Change::SetMode {
            id: id.clone(),
            mode: PermissionMode::Allow,
        })
        .await;
        // Realm B holds the same connector, asking.
        let mut file = store::load(h.realm_a.path());
        file.prefs.get_mut(&id).unwrap().permission_mode = PermissionMode::Ask;
        store::save(h.realm_b.path(), &file).unwrap();

        // The app switched to realm B and nothing synced yet.
        h.use_realm_b();
        let asked = AtomicUsize::new(0);
        let declined = h
            .manager
            .change_confirmed(
                Change::SetMode {
                    id: id.clone(),
                    mode: PermissionMode::Allow,
                },
                |_| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    std::future::ready(false)
                },
            )
            .await;
        assert_eq!(declined.err().as_deref(), Some(settings::DECLINED));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert_eq!(
            store::load(h.realm_b.path()).prefs[&id].permission_mode,
            PermissionMode::Ask
        );
        assert!(mode_audit(h.realm_b.path()).is_empty());

        // A connector that is not there is an error, not a silent change.
        let missing = h
            .manager
            .change_confirmed(
                Change::SetMode {
                    id: "missing".into(),
                    mode: PermissionMode::Allow,
                },
                |_| async { true },
            )
            .await;
        assert!(missing.is_err());
        h.sign_out();
        let signed_out = h
            .manager
            .change_confirmed(
                Change::SetDefaultMode {
                    mode: PermissionMode::Allow,
                },
                |_| async { true },
            )
            .await;
        assert_eq!(signed_out.err().as_deref(), Some(SIGNED_OUT));
    });
}

#[test]
fn a_permission_change_that_cannot_be_audited_is_not_applied() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        h.change(Change::SetDefaultMode {
            mode: PermissionMode::Allow,
        })
        .await;
        // A directory where the audit log goes: every append fails.
        std::fs::create_dir(h.realm_a.path().join(crate::tools::audit::AUDIT_FILE)).unwrap();

        let set_mode = h
            .manager
            .change_confirmed(
                Change::SetMode {
                    id: id.clone(),
                    mode: PermissionMode::Allow,
                },
                |_| async { true },
            )
            .await;
        assert!(set_mode.is_err());
        let session = h
            .manager
            .change_confirmed(Change::AllowForSession { id: id.clone() }, |_| async {
                true
            })
            .await;
        assert!(session.is_err());
        let default = h
            .manager
            .change_confirmed(
                Change::SetDefaultMode {
                    mode: PermissionMode::Ask,
                },
                |_| async { true },
            )
            .await;
        assert!(default.is_err());
        let new = h
            .manager
            .save(
                SaveRequest {
                    draft: draft("Wiki", &server.url),
                    force: false,
                },
                |_| async { true },
            )
            .await;
        assert!(new.is_err());

        let file = store::load(h.realm_a.path());
        assert_eq!(file.default_mode, PermissionMode::Allow);
        assert_eq!(file.connectors.len(), 1);
        assert_eq!(file.prefs[&id].permission_mode, PermissionMode::Ask);
        let permission = h.manager.permission(&id, "echo").await;
        assert_eq!(
            permission.map(|p| (p.mode, p.session_allowed)),
            Some((PermissionMode::Ask, false))
        );
    });
}

#[test]
fn a_confirmation_does_not_carry_over_to_a_connector_moved_while_it_was_asked() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Docs", &server.url), false).await);
        let moved = Draft {
            id: Some(id.clone()),
            ..draft("Docs", &server.url.replace("127.0.0.1", "localhost"))
        };
        let result = h
            .manager
            .change_confirmed(
                Change::SetMode {
                    id: id.clone(),
                    mode: PermissionMode::Allow,
                },
                |_| async {
                    h.save(moved, true).await;
                    true
                },
            )
            .await;

        assert_eq!(result.err().as_deref(), Some(settings::CHANGED));
        assert_eq!(
            store::load(h.realm_a.path()).prefs[&id].permission_mode,
            PermissionMode::Ask
        );
        assert!(mode_audit(h.realm_a.path()).is_empty());
    });
}

#[test]
fn a_new_connector_that_fails_to_store_is_audited_as_an_error() {
    let server = MockServer::start(
        MockConfig::new(MockMode::Streamable).require("authorization", "Bearer tok"),
    );
    let h = Harness::new();
    run(async {
        h.change(Change::SetDefaultMode {
            mode: PermissionMode::Allow,
        })
        .await;
        h.vault.set_failing(true);
        let saved = h
            .manager
            .save(
                SaveRequest {
                    draft: bearer("Api", &server.url, "tok"),
                    force: true,
                },
                |_| async { true },
            )
            .await;
        h.vault.set_failing(false);

        assert!(saved.is_err());
        assert!(store::load(h.realm_a.path()).connectors.is_empty());
        let outcomes: Vec<(String, String)> = crate::tools::audit::tail(h.realm_a.path(), 50)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.event == "settings" && e.action == settings::AUDIT_ACTION)
            .map(|e| (e.outcome, e.detail.unwrap_or_default()))
            .collect();
        let detail = "connector \"Api\" (127.0.0.1): allow (new connector)";
        assert_eq!(
            outcomes,
            [
                ("ok".into(), detail.into()),
                ("error".into(), detail.into())
            ]
        );
    });
}
