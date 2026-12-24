use std::path::Path;

use super::{file, sample, skill_md};
use crate::plugins::folder::{self, Audience, Contents, Edit, Leftover};
use crate::plugins::manifest::Manifest;
use crate::plugins::{MAX_PLUGIN_BYTES, PluginError};
use crate::skills::BundleFile;
use crate::skills::store::Quarantine;

const NONE: Quarantine<'static> = Quarantine::Paths(&[]);

fn ok() -> Result<(), PluginError> {
    Ok(())
}

fn placed(parent: &Path) -> Contents {
    let contents = sample().build(Audience::Own).unwrap();
    folder::place(parent, "p", &contents, NONE, ok).unwrap();
    contents
}

fn read(parent: &Path) -> Result<Contents, PluginError> {
    Contents::read(&parent.join("p"), Audience::Own)
}

/// The names in `parent`: one plugin and nothing else once a write ends.
fn names(parent: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(parent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn with(extra: Vec<BundleFile>) -> Vec<BundleFile> {
    let mut files = sample().build(Audience::Own).unwrap().files().to_vec();
    files.extend(extra);
    files
}

#[test]
fn reads_back_what_it_wrote() {
    let tmp = tempfile::tempdir().unwrap();
    let written = placed(tmp.path());
    let contents = read(tmp.path()).unwrap();
    assert_eq!(contents, written);
    assert_eq!(names(tmp.path()), ["p"]);
    let skill = &contents.skills[0];
    assert_eq!(
        (skill.name.as_str(), skill.instructions.trim()),
        ("triage", "Do triage.")
    );
    assert_eq!(skill.files[0].path, "references/labels.md");
    assert_eq!(contents.skill_files("triage").len(), 2);
}

#[test]
fn any_change_to_any_file_changes_the_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let base = placed(tmp.path()).hash;
    let root = tmp.path().join("p");
    std::fs::write(root.join(".DS_Store"), "x").unwrap();
    std::fs::write(root.join("skills/Thumbs.db"), "x").unwrap();
    assert_eq!(read(tmp.path()).unwrap().hash, base);
    std::fs::write(root.join("NOTES.txt"), "x").unwrap();
    let noted = read(tmp.path()).unwrap().hash;
    assert_ne!(noted, base);
    std::fs::rename(root.join("NOTES.txt"), root.join("NOTES2.txt")).unwrap();
    assert_ne!(read(tmp.path()).unwrap().hash, noted);
    std::fs::remove_file(root.join("NOTES2.txt")).unwrap();
    assert_eq!(read(tmp.path()).unwrap().hash, base);
}

#[test]
fn a_missing_folder_and_a_missing_manifest_are_told_apart() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(read(tmp.path()), Err(PluginError::MissingFolder));
    std::fs::create_dir(tmp.path().join("p")).unwrap();
    assert!(matches!(read(tmp.path()), Err(PluginError::Invalid { .. })));
}

#[cfg(unix)]
#[test]
fn symlinks_and_special_files_are_refused_and_not_followed() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    placed(tmp.path());
    let root = tmp.path().join("p");
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("SKILL.md"), skill_md("evil")).unwrap();
    let link = root.join("skills/evil");
    for target in [
        outside.clone(),
        outside.join("SKILL.md"),
        outside.join("gone"),
    ] {
        symlink(&target, &link).unwrap();
        assert!(matches!(
            read(tmp.path()),
            Err(PluginError::PathInvalid { .. })
        ));
        std::fs::remove_file(&link).unwrap();
    }
    let _socket = std::os::unix::net::UnixListener::bind(root.join("s")).unwrap();
    assert!(matches!(
        read(tmp.path()),
        Err(PluginError::PathInvalid { .. })
    ));
    symlink(&root, tmp.path().join("linked")).unwrap();
    assert!(matches!(
        Contents::read(&tmp.path().join("linked"), Audience::Own),
        Err(PluginError::PathInvalid { .. })
    ));
}

#[test]
fn escapes_and_case_duplicates_are_refused() {
    for path in [
        "../x",
        "/x",
        "a//b",
        "a/./b",
        "a\\b",
        "C:/x",
        "a/b:c",
        "a\nb",
        "PLUGIN.json",
        "Skills/x/a.md",
        "skills",
    ] {
        assert!(
            matches!(
                Contents::parse(with(vec![file(path, "x")]), Audience::Own),
                Err(PluginError::PathInvalid { .. })
            ),
            "{path}"
        );
    }
}

