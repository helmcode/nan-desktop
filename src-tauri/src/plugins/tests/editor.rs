use std::collections::BTreeMap;
use std::path::PathBuf;

use super::migrate::{connector, on, save};
use super::{file, skill_md};
use crate::connectors::manager::tests::authorization::{
    AuthorizeOutcome, MockAuth, authorize_in_background, automatic, oauth_server,
    refresh_in_background,
};
use crate::connectors::manager::tests::{Harness, bearer, draft, eventually};
use crate::connectors::manager::{Change, SaveRequest, TestResult};
use crate::connectors::model::{AuthKind, Status};
use crate::connectors::test_support::{MockConfig, MockMode, MockServer, run};
use crate::connectors::validate::{Draft, HeaderInput};
use crate::credentials::CredentialStore as _;
use crate::plugins::commands::{Source, read_skill};
use crate::plugins::editor::{ConnectorSaved, Editor, Owner, Piece, Plugins, SkillChange, View};
use crate::plugins::{PluginError, drafts, migrate, store};
use crate::skills::store::Quarantine;
use crate::skills::{SkillInput, now_millis};

/// The editor over a manager with a vault in memory.
pub struct App {
    pub h: Harness,
    pub plugins: Plugins,
}

impl App {
    pub fn new() -> Self {
        Self {
            h: Harness::new(),
            plugins: Plugins::default(),
        }
    }

    pub fn editor(&self) -> Editor<'_> {
        Editor {
            manager: &self.h.manager,
            plugins: &self.plugins,
        }
    }

    pub fn folder(&self) -> PathBuf {
        store::dir_in(self.h.realm_a.path())
    }

    pub async fn connect(&self, view: &View, draft: Draft) -> ConnectorSaved {
        let request = SaveRequest {
            draft,
            force: false,
        };
        self.editor()
            .save_connector(view.owner.clone(), view.base.clone(), request)
            .await
            .unwrap()
    }

    /// A new plugin with the connector `draft`.
    async fn plugin(&self, name: &str, draft: Draft) -> View {
        let empty = self.editor().open_draft().await.unwrap();
        let view = saved(self.connect(&empty, draft).await);
        self.commit(&view, name).await
    }

    async fn commit(&self, view: &View, name: &str) -> View {
        let commit = self
            .editor()
            .commit_draft(id(view), name.into(), String::new(), None);
        commit.await.unwrap()
    }

    pub async fn write(&self, view: &View, name: Option<&str>, title: &str) -> View {
        let change = form(name, title, &[], &[]);
        self.editor()
            .save_skill(view.owner.clone(), view.base.clone(), change)
            .await
            .unwrap()
    }

    async fn listed(&self) -> Vec<View> {
        self.editor().list().await.unwrap().plugins
    }

    pub async fn wait_until(&self, wanted: Status) {
        self.h
            .wait_for(|s| s.connectors.len() == 1 && s.connectors[0].status == wanted)
            .await;
    }

    pub async fn none_left(&self) {
        self.h.wait_for(|s| s.connectors.is_empty()).await;
    }

    /// Have the app open again.
    pub async fn restart(&mut self) {
        self.plugins = Plugins::default();
        self.h.reload_realm_a().await;
    }
}

pub fn id(view: &View) -> &str {
    match &view.owner {
        Owner::App { id } | Owner::Draft { id } => id,
        Owner::Project { .. } => panic!("in a project"),
    }
}

pub fn saved(outcome: ConnectorSaved) -> View {
    match outcome {
        ConnectorSaved::Saved { plugin, .. } => *plugin,
        other => panic!("not saved: {other:?}"),
    }
}

pub fn form(name: Option<&str>, title: &str, added: &[&str], removed: &[&str]) -> SkillChange {
    SkillChange::Form {
        name: name.map(str::to_owned),
        input: SkillInput {
            title: title.into(),
            description: "When a release goes out".into(),
            instructions: "Write the notes.".into(),
            references: Vec::new(),
        },
        added: added
            .iter()
            .map(|name| ((*name).to_owned(), b"text".to_vec()))
            .collect(),
        removed: removed.iter().map(|path| (*path).to_owned()).collect(),
    }
}

pub fn server() -> MockServer {
    MockServer::start(MockConfig::new(MockMode::Streamable))
}

pub fn private(token: &str) -> MockServer {
    let value = format!("Bearer {token}");
    MockServer::start(MockConfig::new(MockMode::Streamable).require("authorization", &value))
}

