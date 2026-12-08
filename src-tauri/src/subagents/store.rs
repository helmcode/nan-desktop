//! `subagent_runs`: one row per run in the realm's `chat.db`, written
//! before the child's first request, updated per round and settled once.
//! The transcript is device-local and capped; rows are pruned 30 days
//! after their last update.

use rusqlite::Connection;
use serde_json::Value;

/// Bytes the stored transcript of one run may take.
pub const TRANSCRIPT_CAP_BYTES: usize = 64 * 1024;

/// Days a run row is kept after its last update.
pub const RETENTION_DAYS: u32 = 30;

/// How a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Completed,
    Error,
    Cancelled,
    Interrupted,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Completed => "completed",
            Status::Error => "error",
            Status::Cancelled => "cancelled",
            Status::Interrupted => "interrupted",
        }
    }
}

/// Create the table and its index if missing. Called on every database
/// open, next to the other schema steps.
pub fn migrate(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS subagent_runs (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
             parent_message_id INTEGER,
             agent TEXT NOT NULL,
             description TEXT NOT NULL DEFAULT '',
             model TEXT NOT NULL,
             status TEXT NOT NULL DEFAULT 'running',
             rounds INTEGER NOT NULL DEFAULT 0,
             tool_calls INTEGER NOT NULL DEFAULT 0,
             result TEXT,
             error TEXT,
             transcript TEXT,
             delivered INTEGER NOT NULL DEFAULT 0,
             created_at TEXT NOT NULL,
             updated_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_subagent_runs_conversation
             ON subagent_runs(conversation_id, id);",
    )?;
    Ok(())
}

/// Delete the runs not updated for [`RETENTION_DAYS`]. Returns how many.
pub fn prune(conn: &Connection) -> Result<usize, rusqlite::Error> {
    conn.execute(
        "DELETE FROM subagent_runs
         WHERE updated_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?1)",
        [format!("-{RETENTION_DAYS} days")],
    )
}

/// What a new run row records.
pub struct NewRun<'a> {
    pub conversation_id: i64,
    pub parent_message_id: Option<i64>,
    pub agent: &'a str,
    pub description: &'a str,
    pub model: &'a str,
}

/// Insert a `running` row and return its id (the run id).
pub fn insert_run(conn: &Connection, run: &NewRun<'_>) -> Result<i64, rusqlite::Error> {
    conn.execute(
        "INSERT INTO subagent_runs
             (conversation_id, parent_message_id, agent, description, model, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5,
                 strftime('%Y-%m-%dT%H:%M:%fZ','now'), strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        rusqlite::params![
            run.conversation_id,
            run.parent_message_id,
            run.agent,
            run.description,
            run.model
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Store a running run's counters and transcript after a round.
pub fn progress(
    conn: &Connection,
    run_id: i64,
    rounds: usize,
    tool_calls: usize,
    transcript: &str,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE subagent_runs
         SET rounds = ?2, tool_calls = ?3, transcript = ?4,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE id = ?1 AND status = 'running'",
        rusqlite::params![
            run_id,
            i64::try_from(rounds).unwrap_or(i64::MAX),
            i64::try_from(tool_calls).unwrap_or(i64::MAX),
            transcript
        ],
    )?;
    Ok(())
}

/// How a run ended, as stored.
pub struct Settled<'a> {
    pub status: Status,
    pub rounds: usize,
    pub tool_calls: usize,
    pub result: Option<&'a str>,
    pub error: Option<&'a str>,
    /// `None` keeps the transcript of the last round.
    pub transcript: Option<&'a str>,
}

/// Settle a running run. A run that already settled is left as it is.
pub fn settle(
    conn: &Connection,
    run_id: i64,
    settled: &Settled<'_>,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE subagent_runs
         SET status = ?2, rounds = ?3, tool_calls = ?4, result = ?5, error = ?6,
             transcript = COALESCE(?7, transcript),
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE id = ?1 AND status = 'running'",
        rusqlite::params![
            run_id,
            settled.status.as_str(),
            i64::try_from(settled.rounds).unwrap_or(i64::MAX),
            i64::try_from(settled.tool_calls).unwrap_or(i64::MAX),
            settled.result,
            settled.error,
            settled.transcript
        ],
    )?;
    Ok(())
}

/// The status a run row holds, if the row exists.
#[cfg(test)]
pub fn status_of(conn: &Connection, run_id: i64) -> Option<String> {
    conn.query_row(
        "SELECT status FROM subagent_runs WHERE id = ?1",
        [run_id],
        |row| row.get(0),
    )
    .ok()
}

/// The child's exchange as OpenAI-shaped messages (the prompt, the tool
/// rounds, the final text), at most [`TRANSCRIPT_CAP_BYTES`]: the oldest
/// rounds go first; the last round, the prompt and the result stay, and
/// only when they alone are over the cap are the prompt and then the result
/// shortened.
pub fn transcript(prompt: &str, trace: &[Value], result: Option<&str>) -> String {
    let rounds = split_rounds(trace);
    let mut first = 0;
    loop {
        let kept: Vec<Value> = rounds[first..].iter().flatten().cloned().collect();
        let encoded = encode(prompt, &kept, result);
        if encoded.len() <= TRANSCRIPT_CAP_BYTES {
            return encoded;
        }
        if first + 1 >= rounds.len() {
            return shrink(prompt, &kept, result);
        }
        first += 1;
    }
}

fn encode(prompt: &str, trace: &[Value], result: Option<&str>) -> String {
    let mut messages = vec![serde_json::json!({ "role": "user", "content": prompt })];
    messages.extend(trace.iter().cloned());
    if let Some(result) = result {
        messages.push(serde_json::json!({ "role": "assistant", "content": result }));
    }
    Value::Array(messages).to_string()
}

/// The trace split at each assistant message (one round each).
fn split_rounds(trace: &[Value]) -> Vec<Vec<Value>> {
    let mut rounds: Vec<Vec<Value>> = Vec::new();
    for message in trace {
        let starts = message["role"] == "assistant";
        match rounds.last_mut() {
            Some(round) if !starts => round.push(message.clone()),
            _ => rounds.push(vec![message.clone()]),
        }
    }
    rounds
}

/// The last round alone is over the cap: halve the prompt, then the
/// result, until it fits (the last round is never cut).
fn shrink(prompt: &str, trace: &[Value], result: Option<&str>) -> String {
    let mut prompt = prompt.to_string();
    let mut result = result.map(str::to_string);
    loop {
        let encoded = encode(&prompt, trace, result.as_deref());
        if encoded.len() <= TRANSCRIPT_CAP_BYTES {
            return encoded;
        }
        let prompt_len = prompt.chars().count();
        if prompt_len > 64 {
            prompt = halve(&prompt);
            continue;
        }
        match result.as_deref() {
            Some(text) if text.chars().count() > 64 => result = Some(halve(text)),
            _ => return encoded,
        }
    }
}

fn halve(text: &str) -> String {
    let keep = text.chars().count() / 2;
    let mut cut: String = text.chars().take(keep).collect();
    cut.push_str("\n… (truncated)");
    cut
}
