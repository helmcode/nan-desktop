use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{connector, file, skill_md};
use crate::plugins::folder::Edit;
use crate::plugins::manifest::Manifest;
use crate::plugins::runtime::{Installed, ReplyPlugins};
use crate::plugins::store::{self, Plugin, State};
use crate::skills::load_tool::{self, GONE, NOT_PERMITTED, UNKNOWN_KEY, UNREADABLE};
use crate::skills::session::ReplySkills;
use crate::skills::store::Quarantine;

const PROFILE: &str = "nan";

/// A realm with a conversation, and a project's plugins next to it.
struct Fixture {
    tmp: tempfile::TempDir,
    conn: Connection,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let conn = crate::chat_store::open_db(tmp.path()).unwrap();
        conn.execute(
            "INSERT INTO conversations (id, profile_id, created_at, updated_at) \
             VALUES (1, 'nan', 't', 't')",
            [],
        )
        .unwrap();
        Self { tmp, conn }
    }

    fn realm(&self) -> &Path {
        self.tmp.path()
    }

    fn app(&self) -> PathBuf {
        store::dir_in(self.realm())
    }

    fn project(&self) -> PathBuf {
        self.realm().join("web")
    }

    /// The reply of a chat in the project.
    fn in_project(&self) -> ReplyPlugins {
        self.in_folder(&self.project())
    }

    /// The reply of a chat in the project whose plugins are in `folder`.
    fn in_folder(&self, folder: &Path) -> ReplyPlugins {
        ReplyPlugins::of(read(&self.app()), Some(read(folder)))
    }

    fn skills(&self, plugins: &ReplyPlugins, picked: Option<&str>) -> ReplySkills {
        let picked = picked.and_then(|id| plugins.pick(id));
        plugins.skills(self.realm(), &self.conn, PROFILE, 1, picked, None)
    }

    fn load(&self, reply: &ReplySkills, arguments: serde_json::Value) -> String {
        load_tool::run_at(
            self.realm(),
            PROFILE,
            Some(1),
            reply,
            &arguments.to_string(),
        )
    }

    fn load_key(&self, reply: &ReplySkills, key: &str) -> String {
        self.load(reply, serde_json::json!({ "key": key }))
    }
}

fn read(root: &Path) -> Installed<'_> {
    let (plugins, unreadable) = store::list(root, 1).unwrap();
    Installed {
        root,
        plugins,
        incomplete: !unreadable.is_empty(),
    }
}

/// A plugin in `root` called `name`, with a connector and the skill `skill`.
fn install(root: &Path, name: &str, skill: &str) -> Plugin {
    let text = skill_md(skill);
    install_with(root, name, skill, &text)
}

fn install_with(root: &Path, name: &str, skill: &str, text: &str) -> Plugin {
    let mut manifest = Manifest::new(name, Some("Only for people"));
    manifest.add_connector(connector("Linear", "https://mcp.linear.app/mcp"));
    let mut edit = Edit::new(manifest);
    edit.set_skill(
        skill,
        vec![
            file("SKILL.md", text),
            file("references/labels.md", "# Labels\n"),
        ],
    );
    let id = store::new_id();
    let state = State::new(1);
    store::create(root, &id, name, &[], edit, state, Quarantine::Paths(&[])).unwrap()
}

fn set_enabled(root: &Path, plugin: &Plugin, enabled: bool) {
    store::update_state(root, &plugin.sidecar.id, |state| state.enabled = enabled).unwrap();
}

fn connector_id(plugin: &Plugin) -> &str {
    &plugin.sidecar.state.connectors["linear"].id
}

fn skill_id<'a>(plugin: &'a Plugin, name: &str) -> &'a str {
    &plugin.sidecar.state.skills[name].id
}

fn connectors(plugins: &ReplyPlugins) -> Vec<&str> {
    plugins.connectors().iter().map(String::as_str).collect()
}

