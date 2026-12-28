use std::path::{Path, PathBuf};
use std::time::Duration;

use super::editor::{App, form, id, private, saved, server};
use super::migrate;
use super::project::{PROFILE, approve_as_skill, link};
use super::sample;
use crate::connectors::manager::tests::{bearer, draft};
use crate::connectors::manager::{CallError, Change};
use crate::connectors::model::Status as Connection;
use crate::connectors::test_support::{MockConfig, MockMode, MockServer, run};
use crate::plugins::PluginError;
use crate::plugins::editor::{InProject, Owner, View};
use crate::plugins::folder::Audience;
use crate::plugins::project::Status;
use crate::plugins::runtime::{Installed, ReplyPlugins};
use crate::plugins::start::Start;
use crate::profile::{self, BoundUser};

/// The editor of an account with the projects `web`, which has a folder, and
/// `loose`, which has none.
pub struct Site {
    pub app: App,
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
}

fn sign_in(realm: &Path) {
    let mut store = profile::load_or_seed(realm).unwrap();
    let mut user = BoundUser {
        id: "u1".into(),
        email: None,
        realm: String::new(),
    };
    user.realm = crate::realm::realm_hash(&user.realm_key(PROFILE));
    store.bind(PROFILE, user).unwrap();
    store.active_profile = Some(PROFILE.into());
    profile::save(realm, &store).unwrap();
}

impl Site {
    pub fn new() -> Self {
        let app = App::new();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        sign_in(app.h.realm_a.path());
        link(app.h.realm_a.path(), "web", &root);
        Self {
            app,
            _tmp: tmp,
            root,
        }
    }

    pub fn dir(&self, dir: &str) -> PathBuf {
        self.root.join(".nan/plugins").join(dir)
    }

    /// A new plugin of the project with the connector `draft`.
    async fn plugin(&self, draft: crate::connectors::validate::Draft) -> View {
        let empty = self.app.editor().open_draft().await.unwrap();
        let view = saved(self.app.connect(&empty, draft).await);
        let web = Some("web".to_owned());
        let editor = self.app.editor();
        let made = editor.commit_draft(id(&view), "Docs".into(), String::new(), web);
        made.await.unwrap()
    }

    async fn listed(&self) -> InProject {
        let projects = vec!["web".into(), "loose".into()];
        let mut listed = self.app.editor().in_projects(projects).await.unwrap();
        assert_eq!(listed.len(), 1, "only the one with a folder");
        listed.remove(0)
    }
}

fn owner(dir: &str) -> Owner {
    Owner::Project {
        project: "web".into(),
        dir: dir.into(),
    }
}

#[test]
fn a_plugin_created_in_a_project_goes_to_its_folder_without_the_credentials() {
    let (site, server) = (Site::new(), private("one"));
    run(async {
        let view = site.plugin(bearer("Docs", &server.url, "one")).await;
        assert_eq!(view.owner, owner("docs"));
        assert_eq!((view.enabled, view.approval), (true, Status::Approved));
        site.app.wait_until(Connection::Connected).await;
        let text = std::fs::read_to_string(site.dir("docs").join("plugin.json")).unwrap();
        assert!(!text.contains("one") && !text.contains(&view.connectors[0].id));
        let listed = site.listed().await;
        assert_eq!(listed.plugins[0].owner, view.owner);
        let listed = site.app.editor().list().await.unwrap();
        assert!(listed.plugins.is_empty() && !listed.migrated);
        site.app.wait_until(Connection::Connected).await;
    });
}

#[test]
fn a_project_without_a_folder_is_no_destination() {
    let (site, server) = (Site::new(), server());
    run(async {
        let empty = site.app.editor().open_draft().await.unwrap();
        let view = saved(site.app.connect(&empty, draft("Docs", &server.url)).await);
        let editor = site.app.editor();
        let loose = Some("loose".to_owned());
        let made = editor.commit_draft(id(&view), "Docs".into(), String::new(), loose);
        assert_eq!(made.await, Err(PluginError::NoFolder));
        assert!(editor.get(view.owner.clone()).await.is_ok(), "it stays");
    });
}

