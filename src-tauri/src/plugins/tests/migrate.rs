use std::collections::BTreeMap;
use std::path::Path;

use super::fault::{self, Fault};
use super::skill_md;
use crate::connectors::model::{AuthKind, ConnectorDef, ConnectorPrefs, ConnectorsFile};
use crate::connectors::store as connector_store;
use crate::plugins::manifest::MAX_PLUGIN_NAME_CHARS;
use crate::plugins::migrate::{self, Failed, Piece};
use crate::plugins::store::{self, Plugin};
use crate::plugins::{MAX_PLUGIN_BYTES, PluginError};
use crate::skills::layout::MAX_TEXT_BYTES;
use crate::skills::store as skill_store;
use crate::skills::{MAX_DESCRIPTION_CHARS, Skill};

const NOW: i64 = 50;

/// The id that ends in `n`.
fn id(n: u8) -> String {
    format!("{n:032x}")
}

pub fn connector(n: u8, name: &str, url: &str) -> ConnectorDef {
    ConnectorDef {
        id: id(n),
        name: name.to_owned(),
        url: url.to_owned(),
        origin: Default::default(),
        auth: AuthKind::Automatic,
        header_names: Vec::new(),
        oauth: Default::default(),
    }
}

pub fn save(realm: &Path, connectors: &[(ConnectorDef, ConnectorPrefs)]) {
    let mut file = ConnectorsFile::default();
    for (def, prefs) in connectors {
        file.connectors.push(def.clone());
        file.prefs.insert(def.id.clone(), prefs.clone());
    }
    connector_store::save(realm, &file).unwrap();
}

pub fn on() -> ConnectorPrefs {
    ConnectorPrefs {
        enabled: true,
        ..ConnectorPrefs::default()
    }
}

/// A skill of the app, as its store keeps it.
pub fn skill(realm: &Path, n: u8, name: &str, connected: bool) {
    let dir = realm.join("skills");
    std::fs::create_dir_all(dir.join(name).join("references")).unwrap();
    std::fs::create_dir_all(dir.join(".nan")).unwrap();
    std::fs::write(dir.join(name).join("SKILL.md"), skill_md(name)).unwrap();
    std::fs::write(dir.join(name).join("references/a.md"), "# A\n").unwrap();
    let sidecar = serde_json::json!({
        "id": id(n), "dir": name, "connected": connected, "created_at": 3, "updated_at": 4
    });
    let file = dir.join(".nan").join(format!("{}.json", id(n)));
    std::fs::write(file, sidecar.to_string()).unwrap();
}

/// Two connectors, one of them with the name of a skill, and two skills.
fn account(realm: &Path) {
    let blocked = ConnectorPrefs {
        auth_blocked: true,
        disabled_tools: ["search".to_owned()].into(),
        ..ConnectorPrefs::default()
    };
    let mut docs = connector(2, "Docs", "https://docs.example/mcp");
    docs.oauth.client_id = Some("client".to_owned());
    docs.oauth.has_secret = true;
    let triage = connector(1, "Triage", "https://triage.example/mcp");
    save(realm, &[(triage, on()), (docs, blocked)]);
    skill(realm, 3, "triage", true);
    skill(realm, 4, "review", false);
}

fn run(realm: &Path) -> Vec<Failed> {
    let file = connector_store::load(realm);
    migrate::run(realm, &file, &BTreeMap::new(), NOW).failed
}

fn plugin(realm: &Path, n: u8) -> Plugin {
    store::get(&store::dir_in(realm), &id(n), NOW).unwrap()
}

/// Every file under `root` with its bytes, by its path with `/`.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                let name = name.replace(std::path::MAIN_SEPARATOR, "/");
                files.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// The files of the account that are not its plugins.
fn originals(realm: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = tree(realm);
    files.retain(|path, _| !path.starts_with("plugins/"));
    files
}

