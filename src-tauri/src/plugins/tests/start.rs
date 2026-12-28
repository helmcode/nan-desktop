use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use super::migrate::{connector, on, save, skill};
use crate::connectors::store as connector_store;
use crate::plugins::PluginError;
use crate::plugins::start::Start;
use crate::plugins::store;
use crate::skills::defaults::DEFAULTS;

const URL: &str = "https://docs.example/mcp";

fn texts() -> BTreeMap<String, String> {
    [(URL.to_owned(), "Busca en los documentos".to_owned())].into()
}

#[test]
fn the_texts_are_waited_for_but_not_for_ever() {
    let start = Arc::new(Start::default());
    assert!(start.descriptions(Duration::from_millis(5)).is_empty());
    let window = Arc::clone(&start);
    let sent = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        window.describe(texts());
    });
    assert_eq!(start.descriptions(Duration::from_secs(5)), texts());
    sent.join().unwrap();
}

#[test]
fn an_account_gets_its_plugins_once_with_the_text_of_the_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let realm = tmp.path();
    save(realm, &[(connector(1, "Docs", URL), on())]);
    skill(realm, 2, "triage", true);
    let own = connector_store::load(realm);
    let start = Start::default();
    start.describe(texts());
    for _ in 0..2 {
        start.run(realm, &own);
        let (plugins, unreadable) = store::list(&store::dir_in(realm), 9).unwrap();
        assert_eq!(plugins.len(), 2 + DEFAULTS.len());
        assert!(unreadable.is_empty() && start.failed(realm).is_empty());
        let docs = plugins.iter().find(|p| p.contents.manifest.name == "Docs");
        let about = docs.unwrap().contents.manifest.description.as_deref();
        assert_eq!(about, Some("Busca en los documentos"));
    }
}

#[test]
fn what_could_not_be_moved_is_told_and_tried_again() {
    let tmp = tempfile::tempdir().unwrap();
    let realm = tmp.path();
    skill(realm, 1, "triage", true);
    let text = realm.join("skills/triage/SKILL.md");
    let good = std::fs::read(&text).unwrap();
    std::fs::write(&text, "no front matter").unwrap();
    let start = Start::default();
    let own = connector_store::load(realm);
    start.run(realm, &own);
    let failed = start.failed(realm);
    assert_eq!(failed.len(), 1);
    assert!(!matches!(failed[0].reason, PluginError::Io));
    let (plugins, _) = store::list(&store::dir_in(realm), 9).unwrap();
    assert_eq!(plugins.len(), DEFAULTS.len());

    std::fs::write(&text, good).unwrap();
    start.run(realm, &own);
    assert!(start.failed(realm).is_empty());
}
