use super::*;
use crate::skills::project;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

#[test]
fn native_destination_never_overwrites_an_implicit_name_or_writes_inside_the_app() -> Test {
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    assert!(
        save(
            "skill",
            dir.path(),
            &dir.path().join("private.skill"),
            b"zip"
        )
        .is_err()
    );
    assert!(save("skill", dir.path(), &out.path().join("other.txt"), b"zip").is_err());
    let target = out.path().join("report");
    assert_eq!(save("skill", dir.path(), &target, b"zip"), Ok(()));
    assert!(save("skill", dir.path(), &target, b"changed").is_err());
    assert_eq!(std::fs::read(target.with_extension("skill"))?, b"zip");
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_symlinked_destination_is_refused() -> Test {
    let dir = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let secret = out.path().join("private");
    std::fs::write(&secret, "private")?;
    let link = out.path().join("report.skill");
    std::os::unix::fs::symlink(&secret, &link)?;
    assert!(save("skill", dir.path(), &link, b"zip").is_err());
    assert_eq!(std::fs::read_to_string(&secret)?, "private");
    Ok(())
}

#[test]
fn export_never_places_an_archive_inside_an_installed_project_skill() -> Test {
    let dir = tempfile::tempdir()?;
    let folder = project::skills_dir(dir.path()).join("report/assets");
    fs::create_dir_all(&folder)?;
    let target = folder.join("report.skill");
    assert_eq!(
        save("skill", &dir.path().join("app"), &target, b"zip"),
        Err(SaveError::Refused)
    );
    assert!(!target.exists());
    Ok(())
}
