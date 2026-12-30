//! Editing a sent user message: the edited message replaces the original
//! in place and every later message of the conversation is removed, in one
//! transaction.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use tauri::AppHandle;

use crate::attachments::{
    AttachError, AttachmentRecord, MAX_FILES_PER_MESSAGE, MAX_TOTAL_BYTES, MAX_TOTAL_DOC_CHARS,
    cap_text,
};
use crate::chat_store::{self, ChatMessageRow};

#[cfg(test)]
mod tests;

/// The original user message or its revision is no longer available.
pub const NOT_FOUND: &str = "msgedit:not_found";
/// A reply or an image generation is running in the conversation.
pub const BUSY: &str = "msgedit:busy";
/// The edit could not be stored; the conversation is as it was.
pub const SAVE_FAILED: &str = "msgedit:save";

/// The image and file references of replies an edit removed, so the
/// orphan sweep keeps those files (dropped with their conversation).
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS message_edit_kept_media (
        conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
        refs TEXT NOT NULL
    );";

/// Schema of this module, run by [`chat_store::ensure_schema`] on every
/// open.
pub fn migrate(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA)
}

/// The edit part of a `chat_send`: the user message it replaces and the ids
/// of that message's attachments that stay.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditInput {
    pub message_id: i64,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub keep_attachments: Vec<String>,
}

/// Whether `message_id` is still a user message of the conversation:
/// [`NOT_FOUND`] when it is not (an edit that went out replaced it).
#[tauri::command]
pub async fn message_edit_check(
    app: AppHandle,
    conversation_id: i64,
    message_id: i64,
) -> Result<(), String> {
    let dir = crate::realm::active_dir(&app)?;
    let conn = chat_store::open_db(&dir)?;
    split_at(&conn, conversation_id, message_id).map(|_| ())
}

/// The edited message and every message after it, in order. [`NOT_FOUND`]
/// unless `message_id` is a user message of the conversation.
fn split_at(
    conn: &Connection,
    conversation_id: i64,
    message_id: i64,
) -> Result<(ChatMessageRow, Vec<ChatMessageRow>), String> {
    let mut rows =
        chat_store::list_messages(conn, conversation_id).map_err(|err| err.to_string())?;
    let index = rows
        .iter()
        .position(|row| row.id == message_id && row.role == "user")
        .ok_or_else(|| NOT_FOUND.to_string())?;
    let later = rows.split_off(index + 1);
    let target = rows.pop().ok_or_else(|| NOT_FOUND.to_string())?;
    Ok((target, later))
}

/// The attachments the edited message is stored with: the kept ones of the
/// original in their order, then `added` (already checked by
/// [`crate::attachments::commit`]). The per-message caps apply to the whole
/// set, and an edit with no text and no attachment is refused.
pub fn prepare(
    conn: &Connection,
    conversation_id: i64,
    edit: &EditInput,
    content: &str,
    added: Vec<AttachmentRecord>,
) -> Result<Vec<AttachmentRecord>, String> {
    let (original, _) = split_at(conn, conversation_id, edit.message_id)?;
    if original.sync_revision != edit.revision {
        return Err(NOT_FOUND.to_string());
    }
    let kept = kept_records(original.attachments, &edit.keep_attachments).map_err(attach_error)?;
    let records = merge(kept, added).map_err(attach_error)?;
    if content.trim().is_empty() && records.is_empty() {
        return Err("message is empty".to_string());
    }
    Ok(records)
}

fn attach_error(err: AttachError) -> String {
    format!("attachments:{}", err.as_str())
}

/// The original's attachments named in `keep`, in the original's order. An
/// id the original does not have, or one named twice, is refused.
fn kept_records(
    original: Vec<AttachmentRecord>,
    keep: &[String],
) -> Result<Vec<AttachmentRecord>, AttachError> {
    for (index, id) in keep.iter().enumerate() {
        if keep[..index].contains(id) || !original.iter().any(|record| &record.id == id) {
            return Err(AttachError::Protocol);
        }
    }
    Ok(original
        .into_iter()
        .filter(|record| keep.contains(&record.id))
        .collect())
}

