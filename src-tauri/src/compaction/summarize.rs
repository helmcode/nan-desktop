//! Preparing a summary in the background. After a completed reply whose
//! next request reaches [`PREPARE_AT_PERCENT`] of the usable window, with
//! no child running or waiting to be delivered, no other summary of the
//! conversation in flight and the conversation grown by
//! [`HYSTERESIS_PERCENT`] of the window since the last preparation (and
//! since the last failure, after failures in a row: [`breaker`]), the
//! same model gets the chat's own prefix and the synced messages before
//! the literal tail, with every attachment reduced to its name and id,
//! then [`prompt::PROMPT`]. The request runs for the account of the
//! turn's realm folder, read when the turn started ([`Owner::for_turn`]),
//! and stops when that account signs out or changes ([`abort_all`]). An
//! empty, cut or too small answer is dropped, and so is one the
//! conversation changed under; a good one is stored and uploaded by the
//! next sync. Nothing waits for it and nothing of it reaches the window.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use super::project::{self, TAIL_TURNS};
use super::{attachments, breaker, percent, prompt, reaches, store, sync};
use crate::chat_store::{self, ChatMessageRow};
use crate::context::{estimate, usage};

/// Share of the usable window, in percent, from which a reply prepares a
/// summary.
pub const PREPARE_AT_PERCENT: u64 = 65;
/// Growth, in percent of the usable window, between two preparations.
pub const HYSTERESIS_PERCENT: u64 = 15;
/// Least a summary must free, in percent of the usable window.
pub const MIN_FREED_PERCENT: u64 = 10;
/// Older turns join the tail while it stays within this many tokens.
pub const TAIL_MAX_TOKENS: u64 = 15_000;
/// Overall timeout of one summary request.
pub const SUMMARY_TIMEOUT_SECS: u64 = 180;

/// Conversations with a summary request in flight, by data folder.
static IN_FLIGHT: LazyLock<Mutex<HashSet<(PathBuf, i64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// One conversation's slot in [`IN_FLIGHT`], freed on drop.
struct Flight((PathBuf, i64));

impl Flight {
    fn take(dir: &Path, conversation_id: i64) -> Option<Self> {
        let key = (dir.to_path_buf(), conversation_id);
        let taken = IN_FLIGHT.lock().ok()?.insert(key.clone());
        taken.then(|| Flight(key))
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        if let Ok(mut set) = IN_FLIGHT.lock() {
            set.remove(&self.0);
        }
    }
}

/// Advances each time the signed-in account changes or signs out.
static SESSION: AtomicU64 = AtomicU64::new(0);

/// Summary requests running in the background.
static TASKS: LazyLock<Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// The account a summary request runs for: the vault account of the key
/// of the user bound to the profile, and the session it was planned in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub account: String,
    pub session: u64,
}

impl Owner {
    /// `account` in the current session.
    pub fn bound(account: String) -> Self {
        Owner {
            account,
            session: SESSION.load(Ordering::SeqCst),
        }
    }

    /// The account bound to `profile_id` now; `None` when signed out.
    pub fn now(profile_id: &str) -> Option<Self> {
        Some(Self::bound(crate::realm::accounts(profile_id)?.0))
    }

    /// The owner of a turn that reads and writes the realm folder `dir`:
    /// the account bound to `profile_id`, when its realm is `dir`, in the
    /// current session. The session is read first: an account change
    /// advances it ([`abort_all`]) before it binds the next user, so an
    /// owner read across a change never matches the account bound after it.
    /// `None` when `dir` is not the bound user's realm.
    pub fn for_turn(dir: &Path, profile_id: &str) -> Option<Self> {
        let session = SESSION.load(Ordering::SeqCst);
        let (realm, key) = crate::realm::binding_in(crate::realm::root_of(dir), profile_id)?;
        (realm == dir).then(|| Owner {
            account: crate::profile::key_account(&key),
            session,
        })
    }
}

/// Run `job` in the background until it settles or [`abort_all`] stops it.
pub fn spawn(job: Job) {
    let task = tauri::async_runtime::spawn(job.run());
    if let Ok(mut tasks) = TASKS.lock() {
        tasks.retain(|task| !task.inner().is_finished());
        tasks.push(task);
    }
}

/// Stop every summary request: the account changed or signed out. A job
/// planned before this call never sends.
pub fn abort_all() {
    SESSION.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut tasks) = TASKS.lock() {
        for task in tasks.drain(..) {
            task.abort();
        }
    }
}

/// Whether children of the conversation are running or hold a result no
/// request has carried yet.
pub fn busy(app: &AppHandle, conn: &Connection, conversation_id: i64) -> bool {
    let state = app.try_state::<crate::subagents::SubagentState>();
    children_busy(state.as_deref(), conn, conversation_id)
}

