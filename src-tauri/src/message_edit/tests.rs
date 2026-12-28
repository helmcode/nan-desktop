use super::*;
use crate::attachments::{AttachmentKind, AttachmentRecord, MAX_TOTAL_DOC_CHARS};
use crate::chat_store::{Artifact, ArtifactKind, MessageRecord};
use tempfile::TempDir;

fn db() -> (TempDir, Connection, i64) {
    let dir = TempDir::new().expect("tempdir");
    let conn = chat_store::open_db(dir.path()).expect("db");
    let conv = chat_store::insert_conversation(&conn, "nan", "title").expect("conversation");
    (dir, conn, conv)
}

fn record(id: &str, kind: AttachmentKind, size: u64, text: Option<&str>) -> AttachmentRecord {
    AttachmentRecord {
        id: id.to_string(),
        kind,
        name: format!("{id}.bin"),
        size,
        path: None,
        text: text.map(str::to_string),
        truncated: false,
        description: None,
        pdf_pages: None,
        vision_rejected: false,
    }
}

fn user(conn: &Connection, conv: i64, content: &str) -> i64 {
    chat_store::insert_message(conn, conv, "user", content, None).expect("user row")
}

fn reply(conn: &Connection, conv: i64, content: &str) -> i64 {
    chat_store::insert_message(conn, conv, "assistant", content, Some("model")).expect("reply row")
}

fn edit(message_id: i64, keep: &[&str]) -> EditInput {
    EditInput {
        message_id,
        revision: 0,
        keep_attachments: keep.iter().map(|id| id.to_string()).collect(),
    }
}

fn contents(conn: &Connection, conv: i64) -> Vec<String> {
    chat_store::list_messages(conn, conv)
        .expect("list")
        .into_iter()
        .map(|row| row.content)
        .collect()
}

fn ids(records: &[AttachmentRecord]) -> Vec<&str> {
    records.iter().map(|r| r.id.as_str()).collect()
}

fn updated_at(conn: &Connection, conv: i64) -> String {
    conn.query_row(
        "SELECT updated_at FROM conversations WHERE id = ?1",
        [conv],
        |row| row.get(0),
    )
    .expect("updated_at")
}

fn synced_at(conn: &Connection, conv: i64) -> Option<String> {
    conn.query_row(
        "SELECT synced_at FROM conversations WHERE id = ?1",
        [conv],
        |row| row.get(0),
    )
    .expect("synced_at")
}

/// Memory sync writing `records` over the conversation as a remote copy
/// stamped `remote_updated_at`, after a snapshot that saw `seen` as the
/// local `updated_at`.
fn write_remote(
    conn: &Connection,
    conv: i64,
    seen: &str,
    remote_updated_at: &str,
    records: &[MessageRecord],
) {
    chat_store::write_remote_conversation(
        conn,
        Some((conv, seen)),
        "nan",
        "remote-1",
        "title",
        "2026-01-01T00:00:00.000Z",
        remote_updated_at,
        records,
        &|_| false,
    )
    .expect("remote write");
}

// ---- replace_from ---------------------------------------------------------

#[test]
fn replace_from_drops_the_message_and_everything_after_it() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    user(&conn, conv, "u1");
    reply(&conn, conv, "r1");
    let target = user(&conn, conv, "u2");
    reply(&conn, conv, "r2");
    user(&conn, conv, "u3");

    let row = replace_from(&conn, conv, target, 0, "fixed", &[])?;

    assert_eq!(contents(&conn, conv), vec!["u1", "r1", "fixed"]);
    let rows = chat_store::list_messages(&conn, conv).expect("list");
    let last = rows.last().expect("row");
    assert_eq!(last.id, row);
    assert_eq!(last.role, "user");
    Ok(())
}

#[test]
fn replace_from_leaves_other_conversations_alone() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    let other = chat_store::insert_conversation(&conn, "nan", "other").expect("other");
    let target = user(&conn, conv, "u1");
    user(&conn, other, "o1");
    reply(&conn, other, "o2");

    replace_from(&conn, conv, target, 0, "fixed", &[])?;

    assert_eq!(contents(&conn, other), vec!["o1", "o2"]);
    Ok(())
}

