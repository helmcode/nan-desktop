//! OAuth: authorizing in the browser, refreshing tokens and signing out.

use std::collections::HashMap;

use rmcp::model::{CallToolResult, JsonObject};

use super::*;
use crate::connectors::manager::calls::CallError;
use crate::connectors::oauth::{ClientSettings, Login};
use rmcp::transport::auth::AuthError;

pub(crate) use crate::connectors::oauth::AuthorizeOutcome;
pub(crate) use crate::connectors::oauth::mock::MockAuth;

pub(crate) fn oauth_server(auth: MockAuth) -> (MockServer, Arc<MockAuth>) {
    oauth_server_in(MockMode::Streamable, auth)
}

fn oauth_server_in(mode: MockMode, auth: MockAuth) -> (MockServer, Arc<MockAuth>) {
    let auth = Arc::new(auth);
    let server = MockServer::start(MockConfig::new(mode).oauth(&auth));
    (server, auth)
}

/// The vault account of connector `id` that holds `kind` in realm A.
fn account(id: &str, kind: &str) -> String {
    format!("connector:realmA:{id}:{kind}")
}

/// The stored tokens of connector `id`.
fn tokens(h: &Harness, id: &str) -> Option<String> {
    h.vault.get(&account(id, "oauth")).unwrap()
}

/// The stored client secret of connector `id`.
fn client_secret(h: &Harness, id: &str) -> Option<String> {
    h.vault.get(&account(id, "oauth_secret")).unwrap()
}

/// The first token request the server received with grant type `grant`.
fn token_form(auth: &MockAuth, grant: &str) -> Option<HashMap<String, String>> {
    auth.token_forms()
        .into_iter()
        .find(|form| form.get("grant_type").map(String::as_str) == Some(grant))
}

/// Starts authorizing connector `id` without waiting for the outcome.
pub(crate) fn authorize_in_background(
    h: &Harness,
    id: &str,
) -> tauri::async_runtime::JoinHandle<Result<AuthorizeOutcome, String>> {
    let (manager, id) = (h.manager.clone(), id.to_owned());
    tauri::async_runtime::spawn(async move { manager.authorize(&id).await })
}

/// Starts refreshing the tokens of connector `id` without waiting.
pub(crate) async fn refresh_in_background(
    h: &Harness,
    id: &str,
    url: &str,
) -> tauri::async_runtime::JoinHandle<Result<(), AuthError>> {
    let login = Login {
        vault: h.vault,
        account: account(id, "oauth"),
        secret_account: None,
        built_in: None,
    };
    let http = client::http_client().unwrap();
    let refreshing = login.client(&http, url).await.unwrap().unwrap();
    tauri::async_runtime::spawn(async move {
        let manager = refreshing.auth_manager.lock().await;
        manager.refresh_token().await.map(|_| ())
    })
}

/// The `scope` parameter of the first authorization page opened.
fn requested_scope(auth: &MockAuth) -> Option<String> {
    let query = auth.authorize_queries()[0].clone();
    let url = reqwest::Url::parse(&format!("http://page.test/?{query}")).unwrap();
    url.query_pairs()
        .find(|(key, _)| key == "scope")
        .map(|(_, value)| value.into_owned())
}

async fn call_echo(manager: &Manager, id: &str) -> Result<CallToolResult, CallError> {
    manager
        .call_tool(id, "echo", JsonObject::new(), Duration::from_secs(5))
        .await
}

/// How a test changes a connector while its tokens are on their way.
#[derive(Debug, Clone, Copy)]
enum Invalidation {
    SignOut,
    Delete,
}

const INVALIDATIONS: [Invalidation; 2] = [Invalidation::SignOut, Invalidation::Delete];

async fn invalidate(h: &Harness, id: &str, how: Invalidation) {
    match how {
        Invalidation::SignOut => {
            h.change(Change::SignOut { id: id.into() }).await;
        }
        Invalidation::Delete => {
            h.remove(id).await;
        }
    }
}

pub(crate) fn automatic(url: &str) -> Draft {
    Draft {
        auth: AuthKind::Automatic,
        ..draft("OAuth", url)
    }
}