#[test]
fn a_plugin_is_created_from_a_draft_and_its_connector_goes_on() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        assert_eq!((empty.base.as_deref(), empty.name.as_str()), (None, ""));
        let view = saved(
            app.connect(&empty, bearer("Docs", &server.url, "one"))
                .await,
        );
        assert_eq!((view.name.as_str(), view.connectors.len()), ("", 1));
        assert!(app.listed().await.is_empty());
        app.wait_until(Status::Connected).await;
        let sessions = server.received("initialize");

        let made = app.commit(&view, "Our docs").await;
        assert_eq!(made.folder.as_deref(), Some("our-docs"));
        assert!(made.enabled);
        assert_eq!(made.connectors[0].id, view.connectors[0].id);
        assert_eq!(made.connectors[0].status, Status::Connected);
        assert_eq!(app.listed().await, [made]);
        assert_eq!(server.received("initialize"), sessions);
        assert!(drafts::ids(&app.folder()).is_empty());
        assert!(!app.h.vault.is_empty());
        assert!(!store::has_notes(&app.folder()));
    });
}

#[test]
fn a_plugin_can_have_only_a_skill_or_both() {
    let (app, server) = (App::new(), server());
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        let view = app.write(&empty, None, "Release notes").await;
        assert_eq!(view.skills[0].title, "Release notes");
        assert_eq!(view.skills[0].name, "release-notes");
        app.commit(&view, "Writing").await;

        let empty = app.editor().open_draft().await.unwrap();
        let view = app.write(&empty, None, "Release notes").await;
        let view = saved(app.connect(&view, draft("Docs", &server.url)).await);
        let both = app.commit(&view, "Both").await;
        assert_eq!((both.connectors.len(), both.skills.len()), (1, 1));
        let names: Vec<_> = app.listed().await.into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Both", "Writing"]);
    });
}

#[test]
fn an_empty_draft_is_not_a_plugin() {
    let app = App::new();
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        let commit = app
            .editor()
            .commit_draft(id(&empty), "Empty".into(), String::new(), None);
        assert!(matches!(
            commit.await,
            Err(PluginError::Invalid {
                reason: "required",
                ..
            })
        ));
    });
}

#[test]
fn a_draft_thrown_away_leaves_no_credentials_and_no_session() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        app.connect(&empty, bearer("Docs", &server.url, "one"))
            .await;
        assert!(!app.h.vault.is_empty());
        app.editor().discard_draft(id(&empty)).await.unwrap();
        assert!(app.h.vault.is_empty());
        assert!(app.h.all().await.connectors.is_empty());
        assert!(drafts::ids(&app.folder()).is_empty());
    });
}

#[test]
fn a_connector_that_leaves_a_draft_leaves_no_credentials() {
    let (app, server, other) = (App::new(), private("one"), private("two"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        let docs = bearer("Docs", &server.url, "one");
        let one = saved(app.connect(&empty, docs.clone()).await);
        let two = saved(app.connect(&one, bearer("Other", &other.url, "two")).await);
        let gone = two.connectors.iter().find(|c| c.name == "Other").unwrap();
        let piece = Piece::Connector {
            id: gone.id.clone(),
        };
        let base = two.base.clone().unwrap();
        let left = app.editor().remove_piece(two.owner.clone(), base, piece);
        assert_eq!(left.await.unwrap().connectors.len(), 1);
        let account = |id: &str| format!("connector:realmA:{id}:bearer");
        let stored = |id: &str| app.h.vault.get(&account(id)).unwrap();
        assert_eq!(stored(&gone.id), None);
        // The one that stays keeps its own, also once it is a plugin.
        let kept = &one.connectors[0].id;
        assert!(stored(kept).is_some());
        app.commit(&one, "Docs").await;
        assert!(stored(kept).is_some());
    });
}

#[test]
fn a_draft_of_an_earlier_session_is_cleared_with_its_credentials() {
    let (mut app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        app.connect(&empty, bearer("Docs", &server.url, "one"))
            .await;
        app.plugins = Plugins::default();
        app.editor().open_realm().await;
        assert!(drafts::ids(&app.folder()).is_empty());
        assert!(app.h.vault.is_empty());
    });
}

#[test]
fn signing_out_clears_the_drafts() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        app.connect(&empty, bearer("Docs", &server.url, "one"))
            .await;
        app.h.sign_out();
        assert_eq!(app.editor().list().await, Err(PluginError::NotFound));
        assert!(app.h.vault.is_empty());
        assert!(drafts::ids(&app.folder()).is_empty());
    });
}

