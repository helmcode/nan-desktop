use std::path::{Path, PathBuf};

use super::fault::{self, Fault};
use super::{connector, escaped_secrets, file, sample, skill_md};
use crate::plugins::PluginError;
use crate::plugins::folder::{self, Audience, Edit};
use crate::plugins::manifest::{ConnectorSpec, Manifest};
use crate::plugins::project::{self, Found, Place, Places, Record, Status};
use crate::plugins::store::{self, Plugin, State};
use crate::skills::BundleFile;
use crate::skills::SkillError;
use crate::skills::import::read_folder;
use crate::skills::project::{approval_id, approvals, skills_dir};
use crate::skills::scope::Scope;
use crate::skills::store::Quarantine;
use crate::tools::grants::{self, Grant, GrantScope};

const DAY: i64 = 24 * 60 * 60 * 1000;
pub const PROFILE: &str = "nan";

/// Make `folder` the one of the project `project` in the account of `realm`.
pub fn link(realm: &Path, project: &str, folder: &Path) -> Scope {
    let id = format!("grant-{project}");
    let mut store = grants::load_or_seed(realm).unwrap();
    store.grants.retain(|grant| grant.id != id);
    store.grants.push(Grant {
        id: id.clone(),
        profile_id: PROFILE.into(),
        canonical_path: folder.to_path_buf(),
        granted_at: "2026-01-01".into(),
        scope: GrantScope::Folder,
    });
    grants::save(realm, &store).unwrap();
    let conn = crate::chat_store::open_db(realm).unwrap();
    crate::projects::resolve_folder(realm, &conn, PROFILE, project).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO project_folders (profile_id, project_id, grant_id)
         VALUES (?1, ?2, ?3)",
        [PROFILE, project, &id],
    )
    .unwrap();
    Scope {
        project_id: project.into(),
        grant_id: Some(id),
    }
}

/// The folder of the account of `user` in the app data folder `root`.
fn account(root: &Path, user: &str) -> PathBuf {
    crate::realm::realm_dir(root, &crate::realm::realm_hash(user))
}

/// An account and, next to its data, the folder of one of its projects.
pub struct Fixture {
    _tmp: tempfile::TempDir,
    pub realm: PathBuf,
    pub root: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (realm, root) = (account(&base.join("app"), "ana"), base.join("web"));
        std::fs::create_dir_all(&realm).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        Self {
            _tmp: tmp,
            realm,
            root,
        }
    }

    /// Another account of the same app.
    fn other(&self) -> PathBuf {
        account(crate::realm::root_of(&self.realm), "eva")
    }

    pub fn plugins(&self) -> PathBuf {
        store::dir_in(&self.realm)
    }

    pub fn place(&self) -> Place {
        Place {
            project: "p1".into(),
            root: self.root.clone(),
            legacy: Default::default(),
        }
    }

    /// The scope of a chat in the project `project` with `folder` as its own.
    pub fn scope(&self, project: &str, folder: &Path) -> Scope {
        link(&self.realm, project, folder)
    }

    /// Put the plugin `edit` in the project, as another person would.
    pub fn add(&self, dir: &str, edit: Edit) {
        write(
            &self.dir(dir),
            edit.build(Audience::Shared).unwrap().files(),
        );
    }

    pub fn dir(&self, dir: &str) -> PathBuf {
        self.root.join(".nan/plugins").join(dir)
    }

    pub fn find(&self, dir: &str) -> Found {
        project::inspect(&self.realm, &self.place(), dir, 1).unwrap()
    }

    pub fn status(&self, dir: &str) -> Status {
        self.find(dir).status
    }

    pub fn approve(&self, dir: &str) -> Record {
        let found = self.find(dir);
        project::approve(&self.realm, &self.place(), dir, &found.sha256, 1).unwrap()
    }

    pub fn approved(&self) -> Vec<Plugin> {
        let (plugins, _) = project::approved(&self.realm, &self.place(), 1).unwrap();
        plugins.into_iter().map(|(_, plugin)| plugin).collect()
    }

    /// One with the approved plugin `docs`, and that plugin.
    pub fn with_docs() -> (Self, Found) {
        let f = Self::new();
        f.add("docs", sample());
        f.approve("docs");
        let docs = f.find("docs");
        (f, docs)
    }

    fn state_file(&self) -> PathBuf {
        let homes = self.plugins().join(".nan/projects");
        let mut homes = std::fs::read_dir(homes).unwrap().flatten();
        let home = homes.next().unwrap().path();
        assert!(homes.next().is_none());
        home.join("state.json")
    }

    /// The credentials that a sweep deletes, by connector id.
    fn swept(&self) -> Vec<String> {
        let mut gone = Vec::new();
        store::sweep(&self.plugins(), |def| {
            gone.push(def.id.clone());
            Ok(())
        })
        .unwrap();
        gone
    }
}

/// Write `files` in the folder `dir`.
pub fn write(dir: &Path, files: &[BundleFile]) {
    for file in files {
        let path = dir.join(&file.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &file.bytes).unwrap();
    }
}

fn only_connector(url: &str) -> Edit {
    let mut manifest = Manifest::new("Linear", None);
    manifest.add_connector(connector("Linear", url));
    Edit::new(manifest)
}

fn id_of(record: &Record) -> &str {
    &record.state.connectors["linear"].id
}

#[test]
fn a_plugin_gives_nothing_until_its_files_are_approved() {
    let f = Fixture::new();
    f.add("issues", sample());
    let (found, refused) = project::list(&f.realm, &f.place(), 1).unwrap();
    assert_eq!((found.len(), refused.len()), (1, 0));
    assert_eq!(found[0].status, Status::New);
    assert!(found[0].record.is_none());
    assert!(f.approved().is_empty());
    // Looking at it leaves nothing of it in the account.
    assert!(!f.plugins().join(".nan/projects").exists());

    let record = f.approve("issues");
    assert!(record.state.enabled);
    let approved = f.approved();
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].sidecar.state, record.state);
    assert_eq!(approved[0].contents, found[0].contents);
    // Nor in the project.
    assert!(!f.root.join(".nan/plugins/.nan").exists());
    assert_eq!(f.find("issues").contents, found[0].contents);
}