#[test]
fn replace_from_stores_the_attachments_on_the_new_row() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    let records = vec![record("a", AttachmentKind::Text, 3, Some("abc"))];

    replace_from(&conn, conv, target, 0, "", &records)?;

    let rows = chat_store::list_messages(&conn, conv).expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].attachments, records);
    Ok(())
}

#[test]
fn replace_from_marks_the_conversation_changed_for_memory_sync() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    conn.execute(
        "UPDATE conversations SET updated_at = '2000-01-01T00:00:00.000Z', synced_at = '2000-01-01T00:00:00.000Z' WHERE id = ?1",
        [conv],
    )
    .expect("old timestamps");

    replace_from(&conn, conv, target, 0, "fixed", &[])?;

    assert!(updated_at(&conn, conv).as_str() > "2000-01-01T00:00:00.000Z");
    Ok(())
}

#[test]
fn an_edit_is_changed_for_memory_sync_even_when_the_server_clock_is_ahead() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    let ahead = "2099-01-01T00:00:00.000Z";
    conn.execute(
        "UPDATE conversations SET updated_at = ?1, synced_at = ?1 WHERE id = ?2",
        rusqlite::params![ahead, conv],
    )
    .expect("timestamps ahead");

    replace_from(&conn, conv, target, 0, "fixed", &[])?;

    let synced = synced_at(&conn, conv).expect("synced_at");
    assert!(updated_at(&conn, conv) > synced);
    Ok(())
}

#[test]
fn touching_a_conversation_moves_it_past_its_previous_timestamps() {
    let (_dir, conn, conv) = db();
    conn.execute(
        "UPDATE conversations SET updated_at = '2099-01-01T00:00:00.000Z', synced_at = '2099-01-02T00:00:00.000Z' WHERE id = ?1",
        [conv],
    )
    .expect("timestamps ahead");

    chat_store::touch_conversation(&conn, conv).expect("touched");
    let first = updated_at(&conn, conv);
    chat_store::touch_conversation(&conn, conv).expect("touched again");

    assert!(first.as_str() > "2099-01-02T00:00:00.000Z", "{first}");
    assert!(updated_at(&conn, conv) > first);
}

#[test]
fn a_sync_snapshot_taken_before_an_edit_does_not_overwrite_it()
-> Result<(), Box<dyn std::error::Error>> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    reply(&conn, conv, "r1");
    conn.execute(
        "UPDATE conversations SET updated_at = '2026-01-01T00:00:00.000Z', synced_at = '2026-01-01T00:00:00.000Z' WHERE id = ?1",
        [conv],
    )
    .expect("synced");
    // Memory sync has decided the remote copy is newer than the local one.
    let mut stale = chat_store::export_messages(&conn, conv)?;
    stale.push(MessageRecord {
        uuid: uuid::Uuid::new_v4(),
        role: "user".to_string(),
        content: "from another device".to_string(),
        model: None,
        created_at: "2026-01-02T00:00:00.000Z".to_string(),
        sources: Vec::new(),
    });

    let seen = updated_at(&conn, conv);

    replace_from(&conn, conv, target, 0, "fixed", &[])?;
    let edited_at = updated_at(&conn, conv);
    write_remote(&conn, conv, &seen, "2026-01-02T00:00:00.000Z", &stale);

    assert_eq!(contents(&conn, conv), vec!["fixed"]);
    assert_eq!(updated_at(&conn, conv), edited_at);
    assert_eq!(
        synced_at(&conn, conv).as_deref(),
        Some("2026-01-01T00:00:00.000Z")
    );
    Ok(())
}

#[test]
fn a_sync_snapshot_taken_before_an_edit_loses_even_with_a_later_remote_stamp()
-> Result<(), Box<dyn std::error::Error>> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    let ahead = "2099-01-01T00:00:00.000Z";
    conn.execute(
        "UPDATE conversations SET updated_at = ?1, synced_at = ?1 WHERE id = ?2",
        rusqlite::params![ahead, conv],
    )
    .expect("server clock ahead");
    let seen = updated_at(&conn, conv);
    let stale = chat_store::export_messages(&conn, conv)?;

    replace_from(&conn, conv, target, 0, "fixed", &[])?;
    write_remote(&conn, conv, &seen, "2099-06-01T00:00:00.000Z", &stale);

    assert_eq!(contents(&conn, conv), vec!["fixed"]);
    let synced = synced_at(&conn, conv).expect("synced_at");
    assert!(
        updated_at(&conn, conv) > synced,
        "the edit is still to upload"
    );
    Ok(())
}

