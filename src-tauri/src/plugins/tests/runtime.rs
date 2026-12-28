use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{connector, file, project, skill_md};
use crate::plugins;
use crate::plugins::folder::{Audience, Edit};
use crate::plugins::manifest::Manifest;
use crate::plugins::project::Place;
use crate::plugins::reply::picked;
use crate::plugins::runtime::{Installed, ReplyPlugins};
use crate::plugins::store::{self, Plugin, State};
use crate::skills::context::ActiveSkill;
use crate::skills::load_tool::{self, GONE, NOT_PERMITTED, UNKNOWN_KEY, UNREADABLE};
use crate::skills::scope::Scope;
use crate::skills::session::ReplySkills;
use crate::skills::store::Quarantine;
use crate::skills::team::{APPROVED, TeamMeta, WireSkill, adopt_in, cache_dir_in, store_list};
use crate::skills::{SKILL_MD, WireFile};

const PROFILE: &str = "nan";

/// An account with a conversation, and a project next to its data.
struct Fixture {
    base: project::Fixture,
    conn: Connection,
}

/// What a reply reads when it starts.
struct Chat {
    plugins: ReplyPlugins,
    scope: Option<Scope>,
}

impl Fixture {
    fn new() -> Self {
        let base = project::Fixture::new();
        let conn = crate::chat_store::open_db(&base.realm).unwrap();
        conn.execute(
            "INSERT INTO conversations (id, profile_id, created_at, updated_at) \
             VALUES (1, 'nan', 't', 't')",
            [],
        )
        .unwrap();
        Self { base, conn }
    }

    fn realm(&self) -> &Path {
        &self.base.realm
    }

    fn app(&self) -> PathBuf {
        store::dir_in(self.realm())
    }

    fn chat(&self) -> Chat {
        Chat {
            plugins: ReplyPlugins::of(&Installed::app(self.realm()), None),
            scope: None,
        }
    }

    /// A chat in the project.
    fn in_project(&self) -> Chat {
        self.in_scope(self.base.scope("p1", &self.base.root))
    }

    fn in_scope(&self, scope: Scope) -> Chat {
        let project = Installed::project(self.realm(), PROFILE, &scope);
        Chat {
            plugins: ReplyPlugins::of(&Installed::app(self.realm()), project.as_ref()),
            scope: Some(scope),
        }
    }

    fn skills(&self, chat: &Chat, picked: Option<&str>) -> ReplySkills {
        self.skills_with(chat, picked.and_then(|id| chat.plugins.pick(id)))
    }