/// [`busy`] over the app's subagent registry, when it has one. A result
/// that cannot be checked counts as waiting.
pub fn children_busy(
    state: Option<&crate::subagents::SubagentState>,
    conn: &Connection,
    conversation_id: i64,
) -> bool {
    state.is_some_and(|state| state.has_runs(conversation_id))
        || crate::subagents::store::pending(conn, conversation_id).unwrap_or(true)
}

/// The reply that just completed.
pub struct Reply<'a> {
    pub conn: &'a Connection,
    pub dir: &'a Path,
    pub profile_id: &'a str,
    pub conversation_id: i64,
    pub model: &'a str,
    /// The tools the chat declared.
    pub tools: &'a [Value],
    /// Whether children are running or waiting ([`busy`]), asked only
    /// once the model's window and the turn's owner are known.
    pub busy: &'a dyn Fn() -> bool,
    /// The owner read when the turn started ([`Owner::for_turn`]).
    pub owner: Option<&'a Owner>,
}

/// A summary request ready to send.
pub struct Job {
    pub(super) dir: PathBuf,
    pub(super) profile_id: String,
    pub(super) owner: Owner,
    pub(super) conversation_id: i64,
    pub(super) model: String,
    pub(super) body: Value,
    pub(super) plain: Value,
    pub(super) covers_until_uuid: uuid::Uuid,
    pub(super) covers_hash: String,
    /// [`store::Entry::invalidations`] when it was planned.
    pub(super) invalidations: u64,
    pub(super) window: u64,
    /// Request tokens without any summary.
    pub(super) full: u64,
    /// Request tokens as the next request would send them now.
    pub(super) current: u64,
    /// Request tokens with this summary applied, before the summary text.
    pub(super) rest: u64,
    _flight: Flight,
}

/// Position in `rows` where the literal tail starts: the user message
/// that opens the [`TAIL_TURNS`]-th newest turn, moved back by whole turns
/// while the tail stays within [`TAIL_MAX_TOKENS`]. `None` when the
/// conversation has no turn before it.
pub fn tail_start(rows: &[ChatMessageRow]) -> Option<usize> {
    let previous = |end: usize| rows[..end].iter().rposition(|row| row.role == "user");
    let mut start = super::nth_newest_user(rows, TAIL_TURNS)?;
    let mut earlier = previous(start)?;
    // The oldest turn never joins the tail: something stays to summarize.
    while let Some(before) = previous(earlier) {
        let tail = usage::request(
            &crate::turn::history_messages(&rows[earlier..], false, None),
            &[],
        );
        if tail > TAIL_MAX_TOKENS {
            break;
        }
        (start, earlier) = (earlier, before);
    }
    Some(start)
}

/// `rows` with every attachment reduced to a line with its name and id:
/// what a summary request carries of documents and images. The name is
/// quoted on one line: control characters become spaces, and quotes and
/// backslashes are escaped.
fn names_only<'a>(rows: impl Iterator<Item = &'a ChatMessageRow>) -> Vec<ChatMessageRow> {
    rows.cloned()
        .map(|mut row| {
            for record in std::mem::take(&mut row.attachments) {
                let kind = if record.kind.is_image() {
                    "Image"
                } else {
                    "Document"
                };
                let name: String = record
                    .name
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                let name = name.replace('\\', "\\\\").replace('"', "\\\"");
                row.content
                    .push_str(&format!("\n[{kind} \"{name}\", id {}]", record.id));
            }
            row
        })
        .collect()
}

/// The summary request for `reply`, or `None` when none is due or the
/// turn had no owner. `compose` builds the chat's messages for a set of
/// rows, with or without replayed tool traces.
pub fn plan(
    reply: Reply<'_>,
    compose: impl Fn(&[ChatMessageRow], bool) -> Vec<Value>,
) -> Option<Job> {
    let window = usage::useful_window(&crate::models::catalog(), reply.model)?;
    let owner = reply.owner.cloned()?;
    plan_within(reply, window, owner, compose)
}

