use super::*;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn files() -> Vec<BundleFile> {
    vec![BundleFile {
        path: "SKILL.md".into(),
        bytes:
            b"---\nname: original\ndescription: Report\ndisable-model-invocation: true\n---\nWrite."
                .to_vec(),
    }]
}

#[test]
fn drafts_reject_unknown_content_and_never_serialize_paths_or_raw_resources() -> Test {
    let drafts = Registry::default();
    let dir = tempfile::tempdir()?;
    let mut invalid = files();
    invalid.push(BundleFile {
        path: "../note.md".into(),
        bytes: Vec::new(),
    });
    assert!(drafts.prepare(dir.path(), 0, invalid, None).is_err());
    let mut bundle = files();
    bundle.push(BundleFile {
        path: "references/report.md".into(),
        bytes: b"private reference".to_vec(),
    });
    let review = drafts
        .prepare(dir.path(), 0, bundle, None)
        .map_err(|e| e.to_string())?;
    assert!(!review.connected);
    assert_eq!(review.files.len(), 2);
    assert_eq!(review.instructions, "Write.");
    let serialized = serde_json::to_string(&review)?;
    assert!(!serialized.contains("private reference"));
    assert!(!serialized.contains(dir.path().to_str().ok_or("invalid path")?));
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn drafts_bind_to_one_realm_and_one_confirmation_but_survive_conflicts() -> Test {
    let registry = Registry::default();
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let draft = registry
        .prepare(dir.path(), 0, files(), None)
        .map_err(|e| e.to_string())?;
    let id = &draft.draft_id;
    assert_eq!(
        registry.consume(other.path(), id, None, |_| Ok(())),
        Err("expired".into())
    );
    assert_eq!(
        registry.consume(dir.path(), id, None, |_| Err::<(), _>(
            "conflict:abc".into()
        )),
        Err("conflict:abc".into())
    );
    assert_eq!(registry.consume(dir.path(), id, None, Ok)?, files());
    assert_eq!(
        registry.consume(dir.path(), id, None, Ok),
        Err("expired".into())
    );
    Ok(())
}

#[test]
fn stale_imports_are_never_confirmed() -> Test {
    let registry = Registry::default();
    let dir = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    let origin = Origin::Folder(source.path().to_path_buf());
    std::fs::write(source.path().join("SKILL.md"), &files()[0].bytes)?;
    let draft = registry
        .prepare(dir.path(), 0, files(), Some(origin))
        .map_err(|e| e.to_string())?;
    std::fs::write(source.path().join("SKILL.md"), "changed")?;
    assert_eq!(
        registry.consume(dir.path(), &draft.draft_id, None, Ok),
        Err("stale".into())
    );
    Ok(())
}

#[test]
fn drafts_are_bounded_expire_cancel_and_do_not_survive_account_changes() -> Test {
    let registry = Registry::default();
    let dir = tempfile::tempdir()?;
    let prepare = || {
        registry
            .prepare(dir.path(), 0, files(), None)
            .map_err(|e| e.to_string())
    };
    let first = prepare()?;
    for _ in 0..MAX_DRAFTS {
        prepare()?;
    }
    assert_eq!(
        registry.consume(dir.path(), &first.draft_id, None, Ok),
        Err("expired".into())
    );
    let expiring = prepare()?;
    registry
        .lock()
        .drafts
        .get_mut(&expiring.draft_id)
        .ok_or("draft missing")?
        .created -= TTL;
    assert_eq!(
        registry.consume(dir.path(), &expiring.draft_id, None, Ok),
        Err("expired".into())
    );
    let cancelled = prepare()?;
    registry.discard(dir.path(), &cancelled.draft_id);
    assert_eq!(
        registry.consume(dir.path(), &cancelled.draft_id, None, Ok),
        Err("expired".into())
    );
    let abandoned = prepare()?;
    registry.clear();
    assert_eq!(
        registry.consume(dir.path(), &abandoned.draft_id, None, Ok),
        Err("expired".into())
    );
    assert!(prepare().is_err());
    Ok(())
}

#[test]
fn confirm_cannot_silently_switch_to_global_when_project_fields_are_invalid() {
    for invalid in [
        r#"{"draft_id":"a","connected":true}"#,
        r#"{"draft_id":"a","connected":true,"project_id":"p"}"#,
    ] {
        assert!(serde_json::from_str::<Confirm>(invalid).is_err());
    }
    assert!(
        serde_json::from_str::<Confirm>(r#"{"draft_id":"a","connected":true,"project":null}"#)
            .is_ok()
    );
}