#[test]
fn a_sync_does_not_overwrite_a_conversation_with_a_reply_running() {
    let (_dir, conn, conv) = db();
    user(&conn, conv, "u1");
    chat_store::insert_in_progress_assistant(&conn, conv, Some("model")).expect("running");
    let before = updated_at(&conn, conv);

    chat_store::write_remote_conversation(
        &conn,
        Some((conv, &before)),
        "nan",
        "remote-1",
        "title",
        "2026-01-01T00:00:00.000Z",
        "2099-01-01T00:00:00.000Z",
        &[],
        &|id| id == conv,
    )
    .expect("remote write");

    assert_eq!(
        chat_store::list_messages(&conn, conv).expect("list").len(),
        2
    );
    assert_eq!(updated_at(&conn, conv), before);
}

#[test]
fn a_failed_insert_leaves_the_conversation_unchanged() {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    reply(&conn, conv, "r1");
    conn.execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .expect("trigger");

    assert_eq!(
        replace_from(&conn, conv, target, 0, "fixed", &[]),
        Err(SAVE_FAILED.into())
    );
    assert_eq!(contents(&conn, conv), vec!["u1", "r1"]);
}

#[test]
fn a_failed_timestamp_bump_leaves_the_conversation_unchanged() {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    reply(&conn, conv, "r1");
    let before = updated_at(&conn, conv);
    conn.execute_batch(
        "CREATE TRIGGER refuse BEFORE UPDATE ON conversations BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .expect("trigger");

    assert_eq!(
        replace_from(&conn, conv, target, 0, "fixed", &[]),
        Err(SAVE_FAILED.into())
    );
    assert_eq!(contents(&conn, conv), vec!["u1", "r1"]);
    assert_eq!(updated_at(&conn, conv), before);
}

#[test]
fn sync_rejects_an_open_edit_after_a_same_uuid_revision() -> Result<(), Box<dyn std::error::Error>>
{
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "original");
    reply(&conn, conv, "old reply");
    let draft = edit(target, &[]);
    let prepared = prepare(&conn, conv, &draft, "local draft", vec![])?;
    let mut remote = chat_store::export_messages(&conn, conv)?;
    remote[0].content = "remote edit".into();
    remote[1].uuid = uuid::Uuid::new_v4();
    remote[1].content = "new reply".into();
    write_remote(&conn, conv, &updated_at(&conn, conv), "2099-01-01", &remote);
    let current = &chat_store::list_messages(&conn, conv)?[0];
    assert_eq!(current.id, target);
    assert_ne!(current.sync_revision, draft.revision);
    assert_eq!(
        prepare(&conn, conv, &draft, "local draft", vec![]),
        Err(NOT_FOUND.into())
    );
    assert_eq!(
        replace_from(
            &conn,
            conv,
            draft.message_id,
            draft.revision,
            "local draft",
            &prepared
        ),
        Err(NOT_FOUND.into())
    );
    assert_eq!(chat_store::export_messages(&conn, conv)?, remote);
    let fresh = EditInput {
        revision: current.sync_revision,
        ..draft
    };
    let records = prepare(&conn, conv, &fresh, "fresh edit", vec![])?;
    replace_from(&conn, conv, target, fresh.revision, "fresh edit", &records)?;
    assert_eq!(contents(&conn, conv), ["fresh edit"]);
    Ok(())
}

#[test]
fn sync_title_only_allows_an_open_edit() -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "original");
    let draft = edit(target, &[]);
    let remote = chat_store::export_messages(&conn, conv)?;
    chat_store::write_remote_conversation(
        &conn,
        Some((conv, &updated_at(&conn, conv))),
        "nan",
        "remote",
        "Renamed",
        "2026-01-01",
        "2099-01-01",
        &remote,
        &|_| false,
    )?;
    assert_eq!(
        chat_store::list_conversations(&conn, "nan")?[0].title,
        "Renamed"
    );
    let prepared = prepare(&conn, conv, &draft, "local draft", vec![])?;
    replace_from(
        &conn,
        conv,
        draft.message_id,
        draft.revision,
        "local draft",
        &prepared,
    )?;
    assert_eq!(contents(&conn, conv), ["local draft"]);
    Ok(())
}

