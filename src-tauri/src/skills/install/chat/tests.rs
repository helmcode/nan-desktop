use super::*;
use crate::{chat_store, tools::grants};
use std::error::Error;
use std::io::Write;

const TEXT: &str = "---\nname: report\ndescription: Report\ndisable-model-invocation: true\n---\nReview the report.";
type Test = Result<(), Box<dyn Error>>;

struct Fixture {
    _tmp: tempfile::TempDir,
    owner: Owner,
    root: PathBuf,
    registry: Registry,
    tools: ToolsState,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?.join("work");
        let dir = tmp.path().join("realm");
        std::fs::create_dir(&root)?;
        let conn = chat_store::open_db(&dir)?;
        let conversation_id = chat_store::insert_conversation(&conn, "nan", "chat")?;
        let message_id =
            chat_store::insert_message(&conn, conversation_id, "assistant", "result", None)?;
        let owner = Owner {
            dir: dir.clone(),
            profile: "nan".into(),
            conversation_id,
            message_id,
        };
        let mut grants = grants::default_store();
        grants.add_grant("g".into(), "nan", root.clone(), "t".into())?;
        grants::save(&dir, &grants)?;
        let tools = ToolsState::default();
        tools.set_conversation_scope(conversation_id, Some(vec!["g".into()]));
        Ok(Self {
            _tmp: tmp,
            owner,
            root,
            registry: Registry::default(),
            tools,
        })
    }

    fn remember(&self, manifest: &str, resources: &[&str]) {
        let path = self.root.join(manifest);
        let mut writes = crate::tools::written_file(&path);
        for resource in resources {
            writes.extend(crate::tools::written_file(&self.root.join(resource)));
        }
        let artifacts = vec![Artifact {
            kind: ArtifactKind::File,
            path: path.display().to_string(),
        }];
        Turn {
            owner: self.owner.clone(),
            generation: 0,
            artifacts,
            writes,
        }
        .record(&self.registry, &self.tools);
    }

    fn candidates(&self) -> Vec<Card> {
        self.registry
            .cards(&self.tools, &self.owner.dir, self.owner.conversation_id)
    }
}

#[test]
fn manifest_is_checked_after_all_direct_writes_and_binds_the_exact_origin() -> Test {
    let f = Fixture::new()?;
    std::fs::write(f.root.join("SKILL.md"), TEXT)?;
    std::fs::create_dir(f.root.join("references"))?;
    let resources = [
        "references/a.txt",
        "references/b.txt",
        "references/c.txt",
        "references/d.txt",
    ];
    for path in &resources {
        std::fs::write(f.root.join(path), "data")?;
    }
    std::fs::write(f.root.join("private.md"), "not a resource")?;
    f.remember("SKILL.md", &resources);
    let cards = f.candidates();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].resources.len(), 5);
    assert!(cards[0].resources.contains(&cards[0].path));
    let proof = f
        .registry
        .find(
            &f.owner.dir,
            f.owner.conversation_id,
            f.owner.message_id,
            &cards[0].path,
        )
        .ok_or("missing proof")?;
    assert_eq!(proof.read(&f.tools).ok_or("missing bytes")?.len(), 5);
    let offered = |message| {
        let (dir, chat) = (&f.owner.dir, f.owner.conversation_id);
        f.registry
            .offered(&f.tools, dir, chat, message, &cards[0].path)
    };
    assert_eq!(
        offered(f.owner.message_id).map(|files| files.len()),
        Some(5)
    );
    assert!(offered(f.owner.message_id + 1).is_none());
    assert!(
        f.registry
            .find(
                &f.owner.dir,
                f.owner.conversation_id + 1,
                f.owner.message_id,
                &cards[0].path
            )
            .is_none()
    );
    assert!(
        f.registry
            .find(
                &f.owner.dir,
                f.owner.conversation_id,
                f.owner.message_id + 1,
                &cards[0].path
            )
            .is_none()
    );
    assert!(
        f.registry
            .find(
                &f.root,
                f.owner.conversation_id,
                f.owner.message_id,
                &cards[0].path
            )
            .is_none()
    );
    assert!(
        f.registry
            .find(
                &f.owner.dir,
                f.owner.conversation_id,
                f.owner.message_id,
                "/other/path"
            )
            .is_none()
    );
    std::fs::write(f.root.join("references/c.txt"), "edit")?;
    assert!(proof.read(&f.tools).is_none());
    Ok(())
}

