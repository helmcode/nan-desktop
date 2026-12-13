//! `subagent_runs`: one row per run in the realm's `chat.db`, written
//! before the child's first request, updated per round and settled once.
//! The transcript is device-local and capped; rows are pruned 30 days
//! after their last update.

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

/// Bytes the stored transcript of one run may take.
pub const TRANSCRIPT_CAP_BYTES: usize = 64 * 1024;

/// Days a run row is kept after its last update.
pub const RETENTION_DAYS: u32 = 30;

/// The report of a run whose result could not be written.
pub const UNSAVED_TEXT: &str = "The subagent finished, but its result could not be saved.";

/// The report of a run the app closed on or a realm switch aborted.
pub const INTERRUPTED_TEXT: &str =
    "It was interrupted before it finished; its work did not complete.";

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

    /// The status a row stores.
    pub fn parse(stored: &str) -> Option<Status> {
        [
            Status::Running,
            Status::Completed,
            Status::Error,
            Status::Cancelled,
            Status::Interrupted,
        ]
        .into_iter()
        .find(|status| status.as_str() == stored)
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
/// Returns whether this call settled it.
pub fn settle(
    conn: &Connection,
    run_id: i64,
    settled: &Settled<'_>,
) -> Result<bool, rusqlite::Error> {
    let changed = conn.execute(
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
    Ok(changed == 1)
}

/// SQL that holds for a settled run with its report stored that no
/// request has carried.
const UNDELIVERED: &str = "delivered = 0 AND status IN ('completed', 'error', 'interrupted')
     AND COALESCE(result, error) IS NOT NULL";

/// SQL that holds when the run `subagent_runs.id` has its
/// `subagent_result` row ([`super::child::result_prefix`]) in its
/// conversation, at transcript position `min_position` or later.
/// [`super::child::RESULT_START`] is a constant without `'`, so it is
/// safe inside the SQL literal.
fn result_row_exists(min_position: &str) -> String {
    let prefix = format!(
        "'{}' || subagent_runs.id || '\" '",
        super::child::RESULT_START
    );
    format!(
        "EXISTS (SELECT 1 FROM messages m
             WHERE m.conversation_id = subagent_runs.conversation_id
               AND COALESCE(m.sync_position, m.id) >= {min_position} AND m.role = '{}'
               AND substr(m.content, 1, length({prefix})) = {prefix})",
        super::RESULT_ROLE
    )
}

/// Whether the conversation holds a settled result that no request has
/// carried yet: a `completed`, `error` or `interrupted` run with its report
/// stored, `delivered = 0` and its `subagent_result` row in the history
/// (a result whose row is gone gets it back from the recovery sweep).
pub fn pending(conn: &Connection, conversation_id: i64) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM subagent_runs
                 WHERE conversation_id = ?1 AND {UNDELIVERED} AND {})",
            result_row_exists("0")
        ),
        [conversation_id],
        |row| row.get(0),
    )
}

/// Mark the runs whose result entered a request as delivered. Returns how
/// many were not marked before.
pub fn mark_delivered(conn: &Connection, run_ids: &[i64]) -> Result<usize, rusqlite::Error> {
    conn.prepare_cached(
        "UPDATE subagent_runs SET delivered = 1
         WHERE delivered = 0 AND id IN (SELECT value FROM json_each(?1))",
    )?
    .execute([id_list(run_ids)?])
}

/// `run_ids` as a JSON array, for `json_each`.
fn id_list(run_ids: &[i64]) -> Result<String, rusqlite::Error> {
    serde_json::to_string(run_ids)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
}

/// The history of the conversation is cut at position `from_position` (an edit
/// replaces it and every later message): the runs whose `subagent_result`
/// row goes with it are marked delivered, so neither a wake-up nor the
/// recovery sweep brings back a result the user discarded. That includes
/// a run launched before the cut whose row was stored after it: the edit
/// discards that result too, while a run of the same kind that ends after
/// the edit still delivers. Call it before the rows are deleted, in the
/// same transaction.
pub fn forget_from(
    conn: &Connection,
    conversation_id: i64,
    from_position: i64,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        &format!(
            "UPDATE subagent_runs SET delivered = 1
             WHERE conversation_id = ?1 AND delivered = 0
               AND {}",
            result_row_exists("?2")
        ),
        rusqlite::params![conversation_id, from_position],
    )?;
    Ok(())
}

/// Recorded parent replies by run id for one conversation.
pub fn run_parents(
    conn: &Connection,
    conversation_id: i64,
) -> rusqlite::Result<std::collections::HashMap<i64, i64>> {
    conn.prepare_cached(
        "SELECT id, parent_message_id FROM subagent_runs
         WHERE conversation_id = ?1 AND parent_message_id IS NOT NULL",
    )?
    .query_map([conversation_id], |row| Ok((row.get(0)?, row.get(1)?)))?
    .collect()
}

