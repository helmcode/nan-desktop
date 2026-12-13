//! The per-conversation point before which attachments are projected
//! ([`super::attachments::project`]). It moves only when a request would
//! go past [`TRIM_AT_PERCENT`] of the usable window, then jumps to the
//! start of the literal tail. It never moves back, except down to the
//! tail when an edit removed the messages it pointed at.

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

/// Store `before` as the boundary unless the stored one is already later.
pub fn store(conn: &Connection, conversation_id: i64, before: i64) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO attachment_trim (conversation_id, mask_before_message_id) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET
             mask_before_message_id = max(mask_before_message_id, excluded.mask_before_message_id)",
        rusqlite::params![conversation_id, before],
    )?;
    Ok(())
}

/// Lower a stored boundary that is past `tail` (an edit removed the
/// messages it pointed at) to `tail`, so the stored value is the one that
/// applies.
pub fn clamp(conn: &Connection, conversation_id: i64, tail: i64) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE attachment_trim SET mask_before_message_id = ?2
         WHERE conversation_id = ?1 AND mask_before_message_id > ?2",
        rusqlite::params![conversation_id, tail],
    )?;
    Ok(())
}

/// The id of the user message that opens the literal tail, or `None` when
/// the conversation is all tail.
pub fn tail_start(rows: &[ChatMessageRow]) -> Option<i64> {
    rows.iter()
        .rev()
        .filter(|row| row.role == "user")
        .nth(TAIL_USER_MESSAGES - 1)
        .map(|row| row.id)
}

/// Whether `measured` tokens go past [`TRIM_AT_PERCENT`] of `window`. An
/// unknown window never does.
pub fn over_threshold(measured: u64, window: Option<u64>) -> bool {
    window.is_some_and(|window| {
        u128::from(measured) * 100 > u128::from(window) * u128::from(TRIM_AT_PERCENT)
    })
}

/// The rows of this request. The stored boundary applies; one past the
/// tail is lowered to the tail and stored that way. When attachments between it and the tail remain and `measure`
/// of the projected rows goes past the threshold, the boundary moves to
/// the tail and the rows are projected again. A boundary that cannot be
/// stored still applies to this request.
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
    let stored = load(conn, conversation_id);
    if stored.is_some_and(|stored| stored > tail) {
        let _ = clamp(conn, conversation_id, tail);
    }
    let current = stored.map(|stored| stored.min(tail));
    let projected = attachments::project(&rows, current);
    let pending = rows.iter().any(|row| {
        row.role == "user"
            && row.id < tail
            && current.is_none_or(|before| row.id >= before)
            && !row.attachments.is_empty()
    });
    if !pending || !over_threshold(measure(&projected), window) {
        return projected;
    }
    let _ = store(conn, conversation_id, tail);
    attachments::project(&rows, Some(tail))
}