#[test]
fn every_piece_gives_a_plugin_that_keeps_what_it_had() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let before = originals(tmp.path());
    assert_eq!(run(tmp.path()), []);
    assert_eq!(originals(tmp.path()), before);

    let Plugin { sidecar, contents } = plugin(tmp.path(), 3);
    assert_eq!(
        (sidecar.dir.as_str(), sidecar.state.enabled),
        ("triage", true)
    );
    assert_eq!((sidecar.state.created_at, sidecar.state.updated_at), (3, 4));
    let state = &sidecar.state.skills["triage"];
    assert_eq!(
        (&state.id, state.created_at, state.updated_at),
        (&id(3), 3, 4)
    );
    assert_eq!(contents.manifest.name, "triage");
    assert_eq!(
        contents.manifest.description.as_deref(),
        Some("Use it for triage")
    );
    assert_eq!(contents.skill_files("triage").len(), 2);
    assert!(!plugin(tmp.path(), 4).sidecar.state.enabled);

    let Plugin { sidecar, contents } = plugin(tmp.path(), 1);
    assert_eq!(
        (sidecar.dir.as_str(), sidecar.state.enabled),
        ("triage-2", true)
    );
    assert_eq!(contents.manifest.name, "Triage");
    assert_eq!(contents.manifest.description, None);

    let Plugin { sidecar, .. } = plugin(tmp.path(), 2);
    assert!(!sidecar.state.enabled);
    let state = &sidecar.state.connectors["docs"];
    let file = connector_store::load(tmp.path());
    assert_eq!(
        state.spec.to_def(&state.id, state.prefs.has_secret),
        file.connectors[1]
    );
    assert!(state.prefs.auth_blocked && !state.prefs.pending_setup);
    assert!(state.prefs.disabled_tools.contains("search"));
}

#[test]
fn a_run_that_stops_at_any_step_is_finished_by_the_next() {
    let clean = tempfile::tempdir().unwrap();
    account(clean.path());
    let (failed, steps) = fault::with(Fault::Fails(usize::MAX, usize::MAX), || run(clean.path()));
    assert_eq!(failed.unwrap(), []);
    let expected = tree(clean.path());
    assert!(steps > 12);
    for step in 0..steps {
        let tmp = tempfile::tempdir().unwrap();
        account(tmp.path());
        let (finished, _) = fault::with(Fault::Dies(step), || run(tmp.path()));
        assert!(finished.is_none());
        assert_eq!(run(tmp.path()), [], "step {step}");
        assert_eq!(tree(tmp.path()), expected, "step {step}");
        run(tmp.path());
        assert_eq!(tree(tmp.path()), expected, "step {step}");
    }
}

#[test]
fn a_piece_that_fails_does_not_stop_the_rest_and_is_tried_again() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let file = tmp.path().join("skills/triage/SKILL.md");
    std::fs::write(&file, "no front matter").unwrap();
    let failed = run(tmp.path());
    assert_eq!(failed.len(), 1);
    assert_eq!((failed[0].piece, &failed[0].id), (Piece::Skill, &id(3)));
    assert_eq!(failed[0].name.as_deref(), Some("triage"));
    assert!(matches!(failed[0].reason, PluginError::Skill { .. }));
    // The connector leaves the skill its name.
    assert_eq!(plugin(tmp.path(), 1).sidecar.dir, "triage-2");
    plugin(tmp.path(), 4);

    std::fs::write(&file, skill_md("triage")).unwrap();
    assert_eq!(run(tmp.path()), []);
    assert_eq!(plugin(tmp.path(), 3).sidecar.dir, "triage");
}

#[test]
fn a_skill_keeps_its_folder_name_whatever_a_connector_is_called() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    skill(tmp.path(), 6, "triage-2", true);
    skill(tmp.path(), 7, "two--hyphens", true);
    let file = tmp.path().join("skills/triage-2/SKILL.md");
    std::fs::write(&file, "no front matter").unwrap();
    assert_eq!(run(tmp.path()).len(), 1);
    assert_eq!(plugin(tmp.path(), 1).sidecar.dir, "triage-3");
    assert_eq!(plugin(tmp.path(), 7).sidecar.dir, "two--hyphens");

    std::fs::write(&file, skill_md("triage-2")).unwrap();
    assert_eq!(run(tmp.path()), []);
    assert_eq!(plugin(tmp.path(), 6).sidecar.dir, "triage-2");
}

#[test]
fn a_damaged_sidecar_does_not_cost_the_skill_its_folder_name() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let sidecar = tmp.path().join(format!("skills/.nan/{}.json", id(3)));
    let good = std::fs::read(&sidecar).unwrap();
    std::fs::write(&sidecar, "{").unwrap();
    assert_eq!(run(tmp.path()).len(), 1);
    assert_eq!(plugin(tmp.path(), 1).sidecar.dir, "triage-2");

    std::fs::write(&sidecar, good).unwrap();
    assert_eq!(run(tmp.path()), []);
    assert_eq!(plugin(tmp.path(), 3).sidecar.dir, "triage");
}