/// A synced revision keeps its row id. Cancel its running children in the
/// same transaction so settlement and recovery cannot append stale reports.
pub fn cancel_for_revised_parents(
    conn: &Connection,
    conversation_id: i64,
    message_ids: &[i64],
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE subagent_runs
         SET status = 'cancelled', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE conversation_id = ?1 AND status = 'running'
           AND parent_message_id IN (SELECT value FROM json_each(?2))",
        rusqlite::params![conversation_id, id_list(message_ids)?],
    )?;
    Ok(())
}

/// Find the runs whose parent replies the committed edit removed.
/// Synced message ids need not follow transcript order.
pub fn running_without_parent(
    conn: &Connection,
    conversation_id: i64,
) -> Result<Vec<i64>, rusqlite::Error> {
    conn.prepare_cached(
        "SELECT r.id FROM subagent_runs r
         WHERE r.conversation_id = ?1 AND r.status = 'running' AND r.parent_message_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = r.parent_message_id)
         ORDER BY r.id",
    )?
    .query_map([conversation_id], |row| row.get(0))?
    .collect()
}

/// The runs among `run_ids` already marked delivered.
pub fn delivered_among(
    conn: &Connection,
    run_ids: &[i64],
) -> Result<std::collections::HashSet<i64>, rusqlite::Error> {
    conn.prepare_cached(
        "SELECT id FROM subagent_runs
         WHERE delivered = 1 AND id IN (SELECT value FROM json_each(?1))",
    )?
    .query_map([id_list(run_ids)?], |row| row.get(0))?
    .collect()
}

/// Whether the reply that launched the run is no longer in the history
/// (an edit cut it). A run without a parent reply, or with no row, is not.
pub fn parent_gone(conn: &Connection, run_id: i64) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT r.parent_message_id IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = r.parent_message_id)
         FROM subagent_runs r WHERE r.id = ?1",
        [run_id],
        |row| row.get(0),
    )
    .optional()
    .map(|gone| gone.unwrap_or(false))
}

/// The highest run id the database ever handed out (ids are never reused).
pub fn last_run_id(conn: &Connection) -> Result<i64, rusqlite::Error> {
    conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM sqlite_sequence WHERE name = 'subagent_runs'",
        [],
        |row| row.get(0),
    )
}

/// A run whose result no request has carried and whose `subagent_result`
/// row is missing, as the recovery sweep leaves it: settled, with the
/// report that row holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undelivered {
    pub run_id: i64,
    pub conversation_id: i64,
    pub agent: String,
    pub description: String,
    pub model: String,
    pub status: Status,
    pub report: String,
}

/// The recovery sweep's store step: `running` rows up to run id `cutoff`
/// and not in `live` become `interrupted`, an `interrupted` row without a report gets
/// [`INTERRUPTED_TEXT`], and every settled run with `delivered = 0` and
/// no `subagent_result` row in its conversation is returned, oldest first.
pub fn sweep(
    conn: &Connection,
    live: &std::collections::HashSet<i64>,
    cutoff: i64,
) -> Result<Vec<Undelivered>, rusqlite::Error> {
    let running: Vec<i64> = conn
        .prepare("SELECT id FROM subagent_runs WHERE status = 'running' AND id <= ?1")?
        .query_map([cutoff], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for run_id in running.iter().filter(|id| !live.contains(id)) {
        conn.execute(
            "UPDATE subagent_runs
             SET status = 'interrupted', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id = ?1 AND status = 'running'",
            [run_id],
        )?;
    }
    conn.execute(
        "UPDATE subagent_runs SET error = ?1
         WHERE status = 'interrupted' AND error IS NULL",
        [INTERRUPTED_TEXT],
    )?;
    let mut statement = conn.prepare(&format!(
        "SELECT id, conversation_id, agent, description, model, status, COALESCE(result, error)
         FROM subagent_runs
         WHERE {UNDELIVERED} AND NOT {}
         ORDER BY id",
        result_row_exists("0")
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    let mut undelivered = Vec::new();
    for row in rows {
        let (run_id, conversation_id, agent, description, model, status, report) = row?;
        if let Some(status) = Status::parse(&status) {
            undelivered.push(Undelivered {
                run_id,
                conversation_id,
                agent,
                description,
                model,
                status,
                report,
            });
        }
    }
    Ok(undelivered)
}

/// The status a run row holds, if the row exists.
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
