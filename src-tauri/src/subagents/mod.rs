//! Subagents: the `task` tool lets the parent model delegate work to a
//! child agent that runs in the background on the shared agent loop, with
//! its own context, a built-in agent's tools and a 20-round budget.
//!
//! A child's result is stored as a `subagent_result` message row, then
//! queued in the conversation's inbox, which the running parent turn drains
//! between rounds. When no turn is running the core starts one by itself
//! (the wake-up turn, [`wake`]) over the stored history. A run is marked
//! `delivered` once its result entered a request; the recovery sweep on
//! realm open gives undelivered runs their row without starting a turn.
//! Stop on the conversation, deleting it, a per-run Stop and a realm switch
//! abort children; a stopped run delivers nothing and wakes nothing, and
//! after a Stop or a delete no wake-up starts for results that were
//! already stored: they ride with the user's next message.

pub mod agents;
pub mod child;
pub mod events;
pub mod prompts;
pub mod registry;
pub mod store;
#[cfg(test)]
mod tests;
pub mod wake;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::chat::{self, ErrorKind};
use crate::chat_store::{self, ChatMessageRow};
use crate::process::Owner;
use crate::skills::{load_tool, scope::Scope, session::ReplySkills};
use agents::{Agent, ToolError};
use child::{ChildHost, ChildIo, Failure, Progress, Settlement};
use events::{DonePayload, Phase, UpdatePayload};
pub use prompts::tool_definition;
pub use registry::SubagentState;
use registry::{InboxItem, Refused, Run, Ticket};
use store::Status;

/// The tool's name.
pub const TOOL_NAME: &str = "task";

/// The role of a stored child result. Replayed to the model as a user
/// message; never exported or synced.
pub const RESULT_ROLE: &str = "subagent_result";

/// The parent turn that makes a `task` call.
pub struct Parent {
    pub skills: Arc<ReplySkills>,
    /// The attachment reader is available before history projection.
    pub has_documents: bool,
    /// The realm folder of the conversation's `chat.db`.
    pub dir: PathBuf,
    pub profile_id: String,
    pub conversation_id: i64,
    /// The model the parent turn runs on.
    pub model: String,
    /// The parent's assistant reply, once it exists.
    pub message_id: Option<i64>,
}

/// Run a `task` call: validate it, store the run and start the child in
/// the background. Returns the tool-message content at once.
pub fn launch(app: &AppHandle, parent: Parent, arguments: &str) -> String {
    match start(app, parent, arguments) {
        Ok((run_id, agent)) => serde_json::json!({
            "ok": true,
            "run_id": run_id,
            "status": Status::Running.as_str(),
            "agent": agent.name(),
            "message": "The subagent runs in the background. Its result arrives as a <subagent-result> message when it finishes. Do not sleep, poll, or check on it: keep working on other things, or end your turn."
        })
        .to_string(),
        Err(error) => error.to_json(),
    }
}

/// Who a run is: its id, and the parent's profile and conversation. Its
/// file actions are proposed under that conversation (the approval card
/// shows in the parent chat, under the conversation's grants), with the
/// run owning the commands they start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunScope {
    pub run_id: i64,
    pub conversation_id: i64,
    pub profile_id: String,
}

impl RunScope {
    pub fn new(parent: &Parent, run_id: i64) -> Self {
        RunScope {
            run_id,
            conversation_id: parent.conversation_id,
            profile_id: parent.profile_id.clone(),
        }
    }

    pub fn owner(&self) -> Owner {
        Owner::Run(self.run_id)
    }

    fn read_attachment(&self, conn: &rusqlite::Connection, arguments: &str) -> String {
        crate::compaction::read_attachment::run_with_delegation(
            conn,
            self.conversation_id,
            arguments,
            false,
        )
    }
}

/// What a child task needs.
struct Job {
    skills: Arc<ReplySkills>,
    skill_mode: agents::SkillMode,
    evaluation: bool,
    app: AppHandle,
    /// Where a wake-up for the run's result begins, taken at launch.
    ticket: Ticket,
    scope: RunScope,
    agent: Agent,
    description: String,
    model: String,
    prompt: String,
    system: String,
    tools: Vec<Value>,
    conn: rusqlite::Connection,
}

fn unavailable() -> ToolError {
    ToolError::new(
        "unavailable",
        "The subagent could not be started. Do the work yourself.",
    )
}