#[test]
fn an_original_that_cannot_be_read_is_not_taken_as_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let (path, aside) = (tmp.path().join("connectors.json"), tmp.path().join("aside"));
    std::fs::rename(&path, &aside).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert_eq!(
        migrate::delete_original(tmp.path(), &id(1)),
        Err(PluginError::Io)
    );
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    migrate::delete_original(tmp.path(), &id(1)).unwrap();
    assert_eq!(connector_store::load(tmp.path()).connectors.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_skill_whose_folder_cannot_be_looked_at_is_not_taken_as_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let (path, aside) = (tmp.path().join("skills/.nan"), tmp.path().join("aside"));
    std::fs::rename(&path, &aside).unwrap();
    std::fs::write(&path, "").unwrap();
    let refused = migrate::delete_original(tmp.path(), &id(3));
    assert_eq!(refused, Err(PluginError::Io));
    std::fs::remove_file(&path).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    migrate::delete_original(tmp.path(), &id(3)).unwrap();
    assert!(!tmp.path().join("skills/triage").exists());
    assert!(!path.join(format!("{}.json", id(3))).exists());
}

#[test]
fn a_damaged_sidecar_or_connectors_file_does_not_stop_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    std::fs::write(tmp.path().join("connectors.json"), "{").unwrap();
    let sidecar = format!("skills/.nan/{}.json", id(3));
    std::fs::write(tmp.path().join(sidecar), "{").unwrap();
    let failed = run(tmp.path());
    assert_eq!(failed.len(), 1);
    // The folder says which one it is. Its name is not an id: ids are logged.
    let name = Some("triage".to_owned());
    assert_eq!((failed[0].id.as_str(), &failed[0].name), ("", &name));
    assert!(tmp.path().join("connectors.corrupt.json").exists());
    plugin(tmp.path(), 4);
}

#[test]
fn a_deleted_plugin_takes_its_original_and_does_not_come_back() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    run(tmp.path());
    let plugins = store::dir_in(tmp.path());
    for n in [1, 3] {
        migrate::delete_original(tmp.path(), &id(n)).unwrap();
        store::delete(&plugins, &id(n)).unwrap();
    }
    let left = connector_store::load(tmp.path());
    assert_eq!(left.connectors.len(), 1);
    assert_eq!(left.prefs.keys().collect::<Vec<_>>(), [&id(2)]);
    assert!(!tmp.path().join("skills/triage").exists());
    assert!(tmp.path().join("skills/review").exists());
    migrate::delete_original(tmp.path(), &id(9)).unwrap();

    // Even if something puts an original back.
    skill(tmp.path(), 3, "triage", true);
    assert_eq!(run(tmp.path()), []);
    assert_eq!(store::list(&plugins, NOW).unwrap().0.len(), 2);
}

#[test]
fn a_connector_of_the_catalog_takes_its_description() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let file = connector_store::load(tmp.path());
    let url = "https://Docs.example/mcp/".to_owned();
    let descriptions = BTreeMap::from([(url, "Search the docs".to_owned())]);
    migrate::run(tmp.path(), &file, &descriptions, NOW);
    let manifest = plugin(tmp.path(), 2).contents.manifest;
    assert_eq!(manifest.description.as_deref(), Some("Search the docs"));
}

#[test]
fn a_skill_whose_texts_are_too_long_for_a_manifest_has_them_cut() {
    let tmp = tempfile::tempdir().unwrap();
    skill(tmp.path(), 3, "wordy", true);
    let (title, description) = ("t".repeat(500), "d".repeat(5000));
    let text = format!(
        "---\nname: wordy\ndescription: {description}\nmetadata:\n  title: {title}\n---\n\nDo it.\n"
    );
    std::fs::write(tmp.path().join("skills/wordy/SKILL.md"), text).unwrap();
    assert_eq!(run(tmp.path()), []);
    let contents = plugin(tmp.path(), 3).contents;
    assert_eq!(contents.manifest.name, title[..MAX_PLUGIN_NAME_CHARS]);
    assert_eq!(
        contents.manifest.description.as_deref(),
        Some(&description[..MAX_DESCRIPTION_CHARS])
    );
    assert_eq!(contents.skills[0].description, description);
}

#[test]
fn a_skill_whose_title_has_nothing_to_show_gives_its_name_to_the_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    skill(tmp.path(), 3, "notes", true);
    let text =
        "---\nname: notes\ndescription: Takes notes\nmetadata:\n  title: \u{1}\n---\n\nDo it.\n";
    std::fs::write(tmp.path().join("skills/notes/SKILL.md"), text).unwrap();
    assert_eq!(run(tmp.path()), []);
    let contents = plugin(tmp.path(), 3).contents;
    assert_eq!(contents.skills[0].title, "\u{1}");
    assert_eq!(contents.manifest.name, "notes");
}