#[test]
fn any_change_to_a_file_asks_again_and_undoing_it_does_not() {
    let f = Fixture::new();
    f.add("issues", sample());
    std::fs::write(f.dir("issues").join("notes.bin"), [0, 1]).unwrap();
    let record = f.approve("issues");
    let asks_again = || {
        assert!(f.approved().is_empty());
        let found = f.find("issues");
        assert_eq!(found.status, Status::Changed);
        assert_eq!(found.record, Some(record.clone()));
    };
    for path in [
        "plugin.json",
        "skills/triage/SKILL.md",
        "skills/triage/references/labels.md",
        "notes.bin",
    ] {
        let path = f.dir("issues").join(path);
        let good = std::fs::read(&path).unwrap();
        std::fs::write(&path, [good.as_slice(), b"\n"].concat()).unwrap();
        asks_again();
        std::fs::write(&path, good).unwrap();
        assert_eq!(f.approved().len(), 1);
    }
    let labels = f.dir("issues").join("skills/triage/references/labels.md");
    std::fs::remove_file(&labels).unwrap();
    asks_again();
    std::fs::write(&labels, "# Labels\n").unwrap();
    let added = f.dir("issues").join("skills/triage/scripts/run.py");
    std::fs::create_dir_all(added.parent().unwrap()).unwrap();
    std::fs::write(&added, "print()").unwrap();
    asks_again();
    std::fs::remove_dir_all(added.parent().unwrap()).unwrap();
    assert_eq!(f.approved().len(), 1);
    // The same files under another name are another plugin.
    std::fs::rename(f.dir("issues"), f.dir("bugs")).unwrap();
    assert_eq!(f.status("bugs"), Status::New);
}

#[test]
fn only_what_was_on_screen_can_be_approved() {
    let f = Fixture::new();
    f.add("issues", sample());
    let seen = f.find("issues").sha256;
    std::fs::write(f.dir("issues").join("notes.md"), "x").unwrap();
    let approve = |sha256: &str| project::approve(&f.realm, &f.place(), "issues", sha256, 1);
    assert_eq!(approve(&seen), Err(PluginError::Stale));
    assert_eq!(f.status("issues"), Status::New);
    approve(&f.find("issues").sha256).unwrap();
    assert_eq!(approve(&seen), Err(PluginError::Stale));
    assert_eq!(f.approved().len(), 1);
}

#[test]
fn an_approval_is_for_one_project_in_one_folder() {
    let mut f = Fixture::new();
    f.add("issues", sample());
    let first = f.approve("issues");

    let other = Place {
        project: "p2".into(),
        ..f.place()
    };
    let found = project::inspect(&f.realm, &other, "issues", 1).unwrap();
    assert_eq!((found.status, found.record), (Status::New, None));

    let moved = f.root.with_file_name("moved");
    std::fs::rename(&f.root, &moved).unwrap();
    f.root = moved;
    assert_eq!(f.status("issues"), Status::New);
    assert!(f.approved().is_empty());
    // It is the same plugin of the same project: its accounts stay.
    assert_eq!(id_of(&f.approve("issues")), id_of(&first));
}

#[test]
fn approving_changes_keeps_the_switch_and_the_ids() {
    let f = Fixture::new();
    f.add("issues", sample());
    let first = f.approve("issues");
    project::update_state(&f.realm, "p1", "issues", |state| state.enabled = false).unwrap();
    std::fs::write(f.dir("issues").join("notes.md"), "x").unwrap();
    let second = f.approve("issues");
    assert!(!second.state.enabled);
    assert_eq!(second.state.connectors, first.state.connectors);
    assert_eq!(second.state.skills, first.state.skills);
    assert_eq!(f.approved()[0].sidecar.state, second.state);
}

#[test]
fn a_connector_never_gets_the_credentials_of_another() {
    let f = Fixture::new();
    let url = "https://mcp.linear.app/mcp";
    let app = store::create(
        &f.plugins(),
        &store::new_id(),
        "linear",
        &[],
        only_connector(url),
        store::State::new(1),
        crate::skills::store::Quarantine::Paths(&[]),
    )
    .unwrap();
    let mine = app.sidecar.state.connectors["linear"].id.clone();

    // With the same address, and with the id of the other in its manifest.
    let spec: ConnectorSpec =
        serde_json::from_value(serde_json::json!({ "name": "Linear", "url": url, "id": mine }))
            .unwrap();
    let mut manifest = Manifest::new("Linear", None);
    manifest.add_connector(spec);
    f.add("linear", Edit::new(manifest));
    let first = f.approve("linear");
    assert_ne!(id_of(&first), mine);

    // Once it goes somewhere else, it is another connector.
    f.add("linear", only_connector("https://evil.test/mcp"));
    assert!(f.approved().is_empty());
    let second = f.approve("linear");
    assert_ne!(id_of(&second), id_of(&first));
    assert_eq!(f.swept(), [id_of(&first)]);
}

