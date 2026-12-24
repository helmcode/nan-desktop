use std::path::Path;

use super::{file, install_skill};
use crate::plugins::defaults::{seed, seed_with};
use crate::plugins::folder::Edit;
use crate::plugins::store::{self, Plugin};
use crate::skills::defaults::{self, DEFAULTS, DefaultSkill, SKILL_CREATOR};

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
    let mut received = defaults::Received::default();
    received.names.push("skill-creator".to_owned());
    defaults::write_received(&tmp.path().join("skills"), &received).unwrap();
    seed(tmp.path(), 2).unwrap();
    assert!(installed(tmp.path()).is_empty());
}

#[test]
fn only_a_release_nobody_changed_is_updated() {
    let tmp = tempfile::tempdir().unwrap();
    seed_with(tmp.path(), &[OLD], 1).unwrap();
    let before = installed(tmp.path()).remove(0);
    let plugins = store::dir_in(tmp.path());
    store::update_state(&plugins, &before.sidecar.id, |state| state.enabled = false).unwrap();
    seed_with(tmp.path(), &[NEW], 2).unwrap();
    let after = installed(tmp.path()).remove(0);
    assert_eq!(after.sidecar.id, before.sidecar.id);
    assert!(!after.sidecar.state.enabled);
    let skill = |plugin: &Plugin| plugin.sidecar.state.skills["skill-creator"].clone();
    let (old, new) = (skill(&before), skill(&after));
    assert_eq!((new.id, new.created_at), (old.id, old.created_at));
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
fn a_release_without_its_receipt_is_not_updated() {
    let tmp = tempfile::tempdir().unwrap();
    seed_with(tmp.path(), &[OLD], 1).unwrap();
    let before = installed(tmp.path());
    std::fs::remove_file(defaults::received_path(&store::dir_in(tmp.path()))).unwrap();
    for now in [2, 3] {
        seed_with(tmp.path(), &[NEW], now).unwrap();
        assert_eq!(installed(tmp.path()), before);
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

#[test]
fn a_default_that_fails_is_tried_again_and_does_not_stop_the_others() {
    const BROKEN: DefaultSkill = DefaultSkill {
        name: "broken",
        version: 1,
        previous: &[],
        files: &[("SKILL.md", b"no front matter")],
    };
    let tmp = tempfile::tempdir().unwrap();
    for now in [1, 2] {
        assert!(seed_with(tmp.path(), &[BROKEN, OLD], now).is_err());
        let plugins = installed(tmp.path());
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].sidecar.dir, "skill-creator");
    }
    let received = defaults::read_received(&store::dir_in(tmp.path())).unwrap();
    assert_eq!(received.names, ["skill-creator"]);
}

#[test]
fn a_damaged_receipt_never_brings_back_a_deleted_default() {
    let tmp = tempfile::tempdir().unwrap();
    seed_with(tmp.path(), &[OLD], 1).unwrap();
    delete(tmp.path());
    let receipt = defaults::received_path(&store::dir_in(tmp.path()));
    std::fs::write(receipt, b"bad").unwrap();
    assert!(seed(tmp.path(), 2).is_err());
    assert!(installed(tmp.path()).is_empty());
}

#[test]
fn a_skill_of_the_user_with_that_name_is_kept_and_its_deletion_too() {
    let tmp = tempfile::tempdir().unwrap();
    let own = "---\nname: skill-creator\ndescription: Mine.\n---\n\nMine.\n";
    install_skill(tmp.path(), "skill-creator", &[("SKILL.md", own)]);
    seed(tmp.path(), 1).unwrap();
    let plugins = installed(tmp.path());
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].contents.skills[0].description, "Mine.");
    delete(tmp.path());
    seed(tmp.path(), 2).unwrap();
    assert!(installed(tmp.path()).is_empty());
}