/// [`plan`] for a usable window of `window` tokens, run for `owner`.
pub(super) fn plan_within(
    reply: Reply<'_>,
    window: u64,
    owner: Owner,
    compose: impl Fn(&[ChatMessageRow], bool) -> Vec<Value>,
) -> Option<Job> {
    if (reply.busy)() {
        return None;
    }
    // One read of the history; the job's body, hash and generation all
    // come from it, and composing and measuring run after it closed.
    let snapshot = project::Snapshot::read(reply.conn, reply.conversation_id)?;
    let stored = &snapshot.stored;
    let mut rows = stored.clone();
    attachments::explain_synced_documents(&mut rows);
    let rows = attachments::project(&rows, snapshot.before);
    let mut meter = usage::Meter::new(
        reply.dir,
        reply.profile_id,
        reply.conversation_id,
        reply.model,
    );
    let mut measure = |rows: &[ChatMessageRow]| {
        meter.measure(&crate::chat::request_body(
            reply.model,
            &compose(rows, true),
            reply.tools,
        ))
    };
    let full = measure(&rows);
    let entry = snapshot.entry.as_ref();
    let prepared = entry.map_or(0, |entry| entry.prepared_tokens);
    let invalidations = entry.map_or(0, |entry| entry.invalidations);
    if prepared > 0 && !reaches(full.saturating_sub(prepared), window, HYSTERESIS_PERCENT) {
        return None;
    }
    let attempt = breaker::Attempt {
        dir: reply.dir,
        conversation_id: reply.conversation_id,
        model: reply.model,
        invalidations,
    };
    if !breaker::allows(&attempt, full, window) {
        return None;
    }
    let projected = if reaches(full, window, project::APPLY_AT_PERCENT) {
        project::apply_to(&snapshot, &rows, &mut measure).ok()
    } else {
        None
    };
    let (sent, current) = match &projected {
        Some((projected, after)) => (projected.as_slice(), *after),
        None => (rows.as_slice(), full),
    };
    let applied = projected.is_some();
    if !reaches(current, window, PREPARE_AT_PERCENT) {
        return None;
    }
    let tail = tail_start(sent)?;
    let tail_id = sent[tail].id;
    let tail_in_rows = rows.iter().position(|row| row.id == tail_id)?;
    let covered_ids: HashSet<i64> = rows[..tail_in_rows].iter().map(|row| row.id).collect();
    let synced = snapshot.synced();
    let last = snapshot
        .exported
        .iter()
        .take_while(|(id, _)| covered_ids.contains(id))
        .last()?;
    let (covered_row, covers_until_uuid) = (last.0, last.1.uuid);
    let covers_hash = sync::covers_hash(snapshot.messages(), covers_until_uuid)?;
    let start = project::cut(&rows, covered_row, &synced)?;
    let rest = measure(&project::project_rows(
        stored,
        &rows,
        start,
        snapshot.before,
        "",
    ));
    // The summary sees the synced messages only, documents and images by
    // name and id, after the summary already in use.
    let input = names_only(stored.iter().filter(|row| synced.contains(&row.id)));
    let input = if applied {
        let (summary, start) = project::usable(&snapshot, &input).ok()?;
        project::project_rows(&[], &input, start, None, &summary.summary)
    } else {
        input
    };
    let upto = input.iter().position(|row| row.id == tail_id)?;
    let flight = Flight::take(reply.dir, reply.conversation_id)?;
    let history = compose(&input[..upto], false);
    Some(Job {
        dir: reply.dir.to_path_buf(),
        profile_id: reply.profile_id.to_string(),
        owner,
        conversation_id: reply.conversation_id,
        model: reply.model.to_string(),
        body: prompt::request(reply.model, history.clone(), reply.tools, false),
        plain: prompt::request(reply.model, history, reply.tools, true),
        covers_until_uuid,
        covers_hash,
        invalidations,
        window,
        full,
        current,
        rest,
        _flight: flight,
    })
}

/// What one summary request ended in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// Stored; frees this share of the usable window, in percent.
    Prepared(u64),
    /// Dropped for this reason (a `context_compaction` reason).
    Discarded(&'static str),
}

impl Job {
    /// Send the request with the credentials of the account it was planned
    /// for and settle it.
    pub async fn run(self) {
        let Some(base) = crate::chat::inference_base(&self.profile_id) else {
            return;
        };
        let Ok(client) = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(crate::chat::CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(SUMMARY_TIMEOUT_SECS))
            .build()
        else {
            return;
        };
        let profile_id = self.profile_id.clone();
        let bound = || Owner::now(&profile_id);
        let key = |account: &str| {
            crate::chat::non_empty_secret(crate::credentials::store().ok()?, account)
        };
        let (stage, reason, freed) = match self.send(&client, &base, bound, key).await {
            Some(Settled::Prepared(freed)) => ("prepared", None, Some(freed)),
            Some(Settled::Discarded(reason)) => ("discarded", Some(reason), None),
            None => return,
        };
        crate::telemetry::record(
            Some(&profile_id),
            crate::telemetry::context_compaction(stage, reason, freed),
        );
    }

