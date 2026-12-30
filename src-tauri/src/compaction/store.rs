//! The local copy of a conversation's history summary (`compactions`):
//! the summary itself, what it covers, how large the conversation was at
//! the last preparation, and what the next sync owes the account (the
//! summary, its deletion or nothing).

use rusqlite::{Connection, OptionalExtension};

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS compactions (
        conversation_id INTEGER PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
        prepared_tokens INTEGER NOT NULL DEFAULT 0,
        covers_until_uuid TEXT,
        covers_hash TEXT,
        summary TEXT,
        model TEXT,
        created_at TEXT,
        upload TEXT NOT NULL DEFAULT 'none',
        invalidations INTEGER NOT NULL DEFAULT 0,
        edited INTEGER NOT NULL DEFAULT 0
    );";

/// Schema of this module, run by [`crate::chat_store::ensure_schema`] on
/// every open.
pub fn migrate(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA)
}

/// A summary and the messages it stands for: every synced message from the
/// start of the conversation through `covers_until_uuid`, whose
/// [`super::sync::covers_hash`] is `covers_hash`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub covers_until_uuid: uuid::Uuid,
    pub covers_hash: String,
    pub summary: String,
    pub model: String,
    pub created_at: String,
}

/// What the next sync sends for the conversation's summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upload {
    /// Nothing: the account has the same state.
    None,
    /// The local summary.
    Put,
    /// `null`: the account must drop its summary.
    Delete,
}

impl Upload {
    fn parse(text: &str) -> Self {
        match text {
            "put" => Upload::Put,
            "delete" => Upload::Delete,
            _ => Upload::None,
        }
    }
}

/// The stored state of one conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Estimated request tokens, without any summary, at the last
    /// preparation that got an answer.
    pub prepared_tokens: u64,
    pub summary: Option<Summary>,
    pub upload: Upload,
    /// Times the conversation changed under its summary ([`invalidate`]).
    /// A summary request planned before a change never lands after it.
    pub invalidations: u64,
    /// The pending deletion comes from an edit on this device: no summary
    /// from the account replaces it before it is uploaded.
    pub edited: bool,
}

/// The stored state of a conversation. A read error counts as none.
pub fn load(conn: &Connection, conversation_id: i64) -> Option<Entry> {
    conn.query_row(
        "SELECT prepared_tokens, covers_until_uuid, covers_hash, summary, model, created_at, upload,
             invalidations, edited
         FROM compactions WHERE conversation_id = ?1",
        [conversation_id],
        |row| {
            let uuid: Option<String> = row.get(1)?;
            let summary = match (
                uuid.and_then(|u| uuid::Uuid::parse_str(&u).ok()),
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ) {
                (
                    Some(covers_until_uuid),
                    Some(covers_hash),
                    Some(summary),
                    Some(model),
                    Some(created_at),
                ) => Some(Summary {
                    covers_until_uuid,
                    covers_hash,
                    summary,
                    model,
                    created_at,
                }),
                _ => None,
            };
            Ok(Entry {
                prepared_tokens: row.get::<_, i64>(0)?.max(0).unsigned_abs(),
                summary,
                upload: Upload::parse(&row.get::<_, String>(6)?),
                invalidations: row.get::<_, i64>(7)?.max(0).unsigned_abs(),
                edited: row.get::<_, i64>(8)? != 0,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
}

/// The stored summary of a conversation, if any.
pub fn summary(conn: &Connection, conversation_id: i64) -> Option<Summary> {
    load(conn, conversation_id).and_then(|entry| entry.summary)
}

fn tokens(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Remember the size of a preparation that got an answer, so the next one
/// waits for the conversation to grow.
pub fn note_attempt(
    conn: &Connection,
    conversation_id: i64,
    prepared_tokens: u64,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO compactions (conversation_id, prepared_tokens) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET prepared_tokens = excluded.prepared_tokens",
        rusqlite::params![conversation_id, tokens(prepared_tokens)],
    )?;
    Ok(())
}

/// Store a new summary made on this device; the next sync uploads it.
pub fn save(
    conn: &Connection,
    conversation_id: i64,
    summary: &Summary,
    prepared_tokens: u64,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO compactions (conversation_id, prepared_tokens, covers_until_uuid,
             covers_hash, summary, model, created_at, upload)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'put')
         ON CONFLICT(conversation_id) DO UPDATE SET
             prepared_tokens = excluded.prepared_tokens,
             covers_until_uuid = excluded.covers_until_uuid,
             covers_hash = excluded.covers_hash,
             summary = excluded.summary,
             model = excluded.model,
             created_at = excluded.created_at,
             upload = 'put',
             edited = 0",
        values(conversation_id, summary, tokens(prepared_tokens)),
    )?;
    Ok(())
}

/// Store a summary that came from the account, with nothing to upload,
/// unless this device owes the account its own summary or the deletion an
/// edit asked for. The check and the write are one statement. Whether it
/// was stored.
pub fn adopt(
    conn: &Connection,
    conversation_id: i64,
    summary: &Summary,
) -> Result<bool, rusqlite::Error> {
    let written = conn.execute(
        "INSERT INTO compactions (conversation_id, prepared_tokens, covers_until_uuid,
             covers_hash, summary, model, created_at, upload)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'none')
         ON CONFLICT(conversation_id) DO UPDATE SET
             covers_until_uuid = excluded.covers_until_uuid,
             covers_hash = excluded.covers_hash,
             summary = excluded.summary,
             model = excluded.model,
             created_at = excluded.created_at,
             upload = 'none'
         WHERE compactions.upload <> 'put' AND compactions.edited = 0",
        values(conversation_id, summary, 0),
    )?;
    Ok(written > 0)
}

