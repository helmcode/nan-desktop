use crate::chat::{ErrorKind, persist_turn_end};
use crate::chat_store::{self, WebSource};
use crate::turn::{self, TurnEndReason};

/// Finalize the assistant row and return the reason and any recoverable
/// error for the done event. Failed turns discard the in-progress row.
pub(crate) fn finish_turn(
    conn: &rusqlite::Connection,
    conversation_id: i64,
    row: Option<i64>,
    accumulated: &str,
    sources: &[WebSource],
    completed_calls: usize,
    outcome: Result<TurnEndReason, ErrorKind>,
) -> Result<(TurnEndReason, Option<ErrorKind>), ErrorKind> {
    let Some(row) = row else {
        outcome?;
        return Err(ErrorKind::Protocol);
    };
    // A completed round can exceed the replay budget and leave no trace.
    let (reason, kept_error) = match outcome {
        Err(kind) if turn::keeps_reply_on_error(kind, completed_calls > 0) => {
            (TurnEndReason::Interrupted, Some(kind))
        }
        Err(kind) => {
            let _ = chat_store::delete_message(conn, row);
            return Err(kind);
        }
        // A clean stream with only skipped calls can still carry visible text.
        Ok(TurnEndReason::Interrupted) => (TurnEndReason::Interrupted, Some(ErrorKind::Protocol)),
        Ok(reason) => {
            if let Some(kind) = turn::cut_outcome(Some(reason), accumulated, completed_calls == 0) {
                let _ = chat_store::delete_message(conn, row);
                return Err(kind);
            }
            (reason, None)
        }
    };
    persist_turn_end(conn, conversation_id, row, accumulated, sources, reason)
        .map_err(|_| ErrorKind::Protocol)?;
    Ok((reason, kept_error))
}
