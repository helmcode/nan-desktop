use super::*;
use crate::profile::{HELMCODE_ID as ENTERPRISE, NAN_ID as NAN};
use tauri::async_runtime::block_on;
use tempfile::TempDir;

type Test = Result<(), Box<dyn std::error::Error>>;

pub(super) fn test_gate() -> SyncGate<'static, impl Fn() -> bool> {
    static REVISION: Mutex<u64> = Mutex::new(0);
    SyncGate {
        revision: &REVISION,
        expected: 0,
        active: || true,
    }
}

/// In-memory backend recording calls; `fail` makes every call unavailable.
#[derive(Clone, Default)]
pub(super) struct FakeRemote {
    pub(super) records: Arc<Mutex<Vec<ConversationRecord>>>,
    pub(super) deleted: Arc<Mutex<Vec<String>>>,
    pub(super) puts: Arc<Mutex<Vec<Vec<ConversationRecord>>>>,
    pub(super) put_reply: Option<&'static str>,
    pub(super) pause_put: Option<Arc<tokio::sync::Notify>>,
    pub(super) pause_list: Option<Arc<tokio::sync::Notify>>,
    pub(super) list_reply: Option<&'static str>,
    pub(super) pause_prepared: Option<Arc<tokio::sync::Notify>>,
    pub(super) oversized: Option<bool>,
    pub(super) fail: bool,
}

impl MemoryBackend for FakeRemote {
    async fn list(&self, profile: &str) -> Result<Vec<ConversationRecord>, MemoryError> {
        if self.fail {
            return Err(MemoryError::Unavailable);
        }
        if let Some(resume) = &self.pause_list {
            resume.notified().await;
        }
        if let Some(body) = self.list_reply {
            return parse_list_body(profile, body);
        }
        Ok(self
            .records
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .clone())
    }
    async fn upsert(
        &self,
        profile: &str,
        records: &[ConversationRecord],
        gate: &SyncGate<'_, impl Fn() -> bool>,
    ) -> Result<(), MemoryError> {
        if self.fail {
            return Err(MemoryError::Unavailable);
        }
        if let Some(resume) = &self.pause_prepared {
            let _body = upsert_body("device", records);
            resume.notified().await;
        }
        let first = gate
            .dispatch(async {
                let mut puts = self.puts.lock().map_err(|_| MemoryError::Unavailable)?;
                puts.push(records.to_vec());
                Ok(puts.len() == 1)
            })
            .await?;
        if first && let Some(resume) = &self.pause_put {
            resume.notified().await;
        }
        if let Some(declared) = self.oversized {
            let response = oversized_reply(declared)?;
            return check_upsert(profile, response, records.len()).await;
        }
        if let Some(body) = self.put_reply {
            let response = tauri::http::Response::new(body);
            return check_upsert(profile, response.into(), records.len()).await;
        }
        let mut stored = self.records.lock().map_err(|_| MemoryError::Unavailable)?;
        for record in records {
            stored.retain(|r| r.id != record.id);
            stored.push(record.clone());
        }
        Ok(())
    }
    async fn delete(&self, _: &str, remote_id: &str) -> Result<(), MemoryError> {
        if self.fail {
            return Err(MemoryError::Unavailable);
        }
        self.records
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .retain(|r| r.id != remote_id);
        self.deleted
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .push(remote_id.to_string());
        Ok(())
    }
}

const WITHOUT_UUID: &str = r#"{"conversations":[{"id":"chat","updated_at":"2026-01-02T00:00:00Z","messages":[
    {"role":"user","content":"one","created_at":"2026-01-01T00:00:00Z"},
    {"role":"assistant","content":"two","created_at":"2026-01-01T00:00:01Z"}
]}]}"#;

fn run(
    dir: &TempDir,
    state: &MemoryState,
    profile: &str,
    remote: &FakeRemote,
    mode: Option<MemoryMode>,
) -> Result<bool, String> {
    block_on(run_sync_in(
        state,
        profile,
        mode,
        || Ok(dir.path().to_owned()),
        |_, _| Ok(remote.clone()),
    ))
}

fn dirty_chat(dir: &TempDir, profile: &str) -> Result<i64, Box<dyn std::error::Error>> {
    let db = chat_store::open_db(dir.path())?;
    let id = chat_store::insert_conversation(&db, profile, "mine")?;
    chat_store::insert_message(&db, id, "user", "hello", None)?;
    Ok(id)
}

fn pending(dir: &TempDir, profile: &str) -> Result<usize, String> {
    let local = LocalMemory {
        dir: dir.path().to_owned(),
        device_id: "device".into(),
    };
    local
        .dirty(profile)
        .map(|rows| rows.len())
        .map_err(|e| format!("{e:?}"))
}