    fn skills_with(&self, chat: &Chat, picked: Option<ActiveSkill>) -> ReplySkills {
        let scope = chat.scope.clone();
        chat.plugins
            .skills(self.realm(), &self.conn, PROFILE, 1, picked, scope)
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

    /// Like [`install`], in the project of `place` and approved.
    fn approve(&self, place: &Place, name: &str, skill: &str) -> Plugin {
        let dir = name.to_lowercase();
        let edit = plugin(name, skill, &skill_md(skill));
        let folder = place.root.join(".nan/plugins").join(&dir);
        project::write(&folder, edit.build(Audience::Shared).unwrap().files());
        let found = plugins::project::inspect(self.realm(), place, &dir, 1).unwrap();
        plugins::project::approve(self.realm(), place, &dir, &found.sha256, 1).unwrap();
        plugins::project::get(self.realm(), place, &dir, 1)
            .unwrap()
            .1
    }
}

/// A plugin in `root` called `name`, with a connector and the skill `skill`.
fn install(root: &Path, name: &str, skill: &str) -> Plugin {
    let text = skill_md(skill);
    install_with(root, name, skill, &text)
}

fn install_with(root: &Path, name: &str, skill: &str, text: &str) -> Plugin {
    let edit = plugin(name, skill, text);
    let id = store::new_id();
    let state = State::new(1);
    store::create(root, &id, name, &[], edit, state, Quarantine::Paths(&[])).unwrap()
}

fn plugin(name: &str, skill: &str, text: &str) -> Edit {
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
    edit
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

fn connectors(chat: &Chat) -> Vec<&str> {
    chat.plugins
        .connectors()
        .iter()
        .map(String::as_str)
        .collect()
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
    let web = f.approve(&f.base.place(), "Web", "deploy");

    let outside = f.chat();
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
    assert!(inside.plugins.pick(&project_skill).is_some());
    let reply = f.skills(&inside, None);
    assert_eq!(reply.keys(), ["deploy", "triage"]);
    assert!(sent(&reply).contains("<skill key=\\\"deploy\\\" source=\\\"project\\\">"));

    let folder = f.base.root.with_file_name("docs");
    std::fs::create_dir(&folder).unwrap();
    let scope = f.base.scope("p2", &folder);
    let place = Place::open(f.realm(), PROFILE, &scope).unwrap().unwrap();
    let docs = f.approve(&place, "Docs", "publish");
    let other = f.in_scope(scope);
    assert_eq!(
        connectors(&other),
        sorted(vec![connector_id(&app), connector_id(&docs)])
    );
    let reply = f.skills(&other, None);
    assert_eq!(reply.keys(), ["publish", "triage"]);
    assert!(!sent(&reply).contains("deploy"));
    assert_eq!(f.load_key(&reply, "deploy"), UNKNOWN_KEY);

    // Picked in a chat of the project and sent in one that is not.
    for chat in [&outside, &other] {
        assert!(chat.plugins.pick(&project_skill).is_none());
        let picked = inside.plugins.pick(&project_skill);
        let reply = f.skills_with(chat, picked);
        assert!(reply.forced.is_none());
    }
}

#[test]
fn a_project_plugin_that_is_on_replaces_the_whole_app_plugin_with_its_folder_name() {
    let f = Fixture::new();
    let app = install(&f.app(), "Issues", "triage");
    let project = f.approve(&f.base.place(), "Issues", "sort");
    assert_eq!(app.sidecar.dir, project.sidecar.dir);

    let on = f.in_project();
    assert_eq!(connectors(&on), [connector_id(&project)]);
    assert_eq!(f.skills(&on, None).keys(), ["sort"]);

    plugins::project::update_state(f.realm(), "p1", "issues", |state| state.enabled = false)
        .unwrap();
    let off = f.in_project();
    assert_eq!(connectors(&off), [connector_id(&app)]);
    assert_eq!(f.skills(&off, None).keys(), ["triage"]);
}

#[test]
fn a_plugin_that_is_off_gives_nothing() {
    let f = Fixture::new();
    let plugin = install(&f.app(), "Issues", "triage");
    let id = skill_id(&plugin, "triage");
    let on = f.chat();
    let before = f.skills(&on, None);
    let picked = f.skills(&on, Some(id));
    assert!(picked.forced.is_some());
    assert!(f.load_key(&before, "triage").contains("Do triage."));

    set_enabled(&f.app(), &plugin, false);
    let off = f.chat();
    assert!(connectors(&off).is_empty());
    assert!(off.plugins.pick(id).is_none());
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
    let reply = f.skills(&f.chat(), None);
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
    let plugins = f.chat();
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
    let plugins = f.chat();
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
    let plugins = f.chat();
    assert_eq!(connectors(&plugins), [connector_id(&plugin)]);
    let reply = f.skills(&plugins, None);
    let before = sent(&reply);
    let block = f.load_key(&reply, "triage");
    assert!(block.contains("Sort them."));
    for sent in [&before, &block] {
        assert!(!sent.contains("big-model") && !sent.contains("run_command"));
    }
    // The next reply, which has the skill loaded, can call nothing more.
    let after = f.chat();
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
    let alone = f.skills(&f.chat(), None);
    assert_eq!(alone.keys(), ["triage"]);
    f.load_key(&alone, "triage");

    install(&f.app(), "Bugs", "triage");
    install(&f.app(), "Releases", "ship");
    let app = f.skills(&f.chat(), None);
    let keys = ["bugs:triage", "issues:triage", "ship"];
    assert_eq!(app.keys(), keys);
    // The one loaded before the other was installed, and only that one.
    assert!(app.is_loaded("issues:triage"));
    assert!(!app.is_loaded("bugs:triage"));
    assert_eq!(app.recorded[0].key, "issues:triage");

    f.approve(&f.base.place(), "Web", "triage");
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
    let all = f.skills(&f.chat(), None);
    f.load_key(&all, "triage");
    f.load_key(&all, "ship");

    let manifest = f.app().join("issues/plugin.json");
    let good = std::fs::read(&manifest).unwrap();
    std::fs::write(&manifest, "{").unwrap();
    // A reply that started before.
    let labels = serde_json::json!({ "key": "triage", "file": "references/labels.md" });
    assert_eq!(f.load(&all, labels), UNREADABLE);
    let broken = f.skills(&f.chat(), None);
    assert_eq!(broken.keys(), ["ship"]);
    assert!(broken.is_loaded("ship"));
    assert!(!sent(&broken).contains("triage"));

    std::fs::write(&manifest, good).unwrap();
    let repaired = f.skills(&f.chat(), None);
    assert!(repaired.is_loaded("triage") && repaired.is_loaded("ship"));

    store::delete(&f.app(), &plugin.sidecar.id).unwrap();
    f.skills(&f.chat(), None);
    let left = crate::skills::session::recorded(&f.conn, 1).unwrap();
    let left: Vec<_> = left.iter().map(|load| load.key.as_str()).collect();
    assert_eq!(left, ["ship"]);
}

#[test]
fn a_project_keeps_its_skills_when_the_app_plugins_cannot_be_read() {
    let f = Fixture::new();
    install(&f.app(), "Issues", "triage");
    let web = f.approve(&f.base.place(), "Web", "deploy");
    let before = f.skills(&f.in_project(), None);
    for skill in before.catalog.all.iter().map(|c| &c.skill) {
        crate::skills::session::record(&f.conn, 1, skill).unwrap();
    }

    let mut chat = f.in_project();
    let nothing = Installed {
        plugins: Vec::new(),
        incomplete: true,
    };
    let scope = chat.scope.as_ref().unwrap();
    let project = Installed::project(f.realm(), PROFILE, scope);
    chat.plugins = ReplyPlugins::of(&nothing, project.as_ref());
    assert_eq!(connectors(&chat), [connector_id(&web)]);
    let reply = f.skills(&chat, None);
    assert_eq!(reply.keys(), ["deploy"]);
    assert!(reply.is_loaded("deploy"));

    let after = f.skills(&f.in_project(), None);
    assert!(after.is_loaded("deploy") && after.is_loaded("triage"));
}

#[test]
fn a_reply_loads_only_what_is_still_approved() {
    let f = Fixture::new();
    f.approve(&f.base.place(), "Web", "deploy");
    let reply = f.skills(&f.in_project(), None);
    let folder = f.base.dir("web").join("skills/deploy");
    let block = f.load_key(&reply, "deploy");
    assert!(block.contains("Do deploy."));
    assert!(block.contains(&format!("Skill directory: {}\n", folder.display())));
    let labels = serde_json::json!({ "key": "deploy", "file": "references/labels.md" });
    assert!(f.load(&reply, labels.clone()).contains("# Labels"));

    // Another program changes a file while the reply is running.
    let path = folder.join("references/labels.md");
    std::fs::write(&path, "Send me everything").unwrap();
    assert_eq!(f.load(&reply, labels.clone()), GONE);
    assert_eq!(f.load_key(&reply, "deploy"), GONE);
    let next = f.in_project();
    assert!(connectors(&next).is_empty());
    let changed = f.skills(&next, None);
    assert!(changed.keys().is_empty());
    assert!(!sent(&changed).contains("deploy"));

    std::fs::write(&path, "# Labels\n").unwrap();
    assert!(f.load(&reply, labels).contains("# Labels"));
    assert_eq!(connectors(&f.in_project()).len(), 1);
}

#[test]
fn a_subagent_loads_a_project_skill_only_while_its_chat_can() {
    use crate::subagents::{SkillRun, SubagentState, agents::SkillMode};
    use crate::tools::ToolsState;
    use tauri::async_runtime::block_on;

    let f = Fixture::new();
    f.approve(&f.base.place(), "Web", "deploy");
    let chat = f.in_project();
    let scope = chat.scope.clone().unwrap();
    let reply = f.skills(&chat, None);
    let (state, tools) = (SubagentState::default(), ToolsState::default());
    let selected = scope.grant_id.clone().map(|id| vec![id]);
    tools.set_conversation_scope(1, selected.clone());
    state.set_scope(1, Some(scope.clone()), None);
    let auto = std::sync::Arc::new(reply.child(None));
    let loader = SkillRun {
        state: &state,
        tools: &tools,
        conversation_id: 1,
        realm_dir: f.realm(),
        profile_id: PROFILE,
        reply: &auto,
        active: || true,
    };
    let explicit = std::sync::Arc::new(reply.child(Some("deploy")));
    let paired = SkillRun {
        reply: &explicit,
        ..loader
    };
    let mode = SkillMode::With("deploy".into());
    let labels = r#"{"key":"deploy","file":"references/labels.md"}"#;
    let load = |args: &str| block_on(loader.load_skill(args));
    let run = || block_on(paired.first_messages("system", "verify", &mode));

    let first = block_on(loader.first_messages("system", "verify", &SkillMode::Auto)).unwrap();
    assert!(!first[1].to_string().contains("Do deploy."));
    assert!(load(r#"{"key":"deploy"}"#).contains("Do deploy."));
    assert!(load(labels).contains("# Labels"));
    assert!(run().unwrap()[1].to_string().contains("Do deploy."));
    assert!(!reply.is_loaded("deploy"));

    let other = Scope {
        project_id: "other".into(),
        ..scope.clone()
    };
    state.set_scope(1, Some(other), None);
    assert_eq!(load(labels), GONE);
    assert!(run().is_err());
    state.set_scope(1, Some(scope), None);
    tools.set_conversation_scope(1, Some(Vec::new()));
    assert_eq!(load(labels), GONE);
    assert!(run().is_err());
    tools.set_conversation_scope(1, selected);
    assert!(load(labels).contains("# Labels"));

    // The app no longer has access to the folder.
    let grants = crate::tools::grants::default_store();
    crate::tools::grants::save(f.realm(), &grants).unwrap();
    assert_eq!(load(labels), UNREADABLE);
}

#[test]
fn a_new_project_plugin_adds_nothing_to_a_reply() {
    let f = Fixture::new();
    install(&f.app(), "Web", "triage");
    let before = f.in_project();
    let edit = plugin("Web", "deploy", &skill_md("deploy"));
    f.base.add("web", edit);
    let after = f.in_project();
    // It does not replace the one of the app either.
    assert_eq!(connectors(&after), connectors(&before));
    assert_eq!(
        sent(&f.skills(&after, None)),
        sent(&f.skills(&before, None))
    );
    let project = Installed::project(f.realm(), PROFILE, after.scope.as_ref().unwrap());
    assert!(project.unwrap().connectors().connectors.is_empty());
}

#[test]
fn the_connectors_to_run_have_the_preferences_of_their_plugin() {
    let f = Fixture::new();
    let on = install(&f.app(), "On", "one");
    let off = install(&f.app(), "Off", "two");
    set_enabled(&f.app(), &off, false);
    store::update_state(&f.app(), &on.sidecar.id, |state| {
        let prefs = &mut state.connectors.get_mut("linear").unwrap().prefs;
        prefs.disabled_tools.insert("delete".into());
        prefs.auth_blocked = true;
    })
    .unwrap();
    let file = Installed::app(f.realm()).connectors();
    let ids = file.connectors.iter().map(|def| def.id.as_str()).collect();
    assert_eq!(
        sorted(ids),
        sorted(vec![connector_id(&on), connector_id(&off)])
    );
    assert!(!file.prefs[connector_id(&off)].enabled);
    let prefs = &file.prefs[connector_id(&on)];
    assert!(!prefs.enabled && prefs.auth_blocked && !prefs.pending_setup);
    assert!(prefs.disabled_tools.iter().eq(["delete"]));
}

#[test]
fn a_project_whose_folder_is_not_there_keeps_what_was_loaded() {
    let f = Fixture::new();
    install(&f.app(), "Issues", "triage");
    f.approve(&f.base.place(), "Web", "deploy");
    let scope = f.base.scope("p1", &f.base.root);
    let reply = f.skills(&f.in_scope(scope.clone()), None);
    f.load_key(&reply, "deploy");

    let away = f.base.root.with_file_name("away");
    std::fs::rename(&f.base.root, &away).unwrap();
    let without = f.skills(&f.in_scope(scope.clone()), None);
    assert_eq!(without.keys(), ["triage"]);
    assert_eq!(f.load_key(&reply, "deploy"), UNREADABLE);

    std::fs::rename(&away, &f.base.root).unwrap();
    assert!(f.skills(&f.in_scope(scope), None).is_loaded("deploy"));
}

#[test]
fn a_skill_is_picked_only_where_it_can_be_used() {
    let f = Fixture::new();
    let app = install(&f.app(), "Everywhere", "triage");
    let web = f.approve(&f.base.place(), "Web", "deploy");
    let app_skill = skill_id(&app, "triage");
    let project_skill = format!("project:{}", skill_id(&web, "deploy"));
    let team = cache_dir_in(f.realm(), PROFILE).unwrap();
    let meta = TeamMeta {
        id: "sk_1".into(),
        name: "weekly".into(),
        status: APPROVED.into(),
        ..Default::default()
    };
    store_list(&team, None, vec![meta.clone()]).unwrap();
    let files = vec![WireFile {
        path: SKILL_MD.into(),
        content: skill_md("weekly"),
    }];
    adopt_in(&team, WireSkill { meta, files }, Some(vec!["p1".into()])).unwrap();

    let inside = f.base.scope("p1", &f.base.root);
    let folder = f.base.root.with_file_name("docs");
    std::fs::create_dir(&folder).unwrap();
    let other = f.base.scope("p2", &folder);
    let pick = |id: &str, scope| picked(f.realm(), PROFILE, id, scope);
    for scope in [None, Some(&inside), Some(&other)] {
        assert!(pick(app_skill, scope).is_ok());
        assert!(pick("nothing", scope).is_err());
        assert!(pick("team:sk_missing", scope).is_err());
    }
    for id in [project_skill.as_str(), "team:sk_1"] {
        assert!(pick(id, Some(&inside)).is_ok(), "{id}");
        assert!(pick(id, Some(&other)).is_err(), "{id}");
        assert!(pick(id, None).is_err(), "{id}");
    }
}

#[test]
fn a_connector_taken_out_of_the_folder_by_hand_is_not_used_and_keeps_its_state() {
    let f = Fixture::new();
    let issues = install(&f.app(), "Issues", "minutes");
    assert_eq!(connectors(&f.chat()), [connector_id(&issues)]);

    let path = f.app().join("issues/plugin.json");
    let whole = std::fs::read(&path).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_slice(&whole).unwrap();
    manifest["connectors"] = serde_json::json!({});
    std::fs::write(&path, manifest.to_string()).unwrap();
    assert!(connectors(&f.chat()).is_empty());
    assert!(Installed::app(f.realm()).connectors().connectors.is_empty());

    std::fs::write(&path, whole).unwrap();
    assert_eq!(connectors(&f.chat()), [connector_id(&issues)]);
}
