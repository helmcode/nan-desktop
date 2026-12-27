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
fn approved_skills_require_the_bound_grant_and_unchanged_files() -> Result<(), Box<dyn Error>> {
    use crate::skills::{catalog, project, scope::Scope, session::ReplySkills};
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("app");
    let g = grant(&dir, "sample")?;
    let root = &g.canonical_path;
    let folder = project::skills_dir(root).join("demo");
    std::fs::create_dir_all(folder.join("references"))?;
    std::fs::write(
        folder.join("SKILL.md"),
        "---\nname: demo\ndescription: Check items.\n---\nCheck these items.",
    )?;
    let file = folder.join("references/input.md");
    std::fs::write(&file, "first")?;
    let mut store = default_store();
    store.grants.push(g.clone());
    save(&dir, &store)?;
    bind(&dir, request("p", Some("sample")))?;
    let conn = crate::chat_store::open_db(&dir)?;
    let scope = Scope {
        project_id: "p".into(),
        grant_id: Some("sample".into()),
    };
    let id = project::list(&conn, "p", root)?
        .into_iter()
        .next()
        .ok_or("missing")?
        .local
        .skill
        .id;
    assert!(catalog::forced_scoped(&dir, "nan", &id, Some(&scope)).is_err());
    project::approve(&conn, "p", root, &id, true)?;
    let reply = ReplySkills::build_scoped(&dir, &conn, "nan", 7, None, Some(scope.clone()));
    assert!(reply.catalog.find("demo").is_some());
    assert_eq!(
        scope.read_file(&dir, "nan", &id, "references/input.md")?,
        b"first"
    );
    use crate::skills::load_tool::GONE;
    use crate::subagents::{SkillRun, SubagentState, agents::SkillMode};
    use crate::tools::ToolsState;
    use std::sync::Arc;
    let state = SubagentState::default();
    let tools = ToolsState::default();
    let selected = || Some(vec!["sample".to_string()]);
    tools.set_conversation_scope(7, selected());
    state.set_scope(7, Some(scope.clone()));
    let child = Arc::new(reply.child(None));
    let loader = SkillRun {
        state: &state,
        tools: &tools,
        conversation_id: 7,
        realm_dir: &dir,
        profile_id: "nan",
        reply: &child,
        active: || true,
    };
    let explicit = Arc::new(reply.child(Some("demo")));
    let paired = SkillRun {
        reply: &explicit,
        ..loader
    };
    let mode = SkillMode::With("demo".into());
    let resource = r#"{"key":"demo","file":"references/input.md"}"#;
    let load = |args: &str| tauri::async_runtime::block_on(loader.load_skill(args));
    let run =
        |mode| tauri::async_runtime::block_on(paired.first_messages("system", "verify", mode));
    let initial = tauri::async_runtime::block_on(loader.first_messages(
        "system",
        "verify",
        &SkillMode::Auto,
    ))?;
    assert_eq!(initial.len(), 3);
    assert!(!initial[1].to_string().contains("Check these items."));
    assert!(load(r#"{"key":"demo"}"#).contains("Check these items."));
    assert!(load(resource).contains("first"));
    let trial = run(&mode)?;
    assert_eq!(trial.len(), 3);
    assert!(trial[1].to_string().contains("Check these items."));
    assert!(!reply.is_loaded("demo"));
    state.set_scope(
        7,
        Some(Scope {
            project_id: "other".into(),
            ..scope.clone()
        }),
    );
    assert_eq!(load(resource), GONE);
    assert!(run(&mode).is_err());
    state.set_scope(7, Some(scope.clone()));
    tools.set_conversation_scope(7, Some(Vec::new()));
    assert_eq!(load(resource), GONE);
    assert!(run(&mode).is_err());
    tools.set_conversation_scope(7, selected());
    assert!(load(resource).contains("first"));
    std::fs::write(&file, "second")?;
    assert_eq!(load(resource), GONE);
    assert!(
        scope
            .read_file(&dir, "nan", &id, "references/input.md")
            .is_err()
    );
    assert!(scope.approved(&dir, "nan").is_empty());
    std::fs::write(&file, "first")?;
    save(&dir, &default_store())?;
    assert_eq!(load(resource), GONE);
    assert!(scope.approved(&dir, "nan").is_empty());
    Ok(())
}

#[test]
fn installer_rechecks_the_current_account_and_project_in_the_transaction()
-> Result<(), Box<dyn Error>> {
    use crate::skills::{install::drafts::authorize, scope::Scope};
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?.join("app");
    std::fs::create_dir(&root)?;
    let login = |id: &str| -> Result<(), Box<dyn Error>> {
        let identity = crate::realm::Identity {
            id: id.to_owned(),
            email: None,
        };
        let (store, _) =
            crate::realm::bind_login_in(&root, "nan", &identity).map_err(|_| "login")?;
        crate::profile::save(&root, &store)?;
        Ok(())
    };
    login("first")?;
    let dir = crate::realm::active_dir_in(&root).map_err(|_| "no realm")?;
    // Application data is protected. A user workspace must be outside it.
    let first = grant(&root, "first")?;
    let protected = grant(&dir, "private")?;
    let mut store = default_store();
    store.grants = vec![first.clone(), protected];
    save(&dir, &store)?;
    assert_eq!(
        bind(&dir, request("one", Some("private"))),
        Err("folder_unavailable".into())
    );
    bind(&dir, request("one", Some("first")))?;
    let conn = crate::chat_store::open_db(&dir)?;
    let mut scope = Scope {
        project_id: "one".into(),
        grant_id: Some("first".into()),
    };
    let check = |scope: &Scope, path: &Path| authorize(&dir, &conn, scope, path);
    check(&scope, &first.canonical_path)?;
    assert_eq!(check(&scope, &root), Err("folder_unavailable".into()));
    for id in [Some("other".to_string()), None] {
        scope.grant_id = id;
        assert_eq!(
            check(&scope, &first.canonical_path),
            Err("folder_unavailable".into())
        );
    }
    scope.grant_id = Some("first".into());
    login("second")?;
    assert_eq!(check(&scope, &first.canonical_path), Err("expired".into()));
    Ok(())
}