/// `kept` followed by `added`, within the per-message caps: file count,
/// total size, and the documents' text budget, where an added document
/// gets what the kept ones leave.
fn merge(
    kept: Vec<AttachmentRecord>,
    added: Vec<AttachmentRecord>,
) -> Result<Vec<AttachmentRecord>, AttachError> {
    if kept.len() + added.len() > MAX_FILES_PER_MESSAGE {
        return Err(AttachError::TooMany);
    }
    if added
        .iter()
        .any(|new| kept.iter().any(|old| old.id == new.id))
    {
        return Err(AttachError::Protocol);
    }
    let total = kept
        .iter()
        .chain(&added)
        .fold(0u64, |sum, record| sum.saturating_add(record.size));
    if total > MAX_TOTAL_BYTES {
        return Err(AttachError::TotalTooLarge);
    }
    let used: usize = kept
        .iter()
        .filter_map(|record| record.text.as_deref())
        .map(|text| text.chars().count())
        .sum();
    let mut budget = MAX_TOTAL_DOC_CHARS.saturating_sub(used);
    let mut records = kept;
    for mut record in added {
        if let Some(text) = record.text.take() {
            let (text, cut) = cap_text(&text, budget);
            budget = budget.saturating_sub(text.chars().count());
            record.truncated |= cut;
            record.text = Some(text);
        }
        records.push(record);
    }
    Ok(records)
}

/// Image and file references of one removed row (paths only).
const KEEP_MEDIA: &str = "INSERT INTO message_edit_kept_media (conversation_id, refs)
     SELECT conversation_id, COALESCE(media_path, '') || char(10) || COALESCE(artifacts, '')
     FROM messages
     WHERE id = ?1 AND (media_path IS NOT NULL OR artifacts IS NOT NULL)";

/// Keep the image and file references of messages that are about to be
/// deleted, so the orphan sweep cannot delete files no row references any
/// more (images are never uploaded: this is their only copy). Runs in the
/// caller's transaction, before the rows go. Used by a local edit and by the
/// sync that applies another device's copy.
pub(crate) fn keep_media(conn: &Connection, ids: &[i64]) -> rusqlite::Result<()> {
    let mut keep = conn.prepare(KEEP_MEDIA)?;
    for id in ids {
        keep.execute([id])?;
    }
    Ok(())
}

/// Ids of the messages an edit removes after the edited one.
fn removed_ids(
    conn: &Connection,
    conversation_id: i64,
    position: i64,
) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM messages
         WHERE conversation_id = ?1 AND COALESCE(sync_position, id) > ?2",
    )?;
    stmt.query_map(rusqlite::params![conversation_id, position], |row| {
        row.get(0)
    })?
    .collect()
}

/// Replace `message_id` with the edited user message and remove every
/// later message of the conversation, in one transaction that also keeps
/// the removed replies' image and file references, marks discarded subagent
/// results as delivered, drops the history summary and bumps the
/// conversation's `updated_at` for sync.
/// The transaction rejects a missing or revised user message with
/// [`NOT_FOUND`]. Returns the new row's id. On any other
/// failure nothing changes and the error is [`SAVE_FAILED`].
pub fn replace_from(
    conn: &Connection,
    conversation_id: i64,
    message_id: i64,
    revision: i64,
    content: &str,
    records: &[AttachmentRecord],
) -> Result<i64, String> {
    let save_failed = |_: rusqlite::Error| SAVE_FAILED.to_string();
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(save_failed)?;
    let target: Option<(String, i64)> = tx
        .query_row(
            "SELECT uuid, COALESCE(sync_position, id) FROM messages
             WHERE id = ?1 AND conversation_id = ?2 AND role = 'user' AND sync_revision = ?3",
            rusqlite::params![message_id, conversation_id, revision],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(save_failed)?;
    let (uuid, position) = target.ok_or_else(|| NOT_FOUND.to_string())?;
    let removed = removed_ids(&tx, conversation_id, position).map_err(save_failed)?;
    keep_media(&tx, &removed).map_err(save_failed)?;
    crate::subagents::store::forget_from(&tx, conversation_id, position).map_err(save_failed)?;
    tx.execute(
        "DELETE FROM messages WHERE conversation_id = ?1 AND COALESCE(sync_position, id) >= ?2",
        rusqlite::params![conversation_id, position],
    )
    .map_err(save_failed)?;
    let row = chat_store::insert_user_row(&tx, conversation_id, content, records, Some(&uuid))
        .map_err(save_failed)?;
    crate::compaction::store::invalidate(
        &tx,
        conversation_id,
        crate::compaction::store::Cause::Edit,
    )
    .map_err(save_failed)?;
    chat_store::touch_conversation(&tx, conversation_id).map_err(save_failed)?;
    tx.commit().map_err(save_failed)?;
    Ok(row)
}
