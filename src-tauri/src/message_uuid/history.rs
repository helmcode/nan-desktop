//! Bounded history downloads for both memory profiles.

use super::sync::read_bounded;
use crate::chat_store::{MessageRecord, WebSource};
use crate::memory::{ConversationRecord, MemoryError, RemotePage};
use crate::profile;
use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::collections::HashSet;
use uuid::Uuid;

// The encoded JSON includes escaping and metadata. Enterprise can return
// the full history in one response, while NaN returns a page.
const NAN_HISTORY_BYTES: usize = 64 * 1024 * 1024;
const ENTERPRISE_HISTORY_BYTES: usize = 512 * 1024 * 1024;

pub(crate) async fn read_list_page(
    profile_id: &str,
    response: reqwest::Response,
) -> Result<RemotePage, MemoryError> {
    let limit = if profile_id == profile::HELMCODE_ID {
        ENTERPRISE_HISTORY_BYTES
    } else {
        NAN_HISTORY_BYTES
    };
    let body = read_bounded(response, limit).await?;
    parse_list_page(
        profile_id,
        std::str::from_utf8(&body).map_err(|_| MemoryError::Unavailable)?,
    )
}

/// Accept a bare array or a conversations envelope. Each item borrows
/// its JSON from the response, so a malformed record can be skipped.
#[cfg(test)]
pub(crate) fn parse_list_body(
    profile_id: &str,
    body: &str,
) -> Result<Vec<ConversationRecord>, MemoryError> {
    Ok(parse_list_page(profile_id, body)?.records)
}

/// Parse one page. A bare array, or an envelope without `next_cursor`, is a
/// single page (the enterprise shape and every server before pagination).
pub(crate) fn parse_list_page(profile_id: &str, body: &str) -> Result<RemotePage, MemoryError> {
    #[derive(Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow)]
        conversations: &'a RawValue,
        #[serde(default)]
        next_cursor: Option<String>,
        #[serde(default)]
        has_more: Option<bool>,
        #[serde(default)]
        deleted: Vec<String>,
    }
    let envelope = if body.trim_start().starts_with('{') {
        Some(serde_json::from_str::<Envelope>(body).map_err(|_| MemoryError::Unavailable)?)
    } else {
        None
    };
    let array = envelope
        .as_ref()
        .map_or(body, |envelope| envelope.conversations.get());
    let mut decoder = serde_json::Deserializer::from_str(array);
    let records = decoder
        .deserialize_seq(History(profile_id))
        .map_err(|_| MemoryError::Unavailable)?;
    decoder.end().map_err(|_| MemoryError::Unavailable)?;
    let Some(envelope) = envelope else {
        return Ok(RemotePage::single(records));
    };
    Ok(RemotePage {
        records,
        deleted: envelope.deleted,
        has_more: envelope.has_more.unwrap_or(false),
        next_cursor: envelope.next_cursor,
    })
}

struct History<'a>(&'a str);

impl<'de> Visitor<'de> for History<'_> {
    type Value = Vec<ConversationRecord>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("an array of conversations")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Self::Value, A::Error> {
        let mut records = Vec::new();
        while let Some(item) = items.next_element::<&RawValue>()? {
            if let Some(record) = decode_record(self.0, item.get()) {
                records.push(record);
            }
        }
        Ok(records)
    }
}

#[derive(Deserialize)]
struct EnterpriseConversation {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    created_at: String,
    updated_at: String,
    device_id: Option<String>,
    #[serde(default)]
    messages: Vec<EnterpriseMessage>,
}

#[derive(Deserialize)]
struct EnterpriseMessage {
    #[serde(default, deserialize_with = "supplied_uuid")]
    uuid: Option<Uuid>,
    role: String,
    content: String,
    model: Option<String>,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    sources: Vec<WebSource>,
}

// Only an omitted field defaults to None. An explicit null is invalid.
fn supplied_uuid<'de, D: Deserializer<'de>>(decoder: D) -> Result<Option<Uuid>, D::Error> {
    Uuid::deserialize(decoder).map(Some)
}

fn decode_record(profile_id: &str, item: &str) -> Option<ConversationRecord> {
    if profile_id != profile::HELMCODE_ID {
        return serde_json::from_str(item).ok();
    }
    let record: EnterpriseConversation = serde_json::from_str(item).ok()?;
    let mut generated = HashSet::new();
    let messages = record
        .messages
        .into_iter()
        .map(|message| {
            let uuid = match message.uuid {
                Some(uuid) => uuid,
                None => {
                    let id = Uuid::new_v4();
                    generated.insert(id);
                    id
                }
            };
            MessageRecord {
                uuid,
                role: message.role,
                content: message.content,
                model: message.model,
                created_at: message.created_at,
                sources: message.sources,
            }
        })
        .collect();
    Some(ConversationRecord {
        id: record.id,
        title: record.title,
        created_at: record.created_at,
        updated_at: record.updated_at,
        device_id: record.device_id,
        messages,
        generated,
        compaction: Default::default(),
    })
}
