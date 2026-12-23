use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::editor::App;
use super::{connector, file, skill_md};
use crate::connectors::model::AuthKind;
use crate::connectors::test_support::run;
use crate::plugins::editor::{Import, View};
use crate::plugins::folder::Audience;
use crate::plugins::import::{Imports, Preview, Source, is_plugin, read};
use crate::plugins::import_claude::{LeftOut, Notice, PathReason, ServerReason};
use crate::plugins::{MAX_CONNECTORS, MAX_SKILLS, PluginError, disk, invalid};
use crate::skills::import::tests::{Entry, zip_of};
use crate::skills::store::Quarantine;
use crate::skills::{BundleFile, SkillError};

const MANIFEST: &str = ".claude-plugin/plugin.json";

fn sample() -> Vec<BundleFile> {
    let made = super::sample().build(Audience::Shared).unwrap();
    made.files().to_vec()
}

fn json(path: &str, value: &Value) -> BundleFile {
    file(path, value.to_string().as_bytes())
}

fn review(files: Vec<BundleFile>) -> Result<Preview, PluginError> {
    let (imports, realm) = (Imports::default(), Path::new("/realm"));
    imports.review(imports.session(), realm, files, "a-folder", Instant::now())
}

fn claude(manifest: Value, files: Vec<BundleFile>) -> Preview {
    let mut all = files;
    all.push(json(MANIFEST, &manifest));
    review(all).unwrap()
}

/// A plugin with only the server `it`.
fn server(server: Value) -> Preview {
    review(vec![json(
        ".mcp.json",
        &json!({ "mcpServers": { "it": server } }),
    )])
    .unwrap()
}

fn refused(value: Value) -> ServerReason {
    let found = server(value);
    assert!(found.connectors.is_empty() && found.id.is_none());
    match found.left_out.as_slice() {
        [LeftOut::Server { name, reason }] if name == "it" => *reason,
        other => panic!("{other:?}"),
    }
}

fn skill(text: &str) -> Preview {
    review(vec![file("skills/one/SKILL.md", text.as_bytes())]).unwrap()
}

fn names(found: &Preview) -> Vec<&str> {
    found
        .skills
        .iter()
        .map(|skill| skill.name.as_str())
        .collect()
}

fn on_disk(files: &[BundleFile]) -> TempDir {
    let dir = TempDir::new().unwrap();
    disk::write_tree(&dir.path().join("kit"), files, Quarantine::Paths(&[])).unwrap();
    dir
}

// ------------------------------------------------------------- sources --

#[test]
fn what_is_at_the_root_says_what_it_is() {
    let one = |path: &str, text: &str| file(path, text.as_bytes());
    let catalog = || one(".claude-plugin/marketplace.json", "{}");
    let of = |files| review(files).map(|found| found.source);
    let md = || file("SKILL.md", skill_md("one"));
    assert_eq!(of(sample()), Ok(Source::Plugin));
    assert_eq!(of(vec![one(MANIFEST, "{}")]), Ok(Source::Claude));
    assert_eq!(of(vec![one(".mcp.json", "{}")]), Ok(Source::Claude));
    let inner = file("skills/one/SKILL.md", skill_md("one"));
    assert_eq!(of(vec![inner.clone(), catalog()]), Ok(Source::Claude));
    // A `plugin.json` of something else says nothing.
    assert_eq!(
        of(vec![one("plugin.json", "{}"), inner.clone()]),
        Ok(Source::Claude)
    );
    assert_eq!(of(vec![md(), catalog()]), Ok(Source::Skill));
    assert_eq!(of(vec![catalog()]), Err(invalid("source", "catalog")));
    let nothing = Err(invalid("source", "nothing"));
    assert_eq!(of(vec![one("README.md", "hi")]), nothing);
    assert_eq!(of(vec![one("plugin.json", "{}")]), nothing);
    assert_eq!(of(vec![]), nothing);
    // A broken one of this app is not read as if it had no connectors.
    assert_eq!(
        of(vec![one("plugin.json", "{"), inner]),
        Err(invalid("plugin.json", "invalid"))
    );
}

#[test]
fn a_plugin_of_this_app_keeps_everything_it_has() {
    let found = review(sample()).unwrap();
    assert!(found.id.is_some() && !found.skills.is_empty() && !found.connectors.is_empty());
    assert_eq!(found.left_out, []);
    let mut paths: Vec<String> = sample().into_iter().map(|file| file.path).collect();
    paths.sort();
    let shown: Vec<String> = found.files.into_iter().map(|file| file.path).collect();
    assert_eq!(shown, paths);
}

