use crate::agent_loop::End;
use crate::chat::{ErrorKind, persist_turn_end};
use crate::chat_store::{self, WebSource};
use crate::turn::TurnEndReason;

/// Finalize the assistant row and return the reason and any recoverable
/// error for the done event. Failed turns discard the in-progress row.
pub(crate) fn finish_turn(
    conn: &rusqlite::Connection,
    conversation_id: i64,
    accumulated: &str,
    sources: &[WebSource],
    end: End,
) -> Result<(TurnEndReason, Option<ErrorKind>), ErrorKind> {
    let (row, reason, kept_error) = match end {
        End::Failed { reply, kind } => {
            if let Some(row) = reply {
                let _ = chat_store::delete_message(conn, row);
            }
            return Err(kind);
        }
        End::Kept {
            reply,
            reason,
            error,
        } => (reply, reason, error),
    };
    persist_turn_end(conn, conversation_id, row, accumulated, sources, reason)
        .map_err(|_| ErrorKind::Protocol)?;
    Ok((reason, kept_error))
}