#[test]
fn a_plugin_runs_only_while_its_files_are_the_approved_ones() {
    let (site, server) = (Site::new(), private("one"));
    run(async {
        let view = site.plugin(bearer("Docs", &server.url, "one")).await;
        site.app.wait_until(Connection::Connected).await;
        std::fs::write(site.dir("docs").join("notes.md"), "x").unwrap();

        let listed = site.listed().await;
        assert_eq!(listed.plugins[0].approval, Status::Changed);
        assert!(site.app.h.all().await.connectors.is_empty(), "it goes on");
        let editor = site.app.editor();
        let shown = editor.get(owner("docs")).await.unwrap();
        assert_eq!(shown.approval, Status::Changed);
        let change = form(None, "Triage", &[], &[]);
        let edit = editor.save_skill(owner("docs"), view.base.clone(), change);
        assert_eq!(edit.await, Err(PluginError::Stale));
        let deleted = editor.delete(owner("docs"), shown.base).await;
        assert_eq!(deleted, Err(PluginError::Stale));

        let review = editor.review("web".into(), "docs".into()).await.unwrap();
        let wrong = editor.approve("web".into(), "docs".into(), "other".into());
        assert_eq!(wrong.await, Err(PluginError::Stale));
        let approved = editor.approve("web".into(), "docs".into(), review.sha256);
        let approved = approved.await.unwrap();
        assert_eq!(approved.connectors[0].id, view.connectors[0].id);
        site.app.wait_until(Connection::Connected).await;
    });
}

#[test]
fn approving_that_a_connector_goes_deletes_its_credentials() {
    let (site, server) = (Site::new(), private("one"));
    run(async {
        site.plugin(bearer("Docs", &server.url, "one")).await;
        assert!(!site.app.h.vault.is_empty());
        let changed = sample().build(Audience::Shared).unwrap();
        super::project::write(&site.dir("docs"), changed.files());
        let editor = site.app.editor();
        let review = editor.review("web".into(), "docs".into()).await.unwrap();
        assert!(review.changes.is_some());
        let approved = editor.approve("web".into(), "docs".into(), review.sha256);
        assert_eq!(approved.await.unwrap().connectors[0].name, "Linear");
        assert!(site.app.h.vault.is_empty());
    });
}

#[test]
fn a_project_plugin_is_edited_switched_and_deleted_like_the_others() {
    let site = Site::new();
    let config = MockConfig::new(MockMode::Streamable).tools(&["search"]);
    let server = MockServer::start(config.require("authorization", "Bearer one"));
    run(async {
        let view = site.plugin(bearer("Docs", &server.url, "one")).await;
        let view = site.app.write(&view, None, "Triage").await;
        assert_eq!(view.skills[0].name, "triage");
        assert!(site.dir("docs").join("skills/triage/SKILL.md").is_file());
        let editor = site.app.editor();
        let base = view.base.clone().unwrap();
        let renamed = editor.describe(owner("docs"), base, "Notes".into(), String::new());
        assert_eq!(renamed.await.unwrap().name, "Notes");
        assert_eq!(site.listed().await.plugins[0].approval, Status::Approved);

        site.app.wait_until(Connection::Connected).await;
        let change = Change::SetTool {
            id: view.connectors[0].id.clone(),
            tool: "search".into(),
            enabled: false,
        };
        site.app.h.manager.change(change).await.unwrap();
        editor.set_enabled(owner("docs"), false).await.unwrap();
        let off = site.listed().await.plugins.remove(0);
        assert!(!off.enabled);
        editor.set_enabled(owner("docs"), true).await.unwrap();
        site.app.wait_until(Connection::Connected).await;
        let on = editor.get(owner("docs")).await.unwrap();
        let tool = on.connectors[0]
            .tools
            .iter()
            .find(|t| t.info.name == "search");
        assert!(!tool.unwrap().enabled, "it was forgotten");

        // A vault that refuses leaves everything as it was.
        site.app.h.vault.set_failing_deletes(true);
        let refused = editor.delete(owner("docs"), on.base.clone()).await;
        assert_eq!(refused, Err(PluginError::Vault));
        assert!(site.dir("docs").is_dir());
        site.app.h.vault.set_failing_deletes(false);
        let old = editor.delete(owner("docs"), view.base).await;
        assert_eq!(old, Err(PluginError::Stale), "it was renamed since");
        editor.delete(owner("docs"), on.base).await.unwrap();
        assert!(!site.dir("docs").exists());
        assert!(site.app.h.vault.is_empty());
        assert!(site.app.h.all().await.connectors.is_empty());
    });
}