fn offered_model_ids() -> Vec<String> {
    crate::models::catalog()
        .models
        .iter()
        .map(|model| model.id.clone())
        .collect()
}

fn start(app: &AppHandle, parent: Parent, arguments: &str) -> Result<(i64, Agent), ToolError> {
    let task = agents::parse_task(arguments)?;
    let model = agents::resolve_model(task.model.as_deref(), &parent.model, &offered_model_ids())?;
    let skills = Arc::new(task.skills(&parent.skills)?);
    let workspace = if task.evaluation {
        None
    } else {
        crate::tools::workspace_for(app, &parent.profile_id, parent.conversation_id)
    };
    let tools = task.tools(workspace.as_ref(), parent.has_documents, &skills);
    let system = if task.evaluation {
        prompts::evaluation_prompt(task.agent)
    } else {
        prompts::system_prompt(task.agent, workspace.as_ref(), &prompts::today(), &tools)
    };
    let conn = chat_store::open_db(&parent.dir).map_err(|_| unavailable())?;
    let state = app.state::<SubagentState>();
    let ticket = state.ticket(&parent.dir, parent.conversation_id);
    let run = Run {
        conversation_id: parent.conversation_id,
        agent: task.agent,
        description: task.description.clone(),
        model: model.clone(),
        profile_id: parent.profile_id.clone(),
        dir: parent.dir.clone(),
        started: Instant::now(),
        rounds: 0,
        tool_calls: 0,
        handle: None,
    };
    let new_run = store::NewRun {
        conversation_id: parent.conversation_id,
        parent_message_id: parent.message_id,
        agent: task.agent.name(),
        description: &task.description,
        model: &model,
    };
    let run_id = state
        .admit(run, || {
            store::insert_run(&conn, &new_run).map_err(|err| err.to_string())
        })
        .map_err(|refused| match refused {
            Refused::Full => ToolError::too_many(),
            Refused::Closed => unavailable(),
            Refused::Store(err) => {
                eprintln!(
                    "helmcode-desktop: subagent run for conversation {} not stored ({err})",
                    parent.conversation_id
                );
                unavailable()
            }
        })?;
    let job = Job {
        skills,
        skill_mode: task.mode,
        evaluation: task.evaluation,
        app: app.clone(),
        ticket,
        scope: RunScope::new(&parent, run_id),
        agent: task.agent,
        description: task.description,
        model,
        prompt: task.prompt,
        system,
        tools,
        conn,
    };
    job.emit(job.update(Phase::Started, None, 0, 0, 0));
    let handle = tauri::async_runtime::spawn(run_job(job));
    if let Err(handle) = state.attach(run_id, handle) {
        // Stopped before its task was attached (or already finished).
        handle.abort();
    }
    Ok((run_id, task.agent))
}

fn selected_scope(
    state: &SubagentState,
    tools: &crate::tools::ToolsState,
    id: i64,
) -> Option<Scope> {
    let scope = state.scope(id)?;
    let grants = tools.conversation_scope(Some(id));
    Some(scope.selected(grants.as_deref()))
}

/// Read only within the selection captured for this child. Revalidate
/// before and after the blocking read in case the active chat scope moves.
pub(crate) struct SkillRun<'a, A> {
    pub state: &'a SubagentState,
    pub tools: &'a crate::tools::ToolsState,
    pub conversation_id: i64,
    pub realm_dir: &'a Path,
    pub profile_id: &'a str,
    pub reply: &'a Arc<ReplySkills>,
    pub active: A,
}

