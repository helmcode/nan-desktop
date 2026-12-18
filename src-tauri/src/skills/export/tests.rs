use super::*;
use crate::skills::{SKILL_MD, import, install, layout::tests::png};
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn files() -> Vec<BundleFile> {
    vec![
        BundleFile{path:SKILL_MD.into(),bytes:b"---\nname: report\ndescription: Report\ndisable-model-invocation: true\n---\nMake the report.".to_vec()},
        BundleFile{path:"assets/img/logo.png".into(),bytes:png()},
        BundleFile{path:"references/report.md".into(),bytes:b"Report example".to_vec()},
        BundleFile{path:"scripts/report.py".into(),bytes:b"print('Report')".to_vec()},
    ]
}

#[test]
fn export_round_trips_only_validated_files_with_original_yaml_and_binary() -> Test {
    let dir = tempfile::tempdir()?;
    let local = install::install(dir.path(), files(), None, true, None, None)?;
    let global = dir.path().join("skills/report");
    for extra in [
        "tests/result.txt",
        "history/messages.md",
        "evals/runs.json",
        ".nan/preferences.json",
    ] {
        let path = global.join(extra);
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
        std::fs::write(path, "private")?;
    }
    let package = Package::global(dir.path(), &local.skill.id)?;
    assert_eq!(package.files, files());
    let out = tempfile::tempdir()?;
    let target = out.path().join("report.skill");
    save(dir.path(), &target, &package.compress()?)?;
    assert_eq!(
        import::read_zip(&target).map_err(|e| e.to_string())?,
        files()
    );
    let other = tempfile::tempdir()?;
    let imported = install::install(
        other.path(),
        import::read_zip(&target).map_err(|e| e.to_string())?,
        None,
        true,
        None,
        None,
    )?;
    assert_eq!(imported.skill.name, "report");
    assert!(!imported.connected);
    Ok(())
}

#[test]
fn project_exports_require_current_approval_and_reject_edits_and_other_projects() -> Test {
    let dir = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let project = root.path().canonicalize()?;
    let local = install::install(
        dir.path(),
        files(),
        Some(("p", &project)),
        false,
        None,
        None,
    )?;
    let conn = crate::chat_store::open_db(dir.path())?;
    let id = &local.skill.id;
    assert_eq!(Package::project(&conn, "p", &project, id)?.files, files());
    assert!(Package::project(&conn, "other", &project, id).is_err());
    let path = project.join(".nan/skills/report/references/report.md");
    std::fs::write(path, "updated")?;
    assert!(Package::project(&conn, "p", &project, id).is_err());
    let row = project::list(&conn, "p", &project)?
        .pop()
        .ok_or("missing skill")?;
    assert!(!row.approved);
    assert!(Package::project(&conn, "p", &project, &row.local.skill.id).is_err());
    Ok(())
}

#[test]
fn no_export_of_stale_or_invalid_global_resources() -> Test {
    let dir = tempfile::tempdir()?;
    let local = install::install(dir.path(), files(), None, true, None, None)?;
    let current = || Package::global(dir.path(), &local.skill.id);
    let initial = current()?;
    let path = dir.path().join("skills/report/scripts/report.py");
    std::fs::write(&path, "updated")?;
    assert_ne!(initial.files, current()?.files);
    std::fs::write(&path, b"invalid\0")?;
    assert!(current().is_err());
    assert!(Package::global(dir.path(), "../report").is_err());
    Ok(())
}

#[test]
fn native_destination_never_overwrites_an_implicit_name_or_writes_inside_the_app() -> Test {
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    assert!(save(dir.path(), &dir.path().join("private.skill"), b"zip").is_err());
    assert!(save(dir.path(), &out.path().join("other.txt"), b"zip").is_err());
    let target = out.path().join("report");
    save(dir.path(), &target, b"zip")?;
    assert!(save(dir.path(), &target, b"changed").is_err());
    assert_eq!(std::fs::read(target.with_extension("skill"))?, b"zip");
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_resources_and_destination_are_refused() -> Test {
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let secret = out.path().join("private");
    std::fs::write(&secret, "private")?;
    let local = install::install(dir.path(), files(), None, false, None, None)?;
    std::os::unix::fs::symlink(&secret, dir.path().join("skills/report/scripts/extra.py"))?;
    assert!(Package::global(dir.path(), &local.skill.id).is_err());
    let link = out.path().join("report.skill");
    std::os::unix::fs::symlink(&secret, &link)?;
    assert!(save(dir.path(), &link, b"zip").is_err());
    assert_eq!(std::fs::read_to_string(&secret)?, "private");
    Ok(())
}

#[test]
fn disconnected_preference_is_not_serialized_as_part_of_a_manifest() -> Test {
    let dir = tempfile::tempdir()?;
    let mut files = files();
    files[0].bytes = b"---\nname: report\ndescription: Report\n---\nUse the template.".to_vec();
    let local = install::install(dir.path(), files.clone(), None, false, None, None)?;
    assert!(!local.connected);
    let portable = Package::global(dir.path(), &local.skill.id)?;
    assert_eq!(portable.files, files);
    let dest = tempfile::tempdir()?;
    let copy = install::install(dest.path(), portable.files, None, true, None, None)?;
    assert!(copy.connected);
    assert_ne!(copy.skill.id, local.skill.id);
    Ok(())
}

#[test]
fn export_never_places_an_archive_inside_an_installed_project_skill() -> Test {
    let dir = tempfile::tempdir()?;
    let folder = project::skills_dir(dir.path()).join("report/assets");
    fs::create_dir_all(&folder)?;
    let target = folder.join("report.skill");
    assert_eq!(
        save(&dir.path().join("app"), &target, b"zip"),
        Err("destination".into())
    );
    assert!(!target.exists());
    Ok(())
}
