use super::*;
use crate::tools::grants::{GrantScope, default_store, save};
use std::error::Error;

fn request(project: &str, grant: Option<&str>) -> FolderBinding {
    FolderBinding {
        profile_id: "nan".into(),
        project_id: project.into(),
        grant_id: grant.map(str::to_owned),
    }
}

fn grant(root: &Path, id: &str) -> std::io::Result<Grant> {
    let path = root.with_file_name(id);
    std::fs::create_dir(&path)?;
    Ok(Grant {
        id: id.into(),
        profile_id: "nan".into(),
        canonical_path: path.canonicalize()?,
        granted_at: "2026-01-01".into(),
        scope: GrantScope::Folder,
    })
}

#[test]
fn projects_keep_independent_folders_across_reopens_and_unlink_without_revoking()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let app = root.path().join("app");
    let dir = app.as_path();
    let mut store = default_store();
    let first = grant(dir, "first")?;
    let second = grant(dir, "second")?;
    store.grants = vec![first.clone(), second.clone()];
    save(dir, &store)?;
    bind(dir, request("one", Some("first")))?;
    bind(dir, request("two", Some("first")))?;
    bind(dir, request("one", Some("second")))?;
    let conn = crate::chat_store::open_db(dir)?;
    assert_eq!(resolve_folder(dir, &conn, "nan", "one")?, Some(second));
    assert_eq!(resolve_folder(dir, &conn, "nan", "two")?, Some(first));
    assert_eq!(resolve_folder(dir, &conn, "helmcode", "one")?, None);
    bind(dir, request("one", None))?;
    assert_eq!(resolve_folder(dir, &conn, "nan", "one")?, None);
    assert_eq!(grants::load_or_seed(dir)?, store);
    Ok(())
}

#[test]
fn rejects_stale_or_broad_grants_without_losing_the_previous_binding() -> Result<(), Box<dyn Error>>
{
    let root = tempfile::tempdir()?;
    let app = root.path().join("app");
    let dir = app.as_path();
    let mut store = default_store();
    let original = grant(dir, "folder")?;
    let mut wide = grant(dir, "wide")?;
    wide.scope = GrantScope::ComputerWide;
    let mut foreign = grant(dir, "other")?;
    foreign.profile_id = "helmcode".into();
    store.grants = vec![
        original.clone(),
        wide,
        foreign,
        grant(dir, "session-tmp-fake")?,
    ];
    save(dir, &store)?;
    assert!(bind(dir, request("", Some("folder"))).is_err());
    bind(dir, request("one", Some("folder")))?;
    for invalid in ["wide", "other", "gone", "session-tmp-fake", ""] {
        assert!(bind(dir, request("one", Some(invalid))).is_err());
    }
    let conn = crate::chat_store::open_db(dir)?;
    assert_eq!(
        resolve_folder(dir, &conn, "nan", "one")?,
        Some(original.clone())
    );
    save(dir, &default_store())?;
    assert_eq!(resolve_folder(dir, &conn, "nan", "one")?, None);
    save(dir, &store)?;
    std::fs::remove_dir(original.canonical_path)?;
    assert_eq!(resolve_folder(dir, &conn, "nan", "one")?, None);
    bind(dir, request("one", None))?;
    Ok(())
}

#[test]
fn resolves_only_the_current_grant_and_bounds_input() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let app = root.path().join("app");
    let dir = app.as_path();
    let mut store = default_store();
    store.grants.push(grant(dir, "folder")?);
    save(dir, &store)?;
    assert_eq!(resolve_id(dir, request("one", None))?, None);
    bind(dir, request("one", Some("folder")))?;
    assert_eq!(
        resolve_id(dir, request("one", None))?.as_deref(),
        Some("folder")
    );
    assert_eq!(
        resolve_id(dir, request("one", Some("folder")))?.as_deref(),
        Some("folder")
    );
    assert_eq!(resolve_id(dir, request("one", Some("old")))?, None);
    let long = "x".repeat(129);
    assert!(resolve_id(dir, request(&long, None)).is_err());
    assert!(resolve_id(dir, request("one", Some(&long))).is_err());
    assert!(bind(dir, request("one", Some(&long))).is_err());
    save(dir, &default_store())?;
    assert_eq!(resolve_id(dir, request("one", None))?, None);
    Ok(())
}

#[test]
fn a_folder_with_the_data_of_the_app_is_never_a_project() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?.join("app");
    std::fs::create_dir(&root)?;
    let identity = crate::realm::Identity {
        id: "first".into(),
        email: None,
    };
    let (profiles, _) =
        crate::realm::bind_login_in(&root, "nan", &identity).map_err(|_| "login")?;
    crate::profile::save(&root, &profiles)?;
    let dir = crate::realm::active_dir_in(&root).map_err(|_| "no realm")?;
    let mut store = default_store();
    store.grants = vec![grant(&dir, "private")?];
    save(&dir, &store)?;
    assert_eq!(
        bind(&dir, request("one", Some("private"))),
        Err("folder_unavailable".into())
    );
    Ok(())
}

#[test]
fn automatic_folders_are_unique_and_safe_across_accounts() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let home = root.path().canonicalize()?;
    let first = folders::allocate(&home, "Launch")?;
    let second = folders::allocate(&home, "Launch")?;
    assert_eq!(
        first,
        home.join("Helmcode").join("Proyectos").join("Launch")
    );
    assert_eq!(
        second,
        home.join("Helmcode").join("Proyectos").join("Launch (2)")
    );
    for title in ["..", "../outside", "A:B", "CON.txt", "a/b"] {
        let path = folders::allocate(&home, title)?;
        assert_eq!(path.parent(), first.parent());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn automatic_folders_reject_a_redirected_parent() -> Result<(), Box<dyn Error>> {
    let home = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    std::os::unix::fs::symlink(other.path(), home.path().join("Helmcode"))?;
    assert!(folders::allocate(&home.path().canonicalize()?, "Launch").is_err());
    assert!(!other.path().join("Proyectos").exists());
    Ok(())
}

#[test]
fn enterprise_project_grants_and_native_picks_follow_verified_organization()
-> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let realm = root.join("realm");
    let profile = crate::profile::HELMCODE_ID;
    let first = uuid::Uuid::new_v4();
    let mut folder = grant(&realm, "independent")?;
    folder.profile_id = profile.into();
    assert!(org::visible(&realm, &folder));
    folder.id = format!("project-folder-{first}-test");
    assert!(!org::visible(&realm, &folder));
    org::update(Some((realm.clone(), first)));
    assert!(org::visible(&realm, &folder));
    assert!(org::selected(&folder));
    assert!(!org::visible(&root, &folder));
    let path = root.join("document.txt");
    std::fs::write(&path, "original")?;
    let batch = files::stage(&realm, vec![path])?;
    org::update(Some((realm.clone(), uuid::Uuid::new_v4())));
    assert!(!org::visible(&realm, &folder));
    assert!(!org::selected(&folder));
    assert!(files::copy_batch(&realm, &folder.canonical_path, &batch).is_err());
    org::update(None);
    Ok(())
}