#[test]
fn an_edit_of_a_message_replaced_by_a_different_uuid_is_refused() -> rusqlite::Result<()> {
    let (_dir, conn, conv) = db();
    user(&conn, conv, "u1");
    reply(&conn, conv, "r1");
    let target = user(&conn, conv, "u2");
    reply(&conn, conv, "r2");
    // The remote prompt has identical text but a different identity.
    let mut records = chat_store::export_messages(&conn, conv)?;
    records[2].uuid = uuid::Uuid::new_v4();
    let seen = updated_at(&conn, conv);
    write_remote(&conn, conv, &seen, "2099-01-01T00:00:00.000Z", &records);

    assert_eq!(
        replace_from(&conn, conv, target, 0, "fixed", &[]),
        Err(NOT_FOUND.into())
    );
    assert_eq!(contents(&conn, conv), vec!["u1", "r1", "u2", "r2"]);
    Ok(())
}

#[test]
fn images_and_files_of_removed_replies_stay_referenced_for_the_sweep() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    let image = "1b4e28ba-2fa1-41d2-883f-0016d3cca427.png";
    chat_store::insert_image_message(
        &conn,
        conv,
        "an image",
        "model",
        &format!("/data/images/{image}"),
    )
    .expect("image");
    let row = reply(&conn, conv, "r1");
    let file = "7c9e6679-7425-40de-944b-e07fc1f90ae7.png";
    let artifact = Artifact {
        path: format!("/data/images/{file}"),
        kind: ArtifactKind::Image,
    };
    chat_store::set_message_artifacts(&conn, row, &[artifact]).expect("artifacts");

    replace_from(&conn, conv, target, 0, "fixed", &[])?;

    assert_eq!(contents(&conn, conv), vec!["fixed"]);
    assert!(chat_store::references_file_name(&conn, image).expect("image ref"));
    assert!(chat_store::references_file_name(&conn, file).expect("file ref"));
    Ok(())
}

// ---- prepare ----------------------------------------------------------------

#[test]
fn prepare_keeps_the_named_attachments_in_their_original_order() {
    let (_dir, conn, conv) = db();
    let original = vec![
        record("a", AttachmentKind::Image, 10, None),
        record("b", AttachmentKind::Text, 10, Some("bbb")),
        record("c", AttachmentKind::Pdf, 10, Some("ccc")),
    ];
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");
    let added = vec![record("d", AttachmentKind::Image, 10, None)];

    let records = prepare(&conn, conv, &edit(target, &["c", "a"]), "hi", added).expect("prepared");

    assert_eq!(ids(&records), vec!["a", "c", "d"]);
    assert_eq!(records[1].text.as_deref(), Some("ccc"));
}

#[test]
fn prepare_refuses_an_attachment_the_original_does_not_have() {
    let (_dir, conn, conv) = db();
    let original = vec![record("a", AttachmentKind::Image, 10, None)];
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");

    let unknown = prepare(&conn, conv, &edit(target, &["zz"]), "hi", Vec::new());
    let twice = prepare(&conn, conv, &edit(target, &["a", "a"]), "hi", Vec::new());

    assert_eq!(unknown.expect_err("unknown"), "attachments:protocol");
    assert_eq!(twice.expect_err("twice"), "attachments:protocol");
}

#[test]
fn prepare_refuses_a_target_that_is_not_a_user_message_of_the_conversation() {
    let (_dir, conn, conv) = db();
    let other = chat_store::insert_conversation(&conn, "nan", "other").expect("other");
    user(&conn, conv, "u1");
    let assistant = reply(&conn, conv, "r1");
    let elsewhere = user(&conn, other, "o1");

    for message_id in [assistant, elsewhere, 9_999] {
        let err =
            prepare(&conn, conv, &edit(message_id, &[]), "text", Vec::new()).expect_err("refused");
        assert_eq!(err, NOT_FOUND);
    }
}