#[test]
fn a_crash_after_creating_the_plugin_keeps_its_credentials() {
    let (mut app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        app.connect(&empty, bearer("Docs", &server.url, "one"))
            .await;
        let (plugins, id) = (app.folder(), id(&empty));
        let create = |edit, state, marked: Quarantine<'_>| {
            store::create(&plugins, id, "Docs", &[], edit, state, marked)
        };
        drafts::commit(&plugins, id, "Docs", "", now_millis(), create).unwrap();
        app.plugins = Plugins::default();
        assert_eq!(app.listed().await.len(), 1);
        assert!(drafts::ids(&app.folder()).is_empty());
        assert!(!app.h.vault.is_empty());
    });
}

#[test]
fn a_fifth_draft_takes_the_place_of_the_oldest() {
    let app = App::new();
    run(async {
        let mut opened = Vec::new();
        for _ in 0..=drafts::MAX_DRAFTS {
            let view = app.editor().open_draft().await.unwrap();
            opened.push(id(&view).to_owned());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(drafts::ids(&app.folder()), opened[1..]);
    });
}

#[test]
fn a_plugin_can_be_created_with_a_connector_still_to_authorize() {
    let app = App::new();
    let server = MockServer::start(MockConfig::new(MockMode::Challenge));
    run(async {
        let automatic = Draft {
            auth: AuthKind::Automatic,
            ..draft("GitHub", &server.url)
        };
        let view = app.plugin("GitHub", automatic).await;
        assert!(view.enabled);
        app.wait_until(Status::NeedsAuthorization).await;
        // Nothing takes it for a connector that was never finished.
        app.h.use_realm_b();
        app.h.manager.sync().await;
        assert!(app.listed().await.is_empty());
    });
}

#[test]
fn a_connector_that_does_not_connect_is_stored_only_if_forced() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        let wrong = bearer("Docs", &server.url, "two");
        let outcome = app.connect(&empty, wrong.clone()).await;
        assert!(matches!(outcome, ConnectorSaved::NotSaved { .. }));
        assert!(app.h.vault.is_empty());
        let request = SaveRequest {
            draft: wrong,
            force: true,
        };
        let outcome = app
            .editor()
            .save_connector(empty.owner.clone(), None, request);
        let ConnectorSaved::Saved { test, plugin, .. } = outcome.await.unwrap() else {
            panic!("not saved");
        };
        assert_eq!(test, TestResult::Skipped);
        assert_eq!(plugin.connectors.len(), 1);
    });
}

#[test]
fn a_connector_edited_without_credentials_keeps_the_stored_ones() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        let edited = Draft {
            id: Some(view.connectors[0].id.clone()),
            bearer: None,
            ..bearer("Manuals", &server.url, "")
        };
        let after = saved(app.connect(&view, edited).await);
        assert_eq!(after.connectors[0].id, view.connectors[0].id);
        assert_eq!(after.connectors[0].name, "Manuals");
        assert_eq!(after.name, "Docs");
    });
}

#[test]
fn new_credentials_replace_the_old_ones_only_when_they_work() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        let old = view.connectors[0].id.clone();
        let with = |token: &str| Draft {
            id: Some(old.clone()),
            ..bearer("Docs", &server.url, token)
        };
        let outcome = app.connect(&view, with("two")).await;
        assert!(matches!(outcome, ConnectorSaved::NotSaved { .. }));
        assert_eq!(app.listed().await[0].connectors[0].id, old);

        let after = saved(app.connect(&view, with("one")).await);
        assert_ne!(after.connectors[0].id, old);
        app.wait_until(Status::Connected).await;
        assert!(!app.h.vault.has(&old));
        assert!(app.h.vault.has(&after.connectors[0].id));
    });
}

