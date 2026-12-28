//! The wake-up turn: when a child settles and no parent turn is running,
//! the core starts one by itself, with no user message, over the stored
//! history (which now holds the result). A user send and a wake-up both
//! go through the conversation's stream slot (`ChatState`), so exactly one
//! turn runs:
//! - a wake-up reserves only an idle slot ([`chat::reserve_idle_stream`]);
//!   a running turn drains the result itself, or wakes again when it ends;
//! - a user send that comes later supersedes the wake-up like any turn.
//!
//! Each side writes before it looks: a settle stores its row and then tries
//! the slot; a turn releases its slot and then checks for undelivered
//! results ([`end_turn`]); a wake-up that holds the slot and finds nothing
//! releases it and checks once more. Whichever side looks last sees the
//! other, so a result is never left waiting with no turn to carry it. The
//! one exception is a turn that fails before its first request (no key,
//! no endpoint, no database): it releases its slot without checking, and a
//! result that settled meanwhile waits for the next send or settle.
//!
//! A wake-up carries a [`Ticket`] taken where it began (the child's launch,
//! or the start of the turn that ended). Stop and delete void the
//! conversation's tickets ([`stop_turn`]) and a realm switch voids every
//! ticket, each before it takes the stream slots away. The turn's task is
//! spawned held ([`start`]): it is registered on its reservation, the
//! ticket is checked once more, and only then does it run. So a voided
//! wake-up either finds its ticket void or is aborted with the slot, before
//! it emits anything or sends a request.
//!
//! A wake-up turn that runs claims the conversation ([`WakeIo::claim`]):
//! no further wake-up starts for it until a request carries a result not
//! carried before, or a new result is queued. A wake-up turn that carried
//! nothing new never leads to another one. At most [`MAX_WAKE_UPS`](super::registry::MAX_WAKE_UPS) run in
//! a row: after that, results wait for the user's next send
//! ([`SubagentState::user_sent`]).

use std::future::Future;
use std::path::Path;

use tauri::{AppHandle, Manager};
use tokio::sync::oneshot;

use super::registry::Ticket;
use super::{SubagentState, events, store};
use crate::chat::{self, ChatState};
use crate::chat_store;
use crate::tools::share_artifact::ShareOffer;

/// What a wake-up needs from the app.
pub trait WakeIo {
    /// Reserve the conversation's stream slot when no turn holds it.
    fn reserve_idle(&self, conversation_id: i64) -> Option<u64>;
    /// Give a reserved slot back.
    fn release(&self, conversation_id: i64, generation: u64);
    /// Whether a wake-up should start now ([`should_wake`]).
    fn pending(&self, conversation_id: i64) -> bool;
    /// Record that a wake-up turn of the conversation runs now
    /// ([`SubagentState::claim`]). Returns whether it may.
    fn claim(&self, conversation_id: i64) -> bool;
    /// Spawn the turn's task, held until `ready` fires, and register it on
    /// the reservation. `Ok(false)`: the reservation is gone (a send, a
    /// Stop, a delete or a realm switch took the slot) and the task was
    /// aborted before it ran.
    fn spawn_held(
        &self,
        conversation_id: i64,
        generation: u64,
        ready: oneshot::Receiver<()>,
    ) -> Result<bool, String>;
}

/// Start the wake-up turn when the conversation is idle and holds an
/// undelivered result. Returns whether a turn started.
/// A wake-up that has nothing to start for never touches the slot.
pub fn wake(io: &impl WakeIo, conversation_id: i64) -> bool {
    if !io.pending(conversation_id) {
        return false;
    }
    loop {
        let Some(generation) = io.reserve_idle(conversation_id) else {
            return false;
        };
        let pending = io.pending(conversation_id);
        if pending && start(io, conversation_id, generation) {
            return true;
        }
        io.release(conversation_id, generation);
        // A result stored while this slot was held found the slot taken:
        // look again, now that it is free.
        if pending || !io.pending(conversation_id) {
            return false;
        }
    }
}

