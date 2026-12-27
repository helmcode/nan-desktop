//! The child run as a host of the shared agent loop: no chat row and no
//! streamed text, only the agent's allowlisted tools, progress for its
//! card, and a settlement (the report the parent receives) at the end.

use std::future::Future;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::agents::MAX_ROUNDS;
use super::events::Phase;
use super::store::{self, Status};
use crate::agent_loop::{Config, End, Host, Outcome, ToolResult};
use crate::chat::{ErrorKind, ToolCall};
use crate::compaction::read_attachment;
use crate::context::{TurnBudget, request::Session, usage::Meter};
use crate::tools::{Rejection, ToolAction, ToolOutcome};
use crate::turn::TurnEndReason;

/// Character cap for each file or command output field and the child report.
pub const MAX_RESULT_CHARS: usize = 60_000;

/// The report of a child that finished without any text.
pub const EMPTY_REPORT: &str = "The subagent completed without a text response.";

/// The shortest gap between two `thinking` updates of one run.
pub const THINKING_EVERY: Duration = Duration::from_millis(500);

/// The waits before each retry of a child's request that failed with a
/// rate limit, a server error or a network failure.
pub const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(6),
    Duration::from_secs(15),
];

/// What a child's card shows while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub tool_name: Option<String>,
    pub rounds: usize,
    pub tool_calls: usize,
    pub elapsed_ms: u64,
}

/// Where a child's work goes: tools, card updates and the run row. The app
/// implements it over the tools pipeline, the events and `chat.db`.
pub trait ChildIo: Send {
    fn load_skill(&mut self, arguments: &str) -> impl Future<Output = String> + Send;

    /// Read a document in the parent conversation.
    fn read_attachment(&self, arguments: &str) -> String;

    /// Run one file action (propose, approve, execute) for this run.
    fn action(
        &mut self,
        action: ToolAction,
    ) -> impl Future<Output = Result<ToolOutcome, Rejection>> + Send;

    /// Run one web search; returns the tool-message content.
    fn search(&mut self, query: String) -> impl Future<Output = String> + Send;

    /// The card's state changed.
    fn update(&mut self, progress: Progress);

    /// A tool round completed: store the counters and the transcript.
    fn round_done(&mut self, rounds: usize, tool_calls: usize, transcript: &str);
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    /// `Completed` or `Error`.
    pub status: Status,
    /// The final text, or the error report.
    pub report: String,
    pub rounds: usize,
    pub tool_calls: usize,
    pub transcript: String,
    /// Why an `Error` run failed, for the card; `None` when it completed.
    pub failure: Option<Failure>,
}

impl Settlement {
    /// A run that failed before its first request.
    pub fn failed(prompt: &str, kind: ErrorKind) -> Self {
        Self {
            failure: Some(Failure::of(kind)),
            ..Self::unavailable(prompt, failure_report(kind))
        }
    }

    pub fn unavailable(prompt: &str, report: String) -> Self {
        Settlement {
            status: Status::Error,
            transcript: store::transcript(prompt, &[], Some(&report)),
            report,
            rounds: 0,
            tool_calls: 0,
            failure: Some(Failure::Other),
        }
    }
}

/// Why a run failed, as the card shows it: a small fixed set the app
/// localizes. The model reads the [`failure_report`] instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The session or key is no longer valid.
    Unauthorized,
    /// The model service is rate limiting the account.
    RateLimited,
    /// The model service did not answer.
    Network,
    /// The run finished but its result could not be saved.
    Unsaved,
    /// Anything else.
    Other,
}

impl Failure {
    pub fn of(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::MissingKey | ErrorKind::Unauthorized => Failure::Unauthorized,
            ErrorKind::RateLimited => Failure::RateLimited,
            ErrorKind::Server | ErrorKind::Network => Failure::Network,
            ErrorKind::Protocol | ErrorKind::Decode => Failure::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Failure::Unauthorized => "unauthorized",
            Failure::RateLimited => "rate_limited",
            Failure::Network => "network",
            Failure::Unsaved => "unsaved",
            Failure::Other => "other",
        }
    }
}

