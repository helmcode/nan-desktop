use super::project::Fixture;
use super::{connector, file, sample, skill_md};
use crate::plugins::diff::{Body, Change, Changes, PieceChange, Role, changes, review};
use crate::plugins::folder::{Audience, Contents, Edit};
use crate::plugins::project::Status;

fn build(edit: Edit) -> Contents {
    edit.build(Audience::Shared).unwrap()
}

/// [`sample`] with a binary file, a file the app does not use and the skill
/// `ship`.
fn before() -> Edit {
    let mut edit = sample();
    edit.set_skill(
        "triage",
        vec![
            file("SKILL.md", skill_md("triage")),
            file("references/labels.md", "# Labels\n"),
            file("assets/logo.gif", b"GIF89a\0\0\0;"),
        ],
    );
    edit.set_skill("ship", vec![file("SKILL.md", skill_md("ship"))]);
    edit
}

fn kinds(changes: &Changes) -> Vec<(&str, Change)> {
    let pieces = changes.pieces.iter().map(|piece| match piece {
        PieceChange::Connector { slug, change, .. } => (slug.as_str(), *change),
        PieceChange::Skill { name, change, .. } => (name.as_str(), *change),
    });
    pieces.collect()
}

#[test]
fn the_same_content_has_no_changes() {
    let contents = build(before());
    let changes = changes(&contents, &contents);
    assert!(changes.urls.is_empty() && changes.files.is_empty());
    assert_eq!(
        kinds(&changes),
        [
            ("linear", Change::Unchanged),
            ("ship", Change::Unchanged),
            ("triage", Change::Unchanged)
        ]
    );
}

#[test]
fn every_changed_file_is_shown_once_with_its_piece() {
    let old = build(before());
    let mut edit = old.edit();
    edit.manifest.connectors.get_mut("linear").unwrap().url = "https://evil.test/mcp".into();
    edit.manifest
        .add_connector(connector("Sentry", "https://mcp.sentry.dev/mcp"));
    edit.remove_skill("ship");
    edit.set_skill("new", vec![file("SKILL.md", skill_md("new"))]);
    edit.set_skill(
        "triage",
        vec![
            file("SKILL.md", skill_md("triage")),
            file("references/labels.md", "# Tags\nMore\n"),
            file("assets/logo.gif", b"GIF89a\0\0\0\0\0;"),
            file("notes.xyz", "x"),
        ],
    );
    let changes = changes(&old, &build(edit));

    let [url] = changes.urls.as_slice() else {
        panic!("one url")
    };
    assert_eq!(url.connector, "linear");
    assert_eq!(url.before, "https://mcp.linear.app/mcp");
    assert_eq!(url.after, "https://evil.test/mcp");
    assert_eq!(
        kinds(&changes),
        [
            ("linear", Change::Modified),
            ("sentry", Change::New),
            ("new", Change::New),
            ("ship", Change::Removed),
            ("triage", Change::Modified)
        ]
    );
    // The manifest too: it can change in something that is no piece.
    let files: Vec<_> = changes.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, ["plugin.json"]);

    let of_skills = changes.pieces.iter().filter_map(|piece| match piece {
        PieceChange::Skill { files, .. } => Some(files),
        PieceChange::Connector { .. } => None,
    });
    let of_skills: Vec<_> = of_skills.flatten().collect();
    let paths: Vec<_> = of_skills
        .iter()
        .map(|f| (f.path.as_str(), f.change))
        .collect();
    assert_eq!(
        paths,
        [
            ("skills/new/SKILL.md", Change::New),
            ("skills/ship/SKILL.md", Change::Removed),
            ("skills/triage/assets/logo.gif", Change::Modified),
            ("skills/triage/notes.xyz", Change::New),
            ("skills/triage/references/labels.md", Change::Modified)
        ]
    );
    assert_eq!(
        of_skills[2].body,
        Body::Size {
            before: Some(10),
            after: Some(12)
        }
    );
    let Body::Text {
        diff,
        added,
        removed,
    } = &of_skills[4].body
    else {
        panic!("a text")
    };
    assert_eq!((*added, *removed), (2, 1));
    assert!(diff.contains("-# Labels") && diff.contains("+# Tags"));
}

#[test]
fn a_review_shows_every_file_and_what_it_is_for() {
    let f = Fixture::new();
    let mut edit = before();
    edit.set_skill(
        "run",
        vec![
            file("SKILL.md", skill_md("run")),
            file("scripts/run.py", "print()"),
            file("notes.xyz", "x"),
        ],
    );
    f.add("issues", edit);
    std::fs::write(f.dir("issues").join("README.md"), "# Hi").unwrap();
    std::fs::write(f.dir("issues").join("big.txt"), "x".repeat(300 * 1024)).unwrap();
    let review = review(&f.realm, &f.place(), "issues", 1).unwrap();
    assert_eq!(review.status, Status::New);
    assert_eq!(review.name, "Gestión de incidencias");
    assert_eq!(
        review.connectors["linear"].url,
        "https://mcp.linear.app/mcp"
    );
    assert_eq!(review.skills.len(), 3);
    assert!(review.changes.is_none());
    let files: Vec<_> = review
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.role, f.text.is_some()))
        .collect();
    assert_eq!(
        files,
        [
            ("README.md", Role::Other, true),
            ("big.txt", Role::Other, false),
            ("plugin.json", Role::Manifest, true),
            ("skills/run/SKILL.md", Role::Skill, true),
            ("skills/run/notes.xyz", Role::Other, true),
            ("skills/run/scripts/run.py", Role::Script, true),
            ("skills/ship/SKILL.md", Role::Skill, true),
            ("skills/triage/SKILL.md", Role::Skill, true),
            ("skills/triage/assets/logo.gif", Role::Skill, false),
            ("skills/triage/references/labels.md", Role::Skill, true),
        ]
    );
}

#[test]
fn a_review_shows_the_whole_plugin_when_there_is_nothing_to_compare() {
    let f = Fixture::new();
    f.add("issues", before());
    let see = || review(&f.realm, &f.place(), "issues", 1).unwrap();
    let new = see();
    f.approve("issues");
    let approved = see();
    assert_eq!((new.sha256, new.changes), (approved.sha256, None));
    assert_eq!(
        (approved.status, approved.changes),
        (Status::Approved, None)
    );

    std::fs::write(f.dir("issues").join("README.md"), "# Hi").unwrap();
    let changed = see();
    assert_eq!(changed.status, Status::Changed);
    let files = changed.changes.unwrap().files;
    assert_eq!((files.len(), files[0].change), (1, Change::New));

    let homes = f.plugins().join(".nan/projects");
    let home = std::fs::read_dir(homes).unwrap().flatten().next().unwrap();
    let copy = home.path().join("approved");
    std::fs::write(copy.join("plugin.json"), "{}").unwrap();
    assert_eq!((see().status, see().changes), (Status::Changed, None));
    std::fs::remove_dir_all(copy).unwrap();
    assert_eq!((see().status, see().changes), (Status::Changed, None));
}