#[cfg(unix)]
#[test]
fn an_edit_that_cannot_be_written_keeps_the_connector_and_its_token() {
    use std::os::unix::fs::PermissionsExt;

    let (app, first, second) = (App::new(), private("old"), server());
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &first.url, "old")).await;
        app.wait_until(Status::Connected).await;
        let old = view.connectors[0].id.clone();
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(app.folder(), mode).unwrap();
        };
        let moved = SaveRequest {
            draft: Draft {
                id: Some(old.clone()),
                ..bearer("Docs", &second.url, "new")
            },
            force: false,
        };
        let editor = app.editor();
        let save = editor.save_connector(view.owner.clone(), view.base.clone(), moved);
        // The folder stops taking changes once the new token is on its way to
        // the vault.
        app.h.vault.pause_writes();
        let block = async {
            eventually(|| app.h.vault.waiting_writes() > 0).await;
            mode(0o500);
            app.h.vault.resume_writes();
        };
        let (outcome, ()) = tokio::join!(save, block);
        mode(0o700);
        assert!(outcome.is_err());
        let written = app.h.vault.written();
        assert_eq!(written.len(), 2);
        assert!(!written[1].contains(&old));

        let reconnect = Change::Reconnect { id: old.clone() };
        app.h.manager.change(reconnect).await.unwrap();
        app.wait_until(Status::Connected).await;
        let stored = &app.listed().await[0].connectors[0];
        assert_eq!((&stored.id, &stored.url), (&old, &first.url));
        assert_eq!(
            app.h.vault.accounts(),
            [format!("connector:realmA:{old}:bearer")]
        );
        let sent = first.header_values("authorization");
        assert!(sent.iter().all(|value| value == "Bearer old"), "{sent:?}");
        let sent = second.header_values("authorization");
        assert!(sent.iter().all(|value| value == "Bearer new"), "{sent:?}");
    });
}

#[test]
fn tokens_on_their_way_to_a_connector_that_moves_are_never_stored() {
    for refreshing in [false, true] {
        // Without revocation the server still honors the refresh token.
        let (server, auth) = oauth_server(MockAuth::new().without_revocation());
        let (elsewhere, _) = oauth_server(MockAuth::new());
        let app = App::new();
        run(async {
            let view = app.plugin("Docs", automatic(&server.url)).await;
            app.wait_until(Status::NeedsAuthorization).await;
            let old = view.connectors[0].id.clone();
            if refreshing {
                let done = app.h.manager.authorize(&old).await;
                assert_eq!(done, Ok(AuthorizeOutcome::Authorized));
                app.wait_until(Status::Connected).await;
            }
            auth.hold_tokens();
            let (mut authorize, mut refresh) = (None, None);
            match refreshing {
                true => refresh = Some(refresh_in_background(&app.h, &old, &server.url).await),
                false => authorize = Some(authorize_in_background(&app.h, &old)),
            }
            eventually(|| auth.held() > 0).await;
            let moved = Draft {
                id: Some(old.clone()),
                ..automatic(&elsewhere.url)
            };
            let after = saved(app.connect(&view, moved).await);
            assert_ne!(after.connectors[0].id, old);
            auth.release_tokens();
            if let Some(task) = authorize {
                let outcome = task.await.unwrap();
                assert_eq!(outcome, Ok(AuthorizeOutcome::Cancelled));
            }
            if let Some(task) = refresh {
                assert!(task.await.unwrap().is_err());
            }
            eventually(|| auth.held() == 0).await;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(app.h.vault.is_empty());
        });
    }
}

#[test]
fn a_header_left_blank_goes_along_when_another_is_added() {
    let app = App::new();
    let config = MockConfig::new(MockMode::Streamable);
    let server = MockServer::start(config.require("x-key", "one"));
    let header = |name: &str, value: Option<&str>| HeaderInput {
        name: name.into(),
        value: value.map(str::to_owned),
    };
    let headers = |headers: Vec<HeaderInput>| Draft {
        auth: AuthKind::Headers,
        headers,
        ..draft("Docs", &server.url)
    };
    run(async {
        let view = app
            .plugin("Docs", headers(vec![header("X-Key", Some("one"))]))
            .await;
        let more = vec![header("X-Key", None), header("X-Team", Some("two"))];
        let more = Draft {
            id: Some(view.connectors[0].id.clone()),
            ..headers(more)
        };
        let after = saved(app.connect(&view, more).await);
        assert_ne!(after.connectors[0].id, view.connectors[0].id);
        app.wait_until(Status::Connected).await;
        assert!(!app.h.vault.has(&view.connectors[0].id));
    });
}

#[test]
fn another_server_needs_its_credentials_and_never_gets_the_old_ones() {
    let (app, server, other) = (App::new(), private("one"), server());
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        let moved = Draft {
            id: Some(view.connectors[0].id.clone()),
            ..bearer("Docs", &other.url, "")
        };
        let outcome = app.connect(&view, moved).await;
        assert!(matches!(outcome, ConnectorSaved::Invalid { .. }));
        assert!(other.header_values("authorization").is_empty());
    });
}