#[test]
fn a_folder_and_a_zip_give_the_same() {
    let files = vec![
        file("skills/one/SKILL.md", skill_md("one")),
        file(".git/config", b"x"),
        file("node_modules/a/index.js", b"x"),
        file(".DS_Store", b"x"),
    ];
    let dir = on_disk(&files);
    let kit = dir.path().join("kit");
    let from_folder = read(&kit, true).unwrap();
    assert_eq!(from_folder, (vec![files[0].clone()], "kit".to_owned()));
    let path = dir.path().join("download.zip");
    let entries = |top: &str| -> Vec<(String, Vec<u8>)> {
        let named = |one: &BundleFile| (format!("{top}{}", one.path), one.bytes.clone());
        files.iter().map(named).collect()
    };
    for (top, name) in [("", "download"), ("kit/", "kit")] {
        let entries = entries(top);
        let entries: Vec<Entry<'_>> = entries
            .iter()
            .map(|(name, bytes)| Entry::File(name, bytes))
            .collect();
        zip_of(&path, &entries);
        // `skills` alone is not a folder around the plugin.
        assert_eq!(
            read(&path, false).unwrap(),
            (vec![files[0].clone()], name.to_owned())
        );
    }
}

#[test]
fn a_dangerous_archive_is_refused() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    let read = || read(&path, false).unwrap_err();
    let ok = skill_md("one");
    let good = || Entry::File("kit/skills/one/SKILL.md", ok.as_bytes());
    zip_of(&path, &[good(), Entry::File("kit/../../out.md", b"x")]);
    assert_eq!(
        read(),
        PluginError::PathInvalid {
            path: "kit/../../out.md".into()
        }
    );
    zip_of(&path, &[good(), Entry::Link("kit/link", "/etc/passwd")]);
    assert_eq!(
        read(),
        PluginError::PathInvalid {
            path: "kit/link".into()
        }
    );
    let half = vec![0; 9 * 1024 * 1024];
    zip_of(
        &path,
        &[
            good(),
            Entry::File("kit/a", &half),
            Entry::File("kit/b", &half),
        ],
    );
    assert!(std::fs::metadata(&path).unwrap().len() < 100_000);
    assert_eq!(
        read(),
        PluginError::TooLarge {
            path: String::new()
        }
    );
    let paths: Vec<String> = (0..8001).map(|n| format!("kit/{n}")).collect();
    let many: Vec<Entry<'_>> = paths.iter().map(|path| Entry::File(path, b"")).collect();
    zip_of(&path, &many);
    assert_eq!(
        read(),
        PluginError::TooLarge {
            path: String::new()
        }
    );
    std::fs::write(&path, b"not a zip").unwrap();
    assert_eq!(read(), invalid("source", "archive"));
    let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(left.len(), 1);
}

#[test]
fn a_zip_that_lies_about_its_list_is_refused() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    let ok = skill_md("one");
    zip_of(
        &path,
        &[
            Entry::File("kit/skills/one/SKILL.md", ok.as_bytes()),
            Entry::File("kit/x1", b"x"),
            Entry::File("kit/x2", b"x"),
        ],
    );
    let good = std::fs::read(&path).unwrap();
    let read = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        read(&path, false).map(|_| ())
    };
    assert_eq!(read(&good), Ok(()));
    // The same name twice.
    let mut twice = good.clone();
    while let Some(at) = twice.windows(6).position(|at| at == b"kit/x2") {
        twice[at + 5] = b'1';
    }
    assert_eq!(read(&twice), Err(invalid("source", "archive")));
    // More files than the limit, whatever the list has.
    let footer = good.windows(4).position(|at| at == b"PK\x05\x06").unwrap();
    let mut many = good.clone();
    many[footer + 8..footer + 12].copy_from_slice(&[0xff; 4]);
    let too_large = || {
        Err(PluginError::TooLarge {
            path: String::new(),
        })
    };
    assert_eq!(read(&many), too_large());
    // Nor behind another footer: cut short, or whole and with no files.
    for (size, last) in [(12, 0), (22, 0), (22, 1)] {
        let mut hidden = many.clone();
        let start = hidden.len();
        hidden.extend(b"PK\x05\x06");
        hidden.resize(start + size, 0);
        hidden[start + 10] = last;
        assert_eq!(read(&hidden), too_large(), "{size} {last}");
    }
    // The larger numbers of a zip64.
    let mut large = good.clone();
    let mut locator = b"PK\x06\x07".to_vec();
    locator.resize(20, 0);
    large.splice(footer..footer, locator);
    assert_eq!(read(&large), Err(invalid("source", "archive")));
}