    /// [`Self::complete`] while `bound` (the account bound to the profile
    /// now) is still the one the job was planned for: checked before `key`
    /// reads its credentials and before each request. `None` when it no
    /// longer is.
    pub(super) async fn send(
        self,
        client: &reqwest::Client,
        base: &str,
        bound: impl Fn() -> Option<Owner>,
        key: impl FnOnce(&str) -> Option<String>,
    ) -> Option<Settled> {
        if bound().as_ref() != Some(&self.owner) {
            return None;
        }
        let key = key(&self.owner.account)?;
        let owner = self.owner.clone();
        self.complete(client, base, &key, || bound().as_ref() == Some(&owner))
            .await
    }

    /// Send the request (once more without optional fields when the server
    /// refuses it) while `owns` holds, store a good answer and count the
    /// outcome in the [`breaker`]. `None` when `owns` stopped holding or
    /// the conversation can no longer be read.
    pub(super) async fn complete(
        self,
        client: &reqwest::Client,
        base: &str,
        key: &str,
        owns: impl Fn() -> bool,
    ) -> Option<Settled> {
        if !owns() {
            return None;
        }
        let mut answer = post(client, base, key, &self.body).await;
        if matches!(answer, Err(Some(400 | 422))) {
            if !owns() {
                return None;
            }
            answer = post(client, base, key, &self.plain).await;
        }
        let mut conn = chat_store::open_db(&self.dir).ok()?;
        // The check and the writes share one transaction, so no edit or
        // sync lands between them.
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .ok()?;
        let (dir, model) = (self.dir.clone(), self.model.clone());
        let (conversation_id, invalidations, full) =
            (self.conversation_id, self.invalidations, self.full);
        let settled = self.settle(&tx, answer)?;
        tx.commit().ok()?;
        let attempt = breaker::Attempt {
            dir: &dir,
            conversation_id,
            model: &model,
            invalidations,
        };
        match settled {
            Settled::Prepared(_) => breaker::succeeded(&attempt),
            Settled::Discarded("stale") => {}
            Settled::Discarded(_) => breaker::failed(&attempt, full),
        }
        Some(settled)
    }

    /// Record the attempt and store a good answer, unless the conversation
    /// changed since the job was planned: then nothing is recorded, so the
    /// next reply measures growth from the history as it is now.
    fn settle(self, conn: &Connection, answer: Result<String, Option<u16>>) -> Option<Settled> {
        let id = self.conversation_id;
        let invalidations = store::load(conn, id).map_or(0, |entry| entry.invalidations);
        let messages = chat_store::export_messages(conn, id).ok()?;
        if invalidations != self.invalidations
            || sync::covers_hash(&messages, self.covers_until_uuid).as_deref()
                != Some(self.covers_hash.as_str())
        {
            return Some(Settled::Discarded("stale"));
        }
        // An answer or a refusal counts as an attempt; no answer at all
        // does not.
        if !matches!(answer, Err(None)) {
            store::note_attempt(conn, id, self.full).ok()?;
        }
        let Ok(text) = answer else {
            return Some(Settled::Discarded("failed"));
        };
        let summary = match prompt::parse(&text) {
            Ok(summary) => summary,
            Err(prompt::Rejected::Empty) => return Some(Settled::Discarded("empty")),
            Err(prompt::Rejected::Cut) => return Some(Settled::Discarded("cut")),
            Err(prompt::Rejected::Malformed) => return Some(Settled::Discarded("failed")),
        };
        let inline = estimate::tokens(prompt::inline(&summary, "").chars().count()) as u64;
        let freed = self
            .current
            .saturating_sub(self.rest.saturating_add(inline));
        if !reaches(freed, self.window, MIN_FREED_PERCENT) {
            return Some(Settled::Discarded("small"));
        }
        let summary = store::Summary {
            covers_until_uuid: self.covers_until_uuid,
            covers_hash: self.covers_hash,
            summary,
            model: self.model,
            created_at: crate::telemetry::rfc3339(std::time::SystemTime::now()),
        };
        store::save(conn, id, &summary, self.full).ok()?;
        Some(Settled::Prepared(percent(freed, self.window)))
    }
}

/// The answer body of one non-streaming request; `Err(Some(status))` for a
/// refusal, `Err(None)` when no answer came.
async fn post(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    body: &Value,
) -> Result<String, Option<u16>> {
    let response = client
        .post(format!("{base}/chat/completions"))
        .bearer_auth(key)
        .json(body)
        .send()
        .await
        .map_err(|_| None)?;
    let status = response.status();
    if !status.is_success() {
        return Err(Some(status.as_u16()));
    }
    response.text().await.map_err(|_| None)
}