fn sorted(mut ids: Vec<&str>) -> Vec<&str> {
    ids.sort_unstable();
    ids
}

/// Everything the skills add to a request.
fn sent(reply: &ReplySkills) -> String {
    let tool = load_tool::tool_definition(&reply.keys());
    format!("{:?}\n{tool}", reply.messages())
}

#[test]
fn a_project_plugin_is_only_in_the_chats_of_its_project() {
    let f = Fixture::new();
    let app = install(&f.app(), "Everywhere", "triage");
    let web = install(&f.project(), "Web", "deploy");

    let outside = ReplyPlugins::build(f.realm());
    assert_eq!(connectors(&outside), [connector_id(&app)]);
    let reply = f.skills(&outside, None);
    assert_eq!(reply.keys(), ["triage"]);
    assert!(!sent(&reply).contains("deploy"));
    assert_eq!(f.load_key(&reply, "deploy"), UNKNOWN_KEY);
    let project_skill = format!("project:{}", skill_id(&web, "deploy"));

    let inside = f.in_project();
    assert_eq!(
        connectors(&inside),
        sorted(vec![connector_id(&app), connector_id(&web)])
    );
    assert!(inside.pick(&project_skill).is_some());
    let reply = f.skills(&inside, None);
    assert_eq!(reply.keys(), ["deploy", "triage"]);
    assert!(sent(&reply).contains("<skill key=\\\"deploy\\\" source=\\\"project\\\">"));

    let other_folder = f.realm().join("docs");
    let docs = install(&other_folder, "Docs", "publish");
    let other = f.in_folder(&other_folder);
    assert_eq!(
        connectors(&other),
        sorted(vec![connector_id(&app), connector_id(&docs)])
    );
    let reply = f.skills(&other, None);
    assert_eq!(reply.keys(), ["publish", "triage"]);
    assert!(!sent(&reply).contains("deploy"));
    assert_eq!(f.load_key(&reply, "deploy"), UNKNOWN_KEY);

    // Picked in a chat of the project and sent in one that is not.
    for plugins in [&outside, &other] {
        assert!(plugins.pick(&project_skill).is_none());
        let picked = inside.pick(&project_skill);
        let reply = plugins.skills(f.realm(), &f.conn, PROFILE, 1, picked, None);
        assert!(reply.forced.is_none());
    }
}

#[test]
fn a_project_plugin_that_is_on_replaces_the_whole_app_plugin_with_its_folder_name() {
    let f = Fixture::new();
    let app = install(&f.app(), "Issues", "triage");
    let project = install(&f.project(), "Issues", "sort");
    assert_eq!(app.sidecar.dir, project.sidecar.dir);

    let on = f.in_project();
    assert_eq!(connectors(&on), [connector_id(&project)]);
    assert_eq!(f.skills(&on, None).keys(), ["sort"]);

    set_enabled(&f.project(), &project, false);
    let off = f.in_project();
    assert_eq!(connectors(&off), [connector_id(&app)]);
    assert_eq!(f.skills(&off, None).keys(), ["triage"]);
}

#[test]
fn a_plugin_that_is_off_gives_nothing() {
    let f = Fixture::new();
    let plugin = install(&f.app(), "Issues", "triage");
    let id = skill_id(&plugin, "triage");
    let on = ReplyPlugins::build(f.realm());
    let before = f.skills(&on, None);
    let picked = f.skills(&on, Some(id));
    assert!(picked.forced.is_some());
    assert!(f.load_key(&before, "triage").contains("Do triage."));

    set_enabled(&f.app(), &plugin, false);
    let off = ReplyPlugins::build(f.realm());
    assert!(off.connectors().is_empty());
    assert!(off.pick(id).is_none());
    let reply = f.skills(&off, None);
    assert!(reply.messages().is_empty());
    assert!(!reply.offers_tool());
    assert_eq!(f.load_key(&reply, "triage"), UNKNOWN_KEY);

    // Replies that started while it was on.
    for reply in [&before, &picked] {
        assert_eq!(f.load_key(reply, "triage"), NOT_PERMITTED);
        let labels = serde_json::json!({ "key": "triage", "file": "references/labels.md" });
        assert_eq!(f.load(reply, labels), NOT_PERMITTED);
    }
    store::delete(&f.app(), &plugin.sidecar.id).unwrap();
    assert_eq!(f.load_key(&before, "triage"), GONE);
}