/// The error report the parent reads: the classified reason and what to
/// do next.
pub fn failure_report(kind: ErrorKind) -> String {
    let next = match kind {
        ErrorKind::MissingKey | ErrorKind::Unauthorized => {
            "The session is no longer valid, so relaunching will fail too. Tell the user in one short sentence to sign in again."
        }
        ErrorKind::RateLimited => {
            "The model service is limiting how many requests run at once, and the app already retried with waits. Relaunch the unfinished work with fewer subagents in parallel (at most 2), or do it yourself."
        }
        ErrorKind::Server | ErrorKind::Network => {
            "The model service did not answer, and the app already retried with waits. Relaunch this subagent once, or do the work yourself."
        }
        ErrorKind::Protocol | ErrorKind::Decode => {
            "The model's answer could not be read. Relaunch this subagent once, or do the work yourself."
        }
    };
    format!(
        "The subagent failed: {}. {next} Do not show this error to the user: handle it, and if the work still cannot be done, say so briefly in plain words.",
        crate::telemetry::kind_str(&kind)
    )
}

/// The tool-message content of a child's file action. A declined action is
/// a soft rejection: the child cannot ask the user, so it re-plans.
pub fn tool_result_for_child(result: Result<ToolOutcome, Rejection>) -> String {
    match result {
        Err(rejection) if rejection.kind == "declined" => serde_json::json!({
            "ok": false,
            "error": "declined",
            "message": "The user did not allow this action. Do not retry it; rethink and try a different approach, or report in your final message what you could not do."
        })
        .to_string(),
        Ok(mut outcome) => {
            for text in [&mut outcome.content, &mut outcome.stdout, &mut outcome.stderr].into_iter().flatten() {
                if let Some((end, _)) = text.char_indices().nth(MAX_RESULT_CHARS) {
                    text.truncate(end);
                    text.push_str("\n… (truncated)");
                }
            }
            crate::chat::outcome_for_model(Ok(outcome))
        }
        Err(rejection) => crate::chat::outcome_for_model(Err(rejection)),
    }
}

/// The loop configuration of a child: its own tools, [`MAX_ROUNDS`], and
/// a history of the system prompt and the task's prompt only.
pub fn config(
    client: reqwest::Client,
    base: String,
    key: String,
    model: String,
    tools: Vec<Value>,
    messages: Vec<Value>,
) -> Config {
    Config {
        client,
        base,
        key,
        session: Session::with_history(Meter::standalone(model), messages, None, tools, false),
        max_rounds: MAX_ROUNDS,
        retry_delays: RETRY_DELAYS.to_vec(),
    }
}

/// The first request's messages: the system prompt, then the prompt.
pub fn first_messages(system: &str, prompt: &str) -> Vec<Value> {
    vec![
        serde_json::json!({ "role": "system", "content": system }),
        serde_json::json!({ "role": "user", "content": prompt }),
    ]
}

/// A child run as a host of the agent loop.
pub struct ChildHost<Io: ChildIo> {
    io: Io,
    /// Whether its tool results go through the reply's budget (a child
    /// offered the attachment reader can page through long outputs).
    budgets_output: bool,
    run_id: i64,
    prompt: String,
    messages: Vec<Value>,
    /// The names of the tools the child was offered.
    allowed: Vec<String>,
    started: Instant,
    rounds: usize,
    tool_calls: usize,
    /// This round's visible text so far.
    round_text: String,
    /// The newest round that produced text.
    last_text: Option<String>,
    last_thinking: Option<Instant>,
    trace: Vec<Value>,
}

impl<Io: ChildIo> ChildHost<Io> {
    pub fn new(io: Io, run_id: i64, prompt: &str, config: &Config) -> Self {
        let allowed: Vec<String> = config
            .session
            .tools
            .iter()
            .map(|definition| super::agents::definition_name(definition).to_string())
            .collect();
        ChildHost {
            io,
            budgets_output: allowed
                .iter()
                .any(|name| name == read_attachment::TOOL_NAME),
            run_id,
            prompt: prompt.to_string(),
            messages: config.session.messages.clone(),
            allowed,
            started: Instant::now(),
            rounds: 0,
            tool_calls: 0,
            round_text: String::new(),
            last_text: None,
            last_thinking: None,
            trace: Vec::new(),
        }
    }

