use crate::{
    attachments::{AttachmentKind, AttachmentRecord},
    chat_store as store, memory, message_edit,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::tempdir;
use uuid::Uuid;

type Test = Result<(), Box<dyn std::error::Error>>;

const CHAT: &str = "def10000-1234-4abc-8123-123456789012";
const A: &str = "abc10000-1234-4abc-8123-123456789012";
const B: &str = "abc20000-1234-4abc-8123-123456789012";
const T: &str = "2026-01-02T03:04:05.000Z";
const LATER: &str = "2026-01-03T03:04:05.000Z";

fn db() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    store::ensure_schema(&conn)?;
    Ok(conn)
}

fn identity(conn: &Connection, id: i64) -> rusqlite::Result<String> {
    conn.query_row("SELECT uuid FROM messages WHERE id = ?1", [id], |r| {
        r.get(0)
    })
}

fn put(conn: &Connection) -> Result<Value, String> {
    let records =
        memory::export_records(conn, "nan", "desktop", false).map_err(|e| format!("{e:?}"))?;
    let records: Vec<_> = records
        .into_iter()
        .map(|exported| exported.record)
        .collect();
    Ok(memory::upsert_body("desktop", &records))
}

fn turn(uuid: &str) -> Value {
    json!({"uuid": uuid, "role":"assistant", "content":"same", "created_at":T})
}

fn pull(conn: &Connection, messages: Value, stamp: &str) -> Result<bool, String> {
    let body = json!({"conversations":[{"id":CHAT, "updated_at":stamp, "messages":messages}]});
    let records =
        memory::parse_list_body("nan", &body.to_string()).map_err(|e| format!("{e:?}"))?;
    memory::merge_records(conn, "nan", &records).map_err(|e| format!("{e:?}"))
}

fn file() -> AttachmentRecord {
    AttachmentRecord {
        id: "doc".into(),
        name: "note.txt".into(),
        kind: AttachmentKind::Text,
        size: 12,
        text: Some("LOCAL SECRET".into()),
        path: None,
        truncated: false,
        description: None,
        pdf_pages: None,
        vision_rejected: false,
    }
}

#[test]
fn legacy_rows_survive_reopen_and_uniqueness_is_per_conversation() -> Test {
    let dir = tempdir()?;
    let conn = Connection::open(dir.path().join(store::DB_FILE))?;
    conn.execute_batch(
        "CREATE TABLE messages (
           id INTEGER PRIMARY KEY AUTOINCREMENT, conversation_id INTEGER NOT NULL,
           role TEXT NOT NULL, content TEXT NOT NULL, model TEXT, created_at TEXT NOT NULL
         );",
    )?;
    for (id, conv) in [(7, 1), (8, 1), (9, 2)] {
        conn.execute(
            "INSERT INTO messages (id, conversation_id, role, content, created_at)
                      VALUES (?1, ?2, 'user', 'same', ?3)",
            rusqlite::params![id, conv, T],
        )?;
    }
    store::ensure_schema(&conn)?;
    let first = identity(&conn, 7)?;
    let second = identity(&conn, 8)?;
    assert_ne!(first, second);
    assert_eq!(Uuid::parse_str(&first)?.get_version_num(), 4);
    assert_eq!(Uuid::parse_str(&second)?.get_version_num(), 4);
    assert!(
        conn.execute("UPDATE messages SET uuid = ?1 WHERE id = 8", [&first])
            .is_err()
    );
    conn.execute("UPDATE messages SET uuid = ?1 WHERE id = 9", [&first])?;
    drop(conn);
    let reopened = store::open_db(dir.path())?;
    assert_eq!(identity(&reopened, 7)?, first);
    assert_eq!(identity(&reopened, 8)?, second);
    assert_eq!(identity(&reopened, 9)?, first);
    assert_eq!(store::list_messages(&reopened, 1)?[0].content, "same");
    Ok(())
}

