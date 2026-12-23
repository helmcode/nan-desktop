use std::path::Path;

use super::file;
use crate::plugins::defaults::{seed, seed_with};
use crate::plugins::folder::Edit;
use crate::plugins::store::{self, Plugin};
use crate::skills::defaults::{self, DEFAULTS, DefaultSkill, SKILL_CREATOR};
use crate::skills::store as skill_store;

const OLD: DefaultSkill = DefaultSkill {
    name: "skill-creator",
    version: 1,
    previous: &[],
    files: &[
        (
            "SKILL.md",
            b"---\nname: skill-creator\ndescription: Old.\n---\n\nOld.\n",
        ),
        ("references/old.md", b"old reference"),
    ],
};

/// The current release, which knows [`OLD`].
const NEW: DefaultSkill = DefaultSkill {
    previous: &["efd84b8c4330b93eb37956af213d54945c91a3e8d766d55a87ff54521b9e13d2"],
    ..SKILL_CREATOR
};

fn installed(realm: &Path) -> Vec<Plugin> {
    store::list(&store::dir_in(realm), 9).unwrap().0
}

fn delete(realm: &Path) {
    let plugin = installed(realm).remove(0);
    store::delete(&store::dir_in(realm), &plugin.sidecar.id).unwrap();
}

fn has(plugin: &Plugin, path: &str) -> bool {
    let files = plugin.contents.skill_files("skill-creator");
    files.iter().any(|file| file.path == path)
}

#[test]
fn a_new_account_gets_the_defaults_and_a_deleted_one_does_not_come_back() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path(), 1).unwrap();
    let plugins = installed(tmp.path());
    assert_eq!(plugins.len(), DEFAULTS.len());
    assert_eq!(plugins[0].sidecar.dir, "skill-creator");
    assert!(plugins[0].sidecar.state.enabled);
    assert!(plugins[0].contents.manifest.description.is_some());

    delete(tmp.path());
    seed(tmp.path(), 2).unwrap();
    assert!(installed(tmp.path()).is_empty());
}

#[test]
fn a_default_deleted_when_it_was_a_skill_does_not_come_back() {
    let tmp = tempfile::tempdir().unwrap();
    let skills = tmp.path().join("skills");
    defaults::list(&skills, 1).unwrap();
    let id = skill_store::list_local(&skills).unwrap().remove(0).skill.id;
    skill_store::delete(&skills, &id).unwrap();
    seed(tmp.path(), 2).unwrap();
    assert!(installed(tmp.path()).is_empty());
}

#[test]
fn only_a_release_nobody_changed_is_updated() {
    let tmp = tempfile::tempdir().unwrap();
    seed_with(tmp.path(), &[OLD], 1).unwrap();
    let before = installed(tmp.path()).remove(0);
    seed_with(tmp.path(), &[NEW], 2).unwrap();
    let after = installed(tmp.path()).remove(0);
    assert_eq!(after.sidecar.id, before.sidecar.id);
    assert!(!has(&after, "references/old.md"));
    assert!(has(&after, "assets/eval_review.html"));

    let tmp = tempfile::tempdir().unwrap();
    seed_with(tmp.path(), &[OLD], 1).unwrap();
    let mine = installed(tmp.path()).remove(0);
    let change = |edit: &mut Edit, _: &mut store::State| {
        let mut files = mine.contents.skill_files("skill-creator");
        files.push(file("references/mine.md", "personal"));
        edit.set_skill("skill-creator", files);
        Ok(())
    };
    let (id, base) = (&mine.sidecar.id, &mine.contents.hash);
    let plugins = store::dir_in(tmp.path());
    store::update(&plugins, id, base, 2, change, |_, _| Ok(())).unwrap();
    for now in [3, 4] {
        seed_with(tmp.path(), &[NEW], now).unwrap();
        let kept = installed(tmp.path()).remove(0);
        assert!(has(&kept, "references/mine.md") && has(&kept, "references/old.md"));
    }
}

#[test]
fn a_plugin_of_the_user_with_that_folder_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = store::dir_in(tmp.path()).join("skill-creator");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.json"), "broken").unwrap();
    seed(tmp.path(), 1).unwrap();
    assert!(installed(tmp.path()).is_empty());
    assert_eq!(std::fs::read(dir.join("plugin.json")).unwrap(), b"broken");
}