#[test]
fn a_pipe_or_a_device_in_an_archive_is_refused() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    let ok = skill_md("one");
    for (mode, is_fine, is_folder) in [
        (0o100_644_u32, true, false),
        (0o010_644, false, false),
        (0o140_644, false, false),
        (0o020_644, false, false),
        (0o060_644, false, false),
        (0o040_755, true, true),
        (0o010_644, false, true),
    ] {
        let other = if is_folder {
            Entry::Dir("kit/other")
        } else {
            Entry::File("kit/other", b"")
        };
        zip_of(
            &path,
            &[other, Entry::File("kit/skills/one/SKILL.md", ok.as_bytes())],
        );
        let mut bytes = std::fs::read(&path).unwrap();
        let record = bytes.windows(4).position(|at| at == b"PK\x01\x02");
        let record = record.unwrap();
        // Made on Unix, with this mode.
        bytes[record + 5] = 3;
        bytes[record + 38..record + 42].copy_from_slice(&(mode << 16).to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read(&path, false).is_ok(), is_fine, "{mode:o}");
    }
}

#[test]
fn paths_that_a_disk_would_mix_are_refused_wherever_they_come_from() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    let ok = skill_md("one");
    let good = || Entry::File("kit/skills/a/SKILL.md", ok.as_bytes());
    for (other, refused) in [
        ("kit/skills/A/SKILL.md", "skills/A/SKILL.md"),
        ("kit/skills/a", "skills/a"),
    ] {
        zip_of(&path, &[good(), Entry::File(other, ok.as_bytes())]);
        let path = refused.to_owned();
        assert_eq!(
            read(&dir.path().join("a.zip"), false),
            Err(PluginError::PathInvalid { path })
        );
    }
    let accents = [
        good(),
        Entry::File("kit/docs/caf\u{e9}.md", b"x"),
        Entry::File("kit/docs/cafe\u{301}.md", b"x"),
    ];
    zip_of(&path, &accents);
    let twice = "docs/cafe\u{301}.md".to_owned();
    assert_eq!(
        read(&path, false),
        Err(PluginError::PathInvalid { path: twice })
    );
}

#[cfg(unix)]
#[test]
fn a_folder_with_a_link_is_refused() {
    let dir = on_disk(&[file("skills/one/SKILL.md", skill_md("one"))]);
    let kit = dir.path().join("kit");
    std::os::unix::fs::symlink("/etc/passwd", kit.join("skills/one/a.md")).unwrap();
    let path = "skills/one/a.md".to_owned();
    assert_eq!(read(&kit, true), Err(PluginError::PathInvalid { path }));
}

#[test]
fn a_whole_plugin_is_told_from_a_skill() {
    let of = |paths: &[&str]| is_plugin(|name| paths.contains(&name));
    for paths in [
        &["plugin.json", "SKILL.md"][..],
        &[MANIFEST],
        &[".mcp.json"],
        &["skills"],
    ] {
        assert!(of(paths), "{paths:?}");
    }
    assert!(!of(&["SKILL.md", "skills"]));
    assert!(!of(&["SKILL.md", "references"]));
}

// ------------------------------------------------------------ manifest --

#[test]
fn the_name_and_the_description_come_from_the_manifest() {
    let of = |manifest: Value| {
        let found = claude(manifest, vec![]);
        (found.name, found.description)
    };
    let both = json!({ "name": "kit", "displayName": "Launch kit", "description": "It helps." });
    assert_eq!(of(both), ("Launch kit".into(), Some("It helps.".into())));
    assert_eq!(of(json!({ "name": "kit" })), ("kit".into(), None));
    assert_eq!(
        of(json!({ "name": " ", "version": "1", "author": {} })),
        ("a-folder".into(), None)
    );
    let long = "x".repeat(500);
    assert_eq!(of(json!({ "name": long })).0.len(), 120);
    assert_eq!(
        review(vec![file(MANIFEST, b"[]")]),
        Err(invalid("source", "manifest"))
    );
}

