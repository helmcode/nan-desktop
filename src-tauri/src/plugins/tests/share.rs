use std::path::Path;

use super::{connector, file, skill_md};
use crate::plugins::folder::Edit;
use crate::plugins::manifest::Manifest;
use crate::plugins::store::{self, State};
use crate::plugins::{PluginError, share};
use crate::skills::store::Quarantine;
use crate::skills::{BundleFile, SkillError};

/// A plugin with only the skill `triage`, which also has `extra`.
fn alone(extra: BundleFile) -> Edit {
    let mut edit = Edit::new(Manifest::new("Triage", None));
    edit.set_skill("triage", vec![file("SKILL.md", skill_md("triage")), extra]);
    edit
}

fn labels() -> BundleFile {
    file("references/labels.md", "# Labels\n")
}

/// Install `edit` and return the plugin's id and version.
fn install(plugins: &Path, edit: Edit) -> (String, String) {
    let id = store::new_id();
    let none = Quarantine::Paths(&[]);
    let made = store::create(plugins, &id, "triage", &[], edit, State::new(1), none).unwrap();
    (id, made.contents.hash)
}

fn code(error: PluginError) -> SkillError {
    match error {
        PluginError::Skill { error, .. } => error,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_skill_of_a_plugin_is_shared_with_its_references() {
    let tmp = tempfile::tempdir().unwrap();
    let (id, base) = install(tmp.path(), alone(labels()));
    let bundle = share::bundle(tmp.path(), &id, &base, Some("first-name"), 9).unwrap();
    let paths: Vec<&str> = bundle.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["SKILL.md", "references/labels.md"]);
    assert!(bundle.files[0].content.contains("name: first-name"));
    assert!(bundle.files[0].content.contains("Do triage."));

    let own = share::bundle(tmp.path(), &id, &base, None, 9).unwrap();
    assert!(own.files[0].content.contains("name: triage"));
}

#[test]
fn a_plugin_with_more_than_the_library_carries_is_not_shareable() {
    let mut connected = Edit::new({
        let mut manifest = Manifest::new("Triage", None);
        manifest.add_connector(connector("Linear", "https://mcp.linear.app/mcp"));
        manifest
    });
    connected.set_skill("triage", vec![file("SKILL.md", skill_md("triage"))]);
    let mut two = alone(labels());
    two.set_skill("notes", vec![file("SKILL.md", skill_md("notes"))]);
    let edits = [
        connected,
        two,
        alone(file("scripts/run.py", "x = 1\n")),
        alone(file("references/deep/labels.md", "# Labels\n")),
        alone(file("references/labels.csv", "name,color\n")),
        alone(file("references/labels.md", [0xff, 0xfe])),
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let (id, base) = install(tmp.path(), edit);
        let refused = share::bundle(tmp.path(), &id, &base, None, 9).unwrap_err();
        assert_eq!(code(refused), SkillError::NotShareable, "{n}");
    }
}

#[test]
fn files_that_are_not_those_on_screen_are_not_shared() {
    let tmp = tempfile::tempdir().unwrap();
    let (id, base) = install(tmp.path(), alone(labels()));
    let folder = store::folder_of(tmp.path(), &id).unwrap();
    let reference = folder.join("skills/triage/references/labels.md");
    std::fs::write(&reference, "# Other\n").unwrap();
    let changed = share::bundle(tmp.path(), &id, &base, None, 9);
    assert_eq!(changed, Err(PluginError::Stale));
}

#[test]
fn a_plugin_that_cannot_be_read_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let (id, base) = install(tmp.path(), alone(labels()));
    let folder = store::folder_of(tmp.path(), &id).unwrap();
    std::fs::remove_file(folder.join("plugin.json")).unwrap();
    let unreadable = share::bundle(tmp.path(), &id, &base, None, 9).unwrap_err();
    let PluginError::Unreadable { reason } = unreadable else {
        panic!("{unreadable:?}");
    };
    let PluginError::Invalid { field, .. } = *reason else {
        panic!("{reason:?}");
    };
    assert_eq!(field, "plugin.json");
}