#[test]
fn a_skill_of_a_plugin_loads_with_its_folder_and_files() {
    let f = Fixture::new();
    install(&f.app(), "Issues", "triage");
    let reply = f.skills(&ReplyPlugins::build(f.realm()), None);
    let block = f.load_key(&reply, "triage");
    let folder = f.app().join("issues/skills/triage");
    assert!(folder.join("SKILL.md").is_file());
    assert!(block.contains(&format!("Skill directory: {}\n", folder.display())));
    assert!(block.contains("<file path=\"references/labels.md\" bytes=\"9\"/>"));
    let labels = serde_json::json!({ "key": "triage", "file": "references/labels.md" });
    assert!(f.load(&reply, labels).contains("# Labels"));
}

#[test]
fn a_skill_the_model_must_not_choose_is_only_for_the_user_to_pick() {
    let f = Fixture::new();
    let text =
        "---\nname: ship\ndescription: Ships it\ndisable-model-invocation: true\n---\n\nShip.";
    let plugin = install_with(&f.app(), "Releases", "ship", text);
    let plugins = ReplyPlugins::build(f.realm());
    let reply = f.skills(&plugins, None);
    assert!(reply.messages().is_empty());
    assert_eq!(f.load_key(&reply, "ship"), UNKNOWN_KEY);

    let reply = f.skills(&plugins, Some(skill_id(&plugin, "ship")));
    assert_eq!(reply.keys(), ["ship"]);
    let labels = serde_json::json!({ "key": "ship", "file": "references/labels.md" });
    assert!(f.load(&reply, labels).contains("# Labels"));
}

#[test]
fn the_name_and_description_of_a_plugin_are_in_no_request() {
    let f = Fixture::new();
    // Its folder name, `gestion-de-incidencias`, can be in a request.
    let name = "Gestión de incidencias";
    let plugin = install(&f.app(), name, "triage");
    let plugins = ReplyPlugins::build(f.realm());
    let picked = f.skills(&plugins, Some(skill_id(&plugin, "triage")));
    let reply = f.skills(&plugins, None);
    let block = f.load_key(&reply, "triage");
    assert!(block.contains("Do triage."));
    for text in [sent(&picked), sent(&reply), block] {
        assert!(text.contains("triage"));
        assert!(!text.contains(name) && !text.contains("Only for people"));
    }
}

#[test]
fn a_skill_adds_text_and_nothing_else() {
    let f = Fixture::new();
    let text = "---\nname: triage\ndescription: Sorts\nmodel: big-model\n\
                allowed-tools: run_command\n---\n\nSort them.";
    let plugin = install_with(&f.app(), "Issues", "triage", text);
    let plugins = ReplyPlugins::build(f.realm());
    assert_eq!(connectors(&plugins), [connector_id(&plugin)]);
    let reply = f.skills(&plugins, None);
    let before = sent(&reply);
    let block = f.load_key(&reply, "triage");
    assert!(block.contains("Sort them."));
    for sent in [&before, &block] {
        assert!(!sent.contains("big-model") && !sent.contains("run_command"));
    }
    // The next reply, which has the skill loaded, can call nothing more.
    let after = ReplyPlugins::build(f.realm());
    assert_eq!(connectors(&after), connectors(&plugins));
    let next = f.skills(&after, None);
    assert!(next.is_loaded("triage"));
    assert_eq!(
        load_tool::tool_definition(&next.keys()),
        load_tool::tool_definition(&reply.keys())
    );
    let sent = sent(&next);
    assert!(sent.contains("Sort them."));
    assert!(!sent.contains("big-model") && !sent.contains("run_command"));
}