#[test]
fn enterprise_local_migration_imports_messages_without_uuid() -> Test {
    let dir = TempDir::new()?;
    let remote = FakeRemote {
        list_reply: Some(WITHOUT_UUID),
        ..FakeRemote::default()
    };
    assert!(run(
        &dir,
        &MemoryState::default(),
        ENTERPRISE,
        &remote,
        Some(MemoryMode::Local)
    )?);
    let db = chat_store::open_db(dir.path())?;
    let (id, owner) = chat_store::find_by_remote_id(&db, "chat")?.ok_or("missing chat")?;
    assert_eq!(owner, ENTERPRISE);
    let rows = chat_store::export_messages(&db, id)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].content, "one");
    assert_eq!(rows[1].content, "two");
    assert!(rows.iter().all(|row| !row.uuid.is_nil()));
    assert_ne!(rows[0].uuid, rows[1].uuid);
    assert!(!load_settings(dir.path())?.needs_migration(ENTERPRISE));
    assert_eq!(pending(&dir, ENTERPRISE)?, 0);
    Ok(())
}

#[test]
fn enterprise_download_matches_only_unchanged_turns() -> Test {
    let db = rusqlite::Connection::open_in_memory()?;
    chat_store::ensure_schema(&db)?;
    let pull = |profile, body: &str| {
        parse_list_body(profile, body)
            .and_then(|records| merge_records(&db, profile, &records))
            .map_err(|e| format!("{e:?}"))
    };
    assert!(!pull(NAN, WITHOUT_UUID)?);
    assert!(pull(ENTERPRISE, WITHOUT_UUID)?);
    let (id, _) = chat_store::find_by_remote_id(&db, "chat")?.ok_or("missing chat")?;
    let before = chat_store::export_messages(&db, id)?;
    let newer = WITHOUT_UUID
        .replace("01-02", "01-03")
        .replace("two", "edited");
    assert!(pull(ENTERPRISE, &newer)?);
    let after = chat_store::export_messages(&db, id)?;
    assert_eq!(after[0].uuid, before[0].uuid);
    assert_ne!(after[1].uuid, before[1].uuid);
    assert_eq!(after[1].content, "edited");
    let explicit = uuid::Uuid::new_v4();
    let mixed = newer.replace("01-03", "01-04").replace(
        r#""role":"assistant""#,
        &format!(r#""uuid":"{explicit}","role":"assistant""#),
    );
    for bad in ["bad", &uuid::Uuid::nil().to_string()] {
        assert!(!pull(
            ENTERPRISE,
            &mixed.replace(&explicit.to_string(), bad)
        )?);
    }
    assert!(pull(ENTERPRISE, &mixed)?);
    let rows = chat_store::export_messages(&db, id)?;
    assert_eq!(rows[0].uuid, before[0].uuid);
    assert_eq!(rows[1].uuid, explicit);
    Ok(())
}

#[test]
fn enterprise_accepted_only_cleans_upload_and_permits_later_delete() -> Test {
    let dir = TempDir::new()?;
    let id = dirty_chat(&dir, ENTERPRISE)?;
    let state = MemoryState::default();
    let remote = FakeRemote {
        put_reply: Some(r#"{"accepted":1}"#),
        ..FakeRemote::default()
    };
    run(&dir, &state, ENTERPRISE, &remote, None)?;
    assert!(!state.is_unavailable(ENTERPRISE));
    assert_eq!(pending(&dir, ENTERPRISE)?, 0);
    let db = chat_store::open_db(dir.path())?;
    let key = chat_store::list_sync_conversations(&db, ENTERPRISE)?
        .remove(0)
        .remote_id;
    chat_store::delete_conversation(&db, id)?;
    run(&dir, &state, ENTERPRISE, &remote, None)?;
    assert_eq!(*remote.deleted.lock().map_err(|_| "deleted")?, [key]);
    assert!(chat_store::list_tombstones(&db, ENTERPRISE)?.is_empty());
    Ok(())
}

#[test]
fn enterprise_partial_acceptance_keeps_upload_pending_and_flushes_deletes() -> Test {
    let dir = TempDir::new()?;
    let id = dirty_chat(&dir, ENTERPRISE)?;
    dirty_chat(&dir, ENTERPRISE)?;
    assert_eq!(pending(&dir, ENTERPRISE)?, 2);
    chat_store::delete_conversation(&chat_store::open_db(dir.path())?, id)?;
    let state = MemoryState::default();
    let remote = FakeRemote {
        put_reply: Some(r#"{"accepted":0}"#),
        ..FakeRemote::default()
    };
    run(&dir, &state, ENTERPRISE, &remote, None)?;
    assert!(!state.is_unavailable(ENTERPRISE));
    assert_eq!(remote.deleted.lock().map_err(|_| "deleted")?.len(), 1);
    assert_eq!(pending(&dir, ENTERPRISE)?, 1);
    assert!(load_settings(dir.path())?.needs_migration(ENTERPRISE));
    Ok(())
}

#[test]
fn local_after_preparation_prevents_dispatch() -> Test {
    use futures_util::FutureExt;
    let dir = TempDir::new()?;
    dirty_chat(&dir, NAN)?;
    let state = MemoryState::default();
    let resume = Arc::new(tokio::sync::Notify::new());
    let remote = FakeRemote {
        pause_prepared: Some(resume.clone()),
        ..FakeRemote::default()
    };
    let sync = |mode| {
        run_sync_in(
            &state,
            NAN,
            mode,
            || Ok(dir.path().to_owned()),
            |_, _| Ok(remote.clone()),
        )
    };
    block_on(async {
        let mut upload = std::pin::pin!(sync(None));
        assert!(upload.as_mut().now_or_never().is_none());
        assert!(remote.puts.lock().map_err(|_| "puts")?.is_empty());
        let mut switch = std::pin::pin!(sync(Some(MemoryMode::Local)));
        assert!(switch.as_mut().now_or_never().is_none());
        assert_eq!(load_settings(dir.path())?.mode, MemoryMode::Local);
        resume.notify_one();
        upload.await?;
        switch.await?;
        assert!(remote.puts.lock().map_err(|_| "puts")?.is_empty());
        assert_eq!(pending(&dir, NAN)?, 1);
        Ok(())
    })
}

#[test]
fn partial_upload_reports_download_and_keeps_migration_pending() -> Test {
    let dir = TempDir::new()?;
    dirty_chat(&dir, NAN)?;
    let state = MemoryState::default();
    let remote = FakeRemote {
        list_reply: Some(
            r#"[{"id":"other","updated_at":"2026-01-01T00:00:00Z","messages":[{"uuid":"16a89a40-fc07-4519-a679-3b288571c772","role":"user","content":"other"}]}]"#,
        ),
        put_reply: Some(r#"{"accepted":0,"skipped":1,"evicted":0}"#),
        ..FakeRemote::default()
    };
    let changed = run(&dir, &state, NAN, &remote, None)?;
    assert!(chat_store::find_by_remote_id(&chat_store::open_db(dir.path())?, "other")?.is_some());
    assert!(changed);
    assert_eq!(pending(&dir, NAN)?, 1);
    assert!(load_settings(dir.path())?.needs_migration(NAN));
    assert!(!run(&dir, &state, NAN, &remote, None)?);
    Ok(())
}

fn oversized_reply(declared: bool) -> Result<reqwest::Response, MemoryError> {
    let counts = r#"{"accepted":1,"skipped":0,"evicted":0}"#;
    let mut response = tauri::http::Response::builder();
    if declared {
        response = response.header("Content-Length", counts.len() + 8192);
    }
    let chunks = [counts.to_owned(), " ".repeat(4096), " ".repeat(4096)];
    let stream = futures_util::stream::iter(chunks.map(Ok::<_, std::io::Error>));
    response
        .body(reqwest::Body::wrap_stream(stream))
        .map(Into::into)
        .map_err(|_| MemoryError::Unavailable)
}

fn reject_large_reply(declared: bool) -> Test {
    let dir = TempDir::new()?;
    dirty_chat(&dir, NAN)?;
    let remote = FakeRemote {
        oversized: Some(declared),
        ..FakeRemote::default()
    };
    run(&dir, &MemoryState::default(), NAN, &remote, None)?;
    assert_eq!(pending(&dir, NAN)?, 1);
    assert!(load_settings(dir.path())?.needs_migration(NAN));
    Ok(())
}

#[test]
fn oversized_ack_with_content_length_keeps_watermark_pending() -> Test {
    reject_large_reply(true)
}

#[test]
fn oversized_chunked_ack_keeps_watermark_pending() -> Test {
    reject_large_reply(false)
}

#[test]
fn rejects_excessive_declared_length_before_reading() -> Test {
    let read = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = read.clone();
    let stream = futures_util::stream::once(async move {
        observed.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok::<_, std::io::Error>(" ".repeat(8192))
    });
    let response = tauri::http::Response::builder()
        .header("Content-Length", 8192)
        .body(reqwest::Body::wrap_stream(stream))?;
    assert_eq!(
        block_on(check_upsert(ENTERPRISE, response.into(), 1)),
        Err(MemoryError::Unavailable)
    );
    assert!(!read.load(std::sync::atomic::Ordering::SeqCst));
    Ok(())
}

#[test]
fn dispatch_holds_mode_lock_only_for_first_poll() -> Test {
    use futures_util::FutureExt;
    let revision = Mutex::new(0);
    let gate = SyncGate {
        revision: &revision,
        expected: 0,
        active: || true,
    };
    let resume = tokio::sync::Notify::new();
    block_on(async {
        let mut request = std::pin::pin!(gate.dispatch(async {
            assert!(matches!(
                revision.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
            resume.notified().await;
            Ok(())
        }));
        assert!(request.as_mut().now_or_never().is_none());
        *revision.try_lock().map_err(|_| "mode locked during I/O")? = 1;
        resume.notify_one();
        assert_eq!(request.await, Ok(()));
        Ok(())
    })
}
