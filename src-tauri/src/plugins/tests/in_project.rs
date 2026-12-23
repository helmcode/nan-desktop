use std::path::{Path, PathBuf};

use super::editor::{App, form, id, private, saved, server};
use super::project::{PROFILE, link};
use super::sample;
use crate::connectors::manager::Change;
use crate::connectors::manager::tests::{bearer, draft};
use crate::connectors::model::Status as Connection;
use crate::connectors::test_support::{MockConfig, MockMode, MockServer, run};
use crate::plugins::PluginError;
use crate::plugins::editor::{InProject, Owner, View};
use crate::plugins::folder::Audience;
use crate::plugins::project::Status;
use crate::plugins::runtime::{Installed, ReplyPlugins};
use crate::profile::{self, BoundUser};

/// The editor of an account with the projects `web`, which has a folder, and
/// `loose`, which has none.
struct Site {
    app: App,
    _tmp: tempfile::TempDir,
    root: PathBuf,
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
    fn new() -> Self {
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

    fn dir(&self, dir: &str) -> PathBuf {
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
        assert!(site.app.editor().list().await.unwrap().plugins.is_empty());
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