/// A connector whose client secret makes the authorization read the vault.
fn with_client_secret(url: &str) -> Draft {
    Draft {
        oauth_client_id: Some("app".into()),
        oauth_client_secret: Some("s3cret-cs".into()),
        ..automatic(url)
    }
}

/// Save `draft` and wait for the card to ask for authorization.
async fn added(h: &Harness, draft: Draft) -> String {
    let id = h.add(draft).await;
    h.wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
        .await;
    id
}

/// Add and authorize a connector, and wait until it is connected.
async fn authorized(h: &Harness, draft: Draft) -> String {
    let id = added(h, draft).await;
    assert_eq!(
        h.manager.authorize(&id).await.unwrap(),
        AuthorizeOutcome::Authorized
    );
    h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
        .await;
    id
}

#[test]
fn reloading_removes_pending_setup_and_its_client_secret() -> Result<(), String> {
    let h = Harness::with_http(None);
    let dir = h.realm_a.path();
    let file = serde_json::json!({
        "connectors": [
            {"id":"pending", "name":"New", "url":"https://new.example/mcp",
             "oauth":{"client_id":"app", "has_secret":true}},
            {"id":"completed", "name":"Done", "url":"https://done.example/mcp"},
            {"id":"existing", "name":"Existing", "url":"https://existing.example/mcp"}
        ],
        "prefs": {
            "pending":{"enabled":true, "pending_setup":true},
            "completed":{"enabled":true, "pending_setup":true},
            "existing":{"enabled":false}
        }
    });
    std::fs::write(dir.join("connectors.json"), file.to_string()).map_err(|e| e.to_string())?;
    h.vault
        .set_many(&[
            (&account("pending", "oauth_secret"), "test"),
            (&account("completed", "oauth"), "stored"),
        ])
        .map_err(|e| e.to_string())?;
    run(h.manager.sync());
    let snapshot = run(h.all());
    assert_eq!(snapshot.connectors.len(), 2);
    assert_eq!(snapshot.connectors[0].id, "completed");
    assert_eq!(snapshot.connectors[1].id, "existing");
    assert!(client_secret(&h, "pending").is_none());
    assert!(tokens(&h, "completed").is_some());
    let stored = store::load(dir);
    assert!(!stored.prefs.contains_key("pending"));
    assert!(!stored.prefs["completed"].pending_setup);
    Ok(())
}

#[test]
fn stored_tokens_keep_authorization_when_clearing_pending_setup_fails() -> Result<(), String> {
    let h = Harness::with_http(None);
    run(async {
        let id = h.add(automatic("https://example.test/mcp")).await;
        let dir = h.realm_a.path();
        let mut state = h.manager.inner.state.lock().await;
        let realm = state.realm.clone().ok_or(SIGNED_OUT)?;
        prefs_mut(&mut state.file, &id)?.pending_setup = true;
        store::save(dir, &state.file)?;
        let generation = state.live[&id].generation;
        drop(state);
        h.vault
            .set_many(&[(&account(&id, "oauth"), "stored")])
            .map_err(|e| e.to_string())?;
        let path = dir.join("connectors.json");
        let backup = dir.join("pending.json");
        std::fs::rename(&path, &backup).map_err(|e| e.to_string())?;
        std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        let notifications = h.notified.load(Ordering::SeqCst);
        let outcome = h
            .manager
            .finish_authorization(&id, generation, realm, Ok(AuthorizeOutcome::Authorized))
            .await;
        assert_eq!(outcome, Ok(AuthorizeOutcome::Authorized));
        assert!(h.notified.load(Ordering::SeqCst) > notifications);
        let state = h.manager.inner.state.lock().await;
        assert!(!state.file.prefs[&id].pending_setup);
        assert!(state.live[&id].generation > generation);
        drop(state);

        std::fs::remove_dir(&path).map_err(|e| e.to_string())?;
        std::fs::rename(&backup, &path).map_err(|e| e.to_string())?;
        assert!(store::load(dir).prefs[&id].pending_setup);
        h.reload_realm_a().await;
        assert!(!store::load(dir).prefs[&id].pending_setup);
        assert!(tokens(&h, &id).is_some());
        Ok(())
    })
}