#[test]
fn all_inserts_have_identity_and_only_complete_text_reaches_put() -> Test {
    let conn = db()?;
    let conv = store::insert_conversation(&conn, "nan", "chat")?;
    let user = store::insert_user_message(&conn, conv, "hi", &[])?;
    let doc = store::insert_user_message(&conn, conv, "read", &[file()])?;
    let image = store::insert_image_message(&conn, conv, "pic", "m", "local")?;
    let edit = store::insert_edited_image_message(&conn, conv, "edit", "m", "edited", Some(image))?;
    let stream = store::insert_in_progress_assistant(&conn, conv, Some("m"))?;
    let mut ids = std::collections::HashSet::new();
    for row in [user, doc, image, edit, stream] {
        let id = Uuid::parse_str(&identity(&conn, row)?)?;
        assert_eq!(id.get_version_num(), 4);
        assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
        assert!(ids.insert(id));
    }
    let before = identity(&conn, stream)?;
    assert_eq!(put(&conn)?["conversations"], json!([]));
    store::update_message_content(&conn, stream, "a")?;
    store::finalize_message(&conn, stream, "answer")?;
    let body = put(&conn)?;
    assert_eq!(body, put(&conn)?);
    let chat = &body["conversations"][0];
    assert!(!Uuid::parse_str(chat["id"].as_str().ok_or("id")?)?.is_nil());
    let messages = chat["messages"].as_array().ok_or("messages")?;
    assert_eq!(messages.len(), 3);
    for (msg, row, role) in [
        (&messages[0], user, "user"),
        (&messages[1], doc, "user"),
        (&messages[2], stream, "assistant"),
    ] {
        assert_eq!(msg["uuid"], identity(&conn, row)?);
        assert_eq!(msg["role"], role);
        let stamp = msg["created_at"].as_str().ok_or("timestamp")?;
        assert_eq!(stamp.len(), 24);
        assert!(stamp.ends_with('Z'));
        assert_eq!(stamp.as_bytes()[10], b'T');
    }
    assert_eq!(messages[2]["uuid"], before);
    assert_eq!(messages[1]["content"], "read\n\n[Attached file: note.txt]");
    assert!(!body.to_string().contains("LOCAL SECRET"));
    assert!(
        serde_json::to_value(store::list_messages(&conn, conv)?)?[0]
            .get("uuid")
            .is_none()
    );
    Ok(())
}

#[test]
fn edit_keeps_synced_identity_but_replaces_row_and_discards_tail() -> Test {
    let dir = tempdir()?;
    let conn = store::open_db(dir.path())?;
    let turns = json!([
        {"uuid":A, "role":"user", "content":"hi", "created_at":T},
        turn(B)
    ]);
    assert!(pull(&conn, turns, T)?);
    let (conv, _) = store::find_by_remote_id(&conn, CHAT)?.ok_or("conversation")?;
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows.len(), 2);
    let user = rows[0].id;
    assert_eq!(identity(&conn, user)?, A);
    assert_eq!(identity(&conn, rows[1].id)?, B);
    assert!(
        memory::export_records(&conn, "nan", "desktop", true)
            .map_err(|e| format!("{e:?}"))?
            .is_empty()
    );
    let edited = message_edit::replace_from(&conn, conv, user, 0, "edited", &[file()])?;
    assert_ne!(edited, user);
    assert_eq!(identity(&conn, edited)?, A);
    let again = message_edit::replace_from(&conn, conv, edited, 0, "plain", &[])?;
    assert_eq!(identity(&conn, again)?, A);
    drop(conn);
    let reopened = store::open_db(dir.path())?;
    let dirty =
        memory::export_records(&reopened, "nan", "desktop", true).map_err(|e| format!("{e:?}"))?;
    assert_eq!(dirty.len(), 1);
    let record = &dirty[0].record;
    assert_eq!(record.id, CHAT);
    assert_eq!(record.messages.len(), 1);
    let body = memory::upsert_body("desktop", std::slice::from_ref(record));
    let msg = &body["conversations"][0]["messages"][0];
    assert_eq!(msg["uuid"], A);
    assert_eq!(msg["content"], "plain");
    assert!(!body.to_string().contains(B));
    let next = store::insert_message(&reopened, conv, "assistant", "new", None)?;
    assert_ne!(identity(&reopened, next)?, B);
    Ok(())
}