impl<A: Fn() -> bool> SkillRun<'_, A> {
    fn scope_is_current(&self) -> bool {
        selected_scope(self.state, self.tools, self.conversation_id) == self.reply.scope
            && (self.active)()
    }

    pub(crate) async fn load_skill(&self, arguments: &str) -> String {
        if !self.scope_is_current() {
            return load_tool::GONE.into();
        }
        let result = load_tool::run_in(load_tool::Call {
            realm_dir: self.realm_dir.to_owned(),
            profile_id: self.profile_id.to_owned(),
            conversation_id: None,
            reply: self.reply.clone(),
            arguments: arguments.into(),
        })
        .await;
        if self.scope_is_current() {
            result
        } else {
            load_tool::GONE.into()
        }
    }

    pub(crate) async fn first_messages(
        &self,
        system: &str,
        prompt: &str,
        mode: &agents::SkillMode,
    ) -> Result<Vec<Value>, String> {
        let mut messages = child::first_messages(system, prompt);
        if let agents::SkillMode::With(key) = mode {
            let args = serde_json::json!({"key": key}).to_string();
            let block = self.load_skill(&args).await;
            if !self.reply.is_loaded(key) || block == load_tool::GONE {
                return Err(
                    "Skill unavailable. Check its connection and project before retrying.".into(),
                );
            }
            messages.insert(1, serde_json::json!({"role":"system","content":block}));
        } else if *mode == agents::SkillMode::Auto && self.scope_is_current() {
            messages.splice(1..1, self.reply.messages());
        }
        Ok(messages)
    }
}

impl Job {
    fn loader(&self) -> SkillRun<'_, impl Fn() -> bool + Sync + '_> {
        let app = &self.app;
        let realm_dir = &self.ticket.dir;
        let profile_id = &self.scope.profile_id;
        SkillRun {
            state: app.state::<SubagentState>().inner(),
            tools: app.state::<crate::tools::ToolsState>().inner(),
            conversation_id: self.scope.conversation_id,
            realm_dir,
            profile_id,
            reply: &self.skills,
            active: move || crate::realm::dir_for(app, profile_id).as_ref() == Ok(realm_dir),
        }
    }

    /// Send a card update while the run is still current (see
    /// [`SubagentState::while_live`]): none follows a stop or a realm switch.
    fn emit(&self, payload: UpdatePayload) {
        self.app
            .state::<SubagentState>()
            .while_live(self.scope.run_id, &self.ticket.dir, || {
                events::emit_update(&self.app, &payload)
            });
    }

    fn update(
        &self,
        phase: Phase,
        tool_name: Option<String>,
        rounds: usize,
        tool_calls: usize,
        elapsed_ms: u64,
    ) -> UpdatePayload {
        UpdatePayload {
            conversation_id: self.scope.conversation_id,
            run_id: self.scope.run_id,
            agent: self.agent.name(),
            description: self.description.clone(),
            model: self.model.clone(),
            status: Status::Running.as_str(),
            phase,
            tool_name,
            rounds,
            tool_calls,
            elapsed_ms,
        }
    }
}

/// The endpoint, key and client of a child: the realm's, like the parent's.
fn connect(profile_id: &str) -> Result<(reqwest::Client, String, String), ErrorKind> {
    let key = chat::read_profile_key(profile_id)?;
    let base = chat::inference_base(profile_id).ok_or(ErrorKind::Protocol)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(chat::CONNECT_TIMEOUT_SECS))
        .build()
        .map_err(|_| ErrorKind::Protocol)?;
    Ok((client, base, key))
}

async fn execute(job: Job) -> Settlement {
    let (client, base, key) = match connect(&job.scope.profile_id) {
        Ok(connection) => connection,
        Err(kind) => return Settlement::failed(&job.prompt, kind),
    };
    let messages = match job
        .loader()
        .first_messages(&job.system, &job.prompt, &job.skill_mode)
        .await
    {
        Ok(messages) => messages,
        Err(report) => return Settlement::unavailable(&job.prompt, report),
    };
    let run_id = job.scope.run_id;
    let config = child::config(
        client,
        base,
        key,
        job.model.clone(),
        job.tools.clone(),
        messages,
    );
    let prompt = job.prompt.clone();
    let trial = job.evaluation.then(|| job.skills.clone());
    let host = ChildHost::new(AppIo { job }, run_id, &prompt, &config);
    let mut result = crate::agent_loop::run(config, host).await;
    if let Some(skills) = trial
        && result.status == Status::Completed
    {
        let loaded: Vec<_> = skills
            .keys()
            .into_iter()
            .filter(|k| skills.is_loaded(k))
            .collect();
        result.report = format!(
            "Loaded skill keys: {}\n{}",
            serde_json::json!(loaded),
            result.report
        );
    }
    result
}

async fn run_job(job: Job) {
    let app = job.app.clone();
    let ticket = job.ticket.clone();
    let run_id = job.scope.run_id;
    let settlement = execute(job).await;
    // Writing the result may wait between retries: off the async workers.
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if let Some(done) = settle_run(&app.state::<SubagentState>(), run_id, &settlement) {
            events::emit_done(&app, &done);
            wake::wake_app(&app, ticket, done.conversation_id);
        }
    })
    .await;
}

