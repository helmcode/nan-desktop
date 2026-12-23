use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Instant;

use super::editor::{App, private};
use super::in_project::Site;
use super::{connector, escaped_secrets, file, sample, skill_md};
use crate::connectors::manager::tests::bearer;
use crate::connectors::model::Status as Connection;
use crate::connectors::test_support::run;
use crate::plugins::editor::{Import, Owner, View};
use crate::plugins::export::{Archive, portable};
use crate::plugins::folder::{Audience, Contents, Edit};
use crate::plugins::import;
use crate::plugins::manifest::Manifest;
use crate::plugins::project::Status;
use crate::plugins::{MAX_PLUGIN_BYTES, PluginError, invalid};
use crate::skills::context::PROJECT_PREFIX;
use crate::skills::layout::tests::png;
use crate::skills::{BundleFile, SkillError, layout};

const KEYED: &str = "https://a.example/mcp?api_key=0123456789abcdef0123";

fn built(edit: Edit) -> Contents {
    edit.build(Audience::Own).unwrap()
}

/// What importing `archive` reads, once it is saved.
fn saved(archive: &Archive) -> Vec<BundleFile> {
    let (app, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let path = out.path().join(format!("it.{}", archive.kind));
    archive.save(app.path(), &path).unwrap();
    import::read(&path, false).unwrap().0
}

fn sorted(mut files: Vec<BundleFile>) -> Vec<BundleFile> {
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

async fn archive(app: &App, view: &View, skill: Option<&str>) -> Result<Archive, PluginError> {
    let realm = app.h.manager.realm().await.unwrap();
    let base = view.base.clone().unwrap();
    let skill = skill.map(str::to_owned);
    app.editor()
        .archive(&realm, view.owner.clone(), base, skill)
        .await
}

/// A plugin of the app with a connector that has a credential, and a skill.
async fn with_both(app: &App, url: &str) -> View {
    let editor = app.editor();
    let empty = editor.open_draft().await.unwrap();
    let view = super::editor::saved(app.connect(&empty, bearer("Docs", url, "s3cret-one")).await);
    let view = app.write(&view, None, "Notes").await;
    let id = super::editor::id(&view);
    let made = editor.commit_draft(id, "Kit".into(), "For the team".into(), None);
    made.await.unwrap()
}

// -------------------------------------------------------------- content --

#[test]
fn an_exported_plugin_is_read_back_the_same_wherever_it_is_opened() {
    let contents = built(sample());
    for dir in ["gestion", "skills"] {
        let made = Archive::of_plugin(dir, &contents).unwrap();
        assert_eq!(made.kind, "zip");
        let back = Contents::parse(saved(&made), Audience::Shared).unwrap();
        assert_eq!(back, contents, "{dir}");
    }
}

#[test]
fn only_what_the_app_uses_and_checks_is_exported() {
    let mut files = built(sample()).files().to_vec();
    let expected = sorted(files.clone());
    for path in [
        ".env",
        "notes.txt",
        "skills/triage/.env",
        "skills/triage/evals/runs.json",
        "skills/loose/readme.md",
    ] {
        files.push(file(path, "private"));
    }
    let contents = Contents::parse(files, Audience::Own).unwrap();
    let made = portable(&contents).unwrap();
    assert_eq!(sorted(made.files().to_vec()), expected);
}

#[test]
fn a_plugin_with_a_credential_is_not_exported() {
    let mut manifest = Manifest::new("Kit", None);
    manifest.add_connector(connector("A", KEYED));
    let mut edit = Edit::new(manifest);
    edit.set_skill("one", vec![file("SKILL.md", skill_md("one"))]);
    let contents = built(edit);
    assert!(matches!(
        Archive::of_plugin("kit", &contents),
        Err(PluginError::SecretDetected { .. })
    ));
    // The skill does not carry the address.
    let one = Archive::of_skill(&contents, "one").unwrap();
    assert_eq!((one.name.as_str(), one.kind), ("one", "skill"));
    assert_eq!(saved(&one), vec![file("SKILL.md", skill_md("one"))]);
}

#[test]
fn a_skill_with_a_credential_is_not_exported() {
    let mut edit = sample();
    let text = format!("Use {KEYED}\nkey: sk-{}\n", "a1B2c3D4".repeat(5));
    let files = vec![
        file("SKILL.md", skill_md("leaky")),
        file("references/keys.md", text),
    ];
    edit.set_skill("leaky", files);
    let contents = built(edit);
    let of_secret = |made: Result<Archive, PluginError>| {
        matches!(
            made,
            Err(PluginError::Skill { name, error: SkillError::SecretDetected { .. } })
                if name == "leaky"
        )
    };
    assert!(of_secret(Archive::of_plugin("kit", &contents)));
    assert!(of_secret(Archive::of_skill(&contents, "leaky")));
    assert!(Archive::of_skill(&contents, "triage").is_ok());
    let missing = Archive::of_skill(&contents, "../triage");
    assert_eq!(missing.unwrap_err(), PluginError::NotFound);

    for text in escaped_secrets("leaky") {
        let mut edit = sample();
        edit.set_skill("leaky", vec![file("SKILL.md", &*text)]);
        let contents = built(edit);
        assert!(of_secret(Archive::of_plugin("kit", &contents)), "{text}");
        assert!(of_secret(Archive::of_skill(&contents, "leaky")), "{text}");
    }
}

#[test]
fn an_archive_is_not_saved_where_it_would_change_a_plugin() {
    let made = Archive::of_plugin("kit", &built(sample())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("web/.nan/plugins/kit");
    std::fs::create_dir_all(&inside).unwrap();
    let app = dir.path().join("app");
    let refused = Err(invalid("destination", "refused"));
    assert_eq!(made.save(&app, &inside.join("kit.zip")), refused);
}

#[test]
fn a_skill_is_exported_with_everything_it_had() {
    let text =
        "---\nname: report\ndescription: Report\ndisable-model-invocation: true\n---\nMake it.";
    let files = vec![
        file("SKILL.md", text),
        file("assets/img/logo.png", png()),
        file("references/report.md", "Report example"),
        file("scripts/report.py", "print('Report')"),
    ];
    let mut edit = sample();
    edit.set_skill("report", files.clone());
    let contents = built(edit);
    let made = Archive::of_skill(&contents, "report").unwrap();
    assert_eq!(sorted(saved(&made)), files);
    let whole = saved(&Archive::of_plugin("kit", &contents).unwrap());
    for one in files {
        let path = format!("skills/report/{}", one.path);
        assert!(whole.contains(&BundleFile { path, ..one }));
    }
}

#[test]
fn a_skill_called_skills_can_be_imported_again() {
    let files = vec![
        file("SKILL.md", skill_md("skills")),
        file("scripts/report.py", "print('Report')"),
    ];
    let mut edit = sample();
    edit.set_skill("skills", files.clone());
    let back = saved(&Archive::of_skill(&built(edit), "skills").unwrap());
    assert_eq!(sorted(back.clone()), files);
    let imports = import::Imports::default();
    let (realm, now) = (Path::new("/realm"), Instant::now());
    let seen = imports.review(imports.session(), realm, back, "skills", now);
    let seen = seen.unwrap();
    assert_eq!(seen.source, import::Source::Skill);
    assert_eq!((&*seen.skills[0].name, seen.id.is_some()), ("skills", true));
}

#[test]
fn the_largest_plugin_can_be_imported_again() {
    // Noise: no file is smaller once compressed.
    let mut state = 1_u64;
    let mut noise = |size: usize| {
        let mut bytes = png();
        bytes.resize_with(size, || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        });
        let end = png();
        let end = &end[end.len() - 12..];
        bytes[size - 12..].copy_from_slice(end);
        bytes
    };
    let mut edit = Edit::new(Manifest::new("Kit", None));
    let mut left = MAX_PLUGIN_BYTES - 4096;
    for skill in ["one", "two", "three"] {
        let mut files = vec![file("SKILL.md", skill_md(skill))];
        for at in 0..3 {
            let size = left.min(layout::MAX_BINARY_BYTES);
            left -= size;
            if size > 0 {
                files.push(file(&format!("assets/{at}.png"), noise(size)));
            }
        }
        edit.set_skill(skill, files);
    }
    assert_eq!(left, 0);
    let contents = built(edit);
    let made = Archive::of_plugin("kit", &contents).unwrap();
    let back = Contents::parse(saved(&made), Audience::Shared).unwrap();
    assert_eq!(back, contents);
}

// --------------------------------------------------------- in the editor --

#[test]
fn an_export_has_no_id_switch_or_credential() {
    let (app, server) = (App::new(), private("s3cret-one"));
    run(async {
        let view = with_both(&app, &server.url).await;
        app.editor()
            .set_enabled(view.owner.clone(), false)
            .await
            .unwrap();
        let made = archive(&app, &view, None).await.unwrap();
        let files = saved(&made);
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["plugin.json", "skills/notes/SKILL.md"]);
        let personal = [
            "s3cret-one",
            "enabled",
            super::editor::id(&view),
            &view.connectors[0].id,
        ];
        for one in &files {
            let text = String::from_utf8_lossy(&one.bytes);
            for word in personal {
                assert!(!text.contains(word), "{word} in {}", one.path);
            }
        }
        // Importing it gives the same content, as another plugin.
        let (tmp, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = out.path().join("kit.zip");
        made.save(tmp.path(), &path).unwrap();
        let realm = app.h.manager.realm().await.unwrap();
        let found = app
            .editor()
            .review_import(app.plugins.imports.session(), realm, path, false)
            .await;
        let found = found.unwrap();
        let request = Import {
            id: found.id.unwrap(),
            name: found.name,
            description: found.description.unwrap_or_default(),
            when: Default::default(),
            project: None,
        };
        let copy = app.editor().import(request).await.unwrap();
        assert_eq!(copy.base, view.base);
        assert_ne!(copy.owner, view.owner);
        assert_ne!(copy.connectors[0].id, view.connectors[0].id);
    });
}

#[test]
fn only_the_version_and_the_account_it_was_asked_for_are_exported() {
    let (app, server) = (App::new(), private("s3cret-one"));
    run(async {
        let view = with_both(&app, &server.url).await;
        let draft = app.editor().open_draft().await.unwrap();
        let draft = app.write(&draft, None, "Other").await;
        let refused = archive(&app, &draft, None).await;
        assert_eq!(refused.unwrap_err(), PluginError::NotFound);
        app.write(&view, Some("notes"), "Better notes").await;
        let old = archive(&app, &view, None).await;
        assert_eq!(old.unwrap_err(), PluginError::Stale);

        let realm = app.h.manager.realm().await.unwrap();
        app.h.use_realm_b();
        app.h.manager.sync().await;
        let base = view.base.clone().unwrap();
        let other = app.editor().archive(&realm, view.owner, base, None).await;
        assert_eq!(other.unwrap_err(), PluginError::NotFound);
    });
}

#[test]
fn what_changes_while_the_user_picks_a_place_is_not_saved() {
    let (app, server) = (App::new(), private("s3cret-one"));
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("kit.zip");
    run(async {
        let view = with_both(&app, &server.url).await;
        let realm = app.h.manager.realm().await.unwrap();
        let export = |view: &View, pick| {
            let (owner, base) = (view.owner.clone(), view.base.clone().unwrap());
            app.editor().export(&realm, owner, base, None, pick)
        };
        type Picked<'a> = Pin<Box<dyn Future<Output = Result<Option<PathBuf>, PluginError>> + 'a>>;
        type Pick<'a> = Box<dyn FnOnce(String, &'static str) -> Picked<'a> + 'a>;
        let at = |path: Option<PathBuf>| -> Pick<'_> {
            Box::new(move |name, kind| {
                assert_eq!((name.as_str(), kind), ("kit", "zip"));
                Box::pin(async { Ok(path) })
            })
        };
        assert_eq!(export(&view, at(None)).await, Ok(false));
        let edited: Pick<'_> = Box::new(|_, _| {
            Box::pin(async {
                app.write(&view, Some("notes"), "Better notes").await;
                Ok(Some(path.clone()))
            })
        });
        assert_eq!(export(&view, edited).await, Err(PluginError::Stale));
        let view = app.editor().get(view.owner.clone()).await.unwrap();
        let switched: Pick<'_> = Box::new(|_, _| {
            Box::pin(async {
                app.h.use_realm_b();
                app.h.manager.sync().await;
                Ok(Some(path.clone()))
            })
        });
        assert_eq!(export(&view, switched).await, Err(PluginError::NotFound));
        assert!(!path.exists());
        app.h.use_realm_a();
        app.h.manager.sync().await;
        assert_eq!(export(&view, at(Some(path.clone()))).await, Ok(true));
        assert!(path.is_file());
    });
}