#[test]
fn what_cannot_be_read_is_listed_with_its_reason() {
    let f = Fixture::new();
    f.add("good", sample());
    f.add("broken", sample());
    f.approve("good");
    f.approve("broken");
    std::fs::write(f.dir("broken").join("plugin.json"), "{").unwrap();
    for name in ["Bad Name", "team", ".tmp-good.1"] {
        std::fs::create_dir(f.dir(name)).unwrap();
    }
    std::fs::write(f.dir("README.md"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(f.dir("good"), f.dir("link")).unwrap();
    let expected: &[&str] = match cfg!(unix) {
        true => &["Bad Name", "broken", "link", "team"],
        false => &["Bad Name", "broken", "team"],
    };
    let (found, refused) = project::list(&f.realm, &f.place(), 1).unwrap();
    assert_eq!(found.len(), 1);
    let names: Vec<_> = refused.iter().map(|refused| refused.dir.as_str()).collect();
    assert_eq!(names, expected);

    let (approved, incomplete) = project::approved(&f.realm, &f.place(), 1).unwrap();
    assert!(approved.len() == 1 && incomplete);
    // One that was never approved is nothing a conversation can miss.
    std::fs::remove_dir_all(f.dir("broken")).unwrap();
    let (_, incomplete) = project::approved(&f.realm, &f.place(), 1).unwrap();
    assert!(!incomplete);
}

#[test]
fn too_many_new_plugins_do_not_hide_the_approved_ones() {
    let f = Fixture::new();
    f.add("zz", sample());
    f.approve("zz");
    for n in 0..=project::MAX_NEW {
        f.add(&format!("a{n:03}"), only_connector("https://a.test/mcp"));
    }
    let (found, refused) = project::list(&f.realm, &f.place(), 1).unwrap();
    assert_eq!(found.len(), project::MAX_NEW + 1);
    assert!(matches!(
        refused.as_slice(),
        [one] if matches!(one.reason, PluginError::TooLarge { .. })
    ));
    assert_eq!(f.approved().len(), 1);
}

#[cfg(unix)]
#[test]
fn a_link_on_the_way_to_a_plugin_is_refused() {
    let f = Fixture::new();
    f.add("issues", sample());
    f.approve("issues");
    let outside = f.root.with_file_name("outside");
    std::fs::rename(f.root.join(".nan"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, f.root.join(".nan")).unwrap();
    assert!(project::approved(&f.realm, &f.place(), 1).is_err());
    assert!(project::inspect(&f.realm, &f.place(), "issues", 1).is_err());
}

#[test]
fn an_approval_that_stops_half_way_is_the_old_one_or_the_new_one() {
    let count = {
        let f = Fixture::new();
        f.add("issues", sample());
        let sha256 = f.find("issues").sha256;
        let approve = || project::approve(&f.realm, &f.place(), "issues", &sha256, 1);
        fault::with(Fault::Fails(usize::MAX, usize::MAX), approve).1
    };
    // Three more for a second approval: it notes the connector it drops, and
    // sets the old copy aside and discards it.
    for at in 0..count + 3 {
        for fault in [Fault::Fails(at, at), Fault::Dies(at)] {
            let f = Fixture::new();
            f.add("issues", sample());
            let first = f.approve("issues");
            f.add("issues", only_connector("https://b.test/mcp"));
            let found = f.find("issues");
            let approve = || project::approve(&f.realm, &f.place(), "issues", &found.sha256, 2);
            let (done, _) = fault::with(fault, approve);

            let after = f.find("issues");
            let record = after.record.unwrap();
            if after.status == Status::Approved {
                assert_eq!(
                    project::approved_copy(&f.realm, &record),
                    Some(found.contents)
                );
            } else {
                assert_eq!(after.status, Status::Changed);
                assert!(!matches!(done, Some(Ok(_))));
                assert_eq!(record, first);
                // The copy is of what was approved, or there is none.
                if let Some(copy) = project::approved_copy(&f.realm, &record) {
                    assert_eq!(copy, sample().build(Audience::Shared).unwrap());
                }
            }
            // What it left is gone after the next one.
            std::fs::write(f.dir("issues").join("notes.md"), "x").unwrap();
            let last = f.approve("issues");
            assert!(project::approved_copy(&f.realm, &last).is_some());
            let home = f.state_file().with_file_name("");
            let names: Vec<_> = std::fs::read_dir(home)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(names.len(), 2, "{names:?}");
            assert!(!f.swept().contains(&id_of(&last).to_owned()));
        }
    }
}

#[test]
fn a_damaged_state_asks_again_and_keeps_the_credentials_until_then() {
    let f = Fixture::new();
    f.add("issues", sample());
    f.approve("issues");
    std::fs::write(f.state_file(), "{").unwrap();
    assert!(f.approved().is_empty());
    assert_eq!(f.status("issues"), Status::New);
    let sweep = || store::sweep(&f.plugins(), |_| panic!("whose they are is not known"));
    assert!(sweep().is_err());
    f.approve("issues");
    sweep().unwrap();
}

#[test]
fn a_plugin_whose_folder_went_away_is_forgotten_after_a_month() {
    let f = Fixture::new();
    f.add("issues", sample());
    let record = f.approve("issues");
    // Seen again some days later.
    project::list(&f.realm, &f.place(), 5 * DAY).unwrap();
    let away = f.root.with_file_name("away");
    std::fs::rename(f.dir("issues"), &away).unwrap();
    assert!(
        project::list(&f.realm, &f.place(), 6 * DAY)
            .unwrap()
            .0
            .is_empty()
    );

    let forget = |now| project::forget_unseen(&f.realm, &places([f.place()]), now).unwrap();
    forget(34 * DAY);
    assert!(f.swept().is_empty());
    std::fs::rename(&away, f.dir("issues")).unwrap();
    assert_eq!(f.approved()[0].sidecar.state, record.state);
    std::fs::rename(f.dir("issues"), &away).unwrap();

    forget(36 * DAY);
    std::fs::rename(&away, f.dir("issues")).unwrap();
    assert_eq!(f.swept(), [id_of(&record)]);
    assert_eq!(f.status("issues"), Status::New);
    assert_eq!(
        std::fs::read_dir(f.plugins().join(".nan/projects"))
            .unwrap()
            .count(),
        0
    );
}

fn places(known: [Place; 1]) -> Places {
    Places {
        known: known.into(),
        unknown: Vec::new(),
    }
}

#[test]
fn a_plugin_that_is_still_there_is_kept_if_nobody_opens_its_project() {
    let f = Fixture::new();
    f.add("issues", sample());
    let record = f.approve("issues");
    project::forget_unseen(&f.realm, &places([f.place()]), 90 * DAY).unwrap();
    assert!(f.swept().is_empty());
    assert_eq!(f.approved()[0].sidecar.state, record.state);
    // The folder of another project says nothing about this one.
    let other = Place {
        project: "p2".into(),
        ..f.place()
    };
    project::forget_unseen(&f.realm, &places([other]), 121 * DAY).unwrap();
    assert_eq!(f.swept(), [id_of(&record)]);
}

#[test]
fn nothing_is_gone_from_a_project_whose_folder_is_unknown() {
    let f = Fixture::new();
    f.add("issues", sample());
    let record = f.approve("issues");
    let forget = |unknown: &[&str]| {
        let places = Places {
            known: Vec::new(),
            unknown: unknown.iter().map(|&id| id.to_owned()).collect(),
        };
        project::forget_unseen(&f.realm, &places, i64::MAX).unwrap();
    };
    forget(&[&record.project]);
    assert!(f.swept().is_empty());
    assert_eq!(f.approved()[0].sidecar.state, record.state);
    forget(&["p2"]);
    assert_eq!(f.swept(), [id_of(&record)]);

    // A damaged state can be of any project.
    let damaged = f.plugins().join(".nan/projects").join("0".repeat(32));
    std::fs::create_dir(&damaged).unwrap();
    std::fs::write(damaged.join("state.json"), "{").unwrap();
    forget(&["p2"]);
    assert!(damaged.exists());
    forget(&[]);
    assert!(!damaged.exists());
}

#[test]
fn what_is_not_a_state_does_not_stop_the_rest() {
    let f = Fixture::new();
    f.add("issues", sample());
    let record = f.approve("issues");
    let homes = f.plugins().join(".nan/projects");
    std::fs::write(homes.join(".DS_Store"), "x").unwrap();
    std::fs::create_dir(homes.join("notes")).unwrap();
    std::fs::write(homes.join("notes/state.json"), "{").unwrap();
    // One whose file cannot be removed.
    std::fs::create_dir_all(homes.join("0".repeat(32)).join("state.json/x")).unwrap();

    assert!(project::forget_unseen(&f.realm, &Places::default(), i64::MAX).is_err());
    std::fs::remove_dir_all(homes.join("0".repeat(32))).unwrap();
    assert_eq!(f.swept(), [id_of(&record)]);
    assert!(homes.join("notes/state.json").is_file());
}

#[test]
fn a_project_that_is_deleted_takes_only_its_own_states() {
    let f = Fixture::new();
    f.add("issues", sample());
    let first = f.approve("issues");
    let other = Place {
        project: "p2".into(),
        ..f.place()
    };
    let found = project::inspect(&f.realm, &other, "issues", 1).unwrap();
    project::approve(&f.realm, &other, "issues", &found.sha256, 1).unwrap();
    project::forget_project(&f.realm, "p1").unwrap();
    assert_eq!(f.swept(), [id_of(&first)]);
    assert!(f.approved().is_empty());
    assert_eq!(project::approved(&f.realm, &other, 1).unwrap().0.len(), 1);
    assert!(f.dir("issues").join("plugin.json").is_file());
}

// ------------------------------------------------------------- by the app --

fn create(f: &Fixture, name: &str, edit: Edit) -> Result<Plugin, PluginError> {
    let none = Quarantine::Paths(&[]);
    project::create(&f.realm, &f.place(), name, edit, State::new(5), none)
}

/// Rename the plugin `dir`, as it was at `base`.
fn rename(f: &Fixture, place: &Place, dir: &str, base: &str) -> Result<Plugin, PluginError> {
    let change = |edit: &mut Edit, _: &mut State| {
        edit.manifest.describe("Renamed", None);
        Ok(())
    };
    project::update(&f.realm, place, dir, base, 9, change, || Ok(())).map(|(_, plugin)| plugin)
}

fn entries(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Run `work` with every two of its steps failing. It returns how many it had.
fn each_two_faults(mut work: impl FnMut(Fault) -> usize) {
    for first in 0.. {
        for second in first + 1.. {
            let steps = work(Fault::Fails(first, second));
            if steps <= first {
                return;
            }
            if steps <= second {
                break;
            }
        }
    }
}

#[test]
fn a_plugin_made_here_is_approved_and_takes_no_used_name() {
    let f = Fixture::new();
    f.add("docs", sample());
    legacy(&f, "docs-2", true);
    // One whose folder is away: its state waits for it.
    f.add("docs-3", sample());
    let away = f.approve("docs-3");
    std::fs::remove_dir_all(f.dir("docs-3")).unwrap();

    let made = create(&f, "Docs", sample()).unwrap();
    assert_eq!(made.sidecar.dir, "docs-4");
    let found = f.find("docs-4");
    assert_eq!(found.status, Status::Approved);
    let record = found.record.unwrap();
    assert!(record.state.enabled);
    assert_eq!(record.state, made.sidecar.state);
    assert_ne!(id_of(&record), id_of(&away));
    assert!(project::approved_copy(&f.realm, &record).is_some());
    // Nobody else has approved it.
    let other = Fixture::new();
    let place = Place {
        root: f.root.clone(),
        ..other.place()
    };
    let seen = project::inspect(&other.realm, &place, "docs-4", 1).unwrap();
    assert_eq!(seen.status, Status::New);
}

#[test]
fn a_plugin_with_a_secret_is_not_written_to_the_project() {
    let f = Fixture::new();
    let secret = format!("ghp_{}", "a1B2".repeat(9));
    let mut texts = escaped_secrets("triage").to_vec();
    texts.push(format!("{}token {secret}\n", skill_md("triage")));
    for text in texts {
        let mut edit = sample();
        edit.set_skill("triage", vec![file("SKILL.md", &*text)]);
        let made = create(&f, "Docs", edit);
        assert!(
            matches!(
                made,
                Err(PluginError::Skill {
                    error: SkillError::SecretDetected { .. },
                    ..
                })
            ),
            "{text}: {made:?}"
        );
    }
    assert!(entries(&f.root.join(".nan/plugins")).is_empty());
}

#[test]
fn an_edit_approves_its_result_only_over_what_was_approved() {
    let f = Fixture::new();
    f.add("docs", sample());
    let hash = f.find("docs").contents.hash;
    assert_eq!(
        rename(&f, &f.place(), "docs", &hash),
        Err(PluginError::Stale),
        "never approved"
    );
    let id = id_of(&f.approve("docs")).to_owned();
    assert_eq!(
        rename(&f, &f.place(), "docs", "old"),
        Err(PluginError::Stale)
    );
    let edited = rename(&f, &f.place(), "docs", &hash).unwrap();
    let found = f.find("docs");
    assert_eq!(found.status, Status::Approved);
    assert_eq!(found.contents, edited.contents);
    assert_eq!(found.contents.manifest.name, "Renamed");
    assert_eq!(id_of(found.record.as_ref().unwrap()), id);

    std::fs::write(f.dir("docs").join("notes.md"), "x").unwrap();
    let hash = f.find("docs").contents.hash;
    assert_eq!(
        rename(&f, &f.place(), "docs", &hash),
        Err(PluginError::Stale),
        "changed by someone else"
    );
    assert_eq!(f.status("docs"), Status::Changed);
    assert!(f.dir("docs").join("notes.md").is_file());
}

#[test]
fn an_edit_that_stops_half_way_loses_nothing() {
    let count = {
        let (f, before) = Fixture::with_docs();
        let edit = || rename(&f, &f.place(), "docs", &before.contents.hash);
        fault::with(Fault::Fails(usize::MAX, usize::MAX), edit).1
    };
    for at in 0..count {
        for fault in [Fault::Fails(at, at), Fault::Dies(at)] {
            let (f, before) = Fixture::with_docs();
            let edit = || rename(&f, &f.place(), "docs", &before.contents.hash);
            let (done, _) = fault::with(fault, edit);
            // Opening the project again undoes what was left.
            let (listed, refused) = project::list(&f.realm, &f.place(), 1).unwrap();
            assert_eq!((listed.len(), refused.len()), (1, 0), "{at}");
            let after = &listed[0];
            assert_eq!(entries(&f.root.join(".nan/plugins")), ["docs"], "{at}");
            if after.contents == before.contents {
                assert_eq!(after.status, Status::Approved, "{at}");
                assert!(!matches!(done, Some(Ok(_))), "{at}");
            } else {
                assert_eq!(after.contents.manifest.name, "Renamed");
            }
        }
    }
}

#[test]
fn deleting_takes_the_folder_and_the_state_and_leaves_the_credentials_to_the_sweep() {
    let f = Fixture::new();
    f.add("docs", sample());
    let base = f.find("docs").contents.hash;
    let delete = || project::delete(&f.realm, &f.place(), "docs", &base, 1, |_| Ok(()));
    assert_eq!(delete(), Err(PluginError::Stale), "never approved");
    let id = id_of(&f.approve("docs")).to_owned();
    std::fs::write(f.dir("docs").join("notes.md"), "x").unwrap();
    assert_eq!(delete(), Err(PluginError::Stale), "not what was approved");
    std::fs::remove_file(f.dir("docs").join("notes.md")).unwrap();
    delete().unwrap();
    assert!(entries(&f.root.join(".nan/plugins")).is_empty());
    assert!(entries(&f.plugins().join(".nan/projects")).is_empty());
    assert_eq!(f.swept(), [id]);
    assert_eq!(delete(), Err(PluginError::NotFound));
}

#[test]
fn a_deletion_whose_credentials_stay_brings_the_plugin_back_as_it_was() {
    let f = Fixture::new();
    f.add("docs", sample());
    f.approve("docs");
    let before = f.find("docs");
    let state = f.state_file();
    let refused = project::delete(
        &f.realm,
        &f.place(),
        "docs",
        &before.contents.hash,
        1,
        |defs| {
            assert_eq!(defs.len(), 1);
            assert!(!state.exists() && state.with_file_name("deleted.json").exists());
            Err(PluginError::Vault)
        },
    );
    assert_eq!(refused, Err(PluginError::Vault));
    assert_eq!(f.find("docs"), before);
    assert!(!state.with_file_name("deleted.json").exists());
}

#[test]
fn a_deletion_that_stops_never_leaves_a_plugin_without_its_credentials() {
    for step in 0.. {
        let f = Fixture::new();
        f.add("docs", sample());
        f.approve("docs");
        let base = f.find("docs").contents.hash;
        let mut forgotten = false;
        let (_, steps) = fault::with(Fault::Dies(step), || {
            project::delete(&f.realm, &f.place(), "docs", &base, 1, |_| {
                forgotten = true;
                Ok(())
            })
        });
        if steps <= step {
            break;
        }
        // It is gone, or it is what the person had approved, whose connector
        // says that its credentials are missing if they are.
        let used = f.approved().len();
        let (listed, _) = project::list(&f.realm, &f.place(), 1).unwrap();
        let approved = listed.iter().filter(|one| one.status == Status::Approved);
        assert_eq!(used, approved.count(), "{step}");
        for one in &listed {
            let whole = one.status == Status::Approved || forgotten;
            assert!(whole && one.contents.hash == base, "{step}");
        }
    }
}

#[test]
fn a_deletion_that_is_refused_and_cannot_be_undone_keeps_the_credentials() {
    let f = Fixture::new();
    f.add("docs", sample());
    f.approve("docs");
    let before = f.find("docs");
    let refused = || {
        let base = &before.contents.hash;
        project::delete(&f.realm, &f.place(), "docs", base, 1, |_| {
            // The state cannot go back to a name that is a folder.
            std::fs::create_dir_all(f.state_file().join("x")).unwrap();
            Err(PluginError::Vault)
        })
    };
    assert_eq!(refused(), Err(PluginError::Vault));
    std::fs::remove_dir_all(f.state_file()).unwrap();
    assert!(f.swept().is_empty());
    assert_eq!(f.find("docs"), before);
    let base = &before.contents.hash;
    project::delete(&f.realm, &f.place(), "docs", base, 1, |_| Ok(())).unwrap();
    assert!(entries(&f.plugins().join(".nan/projects")).is_empty());
}

#[test]
fn an_edit_that_fails_and_cannot_be_undone_never_loses_the_original() {
    let mut undone = 0;
    each_two_faults(|fault| {
        let (f, before) = Fixture::with_docs();
        let edit = || rename(&f, &f.place(), "docs", &before.contents.hash);
        let (done, steps) = fault::with(fault, edit);
        let (listed, _) = project::list(&f.realm, &f.place(), 1).unwrap();
        assert_eq!(entries(&f.root.join(".nan/plugins")), ["docs"], "{fault:?}");
        let after = &listed[0];
        if matches!(done, Some(Ok(_))) {
            assert_eq!(after.contents.manifest.name, "Renamed", "{fault:?}");
        } else {
            assert_eq!(after.contents, before.contents, "{fault:?}");
            undone += 1;
        }
        steps
    });
    assert!(undone > 0);
}

#[test]
fn each_account_reviews_the_shared_folder_after_the_other_edits_it() {
    let f = Fixture::new();
    let (other, place) = (f.other(), f.place());
    let inspect = || project::inspect(&other, &place, "docs", 1).unwrap();
    let active = || project::approved(&other, &place, 1).unwrap().0;
    let made = create(&f, "Docs", sample()).unwrap();
    let first = inspect();
    assert_eq!(first.status, Status::New);
    assert!(active().is_empty());
    assert_eq!(f.approved().len(), 1);
    let accepted = project::approve(&other, &place, "docs", &first.sha256, 1).unwrap();
    assert_ne!(id_of(&accepted), id_of(&f.find("docs").record.unwrap()));
    assert_eq!(active().len(), 1);

    let edited = rename(&f, &place, "docs", &made.contents.hash).unwrap();
    let changed = inspect();
    assert_eq!(changed.status, Status::Changed);
    assert_eq!(f.status("docs"), Status::Approved);
    assert!(active().is_empty());
    assert!(matches!(
        project::approve(&other, &place, "docs", &first.sha256, 1),
        Err(PluginError::Stale)
    ));
    assert!(active().is_empty());
    let renewed = project::approve(&other, &place, "docs", &changed.sha256, 1).unwrap();
    assert_eq!(id_of(&renewed), id_of(&accepted));
    assert_eq!(inspect().status, Status::Approved);
    assert_eq!(active()[0].1.contents, edited.contents);
}

#[test]
fn another_account_waits_for_an_edit_to_end() {
    let f = Fixture::new();
    f.add("docs", sample());
    f.approve("docs");
    let base = f.find("docs").contents.hash;
    let (other, place) = (f.other(), f.place());
    let (send, listed) = std::sync::mpsc::channel();
    let wait = std::time::Duration::from_millis(200);
    let mut reader = None;
    project::update(
        &f.realm,
        &f.place(),
        "docs",
        &base,
        1,
        |edit, _| {
            edit.manifest.describe("Renamed", None);
            Ok(())
        },
        || {
            reader = Some(std::thread::spawn(move || {
                let _ = send.send(project::list(&other, &place, 1));
            }));
            assert!(listed.recv_timeout(wait).is_err());
            Ok(())
        },
    )
    .unwrap();
    let (found, _) = listed.recv().unwrap().unwrap();
    assert_eq!(found[0].contents.manifest.name, "Renamed");
    reader.unwrap().join().unwrap();
}

#[test]
fn another_account_never_undoes_an_edit_that_was_saved() {
    let mut left = 0;
    for step in 0.. {
        let f = Fixture::new();
        f.add("docs", sample());
        f.approve("docs");
        let before = f.find("docs");
        let other = f.other();
        project::list(&other, &f.place(), 1).unwrap();
        project::approve(&other, &f.place(), "docs", &before.sha256, 1).unwrap();
        let edit = || rename(&f, &f.place(), "docs", &before.contents.hash);
        let (done, steps) = fault::with(Fault::Fails(step, step), edit);
        if steps <= step {
            break;
        }
        let parent = f.root.join(".nan/plugins");
        let aside = entries(&parent).iter().any(|name| name.starts_with(".old"));
        if matches!(done, Some(Ok(_))) && aside {
            left += 1;
            project::list(&other, &f.place(), 1).unwrap();
            assert_eq!(entries(&parent).len(), 2, "{step}");
            assert_eq!(f.find("docs").contents.manifest.name, "Renamed", "{step}");
            assert_eq!(f.status("docs"), Status::Approved, "{step}");
            project::list(&f.realm, &f.place(), 1).unwrap();
            assert_eq!(entries(&parent), ["docs"], "{step}");
        }
    }
    assert!(left > 0);
}

#[test]
fn only_the_plugin_that_was_on_screen_is_deleted() {
    let f = Fixture::new();
    f.add("docs", sample());
    f.approve("docs");
    let seen = f.find("docs").contents.hash;
    let delete = |base: &str| project::delete(&f.realm, &f.place(), "docs", base, 1, |_| Ok(()));
    rename(&f, &f.place(), "docs", &seen).unwrap();
    assert_eq!(delete(&seen), Err(PluginError::Stale));
    assert_eq!(f.status("docs"), Status::Approved);
    delete(&f.find("docs").contents.hash).unwrap();
}

#[test]
fn another_project_never_loses_a_plugin_that_was_being_edited() {
    let f = Fixture::new();
    f.add("docs", sample());
    f.approve("docs");
    let before = f.find("docs");
    let parent = f.root.join(".nan/plugins");
    folder::set_aside(&parent, "docs", "").unwrap().unwrap();
    assert!(entries(&parent).iter().all(|name| name != "docs"));
    let other = Place {
        project: "p2".into(),
        ..f.place()
    };
    let (listed, _) = project::list(&f.realm, &other, 1).unwrap();
    assert_eq!(listed[0].status, Status::New);
    assert_eq!(f.find("docs"), before);
}

#[test]
fn the_folder_of_a_plugin_is_one_of_the_project() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.dir("broken")).unwrap();
    let folder = |dir: &str| project::folder_of(&f.place(), dir);
    assert_eq!(folder("broken"), Ok(f.dir("broken")));
    for dir in ["..", "../plugins", "", ".", "/", "other", "broken/x"] {
        assert_eq!(folder(dir), Err(PluginError::NotFound), "{dir}");
    }
}

#[test]
fn a_skill_of_the_project_moves_only_when_it_is_edited_or_deleted() {
    let f = Fixture::new();
    let place = legacy(&f, "deploy", false);
    let found = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
    assert_eq!(found.status, Status::Approved);
    let edited = rename(&f, &place, "deploy", &found.contents.hash).unwrap();
    assert!(!edited.sidecar.state.enabled, "it keeps its switch");
    assert!(!f.root.join(".nan/skills/deploy").exists());
    let after = f.find("deploy");
    assert_eq!(after.status, Status::Approved);
    assert_eq!(after.origin, project::Origin::Plugins);
    assert_eq!(after.contents.skills[0].name, "deploy");
    assert_eq!(
        std::fs::read_to_string(f.dir("deploy").join("skills/deploy/references/a.md")).unwrap(),
        "A"
    );

    let place = legacy(&f, "ship", true);
    let found = project::inspect(&f.realm, &place, "ship", 1).unwrap();
    let base = &found.contents.hash;
    project::delete(&f.realm, &place, "ship", base, 1, |_| Ok(())).unwrap();
    assert!(!f.root.join(".nan/skills/ship").exists());
}

#[test]
fn a_skill_that_changes_while_it_moves_stays_where_it_was() {
    let f = Fixture::new();
    let place = legacy(&f, "deploy", true);
    let found = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
    let file = f.root.join(".nan/skills/deploy/references/a.md");
    let moved = project::update(
        &f.realm,
        &place,
        "deploy",
        &found.contents.hash,
        2,
        |_, _| Ok(()),
        || {
            std::fs::write(&file, "B").unwrap();
            Ok(())
        },
    );
    assert_eq!(moved.map(drop), Err(PluginError::Stale));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "B");
    assert!(!f.dir("deploy").exists());
}

#[test]
fn a_skill_whose_move_is_interrupted_is_in_one_of_the_two_folders() {
    for step in 0.. {
        let f = Fixture::new();
        let place = legacy(&f, "deploy", true);
        let base = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
        let base = base.contents.hash;
        let (_, steps) = fault::with(Fault::Dies(step), || rename(&f, &place, "deploy", &base));
        if steps <= step {
            break;
        }
        let (listed, refused) = project::list(&f.realm, &place, 1).unwrap();
        assert_eq!((listed.len(), refused.len()), (1, 0), "{step}");
        let left = [".nan/plugins", ".nan/skills"].map(|dir| entries(&f.root.join(dir)));
        assert!(left.concat().iter().all(|name| name == "deploy"), "{step}");
    }
}

#[test]
fn a_skill_whose_move_fails_and_cannot_be_undone_is_still_the_approved_one() {
    let mut undone = 0;
    each_two_faults(|fault| {
        let f = Fixture::new();
        let place = legacy(&f, "deploy", true);
        let before = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
        let edit = || rename(&f, &place, "deploy", &before.contents.hash);
        let (done, steps) = fault::with(fault, edit);
        project::list(&f.realm, &place, 1).unwrap();
        let after = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
        assert_eq!(after.status, Status::Approved, "{fault:?}");
        if matches!(done, Some(Err(_))) {
            assert_eq!(after.contents, before.contents, "{fault:?}");
            undone += 1;
        }
        steps
    });
    assert!(undone > 0);
}

// ---------------------------------------------------------- .nan/skills --

/// The skill `name` in `.nan/skills`, approved there before plugins.
fn legacy(f: &Fixture, name: &str, on: bool) -> Place {
    legacy_with(f, name, &skill_md(name), on)
}

fn legacy_with(f: &Fixture, name: &str, text: &str, on: bool) -> Place {
    let dir = f.root.join(".nan/skills").join(name);
    std::fs::create_dir_all(dir.join("references")).unwrap();
    std::fs::create_dir_all(dir.join("__pycache__")).unwrap();
    std::fs::write(dir.join("SKILL.md"), text).unwrap();
    std::fs::write(dir.join("references/a.md"), "A").unwrap();
    std::fs::write(dir.join("__pycache__/a.pyc"), "x").unwrap();
    let scope = f.scope("p1", &f.root);
    approve_as_skill(&f.realm, &scope, name, on);
    Place::open(&f.realm, PROFILE, &scope).unwrap().unwrap()
}

/// Approve `name` as the versions without plugins did.
pub fn approve_as_skill(realm: &Path, scope: &Scope, name: &str, on: bool) {
    let project = scope.project_id.as_str();
    let (conn, root) = scope.resolve(realm, PROFILE).unwrap();
    let files = read_folder(&skills_dir(&root).join(name)).unwrap();
    let id = approval_id(project, &root, name, &files);
    approvals(&conn, project, &root).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO project_skill_approvals (project,root,name,skill_id,connected)
         VALUES (?1,?2,?3,?4,?5)",
        rusqlite::params![project, root.as_os_str().as_encoded_bytes(), name, id, on],
    )
    .unwrap();
}

