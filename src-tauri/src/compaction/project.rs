//! A stored summary in a request. Past [`APPLY_AT_PERCENT`] of the usable
//! window, the messages a matching summary covers leave the request: it
//! starts at the first user message after them, which carries the summary
//! before its own text and the small documents of the dropped messages
//! that the attachment projection keeps whole ([`attachments::reattached`]). Every later
//! message stays literal, and the summary only applies when that keeps the
//! last [`TAIL_TURNS`] complete turns and the new message. A summary whose
//! covered messages changed is dropped and the request goes out whole.

use std::collections::HashSet;

use rusqlite::Connection;

use super::summarize::TAIL_TURNS;
use super::{attachments, prompt, store, sync};
use crate::chat_store::{self, ChatMessageRow, MessageRecord};

/// Share of the usable window, in percent, from which a summary applies.
pub const APPLY_AT_PERCENT: u64 = 80;

/// What happened to the stored summary for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Below the threshold, or the window is unknown: the request goes
    /// out whole.
    Below,
    /// The summary stands in for what it covers; `freed` is the share of
    /// the usable window it frees, in percent.
    Applied { freed: u64 },
    /// Past the threshold without a summary.
    Missing,
    /// Past the threshold with a summary whose covered messages changed:
    /// it was dropped.
    Stale,
    /// Past the threshold with a matching summary that ends where applying
    /// it would drop a message it does not cover or part of the protected
    /// tail: the request goes out whole and the summary stays.
    Unusable,
}

/// Whether `tokens` reach `percent` of `window`.
pub fn reaches(tokens: u64, window: u64, percent: u64) -> bool {
    u128::from(tokens) * 100 >= u128::from(window) * u128::from(percent)
}

/// `part` as a percentage of `window`, rounded down.
pub fn percent(part: u64, window: u64) -> u64 {
    if window == 0 {
        return 0;
    }
    u64::try_from(u128::from(part) * 100 / u128::from(window)).unwrap_or(u64::MAX)
}

/// Position in `rows` of the first message kept with a summary covering
/// through the row with id `covered`: the first user message after it.
/// `None` when no user message follows, when a synced message (an id in
/// `synced`) between the two would be dropped without being covered, or
/// when the kept rows would lose part of the last [`TAIL_TURNS`] complete
/// turns. A trailing user message is the new one and always stays.
pub fn cut(rows: &[ChatMessageRow], covered: i64, synced: &HashSet<i64>) -> Option<usize> {
    let end = rows.iter().position(|row| row.id == covered)?;
    let start = end + 1 + rows[end + 1..].iter().position(|row| row.role == "user")?;
    if rows[end + 1..start]
        .iter()
        .any(|row| synced.contains(&row.id))
    {
        return None;
    }
    let complete = match rows.split_last() {
        Some((last, before)) if last.role == "user" => before,
        _ => rows,
    };
    let protected = complete
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| row.role == "user")
        .nth(TAIL_TURNS.checked_sub(1)?)
        .map(|(index, _)| index)?;
    (start <= protected).then_some(start)
}