#[test]
fn listing_a_project_starts_nothing_until_it_is_on_screen() {
    let (mut site, server) = (Site::new(), private("one"));
    run(async {
        site.plugin(bearer("Docs", &server.url, "one")).await;
        site.app.wait_until(Connection::Connected).await;
        site.app.restart().await;
        let before = server.received("initialize");
        for _ in 0..2 {
            let listed = site.listed().await;
            assert_eq!(listed.plugins[0].connectors[0].status, Connection::Idle);
        }
        assert!(site.app.h.all().await.connectors.is_empty());
        assert_eq!(server.received("initialize"), before);

        let editor = site.app.editor();
        editor
            .show_projects(vec!["web".into(), "loose".into()])
            .await;
        site.app.wait_until(Connection::Connected).await;
        let listed = site.listed().await;
        assert_eq!(
            listed.plugins[0].connectors[0].status,
            Connection::Connected
        );
    });
}

#[test]
fn a_reply_keeps_its_connectors_when_the_files_change() {
    let (site, server) = (Site::new(), private("one"));
    run(async {
        let view = site.plugin(bearer("Docs", &server.url, "one")).await;
        site.app.wait_until(Connection::Connected).await;
        let realm = site.app.h.manager.realm().await.unwrap();
        let reply = async || {
            let at = realm.dir.clone();
            let read = move || Installed::of_project(&at, "web");
            site.app.editor().open_project(&realm, "web", read).await
        };
        let (found, first) = reply().await;
        assert_eq!(found.plugins.len(), 1);
        let connected = server.received("initialize");
        std::fs::write(site.dir("docs").join("notes.md"), "x").unwrap();
        site.listed().await;
        let (found, second) = reply().await;
        assert!(found.plugins.is_empty(), "the next reply leaves it out");
        site.app.wait_until(Connection::Connected).await;
        assert_eq!(server.received("initialize"), connected);

        drop(second);
        site.listed().await;
        assert_eq!(site.app.h.all().await.connectors.len(), 1);
        drop(first);
        site.app.none_left().await;

        // One that the user changes is not kept.
        let editor = site.app.editor();
        let review = editor.review("web".into(), "docs".into()).await.unwrap();
        let approved = editor.approve("web".into(), "docs".into(), review.sha256);
        let approved = approved.await.unwrap();
        assert_eq!(approved.connectors[0].id, view.connectors[0].id);
        let (_, _third) = reply().await;
        editor.delete(owner("docs"), approved.base).await.unwrap();
        assert!(site.app.h.all().await.connectors.is_empty());
    });
}

#[test]
fn a_reply_keeps_its_connectors_but_not_the_choices_of_before() {
    let config = MockConfig::new(MockMode::Streamable).tools(&["echo", "other"]);
    let (site, server) = (Site::new(), MockServer::start(config));
    run(async {
        let view = site.plugin(draft("Docs", &server.url)).await;
        site.app.wait_until(Connection::Connected).await;
        let manager = &site.app.h.manager;
        let realm = manager.realm().await.unwrap();
        let at = realm.dir.clone();
        let read = move || Installed::of_project(&at, "web");
        let (_, _reply) = site.app.editor().open_project(&realm, "web", read).await;
        let id = view.connectors[0].id.clone();
        let change = Change::SetTool {
            id: id.clone(),
            tool: "other".into(),
            enabled: false,
        };
        site.app.h.change(change).await;
        let call = async |tool| {
            let limit = Duration::from_secs(5);
            manager
                .call_tool(&id, tool, Default::default(), limit)
                .await
        };
        // Neither listing the project nor opening the plugin stops it.
        std::fs::write(site.dir("docs").join("notes.md"), "x").unwrap();
        site.listed().await;
        let changed = site.app.editor().get(owner("docs")).await.unwrap();
        assert_ne!(changed.approval, Status::Approved);
        assert!(call("echo").await.is_ok());
        assert_eq!(call("other").await, Err(CallError::Unavailable));
        std::fs::write(site.dir("docs").join("plugin.json"), "{").unwrap();
        assert!(site.app.editor().get(owner("docs")).await.is_err());
        assert!(call("echo").await.is_ok());
        assert_eq!(call("other").await, Err(CallError::Unavailable));
    });
}