#[test]
fn skills_with_the_same_name_get_the_folder_of_their_plugin_in_their_key() {
    let f = Fixture::new();
    install(&f.app(), "Issues", "triage");
    let alone = f.skills(&ReplyPlugins::build(f.realm()), None);
    assert_eq!(alone.keys(), ["triage"]);
    f.load_key(&alone, "triage");

    install(&f.app(), "Bugs", "triage");
    install(&f.app(), "Releases", "ship");
    let app = f.skills(&ReplyPlugins::build(f.realm()), None);
    let keys = ["bugs:triage", "issues:triage", "ship"];
    assert_eq!(app.keys(), keys);
    // The one loaded before the other was installed, and only that one.
    assert!(app.is_loaded("issues:triage"));
    assert!(!app.is_loaded("bugs:triage"));
    assert_eq!(app.recorded[0].key, "issues:triage");

    install(&f.project(), "Web", "triage");
    let inside = f.skills(&f.in_project(), None);
    assert_eq!(
        inside.keys(),
        ["bugs:triage", "issues:triage", "ship", "web:triage"]
    );
    assert!(inside.is_loaded("issues:triage"));
}

#[test]
fn loaded_skills_wait_for_plugins_that_could_not_be_read() {
    let f = Fixture::new();
    let plugin = install(&f.app(), "Issues", "triage");
    install(&f.app(), "Releases", "ship");
    let all = f.skills(&ReplyPlugins::build(f.realm()), None);
    f.load_key(&all, "triage");
    f.load_key(&all, "ship");

    let manifest = f.app().join("issues/plugin.json");
    let good = std::fs::read(&manifest).unwrap();
    std::fs::write(&manifest, "{").unwrap();
    // A reply that started before.
    let labels = serde_json::json!({ "key": "triage", "file": "references/labels.md" });
    assert_eq!(f.load(&all, labels), UNREADABLE);
    let broken = f.skills(&ReplyPlugins::build(f.realm()), None);
    assert_eq!(broken.keys(), ["ship"]);
    assert!(broken.is_loaded("ship"));
    assert!(!sent(&broken).contains("triage"));

    std::fs::write(&manifest, good).unwrap();
    let repaired = f.skills(&ReplyPlugins::build(f.realm()), None);
    assert!(repaired.is_loaded("triage") && repaired.is_loaded("ship"));

    store::delete(&f.app(), &plugin.sidecar.id).unwrap();
    f.skills(&ReplyPlugins::build(f.realm()), None);
    let left = crate::skills::session::recorded(&f.conn, 1).unwrap();
    let left: Vec<_> = left.iter().map(|load| load.key.as_str()).collect();
    assert_eq!(left, ["ship"]);
}

#[test]
fn a_project_keeps_its_skills_when_the_app_plugins_cannot_be_read() {
    let f = Fixture::new();
    install(&f.app(), "Issues", "triage");
    let web = install(&f.project(), "Web", "deploy");
    let before = f.skills(&f.in_project(), None);
    for skill in before.catalog.all.iter().map(|c| &c.skill) {
        crate::skills::session::record(&f.conn, 1, skill).unwrap();
    }

    let (app, project) = (f.app(), f.project());
    let nothing = Installed {
        root: &app,
        plugins: Vec::new(),
        incomplete: true,
    };
    let plugins = ReplyPlugins::of(nothing, Some(read(&project)));
    assert_eq!(connectors(&plugins), [connector_id(&web)]);
    let reply = f.skills(&plugins, None);
    assert_eq!(reply.keys(), ["deploy"]);
    assert!(reply.is_loaded("deploy"));

    let after = f.skills(&f.in_project(), None);
    assert!(after.is_loaded("deploy") && after.is_loaded("triage"));
}