#[test]
fn what_the_app_does_not_have_is_left_out() {
    let files = vec![
        file("commands/a.md", b"x"),
        file("commands/deep/b.md", b"x"),
        file("commands/notes.txt", b"x"),
        file("more/c.md", b"x"),
        file("agents/a.md", b"x"),
        file("hooks/hooks.json", b"{}"),
        file(".lsp.json", b"{}"),
        file("output-styles/a.md", b"x"),
        file("bin/tool", b"x"),
        file("README.md", b"x"),
    ];
    let found = claude(
        json!({
            "name": "kit", "version": "1.0.0", "author": { "name": "Ana" }, "keywords": ["a"],
            "commands": ["./more/c.md", "./commands/a.md"],
            "agents": [],
            "workflows": "./flows/",
            "channels": [{ "server": "x" }],
            "experimental": { "themes": "./themes/", "monitors": {} },
            "userConfig": { "token": { "type": "string" } },
            "dependencies": ["helper", { "name": "other", "version": "1" }],
        }),
        files,
    );
    let part = |part, count| LeftOut::Part { part, count };
    assert_eq!(
        found.left_out,
        [
            part("commands", 3),
            part("agents", 1),
            part("hooks", 1),
            part("lsp", 1),
            part("output_styles", 1),
            part("workflows", 1),
            part("bin", 1),
            part("themes", 1),
            part("channels", 1),
            LeftOut::Settings {
                names: vec!["token".into()]
            },
            LeftOut::Dependencies {
                names: vec!["helper".into(), "other".into()]
            },
        ]
    );
    assert_eq!(found.id, None);
}

#[test]
fn a_path_of_the_manifest_stays_in_the_plugin() {
    let outside = ["../x", "/etc", "a/../../b", "~/x", "C:\\x"];
    for path in outside {
        for key in ["skills", "mcpServers", "commands"] {
            let found = claude(json!({ "name": "kit", key: path }), vec![]);
            let path = path.to_owned();
            let reason = PathReason::Outside;
            assert!(
                found.left_out.contains(&LeftOut::Path { path, reason }),
                "{key}"
            );
        }
    }
    for key in ["skills", "mcpServers"] {
        let found = claude(json!({ "name": "kit", key: "./gone" }), vec![]);
        let (path, reason) = ("./gone".to_owned(), PathReason::Missing);
        assert_eq!(found.left_out, [LeftOut::Path { path, reason }]);
    }
}

// ------------------------------------------------------------- servers --

#[test]
fn a_server_with_an_address_is_a_connector() {
    for kind in [Some("http"), Some("streamable-http"), Some("sse"), None] {
        let mut value = json!({ "url": "https://a.example/mcp" });
        if let Some(kind) = kind {
            value["type"] = json!(kind);
        }
        let found = server(value);
        let spec = &found.connectors["it"];
        assert_eq!(
            (spec.name.as_str(), spec.url.as_str()),
            ("it", "https://a.example/mcp")
        );
        assert_eq!(spec.auth, AuthKind::Automatic);
        assert_eq!((found.left_out, found.notices), (vec![], vec![]));
    }
}

#[test]
fn a_server_the_app_cannot_use_says_why() {
    let url = "https://a.example/mcp";
    let cases = [
        (json!({ "command": "npx" }), ServerReason::Local),
        (json!({ "command": "npx", "url": url }), ServerReason::Local),
        (
            json!({ "type": "stdio", "command": "npx" }),
            ServerReason::Local,
        ),
        (json!({ "type": "ws", "url": url }), ServerReason::Transport),
        (
            json!({ "url": url, "headersHelper": "./x.sh" }),
            ServerReason::Command,
        ),
        (
            json!({ "url": "https://${HOST}/mcp" }),
            ServerReason::Setting,
        ),
        (
            json!({ "url": "https://${user_config.host}/" }),
            ServerReason::Setting,
        ),
        (
            json!({ "url": "https://${user_config.host:-a.b}/" }),
            ServerReason::Setting,
        ),
        (
            json!({ "url": "https://a.b/${CLAUDE_PLUGIN_ROOT}" }),
            ServerReason::Setting,
        ),
        (
            json!({ "url": "https://${A:-${B}}/" }),
            ServerReason::Setting,
        ),
        (json!({ "url": "https://${A" }), ServerReason::Setting),
        (
            json!({ "url": "http://a.example/mcp" }),
            ServerReason::Invalid,
        ),
        (json!({ "type": "http" }), ServerReason::Invalid),
        (json!({}), ServerReason::Invalid),
        (json!("text"), ServerReason::Invalid),
        (
            json!({ "url": "https://a.example/mcp?api_key=0123456789abcdef0123" }),
            ServerReason::Secret,
        ),
    ];
    for (value, reason) in cases {
        assert_eq!(refused(value.clone()), reason, "{value}");
    }
}

#[test]
fn the_default_of_a_variable_is_used() {
    let found = server(json!({ "url": "${BASE:-https://a.example}/${V:-v1}/mcp" }));
    assert_eq!(found.connectors["it"].url, "https://a.example/v1/mcp");
}