#[test]
fn repeated_pull_and_newer_reorder_keep_metadata_with_the_right_uuid() -> Test {
    let conn = db()?;
    let pair = json!([turn(A), turn(B)]);
    assert!(pull(&conn, pair.clone(), T)?);
    assert!(!pull(&conn, pair, T)?);
    let (conv, _) = store::find_by_remote_id(&conn, CHAT)?.ok_or("conversation")?;
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows.len(), 2);
    store::set_message_end_reason(&conn, rows[0].id, "first")?;
    assert!(pull(&conn, json!([turn(B), turn(A)]), LATER)?);
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].end_reason, None);
    assert_eq!(rows[1].end_reason.as_deref(), Some("first"));
    store::touch_conversation(&conn, conv)?;
    let dirty =
        memory::export_records(&conn, "nan", "desktop", true).map_err(|e| format!("{e:?}"))?;
    let body = memory::upsert_body("desktop", &[dirty[0].record.clone()]);
    let msgs = &body["conversations"][0]["messages"];
    assert_eq!(msgs[0]["uuid"], B);
    assert_eq!(msgs[1]["uuid"], A);
    Ok(())
}

#[test]
fn invalid_identity_rejects_the_whole_overwrite() -> Test {
    let conn = db()?;
    assert!(pull(&conn, json!([turn(A)]), T)?);
    let before = put(&conn)?;
    let mut missing = turn(B);
    missing.as_object_mut().ok_or("object")?.remove("uuid");
    for bad in [
        missing,
        turn("bad"),
        turn(&Uuid::nil().to_string()),
        turn(B),
        turn(&B.to_uppercase()),
    ] {
        assert!(!pull(&conn, json!([turn(B), bad]), LATER)?);
        assert_eq!(put(&conn)?, before);
    }
    Ok(())
}

#[test]
fn same_identity_cannot_hide_a_remote_edit_or_keep_stale_local_data() -> Test {
    let conn = db()?;
    assert!(pull(&conn, json!([turn(A)]), T)?);
    let (conv, _) = store::find_by_remote_id(&conn, CHAT)?.ok_or("conversation")?;
    let row = store::list_messages(&conn, conv)?[0].id;
    store::set_message_end_reason(&conn, row, "first")?;
    let mut edited = turn(A);
    edited["content"] = json!("changed");
    assert!(pull(&conn, json!([edited]), LATER)?);
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].content, "changed");
    assert_eq!(rows[0].end_reason, None);
    assert_eq!(put(&conn)?["conversations"][0]["messages"][0]["uuid"], A);
    Ok(())
}

#[test]
fn legacy_download_recovers_server_ids_once_without_replacing_local_work() -> Test {
    let conn = legacy_download()?;
    let extra = store::insert_user_message(&conn, 1, "local", &[])?;
    let own = identity(&conn, extra)?;
    store::touch_conversation(&conn, 1)?;
    let stamp = store::conversation_get(&conn, 1)?
        .ok_or("local")?
        .updated_at;
    pull(&conn, json!([turn(A)]), T)?;
    assert_eq!(identity(&conn, 7)?, A);
    assert_eq!(identity(&conn, extra)?, own);
    assert_eq!(
        store::conversation_get(&conn, 1)?
            .ok_or("local")?
            .updated_at,
        stamp
    );
    assert!(!pull(&conn, json!([turn(B)]), T)?);
    assert_eq!(identity(&conn, 7)?, A);
    assert!(store::list_sync_conversations(&conn, "nan")?[0].is_dirty());
    Ok(())
}

#[test]
fn a_new_uuid_cannot_inherit_an_identical_messages_local_data() -> Test {
    let conn = db()?;
    assert!(pull(&conn, json!([turn(A)]), T)?);
    let (conv, _) = store::find_by_remote_id(&conn, CHAT)?.ok_or("conversation")?;
    let row = store::list_messages(&conn, conv)?[0].id;
    store::set_message_end_reason(&conn, row, "first")?;
    assert!(pull(&conn, json!([turn(B)]), LATER)?);
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows[0].end_reason, None);
    assert_eq!(identity(&conn, rows[0].id)?, B);
    Ok(())
}

fn legacy_download() -> rusqlite::Result<Connection> {
    legacy_at(Connection::open_in_memory()?)
}