fn values(
    conversation_id: i64,
    summary: &Summary,
    prepared_tokens: i64,
) -> (i64, i64, String, &str, &str, &str, &str) {
    (
        conversation_id,
        prepared_tokens,
        summary.covers_until_uuid.hyphenated().to_string(),
        summary.covers_hash.as_str(),
        summary.summary.as_str(),
        summary.model.as_str(),
        summary.created_at.as_str(),
    )
}

/// Why a summary stopped matching its conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// A message was edited on this device.
    Edit,
    /// A sync brought covered messages another device changed.
    Sync,
}

/// The conversation changed under its summary (an edit, or covered
/// messages a sync or another device rewrote): drop the summary, tell the
/// account to drop its copy when it may hold one, count the change so a
/// summary request in flight is discarded, and let the next summary come
/// as soon as the conversation reaches the threshold again. The deletion
/// an [`Cause::Edit`] queues is kept until it is uploaded.
pub fn invalidate(
    conn: &Connection,
    conversation_id: i64,
    cause: Cause,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO compactions (conversation_id, invalidations) VALUES (?1, 1)
         ON CONFLICT(conversation_id) DO UPDATE SET
             prepared_tokens = 0,
             covers_until_uuid = NULL,
             covers_hash = NULL,
             summary = NULL,
             model = NULL,
             created_at = NULL,
             edited = CASE WHEN ?2 AND (summary IS NOT NULL OR upload = 'delete')
                 THEN 1 ELSE edited END,
             upload = CASE WHEN summary IS NOT NULL OR upload = 'delete'
                 THEN 'delete' ELSE 'none' END,
             invalidations = invalidations + 1",
        rusqlite::params![conversation_id, cause == Cause::Edit],
    )?;
    Ok(())
}

/// The local ids of conversations with a summary change to upload.
pub fn pending_uploads(conn: &Connection) -> Result<Vec<i64>, rusqlite::Error> {
    conn.prepare("SELECT conversation_id FROM compactions WHERE upload <> 'none'")?
        .query_map([], |row| row.get(0))?
        .collect()
}

/// The account accepted `sent` (the covered hash and the summary text) for
/// this conversation, `None` for a deletion: nothing more to upload,
/// unless the summary changed while the request was in flight.
pub fn uploaded(
    conn: &Connection,
    conversation_id: i64,
    sent: Option<(&str, &str)>,
) -> Result<(), rusqlite::Error> {
    match sent {
        Some((covers_hash, summary)) => conn.execute(
            "UPDATE compactions SET upload = 'none'
             WHERE conversation_id = ?1 AND upload = 'put' AND covers_hash = ?2 AND summary = ?3",
            rusqlite::params![conversation_id, covers_hash, summary],
        )?,
        None => conn.execute(
            "UPDATE compactions SET upload = 'none', edited = 0
             WHERE conversation_id = ?1 AND upload = 'delete'",
            [conversation_id],
        )?,
    };
    Ok(())
}