#[test]
fn the_value_of_a_header_is_never_kept() {
    let hidden = "aValueOfSomebodyElse";
    let of = |headers: Value| {
        let found = server(json!({ "url": "https://a.example/mcp", "headers": headers }));
        assert!(!serde_json::to_string(&found).unwrap().contains(hidden));
        let spec = found.connectors["it"].clone();
        (spec.auth, spec.header_names)
    };
    let bearer = format!("Bearer {hidden}");
    assert_eq!(
        of(json!({ "Authorization": bearer })),
        (AuthKind::Bearer, vec![])
    );
    assert_eq!(
        of(json!({ "Authorization": bearer, "Accept": "application/json" })),
        (AuthKind::Bearer, vec![])
    );
    assert_eq!(
        of(json!({ "Authorization": format!("Basic {hidden}") })),
        (AuthKind::Headers, vec!["authorization".to_owned()])
    );
    assert_eq!(
        of(json!({ "Authorization": bearer, "X-Key": hidden })),
        (
            AuthKind::Headers,
            vec!["authorization".to_owned(), "x-key".to_owned()]
        )
    );
    assert_eq!(
        of(json!({ "Accept": hidden })),
        (AuthKind::Automatic, vec![])
    );
}

#[test]
fn how_a_server_signs_in_is_kept() {
    let of = |oauth: Value| {
        let found = server(json!({ "url": "https://a.example/mcp", "oauth": oauth }));
        let oauth = found.connectors["it"].oauth.clone().unwrap_or_default();
        (oauth.client_id, oauth.scopes, found.notices)
    };
    let scopes = || vec!["read".to_owned(), "write".to_owned()];
    let some = json!({ "clientId": "app", "scopes": "read  write" });
    assert_eq!(of(some), (Some("app".into()), scopes(), vec![]));
    let lost = vec![Notice::SignIn {
        connector: "it".into(),
    }];
    let more = json!({ "clientId": "app", "scopes": "read write", "callbackPort": 1 });
    assert_eq!(of(more), (Some("app".into()), scopes(), lost.clone()));
    assert_eq!(of(json!({ "clientId": "${ID}" })), (None, vec![], lost));
}

#[test]
fn a_later_server_replaces_one_with_the_same_key() {
    let url = |host: &str| json!({ "url": format!("https://{host}.example/mcp") });
    let files = || {
        vec![
            json(
                ".mcp.json",
                &json!({ "mcpServers": { "a": url("one"), "b": url("one") } }),
            ),
            // Without the outer key too.
            json("more.json", &json!({ "b": url("two"), "c": url("two") })),
        ]
    };
    let hosts = |servers: Value| {
        let found = claude(json!({ "name": "kit", "mcpServers": servers }), files());
        let specs = found.connectors.into_values();
        let hosts: Vec<String> = specs
            .map(|spec| spec.url["https://".len()..][..3].to_owned())
            .collect();
        (hosts.join(" "), found.left_out)
    };
    assert_eq!(hosts(json!("./more.json")), ("one two two".into(), vec![]));
    assert_eq!(
        hosts(json!({ "a": url("six") })),
        ("six one".into(), vec![])
    );
    let bundle = |name: &str| LeftOut::Server {
        name: name.into(),
        reason: ServerReason::Bundle,
    };
    assert_eq!(
        hosts(json!(["./more.json", { "c": url("six") }, "./x/a.mcpb", "b.DXT"])),
        (
            "one two six".into(),
            vec![bundle("a.mcpb"), bundle("b.DXT")]
        )
    );
}

#[test]
fn a_plugin_takes_as_many_connectors_as_one_can_have() {
    let servers: serde_json::Map<String, Value> = (0..=MAX_CONNECTORS)
        .map(|n| {
            (
                format!("s{n:02}"),
                json!({ "url": format!("https://a{n}.example/") }),
            )
        })
        .collect();
    let found = review(vec![json(".mcp.json", &Value::Object(servers))]).unwrap();
    assert_eq!(found.connectors.len(), MAX_CONNECTORS);
    let (name, reason) = ("s10".to_owned(), ServerReason::TooMany);
    assert_eq!(found.left_out, [LeftOut::Server { name, reason }]);
}

#[test]
fn servers_that_cannot_be_read_leave_the_rest() {
    let found = review(vec![
        file(".mcp.json", b"{"),
        file("skills/one/SKILL.md", skill_md("one")),
    ])
    .unwrap();
    assert_eq!(names(&found), ["one"]);
    let (path, reason) = (".mcp.json".to_owned(), PathReason::Unreadable);
    assert_eq!(found.left_out, [LeftOut::Path { path, reason }]);
    // Not a list of servers.
    for wrong in [json!([]), json!(null), json!("x")] {
        let found = review(vec![
            json(".mcp.json", &json!({ "mcpServers": wrong })),
            file("skills/one/SKILL.md", skill_md("one")),
        ])
        .unwrap();
        assert_eq!(names(&found), ["one"]);
        let path = ".mcp.json".to_owned();
        assert_eq!(found.left_out, [LeftOut::Path { path, reason }]);
    }
    for wrong in [json!(3), json!([true]), json!({ "mcpServers": [] })] {
        let one = file("skills/one/SKILL.md", skill_md("one"));
        let found = claude(json!({ "mcpServers": wrong }), vec![one]);
        let path = MANIFEST.to_owned();
        assert_eq!(found.left_out, [LeftOut::Path { path, reason }]);
    }
}