#[test]
fn two_connectors_of_a_plugin_cannot_share_a_name() {
    let (app, server) = (App::new(), server());
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        let outcome = app.connect(&view, draft("docs", &server.url)).await;
        assert!(matches!(outcome, ConnectorSaved::Invalid { .. }));
    });
}

#[test]
fn two_saves_at_once_store_one_connector() {
    let app = App::new();
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).delay_lists(200));
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        let save = |name: &str| {
            let request = SaveRequest {
                draft: draft(name, &server.url),
                force: false,
            };
            app.editor()
                .save_connector(view.owner.clone(), view.base.clone(), request)
        };
        let (one, two) = tokio::join!(save("Other"), save("other"));
        let mut outcomes = [one, two];
        outcomes.sort_by_key(Result::is_err);
        assert!(matches!(outcomes[0], Ok(ConnectorSaved::Saved { .. })));
        assert_eq!(outcomes[1], Err(PluginError::Stale));
        assert_eq!(app.listed().await[0].connectors.len(), 2);
    });
}

#[test]
fn an_edit_of_a_connector_that_is_not_in_the_plugin_is_not_found() {
    let (app, server) = (App::new(), server());
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        let request = SaveRequest {
            draft: Draft {
                id: Some("gone".into()),
                ..draft("Docs", &server.url)
            },
            force: false,
        };
        let outcome = app
            .editor()
            .save_connector(view.owner.clone(), view.base.clone(), request);
        assert_eq!(outcome.await, Err(PluginError::NotFound));
    });
}

#[test]
fn a_connector_deleted_while_its_edit_is_tested_does_not_come_back() {
    let (app, first) = (App::new(), private("old"));
    let slow = MockConfig::new(MockMode::Streamable).delay_lists(1000);
    let second = MockServer::start(slow);
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &first.url, "old")).await;
        app.wait_until(Status::Connected).await;
        let request = SaveRequest {
            draft: Draft {
                id: Some(view.connectors[0].id.clone()),
                ..bearer("Docs", &second.url, "new")
            },
            force: false,
        };
        let editor = app.editor();
        let save = editor.save_connector(view.owner.clone(), view.base.clone(), request);
        let delete = async {
            eventually(|| second.lists() > 0).await;
            let editor = app.editor();
            editor.delete(view.owner.clone(), view.base.clone()).await
        };
        let (saved, deleted) = tokio::join!(save, delete);
        assert_eq!(deleted, Ok(()));
        assert_eq!(saved, Err(PluginError::NotFound));
        assert!(app.listed().await.is_empty());
        assert!(app.h.all().await.connectors.is_empty());
        assert!(app.h.vault.is_empty());
    });
}

#[test]
fn a_change_made_on_an_old_version_is_stale() {
    let (app, server) = (App::new(), server());
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        app.write(&view, None, "Release notes").await;
        let late = app.editor().save_skill(
            view.owner.clone(),
            view.base.clone(),
            form(None, "Other", &[], &[]),
        );
        assert_eq!(late.await, Err(PluginError::Stale));
        let request = SaveRequest {
            draft: draft("Other", &server.url),
            force: true,
        };
        let late = app
            .editor()
            .save_connector(view.owner.clone(), view.base.clone(), request);
        assert_eq!(late.await, Err(PluginError::Stale));
        let late = app.editor().describe(
            view.owner.clone(),
            view.base.unwrap(),
            "X".into(),
            "".into(),
        );
        assert_eq!(late.await, Err(PluginError::Stale));
    });
}

#[test]
fn a_piece_goes_with_its_credentials_but_the_last_one_stays() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        let connector = Piece::Connector {
            id: view.connectors[0].id.clone(),
        };
        let remove = |view: &View| {
            app.editor().remove_piece(
                view.owner.clone(),
                view.base.clone().unwrap(),
                connector.clone(),
            )
        };
        assert!(matches!(
            remove(&view).await,
            Err(PluginError::Invalid {
                reason: "required",
                ..
            })
        ));
        assert!(!app.h.vault.is_empty());

        let view = app.write(&view, None, "Release notes").await;
        let after = remove(&view).await.unwrap();
        assert!(after.connectors.is_empty());
        assert!(app.h.vault.is_empty());
        assert!(app.h.all().await.connectors.is_empty());
    });
}

#[test]
fn a_draft_can_lose_its_only_piece_and_go_on() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        let view = saved(
            app.connect(&empty, bearer("Docs", &server.url, "one"))
                .await,
        );
        let piece = Piece::Connector {
            id: view.connectors[0].id.clone(),
        };
        let removed = app
            .editor()
            .remove_piece(view.owner.clone(), view.base.clone().unwrap(), piece)
            .await
            .unwrap();
        assert_eq!(removed, empty);
        assert!(app.h.all().await.connectors.is_empty());
        let view = app.write(&removed, None, "Release notes").await;
        app.commit(&view, "Notes").await;
        assert!(app.h.vault.is_empty());
    });
}

