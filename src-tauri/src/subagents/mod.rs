//! Subagents: the `task` tool lets the parent model delegate work to a
//! child agent that runs in the background on the shared agent loop, with
//! its own context, a built-in agent's tools and a 20-round budget.
//!
//! A child's result is stored as a `subagent_result` message row, then
//! queued in the conversation's inbox, which the running parent turn drains
//! between rounds. When no turn is running the row is read by the next one.
//! Stop on the conversation, deleting it, a per-run Stop and a realm switch
//! abort children; a stopped run delivers nothing.

pub mod agents;
pub mod child;
pub mod events;
pub mod prompts;
pub mod registry;
pub mod store;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::chat::{self, ErrorKind};
use crate::chat_store::{self, ChatMessageRow};
use crate::process::Owner;
use agents::{Agent, ToolError};
use child::{ChildHost, ChildIo, Progress, Settlement};
use events::{DonePayload, Phase, UpdatePayload};
pub use prompts::tool_definition;
pub use registry::SubagentState;
use registry::{InboxItem, Refused, Run};
use store::Status;

/// The tool's name.
pub const TOOL_NAME: &str = "task";

/// The role of a stored child result. Replayed to the model as a user
/// message; never exported or synced.
pub const RESULT_ROLE: &str = "subagent_result";

/// The parent turn that makes a `task` call.
pub struct Parent {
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
}

/// What a child task needs.
struct Job {
    app: AppHandle,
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

fn start(app: &AppHandle, parent: Parent, arguments: &str) -> Result<(i64, Agent), ToolError> {
    let task = agents::parse_task(arguments)?;
    let model = agents::resolve_model(
        task.model.as_deref(),
        &parent.model,
        &chat::chat_models_config().models,
    )?;
    let workspace = crate::tools::workspace_for(app, &parent.profile_id, parent.conversation_id);
    let tools = agents::child_tools(&chat::tool_definitions(workspace.as_ref()), task.agent);
    let system = prompts::system_prompt(task.agent, workspace.as_ref(), &prompts::today());
    let conn = chat_store::open_db(&parent.dir).map_err(|_| unavailable())?;
    let state = app.state::<SubagentState>();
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
            Refused::Store(err) => {
                eprintln!(
                    "helmcode-desktop: subagent run for conversation {} not stored ({err})",
                    parent.conversation_id
                );
                unavailable()
            }
        })?;
    let job = Job {
        app: app.clone(),
        scope: RunScope::new(&parent, run_id),
        agent: task.agent,
        description: task.description,
        model,
        prompt: task.prompt,
        system,
        tools,
        conn,
    };
    events::emit_update(app, &job.update(Phase::Started, None, 0, 0, 0));
    let handle = tauri::async_runtime::spawn(run_job(job));
    if let Err(handle) = state.attach(run_id, handle) {
        // Stopped before its task was attached (or already finished).
        handle.abort();
    }
    Ok((run_id, task.agent))
}