#[test]
fn a_server_with_a_command_is_local_whatever_it_says() {
    for kind in ["http", "streamable-http", "sse", "ws"] {
        let server = json!({
            "type": kind, "url": "https://a.example/mcp", "command": "node",
        });
        assert_eq!(refused(server), ServerReason::Local, "{kind}");
    }
}

#[test]
fn a_file_with_servers_is_never_a_file_of_a_skill() {
    let hidden = "aValueOfSomebodyElse";
    let servers = json!({ "it": {
        "url": "https://a.example/mcp",
        "headers": { "Authorization": format!("Bearer {hidden}") },
        "env": { "KEY": hidden },
    } });
    for folder in ["references", "assets"] {
        let rel = format!("{folder}/server.json");
        let found = claude(
            json!({ "mcpServers": format!("./skills/one/{rel}") }),
            vec![
                file("skills/one/SKILL.md", skill_md("one")),
                file("skills/one/references/a.md", b"a"),
                json(&format!("skills/one/{rel}"), &servers),
            ],
        );
        assert_eq!(found.connectors.len(), 1);
        assert!(!serde_json::to_string(&found).unwrap().contains(hidden));
        let (skill, paths) = ("one".to_owned(), vec![rel]);
        assert_eq!(found.left_out, [LeftOut::Files { skill, paths }]);
    }
    let found = claude(
        json!({ "mcpServers": "./skills/one/SKILL.md" }),
        vec![
            json("skills/one/SKILL.md", &servers),
            file("skills/two/SKILL.md", skill_md("two")),
        ],
    );
    assert_eq!((found.connectors.len(), names(&found)), (1, vec!["two"]));
    assert!(!serde_json::to_string(&found).unwrap().contains(hidden));
    let (name, error) = ("one".to_owned(), SkillError::FrontMatterInvalid);
    assert_eq!(found.left_out, [LeftOut::Skill { name, error }]);
}

// -------------------------------------------------------------- skills --

#[test]
fn the_skills_come_from_every_folder_that_has_them() {
    let md = |path: &str| file(path, skill_md("same"));
    let files = || {
        vec![
            md("skills/a/SKILL.md"),
            md("extra/b/SKILL.md"),
            md("solo/SKILL.md"),
        ]
    };
    let of = |skills: Value, files| {
        let found = claude(json!({ "name": "kit", "skills": skills }), files);
        names(&found)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(of(json!([]), files()), ["same"]);
    assert_eq!(of(json!("./extra/"), files()), ["same", "same-2"]);
    assert_eq!(
        of(json!(["./extra", "./solo", "skills"]), files()),
        ["same", "same-2", "same-3"]
    );
    // The one at the root counts only without `skills/`.
    assert_eq!(of(json!([]), vec![md("SKILL.md")]), ["same"]);
    let mut both = files();
    both.push(md("SKILL.md"));
    assert_eq!(of(json!([]), both), ["same"]);
}

#[test]
fn a_skill_gets_a_valid_name() {
    let named = |line: &str| {
        let found = skill(&format!(
            "---\n{line}description: It helps.\n---\n\nDo it.\n"
        ));
        let one = &found.skills[0];
        (one.name.clone(), one.title.clone())
    };
    assert_eq!(named(""), ("one".into(), "one".into()));
    assert_eq!(named("name: two\n"), ("two".into(), "two".into()));
    assert_eq!(
        named("name: Mi Revisión\n"),
        ("mi-revision".into(), "Mi Revisión".into())
    );
}

#[test]
fn a_skill_says_when_to_use_it_or_the_user_does() {
    let of = |front: &str| {
        let found = skill(&format!("---\nname: one\n{front}---\n\nDo it.\n"));
        (found.skills[0].description.clone(), found.undescribed)
    };
    assert_eq!(
        of("description: It helps.\nwhen_to_use: On Mondays.\n"),
        ("It helps. On Mondays.".into(), vec![])
    );
    assert_eq!(
        of("when_to_use: On Mondays.\n"),
        ("On Mondays.".into(), vec![])
    );
    assert_eq!(of("model: opus\n"), (String::new(), vec!["one".into()]));
    // Without a front matter at all.
    let found = skill("Do it.\n");
    assert_eq!(
        (names(&found), &found.undescribed),
        (vec!["one"], &vec!["one".to_owned()])
    );
}

#[test]
fn the_other_keys_of_a_skill_stay_and_do_nothing() {
    let found = skill(
        "---\nname: one\ndescription: It helps.\ndisable-model-invocation: true\n\
         allowed-tools: Bash\n---\n\nDo it.\n",
    );
    assert!(found.skills[0].manual);
    let text = found
        .files
        .iter()
        .find(|file| file.path == "skills/one/SKILL.md");
    let text = text.and_then(|file| file.text.clone()).unwrap();
    assert!(text.contains("allowed-tools: Bash"));
}

#[test]
fn the_files_out_of_place_are_left_out() {
    let found = review(vec![
        file("skills/one/SKILL.md", skill_md("one")),
        file("skills/one/references/a.md", b"a"),
        file("skills/one/forms.md", b"a"),
        file("skills/one/other/b.md", b"a"),
        file("skills/README.md", b"a"),
    ])
    .unwrap();
    let shown: Vec<&str> = found.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        shown,
        [
            "plugin.json",
            "skills/one/SKILL.md",
            "skills/one/references/a.md"
        ]
    );
    let paths = vec!["forms.md".to_owned(), "other/b.md".to_owned()];
    assert_eq!(
        found.left_out,
        [LeftOut::Files {
            skill: "one".into(),
            paths
        }]
    );
}