#[test]
fn a_plugin_that_is_off_has_no_sessions() {
    let (app, server) = (App::new(), server());
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        app.wait_until(Status::Connected).await;
        app.editor()
            .set_enabled(view.owner.clone(), false)
            .await
            .unwrap();
        app.wait_until(Status::Off).await;
        let off = app.listed().await.remove(0);
        assert!(!off.enabled);
        let renamed = Draft {
            id: Some(off.connectors[0].id.clone()),
            ..draft("Renamed", &server.url)
        };
        assert!(!saved(app.connect(&off, renamed).await).enabled);
        app.wait_until(Status::Off).await;
        app.editor()
            .set_enabled(view.owner.clone(), true)
            .await
            .unwrap();
        app.wait_until(Status::Connected).await;
    });
}

#[test]
fn a_tool_switch_is_kept_in_the_plugin() {
    let app = App::new();
    let server = MockServer::start(MockConfig::new(MockMode::Streamable).tools(&["search"]));
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        app.wait_until(Status::Connected).await;
        let connector = view.connectors[0].id.clone();
        app.h
            .change(Change::SetTool {
                id: connector.clone(),
                tool: "search".into(),
                enabled: false,
            })
            .await;
        let plugin = store::get(&app.folder(), id(&view), 1).unwrap();
        let state = plugin.sidecar.state.connectors.into_values().next();
        assert!(state.unwrap().prefs.disabled_tools.contains("search"));
        app.h
            .change(Change::SetAlwaysLoad {
                id: connector.clone(),
                enabled: true,
            })
            .await;
        assert!(app.listed().await[0].connectors[0].always_load);
        assert!(!app.listed().await[0].connectors[0].tools[0].enabled);
        app.editor()
            .set_enabled(view.owner.clone(), false)
            .await
            .unwrap();
        app.wait_until(Status::Off).await;
        let tools = &app.listed().await[0].connectors[0].tools;
        assert_eq!(tools.len(), 1, "a plugin that is off shows its tools");
        assert!(!tools[0].enabled);
        assert!(!app.h.realm_a.path().join("connectors.json").exists());
    });
}

#[test]
fn a_plugin_whose_credentials_cannot_be_deleted_stays() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        app.wait_until(Status::Connected).await;
        app.h.vault.set_failing_deletes(true);
        let deleted = app.editor().delete(view.owner.clone(), None).await;
        assert_eq!(deleted, Err(PluginError::Vault));
        assert_eq!(app.listed().await.len(), 1);
        assert!(app.folder().join("docs/plugin.json").exists());
        assert!(!app.h.vault.is_empty());
        // Its connector goes on.
        app.wait_until(Status::Connected).await;

        app.h.vault.set_failing_deletes(false);
        app.editor().delete(view.owner.clone(), None).await.unwrap();
        assert!(app.listed().await.is_empty());
        assert!(!app.folder().join("docs").exists());
        assert!(app.h.vault.is_empty());
        assert!(app.h.all().await.connectors.is_empty());
        assert_eq!(
            app.editor().delete(view.owner.clone(), None).await,
            Err(PluginError::NotFound)
        );
    });
}

#[test]
fn a_deleted_connector_does_not_come_back_from_an_original_that_stays() {
    let (app, server) = (App::new(), private("one"));
    let realm = app.h.realm_a.path().to_owned();
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        let mut def = connector(1, "Docs", &server.url);
        def.id = view.connectors[0].id.clone();
        let Owner::App { id } = &view.owner else {
            panic!("an installed plugin");
        };
        // As a migration leaves it: one id for both.
        let sidecar = app.folder().join(format!(".nan/{id}.json"));
        let state = std::fs::read_to_string(&sidecar).unwrap();
        let state = state.replace(id.as_str(), &def.id);
        std::fs::write(app.folder().join(format!(".nan/{}.json", def.id)), state).unwrap();
        std::fs::remove_file(&sidecar).unwrap();
        let owner = Owner::App { id: def.id.clone() };

        // Neither the ledger nor the original can be written.
        let ledger = app.folder().join(".nan/migration.json");
        std::fs::create_dir(&ledger).unwrap();
        let original = realm.join("connectors.json");
        std::fs::create_dir(&original).unwrap();
        let deleted = app.editor().delete(owner.clone(), None).await;
        assert_eq!(deleted, Err(PluginError::Io));
        assert!(app.folder().join("docs/plugin.json").exists());
        assert!(!app.h.vault.is_empty());

        std::fs::remove_dir(&ledger).unwrap();
        app.editor().delete(owner, None).await.unwrap();
        assert!(app.h.vault.is_empty());
        std::fs::remove_dir(&original).unwrap();
        save(&realm, &[(def, on())]);
        let own = crate::connectors::store::load(&realm);
        let again = migrate::run(&realm, &own, &BTreeMap::new(), now_millis());
        assert_eq!(again.failed, []);
        assert!(app.listed().await.is_empty());
    });
}