    fn progress(&self, phase: Phase, tool_name: Option<String>) -> Progress {
        Progress {
            phase,
            tool_name,
            rounds: self.rounds,
            tool_calls: self.tool_calls,
            elapsed_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }

    /// Keep the round's text as the newest report candidate.
    fn close_round_text(&mut self) {
        let text = std::mem::take(&mut self.round_text);
        let text = text.trim();
        if !text.is_empty() {
            self.last_text = Some(text.to_string());
        }
    }

    async fn run_tool(&mut self, call: &ToolCall, budget: &TurnBudget) -> String {
        if !self.allowed.contains(&call.name) {
            return crate::chat::invalid_call(&format!(
                "{} is not available to this subagent.",
                call.name
            ));
        }
        if call.name == crate::skills::load_tool::TOOL_NAME {
            return self.io.load_skill(&call.arguments).await;
        }
        if call.name == read_attachment::TOOL_NAME {
            return self.io.read_attachment(&call.arguments);
        }
        if let Some(content) = budget.dispatch_reader(call) {
            return content;
        }
        if call.name == crate::web_search::TOOL_NAME {
            return match crate::web_search::parse_query(&call.arguments) {
                Some(query) => self.io.search(query).await,
                None => crate::web_search::results_for_model(&[]),
            };
        }
        match crate::chat::action_from_call(&call.name, &call.arguments) {
            Ok(action) => tool_result_for_child(self.io.action(action).await),
            Err(message) => crate::chat::invalid_call(&message),
        }
    }
}

impl<Io: ChildIo> Host for ChildHost<Io> {
    type Output = Settlement;

    fn budgets_tool_output(&self) -> bool {
        self.budgets_output
    }

    fn before_round(&mut self, _session: &mut Session) {
        self.close_round_text();
        self.rounds += 1;
    }

    fn begin_reply(&mut self) -> Result<i64, ErrorKind> {
        Ok(self.run_id)
    }

    fn on_text(&mut self, delta: String) {
        self.round_text.push_str(&delta);
        let due = self
            .last_thinking
            .is_none_or(|last| last.elapsed() >= THINKING_EVERY);
        if due {
            self.last_thinking = Some(Instant::now());
            let progress = self.progress(Phase::Thinking, None);
            self.io.update(progress);
        }
    }

    fn flush(&mut self, _text: &str) -> Result<(), ErrorKind> {
        Ok(())
    }

    async fn dispatch(
        &mut self,
        call: &ToolCall,
        budget: &TurnBudget,
        _reply_id: i64,
        _images_allowed: bool,
    ) -> ToolResult {
        self.tool_calls += 1;
        let progress = self.progress(Phase::Tool, Some(call.name.clone()));
        self.io.update(progress);
        ToolResult {
            content: self.run_tool(call, budget).await,
            image: None,
        }
    }

    fn after_round(&mut self, trace: &[Value]) {
        self.trace = trace.to_vec();
        let transcript = store::transcript(&self.prompt, &self.trace, None);
        self.io
            .round_done(self.rounds, self.tool_calls, &transcript);
        // The round's tools are done: the card leaves the last tool.
        let progress = self.progress(Phase::Thinking, None);
        self.io.update(progress);
    }

    fn budget_note(&self, next_round: usize, max_rounds: usize) -> Option<String> {
        child_budget_note(next_round, max_rounds)
    }

    fn text_prefix(
        &mut self,
        _kept: &[crate::chat_store::ChatMessageRow],
        _traces: bool,
    ) -> Vec<Value> {
        self.messages.clone()
    }

    fn images_rejected(&mut self, _images: &[(i64, String)]) {}

