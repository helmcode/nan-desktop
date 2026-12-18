use super::*;
use crate::skills::ReferenceFile;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn form_bundle(input: &SkillInput) -> Result<Vec<BundleFile>, String> {
    from_input(input).map_err(|e| e.to_string())
}

fn form() -> SkillInput {
    SkillInput {
        title: "Weekly report".into(),
        description: "Generate a weekly summary.".into(),
        instructions: "Use the guide.".into(),
        references: vec![ReferenceFile {
            name: "guide.md".into(),
            content: "Original guide".into(),
        }],
    }
}

fn conflict(result: Result<store::LocalSkill, String>) -> Result<String, String> {
    let err = result.err().ok_or("expected conflict")?;
    err.strip_prefix("conflict:").map(str::to_owned).ok_or(err)
}

#[test]
fn global_replacement_requires_the_reviewed_version_and_replaces_the_whole_tree() -> Test {
    let dir = tempfile::tempdir()?;
    let files = form_bundle(&form())?;
    let save =
        |confirm: Option<&str>| install(dir.path(), files.clone(), None, false, confirm, None);
    let local = save(None)?;
    assert!(!local.connected);
    assert_eq!(local.skill.title, "Weekly report");
    assert_eq!(local.skill.instructions, "Use the guide.");
    assert_eq!(local.skill.references, form().references);
    let token = conflict(save(None))?;
    assert!(token.starts_with(&local.skill.id));
    let folder = super::super::skills_dir_in(dir.path()).join("weekly-report");
    fs::write(folder.join("references/guide.md"), "Revised")?;
    let current = conflict(save(Some(&token)))?;
    assert_ne!(token, current);
    let mut next = form();
    next.references.clear();
    let updated = install(
        dir.path(),
        form_bundle(&next)?,
        None,
        true,
        Some(&current),
        None,
    )?;
    assert_eq!(updated.skill.id, local.skill.id);
    assert!(updated.connected);
    assert!(!folder.join("references/guide.md").exists());
    Ok(())
}

#[test]
fn renaming_keeps_front_matter_and_honors_manual_only() -> Test {
    let dir = tempfile::tempdir()?;
    let files = vec![BundleFile {
        path:SKILL_MD.into(),
        bytes:b"---\nname: original\ndescription: >\n  Build a report\ndisable-model-invocation: true\nlicense: MIT\n---\nReport.".to_vec(),
    }];
    for invalid in ["../../other", "bad name", "con"] {
        assert!(install(dir.path(), files.clone(), None, true, None, Some(invalid)).is_err());
    }
    let local = install(dir.path(), files, None, true, None, Some("copy"))?;
    assert!(!local.connected);
    assert_eq!(local.skill.name, "copy");
    let text = fs::read_to_string(dir.path().join("skills/copy/SKILL.md"))?;
    assert!(text.contains("name: copy"));
    assert!(text.contains("license: MIT"));
    Ok(())
}

#[test]
fn project_approval_uses_exact_files_and_rejects_stale_unknown_or_deleted_targets() -> Test {
    let app = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let root = other.path().canonicalize()?;
    let dir = project::skills_dir(&root);
    let folder = dir.join("weekly-report");
    let files = form_bundle(&form())?;
    let save = |id: Option<&str>| {
        install(
            app.path(),
            files.clone(),
            Some(("p", &root)),
            true,
            id,
            None,
        )
    };
    let first = save(None)?;
    assert!(first.connected);
    assert!(!dir.join(".nan").exists());
    assert_eq!(conflict(save(None))?, first.skill.id);
    assert!(
        install(
            app.path(),
            files.clone(),
            Some(("other", &root)),
            true,
            Some(&first.skill.id),
            None
        )
        .is_err()
    );
    let mut new_form = form();
    new_form.references.clear();
    let second = install(
        app.path(),
        form_bundle(&new_form)?,
        Some(("p", &root)),
        false,
        Some(&first.skill.id),
        None,
    )?;
    assert!(!second.connected);
    assert_ne!(first.skill.id, second.skill.id);
    assert!(!folder.join("references/guide.md").exists());
    assert_eq!(conflict(save(Some(&first.skill.id)))?, second.skill.id);
    fs::write(folder.join("SKILL.md"), "Local edit")?;
    assert!(save(Some(&second.skill.id)).is_err());
    assert_eq!(fs::read_to_string(folder.join("SKILL.md"))?, "Local edit");
    fs::rename(&folder, root.join("unmanaged"))?;
    assert!(save(Some(&second.skill.id)).is_err());
    assert_eq!(fs::read_dir(dir)?.count(), 0);
    Ok(())
}

#[test]
fn unrelated_data_is_never_replaced_in_either_scope() -> Test {
    let app = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let root = project.path().canonicalize()?;
    for (scope, dir) in [
        (None, app.path().join("skills")),
        (Some(("p", root.as_path())), project::skills_dir(&root)),
    ] {
        let save = |token: Option<&str>| {
            install(app.path(), form_bundle(&form())?, scope, true, token, None)
        };
        save(None)?;
        let token = conflict(save(None))?;
        let path = dir.join("weekly-report/__pycache__");
        fs::create_dir(&path)?;
        fs::write(path.join("note.txt"), "keep")?;
        assert!(save(Some(&token)).is_err());
        assert_eq!(fs::read_to_string(path.join("note.txt"))?, "keep");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn project_symlink_is_rejected_before_writing() -> Test {
    let app = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let root = project.path().canonicalize()?;
    let outside = tempfile::tempdir()?;
    std::os::unix::fs::symlink(outside.path(), root.join(".nan"))?;
    assert!(
        install(
            app.path(),
            form_bundle(&form())?,
            Some(("p", &root)),
            true,
            None,
            None
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(outside.path())?.count(), 0);
    Ok(())
}

#[test]
fn failed_approval_restores_the_original_folder() -> Test {
    let app = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let root = project.path().canonicalize()?;
    let save = |content: SkillInput, token: Option<&str>| {
        install(
            app.path(),
            form_bundle(&content)?,
            Some(("p", &root)),
            true,
            token,
            None,
        )
    };
    let current = save(form(), None)?;
    let conn = crate::chat_store::open_db(app.path())?;
    conn.execute_batch("CREATE TRIGGER reject_update BEFORE INSERT ON project_skill_approvals BEGIN SELECT RAISE(FAIL,'blocked'); END")?;
    let mut next = form();
    next.instructions = "Different".into();
    assert!(save(next, Some(&current.skill.id)).is_err());
    let rows = project::list(&conn, "p", &root)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].approved);
    assert_eq!(rows[0].local, current);
    assert_eq!(fs::read_dir(project::skills_dir(&root))?.count(), 1);
    Ok(())
}

#[test]
fn revoked_grants_abort_the_swap_and_roll_back_approval() -> Test {
    let app = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let root = project.path().canonicalize()?;
    let folder = project::skills_dir(&root);
    let result = install_checked(
        app.path(),
        form_bundle(&form())?,
        Some(("p", &root)),
        true,
        None,
        None,
        |_| {
            if folder.join("weekly-report").exists() {
                Err("folder_unavailable".into())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(result, Err("folder_unavailable".into()));
    assert_eq!(fs::read_dir(&folder)?.count(), 0);
    let conn = crate::chat_store::open_db(app.path())?;
    assert!(project::list(&conn, "p", &root)?.is_empty());
    Ok(())
}