#[test]
fn reloading_keeps_a_completed_connector_after_sign_out() {
    let (server, _auth) = oauth_server(MockAuth::new());
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        h.change(Change::SignOut { id: id.clone() }).await;
        h.reload_realm_a().await;
        let snapshot = h.all().await;
        assert_eq!(snapshot.connectors.len(), 1);
        assert_eq!(snapshot.connectors[0].id, id);
    });
}

#[test]
fn dynamic_registration_authorizes_and_connects() {
    let (server, auth) = oauth_server(MockAuth::new());
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        let snapshot = h.all().await;
        assert_eq!(snapshot.connectors[0].tools.len(), 1);
        assert_eq!(auth.registrations(), 1);
        assert_eq!(auth.grants(), 1);
        assert_eq!(h.browser.opened().len(), 1);
        let query = &auth.authorize_queries()[0];
        assert!(query.contains("code_challenge_method=S256"));
        assert!(query.contains("resource="));
        eventually(|| {
            h.browser
                .pages()
                .iter()
                .any(|page| page.contains("Done, you can go back to the app."))
        })
        .await;

        assert!(tokens(&h, &id).is_some_and(|json| json.contains("access-")));
        let file = std::fs::read_to_string(h.realm_a.path().join("connectors.json")).unwrap();
        assert!(!file.contains("access-") && !file.contains("refresh-"));
    });
}

#[test]
fn a_client_id_and_secret_skip_registration() {
    let (server, auth) = oauth_server(MockAuth::new().client("app", "s3cret-cs"));
    let h = Harness::new();
    run(async {
        let draft = Draft {
            scopes: Some("read write".into()),
            ..with_client_secret(&server.url)
        };
        let id = authorized(&h, draft).await;
        assert_eq!(auth.registrations(), 0);
        assert!(auth.authorize_queries()[0].contains("scope=read+write"));
        let exchange = token_form(&auth, "authorization_code").unwrap();
        assert_eq!(
            exchange.get("client_secret").map(String::as_str),
            Some("s3cret-cs")
        );

        let snapshot = h.all().await;
        assert_eq!(
            snapshot.connectors[0].oauth.client_id.as_deref(),
            Some("app")
        );
        assert!(snapshot.connectors[0].oauth.has_secret);
        let file = std::fs::read_to_string(h.realm_a.path().join("connectors.json")).unwrap();
        assert!(!file.contains("s3cret-cs"));
        assert_eq!(client_secret(&h, &id).as_deref(), Some("s3cret-cs"));
    });
}

#[test]
fn a_server_without_registration_needs_a_client_id() {
    let (server, _auth) = oauth_server(MockAuth::new().without_registration());
    let h = Harness::new();
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::NoRegistration
        );
        assert!(h.browser.opened().is_empty());
    });
}

#[test]
fn only_automatic_connectors_are_authorized() {
    let server = MockServer::start(MockConfig::new(MockMode::Streamable));
    let h = Harness::new();
    run(async {
        let id = h.add(draft("Plain", &server.url)).await;
        assert!(h.manager.authorize(&id).await.is_err());
        assert!(h.browser.opened().is_empty());
    });
}

#[test]
fn a_refused_authorization_is_rejected_and_repeated_failures_wait() {
    let (server, auth) = oauth_server(MockAuth::new().denying());
    let h = Harness::new();
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        for _ in 0..3 {
            assert_eq!(
                h.manager.authorize(&id).await.unwrap(),
                AuthorizeOutcome::Rejected
            );
        }
        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::Limited {
                retry_after_secs: 30
            }
        );
        assert_eq!(h.browser.opened().len(), 3);
        assert_eq!(auth.grants(), 0);
        let snapshot = h.all().await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::NeedsAuthorization));
        eventually(|| {
            h.browser
                .pages()
                .iter()
                .any(|page| page.contains("did not finish"))
        })
        .await;
    });
}

#[test]
fn an_unfinished_authorization_times_out_or_is_cancelled() {
    let (server, _auth) = oauth_server(MockAuth::new());
    let h = Harness::new();
    h.browser.set_follow(Follow::Nothing);
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::TimedOut
        );

        let task = authorize_in_background(&h, &id);
        eventually(|| h.browser.opened().len() == 2).await;
        h.manager.cancel_authorization(&id).await;
        assert_eq!(task.await.unwrap().unwrap(), AuthorizeOutcome::Cancelled);
    });
}