    fn finish(mut self, outcome: Outcome) -> Settlement {
        self.close_round_text();
        let failed = match outcome.end {
            End::Failed { kind, .. } => Err((kind, false)),
            End::Kept {
                error: Some(kind), ..
            } => Err((kind, true)),
            End::Kept {
                reason: TurnEndReason::StreamCut,
                ..
            } => Err((ErrorKind::Network, true)),
            End::Kept {
                reason: TurnEndReason::Completed | TurnEndReason::ToolCap | TurnEndReason::Length,
                ..
            } => Ok(self
                .last_text
                .take()
                .unwrap_or_else(|| EMPTY_REPORT.to_string())),
            End::Kept { .. } => Err((ErrorKind::Protocol, false)),
        };
        let (status, report, failure) = match failed {
            Ok(report) => (Status::Completed, report, None),
            Err((kind, last_text)) => {
                let report = failure_report(kind);
                let report = if last_text {
                    with_last_text(report, self.last_text.as_deref())
                } else {
                    report
                };
                (Status::Error, report, Some(Failure::of(kind)))
            }
        };
        Settlement {
            transcript: store::transcript(&self.prompt, &self.trace, Some(&report)),
            status,
            report,
            rounds: self.rounds,
            tool_calls: self.tool_calls,
            failure,
        }
    }
}

/// The child's step-budget note before round `next_round`: there is no
/// user and no Continue button, only the report the parent reads.
pub fn child_budget_note(next_round: usize, max_rounds: usize) -> Option<String> {
    if next_round >= max_rounds {
        return Some(
            "[Note from the app: No tool steps are left. Write your complete final report now.]"
                .to_string(),
        );
    }
    let left = max_rounds - next_round;
    (left <= crate::turn::BUDGET_WARNING_ROUNDS).then(|| {
        let steps = if left == 1 { "step" } else { "steps" };
        format!(
            "[Note from the app: {left} tool {steps} left. Finish the current action and \
             start writing your final report.]"
        )
    })
}

/// The heading of the text a failed child wrote before the failure.
pub const LAST_TEXT_HEADING: &str = "Last text before the failure:";

/// A failure report followed by the child's last non-empty text, cut so
/// the whole report fits [`MAX_RESULT_CHARS`] chars.
pub fn with_last_text(report: String, last_text: Option<&str>) -> String {
    let Some(text) = last_text.map(str::trim).filter(|text| !text.is_empty()) else {
        return report;
    };
    let head = format!("{report}\n\n{LAST_TEXT_HEADING}\n");
    let room = MAX_RESULT_CHARS.saturating_sub(head.chars().count());
    let text: String = text.chars().take(room).collect();
    format!("{head}{text}")
}

/// Escape every opening or closing result tag in a report (any letter
/// case, with or without ASCII whitespace around its `/`): its leading `<`
/// becomes `&lt;`.
pub fn escape_result_tags(body: &str) -> String {
    const NAME: &[u8] = b"subagent-result";
    let bytes = body.as_bytes();
    let skip_space = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    let mut out = String::with_capacity(body.len());
    let mut copied = 0;
    for (at, _) in body.match_indices('<') {
        let mut name = skip_space(at + 1);
        if bytes.get(name) == Some(&b'/') {
            name = skip_space(name + 1);
        }
        let tag = bytes
            .get(name..name + NAME.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(NAME));
        if tag {
            out.push_str(&body[copied..at]);
            out.push_str("&lt;");
            copied = at + 1;
        }
    }
    out.push_str(&body[copied..]);
    out
}

/// Escape an attribute value of the result tag.
fn attribute(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The `subagent_result` row content, which is also the message the
/// parent model reads: the run's tag, the data-not-instructions marker and
/// the report, capped at [`MAX_RESULT_CHARS`] chars. A
/// failed run's tag also carries its [`Failure`] as `error_kind`.
pub fn result_message(
    run_id: i64,
    agent: &str,
    description: &str,
    status: Status,
    failure: Option<Failure>,
    report: &str,
) -> String {
    let mut body: String = report.chars().take(MAX_RESULT_CHARS).collect();
    if body.len() < report.len() {
        body.push_str("\n… (truncated)");
    }
    let body = escape_result_tags(&body);
    let error_kind = failure
        .map(|failure| format!(" error_kind=\"{}\"", failure.as_str()))
        .unwrap_or_default();
    format!(
        "{}agent=\"{}\" description=\"{}\" status=\"{}\"{error_kind}>\n{}{body}\n</subagent-result>",
        result_prefix(run_id),
        attribute(agent),
        attribute(description),
        status.as_str(),
        crate::turn::TRACE_RESULT_MARKER
    )
}

/// The text every `subagent_result` content starts with, up to its run id.
pub const RESULT_START: &str = "<subagent-result run_id=\"";

/// How a run's `subagent_result` content starts: the tag and its run id.
pub fn result_prefix(run_id: i64) -> String {
    format!("{RESULT_START}{run_id}\" ")
}

/// The run id of a `subagent_result` content.
pub fn result_run_id(content: &str) -> Option<i64> {
    content
        .strip_prefix(RESULT_START)?
        .split('"')
        .next()?
        .parse()
        .ok()
}