/// The app side of a running child.
struct AppIo {
    job: Job,
}

impl ChildIo for AppIo {
    async fn load_skill(&mut self, arguments: &str) -> String {
        self.job.loader().load_skill(arguments).await
    }

    fn read_attachment(&self, arguments: &str) -> String {
        self.job.scope.read_attachment(&self.job.conn, arguments)
    }

    async fn action(
        &mut self,
        action: crate::tools::ToolAction,
    ) -> Result<crate::tools::ToolOutcome, crate::tools::Rejection> {
        let scope = &self.job.scope;
        crate::tools::run_model_action_as(
            &self.job.app,
            &scope.profile_id,
            scope.conversation_id,
            action,
            scope.owner(),
        )
        .await
    }

    async fn search(&mut self, query: String) -> String {
        let results = crate::web_search::search(&self.job.scope.profile_id, &query).await;
        crate::web_search::results_for_model(&results)
    }

    fn update(&mut self, progress: Progress) {
        self.job.emit(self.job.update(
            progress.phase,
            progress.tool_name,
            progress.rounds,
            progress.tool_calls,
            progress.elapsed_ms,
        ));
    }

    fn round_done(&mut self, rounds: usize, tool_calls: usize, transcript: &str) {
        self.job
            .app
            .state::<SubagentState>()
            .progress(self.job.scope.run_id, rounds, tool_calls);
        let _ = store::progress(
            &self.job.conn,
            self.job.scope.run_id,
            rounds,
            tool_calls,
            transcript,
        );
    }
}

/// The pauses before each new attempt at writing a settled run.
#[cfg(not(test))]
const SETTLE_RETRY_MS: [u64; 2] = [50, 250];
/// Tests try again at once.
#[cfg(test)]
const SETTLE_RETRY_MS: [u64; 2] = [0, 0];

/// A failed write, and whether another attempt may succeed.
#[derive(Debug)]
pub struct WriteFailure {
    pub message: String,
    pub retry: bool,
}

impl From<rusqlite::Error> for WriteFailure {
    /// A busy or locked database is not tried again: the connection's busy
    /// timeout already waited for it.
    fn from(err: rusqlite::Error) -> Self {
        let busy = matches!(
            err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        );
        WriteFailure {
            message: err.to_string(),
            retry: !busy,
        }
    }
}

impl From<String> for WriteFailure {
    fn from(message: String) -> Self {
        WriteFailure {
            message,
            retry: true,
        }
    }
}

/// Run `write`, and again after each pause of [`SETTLE_RETRY_MS`] while it
/// fails with a failure worth retrying (not a busy or locked database,
/// which already waited out the busy timeout: retrying it would multiply
/// the wait of a caller on the main thread). A failure to open the
/// database is always retried: `chat_store::open_db` reports it as text,
/// so a busy database during its schema steps cannot be told apart.
/// Returns its last outcome.
pub fn retry_write<T>(mut write: impl FnMut() -> Result<T, WriteFailure>) -> Result<T, String> {
    let mut outcome = write();
    for pause in SETTLE_RETRY_MS {
        match &outcome {
            Err(failure) if failure.retry => {}
            _ => break,
        }
        std::thread::sleep(Duration::from_millis(pause));
        outcome = write();
    }
    outcome.map_err(|failure| failure.message)
}

/// A finished child: when the run is still in the registry (nothing
/// stopped it), settle it ([`settle_taken`]). Returns the card's `done`
/// event.
pub fn settle_run(
    state: &SubagentState,
    run_id: i64,
    settlement: &Settlement,
) -> Option<DonePayload> {
    let run = state.take(run_id)?;
    Some(settle_taken(state, run_id, run, settlement))
}

