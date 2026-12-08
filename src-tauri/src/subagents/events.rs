//! The events the cards follow. Both carry `conversation_id` and
//! `run_id`; the renderer keeps the cards of the conversation it shows.
//! `subagents://turn-started` tells the renderer that the core started a
//! wake-up turn.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub const UPDATE_EVENT: &str = "subagents://update";
pub const DONE_EVENT: &str = "subagents://done";
pub const TURN_STARTED_EVENT: &str = "subagents://turn-started";

/// What a running child is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Started,
    Thinking,
    Tool,
}

/// `subagents://update`: on start, while the child writes (throttled) and
/// before each of its tool calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdatePayload {
    pub conversation_id: i64,
    pub run_id: i64,
    pub agent: &'static str,
    pub description: String,
    pub model: String,
    pub status: &'static str,
    pub phase: Phase,
    pub tool_name: Option<String>,
    pub rounds: usize,
    pub tool_calls: usize,
    pub elapsed_ms: u64,
}

/// `subagents://done`: once, when the run settles. `summary` is the final
/// text, the error report, or empty for a stopped run. `error_kind` is a
/// failed run's [`super::child::Failure`], for the card's localized text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DonePayload {
    pub conversation_id: i64,
    pub run_id: i64,
    pub status: &'static str,
    pub summary: String,
    pub error_kind: Option<&'static str>,
}

pub fn emit_update(app: &AppHandle, payload: &UpdatePayload) {
    let _ = app.emit_to("main", UPDATE_EVENT, payload);
}

pub fn emit_done(app: &AppHandle, payload: &DonePayload) {
    let _ = app.emit_to("main", DONE_EVENT, payload);
}

/// `subagents://turn-started`: a wake-up turn of the conversation started.
/// It streams and ends with the usual `chat://` events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TurnStartedPayload {
    pub conversation_id: i64,
}

pub fn emit_turn_started(app: &AppHandle, conversation_id: i64) {
    let _ = app.emit_to(
        "main",
        TURN_STARTED_EVENT,
        TurnStartedPayload { conversation_id },
    );
}