#[test]
fn renaming_an_authorized_connector_keeps_it_connected() {
    let (server, auth) = oauth_server(MockAuth::new().client("app", "s3cret-cs"));
    let app = App::new();
    let form = |secret: Option<&str>| Draft {
        oauth_client_id: Some("app".into()),
        oauth_client_secret: secret.map(Into::into),
        ..automatic(&server.url)
    };
    run(async {
        let view = app.plugin("Docs", form(Some("s3cret-cs"))).await;
        let connector = &view.connectors[0].id;
        let done = app.h.manager.authorize(connector).await;
        assert_eq!(done, Ok(AuthorizeOutcome::Authorized));
        app.wait_until(Status::Connected).await;
        let grants = auth.grants();
        let renamed = Draft {
            id: Some(connector.clone()),
            name: "Renamed".into(),
            ..form(None)
        };
        let after = saved(app.connect(&view, renamed).await);
        assert_eq!(&after.connectors[0].id, connector);
        assert_eq!(after.connectors[0].name, "Renamed");
        app.wait_until(Status::Connected).await;
        assert_eq!(auth.grants(), grants);
    });
}

#[test]
fn deleting_revokes_an_authorization_only_when_the_vault_lets_it_go() {
    let (app, (server, auth)) = (App::new(), oauth_server(MockAuth::new()));
    run(async {
        let view = app.plugin("Docs", automatic(&server.url)).await;
        let connector = &view.connectors[0].id;
        let done = app.h.manager.authorize(connector).await;
        assert_eq!(done, Ok(AuthorizeOutcome::Authorized));
        app.wait_until(Status::Connected).await;
        app.h.vault.set_failing_deletes(true);
        let deleted = app.editor().delete(view.owner.clone(), None).await;
        assert_eq!(deleted, Err(PluginError::Vault));
        assert!(auth.revocations().is_empty());
        app.wait_until(Status::Connected).await;

        app.h.vault.set_failing_deletes(false);
        app.editor().delete(view.owner.clone(), None).await.unwrap();
        assert_eq!(auth.revocations().len(), 2);
        assert!(app.h.vault.is_empty());
    });
}

#[test]
fn a_plugin_that_lost_a_credential_can_still_be_deleted() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        // As a crash after the credentials went would leave it.
        let secret = format!("connector:realmA:{}:bearer", view.connectors[0].id);
        app.h.vault.delete(&secret).unwrap();
        assert_eq!(app.listed().await.len(), 1);
        app.editor().delete(view.owner.clone(), None).await.unwrap();
        assert!(app.listed().await.is_empty());
    });
}

#[test]
fn a_change_to_a_connector_whose_plugin_is_gone_stores_nothing() {
    let (app, server) = (App::new(), server());
    run(async {
        let view = app.plugin("Docs", draft("Docs", &server.url)).await;
        app.wait_until(Status::Connected).await;
        // The files go while the manager still runs the connector.
        store::delete(&app.folder(), id(&view)).unwrap();
        let change = Change::SetTool {
            id: view.connectors[0].id.clone(),
            tool: "search".into(),
            enabled: false,
        };
        assert!(app.h.manager.change(change).await.is_err());
        assert!(!app.h.realm_a.path().join("connectors.json").exists());
    });
}

