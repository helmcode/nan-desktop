use super::*;
use std::error::Error;

const REF: &str = "references/guide.md";
type Test = Result<(), Box<dyn Error>>;

fn folder(root: &Path, name: &str, extra: &str) -> std::io::Result<PathBuf> {
    let dir = skills_dir(root).join(name);
    std::fs::create_dir_all(dir.join("references"))?;
    std::fs::write(
        dir.join(SKILL_MD),
        format!(
            "---\nname: {name}\ndescription: >\n  Build a report\nmetadata:\n  title: Reports\n{extra}---\nWrite the report."
        ),
    )?;
    std::fs::write(dir.join(REF), "Use columns.")?;
    Ok(dir)
}

#[test]
fn discovery_never_installs_or_writes_in_the_project() -> Test {
    let db = Connection::open_in_memory()?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    assert!(list(&db, "a", &root)?.is_empty());
    assert!(!root.join(".nan").exists());
    folder(&root, "reports", "")?;
    let rows = list(&db, "a", &root)?;
    assert_eq!(rows.len(), 1);
    let skill = &rows[0];
    assert!(!skill.approved);
    let wire = serde_json::to_value(skill)?;
    assert_eq!(wire["approved"], false);
    assert_eq!(wire["title"], "Reports");
    assert_eq!(wire["description"], "Build a report");
    assert_eq!(wire["files"][0]["path"], REF);
    let id = &skill.local.skill.id;
    assert!(id.starts_with("project:"));
    assert!(read_file(&db, "a", &root, id, REF).is_err());
    approve(&db, "a", &root, id, true)?;
    let approved = list(&db, "a", &root)?;
    assert!(approved[0].approved && approved[0].local.connected);
    assert_eq!(read_file(&db, "a", &root, id, REF)?, b"Use columns.");
    assert!(read_file(&db, "a", &root, id, "../SKILL.md").is_err());
    assert!(!skills_dir(&root).join(".nan").exists());
    assert_eq!(std::fs::read_dir(skills_dir(&root))?.count(), 1);
    Ok(())
}

#[test]
fn approval_binds_project_root_account_and_reviewed_bytes() -> Test {
    let db = Connection::open_in_memory()?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let other = root.join("second");
    let skill = folder(&root, "reports", "")?;
    folder(&other, "reports", "")?;
    let rows = list(&db, "a", &root)?;
    let id = &rows[0].local.skill.id;
    approve(&db, "a", &root, id, true)?;
    assert!(!list(&Connection::open_in_memory()?, "a", &root)?[0].approved);
    for (project, path) in [("b", &root), ("a", &other)] {
        assert!(!list(&db, project, path)?[0].approved);
        assert!(approve(&db, project, path, id, true).is_err());
        assert!(read_file(&db, project, path, id, REF).is_err());
    }
    std::fs::write(skill.join(REF), "Use headings.")?;
    assert!(read_file(&db, "a", &root, id, REF).is_err());
    assert!(approve(&db, "a", &root, id, true).is_err());
    let changed = list(&db, "a", &root)?;
    assert!(!changed[0].approved);
    assert_ne!(&changed[0].local.skill.id, id);
    approve(&db, "a", &root, &changed[0].local.skill.id, true)?;
    std::fs::write(skill.join(REF), "Use columns.")?;
    assert!(!list(&db, "a", &root)?[0].approved);
    Ok(())
}

#[test]
fn disabled_skills_start_manual_and_bad_siblings_never_appear() -> Test {
    let db = Connection::open_in_memory()?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    folder(&root, "manual", "disable-model-invocation: true\n")?;
    let invalid = folder(&root, "wrong", "")?;
    std::fs::write(invalid.join("unsafe.exe"), b"data")?;
    let renamed = folder(&root, "renamed", "")?;
    std::fs::rename(renamed, skills_dir(&root).join("other"))?;
    let rows = list(&db, "p", &root)?;
    assert_eq!(rows.len(), 1);
    let id = &rows[0].local.skill.id;
    assert!(!rows[0].local.connected);
    approve(&db, "p", &root, id, true)?;
    let manual = list(&db, "p", &root)?;
    assert!(manual[0].approved && !manual[0].local.connected);
    approve(&db, "p", &root, id, true)?;
    assert!(list(&db, "p", &root)?[0].local.connected);
    approve(&db, "p", &root, id, false)?;
    assert!(!list(&db, "p", &root)?[0].local.connected);
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_above_and_inside_a_skill() -> Test {
    use std::os::unix::fs::symlink;
    let db = Connection::open_in_memory()?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let dir = folder(&root, "reports", "")?;
    let other = root.join("other");
    std::fs::create_dir(&other)?;
    symlink(root.join(".nan"), other.join(".nan"))?;
    assert!(list(&db, "p", &other).is_err());
    let rows = list(&db, "p", &root)?;
    let id = &rows[0].local.skill.id;
    approve(&db, "p", &root, id, true)?;
    std::fs::rename(dir.join(REF), root.join("guide.md"))?;
    symlink(root.join("guide.md"), dir.join(REF))?;
    assert!(list(&db, "p", &root)?.is_empty());
    assert!(read_file(&db, "p", &root, id, REF).is_err());
    Ok(())
}