#[test]
fn a_rejected_token_is_refreshed_once() {
    let (server, auth) = oauth_server(MockAuth::new());
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        auth.revoke_tokens();
        let lists = server.lists();
        h.change(Change::RefreshTools { id }).await;
        eventually(|| server.lists() > lists).await;
        eventually(|| auth.refreshes() == 1).await;
        let snapshot = h.wait_for(|s| s.connectors[0].tools.len() == 1).await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::Connected));
    });
}

#[test]
fn signing_out_drops_the_tokens_and_keeps_the_client_secret() {
    let (server, _auth) = oauth_server(MockAuth::new().client("app", "s3cret-cs"));
    let h = Harness::new();
    run(async {
        let id = authorized(&h, with_client_secret(&server.url)).await;
        h.change(Change::SignOut { id: id.clone() }).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
        assert_eq!(tokens(&h, &id), None);
        assert_eq!(client_secret(&h, &id).as_deref(), Some("s3cret-cs"));
    });
}

#[test]
fn signing_out_and_deleting_revoke_the_tokens_on_the_server() {
    let (server, auth) = oauth_server(MockAuth::new().client("app", "s3cret-cs"));
    let h = Harness::new();
    run(async {
        let id = authorized(&h, with_client_secret(&server.url)).await;
        h.change(Change::SignOut { id: id.clone() }).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
        let revoked = auth.revocations();
        let hints: Vec<&str> = revoked
            .iter()
            .map(|form| form["token_type_hint"].as_str())
            .collect();
        assert_eq!(hints, ["refresh_token", "access_token"]);
        assert!(revoked.iter().all(|form| form["client_id"] == "app"));
        assert!(
            revoked
                .iter()
                .all(|form| form["client_secret"] == "s3cret-cs")
        );
        assert_eq!(tokens(&h, &id), None);

        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::Authorized
        );
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        h.remove(&id).await;
        assert_eq!(auth.revocations().len(), 4);
        assert_eq!(tokens(&h, &id), None);
    });
}

#[test]
fn an_expired_token_is_refreshed_on_a_tool_call_without_asking() {
    let (server, auth) = oauth_server(MockAuth::new().expires_in(2));
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        let (rejected, lists) = (auth.rejected(), server.lists());
        tokio::time::sleep(Duration::from_millis(2100)).await;
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.refreshes(), 1);
        assert_eq!(auth.rejected(), rejected);
        assert_eq!(server.lists(), lists);
        assert_eq!(h.browser.opened().len(), 1);
        let snapshot = h.all().await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::Connected));
    });
}

#[test]
fn a_revoked_refresh_token_needs_authorization_and_leaves_the_chat() {
    let (server, auth) = oauth_server(MockAuth::new().refresh_fails());
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        assert_eq!(h.offer().await.tools.len(), 1);
        auth.revoke_tokens();
        assert!(call_echo(&h.manager, &id).await.is_err());
        let snapshot = h
            .wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
        assert!(snapshot.connectors[0].tools.is_empty());
        assert_eq!(snapshot.enabled_tools(), 0);
        assert!(h.offer().await.tools.is_empty());
        assert_eq!(h.browser.opened().len(), 1);
    });
}

#[test]
fn an_authorization_cancelled_at_once_never_opens_the_browser() {
    let (server, auth) = oauth_server(MockAuth::new().client("app", "s3cret-cs"));
    let h = Harness::new();
    run(async {
        let id = added(&h, with_client_secret(&server.url)).await;
        h.vault.pause_reads();
        let task = authorize_in_background(&h, &id);
        eventually(|| h.vault.waiting_reads() > 0).await;
        h.manager.cancel_authorization(&id).await;
        h.vault.resume_reads();
        assert_eq!(task.await.unwrap().unwrap(), AuthorizeOutcome::Cancelled);
        assert!(h.browser.opened().is_empty());
        assert_eq!(auth.grants(), 0);

        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::Authorized
        );
    });
}