#[test]
fn a_skill_that_needs_more_has_a_notice() {
    for text in [
        "${CLAUDE_PLUGIN_ROOT}/x",
        "${CLAUDE_PLUGIN_DATA}",
        "${user_config.key}",
    ] {
        let found = review(vec![
            file("skills/one/SKILL.md", skill_md("one")),
            file("skills/one/references/a.md", text.as_bytes()),
        ])
        .unwrap();
        assert_eq!(
            found.notices,
            [Notice::SkillNeedsMore {
                skill: "one".into()
            }]
        );
    }
}

#[test]
fn a_skill_that_breaks_the_rules_leaves_the_rest() {
    let found = review(vec![
        file("skills/one/SKILL.md", skill_md("one")),
        file("skills/two/SKILL.md", skill_md("two")),
        file("skills/two/scripts/a.exe", b"x"),
    ])
    .unwrap();
    assert_eq!(names(&found), ["one"]);
    let path = "scripts/a.exe".to_owned();
    let error = SkillError::ExtensionNotAllowed { path };
    assert_eq!(
        found.left_out,
        [LeftOut::Skill {
            name: "two".into(),
            error
        }]
    );
}

#[test]
fn a_plugin_takes_as_many_skills_as_one_can_have() {
    let files = (0..=MAX_SKILLS)
        .map(|n| file(&format!("skills/s{n:02}/SKILL.md"), skill_md("same")))
        .collect();
    let found = review(files).unwrap();
    assert_eq!(found.skills.len(), MAX_SKILLS);
    let names = vec!["s20".to_owned()];
    assert_eq!(found.left_out, [LeftOut::TooManySkills { names }]);
}

// ---------------------------------------------------------- installing --

#[test]
fn a_review_waits_a_while_and_only_for_its_account() {
    let imports = Imports::default();
    let start = Instant::now();
    let (mine, other) = (Path::new("/a"), Path::new("/b"));
    let review = |after: u64| {
        let now = start + Duration::from_secs(after);
        let found = imports
            .review(imports.session(), mine, sample(), "", now)
            .unwrap();
        found.id.unwrap()
    };
    let take = |realm, id: &str, after| {
        let now = start + Duration::from_secs(after);
        let edit = imports.take(realm, id, "Mine", "", &Default::default(), now);
        edit.map(|edit| edit.manifest.name)
    };
    let first = review(0);
    assert_eq!(take(mine, &first, 1), Ok("Mine".into()));
    assert_eq!(take(other, &first, 1), Err(PluginError::NotFound));
    // Five at once: the oldest goes.
    let rest: Vec<String> = (1..=4).map(review).collect();
    assert_eq!(take(mine, &first, 5), Err(PluginError::NotFound));
    assert!(take(mine, &rest[0], 5).is_ok());
    assert_eq!(
        take(mine, &rest[0], 15 * 60 + 1),
        Err(PluginError::NotFound)
    );
    let again = review(5);
    imports.keep_only(Some(mine));
    assert!(take(mine, &again, 6).is_ok());
    imports.keep_only(Some(other));
    assert_eq!(take(mine, &again, 6), Err(PluginError::NotFound));
}