#[test]
fn a_damaged_ledger_is_rebuilt_from_the_plugins_even_unreadable_ones() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    run(tmp.path());
    let plugins = store::dir_in(tmp.path());
    let ledger = plugins.join(".nan/migration.json");
    let good = std::fs::read(&ledger).unwrap();
    std::fs::write(&ledger, "{").unwrap();
    std::fs::write(plugins.join("review/plugin.json"), "{").unwrap();
    assert_eq!(run(tmp.path()), []);
    assert_eq!(std::fs::read(&ledger).unwrap(), good);
    let (readable, unreadable) = store::list(&plugins, NOW).unwrap();
    assert_eq!((readable.len(), unreadable.len()), (3, 1));
}

#[test]
fn a_ledger_that_cannot_be_written_hides_no_failure() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let file = tmp.path().join("skills/triage/SKILL.md");
    std::fs::write(&file, "no front matter").unwrap();
    let ledger = store::dir_in(tmp.path()).join(".nan/migration.json");
    std::fs::create_dir_all(ledger.join("in the way")).unwrap();
    let own = connector_store::load(tmp.path());
    let start = |own| migrate::run(tmp.path(), own, &BTreeMap::new(), NOW);
    let outcome = start(&own);
    assert!(outcome.saved.is_err());
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.failed[0].id, id(3));

    std::fs::write(&file, skill_md("triage")).unwrap();
    let again = start(&own);
    assert!(again.saved.is_err());
    assert_eq!(again.failed, []);
    std::fs::remove_dir_all(&ledger).unwrap();
    assert_eq!(start(&own).saved, Ok(()));
    let (readable, _) = store::list(&store::dir_in(tmp.path()), NOW).unwrap();
    assert_eq!(readable.len(), 4, "each piece once");
}

#[test]
fn a_plugins_folder_that_cannot_be_read_fails_every_piece() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let plugins = store::dir_in(tmp.path());
    std::fs::write(&plugins, "not a folder").unwrap();
    let mut failed: Vec<String> = run(tmp.path()).into_iter().map(|one| one.id).collect();
    failed.sort();
    assert_eq!(failed, [id(1), id(2), id(3), id(4)]);
    std::fs::remove_file(&plugins).unwrap();
    assert_eq!(run(tmp.path()), []);
}

#[test]
fn what_cannot_be_listed_is_told() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let aside = tmp.path().join("aside");
    let told = |path: &str, expected: &[(Piece, &str)]| {
        let path = tmp.path().join(path);
        std::fs::rename(&path, &aside).unwrap();
        // Where one is expected the other cannot be read.
        match path.extension() {
            Some(_) => std::fs::create_dir(&path).unwrap(),
            None => std::fs::write(&path, "").unwrap(),
        }
        let failed = run(tmp.path());
        let failed: Vec<_> = failed
            .iter()
            .map(|one| (one.piece, one.name.as_deref().unwrap_or_default()))
            .collect();
        assert_eq!(failed, expected);
        match path.is_dir() {
            true => std::fs::remove_dir(&path).unwrap(),
            false => std::fs::remove_file(&path).unwrap(),
        }
        std::fs::rename(&aside, &path).unwrap();
    };
    told(
        "skills/.nan",
        &["review", "triage"].map(|name| (Piece::Skill, name)),
    );
    std::fs::remove_dir_all(store::dir_in(tmp.path())).unwrap();
    told("skills", &[(Piece::Skill, "")]);
    std::fs::remove_dir_all(store::dir_in(tmp.path())).unwrap();
    told("connectors.json", &[(Piece::Connector, "")]);
    assert_eq!(run(tmp.path()), []);
    assert!(plugin(tmp.path(), 1).sidecar.state.enabled);
}

#[test]
fn a_damaged_skill_is_told_when_the_plugins_cannot_be_listed_either() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let record = tmp.path().join(format!("skills/.nan/{}.json", id(3)));
    let good = std::fs::read(&record).unwrap();
    std::fs::write(&record, "{").unwrap();
    let plugins = store::dir_in(tmp.path());
    std::fs::write(&plugins, "").unwrap();
    let failed = run(tmp.path());
    let ids: Vec<&str> = failed.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, [&id(1), &id(2), &id(4), ""]);
    assert_eq!(failed[3].name.as_deref(), Some("triage"));

    std::fs::remove_file(&plugins).unwrap();
    std::fs::write(&record, good).unwrap();
    assert_eq!(run(tmp.path()), []);
    plugin(tmp.path(), 3);
}