/// Store a taken run's settlement and its `subagent_result` row in one
/// transaction ([`retry_write`]), then let the run leave
/// the registry and queue the result for the running parent turn. The row
/// is written only by the call that moves the run out of `running`; a run
/// something else settled keeps that state and delivers nothing here, and
/// a run whose parent reply an edit removed ends `cancelled` with no row. A
/// result that could not be written is reported as an `error` with
/// [`store::UNSAVED_TEXT`] and is neither queued nor deliverable.
pub fn settle_taken(
    state: &SubagentState,
    run_id: i64,
    run: Run,
    settlement: &Settlement,
) -> DonePayload {
    let content = child::result_message(
        run_id,
        run.agent.name(),
        &run.description,
        settlement.status,
        settlement.failure,
        &settlement.report,
    );
    let stored = retry_write(|| store_settled(&run, run_id, settlement, &content));
    let error_kind = match &stored {
        Ok(Some(_)) => settlement.failure.map(Failure::as_str),
        Ok(None) => None,
        Err(_) => Some(Failure::Unsaved.as_str()),
    };
    let (status, summary, result) = match stored {
        Ok(Some(row_id)) => (
            settlement.status,
            settlement.report.clone(),
            Some((run.conversation_id, InboxItem { row_id, content })),
        ),
        Ok(None) => {
            let status = chat_store::open_db(&run.dir)
                .ok()
                .and_then(|conn| store::status_of(&conn, run_id))
                .and_then(|stored| Status::parse(&stored))
                .unwrap_or(Status::Interrupted);
            (status, String::new(), None)
        }
        Err(err) => {
            eprintln!("helmcode-desktop: subagent run {run_id} result not stored ({err})");
            (Status::Error, store::UNSAVED_TEXT.to_string(), None)
        }
    };
    state.finish(run_id, result);
    #[cfg(test)]
    REPORTED.with(|reported| reported.borrow_mut().push((run_id, status.as_str())));
    report(&run, status, settlement.rounds, settlement.tool_calls);
    DonePayload {
        conversation_id: run.conversation_id,
        run_id,
        status: status.as_str(),
        summary,
        error_kind,
    }
}

/// One attempt at [`settle_taken`]'s transaction: the result row's id, or
/// `None` when the run was no longer `running` or an edit removed the reply
/// that launched it. That run is marked `cancelled`, with no row.
fn store_settled(
    run: &Run,
    run_id: i64,
    settlement: &Settlement,
    content: &str,
) -> Result<Option<i64>, WriteFailure> {
    let conn = chat_store::open_db(&run.dir)?;
    let completed = settlement.status == Status::Completed;
    let settled = store::Settled {
        status: settlement.status,
        rounds: settlement.rounds,
        tool_calls: settlement.tool_calls,
        result: completed.then_some(settlement.report.as_str()),
        error: (!completed).then_some(settlement.report.as_str()),
        transcript: Some(&settlement.transcript),
    };
    let tx = conn.unchecked_transaction()?;
    if store::parent_gone(&tx, run_id)? {
        let cancelled = store::Settled {
            status: Status::Cancelled,
            result: None,
            error: None,
            ..settled
        };
        store::settle(&tx, run_id, &cancelled)?;
        tx.commit()?;
        return Ok(None);
    }
    if !store::settle(&tx, run_id, &settled)? {
        return Ok(None);
    }
    let row_id = chat_store::insert_message(
        &tx,
        run.conversation_id,
        RESULT_ROLE,
        content,
        Some(&run.model),
    )?;
    tx.commit()?;
    Ok(Some(row_id))
}

/// Abort a run taken out of the registry: its task, its commands, and its
/// row marked `status` (`cancelled` or `interrupted`), then it leaves the
/// registry. Nothing is delivered. Returns the card's `done` event.
pub fn end_run(state: &SubagentState, run_id: i64, run: Run, status: Status) -> DonePayload {
    if let Some(handle) = &run.handle {
        handle.abort();
    }
    crate::process::stop_owner_commands(run.conversation_id, Owner::Run(run_id));
    let settled = store::Settled {
        status,
        rounds: run.rounds,
        tool_calls: run.tool_calls,
        result: None,
        error: None,
        transcript: None,
    };
    let written = retry_write(|| {
        let conn = chat_store::open_db(&run.dir)?;
        Ok(store::settle(&conn, run_id, &settled)?)
    });
    if let Err(err) = written {
        eprintln!(
            "helmcode-desktop: subagent run {run_id} not marked {} ({err})",
            status.as_str()
        );
    }
    state.finish(run_id, None);
    #[cfg(test)]
    REPORTED.with(|reported| reported.borrow_mut().push((run_id, status.as_str())));
    report(&run, status, run.rounds, run.tool_calls);
    DonePayload {
        conversation_id: run.conversation_id,
        run_id,
        status: status.as_str(),
        summary: String::new(),
        error_kind: None,
    }
}