/// `rows` from `start` on, with `summary` before the first kept message's
/// text and, attached to it, the small documents of the dropped rows that
/// travel whole. Those are the documents the attachment projection keeps
/// whole for its boundary `before`, or for the cut when that comes later
/// ([`attachments::reattached`]), so no more than it allows travel whole.
/// They come from `stored`, the rows as stored before any projection moved
/// a document into a message's text.
pub fn project_rows(
    stored: &[ChatMessageRow],
    rows: &[ChatMessageRow],
    start: usize,
    before: Option<i64>,
    summary: &str,
) -> Vec<ChatMessageRow> {
    let at = |id: i64| stored.iter().position(|row| row.id == id);
    let cut = rows.get(start).and_then(|row| at(row.id)).unwrap_or(0);
    let end = before
        .and_then(at)
        .map_or(cut, |boundary| boundary.max(cut));
    let whole = attachments::reattached(&stored[..end]);
    let dropped: HashSet<i64> = rows[..start].iter().map(|row| row.id).collect();
    let carried: Vec<_> = stored
        .iter()
        .filter(|row| row.role == "user" && dropped.contains(&row.id))
        .flat_map(|row| {
            row.attachments
                .iter()
                .filter(|record| whole.contains(&(row.id, record.id.as_str())))
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect();
    let mut kept = rows[start..].to_vec();
    if let Some(first) = kept.first_mut() {
        first.content = prompt::inline(summary, &first.content);
        first.attachments.splice(0..0, carried);
    }
    kept
}

/// Everything a summary decision reads about one conversation, from one
/// version of its history.
pub struct Snapshot {
    /// The message rows as stored, before any projection.
    pub stored: Vec<ChatMessageRow>,
    /// The synced messages with their row ids, in sync order.
    pub exported: Vec<(i64, MessageRecord)>,
    pub entry: Option<store::Entry>,
    /// The attachment projection's boundary.
    pub before: Option<i64>,
}

impl Snapshot {
    /// Reads every part inside one read transaction, so a merge or an edit
    /// lands either before all of it or after all of it.
    pub fn read(conn: &Connection, conversation_id: i64) -> Option<Self> {
        let tx = conn.unchecked_transaction().ok()?;
        let stored = chat_store::list_messages(&tx, conversation_id).ok()?;
        let exported = chat_store::export_messages_with_ids(&tx, conversation_id).ok()?;
        let entry = store::load(&tx, conversation_id);
        let before = super::boundary::load(&tx, conversation_id);
        tx.commit().ok()?;
        Some(Self {
            stored,
            exported,
            entry,
            before,
        })
    }

    /// The synced messages, in sync order.
    pub fn messages(&self) -> Vec<MessageRecord> {
        self.exported
            .iter()
            .map(|(_, message)| message.clone())
            .collect()
    }

    /// The row ids of the synced messages.
    pub fn synced(&self) -> HashSet<i64> {
        self.exported.iter().map(|(id, _)| *id).collect()
    }
}

/// The stored summary of `snapshot` and where it cuts `rows` ([`cut`]).
/// `Stale` when its covered messages changed; the caller decides whether
/// to drop it.
pub fn usable(
    snapshot: &Snapshot,
    rows: &[ChatMessageRow],
) -> Result<(store::Summary, usize), Outcome> {
    let summary = snapshot
        .entry
        .as_ref()
        .and_then(|entry| entry.summary.clone())
        .ok_or(Outcome::Missing)?;
    let covered = snapshot
        .exported
        .iter()
        .find(|(_, message)| message.uuid == summary.covers_until_uuid)
        .map(|(id, _)| *id);
    let Some(covered) = covered.filter(|_| sync::matches(&summary, &snapshot.messages())) else {
        return Err(Outcome::Stale);
    };
    let start = cut(rows, covered, &snapshot.synced()).ok_or(Outcome::Unusable)?;
    Ok((summary, start))
}

/// The rows of one request with the stored summary applied when the
/// request reaches [`APPLY_AT_PERCENT`] of `window`. `measure` gives the
/// request tokens of a set of rows. A summary that no longer matches the
/// conversation's synced messages is dropped.
pub fn apply(
    conn: &Connection,
    conversation_id: i64,
    rows: Vec<ChatMessageRow>,
    window: Option<u64>,
    mut measure: impl FnMut(&[ChatMessageRow]) -> u64,
) -> (Vec<ChatMessageRow>, Outcome) {
    let Some(window) = window else {
        return (rows, Outcome::Below);
    };
    let full = measure(&rows);
    if !reaches(full, window, APPLY_AT_PERCENT) {
        return (rows, Outcome::Below);
    }
    let Some(snapshot) = Snapshot::read(conn, conversation_id) else {
        return (rows, Outcome::Missing);
    };
    let (rows, outcome) = apply_to(&snapshot, rows, window, full, measure);
    if outcome == Outcome::Stale {
        let _ = store::invalidate(conn, conversation_id, store::Cause::Sync);
    }
    (rows, outcome)
}

/// [`apply`] over `snapshot` for rows of `full` tokens that reach the
/// threshold. Writes nothing: a `Stale` summary is left to the caller.
pub fn apply_to(
    snapshot: &Snapshot,
    rows: Vec<ChatMessageRow>,
    window: u64,
    full: u64,
    mut measure: impl FnMut(&[ChatMessageRow]) -> u64,
) -> (Vec<ChatMessageRow>, Outcome) {
    let (summary, start) = match usable(snapshot, &rows) {
        Ok(usable) => usable,
        Err(outcome) => return (rows, outcome),
    };
    let projected = project_rows(
        &snapshot.stored,
        &rows,
        start,
        snapshot.before,
        &summary.summary,
    );
    let after = measure(&projected);
    let freed = percent(full.saturating_sub(after), window);
    (projected, Outcome::Applied { freed })
}

/// [`apply`] for a chat request, recording what happened.
pub fn for_request(
    conn: &Connection,
    profile_id: &str,
    conversation_id: i64,
    rows: Vec<ChatMessageRow>,
    window: Option<u64>,
    measure: impl FnMut(&[ChatMessageRow]) -> u64,
) -> Vec<ChatMessageRow> {
    let (rows, outcome) = apply(conn, conversation_id, rows, window, measure);
    let event = match outcome {
        Outcome::Below => None,
        Outcome::Applied { freed } => Some(("applied", None, Some(freed))),
        Outcome::Missing => Some(("fallback", Some("missing"), None)),
        Outcome::Stale => Some(("fallback", Some("stale"), None)),
        Outcome::Unusable => Some(("fallback", Some("unusable"), None)),
    };
    if let Some((stage, reason, freed)) = event {
        crate::telemetry::record(
            Some(profile_id),
            crate::telemetry::context_compaction(stage, reason, freed),
        );
    }
    rows
}