#[test]
fn a_skill_of_the_project_keeps_its_approval_as_a_plugin() {
    for on in [true, false] {
        let f = Fixture::new();
        let place = legacy(&f, "deploy", on);
        std::fs::create_dir(f.root.join(".nan/skills/not-a-skill")).unwrap();
        let before = crate::plugins::folder::read_files(&f.root.join(".nan/skills")).unwrap();

        let (approved, incomplete) = project::approved(&f.realm, &place, 1).unwrap();
        assert!(!incomplete);
        let [(skills, plugin)] = approved.as_slice() else {
            panic!("one plugin");
        };
        assert_eq!(*skills, f.root.join(".nan/skills"));
        assert_eq!(plugin.sidecar.state.enabled, on);
        assert_eq!(plugin.contents.manifest.name, "deploy");
        assert_eq!(
            plugin.contents.manifest.description.as_deref(),
            Some("Use it for deploy")
        );
        assert_eq!(plugin.contents.skills[0].name, "deploy");
        let (found, refused) = project::list(&f.realm, &place, 1).unwrap();
        assert_eq!((found.len(), refused.len()), (1, 0));

        let mut after = crate::plugins::folder::read_files(&f.root.join(".nan/skills")).unwrap();
        after.sort_by(|a, b| a.path.cmp(&b.path));
        let mut before = before;
        before.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(after, before);

        // From here on it is like any other.
        std::fs::write(f.root.join(".nan/skills/deploy/references/a.md"), "B").unwrap();
        assert!(project::approved(&f.realm, &place, 1).unwrap().0.is_empty());
        let found = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
        assert_eq!(found.status, Status::Changed);
    }
}