fn legacy_at(conn: Connection) -> rusqlite::Result<Connection> {
    conn.execute_batch(
        "CREATE TABLE conversations (
           id INTEGER PRIMARY KEY, title TEXT NOT NULL, profile_id TEXT NOT NULL,
           created_at TEXT NOT NULL, updated_at TEXT NOT NULL, remote_id TEXT, synced_at TEXT
         );
         CREATE TABLE messages (
           id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL, role TEXT NOT NULL,
           content TEXT NOT NULL, model TEXT, created_at TEXT NOT NULL, media_path TEXT,
           status TEXT NOT NULL DEFAULT 'complete'
         );",
    )?;
    conn.execute(
        "INSERT INTO conversations VALUES (1, 'mine', 'nan', ?1, ?1, ?2, ?1)",
        [T, CHAT],
    )?;
    conn.execute(
        "INSERT INTO messages VALUES (7, 1, 'assistant', 'same', NULL, ?1, NULL, 'complete'),
             (8, 1, 'assistant', 'image', NULL, ?1, 'local.png', 'complete'),
             (9, 1, 'assistant', 'tail', NULL, ?1, NULL, 'complete')",
        [T],
    )?;
    store::ensure_schema(&conn)?;
    Ok(conn)
}

fn markers(conn: &Connection) -> rusqlite::Result<Vec<i64>> {
    conn.prepare("SELECT id FROM messages WHERE uuid_snapshot IS NOT NULL ORDER BY id")?
        .query_map([], |row| row.get(0))?
        .collect()
}

#[test]
fn legacy_image_and_short_snapshot_leave_no_recovery_work() -> Test {
    let conn = legacy_download()?;
    let image = identity(&conn, 8)?;
    let tail = identity(&conn, 9)?;
    assert_eq!(markers(&conn)?, [7, 9]);
    assert!(pull(&conn, json!([turn(A)]), T)?);
    assert_eq!(identity(&conn, 7)?, A);
    assert_eq!(identity(&conn, 8)?, image);
    assert_eq!(identity(&conn, 9)?, tail);
    assert!(markers(&conn)?.is_empty());
    conn.execute_batch("PRAGMA query_only = ON")?;
    assert!(!pull(&conn, json!([turn(A)]), T)?);
    Ok(())
}

#[test]
fn divergent_prefix_retires_markers_without_matching_the_suffix() -> Test {
    let conn = legacy_download()?;
    let first = identity(&conn, 7)?;
    let last = identity(&conn, 9)?;
    let mut before = turn(A);
    before["content"] = json!("different");
    let mut after = turn(B);
    after["content"] = json!("tail");
    let messages = json!([before, after]);
    assert!(!pull(&conn, messages.clone(), T)?);
    assert_eq!(identity(&conn, 7)?, first);
    assert_eq!(identity(&conn, 9)?, last);
    assert!(markers(&conn)?.is_empty());
    conn.execute_batch("PRAGMA query_only = ON")?;
    assert!(!pull(&conn, messages, T)?);
    Ok(())
}

#[test]
fn same_name_attachment_stays_only_for_the_same_revision() -> Test {
    let conn = db()?;
    let conv = store::insert_conversation(&conn, "nan", "chat")?;
    let row = store::insert_user_message(&conn, conv, "read", &[file()])?;
    conn.execute(
        "UPDATE conversations SET remote_id = ?1, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![CHAT, T, conv],
    )?;
    conn.execute(
        "UPDATE messages SET created_at = ?1 WHERE id = ?2",
        rusqlite::params![T, row],
    )?;
    let uuid = identity(&conn, row)?;
    let mut msg = json!({"uuid":uuid,"role":"user","content":"read\n\n[Attached file: note.txt]",
                         "created_at":"2026-01-02T03:04:05+00:00"});
    assert!(pull(&conn, json!([msg]), LATER)?);
    let same = store::list_messages(&conn, conv)?.remove(0);
    assert_eq!((same.id, same.sync_revision), (row, 0));
    assert!(!same.synced_document);
    assert_eq!(same.attachments[0].text.as_deref(), Some("LOCAL SECRET"));
    crate::compaction::boundary::store(&conn, conv, row)?;
    msg["created_at"] = json!(LATER);
    assert!(pull(&conn, json!([msg]), "2026-01-04T03:04:05Z")?);
    let edited = store::list_messages(&conn, conv)?.remove(0);
    assert_eq!((edited.id, edited.sync_revision), (row, 1));
    assert_eq!(identity(&conn, edited.id)?, uuid);
    assert_eq!(edited.content, msg["content"]);
    assert!(edited.attachments.is_empty());
    assert!(edited.synced_document);
    assert_eq!(crate::compaction::boundary::load(&conn, conv), None);
    let prompt =
        crate::attachments::user_content(&edited.content, &edited.attachments, &mut |_| None);
    assert!(!prompt.to_string().contains("LOCAL SECRET"));
    Ok(())
}