// ---------------------------------------------------- copy to a project --

async fn copy(site: &Site, view: &View, project: &str) -> Result<View, PluginError> {
    let base = view.base.clone().unwrap();
    let editor = site.app.editor();
    editor
        .copy_to_project(view.owner.clone(), base, project.into())
        .await
}

#[test]
fn a_copy_in_a_project_has_new_ids_and_no_credentials() {
    let (site, server) = (Site::new(), private("s3cret-one"));
    run(async {
        let view = with_both(&site.app, &server.url).await;
        site.app
            .editor()
            .set_enabled(view.owner.clone(), false)
            .await
            .unwrap();
        let made = copy(&site, &view, "web").await.unwrap();
        let owner = Owner::Project {
            project: "web".into(),
            dir: "kit".into(),
        };
        assert_eq!(made.owner, owner);
        assert_eq!((made.approval, made.enabled), (Status::Approved, true));
        assert_eq!((&made.name, &made.base), (&view.name, &view.base));
        assert_ne!(made.connectors[0].id, view.connectors[0].id);
        let id = made.skills[0].id.as_deref().unwrap();
        assert_ne!(
            id.strip_prefix(PROJECT_PREFIX),
            view.skills[0].id.as_deref()
        );
        // The service asks for a credential that the copy does not have.
        let id = made.connectors[0].id.clone();
        site.app
            .h
            .wait_for(|s| {
                s.connectors.iter().any(|one| {
                    one.id == id
                        && !matches!(one.status, Connection::Connected | Connection::Connecting)
                })
            })
            .await;
        // The original is as it was.
        let kept = site.app.editor().get(view.owner.clone()).await.unwrap();
        assert_eq!((kept.enabled, kept.base), (false, view.base.clone()));

        let again = copy(&site, &made, "web").await.unwrap();
        assert_ne!(again.owner, made.owner);
    });
}

