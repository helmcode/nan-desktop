//! Stable message identity across SQLite row replacements and memory sync.

use crate::chat_store::{self, MessageRecord, SyncConversation};
use rusqlite::{Connection, Transaction, TransactionBehavior};

pub(crate) mod history;
mod reconcile;
pub(crate) use reconcile::reconcile;
pub(crate) mod sync;

#[cfg(test)]
mod tests;

// The version nibble is 4 and the two high variant bits are 10.
// SQLite evaluates the random expressions independently for each row.
const V4: &str = "lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) ||
    '-4' || substr(hex(randomblob(2)), 2) ||
    '-' || substr('89ab', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) ||
    '-' || hex(randomblob(6)))";

/// Install the column, backfill, unique index and insert trigger atomically.
/// The trigger also covers local image rows and insertions by older clients.
pub(crate) fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    if conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type = 'trigger' AND name = 'assign_message_uuid')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    chat_store::ensure_column(&tx, "messages", "uuid", "TEXT")?;
    chat_store::ensure_column(&tx, "messages", "uuid_snapshot", "TEXT")?;
    tx.execute_batch(&format!(
        "UPDATE messages SET uuid = {V4},
             uuid_snapshot = CASE WHEN media_path IS NULL AND status = 'complete' THEN
                 (SELECT synced_at FROM conversations
                  WHERE id = messages.conversation_id AND remote_id IS NOT NULL)
             END
         WHERE uuid IS NULL;
         CREATE INDEX IF NOT EXISTS idx_messages_uuid_snapshot
             ON messages(conversation_id, uuid_snapshot) WHERE uuid_snapshot IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_uuid
             ON messages(conversation_id, uuid);
         CREATE TRIGGER IF NOT EXISTS assign_message_uuid
             AFTER INSERT ON messages WHEN NEW.uuid IS NULL
             BEGIN
                 UPDATE messages SET uuid = {V4} WHERE id = NEW.id;
             END;"
    ))?;
    tx.commit()
}

/// A downloaded snapshot can predate local UUID storage. Only its unchanged
/// ordered prefix can recover identities, once, at the exact synced watermark.
/// Local edits and new rows have no snapshot marker.
pub(crate) fn recover(
    conn: &Connection,
    local: &SyncConversation,
    stamp: &str,
    remote: &[MessageRecord],
) -> rusqlite::Result<bool> {
    let pending = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND uuid_snapshot = ?2)",
        rusqlite::params![local.id, stamp],
        |row| row.get::<_, bool>(0),
    )?;
    if !pending {
        return Ok(false);
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let current = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversations
         WHERE id = ?1 AND remote_id = ?2 AND updated_at = ?3 AND synced_at = ?4
           AND EXISTS (SELECT 1 FROM messages WHERE conversation_id = ?1 AND uuid_snapshot = ?4)
           AND NOT EXISTS (SELECT 1 FROM messages WHERE conversation_id = ?1 AND status = ?5))",
        rusqlite::params![
            local.id,
            local.remote_id,
            local.updated_at,
            stamp,
            chat_store::STATUS_IN_PROGRESS
        ],
        |row| row.get::<_, bool>(0),
    )?;
    if !current {
        return Ok(false);
    }
    let mut changed = false;
    for (row, msg) in chat_store::export_messages(&tx, local.id)?
        .iter()
        .zip(remote)
    {
        if row.role != msg.role
            || row.content != msg.content
            || chat_store::normalize_timestamp(&row.created_at)
                != chat_store::normalize_timestamp(&msg.created_at)
        {
            break;
        }
        let count = tx.execute(
            "UPDATE messages SET uuid = ?1, uuid_snapshot = NULL
             WHERE conversation_id = ?2 AND uuid = ?3 AND uuid_snapshot = ?4",
            rusqlite::params![msg.uuid.to_string(), local.id, row.uuid.to_string(), stamp],
        )?;
        if count == 0 && row.uuid != msg.uuid {
            break;
        }
        changed |= count > 0;
    }
    // No safe match remains beyond a mismatch or the end of either list.
    // Retire only this snapshot, including any unmatched local suffix.
    tx.execute(
        "UPDATE messages SET uuid_snapshot = NULL
         WHERE conversation_id = ?1 AND uuid_snapshot = ?2",
        rusqlite::params![local.id, stamp],
    )?;
    tx.commit()?;
    Ok(changed)
}