#[test]
fn upload_without_matching_pull_retires_markers_on_reopen() -> Test {
    let dir = tempdir()?;
    let conn = legacy_at(Connection::open(dir.path().join(store::DB_FILE))?)?;
    let extra = store::insert_user_message(&conn, 1, "local", &[])?;
    conn.execute(
        "UPDATE conversations SET updated_at = ?1 WHERE id = 1",
        [LATER],
    )?;
    assert_eq!(markers(&conn)?, [7, 9]);
    // A cleanup error must roll the watermark back with the markers.
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_cleanup BEFORE UPDATE OF uuid_snapshot ON messages
         BEGIN SELECT RAISE(ABORT, 'cleanup'); END;",
    )?;
    assert!(store::mark_synced(&conn, 1, LATER, &[], &[]).is_err());
    conn.execute_batch("DROP TRIGGER fail_cleanup")?;
    let before = store::list_sync_conversations(&conn, "nan")?.remove(0);
    assert_eq!(before.synced_at.as_deref(), Some(T));
    assert_eq!(markers(&conn)?, [7, 9]);
    let ids = [
        identity(&conn, 7)?,
        identity(&conn, 9)?,
        identity(&conn, extra)?,
    ];
    drop(conn);

    let local = memory::LocalMemory {
        dir: dir.path().to_path_buf(),
        device_id: "desktop".into(),
        replying: std::sync::Arc::new(|_| false),
    };
    let remote_dir = tempdir()?;
    let remote = memory::LocalMemory {
        dir: remote_dir.path().to_path_buf(),
        device_id: "other".into(),
        replying: std::sync::Arc::new(|_| false),
    };
    tauri::async_runtime::block_on(memory::sync_remote("nan", &local, &remote))
        .map_err(|e| format!("{e:?}"))?;
    let sent = put(&store::open_db(remote_dir.path())?)?;
    let messages = &sent["conversations"][0]["messages"];
    assert_eq!(messages[0]["uuid"], ids[0]);
    assert_eq!(messages[1]["uuid"], ids[1]);
    assert_eq!(messages[2]["uuid"], ids[2]);
    let reopened = store::open_db(dir.path())?;
    let row = store::list_sync_conversations(&reopened, "nan")?.remove(0);
    assert_eq!(row.synced_at.as_deref(), Some(LATER));
    assert!(!row.is_dirty());
    assert_eq!(
        [
            identity(&reopened, 7)?,
            identity(&reopened, 9)?,
            identity(&reopened, extra)?
        ],
        ids
    );
    assert!(markers(&reopened)?.is_empty());
    Ok(())
}

/// A conversation that was uploaded once and is older than `updated_at`.
fn synced_conv(conn: &Connection, _updated_at: &str, remote_id: &str) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO conversations
             (title, profile_id, created_at, updated_at, remote_id, synced_at)
         VALUES ('chat', 'nan', ?1, ?1, ?2, ?1)",
        rusqlite::params![T, remote_id],
    )?;
    Ok(conn.last_insert_rowid())
}

/// The uploaded mark of every row, oldest first.
fn upload_marks(conn: &Connection) -> rusqlite::Result<Vec<bool>> {
    conn.prepare("SELECT uploaded FROM messages ORDER BY id")?
        .query_map([], |row| row.get(0))?
        .collect()
}

