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

/// One pull: the cursor sent (`None` = from the beginning) and whether the
/// account's tombstones were asked for.
pub(super) type PullCall = (Option<String>, bool);

/// In-memory backend recording calls; `fail` makes every call unavailable.
#[derive(Clone, Default)]
pub(super) struct FakeRemote {
    pub(super) records: Arc<Mutex<Vec<ConversationRecord>>>,
    pub(super) deleted: Arc<Mutex<Vec<String>>>,
    pub(super) puts: Arc<Mutex<Vec<Vec<ConversationRecord>>>>,
    /// Scripted pages, served in order before the stored records.
    pub(super) pages: Arc<Mutex<std::collections::VecDeque<RemotePage>>>,
    /// What the account answers as deleted (on `deleted=1` pulls and on a
    /// PUT that carries those ids).
    pub(super) tombstones: Arc<Mutex<Vec<String>>>,
    pub(super) lists: Arc<Mutex<Vec<PullCall>>>,
    pub(super) put_reply: Option<&'static str>,
    /// Real serialized size of each PUT body attempted.
    pub(super) put_bodies: Arc<Mutex<Vec<usize>>>,
    /// Answer for each PUT in order (`None` = the normal success); a missing
    /// entry is a success too.
    pub(super) put_script: Arc<Mutex<std::collections::VecDeque<Option<MemoryError>>>>,
    /// Answer for each DELETE in order.
    pub(super) delete_script: Arc<Mutex<std::collections::VecDeque<Option<MemoryError>>>>,
    pub(super) pause_put: Option<Arc<tokio::sync::Notify>>,
    pub(super) pause_list: Option<Arc<tokio::sync::Notify>>,
    pub(super) list_reply: Option<&'static str>,
    pub(super) list_response: Option<Arc<Mutex<Option<reqwest::Response>>>>,
    pub(super) pause_prepared: Option<Arc<tokio::sync::Notify>>,
    pub(super) pause_delete: Option<Arc<tokio::sync::Notify>>,
    pub(super) oversized: Option<bool>,
    pub(super) fail: bool,
    /// Runs inside `upsert`, after the batch is recorded and before the
    /// reply: how a test changes the world (a mode change, a realm switch)
    /// while a request is in flight.
    pub(super) during_put: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl MemoryBackend for FakeRemote {
    async fn list_page(
        &self,
        profile: &str,
        cursor: Option<&str>,
        deleted: bool,
    ) -> Result<RemotePage, MemoryError> {
        if self.fail {
            return Err(MemoryError::Unavailable);
        }
        self.lists
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .push((cursor.map(str::to_string), deleted));
        if let Some(resume) = &self.pause_list {
            resume.notified().await;
        }
        if let Some(page) = self
            .pages
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .pop_front()
        {
            return Ok(page);
        }
        if let Some(body) = self.list_reply {
            return super::parse_list_page(profile, body);
        }
        if let Some(reply) = &self.list_response {
            let response = reply
                .lock()
                .map_err(|_| MemoryError::Unavailable)?
                .take()
                .ok_or(MemoryError::Unavailable)?;
            return read_list_page(profile, response).await;
        }
        let mut page = RemotePage::single(
            self.records
                .lock()
                .map_err(|_| MemoryError::Unavailable)?
                .clone(),
        );
        if deleted {
            page.deleted = self
                .tombstones
                .lock()
                .map_err(|_| MemoryError::Unavailable)?
                .clone();
        }
        Ok(page)
    }
    async fn upsert(
        &self,
        profile: &str,
        records: &[ConversationRecord],
        gate: &SyncGate<'_, impl Fn() -> bool>,
    ) -> Result<Vec<String>, MemoryError> {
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
        self.put_bodies
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .push(upsert_body("device", records).to_string().len());
        if let Some(hook) = &self.during_put {
            hook();
        }
        if let Some(err) = self
            .put_script
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .pop_front()
            .flatten()
        {
            return Err(err);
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
        let refused: Vec<String> = self
            .tombstones
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .clone();
        for record in records {
            if refused.contains(&record.id) {
                continue;
            }
            stored.retain(|r| r.id != record.id);
            stored.push(record.clone());
        }
        Ok(refused
            .into_iter()
            .filter(|id| records.iter().any(|r| &r.id == id))
            .collect())
    }
    async fn delete(
        &self,
        _: &str,
        remote_id: &str,
        gate: &SyncGate<'_, impl Fn() -> bool>,
    ) -> Result<(), MemoryError> {
        if self.fail {
            return Err(MemoryError::Unavailable);
        }
        if let Some(resume) = &self.pause_delete {
            resume.notified().await;
        }
        if let Some(err) = self
            .delete_script
            .lock()
            .map_err(|_| MemoryError::Unavailable)?
            .pop_front()
            .flatten()
        {
            return Err(err);
        }
        gate.dispatch(async {
            self.deleted
                .lock()
                .map_err(|_| MemoryError::Unavailable)?
                .push(remote_id.to_string());
            self.records
                .lock()
                .map_err(|_| MemoryError::Unavailable)?
                .retain(|r| r.id != remote_id);
            Ok(())
        })
        .await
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
        replying: std::sync::Arc::new(|_| false),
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
fn local_after_delete_preparation_keeps_tombstone_without_dispatch() -> Test {
    use futures_util::FutureExt;
    let dir = TempDir::new()?;
    let id = dirty_chat(&dir, NAN)?;
    assert_eq!(pending(&dir, NAN)?, 1);
    let db = chat_store::open_db(dir.path())?;
    chat_store::delete_conversation(&db, id)?;
    let pending_ids = chat_store::list_tombstones(&db, NAN)?;
    assert_eq!(pending_ids.len(), 1);
    let state = MemoryState::default();
    let resume = Arc::new(tokio::sync::Notify::new());
    let remote = FakeRemote {
        pause_delete: Some(resume.clone()),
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
        let mut flush = std::pin::pin!(sync(None));
        assert!(flush.as_mut().now_or_never().is_none());
        let mut switch = std::pin::pin!(sync(Some(MemoryMode::Local)));
        assert!(switch.as_mut().now_or_never().is_none());
        assert_eq!(load_settings(dir.path())?.mode, MemoryMode::Local);
        resume.notify_one();
        flush.await?;
        switch.await?;
        assert!(remote.deleted.lock().map_err(|_| "deleted")?.is_empty());
        assert_eq!(chat_store::list_tombstones(&db, NAN)?, pending_ids);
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
    let padding = 8192;
    let mut response = tauri::http::Response::builder();
    if declared {
        // One byte over the 16 KiB acknowledgement limit.
        response = response.header("Content-Length", counts.len() + 2 * padding);
    }
    let chunks = [counts.to_owned(), " ".repeat(padding), " ".repeat(padding)];
    let stream = futures_util::stream::iter(chunks.map(Ok::<_, std::io::Error>));
    response
        .body(reqwest::Body::wrap_stream(stream))
        .map(Into::into)
        .map_err(|_| MemoryError::Unavailable)
}

const HISTORY: &str = r#"[{"id":"download","updated_at":"2026-01-01T00:00:00Z","messages":[{"uuid":"16a89a40-fc07-4519-a679-3b288571c772","role":"user","content":"downloaded"}]}]"#;

#[test]
fn returning_to_local_during_remote_download_migrates_again() -> Test {
    use futures_util::FutureExt;

    let dir = TempDir::new()?;
    let state = MemoryState::default();
    let local = Some(MemoryMode::Local);
    assert!(!run(&dir, &state, NAN, &FakeRemote::default(), local)?);
    assert!(!load_settings(dir.path())?.needs_migration(NAN));

    let resume = Arc::new(tokio::sync::Notify::new());
    let remote = FakeRemote {
        list_reply: Some(HISTORY),
        ..FakeRemote::default()
    };
    let resolve = || Ok(dir.path().to_owned());
    block_on(async {
        let mut download = std::pin::pin!(run_sync_in(
            &state,
            NAN,
            Some(MemoryMode::Remote),
            resolve,
            |_, _| Ok(FakeRemote {
                pause_list: Some(resume.clone()),
                ..remote.clone()
            }),
        ));
        assert!(download.as_mut().now_or_never().is_none());
        assert_eq!(load_settings(dir.path())?.mode, MemoryMode::Remote);
        let mut switch = std::pin::pin!(run_sync_in(&state, NAN, local, resolve, |_, _| {
            Ok(remote.clone())
        }));
        assert!(switch.as_mut().now_or_never().is_none());
        assert_eq!(load_settings(dir.path())?.mode, MemoryMode::Local);
        resume.notify_one();
        assert!(!download.await?);
        assert!(switch.await?);
        Ok::<(), String>(())
    })?;
    let db = chat_store::open_db(dir.path())?;
    assert!(chat_store::find_by_remote_id(&db, "download")?.is_some());
    assert!(!load_settings(dir.path())?.needs_migration(NAN));
    let offline = FakeRemote {
        fail: true,
        ..FakeRemote::default()
    };
    assert!(!run(&dir, &state, NAN, &offline, local)?);
    assert!(!state.is_unavailable(NAN));
    Ok(())
}

fn reject_large_history(profile: &str, response: reqwest::Response) -> Test {
    let dir = TempDir::new()?;
    let id = dirty_chat(&dir, profile)?;
    let db = chat_store::open_db(dir.path())?;
    let before = chat_store::export_messages(&db, id)?;
    let remote = FakeRemote {
        list_response: Some(Arc::new(Mutex::new(Some(response)))),
        ..FakeRemote::default()
    };
    let state = MemoryState::default();
    assert!(!run(
        &dir,
        &state,
        profile,
        &remote,
        Some(MemoryMode::Local)
    )?);
    assert!(state.is_unavailable(profile));
    assert!(load_settings(dir.path())?.needs_migration(profile));
    assert_eq!(chat_store::export_messages(&db, id)?, before);
    assert!(chat_store::find_by_remote_id(&db, "download")?.is_none());
    Ok(())
}

#[test]
fn excessive_history_length_keeps_migration_pending_without_reading() -> Test {
    use std::sync::atomic::{AtomicBool, Ordering};
    for (profile, mib) in [(ENTERPRISE, 512), (NAN, 64)] {
        let read = Arc::new(AtomicBool::new(false));
        let observed = read.clone();
        let stream = futures_util::stream::once(async move {
            observed.store(true, Ordering::SeqCst);
            Ok::<_, std::io::Error>(HISTORY)
        });
        let response = tauri::http::Response::builder()
            .header("Content-Length", mib * 1024 * 1024 + 1)
            .body(reqwest::Body::wrap_stream(stream))?;
        reject_large_history(profile, response.into())?;
        assert!(!read.load(Ordering::SeqCst));
    }
    Ok(())
}

#[test]
fn chunked_history_over_budget_keeps_migration_pending() -> Test {
    let chunks =
        std::iter::once(HISTORY.to_owned()).chain((0..64).map(|_| " ".repeat(1024 * 1024)));
    let stream = futures_util::stream::iter(chunks.map(Ok::<_, std::io::Error>));
    let response = tauri::http::Response::new(reqwest::Body::wrap_stream(stream));
    reject_large_history(NAN, response.into())
}

#[test]
fn history_rejects_repeated_uuid_fields_and_explicit_null() -> Test {
    for profile in [NAN, ENTERPRISE] {
        for replacement in [r#""uuid":null,"uuid":"#, r#""uuid":null,"ignored":"#] {
            let body = HISTORY.replace(r#""uuid":"#, replacement);
            let records = parse_list_body(profile, &body).map_err(|e| format!("{e:?}"))?;
            assert!(records.is_empty());
        }
    }
    Ok(())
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
fn a_put_reply_may_refuse_every_conversation_of_the_batch() -> Test {
    // A full batch (200) of tombstoned ids makes the reply bigger than the
    // old 4 KiB acknowledgement limit; it must still be read and applied.
    let records: Vec<ConversationRecord> = (0..MAX_BATCH_CONVERSATIONS)
        .map(|n| ConversationRecord {
            id: format!("0b8e9f1c-1234-4abc-9def-{n:012}"),
            title: String::new(),
            created_at: String::new(),
            updated_at: "2026-10-01T00:00:00Z".into(),
            device_id: None,
            messages: Vec::new(),
            generated: std::collections::HashSet::new(),
            compaction: Default::default(),
        })
        .collect();
    let refused: Vec<String> = records.iter().map(|record| record.id.clone()).collect();
    let body = serde_json::json!({
        "accepted": 0,
        "skipped": refused.len(),
        "evicted": 0,
        "deleted": refused.clone(),
    })
    .to_string();
    assert!(
        body.len() > 4 * 1024,
        "the reply is over the old bound: {} bytes",
        body.len()
    );
    let response = tauri::http::Response::new(body);
    assert_eq!(
        block_on(check_upsert(NAN, response.into(), records.len())),
        Ok(refused)
    );
    Ok(())
}

#[test]
fn a_partly_refused_batch_acknowledges_the_rest() {
    // The account writes the conversations that are not tombstoned and
    // lists the refused ones: the counters must add up to the batch.
    let response =
        tauri::http::Response::new(r#"{"accepted":1,"skipped":2,"evicted":0,"deleted":["b","c"]}"#);
    assert_eq!(
        block_on(check_upsert(NAN, response.into(), 3)),
        Ok(vec!["b".to_string(), "c".to_string()])
    );
    for bad in [
        // The refused ids were counted as accepted too.
        r#"{"accepted":2,"skipped":2,"evicted":0,"deleted":["b","c"]}"#,
        // A refusal the counters do not know about.
        r#"{"accepted":1,"skipped":0,"evicted":0,"deleted":["b","c"]}"#,
        // An eviction is not a deletion.
        r#"{"accepted":1,"skipped":2,"evicted":1,"deleted":["b","c"]}"#,
    ] {
        let response = tauri::http::Response::new(bad);
        assert_eq!(
            block_on(check_upsert(NAN, response.into(), 3)),
            Err(MemoryError::Incomplete),
            "{bad}"
        );
    }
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
        Ok::<_, std::io::Error>(" ".repeat(20_000))
    });
    let response = tauri::http::Response::builder()
        .header("Content-Length", 20_000)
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