#[test]
fn leaving_an_account_forgets_none_of_its_projects() {
    let (site, server) = (Site::new(), private("one"));
    let realm = site.app.h.realm_a.path().to_owned();
    let homes = realm.join("plugins/.nan/projects");
    let state = || {
        let mut homes = std::fs::read_dir(&homes).unwrap();
        homes.next().unwrap().unwrap().path().join("state.json")
    };
    run(async {
        site.plugin(bearer("Docs", &server.url, "one")).await;
        let raw = std::fs::read(state()).unwrap();
        let mut record: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        record["seen_at"] = 1.into();
        std::fs::write(state(), record.to_string()).unwrap();
        // Signed out, no one says where the folder of the project is.
        let mut profiles = profile::load_or_seed(&realm).unwrap();
        profiles.active_profile = None;
        profile::save(&realm, &profiles).unwrap();
        site.app.h.use_realm_b();
        site.app.editor().open_realm().await;
        site.app.h.reload_realm_a().await;
        site.app.editor().open_realm().await;
        assert!(state().is_file() && !site.app.h.vault.is_empty());

        sign_in(&realm);
        site.app.h.use_realm_b();
        site.app.editor().open_realm().await;
        site.app.h.reload_realm_a().await;
        site.app.editor().open_realm().await;
        let raw = std::fs::read(state()).unwrap();
        let mut record: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert!(record["seen_at"].as_i64().unwrap() > 1, "it was seen");
        assert_eq!(site.listed().await.plugins[0].approval, Status::Approved);

        // The folders that the person gave access to cannot be read.
        record["seen_at"] = 1.into();
        std::fs::write(state(), record.to_string()).unwrap();
        let grants = realm.join(crate::tools::grants::STORE_FILE);
        let good = std::fs::read(&grants).unwrap();
        std::fs::remove_file(&grants).unwrap();
        std::fs::create_dir(&grants).unwrap();
        site.app.h.use_realm_b();
        site.app.editor().open_realm().await;
        site.app.h.reload_realm_a().await;
        site.app.editor().open_realm().await;
        assert!(state().is_file() && !site.app.h.vault.is_empty());
        std::fs::remove_dir(&grants).unwrap();
        std::fs::write(&grants, good).unwrap();
        assert_eq!(site.listed().await.plugins[0].approval, Status::Approved);
    });
}

#[test]
fn a_chat_can_pick_a_skill_by_the_id_that_its_screen_has() {
    let site = Site::new();
    run(async {
        let editor = site.app.editor();
        for project in [None, Some("web".to_owned())] {
            let empty = editor.open_draft().await.unwrap();
            let view = site.app.write(&empty, None, "Triage").await;
            let Owner::Draft { id } = &view.owner else {
                panic!("a draft");
            };
            let made = editor.commit_draft(id, "Notes".into(), String::new(), project.clone());
            let id = made.await.unwrap().skills[0].id.clone().unwrap();

            let realm = site.app.h.realm_a.path();
            let there = project.and_then(|id| {
                let scope = link(realm, &id, &site.root);
                Installed::project(realm, PROFILE, &scope)
            });
            let reply = ReplyPlugins::of(&Installed::app(realm), there.as_ref());
            assert_eq!(reply.pick(&id).unwrap().skill.title, "Triage");
        }
    });
}

