//! Profile-specific memory responses and write dispatch.

use crate::chat_store::{self, MessageRecord};
use crate::memory::{MemoryError, classify_status};
use crate::profile;
use serde::Deserialize;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(serde::Serialize)]
pub(crate) struct MemoryModeResult {
    pub(crate) mode: crate::memory::MemoryMode,
    pub(crate) changed: bool,
}

/// A missing identity can follow the same ordered prefix as a local
/// transcript. Explicit IDs take precedence, even on a later turn.
pub(crate) fn reuse_prefix(
    conn: &rusqlite::Connection,
    id: i64,
    generated: &HashSet<Uuid>,
    messages: &mut [MessageRecord],
) -> rusqlite::Result<()> {
    if generated.is_empty() {
        return Ok(());
    }
    let reserved: HashSet<_> = messages.iter().map(|m| m.uuid).collect();
    for (row, message) in chat_store::export_messages(conn, id)?.iter().zip(messages) {
        if row.role != message.role
            || row.content != message.content
            || chat_store::normalize_timestamp(&row.created_at) != message.created_at
        {
            break;
        }
        if generated.contains(&message.uuid) && !reserved.contains(&row.uuid) {
            message.uuid = row.uuid;
        }
        if message.uuid != row.uuid {
            break;
        }
    }
    Ok(())
}

/// A `PUT` reply lists the ids of the batch the account refused because
/// they are tombstoned. A full batch (200) of those ids plus the counters
/// takes about 8 KiB; 16 KiB leaves room for the envelope and any escaping.
const MAX_ACK_BYTES: usize = 16 * 1024;

/// The account is asking to back off rather than failing: a rate limit, or
/// a `503` that says when to retry. The cycle ends and the profile stays
/// available for the session.
pub(crate) fn retry_later(status: u16, headers: &reqwest::header::HeaderMap) -> bool {
    status == 429 || (status == 503 && headers.contains_key(reqwest::header::RETRY_AFTER))
}

pub(super) async fn read_bounded(
    response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, MemoryError> {
    classify_status(response.status().as_u16())?;
    read_capped(response, limit).await
}

/// Read at most `limit` bytes without judging the status: the caller reads
/// the body of a refusal (a 413 says which limit it hit).
async fn read_capped(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, MemoryError> {
    if let Some(length) = response.headers().get(reqwest::header::CONTENT_LENGTH)
        && length
            .to_str()
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .is_none_or(|len| len > limit)
    {
        return Err(MemoryError::Unavailable);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| MemoryError::Unavailable)?
    {
        if chunk.len() > limit - body.len() {
            return Err(MemoryError::Unavailable);
        }
        // Bound geometric growth even when chunks have uneven sizes.
        let needed = body.len() + chunk.len();
        if needed > body.capacity() {
            let target = body.capacity().saturating_mul(2).clamp(needed, limit);
            body.try_reserve_exact(target - body.len())
                .map_err(|_| MemoryError::Unavailable)?;
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(crate) async fn check_upsert(
    profile_id: &str,
    response: reqwest::Response,
    sent: usize,
) -> Result<Vec<String>, MemoryError> {
    #[derive(Deserialize)]
    struct Counts {
        accepted: usize,
        skipped: Option<usize>,
        evicted: Option<usize>,
        #[serde(default)]
        deleted: Vec<String>,
    }

    let status = response.status().as_u16();
    // A rate limit, or a busy server that says when to come back: this
    // cycle stops and nothing is lost, but the account stays usable.
    if retry_later(status, response.headers()) {
        return Err(MemoryError::Throttled);
    }
    let body = read_capped(response, MAX_ACK_BYTES).await?;
    if status == 413 {
        let text = String::from_utf8_lossy(&body);
        return Err(if text.contains("memory_quota_exceeded") {
            MemoryError::QuotaExceeded
        } else {
            MemoryError::TooLarge
        });
    }
    classify_status(status)?;
    let counts: Counts = serde_json::from_slice(&body).map_err(|_| MemoryError::Unavailable)?;
    if profile_id != profile::HELMCODE_ID && (counts.skipped.is_none() || counts.evicted.is_none())
    {
        return Err(MemoryError::Unavailable);
    }
    // A tombstoned conversation is never written: the server leaves it out
    // of `accepted` (and counts it in `skipped`) and lists it in `deleted`.
    let refused = counts.deleted.len();
    if counts.accepted.saturating_add(refused) != sent
        || counts.skipped.is_some_and(|n| n != refused)
        || counts.evicted.is_some_and(|n| n != 0)
    {
        // A partial acknowledgement identifies no individual conversations.
        return Err(MemoryError::Incomplete);
    }
    Ok(counts.deleted)
}

/// A mode selection increments the revision under the same lock used
/// to start a PUT or DELETE. The binding and session must still be active.
pub(crate) struct SyncGate<'a, F> {
    pub(crate) revision: &'a std::sync::Mutex<u64>,
    pub(crate) expected: u64,
    pub(crate) active: F,
}

impl<F: Fn() -> bool> SyncGate<'_, F> {
    pub(crate) fn enter(&self) -> Result<std::sync::MutexGuard<'_, u64>, MemoryError> {
        let guard = self.revision.lock().map_err(|_| MemoryError::Cancelled)?;
        if *guard != self.expected || !(self.active)() {
            return Err(MemoryError::Cancelled);
        }
        Ok(guard)
    }

    /// Whether the profile this gate was built for is still the active one.
    /// A mode change is not a switch: the database and the account are the
    /// same, so work that only touches local rows (the cleanup of the
    /// conversations a sync deleted) still applies.
    pub(crate) fn still_active(&self) -> bool {
        (self.active)()
    }

    /// The first poll starts the prepared request while the mode is locked.
    /// Waiting for the response leaves mode changes free to proceed.
    pub(crate) async fn dispatch<T>(
        &self,
        send: impl Future<Output = Result<T, MemoryError>>,
    ) -> Result<T, MemoryError> {
        let mut started = false;
        let mut send = std::pin::pin!(send);
        std::future::poll_fn(|cx| {
            if started {
                return send.as_mut().poll(cx);
            }
            let _guard = self.enter()?;
            started = true;
            send.as_mut().poll(cx)
        })
        .await
    }
}
