//! The summary in the account memory: the optional `compaction` field of a
//! synced conversation. Absent on upload keeps the account's summary while
//! it still matches, an object replaces it and `null` deletes it. Both
//! sides identify the covered messages with [`covers_hash`]. The field is
//! read leniently (a malformed value counts as absent and never drops the
//! conversation) and is sent to and taken from a NaN account only: the
//! enterprise API has no such field, and an unknown profile gets none.

use rusqlite::Connection;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::store::{self, Summary, Upload};
use crate::chat_store::{self, MessageRecord};
use crate::profile;

/// Largest summary the account stores, in bytes.
pub const MAX_SUMMARY_BYTES: usize = 65_536;
/// Largest model id the account stores, in bytes.
pub const MAX_MODEL_BYTES: usize = 256;
/// Longest `created_at` read from the account, in bytes.
pub const MAX_TIMESTAMP_BYTES: usize = 64;

/// The `compaction` object of a synced conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wire {
    pub covers_until_uuid: uuid::Uuid,
    pub covers_hash: String,
    pub summary: String,
    pub model: String,
    pub created_at: String,
}

impl Wire {
    /// The account's own rules, so an upload is never refused for its
    /// summary: a real UUID, a hex SHA-256, a non-blank summary without NUL
    /// within [`MAX_SUMMARY_BYTES`], a non-blank model within
    /// [`MAX_MODEL_BYTES`] and a UTC timestamp within
    /// [`MAX_TIMESTAMP_BYTES`] that normalizes to the account's form.
    pub fn valid(&self) -> bool {
        !self.covers_until_uuid.is_nil()
            && self.covers_hash.len() == 64
            && self.covers_hash.bytes().all(|b| b.is_ascii_hexdigit())
            && !self.summary.trim().is_empty()
            && self.summary.len() <= MAX_SUMMARY_BYTES
            && !self.summary.contains('\0')
            && !self.model.trim().is_empty()
            && self.model.len() <= MAX_MODEL_BYTES
            && !self.model.contains('\0')
            && self.created_at.len() <= MAX_TIMESTAMP_BYTES
            && crate::telemetry::valid_ts(&chat_store::normalize_timestamp(&self.created_at))
    }
}

/// The `compaction` field: absent, `null` or an object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Field {
    #[default]
    Absent,
    Clear,
    Set(Wire),
}

impl Field {
    pub fn is_absent(&self) -> bool {
        *self == Field::Absent
    }
}

impl Serialize for Field {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Field::Set(wire) => wire.serialize(serializer),
            Field::Absent | Field::Clear => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for Field {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Null => Field::Clear,
            value => serde_json::from_value::<Wire>(value)
                .ok()
                .filter(Wire::valid)
                .map_or(Field::Absent, Field::Set),
        })
    }
}

/// SHA-256, in lowercase hex, of every message from the first through
/// `until` inclusive, each as `uuid 0x1f role 0x1f content 0x1e` with the
/// lowercase hyphenated UUID and the synced content. `None` when `until`
/// is not among the messages.
pub fn covers_hash<'a>(
    messages: impl IntoIterator<Item = &'a MessageRecord>,
    until: uuid::Uuid,
) -> Option<String> {
    let mut hasher = Sha256::new();
    for message in messages {
        hasher.update(message.uuid.hyphenated().to_string().as_bytes());
        hasher.update([0x1f]);
        hasher.update(message.role.as_bytes());
        hasher.update([0x1f]);
        hasher.update(message.content.as_bytes());
        hasher.update([0x1e]);
        if message.uuid == until {
            let digest = hasher.finalize();
            return Some(digest.iter().map(|byte| format!("{byte:02x}")).collect());
        }
    }
    None
}

/// Whether `summary` still stands for the start of `messages`.
pub fn matches<'a>(
    summary: &Summary,
    messages: impl IntoIterator<Item = &'a MessageRecord>,
) -> bool {
    covers_hash(messages, summary.covers_until_uuid)
        .is_some_and(|hash| hash.eq_ignore_ascii_case(&summary.covers_hash))
}

fn synced(profile_id: &str) -> bool {
    profile_id == profile::NAN_ID
}

/// The local ids of conversations whose summary change must be uploaded
/// even when their messages did not change. Empty when the profile does
/// not sync summaries or the store cannot be read.
pub fn pending(conn: &Connection, profile_id: &str) -> std::collections::HashSet<i64> {
    if !synced(profile_id) {
        return Default::default();
    }
    store::pending_uploads(conn)
        .map(|ids| ids.into_iter().collect())
        .unwrap_or_default()
}