#[test]
fn a_copy_is_refused_when_it_cannot_be_what_the_user_saw() {
    let (site, server) = (Site::new(), private("s3cret-one"));
    run(async {
        let view = with_both(&site.app, &server.url).await;
        let nowhere = copy(&site, &view, "loose").await;
        assert_eq!(nowhere.unwrap_err(), PluginError::NoFolder);
        let draft = site.app.editor().open_draft().await.unwrap();
        let draft = site.app.write(&draft, None, "Other").await;
        let unfinished = copy(&site, &draft, "web").await;
        assert_eq!(unfinished.unwrap_err(), PluginError::NotFound);
        let made = copy(&site, &view, "web").await.unwrap();
        site.app.write(&view, Some("notes"), "Better notes").await;
        let old = copy(&site, &view, "web").await;
        assert_eq!(old.unwrap_err(), PluginError::Stale);
        // One of a project that has to be reviewed is not copied either.
        std::fs::write(
            site.dir("kit").join("skills/notes/SKILL.md"),
            skill_md("notes"),
        )
        .unwrap();
        let unseen = copy(&site, &made, "web").await;
        assert_eq!(unseen.unwrap_err(), PluginError::Stale);
        assert!(!site.dir("kit-2").exists());
    });
}

#[test]
fn a_plugin_with_a_hidden_credential_is_not_copied() {
    let (site, server) = (Site::new(), private("s3cret-one"));
    run(async {
        let view = with_both(&site.app, &server.url).await;
        let path = site.app.folder().join("kit/skills/notes/SKILL.md");
        for text in escaped_secrets("notes") {
            std::fs::write(&path, &text).unwrap();
            let now = site.app.editor().get(view.owner.clone()).await.unwrap();
            let made = copy(&site, &now, "web").await;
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
            assert!(!site.dir("kit").exists());
        }
    });
}