#[test]
fn reject_ambiguous_prior_resources_and_accept_only_the_same_authenticated_draft() -> Test {
    let mut f = Fixture::new()?;
    std::fs::create_dir(f.root.join("references"))?;
    std::fs::write(f.root.join("references/guide.md"), "guide")?;
    std::fs::write(f.root.join("SKILL.md"), TEXT)?;
    f.remember("SKILL.md", &[]);
    assert!(f.candidates().is_empty());
    f.remember("SKILL.md", &["references/guide.md"]);
    assert_eq!(f.candidates().len(), 1);
    let conn = chat_store::open_db(&f.owner.dir)?;
    f.owner.message_id =
        chat_store::insert_message(&conn, f.owner.conversation_id, "assistant", "second", None)?;
    std::fs::write(f.root.join("SKILL.md"), format!("{TEXT} revised"))?;
    f.remember("SKILL.md", &[]);
    let cards = f.candidates();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].message_id, f.owner.message_id);
    assert_eq!(cards[0].resources.len(), 2);
    std::fs::write(
        f.root.join("SKILL.md"),
        TEXT.replace("name: report", "name: other"),
    )?;
    f.remember("SKILL.md", &[]);
    assert!(f.candidates().is_empty());
    Ok(())
}

#[test]
fn revoked_scope_deleted_chat_or_session_reset_prevent_use() -> Test {
    let f = Fixture::new()?;
    std::fs::write(f.root.join("SKILL.md"), TEXT)?;
    f.remember("SKILL.md", &[]);
    assert_eq!(f.candidates().len(), 1);
    f.tools
        .set_conversation_scope(f.owner.conversation_id, Some(vec![]));
    assert!(f.candidates().is_empty());
    f.tools
        .set_conversation_scope(f.owner.conversation_id, Some(vec!["g".into()]));
    assert_eq!(f.candidates().len(), 1);
    let conn = chat_store::open_db(&f.owner.dir)?;
    chat_store::delete_conversation(&conn, f.owner.conversation_id)?;
    assert!(f.candidates().is_empty());
    f.registry.clear();
    assert!(f.registry.lock().chats.is_empty());
    Ok(())
}

#[test]
fn only_valid_skill_archives_become_cards() -> Test {
    let f = Fixture::new()?;
    std::fs::write(f.root.join("fake.skill"), TEXT)?;
    f.remember("fake.skill", &[]);
    for (name, entry) in [
        ("plain.zip", "readme.txt"),
        ("a.skill", "report/SKILL.md"),
        ("b.zip", "SKILL.md"),
    ] {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(f.root.join(name))?);
        zip.start_file(entry, zip::write::SimpleFileOptions::default())?;
        zip.write_all(TEXT.as_bytes())?;
        zip.finish()?;
        f.remember(name, &[]);
    }
    assert_eq!(f.candidates().len(), 2);
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_resources_never_grant_a_skill_action() -> Test {
    let f = Fixture::new()?;
    std::fs::write(f.root.join("SKILL.md"), TEXT)?;
    std::fs::create_dir(f.root.join("references"))?;
    std::os::unix::fs::symlink(f.root.join("SKILL.md"), f.root.join("references/read.md"))?;
    f.remember("SKILL.md", &["references/read.md"]);
    assert!(f.candidates().is_empty());
    Ok(())
}

#[test]
fn confirmation_rechecks_the_chat_and_the_bytes_after_review() -> Test {
    let f = Fixture::new()?;
    std::fs::write(f.root.join("SKILL.md"), TEXT)?;
    f.remember("SKILL.md", &[]);
    let path = f.candidates()[0].path.clone();
    let proof = f
        .registry
        .find(
            &f.owner.dir,
            f.owner.conversation_id,
            f.owner.message_id,
            &path,
        )
        .ok_or("missing proof")?;
    let files = proof.read(&f.tools).ok_or("missing bytes")?;
    let draft = f
        .registry
        .prepare(
            &f.owner.dir,
            0,
            files,
            Some(super::super::Origin::Chat(proof)),
        )
        .map_err(|e| e.to_string())?;
    assert!(!draft.connected);
    let save = |chat| f.registry.consume(&f.owner.dir, &draft.draft_id, chat, Ok);
    assert!(save(None).is_err());
    assert!(save(Some((&f.tools, f.owner.conversation_id + 1))).is_err());
    std::fs::write(f.root.join("SKILL.md"), "changed")?;
    assert_eq!(
        save(Some((&f.tools, f.owner.conversation_id))),
        Err("stale".into())
    );
    Ok(())
}

#[test]
fn distilled_forms_are_bound_to_the_source_chat() -> Test {
    let f = Fixture::new()?;
    let draft = f
        .registry
        .prepare(
            &f.owner.dir,
            0,
            vec![BundleFile {
                path: SKILL_MD.into(),
                bytes: TEXT.as_bytes().into(),
            }],
            Some(super::super::Origin::FormChat(f.owner.conversation_id)),
        )
        .map_err(|e| e.to_string())?;
    let save = |id| {
        f.registry
            .consume(&f.owner.dir, &draft.draft_id, Some((&f.tools, id)), Ok)
    };
    assert!(save(f.owner.conversation_id + 1).is_err());
    let conn = chat_store::open_db(&f.owner.dir)?;
    chat_store::delete_conversation(&conn, f.owner.conversation_id)?;
    assert_eq!(save(f.owner.conversation_id), Err("stale".into()));
    Ok(())
}