/// The field to upload with a conversation record carrying `messages`.
/// A summary that no longer matches is dropped here and deleted on the
/// account. `full` asks for the summary whenever one stands (a whole
/// export) instead of only a change. The timestamp never goes past the
/// record's own `updated_at`, which the account already checks.
pub fn outgoing(
    conn: &Connection,
    profile_id: &str,
    conversation_id: i64,
    messages: &[MessageRecord],
    updated_at: &str,
    full: bool,
) -> Field {
    if !synced(profile_id) {
        return Field::Absent;
    }
    let Some(entry) = store::load(conn, conversation_id) else {
        return Field::Absent;
    };
    let Some(summary) = entry.summary else {
        return if entry.upload == Upload::Delete {
            Field::Clear
        } else {
            Field::Absent
        };
    };
    if !matches(&summary, messages) {
        return match store::invalidate(conn, conversation_id, store::Cause::Sync) {
            Ok(()) => Field::Clear,
            Err(_) => Field::Absent,
        };
    }
    if entry.upload != Upload::Put && !full {
        return Field::Absent;
    }
    let wire = Wire {
        covers_until_uuid: summary.covers_until_uuid,
        covers_hash: summary.covers_hash.to_ascii_lowercase(),
        created_at: if crate::telemetry::valid_ts(updated_at)
            && updated_at < summary.created_at.as_str()
        {
            updated_at.to_string()
        } else {
            summary.created_at
        },
        summary: summary.summary,
        model: summary.model,
    };
    if wire.valid() && crate::telemetry::valid_ts(&wire.created_at) {
        Field::Set(wire)
    } else {
        Field::Absent
    }
}

/// Leave the summary out of a record the account would refuse for its
/// size, so its messages still go up; the summary stays pending. `false`
/// when the record carried no summary.
pub fn leave_out(field: &mut Field) -> bool {
    let carried = matches!(field, Field::Set(_));
    if carried {
        *field = Field::Absent;
    }
    carried
}

/// The account accepted a record that carried `field`.
pub fn uploaded(conn: &Connection, conversation_id: i64, field: &Field) {
    let _ = match field {
        Field::Absent => Ok(()),
        Field::Clear => store::uploaded(conn, conversation_id, None),
        Field::Set(wire) => store::uploaded(
            conn,
            conversation_id,
            Some((&wire.covers_hash, &wire.summary)),
        ),
    };
}

/// A conversation a pull merged, carrying the account's `field`, inside
/// the transaction that wrote it: a local summary whose covered messages
/// changed is invalidated, then the account's summary is adopted when it
/// matches the local messages and this device owes the account neither its
/// own summary nor the deletion an edit asked for.
pub fn merged(conn: &Connection, profile_id: &str, conversation_id: i64, field: &Field) {
    if let Some(summary) = store::summary(conn, conversation_id)
        && chat_store::export_messages(conn, conversation_id)
            .is_ok_and(|messages| !matches(&summary, &messages))
    {
        let _ = store::invalidate(conn, conversation_id, store::Cause::Sync);
    }
    adopt(conn, profile_id, conversation_id, field);
}

/// [`merged`] for a conversation the pull did not rewrite, in an
/// immediate transaction of its own: the write lock is taken before the
/// summary is read, so no other writer lands between the check and the
/// write. `false` when that transaction could not run (the database stayed
/// busy past its timeout); nothing changed then and the caller retries.
pub fn reconcile(conn: &Connection, profile_id: &str, conversation_id: i64, field: &Field) -> bool {
    if field.is_absent() && store::summary(conn, conversation_id).is_none() {
        return true;
    }
    let behavior = rusqlite::TransactionBehavior::Immediate;
    let Ok(tx) = rusqlite::Transaction::new_unchecked(conn, behavior) else {
        return false;
    };
    merged(&tx, profile_id, conversation_id, field);
    tx.commit().is_ok()
}

/// Take the account's summary of a merged conversation when it matches
/// the local messages. [`store::adopt`] refuses it when this device owes
/// the account something.
pub fn adopt(conn: &Connection, profile_id: &str, conversation_id: i64, field: &Field) {
    if let Some(summary) = adoptable(conn, profile_id, conversation_id, field) {
        let _ = store::adopt(conn, conversation_id, &summary);
    }
}

/// [`adopt`], running `before_write` between the checks and the write.
#[cfg(test)]
pub(super) fn adopt_after(
    conn: &Connection,
    profile_id: &str,
    conversation_id: i64,
    field: &Field,
    before_write: impl FnOnce(&Connection),
) {
    if let Some(summary) = adoptable(conn, profile_id, conversation_id, field) {
        before_write(conn);
        let _ = store::adopt(conn, conversation_id, &summary);
    }
}

/// The account's summary in `field` when [`adopt`] should write it: the
/// profile syncs summaries, it differs from the stored one and it matches
/// the local messages.
fn adoptable(
    conn: &Connection,
    profile_id: &str,
    conversation_id: i64,
    field: &Field,
) -> Option<Summary> {
    let Field::Set(wire) = field else {
        return None;
    };
    if !synced(profile_id) {
        return None;
    }
    let summary = Summary {
        covers_until_uuid: wire.covers_until_uuid,
        covers_hash: wire.covers_hash.to_ascii_lowercase(),
        summary: wire.summary.clone(),
        model: wire.model.clone(),
        created_at: chat_store::normalize_timestamp(&wire.created_at),
    };
    if store::summary(conn, conversation_id).as_ref() == Some(&summary) {
        return None;
    }
    let messages = chat_store::export_messages(conn, conversation_id).ok()?;
    matches(&summary, &messages).then_some(summary)
}