#[cfg(unix)]
#[test]
fn a_skill_folder_that_cannot_be_looked_into_is_told() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let folder = tmp.path().join("skills/closed");
    std::fs::create_dir(&folder).unwrap();
    let mode = |mode| std::fs::set_permissions(&folder, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o000);
    let failed = run(tmp.path());
    mode(0o700);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].name.as_deref(), Some("closed"));
    // It has nothing of a skill.
    assert_eq!(run(tmp.path()), []);
}

#[test]
fn an_unfinished_addition_waits_until_it_is_settled() {
    let tmp = tempfile::tempdir().unwrap();
    let mut prefs = on();
    prefs.pending_setup = true;
    let def = connector(1, "Docs", "https://docs.example/mcp");
    save(tmp.path(), &[(def.clone(), prefs)]);
    assert_eq!(run(tmp.path()), []);
    let plugins = store::dir_in(tmp.path());
    assert!(store::list(&plugins, NOW).unwrap().0.is_empty());

    save(tmp.path(), &[(def, on())]);
    run(tmp.path());
    assert_eq!(plugin(tmp.path(), 1).sidecar.dir, "docs");
}

#[test]
fn a_file_that_no_plugin_can_hold_is_left_behind() {
    let tmp = tempfile::tempdir().unwrap();
    skill(tmp.path(), 3, "large", true);
    skill(tmp.path(), 4, "extra", true);
    let root = tmp.path().join("skills");
    let large = std::fs::File::create(root.join("large/video.mov")).unwrap();
    large.set_len(MAX_PLUGIN_BYTES as u64 + 1).unwrap();
    // The app keeps these two: it never loads the first one, and it refuses
    // the second one when the model asks for it.
    let long = "a".repeat(MAX_TEXT_BYTES + 1);
    std::fs::write(root.join("large/references/long.md"), long).unwrap();
    std::fs::write(root.join("large/references/mark.md"), "\u{feff}# B\n").unwrap();
    std::fs::write(root.join("extra/LICENSE"), "MIT").unwrap();
    assert_eq!(run(tmp.path()), []);
    let paths = |n: u8| -> Vec<String> {
        let contents = plugin(tmp.path(), n).contents;
        contents
            .files()
            .iter()
            .map(|file| file.path.clone())
            .collect()
    };
    assert_eq!(
        paths(3),
        [
            "plugin.json",
            "skills/large/SKILL.md",
            "skills/large/references/a.md",
            "skills/large/references/mark.md"
        ]
    );
    assert!(paths(4).contains(&"skills/extra/LICENSE".to_owned()));
}

#[cfg(target_os = "macos")]
#[test]
fn a_downloaded_file_keeps_its_mark() {
    use crate::skills::store::is_quarantined;
    let tmp = tempfile::tempdir().unwrap();
    skill(tmp.path(), 3, "triage", true);
    let original = tmp.path().join("skills/triage/references/a.md");
    xattr::set(original, "com.apple.quarantine", b"0081;0;NaN;").unwrap();
    run(tmp.path());
    let root = store::dir_in(tmp.path()).join("triage/skills/triage");
    assert!(is_quarantined(&root.join("references/a.md")));
    assert!(!is_quarantined(&root.join("SKILL.md")));
}

#[test]
fn a_connector_the_app_would_not_accept_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    account(tmp.path());
    let bad = connector(5, "Bad", "ftp://bad.example");
    save(tmp.path(), &[(bad, on())]);
    let failed = run(tmp.path());
    assert_eq!(failed.len(), 1);
    assert_eq!((failed[0].piece, &failed[0].id), (Piece::Connector, &id(5)));
    assert_ne!(failed[0].reason, PluginError::Io);
    plugin(tmp.path(), 3);
}

#[test]
fn a_single_file_record_becomes_a_plugin_and_stays_in_the_skills_store() {
    let tmp = tempfile::tempdir().unwrap();
    let record = Skill {
        id: id(8),
        name: "notes".to_owned(),
        title: "Notes".to_owned(),
        description: "Take notes.".to_owned(),
        instructions: "Write short notes.".to_owned(),
        references: Vec::new(),
        created_at: 3,
        updated_at: 4,
    };
    let dir = tmp.path().join("skills");
    std::fs::create_dir_all(&dir).unwrap();
    let raw = serde_json::to_vec(&record).unwrap();
    std::fs::write(dir.join(format!("{}.json", id(8))), raw).unwrap();
    assert_eq!(run(tmp.path()), []);
    let plugin = plugin(tmp.path(), 8);
    assert_eq!(plugin.sidecar.dir, "notes");
    assert_eq!(plugin.contents.manifest.name, "Notes");
    assert_eq!(plugin.contents.skills[0].instructions, record.instructions);
    assert_eq!(skill_store::get_local(&dir, &id(8)).unwrap().skill, record);
}
