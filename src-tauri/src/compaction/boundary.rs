//! The per-conversation point before which attachments are projected
//! ([`super::attachments::project`]). It moves only when a request would
//! go past [`TRIM_AT_PERCENT`] of the usable window, then jumps to the
//! start of the literal tail. A boundary inside the tail moves back to
//! its start. An absent boundary leaves all attachments pending.

use rusqlite::{Connection, OptionalExtension};

use super::attachments;
use crate::chat_store::ChatMessageRow;

/// Share of the usable window, in percent, past which the boundary moves.
pub const TRIM_AT_PERCENT: u64 = 60;
/// User messages that open the literal tail: the current one and the two
/// before it, the same tail the overflow trim keeps.
pub const TAIL_USER_MESSAGES: usize = 3;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS attachment_trim (
        conversation_id INTEGER PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
        mask_before_message_id INTEGER NOT NULL
    );";

/// Schema of this module, run by [`crate::chat_store::ensure_schema`] on
/// every open.
pub fn migrate(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA)
}

/// The stored boundary of a conversation. A read error counts as none.
pub fn load(conn: &Connection, conversation_id: i64) -> Option<i64> {
    conn.query_row(
        "SELECT mask_before_message_id FROM attachment_trim WHERE conversation_id = ?1",
        [conversation_id],
        |row| row.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Set the initial boundary unless another request already set one.
pub fn store(conn: &Connection, conversation_id: i64, before: i64) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO attachment_trim (conversation_id, mask_before_message_id) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO NOTHING",
        rusqlite::params![conversation_id, before],
    )?;
    Ok(())
}

/// Replace the boundary only if it still matches the one we read.
pub(crate) fn replace(
    conn: &Connection,
    conversation_id: i64,
    stored: i64,
    before: i64,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE attachment_trim SET mask_before_message_id = ?2
         WHERE conversation_id = ?1 AND mask_before_message_id = ?3",
        rusqlite::params![conversation_id, before, stored],
    )?;
    Ok(())
}

/// Transcript position of the third-newest user message.
fn tail_start(rows: &[ChatMessageRow]) -> Option<usize> {
    rows.iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| row.role == "user")
        .nth(TAIL_USER_MESSAGES - 1)
        .map(|(index, _)| index)
}

/// Whether `measured` tokens go past [`TRIM_AT_PERCENT`] of `window`.
fn over_threshold(measured: u64, window: u64) -> bool {
    u128::from(measured) * 100 > u128::from(window) * u128::from(TRIM_AT_PERCENT)
}

/// Apply the stored boundary, clamping it to the tail. Only measure the
/// projection when the window is known and attachments remain before the
/// tail. Above the threshold, the boundary moves to the tail and applies
/// to this request even if it cannot be stored.
pub fn project(
    conn: &Connection,
    conversation_id: i64,
    mut rows: Vec<ChatMessageRow>,
    window: Option<u64>,
    mut measure: impl FnMut(&[ChatMessageRow]) -> u64,
) -> Vec<ChatMessageRow> {
    attachments::explain_synced_documents(&mut rows);
    let Some(tail) = tail_start(&rows) else {
        return rows;
    };
    let tail_id = rows[tail].id;
    let stored = load(conn, conversation_id);
    // A missing message establishes no trimmed prefix. Only a boundary
    // past the protected tail needs to move back.
    let start = stored
        .and_then(|id| rows.iter().position(|row| row.id == id))
        .unwrap_or_default();
    if start >= tail {
        if let Some(id) = stored.filter(|&id| id != tail_id) {
            let _ = replace(conn, conversation_id, id, tail_id);
        }
        return attachments::project(&rows, Some(tail_id));
    }
    let projected = attachments::project(&rows, stored);
    let Some(window) = window else {
        return projected;
    };
    let pending = rows[start..tail]
        .iter()
        .any(|row| row.role == "user" && !row.attachments.is_empty());
    if !pending || !over_threshold(measure(&projected), window) {
        return projected;
    }
    let _ = match stored {
        Some(id) => replace(conn, conversation_id, id, tail_id),
        None => store(conn, conversation_id, tail_id),
    };
    attachments::project(&rows, Some(tail_id))
}