#[cfg(target_os = "macos")]
#[test]
fn what_came_from_someone_else_stays_marked_in_a_copy() {
    use crate::skills::store::is_quarantined;

    let (site, server) = (Site::new(), private("s3cret-one"));
    run(async {
        let view = with_both(&site.app, &server.url).await;
        let change = super::editor::form(Some("notes"), "Notes", &["run.py"], &[]);
        let editor = site.app.editor();
        let view = editor
            .save_skill(view.owner.clone(), view.base.clone(), change)
            .await
            .unwrap();
        let own = site.app.folder().join("kit/skills/notes");
        let value = b"0081;00000000;Safari;";
        xattr::set(own.join("scripts/run.py"), "com.apple.quarantine", value).unwrap();
        copy(&site, &view, "web").await.unwrap();
        let copied = site.dir("kit").join("skills/notes");
        assert!(is_quarantined(&copied.join("scripts/run.py")));
        assert!(!is_quarantined(&copied.join("SKILL.md")));

        // One that the project keeps as a skill has no `skills` of its own.
        let own = site.root.join(".nan/skills/deploy");
        std::fs::create_dir_all(own.join("references")).unwrap();
        std::fs::write(own.join("SKILL.md"), skill_md("deploy")).unwrap();
        let note = own.join("references/note.md");
        std::fs::write(&note, "Note").unwrap();
        xattr::set(&note, "com.apple.quarantine", value).unwrap();
        let review = editor.review("web".into(), "deploy".into()).await.unwrap();
        let approved = editor.approve("web".into(), "deploy".into(), review.sha256);
        let approved = approved.await.unwrap();
        assert!(approved.legacy);
        let made = copy(&site, &approved, "web").await.unwrap();
        let copied = site.dir(made.folder.as_deref().unwrap());
        let copied = copied.join("skills/deploy");
        assert!(is_quarantined(&copied.join("references/note.md")));
        assert!(!is_quarantined(&copied.join("SKILL.md")));
    });
}