#[test]
fn an_authorization_cancelled_while_a_save_is_writing_never_opens_the_browser() {
    let (server, auth) = oauth_server(MockAuth::new());
    let h = Harness::new();
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        let writing = h.manager.inner.writing.lock().await;
        let task = authorize_in_background(&h, &id);
        let mut pending = false;
        for _ in 0..250 {
            pending = h
                .manager
                .inner
                .state
                .lock()
                .await
                .authorizations
                .is_pending(&id);
            if pending {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(pending);
        h.manager.cancel_authorization(&id).await;
        drop(writing);
        assert_eq!(task.await.unwrap().unwrap(), AuthorizeOutcome::Cancelled);
        assert!(h.browser.opened().is_empty());
        assert_eq!(auth.registrations() + auth.grants(), 0);
        assert!(
            !h.manager
                .inner
                .state
                .lock()
                .await
                .authorizations
                .is_pending(&id)
        );
    });
}

#[test]
fn tokens_stored_before_a_late_cancel_end_as_authorized() {
    let (server, _auth) = oauth_server(MockAuth::new());
    let h = Harness::new();
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        h.vault.pause_writes();
        let task = authorize_in_background(&h, &id);
        eventually(|| h.vault.waiting_writes() > 0).await;
        h.manager.cancel_authorization(&id).await;
        h.vault.resume_writes();
        assert_eq!(task.await.unwrap().unwrap(), AuthorizeOutcome::Authorized);
        assert!(tokens(&h, &id).is_some());
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        assert!(
            h.browser
                .pages()
                .iter()
                .any(|page| page.contains("Done, you can go back to the app."))
        );
    });
}

#[test]
fn a_redirect_the_server_does_not_accept_is_explained() {
    let (server, _auth) = oauth_server(MockAuth::new().denying_with("invalid_request"));
    let h = Harness::new();
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::Refused {
                error: "invalid_request".into()
            }
        );
        assert_eq!(tokens(&h, &id), None);
    });
}

#[test]
fn switching_accounts_during_the_vault_read_cancels_the_authorization() {
    let (server, auth) = oauth_server(MockAuth::new().client("app", "s3cret-cs"));
    let h = Harness::new();
    run(async {
        let id = added(&h, with_client_secret(&server.url)).await;
        h.vault.pause_reads();
        let task = authorize_in_background(&h, &id);
        eventually(|| h.vault.waiting_reads() > 0).await;
        h.use_realm_b();
        h.manager.sync().await;
        h.vault.resume_reads();
        assert_eq!(task.await.unwrap().unwrap(), AuthorizeOutcome::Cancelled);
        assert!(h.browser.opened().is_empty());
        assert_eq!(auth.grants(), 0);
        assert_eq!(tokens(&h, &id), None);
    });
}

#[test]
fn tokens_granted_after_the_connector_changed_are_never_stored() {
    for how in INVALIDATIONS {
        let (server, auth) = oauth_server(MockAuth::new());
        let h = Harness::new();
        run(async {
            let id = added(&h, automatic(&server.url)).await;
            auth.hold_tokens();
            let task = authorize_in_background(&h, &id);
            eventually(|| auth.held() > 0).await;
            invalidate(&h, &id, how).await;
            auth.release_tokens();
            let outcome = task.await.unwrap().unwrap();
            assert_eq!(outcome, AuthorizeOutcome::Cancelled, "{how:?}");
            eventually(|| auth.held() == 0).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(tokens(&h, &id), None, "{how:?}");
        });
    }
}

#[test]
fn a_refresh_that_ends_after_the_connector_changed_is_dropped() {
    for how in INVALIDATIONS {
        // Without revocation the server still honors the refresh token, so
        // only the vault generation keeps the new tokens out.
        let (server, auth) = oauth_server(MockAuth::new().without_revocation());
        let h = Harness::new();
        run(async {
            let id = authorized(&h, automatic(&server.url)).await;
            auth.hold_tokens();
            let refresh = refresh_in_background(&h, &id, &server.url).await;
            eventually(|| auth.held() > 0).await;
            invalidate(&h, &id, how).await;
            assert_eq!(tokens(&h, &id), None, "{how:?}");
            auth.release_tokens();
            let refreshed = refresh.await.unwrap();
            assert!(
                matches!(&refreshed, Err(AuthError::CredentialStoreError(e)) if e.contains("changed")),
                "{how:?}: {refreshed:?}"
            );
            eventually(|| auth.refreshes() == 1).await;
            assert_eq!(tokens(&h, &id), None, "{how:?}");
        });
    }
}