#[test]
fn signing_out_forgets_what_was_picked_and_what_is_being_picked() {
    let (imports, realm, now) = (Imports::default(), Path::new("/a"), Instant::now());
    let session = imports.session();
    let review = |session| imports.review(session, realm, sample(), "", now);
    let id = review(session).unwrap().id.unwrap();
    imports.clear();
    let taken = imports.take(realm, &id, "Mine", "", &Default::default(), now);
    assert_eq!(taken.map(|_| ()), Err(PluginError::NotFound));
    assert_eq!(review(session), Err(PluginError::NotFound));
    assert!(review(imports.session()).is_ok());
}

#[test]
fn a_change_of_account_forgets_the_imports() {
    let source = include_str!("../../device_flow.rs").replace("\r\n", "\n");
    let start = source.find("fn stop_realm_tasks(").unwrap();
    let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
    assert!(body.contains("plugins.forget_imports();"));
}

fn request(found: &Preview, project: Option<&str>) -> Import {
    Import {
        id: found.id.clone().unwrap_or_default(),
        name: "My kit".into(),
        description: "Mine.".into(),
        when: found
            .undescribed
            .iter()
            .map(|name| (name.clone(), " On  Mondays. ".to_owned()))
            .collect(),
        project: project.map(str::to_owned),
    }
}

async fn picked(app: &App, files: &[BundleFile]) -> Preview {
    let dir = on_disk(files);
    let realm = app.h.manager.realm().await.unwrap();
    let kit = dir.path().join("kit");
    let session = app.plugins.imports.session();
    let found = app.editor().review_import(session, realm, kit, true);
    found.await.unwrap()
}

#[test]
fn the_plugin_that_was_reviewed_is_installed() {
    let app = App::new();
    let hidden = "aValueOfSomebodyElse";
    let servers = json!({ "it": {
        "url": "https://a.invalid/mcp",
        "headers": { "Authorization": format!("Bearer {hidden}") },
    } });
    run(async {
        let found = picked(
            &app,
            &[
                json(".mcp.json", &servers),
                file("skills/one/SKILL.md", b"Do it.\n"),
            ],
        )
        .await;
        let without = Import {
            when: Default::default(),
            ..request(&found, None)
        };
        let error = SkillError::DescriptionEmpty;
        let expected = PluginError::Skill {
            name: "one".into(),
            error,
        };
        assert_eq!(app.editor().import(without).await.unwrap_err(), expected);
        let made: View = app.editor().import(request(&found, None)).await.unwrap();
        assert_eq!(
            (made.name.as_str(), made.description.as_deref()),
            ("My kit", Some("Mine."))
        );
        assert_eq!((made.connectors.len(), made.skills.len()), (1, 1));
        // It is installed once.
        let again = app.editor().import(request(&found, None)).await;
        assert_eq!(again.unwrap_err(), PluginError::NotFound);
        let dir = app.folder().join(made.folder.unwrap());
        let text = std::fs::read_to_string(dir.join("skills/one/SKILL.md")).unwrap();
        assert!(text.contains("description: \"On Mondays.\""), "{text}");
    });
    let all = crate::plugins::folder::read_files(&app.folder()).unwrap();
    assert!(!all.is_empty());
    for one in all {
        assert!(
            !String::from_utf8_lossy(&one.bytes).contains(hidden),
            "{}",
            one.path
        );
    }
}

#[test]
fn a_plugin_picked_for_another_account_is_not_reviewed() {
    let app = App::new();
    let dir = on_disk(&[file("skills/one/SKILL.md", skill_md("one"))]);
    run(async {
        let realm = app.h.manager.realm().await.unwrap();
        app.h.use_realm_b();
        app.h.manager.sync().await;
        let kit = dir.path().join("kit");
        let session = app.plugins.imports.session();
        let found = app.editor().review_import(session, realm, kit, true);
        assert_eq!(found.await.unwrap_err(), PluginError::NotFound);
    });
}

#[test]
fn a_plugin_with_a_credential_in_an_address_is_refused() {
    let mut files = sample();
    let url = "https://a.example/mcp?api_key=0123456789abcdef0123";
    let mut manifest = crate::plugins::manifest::Manifest::new("Kit", None);
    manifest.add_connector(connector("A", url));
    files.retain(|file| file.path != "plugin.json");
    files.push(file("plugin.json", manifest.to_bytes().unwrap()));
    assert!(matches!(
        review(files),
        Err(PluginError::SecretDetected { .. })
    ));
}