#[cfg(test)]
thread_local! {
    /// Every `subagent_run` report made on this thread: `(run id, status)`.
    pub static REPORTED: std::cell::RefCell<Vec<(i64, &'static str)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The run's one `subagent_run` telemetry event.
fn report(run: &Run, status: Status, rounds: usize, tool_calls: usize) {
    let duration_ms = u64::try_from(run.started.elapsed().as_millis()).unwrap_or(u64::MAX);
    crate::telemetry::record(
        Some(&run.profile_id),
        crate::telemetry::subagent_run(
            run.agent.name(),
            status.as_str(),
            &run.model,
            rounds,
            tool_calls,
            duration_ms,
        ),
    );
}

/// The parent loop's inbox step: the conversation's settled results that
/// the turn's history does not already hold, as user messages. Every
/// result the request now carries is marked delivered.
pub fn drain_inbox(
    app: &AppHandle,
    conn: &rusqlite::Connection,
    conversation_id: i64,
    rows: &[ChatMessageRow],
) -> Vec<Value> {
    deliver(&app.state::<SubagentState>(), conn, conversation_id, rows)
}

/// [`drain_inbox`] over a registry and a database: the drained results
/// and the history's `subagent_result` rows are the ones the request
/// carries, and their runs are marked delivered. A drained result whose
/// run is already delivered is dropped: an edit discarded it with its row
/// (or a request already carried it). While that mark cannot be
/// written the conversation is held: no wake-up starts for it, so a
/// failing write never turns into a loop of requests.
pub fn deliver(
    state: &SubagentState,
    conn: &rusqlite::Connection,
    conversation_id: i64,
    rows: &[ChatMessageRow],
) -> Vec<Value> {
    let mut messages = inbox_messages(state, conversation_id, rows);
    let run_id = |message: &Value| message["content"].as_str().and_then(child::result_run_id);
    let drained: Vec<i64> = messages.iter().filter_map(run_id).collect();
    if !drained.is_empty()
        && let Ok(discarded) = store::delivered_among(conn, &drained)
    {
        messages.retain(|message| run_id(message).is_none_or(|id| !discarded.contains(&id)));
    }
    let carried: Vec<i64> = rows
        .iter()
        .filter(|row| row.role == RESULT_ROLE)
        .map(|row| row.content.as_str())
        .filter_map(child::result_run_id)
        .chain(messages.iter().filter_map(run_id))
        .collect();
    let marked = store::mark_delivered(conn, &carried);
    match &marked {
        Ok(0) => {}
        Ok(_) => state.carried(conversation_id),
        Err(err) => eprintln!(
            "helmcode-desktop: subagent results of conversation {conversation_id} not marked delivered ({err})"
        ),
    }
    state.set_held(conversation_id, marked.is_err());
    messages
}

/// The conversation's drained inbox, minus the results whose row the
/// turn's history already holds, as user messages.
fn inbox_messages(
    state: &SubagentState,
    conversation_id: i64,
    rows: &[ChatMessageRow],
) -> Vec<Value> {
    let known: HashSet<i64> = rows.iter().map(|row| row.id).collect();
    state
        .drain_inbox(conversation_id, &known)
        .into_iter()
        .map(|item| serde_json::json!({ "role": "user", "content": item.content }))
        .collect()
}

/// A realm opens (app start, a sign-in that switches realms): its children
/// are admitted and wake-ups may start again, and its subagent housekeeping
/// runs once, in the background.
pub fn open_realm(app: &AppHandle) {
    let Ok(dir) = crate::realm::active_dir(app) else {
        return;
    };
    app.state::<SubagentState>().reopen(&dir);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(err) = open_realm_in(&app.state::<SubagentState>(), &dir) {
            eprintln!("helmcode-desktop: subagent housekeeping failed ({err})");
        }
    });
}