#[test]
fn an_unreadable_plugin_stops_is_listed_and_can_be_deleted() {
    let (app, server) = (App::new(), private("one"));
    run(async {
        let view = app.plugin("Docs", bearer("Docs", &server.url, "one")).await;
        app.wait_until(Status::Connected).await;
        let manifest = app.folder().join("docs/plugin.json");
        let good = std::fs::read(&manifest).unwrap();
        std::fs::write(&manifest, "{").unwrap();
        assert!(app.editor().get(view.owner.clone()).await.is_err());
        assert!(app.h.all().await.connectors.is_empty(), "it goes on");
        std::fs::write(&manifest, good).unwrap();
        app.editor()
            .set_enabled(view.owner.clone(), true)
            .await
            .unwrap();
        app.wait_until(Status::Connected).await;
        std::fs::write(&manifest, "{").unwrap();
        let listed = app.editor().list().await.unwrap();
        assert!(app.h.all().await.connectors.is_empty(), "it goes on");
        assert!(listed.plugins.is_empty());
        assert_eq!(listed.unreadable[0].dir.as_deref(), Some("docs"));
        app.editor().delete(view.owner.clone(), None).await.unwrap();
        assert!(app.editor().list().await.unwrap().unreadable.is_empty());
        assert!(app.h.vault.is_empty());
    });
}

#[test]
fn the_files_of_a_chat_are_only_for_the_account_of_the_chat() {
    let app = App::new();
    run(async {
        let offered = || SkillChange::Offered {
            realm: app.h.realm_a.path().to_owned(),
            files: vec![file("SKILL.md", skill_md("notes"))],
        };
        let here = app.editor().open_draft().await.unwrap();
        let saved = app.editor().save_skill(here.owner, None, offered());
        assert_eq!(saved.await.unwrap().skills.len(), 1);

        app.h.use_realm_b();
        let there = app.editor().open_draft().await.unwrap();
        let refused = app
            .editor()
            .save_skill(there.owner.clone(), None, offered());
        assert_eq!(refused.await, Err(PluginError::NotFound));
        let same = app.editor().get(there.owner).await.unwrap();
        assert!(same.skills.is_empty());
    });
}

#[test]
fn a_skill_with_another_title_keeps_its_id_its_files_and_its_marks() {
    let app = App::new();
    run(async {
        let empty = app.editor().open_draft().await.unwrap();
        let import = SkillChange::Import(vec![
            file("SKILL.md", skill_md("notes")),
            file("references/style.md", "style"),
            file("references/old.md", "old"),
        ]);
        let view = app
            .editor()
            .save_skill(empty.owner.clone(), None, import)
            .await
            .unwrap();
        let view = app.commit(&view, "Notes").await;
        let state = |app: &App| {
            let plugin = store::get(&app.folder(), id(&view), 1).unwrap();
            plugin.sidecar.state.skills.into_iter().next().unwrap()
        };
        let (_, before) = state(&app);
        let mut change = form(
            Some("notes"),
            "Release notes",
            &["guía.md"],
            &["references/old.md"],
        );
        if let SkillChange::Form { input, .. } = &mut change {
            input.instructions = "Read guía.md.".into();
        }
        let after = app
            .editor()
            .save_skill(view.owner.clone(), view.base.clone(), change)
            .await
            .unwrap();
        let paths: Vec<_> = after.skills[0]
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect();
        assert_eq!(paths, ["references/guia.md", "references/style.md"]);
        assert_eq!(after.skills[0].instructions, "Read guia.md.");
        let (name, now) = state(&app);
        assert_eq!((name.as_str(), &now.id), ("release-notes", &before.id));
        #[cfg(target_os = "macos")]
        {
            use crate::skills::store::is_quarantined;
            let skill = app.folder().join("notes/skills/release-notes");
            assert!(is_quarantined(&skill.join("references/style.md")));
            assert!(!is_quarantined(&skill.join("references/more.md")));
        }
        assert_eq!(
            app.editor()
                .save_skill(
                    after.owner.clone(),
                    after.base.clone(),
                    form(Some("notes"), "Gone", &[], &[]),
                )
                .await,
            Err(PluginError::NotFound)
        );
    });
}

#[test]
fn a_whole_plugin_is_not_taken_for_a_skill() {
    use std::io::Write as _;
    let tmp = tempfile::tempdir().unwrap();
    let refused = Err(PluginError::PathInvalid {
        path: "plugin.json".into(),
    });
    let folder = tmp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("plugin.json"), "{}").unwrap();
    assert_eq!(read_skill(&folder, Source::Folder), refused);
    for top in ["", "notes/"] {
        let path = tmp.path().join("plugin.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for name in ["plugin.json", "skills/notes/SKILL.md"] {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(format!("{top}{name}"), options).unwrap();
            zip.write_all(b"text").unwrap();
        }
        zip.finish().unwrap();
        assert_eq!(read_skill(&path, Source::File), refused);
    }
}