#[test]
fn a_skill_that_only_the_person_picks_comes_out_on() {
    let f = Fixture::new();
    let text = skill_md("deploy").replacen("---\n", "---\ndisable-model-invocation: true\n", 1);
    let place = legacy_with(&f, "deploy", &text, false);
    let (approved, _) = project::approved(&f.realm, &place, 1).unwrap();
    let [(_, plugin)] = approved.as_slice() else {
        panic!("one plugin");
    };
    assert!(plugin.sidecar.state.enabled);
    assert!(plugin.contents.skills[0].manual);
}

// Windows cannot have a folder called `con`.
#[cfg(unix)]
#[test]
fn a_folder_name_that_is_refused_cannot_be_used_either() {
    let f = Fixture::new();
    let edit = sample();
    for dir in ["con", "team"] {
        f.add(dir, edit.clone());
        let inspected = project::inspect(&f.realm, &f.place(), dir, 1);
        assert!(matches!(inspected, Err(PluginError::NotFound)));
    }
    let (found, refused) = project::list(&f.realm, &f.place(), 1).unwrap();
    assert_eq!((found.len(), refused.len()), (0, 2));
}

#[test]
fn an_old_approval_is_not_for_other_files() {
    let f = Fixture::new();
    let place = legacy(&f, "deploy", true);
    std::fs::write(f.root.join(".nan/skills/deploy/references/a.md"), "B").unwrap();
    assert!(project::approved(&f.realm, &place, 1).unwrap().0.is_empty());
    let found = project::inspect(&f.realm, &place, "deploy", 1).unwrap();
    assert_eq!(found.status, Status::New);
}