/// Start the turn on a reserved slot: spawn its task held, register it,
/// check the wake-up once more and claim it, and only then let it run. Stop, delete and
/// a realm switch void the ticket before they take the slot, so a task
/// registered before that is aborted with the slot, and a check made after
/// it fails. Returns whether the turn runs; when it does not, the caller
/// gives the slot back.
pub fn start(io: &impl WakeIo, conversation_id: i64, generation: u64) -> bool {
    let (go, ready) = oneshot::channel();
    match io.spawn_held(conversation_id, generation, ready) {
        Ok(true) => {}
        Ok(false) => return false,
        Err(err) => {
            eprintln!(
                "helmcode-desktop: wake-up turn for conversation {conversation_id} not started ({err})"
            );
            return false;
        }
    }
    // Dropping `go` unsent ends the held task before it does anything.
    io.pending(conversation_id) && io.claim(conversation_id) && go.send(()).is_ok()
}

/// The body of a held task: `turn` runs once `ready` fires, and never when
/// its sender is dropped. `turn` does nothing until it is polled.
pub async fn held(ready: oneshot::Receiver<()>, turn: impl Future<Output = ()>) {
    if ready.await.is_ok() {
        turn.await;
    }
}

/// Whether a wake-up with `ticket` may start: the ticket still holds (no
/// realm switch, Stop or delete since it was taken, the conversation's
/// last delivery was recorded, no wake-up turn ran for it with nothing
/// new carried since, and fewer than [`MAX_WAKE_UPS`](super::registry::MAX_WAKE_UPS) ran since the user's
/// last send), its realm folder is the active one, and
/// the conversation holds a settled result that no request has carried
/// (a cancelled run never counts).
pub fn should_wake(
    state: &SubagentState,
    active_dir: Option<&Path>,
    ticket: &Ticket,
    conversation_id: i64,
) -> bool {
    state.honors(conversation_id, ticket)
        && active_dir == Some(ticket.dir.as_path())
        && chat_store::open_db(&ticket.dir)
            .is_ok_and(|conn| store::pending(&conn, conversation_id).unwrap_or(false))
}

/// The inputs of a wake-up turn, resolved in the core. `profile_id` and
/// `model` depend on the conversation; a wake-up runs as a new turn with no
/// skill and no share offer (and no video note). The folder scope is the
/// conversation's current one in `ToolsState`, read by the turn.
pub struct TurnInputs {
    pub profile_id: String,
    /// The conversation's last assistant model while it is offered, else
    /// [`chat::DEFAULT_MODEL`].
    pub model: String,
    /// A wake-up turn never runs a skill.
    pub skill: Option<crate::skills::ActiveSkill>,
    /// A wake-up turn never offers to share artifacts.
    pub share_offer: ShareOffer,
}

/// [`TurnInputs`] for the conversation, from its database. Fails when the
/// conversation no longer exists.
pub fn turn_inputs(
    conn: &rusqlite::Connection,
    conversation_id: i64,
    offered: &[String],
) -> Result<TurnInputs, String> {
    let conversation = chat_store::conversation_get(conn, conversation_id)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| format!("unknown conversation id: {conversation_id}"))?;
    let model = chat_store::last_assistant_model(conn, conversation_id)
        .ok()
        .flatten()
        .filter(|model| offered.contains(model))
        .unwrap_or_else(|| chat::DEFAULT_MODEL.to_string());
    Ok(TurnInputs {
        profile_id: conversation.profile_id,
        model,
        skill: None,
        share_offer: ShareOffer::Off,
    })
}

/// [`WakeIo`] for the running app.
struct AppWake<'a> {
    app: &'a AppHandle,
    ticket: Ticket,
}