#[test]
fn a_plugin_kept_as_a_skill_says_so_when_it_is_opened() {
    let site = Site::new();
    let dir = site.root.join(".nan/skills/deploy");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), super::skill_md("deploy")).unwrap();
    run(async {
        let editor = site.app.editor();
        let review = editor.review("web".into(), "deploy".into()).await.unwrap();
        let approved = editor.approve("web".into(), "deploy".into(), review.sha256);
        assert!(approved.await.unwrap().legacy);
        let view = editor.get(owner("deploy")).await.unwrap();
        assert!(view.legacy);
        let moved = site.app.write(&view, None, "Triage").await;
        assert!(!moved.legacy);
        assert!(!dir.exists());
    });
}

#[test]
fn an_account_of_a_version_without_plugins_opens_with_everything_working() {
    let site = Site::new();
    let config = MockConfig::new(MockMode::Streamable).tools(&["search", "write"]);
    let server = MockServer::start(config.require("authorization", "Bearer one"));
    let (h, realm) = (&site.app.h, site.app.h.realm_a.path());
    let dir = site.root.join(".nan/skills/deploy");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), super::skill_md("deploy")).unwrap();
    let web = link(realm, "web", &site.root);
    approve_as_skill(realm, &web, "deploy", true);
    migrate::skill(realm, 2, "triage", true);
    run(async {
        let id = h.add(bearer("Docs", &server.url, "one")).await;
        site.app.wait_until(Connection::Connected).await;

        h.manager
            .change(Change::SetTool {
                id: id.clone(),
                tool: "write".into(),
                enabled: false,
            })
            .await
            .unwrap();

        let start = Start::default();
        start.describe(Default::default());
        *h.migrate.lock().unwrap() = Some(Box::new(move |realm, own| {
            start.run(&realm.dir, &own);
            Default::default()
        }));
        h.reload_realm_a().await;

        let editor = site.app.editor();
        let listed = editor.list().await.unwrap();
        assert!(listed.migrated && listed.failed.is_empty());
        let mut names = listed.plugins;
        names.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(names[0].name, "Docs");
        assert_eq!(names[0].connectors[0].id, id);
        assert!(names.iter().all(|plugin| plugin.enabled));
        site.app.wait_until(Connection::Connected).await;

        let project = Installed::project(realm, PROFILE, &web).unwrap();
        let reply = ReplyPlugins::of(&Installed::app(realm), Some(&project));
        let there = site.listed().await.plugins;
        assert_eq!(there.len(), 1);
        for folder in ["deploy", "skill-creator", "triage"] {
            let mut all = names.iter().chain(&there).flat_map(|plugin| &plugin.skills);
            let skill = all.find(|skill| skill.name == folder).unwrap();
            let picked = reply.pick(skill.id.as_deref().unwrap());
            assert!(picked.is_some(), "{folder}");
        }
        assert_eq!(reply.names()[&id], "Docs");
        for restart in [false, true] {
            if restart {
                h.reload_realm_a().await;
                site.app.wait_until(Connection::Connected).await;
            }
            assert!(h.vault.has(&id));
            let tools = h.manager.reply_tools(reply.connectors()).await;
            assert_eq!(tools.tools.len(), 1);
            assert_eq!(tools.tools[0].tool.name, "search");
        }
    });
}

#[test]
fn forgetting_a_project_stops_its_connectors_and_deletes_their_credentials() {
    let (site, server) = (Site::new(), private("one"));
    run(async {
        site.plugin(bearer("Docs", &server.url, "one")).await;
        site.app.wait_until(Connection::Connected).await;
        assert!(!site.app.h.vault.is_empty());
        let editor = site.app.editor();
        editor.forget_project("web".into()).await.unwrap();
        site.app.none_left().await;
        assert!(site.app.h.vault.is_empty());
        // The files are of the project, and nothing in them is approved.
        assert!(site.dir("docs").is_dir());
        assert_eq!(site.listed().await.plugins[0].approval, Status::New);
    });
}