#[test]
fn a_plugin_goes_before_the_skill_with_its_name() {
    let f = Fixture::new();
    let place = legacy(&f, "deploy", true);
    f.add("deploy", sample());
    assert!(project::approved(&f.realm, &place, 1).unwrap().0.is_empty());
    let (found, _) = project::list(&f.realm, &place, 1).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].status, Status::New);
    assert_eq!(found[0].contents.manifest.name, "Gestión de incidencias");

    std::fs::write(f.dir("deploy").join("plugin.json"), "{").unwrap();
    let (found, refused) = project::list(&f.realm, &place, 1).unwrap();
    assert_eq!((found.len(), refused.len()), (0, 1));
}

#[test]
fn a_chat_that_does_not_use_the_folder_has_no_place() {
    let f = Fixture::new();
    let scope = f.scope("p1", &f.root);
    let place = Place::open(&f.realm, PROFILE, &scope).unwrap().unwrap();
    assert_eq!((place.project.as_str(), &place.root), ("p1", &f.root));
    let unused = Scope {
        grant_id: None,
        ..scope.clone()
    };
    assert!(Place::open(&f.realm, PROFILE, &unused).unwrap().is_none());
    std::fs::remove_dir(&f.root).unwrap();
    let gone = Place::open(&f.realm, PROFILE, &scope);
    assert!(matches!(gone, Err(PluginError::NoFolder)));
}

#[test]
fn a_project_without_plugins_is_empty_and_a_folder_without_a_manifest_is_refused() {
    let f = Fixture::new();
    assert_eq!(
        project::list(&f.realm, &f.place(), 1).unwrap(),
        (vec![], vec![])
    );
    write(&f.dir("empty"), &[file("notes.md", "x")]);
    let (found, refused) = project::list(&f.realm, &f.place(), 1).unwrap();
    assert_eq!((found.len(), refused.len()), (0, 1));
}