/// [`open_realm`] for the realm folder `dir`: drop the runs past
/// retention, then the recovery sweep ([`recover`]), outside the registry
/// lock. Returns how many runs were dropped. The last run id is read
/// before the live runs: a run admitted after that read has a higher id
/// and the sweep leaves it alone, and a run that leaves the live set has
/// written its final row first.
pub fn open_realm_in(state: &SubagentState, dir: &Path) -> Result<usize, String> {
    let conn = chat_store::open_db(dir)?;
    let pruned = store::prune(&conn).map_err(|e| e.to_string())?;
    let cutoff = store::last_run_id(&conn).map_err(|e| e.to_string())?;
    let live = state.live(dir).ok_or("subagent registry unavailable")?;
    recover(&conn, &live, cutoff)?;
    Ok(pruned)
}

/// The recovery sweep, in one transaction: runs left `running` (up to run
/// id `cutoff`, not in `live`) become `interrupted`, and every undelivered run gets its
/// `subagent_result` row if it has none, so it rides with the
/// conversation's next turn. It never starts a turn. The transaction takes
/// the write lock when it begins, so its first write never has to upgrade
/// a read lock (which fails at once when another writer holds the
/// database).
pub fn recover(
    conn: &rusqlite::Connection,
    live: &HashSet<i64>,
    cutoff: i64,
) -> Result<(), String> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    for run in store::sweep(&tx, live, cutoff).map_err(|e| e.to_string())? {
        let content = child::result_message(
            run.run_id,
            &run.agent,
            &run.description,
            run.status,
            None,
            &run.report,
        );
        chat_store::insert_message(
            &tx,
            run.conversation_id,
            RESULT_ROLE,
            &content,
            Some(&run.model),
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

/// Stop on a conversation (and deleting it): abort its children, mark them
/// `cancelled` and close their cards.
pub fn stop_conversation(app: &AppHandle, conversation_id: i64) {
    let state = app.state::<SubagentState>();
    for (run_id, run) in state.take_conversation(conversation_id) {
        let done = end_run(&state, run_id, run, Status::Cancelled);
        events::emit_done(app, &done);
    }
}

/// The user sent a message in the conversation (`chat_send`): its
/// wake-ups count from zero again ([`SubagentState::user_sent`]).
pub fn user_sent(
    app: &AppHandle,
    conversation_id: i64,
    scope: Option<Scope>,
    instructions: Option<String>,
) {
    let state = app.state::<SubagentState>();
    state.set_scope(conversation_id, scope, instructions);
    state.user_sent(conversation_id);
}

/// After an edit commits, stop the runs launched in the rows it
/// discarded, like the card's Stop (`cancelled`, nothing delivered, no
/// wake-up). Runs launched before it keep running; a result one of them
/// already stored after the edited message is discarded with the cut
/// ([`store::forget_from`]). A run already settling
/// is not in the registry and is skipped here: once its parent reply is
/// gone it ends `cancelled` without a row ([`settle_taken`]).
pub fn stop_discarded(app: &AppHandle, conn: &rusqlite::Connection, conversation_id: i64) {
    let state = app.state::<SubagentState>();
    for done in stop_discarded_in(&state, conn, conversation_id) {
        events::emit_done(app, &done);
    }
}

/// [`stop_discarded`] without the events: the cards' `done` payloads.
pub fn stop_discarded_in(
    state: &SubagentState,
    conn: &rusqlite::Connection,
    conversation_id: i64,
) -> Vec<DonePayload> {
    let run_ids = store::running_without_parent(conn, conversation_id).unwrap_or_else(|err| {
        eprintln!(
            "helmcode-desktop: subagent runs of conversation {conversation_id} not read for an edit ({err})"
        );
        Vec::new()
    });
    run_ids
        .into_iter()
        .filter_map(|run_id| Some((run_id, state.take(run_id)?)))
        .map(|(run_id, run)| end_run(state, run_id, run, Status::Cancelled))
        .collect()
}

/// A realm switch: abort every child and mark it `interrupted` in its own
/// realm. No event: the next user's window must not see the cards.
pub fn abort_all(app: &AppHandle) {
    let state = app.state::<SubagentState>();
    for (run_id, run) in state.take_all() {
        end_run(&state, run_id, run, Status::Interrupted);
    }
}

/// The card's Stop button: abort one run. Returns whether it was running.
#[tauri::command]
pub async fn subagents_stop(app: AppHandle, run_id: i64) -> Result<bool, String> {
    let state = app.state::<SubagentState>();
    let Some(run) = state.take(run_id) else {
        return Ok(false);
    };
    let done = end_run(&state, run_id, run, Status::Cancelled);
    events::emit_done(&app, &done);
    Ok(true)
}