#[test]
fn an_uploaded_prompt_drops_its_image_even_when_the_other_clock_is_ahead() -> Test {
    // The mark says the prompt left this device, so a revision from another
    // device wins even though its `created_at` (the other clock) is ahead of
    // the local upload watermark. Two clocks never decide this.
    let conn = db()?;
    let conv = synced_conv(&conn, T, CHAT)?;
    let prompt = store::insert_user_message(&conn, conv, "mine", &[])?;
    conn.execute(
        "UPDATE messages SET created_at = '2099-01-01T00:00:00.000Z', uploaded = 1 WHERE id = ?1",
        [prompt],
    )?;
    let image = store::insert_image_message(&conn, conv, "img", "m", "/img/x.png")?;
    let uuid = identity(&conn, prompt)?;
    assert!(pull(
        &conn,
        json!([{"uuid":uuid, "role":"user", "content":"theirs",
                "created_at":"2099-01-01T00:00:00.000Z"}]),
        "2099-02-01T00:00:00Z"
    )?);
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows.len(), 1, "the revised prompt replaces the turn");
    assert_eq!(rows[0].content, "theirs");
    assert!(!rows.iter().any(|row| row.id == image));
    assert_eq!(upload_marks(&conn)?, [true], "the pull's rows are uploaded");
    Ok(())
}

#[test]
fn an_unsent_prompt_keeps_its_image_even_when_the_other_clock_is_behind() -> Test {
    // The prompt never left this device (its `created_at` is far behind the
    // watermark, from a clock that runs slow). Its image exists nowhere
    // else, so it stays when the account's copy does not have the turn.
    let conn = db()?;
    let conv = synced_conv(&conn, T, CHAT)?;
    let uploaded = store::insert_user_message(&conn, conv, "hi", &[])?;
    conn.execute(
        "UPDATE messages SET uuid = ?1, created_at = ?2, uploaded = 1 WHERE id = ?3",
        rusqlite::params![A, T, uploaded],
    )?;
    let mine = store::insert_user_message(&conn, conv, "mine", &[])?;
    conn.execute(
        "UPDATE messages SET created_at = '2000-01-01T00:00:00.000Z' WHERE id = ?1",
        [mine],
    )?;
    let image = store::insert_image_message(&conn, conv, "img", "m", "/img/x.png")?;
    assert!(pull(
        &conn,
        json!([{"uuid":A, "role":"user", "content":"hi", "created_at":T}]),
        "2099-02-01T00:00:00Z"
    )?);
    let rows = store::list_messages(&conn, conv)?;
    assert!(
        rows.iter().any(|row| row.id == image),
        "the image anchored to the unsent turn stays"
    );
    assert!(
        !rows
            .iter()
            .any(|row| row.content == "mine" && row.media_path.is_none()),
        "the account's copy wins for the portable turn"
    );
    Ok(())
}

#[test]
fn a_prompt_revised_here_keeps_the_image_it_anchored_when_the_other_device_wins() -> Test {
    // Device B edited the prompt offline (same uuid, a new row that never
    // left this device) and generated an image. Device A's newer copy still
    // has the old text and wins: B's image exists only here and stays.
    let conn = db()?;
    let conv = synced_conv(&conn, T, CHAT)?;
    let prompt = store::insert_user_message(&conn, conv, "one", &[])?;
    conn.execute(
        "UPDATE messages SET uuid = ?1, created_at = ?2, uploaded = 1 WHERE id = ?3",
        rusqlite::params![A, T, prompt],
    )?;
    let edited = message_edit::replace_from(&conn, conv, prompt, 0, "mine", &[])?;
    // Older than the account's copy, so the pull may replace it.
    conn.execute(
        "UPDATE conversations SET updated_at = ?1, synced_at = ?1 WHERE id = ?2",
        rusqlite::params![T, conv],
    )?;
    let image = store::insert_image_message(&conn, conv, "img", "m", "/img/x.png")?;
    assert!(pull(
        &conn,
        json!([{"uuid":A, "role":"user", "content":"one", "created_at":T}]),
        "2099-02-01T00:00:00Z"
    )?);
    let rows = store::list_messages(&conn, conv)?;
    assert_eq!(rows[0].id, edited);
    assert_eq!(rows[0].content, "one");
    assert!(
        rows.iter().any(|row| row.id == image),
        "the image of the never uploaded revision stays"
    );
    Ok(())
}

#[test]
fn uneven_chunks_fit_exactly_without_allocating_past_the_budget() -> Test {
    let chunks = ["123456789", "0123456"];
    let stream = futures_util::stream::iter(chunks.map(Ok::<_, std::io::Error>));
    let response = tauri::http::Response::new(reqwest::Body::wrap_stream(stream));
    let bytes = tauri::async_runtime::block_on(super::sync::read_bounded(response.into(), 16))
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(bytes, b"1234567890123456");
    assert!(bytes.capacity() <= 16);
    Ok(())
}