#[test]
fn discovery_never_follows_metadata_to_private_or_link_local_addresses() {
    for issuer in ["http://10.0.0.1:9", "http://169.254.169.254"] {
        let (server, auth) = oauth_server(MockAuth::new().foreign_server(issuer));
        let h = Harness::new();
        run(async {
            let id = added(&h, automatic(&server.url)).await;
            assert_eq!(
                h.manager.authorize(&id).await.unwrap(),
                AuthorizeOutcome::Failed,
                "{issuer}"
            );
            assert!(h.browser.opened().is_empty());
            assert_eq!(auth.registrations() + auth.grants(), 0);
        });
    }
}

#[test]
fn the_first_authorization_asks_for_the_scopes_the_resource_names() {
    let cases: [(MockAuth, Option<&str>); 3] = [
        (
            MockAuth::new().server_scopes(&["read", "write", "admin"]),
            None,
        ),
        (
            MockAuth::new()
                .server_scopes(&["read", "write", "admin"])
                .resource_scopes(&["read"]),
            Some("read"),
        ),
        (
            MockAuth::new()
                .server_scopes(&["read", "write", "admin"])
                .resource_scopes(&["read", "write"])
                .challenge_scope("calls"),
            Some("calls"),
        ),
    ];
    for (mock, expected) in cases {
        let (server, auth) = oauth_server(mock);
        let h = Harness::new();
        run(async {
            authorized(&h, automatic(&server.url)).await;
            assert_eq!(requested_scope(&auth).as_deref(), expected);
        });
    }
}

#[test]
fn a_registered_client_secret_stays_in_the_vault_and_refreshes_after_a_reconnect() {
    let (server, auth) = oauth_server(MockAuth::new().registration_secret());
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        let secret_of = |grant: &str| {
            token_form(&auth, grant).and_then(|form| form.get("client_secret").cloned())
        };
        let secret = secret_of("authorization_code").unwrap();
        assert!(secret.starts_with("dyn-secret-"));
        assert!(tokens(&h, &id).unwrap().contains(&secret));
        let file = std::fs::read_to_string(h.realm_a.path().join("connectors.json")).unwrap();
        assert!(!file.contains(&secret));
        let snapshot = serde_json::to_string(&h.all().await).unwrap();
        assert!(!snapshot.contains(&secret));

        h.change(Change::Reconnect { id: id.clone() }).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        auth.revoke_tokens();
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.refreshes(), 1);
        assert_eq!(secret_of("refresh_token").as_deref(), Some(secret.as_str()));
    });
}

#[test]
fn a_legacy_sse_connector_is_discovered_from_its_stream_and_refreshes_its_token() {
    let mock = MockAuth::new()
        .challenge_only_metadata()
        .post_without_challenge()
        .expires_in(2);
    let (server, auth) = oauth_server_in(MockMode::LegacySse, mock);
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.sse_url())).await;
        assert_eq!(auth.grants(), 1);

        tokio::time::sleep(Duration::from_millis(2100)).await;
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.refreshes(), 1);

        auth.revoke_tokens();
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.refreshes(), 2);
        assert_eq!(h.browser.opened().len(), 1);
        let snapshot = h.all().await;
        assert_eq!(status_of(&snapshot, 0), Some(Status::Connected));
    });
}

#[test]
fn reauthorization_reuses_registration_and_secret() {
    let (server, auth) = oauth_server(MockAuth::new().registration_secret());
    let h = Harness::new();
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::Authorized
        );
        assert_eq!(auth.registrations(), 1);
        assert_eq!(auth.grants(), 2);
    });
}

#[cfg(feature = "desktop-cimd")]
#[test]
fn metadata_client_works_without_registration() {
    let (server, auth) = oauth_server(MockAuth::new().without_registration().metadata_client());
    let h = Harness::new();
    run(async {
        authorized(&h, automatic(&server.url)).await;
        assert_eq!(auth.registrations(), 0);
        let form = token_form(&auth, "authorization_code").unwrap();
        assert_eq!(form["client_id"], "https://helmcode.com/oauth/desktop.json");
        assert!(!form.contains_key("client_secret"));
    });
}

