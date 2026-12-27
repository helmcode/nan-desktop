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

const MAX_ACK_BYTES: usize = 4096;

pub(super) async fn read_bounded(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, MemoryError> {
    classify_status(response.status().as_u16())?;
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
) -> Result<(), MemoryError> {
    #[derive(Deserialize)]
    struct Counts {
        accepted: usize,
        skipped: Option<usize>,
        evicted: Option<usize>,
    }

    let body = read_bounded(response, MAX_ACK_BYTES).await?;
    let counts: Counts = serde_json::from_slice(&body).map_err(|_| MemoryError::Unavailable)?;
    if profile_id != profile::HELMCODE_ID && (counts.skipped.is_none() || counts.evicted.is_none())
    {
        return Err(MemoryError::Unavailable);
    }
    // A partial acknowledgement identifies no individual conversations.
    if counts.accepted != sent
        || counts.skipped.is_some_and(|n| n != 0)
        || counts.evicted.is_some_and(|n| n != 0)
    {
        return Err(MemoryError::Incomplete);
    }
    Ok(())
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