impl WakeIo for AppWake<'_> {
    fn reserve_idle(&self, conversation_id: i64) -> Option<u64> {
        chat::reserve_idle_stream(&self.app.state::<ChatState>(), conversation_id)
    }

    fn release(&self, conversation_id: i64, generation: u64) {
        chat::release_stream(&self.app.state::<ChatState>(), conversation_id, generation);
    }

    fn pending(&self, conversation_id: i64) -> bool {
        let active = crate::realm::active_dir(self.app).ok();
        should_wake(
            &self.app.state::<SubagentState>(),
            active.as_deref(),
            &self.ticket,
            conversation_id,
        )
    }

    fn claim(&self, conversation_id: i64) -> bool {
        self.app
            .state::<SubagentState>()
            .claim(conversation_id, &self.ticket)
    }

    fn spawn_held(
        &self,
        conversation_id: i64,
        generation: u64,
        ready: oneshot::Receiver<()>,
    ) -> Result<bool, String> {
        let window = self
            .app
            .get_webview_window("main")
            .ok_or("no chat window")?
            .as_ref()
            .window();
        let dir = self.ticket.dir.clone();
        let conn = chat_store::open_db(&dir)?;
        let inputs = turn_inputs(&conn, conversation_id, &super::offered_model_ids())?;
        let app = self.app.clone();
        let turn = async move {
            // First, so the renderer marks the turn before any of its events.
            events::emit_turn_started(&app, conversation_id);
            chat::run_chat_stream(
                app.clone(),
                window,
                dir,
                conversation_id,
                inputs.profile_id,
                inputs.model,
                inputs.skill,
                super::selected_scope(
                    &app.state::<SubagentState>(),
                    &app.state::<crate::tools::ToolsState>(),
                    conversation_id,
                ),
                app.state::<SubagentState>()
                    .project_instructions(conversation_id),
                generation,
                inputs.share_offer,
                None,
            )
            .await;
        };
        let handle = tauri::async_runtime::spawn(held(ready, turn));
        chat::attach_stream(
            &self.app.state::<ChatState>(),
            conversation_id,
            generation,
            handle,
        )
    }
}

/// A child of the conversation settled; `ticket` was taken at its launch.
pub fn wake_app(app: &AppHandle, ticket: Ticket, conversation_id: i64) {
    wake(&AppWake { app, ticket }, conversation_id);
}

/// The ticket of a turn that starts now in the realm folder `dir`.
pub fn turn_ticket(app: &AppHandle, dir: &Path, conversation_id: i64) -> Ticket {
    app.state::<SubagentState>().ticket(dir, conversation_id)
}

/// A turn of the conversation ended: give its slot back and, when it still
/// held it (no send, Stop, delete or realm switch replaced it), wake the
/// conversation for results that settled after its last round. `ticket`
/// was taken when the turn started, so a Stop since then voids it. The
/// wake-up reads the database, so it runs on a blocking thread.
pub fn end_turn(app: &AppHandle, ticket: Ticket, conversation_id: i64, generation: u64) {
    if chat::release_stream(&app.state::<ChatState>(), conversation_id, generation) {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            wake_app(&app, ticket, conversation_id);
        });
    }
}

/// The in-memory half of [`stop_turn`], safe on the event-loop thread:
/// void the conversation's wake-up tickets, then abort its running reply.
/// Returns whether a reply was running. The order matters: a wake-up
/// registered on the slot before the tickets are voided is aborted with
/// the reply, and one that checks after finds its ticket void.
pub fn abort_turn(app: &AppHandle, conversation_id: i64) -> Result<bool, String> {
    app.state::<SubagentState>().cancel(conversation_id);
    chat::abort_reply(app, conversation_id)
}

/// Stop or delete on the conversation: [`abort_turn`], then stop its
/// children. Returns whether a reply was running. The reply is aborted
/// before the children stop, so it cannot start a run after they are
/// stopped.
pub fn stop_turn(app: &AppHandle, conversation_id: i64) -> Result<bool, String> {
    let aborted = abort_turn(app, conversation_id);
    super::stop_conversation(app, conversation_id);
    aborted
}