#[cfg(feature = "desktop-cimd")]
#[test]
fn configured_client_precedes_metadata_and_dynamic_registration() {
    let (server, auth) = oauth_server(MockAuth::new().metadata_client().client("app", "s3cret-cs"));
    let h = Harness::new();
    run(async {
        authorized(&h, with_client_secret(&server.url)).await;
        assert_eq!(auth.registrations(), 0);
        let form = token_form(&auth, "authorization_code").unwrap();
        assert_eq!(form["client_id"], "app");
    });
}

/// Settings the app comes with: client `app`, with its secret or without a
/// client when `secret` is `None`.
fn built_in(h: &Harness, secret: Option<&str>) {
    *h.built_in.lock().unwrap() = Some(ClientSettings {
        client_id: secret.map(|_| "app".into()),
        client_secret: secret.map(Into::into),
        scopes: vec!["mail".into(), "labels".into()],
    });
}

#[test]
fn a_built_in_client_authorizes_refreshes_and_revokes() {
    let mock = MockAuth::new()
        .without_registration()
        .open_listing()
        .client("app", "built-in-secret");
    let (server, auth) = oauth_server(mock);
    let h = Harness::new();
    built_in(&h, Some("built-in-secret"));
    run(async {
        let id = authorized(&h, automatic(&server.url)).await;
        assert_eq!(requested_scope(&auth).as_deref(), Some("mail labels"));
        auth.revoke_tokens();
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.refreshes(), 1);
        for grant in ["authorization_code", "refresh_token"] {
            let form = token_form(&auth, grant).unwrap();
            assert_eq!(form["client_id"], "app");
            assert_eq!(form["client_secret"], "built-in-secret");
        }

        let file = std::fs::read_to_string(h.realm_a.path().join("connectors.json")).unwrap();
        let snapshot = serde_json::to_string(&h.all().await).unwrap();
        for text in [file, snapshot, tokens(&h, &id).unwrap()] {
            assert!(!text.contains("built-in-secret"));
        }

        h.change(Change::SignOut { id: id.clone() }).await;
        let revoked = auth.revocations();
        assert!(!revoked.is_empty());
        assert!(
            revoked
                .iter()
                .all(|form| form["client_secret"] == "built-in-secret")
        );
        h.wait_for(|s| status_of(s, 0) == Some(Status::NeedsAuthorization))
            .await;
    });
}

#[test]
fn the_client_and_scopes_from_advanced_precede_the_built_in_ones() {
    let mock = MockAuth::new()
        .without_registration()
        .client("app", "s3cret-cs");
    let (server, auth) = oauth_server(mock);
    let h = Harness::new();
    *h.built_in.lock().unwrap() = Some(ClientSettings {
        client_id: Some("other".into()),
        client_secret: Some("other-secret".into()),
        scopes: vec!["mail".into()],
    });
    run(async {
        let draft = Draft {
            scopes: Some("own".into()),
            ..with_client_secret(&server.url)
        };
        let id = authorized(&h, draft).await;
        assert_eq!(requested_scope(&auth).as_deref(), Some("own"));
        auth.revoke_tokens();
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.refreshes(), 1);
    });
}

#[test]
fn a_build_without_the_secret_asks_for_a_client_id() {
    let (server, _auth) = oauth_server(MockAuth::new().without_registration().open_listing());
    let h = Harness::new();
    built_in(&h, None);
    run(async {
        let id = added(&h, automatic(&server.url)).await;
        assert_eq!(
            h.manager.authorize(&id).await.unwrap(),
            AuthorizeOutcome::NoRegistration
        );
    });
}

#[test]
fn a_connector_with_a_client_id_authorizes_even_if_the_server_lists_to_anyone() {
    let mock = MockAuth::new().open_listing().client("app", "s3cret-cs");
    let (server, auth) = oauth_server(mock);
    let h = Harness::new();
    run(async {
        let id = authorized(&h, with_client_secret(&server.url)).await;
        assert!(call_echo(&h.manager, &id).await.is_ok());
        assert_eq!(auth.grants(), 1);
    });
}