#[test]
fn prepare_applies_the_file_count_cap_to_kept_and_added_together() {
    let (_dir, conn, conv) = db();
    let original: Vec<AttachmentRecord> = (0..6)
        .map(|i| record(&format!("k{i}"), AttachmentKind::Image, 1, None))
        .collect();
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");
    let added: Vec<AttachmentRecord> = (0..5)
        .map(|i| record(&format!("n{i}"), AttachmentKind::Image, 1, None))
        .collect();
    let keep: Vec<String> = original.iter().map(|r| r.id.clone()).collect();
    let input = EditInput {
        message_id: target,
        revision: 0,
        keep_attachments: keep,
    };

    let err = prepare(&conn, conv, &input, "hi", added).expect_err("too many");

    assert_eq!(err, "attachments:too_many");
}

#[test]
fn prepare_applies_the_total_size_cap_to_kept_and_added_together() {
    let (_dir, conn, conv) = db();
    let mib = 1024 * 1024;
    let original = vec![record("a", AttachmentKind::Image, 30 * mib, None)];
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");
    let added = vec![record("b", AttachmentKind::Image, 30 * mib, None)];

    let err = prepare(&conn, conv, &edit(target, &["a"]), "hi", added).expect_err("too large");

    assert_eq!(err, "attachments:total_too_large");
}

#[test]
fn an_added_document_gets_what_the_kept_documents_leave_of_the_text_budget() {
    let (_dir, conn, conv) = db();
    let kept_text = "a".repeat(100_000);
    let original = vec![record("a", AttachmentKind::Text, 100_000, Some(&kept_text))];
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");
    let added_text = "b".repeat(50_000);
    let added = vec![record("b", AttachmentKind::Text, 50_000, Some(&added_text))];

    let records = prepare(&conn, conv, &edit(target, &["a"]), "hi", added).expect("prepared");

    assert_eq!(records[0].text.as_deref().map(str::len), Some(100_000));
    assert!(!records[0].truncated);
    assert_eq!(
        records[1].text.as_deref().map(str::len),
        Some(MAX_TOTAL_DOC_CHARS - 100_000)
    );
    assert!(records[1].truncated);
}

#[test]
fn prepare_refuses_an_edit_with_no_text_and_no_attachment() {
    let (_dir, conn, conv) = db();
    let original = vec![record("a", AttachmentKind::Image, 10, None)];
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");

    let err = prepare(&conn, conv, &edit(target, &[]), "   ", Vec::new()).expect_err("empty");

    assert_eq!(err, "message is empty");
}

#[test]
fn prepare_accepts_kept_attachments_without_text() {
    let (_dir, conn, conv) = db();
    let original = vec![record("a", AttachmentKind::Image, 10, None)];
    let target = chat_store::insert_user_message_with_attachments(&conn, conv, "hi", &original)
        .expect("row");

    let records = prepare(&conn, conv, &edit(target, &["a"]), "", Vec::new()).expect("prepared");

    assert_eq!(ids(&records), vec!["a"]);
}

// ---- check ------------------------------------------------------------------

#[test]
fn check_accepts_a_user_message_and_refuses_anything_else() -> Result<(), String> {
    let (_dir, conn, conv) = db();
    let target = user(&conn, conv, "u1");
    let assistant = reply(&conn, conv, "r1");

    assert!(split_at(&conn, conv, target).is_ok());
    assert_eq!(
        split_at(&conn, conv, assistant)
            .expect_err("refused")
            .to_string(),
        NOT_FOUND
    );
    replace_from(&conn, conv, target, 0, "edited", &[])?;
    assert_eq!(
        split_at(&conn, conv, target).expect_err("gone").to_string(),
        NOT_FOUND
    );
    Ok(())
}

// ---- busy -------------------------------------------------------------------

#[test]
fn an_image_generation_makes_its_conversation_busy() {
    let state = crate::images::ImagesState::default();
    crate::images::reserve_image(&state, 7).expect("reserved");

    assert!(crate::images::has_active_image(&state, 7));
    assert!(!crate::images::has_active_image(&state, 8));
}

// ---- wire shape ---------------------------------------------------------------

#[test]
fn edit_input_reads_the_renderer_payload() {
    let full: EditInput =
        serde_json::from_str(r#"{"messageId":7,"keepAttachments":["a"]}"#).expect("full");
    let bare: EditInput = serde_json::from_str(r#"{"messageId":7}"#).expect("bare");

    assert_eq!(full, edit(7, &["a"]));
    assert_eq!(bare, edit(7, &[]));
}