impl Job {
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

async fn run_job(job: Job) {
    let app = job.app.clone();
    let run_id = job.scope.run_id;
    let settlement = match connect(&job.scope.profile_id) {
        Ok((client, base, key)) => {
            let messages = child::first_messages(&job.system, &job.prompt);
            let config = child::config(
                client,
                base,
                key,
                job.model.clone(),
                job.tools.clone(),
                messages,
            );
            let prompt = job.prompt.clone();
            let host = ChildHost::new(AppIo { job }, run_id, &prompt, &config);
            crate::agent_loop::run(config, host).await
        }
        Err(kind) => Settlement::failed(&job.prompt, kind),
    };
    if let Some(done) = settle_run(&app.state::<SubagentState>(), run_id, &settlement) {
        events::emit_done(&app, &done);
    }
}

/// The app side of a running child.
struct AppIo {
    job: Job,
}

impl ChildIo for AppIo {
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
        let payload = self.job.update(
            progress.phase,
            progress.tool_name,
            progress.rounds,
            progress.tool_calls,
            progress.elapsed_ms,
        );
        events::emit_update(&self.job.app, &payload);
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

/// A finished child: when the run is still in the registry (nothing
/// stopped it), store its settlement and its `subagent_result` row, queue
/// the result for the running parent turn and report the run. A result
/// that could not be stored is still queued (under [`unstored_row_id`])
/// and the failure is logged. Returns the card's `done` event.
pub fn settle_run(
    state: &SubagentState,
    run_id: i64,
    settlement: &Settlement,
) -> Option<DonePayload> {
    let run = state.take(run_id)?;
    let completed = settlement.status == Status::Completed;
    let content = child::result_message(
        run_id,
        run.agent.name(),
        &run.description,
        settlement.status,
        &settlement.report,
    );
    let stored = chat_store::open_db(&run.dir).and_then(|conn| {
        let settled = store::Settled {
            status: settlement.status,
            rounds: settlement.rounds,
            tool_calls: settlement.tool_calls,
            result: completed.then_some(settlement.report.as_str()),
            error: (!completed).then_some(settlement.report.as_str()),
            transcript: Some(&settlement.transcript),
        };
        let _ = store::settle(&conn, run_id, &settled);
        chat_store::insert_message(
            &conn,
            run.conversation_id,
            RESULT_ROLE,
            &content,
            Some(&run.model),
        )
        .map_err(|e| e.to_string())
    });
    let row_id = stored.unwrap_or_else(|err| {
        eprintln!("helmcode-desktop: subagent run {run_id} result not stored ({err})");
        unstored_row_id(run_id)
    });
    state.push_inbox(run.conversation_id, InboxItem { row_id, content });
    #[cfg(test)]
    REPORTED.with(|reported| {
        reported
            .borrow_mut()
            .push((run_id, settlement.status.as_str()))
    });
    report(
        &run,
        settlement.status,
        settlement.rounds,
        settlement.tool_calls,
    );
    Some(DonePayload {
        conversation_id: run.conversation_id,
        run_id,
        status: settlement.status.as_str(),
        summary: settlement.report.clone(),
    })
}

/// The inbox id of a result whose row could not be stored: negative, so
/// no stored row of the turn's history can match it.
pub fn unstored_row_id(run_id: i64) -> i64 {
    -run_id.saturating_abs()
}

/// Abort a run taken out of the registry: its task, its commands, and its
/// row marked `status` (`cancelled` or `interrupted`). Nothing is
/// delivered. Returns the card's `done` event.
pub fn end_run(run_id: i64, run: Run, status: Status) -> DonePayload {
    if let Some(handle) = &run.handle {
        handle.abort();
    }
    crate::process::stop_owner_commands(run.conversation_id, Owner::Run(run_id));
    if let Ok(conn) = chat_store::open_db(&run.dir) {
        let settled = store::Settled {
            status,
            rounds: run.rounds,
            tool_calls: run.tool_calls,
            result: None,
            error: None,
            transcript: None,
        };
        let _ = store::settle(&conn, run_id, &settled);
    }
    #[cfg(test)]
    REPORTED.with(|reported| reported.borrow_mut().push((run_id, status.as_str())));
    report(&run, status, run.rounds, run.tool_calls);
    DonePayload {
        conversation_id: run.conversation_id,
        run_id,
        status: status.as_str(),
        summary: String::new(),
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
/// the turn's history does not already hold, as user messages.
pub fn drain_inbox(app: &AppHandle, conversation_id: i64, rows: &[ChatMessageRow]) -> Vec<Value> {
    inbox_messages(&app.state::<SubagentState>(), conversation_id, rows)
}

/// [`drain_inbox`] over a registry.
pub fn inbox_messages(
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

/// A realm opens (app start, a sign-in that switches realms): its
/// subagent housekeeping runs once, in the background.
pub fn open_realm(app: &AppHandle) {
    let Ok(dir) = crate::realm::active_dir(app) else {
        return;
    };
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(err) = open_realm_in(&dir) {
            eprintln!("helmcode-desktop: subagent housekeeping failed ({err})");
        }
    });
}

/// [`open_realm`] for the realm folder `dir`: drop the runs past
/// retention. Returns how many.
pub fn open_realm_in(dir: &std::path::Path) -> Result<usize, String> {
    let conn = chat_store::open_db(dir)?;
    store::prune(&conn).map_err(|e| e.to_string())
}

/// Stop on a conversation (and deleting it): abort its children, mark them
/// `cancelled` and close their cards.
pub fn stop_conversation(app: &AppHandle, conversation_id: i64) {
    let runs = app
        .state::<SubagentState>()
        .take_conversation(conversation_id);
    for (run_id, run) in runs {
        let done = end_run(run_id, run, Status::Cancelled);
        events::emit_done(app, &done);
    }
}

/// A realm switch: abort every child and mark it `interrupted` in its own
/// realm. No event: the next user's window must not see the cards.
pub fn abort_all(app: &AppHandle) {
    for (run_id, run) in app.state::<SubagentState>().take_all() {
        end_run(run_id, run, Status::Interrupted);
    }
}

/// The card's Stop button: abort one run. Returns whether it was running.
#[tauri::command]
pub async fn subagents_stop(app: AppHandle, run_id: i64) -> Result<bool, String> {
    let Some(run) = app.state::<SubagentState>().take(run_id) else {
        return Ok(false);
    };
    let done = end_run(run_id, run, Status::Cancelled);
    events::emit_done(&app, &done);
    Ok(true)
}