#[test]
fn size_and_count_limits() {
    let big = file("big.bin", vec![0; MAX_PLUGIN_BYTES]);
    assert!(matches!(
        Contents::parse(with(vec![big]), Audience::Own),
        Err(PluginError::TooLarge { .. })
    ));
    let mut edit = sample();
    for n in 0..20 {
        let name = format!("s{n}");
        edit.set_skill(&name, vec![file("SKILL.md", skill_md(&name))]);
    }
    assert!(matches!(
        edit.build(Audience::Own),
        Err(PluginError::Invalid {
            reason: "too_many",
            ..
        })
    ));
    let empty = Edit::new(Manifest::new("P", None)).build(Audience::Own);
    assert!(matches!(
        empty,
        Err(PluginError::Invalid {
            reason: "required",
            ..
        })
    ));
}

#[test]
fn what_is_accepted_can_be_read_back() {
    let deep = |folders: usize| file(&format!("{}x", "d/".repeat(folders)), "x");
    let many = |count: usize| {
        (0..count)
            .map(|n| file(&format!("notes/{n}"), ""))
            .collect()
    };
    // The sample has 3 files in 3 folders, and `notes` is one more.
    for (extra, fits) in [
        (vec![deep(11)], true),
        (vec![deep(12)], false),
        (many(3993), true),
        (many(3994), false),
    ] {
        let parsed = Contents::parse(with(extra), Audience::Own);
        if !fits {
            assert!(matches!(parsed, Err(PluginError::TooLarge { .. })));
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let contents = parsed.unwrap();
        // Written without `place`, which syncs every file to the disk.
        for file in contents.files() {
            let path = tmp.path().join("p").join(&file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &file.bytes).unwrap();
        }
        assert_eq!(read(tmp.path()).unwrap(), contents);
    }
}

#[test]
fn an_empty_folder_counts_as_a_case_duplicate() {
    let tmp = tempfile::tempdir().unwrap();
    placed(tmp.path());
    if std::fs::create_dir(tmp.path().join("p/Skills")).is_err() {
        return; // This disk does not tell the case apart.
    }
    assert!(matches!(
        read(tmp.path()),
        Err(PluginError::PathInvalid { .. })
    ));
}

#[test]
fn one_bad_skill_makes_the_whole_plugin_unreadable() {
    let bad = file("skills/bad/SKILL.md", "no front matter");
    assert!(matches!(
        Contents::parse(with(vec![bad]), Audience::Own),
        Err(PluginError::Skill { name, .. }) if name == "bad"
    ));
    let other = file("skills/other/SKILL.md", skill_md("triage"));
    let files = with(vec![other]);
    assert!(Contents::parse(files.clone(), Audience::Own).is_ok());
    assert!(matches!(
        Contents::parse(files, Audience::Shared),
        Err(PluginError::Skill { name, .. }) if name == "other"
    ));
}

#[test]
fn a_url_with_a_credential_is_only_for_its_owner() {
    let mut edit = sample();
    let linear = edit.manifest.connectors.get_mut("linear").unwrap();
    linear.url = "https://mcp.linear.app/mcp?token=abc".to_owned();
    assert!(edit.clone().build(Audience::Own).is_ok());
    assert!(matches!(
        edit.build(Audience::Shared),
        Err(PluginError::SecretDetected { .. })
    ));
}

#[test]
fn a_credential_out_of_a_url_is_for_nobody() {
    let mut files = with(vec![]);
    let manifest = files.iter_mut().find(|f| f.path == "plugin.json").unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&manifest.bytes).unwrap();
    value["connectors"]["linear"]["bearer_token"] = "abc".into();
    manifest.bytes = serde_json::to_vec(&value).unwrap();
    for audience in [Audience::Own, Audience::Shared] {
        assert!(matches!(
            Contents::parse(files.clone(), audience),
            Err(PluginError::SecretDetected { .. })
        ));
    }
}

#[test]
fn an_edit_keeps_every_other_byte() {
    let manual =
        br#"{"name":"P","format":1,"connectors":{"a":{"name":"A","url":"https://a.example"}}}"#;
    let files = vec![
        file("plugin.json", manual),
        file("LICENSE", "MIT"),
        file("skills/triage/SKILL.md", skill_md("triage")),
    ];
    let contents = Contents::parse(files, Audience::Own).unwrap();
    let mut edit = contents.edit();
    edit.remove_skill("triage");
    let after = edit.build(Audience::Own).unwrap();
    assert!(after.skills.is_empty());
    assert_eq!(
        after.files(),
        [file("LICENSE", "MIT"), file("plugin.json", manual)]
    );
}

#[test]
fn a_replacement_that_fails_leaves_the_previous_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let before = placed(tmp.path());
    let mut edit = before.edit();
    edit.manifest.describe("Other", None);
    let next = edit.build(Audience::Own).unwrap();

    let stale = folder::replace(tmp.path(), "p", "other hash", &next, &[], "", ok);
    assert_eq!(stale, Err(PluginError::Stale));
    assert_eq!(read(tmp.path()).unwrap(), before);

    let last = folder::replace(tmp.path(), "p", &before.hash, &next, &[], "", || {
        assert_eq!(read(tmp.path()).unwrap(), next);
        Err(PluginError::Io)
    });
    assert_eq!(last, Err(PluginError::Io));
    assert_eq!(read(tmp.path()).unwrap(), before);
    assert_eq!(names(tmp.path()), ["p"]);

    folder::replace(tmp.path(), "p", &before.hash, &next, &[], "", ok).unwrap();
    assert_eq!(read(tmp.path()).unwrap(), next);
    assert_eq!(names(tmp.path()), ["p"]);
}

#[cfg(target_os = "macos")]
#[test]
fn a_replacement_keeps_the_quarantine_of_the_files_that_had_it() {
    use crate::skills::store::is_quarantined;
    let tmp = tempfile::tempdir().unwrap();
    let before = sample().build(Audience::Own).unwrap();
    folder::place(tmp.path(), "p", &before, Quarantine::All, ok).unwrap();
    let mut edit = before.edit();
    edit.set_skill("mine", vec![file("SKILL.md", skill_md("mine"))]);
    let next = edit.build(Audience::Own).unwrap();
    folder::replace(tmp.path(), "p", &before.hash, &next, &[], "", ok).unwrap();
    let marked = |path: &str| is_quarantined(&tmp.path().join("p").join(path));
    assert!(marked("skills/triage/SKILL.md"));
    assert!(!marked("skills/mine/SKILL.md"));
}

#[test]
fn a_new_plugin_never_lands_on_another_and_a_failed_one_leaves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let contents = sample().build(Audience::Own).unwrap();
    let failed = folder::place(tmp.path(), "p", &contents, NONE, || Err(PluginError::Vault));
    assert_eq!(failed, Err(PluginError::Vault));
    assert!(names(tmp.path()).is_empty());
    placed(tmp.path());
    assert!(folder::place(tmp.path(), "p", &contents, NONE, ok).is_err());
    assert!(folder::place(tmp.path(), "../p", &contents, NONE, ok).is_err());
    assert_eq!(names(tmp.path()), ["p"]);
}

#[test]
fn recovery_puts_back_a_folder_set_aside_and_only_cleans_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let before = placed(tmp.path());
    let at = |name: &str| tmp.path().join(name);
    let id = "0".repeat(32);
    std::fs::rename(at("p"), at(&format!(".old-p.{id}"))).unwrap();
    for name in [
        &format!(".tmp-p.{id}"),
        &format!(".old-q.{id}"),
        ".tmp-mine",
        ".git",
    ] {
        std::fs::create_dir(at(name)).unwrap();
    }
    folder::recover(tmp.path(), |dir, _, _| match dir {
        "p" => Leftover::Restore,
        _ => Leftover::Remove,
    });
    assert_eq!(read(tmp.path()).unwrap(), before);
    assert_eq!(names(tmp.path()), [".git", ".tmp-mine", "p"]);
}

#[test]
fn what_the_system_leaves_is_not_part_of_a_plugin() {
    let clean = Contents::parse(with(vec![]), Audience::Own).unwrap();
    let extra = vec![
        file(".DS_Store", "x"),
        file("skills/triage/Thumbs.db", "x"),
        file(".DS_Store/x", "x"),
    ];
    assert_eq!(Contents::parse(with(extra), Audience::Own).unwrap(), clean);
}
