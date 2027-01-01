//! Inline approval requests (S14).
//!
//! When the permission level asks, an action is approved through a card
//! in the chat stream instead of a native dialog. The card is only the
//! AFFORDANCE: the core creates every request
//! ([`ApprovalBroker::register`]), emits it as a `tools://approval-request`
//! event and waits for the answer. The renderer can only ANSWER a request
//! that is currently pending (`tools_approval_respond` →
//! [`ApprovalBroker::respond`]): unknown, answered, expired or abandoned
//! ids are rejected, so a compromised renderer can neither originate an
//! approval nor replay one. Each answer is single-use. A request may also
//! offer "Allow in this chat" ([`ApprovalBroker::allow_in_chat`]): what it
//! would allow is set by the core when it registers the request, never by
//! the renderer, and is committed only while the account and the
//! conversation are the ones the card was shown for
//! (`crate::permissions::ChatAllows`). A request that is not answered
//! within its deadline counts as declined.
//!
//! The pending entry is owned by an RAII [`ApprovalTicket`]: when the
//! waiting chat task finishes or is aborted (stop button, new message), the
//! ticket drops and the id stops being answerable.
//!
//! [`approve_proposal`] decides a stored tool proposal under the level and
//! routes it: no prompt, an inline card, or the native dialog when a
//! computer-wide grant is involved.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::future::Future;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::oneshot;

use tauri::{AppHandle, Emitter, Manager};

use super::audit::{self, AuditEntry};
use super::grants::{GrantScope, GrantsStore};
use super::question::{Question, QuestionAnswer};
use super::{
    PROPOSAL_TTL, PendingProposal, Rejection, ToolsState, approval_request, audit_event,
    confirmation_text, deny, load_store, native_confirm, off_main_thread,
};
use crate::permissions::{self, ChatAllowKey, ChatAllows, ChatOffer, CommitError, Decision, Risk};

/// `tools://approval-request` payload: everything the card shows. Built by
/// the core from the STORED proposal (never from renderer input). `title`
/// and `text` are ready-made Spanish copy (the native dialog wording); the
/// structured fields let the renderer localize.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub conversation_id: Option<i64>,
    /// Tool action kind (`write_file`, `delete_path`, `run_command`, …).
    pub action: String,
    pub title: String,
    pub text: String,
    pub summary: String,
    pub path: Option<String>,
    /// move_path destination.
    pub dest_path: Option<String>,
    /// run_command command line.
    pub command: Option<String>,
    /// Bounded change preview for writes.
    pub diff_preview: Option<String>,
    /// delete_path without a reachable trash.
    pub permanent: bool,
    pub expires_in_secs: u64,
    /// The level would run it, but the outside-content guard asks (the
    /// assistant read web pages or connector results in this task).
    pub after_browsing: bool,
    /// `share_artifact`: what the share does (file, audience, expiry, risk).
    /// Absent on every other action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share: Option<ShareAsk>,
    /// Browser cards with the extension: the assistant's one-sentence
    /// `action_summary` of the call (D23), shown as its claim next to the
    /// host. Model text: never audited, never part of `title`/`text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_summary: Option<String>,
    /// Browser cards: the request came from the user's Chrome (the
    /// extension backend), so the card points at a Chrome tab, not at the
    /// app's browser window. `false` on every other card.
    pub in_chrome: bool,
    /// `connector_confirm`: the question an MCP server asks the user.
    /// Absent on every other action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Question>,
    /// What "Allow in this chat" would allow, when the card offers it.
    /// Core-only: the renderer sees just `allow_in_chat: bool`.
    #[serde(rename = "allow_in_chat", serialize_with = "offered")]
    pub chat_allow: Option<ChatOffer>,
}

fn offered<S: serde::Serializer>(offer: &Option<ChatOffer>, out: S) -> Result<S::Ok, S::Error> {
    out.serialize_bool(offer.is_some())
}

/// The share an inline `share_artifact` card asks about, built by the core
/// from the validated tool call (never from renderer input).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShareAsk {
    /// The file's base name.
    pub file_name: String,
    /// Where the file is, so the user can tell WHICH file is shared:
    /// `folder` (`location` = the full path, home as `~`), `website` or
    /// `conversation` (a file written in THIS conversation's temp folder;
    /// `location` = its name) or `generated` (an image this app made).
    pub source: String,
    pub location: String,
    pub title: String,
    /// `public`, `emails` or `org`.
    pub audience: String,
    /// The recipients (scope `emails` only).
    pub recipients: Vec<String>,
    /// Days until the link expires; 0 = never (org only).
    pub expires_days: u32,
    /// The recipients get the link by email.
    pub notify: bool,
    /// The risk the user's "Allow" acknowledges: `public` or `external`.
    pub risk: Option<String>,
}

/// `tools://approval-resolved` payload: the request is closed (answered,
/// expired or abandoned) and its card must stop accepting input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalResolved {
    pub approval_id: String,
    pub granted: bool,
}

/// One pending inline approval.
struct Pending {
    sender: oneshot::Sender<Answer>,
    chat_offer: Option<ChatOffer>,
    /// What the card asks; `None` on a yes-or-no request.
    question: Option<Question>,
}

/// How the user answered a request.
#[derive(Debug, PartialEq)]
enum Answer {
    Denied,
    Granted,
    Question(QuestionAnswer),
}

/// Pending inline approvals keyed by approval id.
#[derive(Default)]
pub struct ApprovalBroker {
    pending: Mutex<HashMap<String, Pending>>,
}

/// Ownership of one pending request; dropping it withdraws the request.
pub struct ApprovalTicket<'a> {
    broker: &'a ApprovalBroker,
    pub id: String,
    receiver: Option<oneshot::Receiver<Answer>>,
}

impl ApprovalBroker {
    /// Create a pending request with a fresh unguessable id; `chat_offer`
    /// is what "Allow in this chat" would allow, when the card offers it.
    pub fn register(&self, chat_offer: Option<ChatOffer>) -> Result<ApprovalTicket<'_>, Rejection> {
        self.insert(chat_offer, None)
    }

    /// Create a pending request answered with what `question` asks.
    pub fn register_question(&self, question: Question) -> Result<ApprovalTicket<'_>, Rejection> {
        self.insert(None, Some(question))
    }

    fn insert(
        &self,
        chat_offer: Option<ChatOffer>,
        question: Option<Question>,
    ) -> Result<ApprovalTicket<'_>, Rejection> {
        let (sender, receiver) = oneshot::channel();
        let id = uuid::Uuid::new_v4().to_string();
        let pending = Pending {
            sender,
            chat_offer,
            question,
        };
        self.pending
            .lock()
            .map_err(|_| poisoned())?
            .insert(id.clone(), pending);
        Ok(ApprovalTicket {
            broker: self,
            id,
            receiver: Some(receiver),
        })
    }

    /// Answer a pending request (single-use). Unknown, already answered or
    /// withdrawn ids are rejected with `unknown_approval`. A question can
    /// only be closed this way: a plain "yes" answers nothing, so it is
    /// refused and the request stays answerable.
    pub fn respond(&self, approval_id: &str, granted: bool) -> Result<(), Rejection> {
        if granted {
            self.answer(approval_id, Answer::Granted, |question| question.is_none())
        } else {
            self.answer(approval_id, Answer::Denied, |_| true)
        }
    }

    /// Answer a pending question (single-use). An answer it cannot have is
    /// refused and the request stays answerable.
    pub fn answer_question(
        &self,
        approval_id: &str,
        answer: QuestionAnswer,
    ) -> Result<(), Rejection> {
        let given = Answer::Question(answer.clone());
        self.answer(approval_id, given, |question| {
            question.is_some_and(|question| question.takes(&answer))
        })
    }

    fn answer(
        &self,
        approval_id: &str,
        answer: Answer,
        fits: impl Fn(Option<&Question>) -> bool,
    ) -> Result<(), Rejection> {
        let sender = {
            let mut map = self.pending.lock().map_err(|_| poisoned())?;
            let Entry::Occupied(entry) = map.entry(approval_id.to_string()) else {
                return Err(unknown_approval());
            };
            if !fits(entry.get().question.as_ref()) {
                return Err(Rejection::new(
                    "not_offered",
                    "this request does not offer that answer",
                ));
            }
            entry.remove().sender
        };
        sender.send(answer).map_err(|_| no_longer_waiting())
    }

    /// What "Allow in this chat" would allow on a pending request, without
    /// answering it.
    pub fn chat_offer(&self, approval_id: &str) -> Result<ChatOffer, Rejection> {
        self.pending
            .lock()
            .map_err(|_| poisoned())?
            .get(approval_id)
            .ok_or_else(unknown_approval)?
            .chat_offer
            .clone()
            .ok_or_else(not_offered)
    }

    /// Answer a pending request with "Allow in this chat" (single-use). A
    /// request that did not offer it is refused with `not_offered` and
    /// stays answerable. Otherwise the request is taken and its offer
    /// committed: the waiting action is released and the key recorded
    /// together, or neither happens (`stale_approval` when the account
    /// switched or the conversation was deleted since the card was shown;
    /// the action is then declined).
    pub fn allow_in_chat(&self, approval_id: &str, allows: &ChatAllows) -> Result<(), Rejection> {
        let (offer, sender) = {
            let mut map = self.pending.lock().map_err(|_| poisoned())?;
            let Entry::Occupied(mut entry) = map.entry(approval_id.to_string()) else {
                return Err(unknown_approval());
            };
            // A request without an offer is left untouched (still answerable).
            let Some(offer) = entry.get_mut().chat_offer.take() else {
                return Err(not_offered());
            };
            (offer, entry.remove().sender)
        };
        allows
            .commit(offer, move || sender.send(Answer::Granted).is_ok())
            .map_err(|err| match err {
                CommitError::Stale => Rejection::new(
                    "stale_approval",
                    "the conversation or the account changed since this card was shown",
                ),
                CommitError::NotReleased => no_longer_waiting(),
            })
    }

    /// Number of requests currently answerable.
    #[cfg(test)]
    pub fn pending_count(&self) -> usize {
        self.pending.lock().map(|map| map.len()).unwrap_or(0)
    }

    fn withdraw(&self, approval_id: &str) {
        if let Ok(mut map) = self.pending.lock() {
            map.remove(approval_id);
        }
    }
}

fn unknown_approval() -> Rejection {
    Rejection::new(
        "unknown_approval",
        "no pending approval request with this id",
    )
}

fn poisoned() -> Rejection {
    Rejection::new("io", "approval state poisoned")
}

fn no_longer_waiting() -> Rejection {
    Rejection::new(
        "unknown_approval",
        "the approval request is no longer waiting",
    )
}

fn not_offered() -> Rejection {
    Rejection::new(
        "not_offered",
        "this request does not offer allowing in this chat",
    )
}

impl ApprovalTicket<'_> {
    /// Wait for the user's answer. Anything but an explicit grant within
    /// `timeout` (deny, timeout, withdrawn) is `false`. The request is
    /// withdrawn when this returns.
    pub async fn wait(self, timeout: Duration) -> bool {
        self.answer(timeout).await == Answer::Granted
    }

    /// Wait for the user's answer to a question. `None` when they closed it
    /// or `timeout` passed.
    pub async fn wait_question(self, timeout: Duration) -> Option<QuestionAnswer> {
        match self.answer(timeout).await {
            Answer::Question(answer) => Some(answer),
            Answer::Denied | Answer::Granted => None,
        }
    }

    async fn answer(mut self, timeout: Duration) -> Answer {
        let Some(receiver) = self.receiver.take() else {
            return Answer::Denied;
        };
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) | Err(_) => Answer::Denied,
        }
    }
}

impl Drop for ApprovalTicket<'_> {
    fn drop(&mut self) {
        self.broker.withdraw(&self.id);
    }
}

/// How one proposal gets approved under the permission level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRoute {
    /// The level (or "Allow in this chat") lets it run: no prompt.
    Auto,
    /// An inline card in the chat stream.
    Inline,
    /// A computer-wide grant is involved and the action must ask: the
    /// native per-action dialog.
    Native,
}

/// Whether any end of the proposal is governed by a computer-wide grant.
fn touches_computer_wide(store: &GrantsStore, proposal: &PendingProposal) -> bool {
    [
        proposal.grant_id.as_deref(),
        proposal.dest_grant_id.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter_map(|id| store.grant_by_id(id))
    .any(|grant| grant.scope == GrantScope::ComputerWide)
}

/// What "Allow in this chat" covers for a proposal of `risk`: its action
/// class on the grant it resolved through. `None` when the risk cannot be
/// allowed in a chat (deletes, moves) or the proposal has no conversation
/// or grant.
fn chat_allow_key(proposal: &PendingProposal, risk: Risk) -> Option<ChatAllowKey> {
    ChatAllowKey::offered(
        proposal.conversation_id?,
        risk,
        proposal.grant_id.as_deref()?,
    )
}

/// The sentence the native dialog adds when only the browsing guard made
/// it ask.
pub const AFTER_BROWSING_NOTE: &str = "Se pregunta porque el asistente ha leído páginas web o resultados de conectores en esta tarea.";

/// The two user-facing approval affordances. Production: native dialog +
/// inline card over IPC ([`AppApprover`]); tests: a recording fake.
pub(crate) trait Approver: Sync {
    /// Native per-action dialog (computer-wide).
    fn native(&self, title: String, text: String) -> impl Future<Output = bool> + Send;
    /// Inline card: `request.approval_id` is empty, the approver registers
    /// the pending request and fills it in.
    fn inline(&self, request: ApprovalRequest) -> impl Future<Output = bool> + Send;
    /// Inline card with the question in `request.confirm`: the user's
    /// answer, or `None` when they gave none.
    fn question(
        &self,
        _request: ApprovalRequest,
    ) -> impl Future<Output = Option<QuestionAnswer>> + Send {
        std::future::ready(None)
    }
}

/// Decide and, when it asks, obtain approval for a stored proposal. A run
/// without a prompt is audited with the level and its reason; a declined
/// or expired prompt discards the proposal (audited deny) and returns
/// `declined`.
pub(crate) async fn approve_proposal<A: Approver>(
    dir: &Path,
    state: &ToolsState,
    approver: &A,
    proposal: &PendingProposal,
) -> Result<ApprovalRoute, Rejection> {
    let store = load_store(dir)?;
    let level = store.permission_level;
    let risk = Risk::from_kind(proposal.action.kind());
    let chat_key = chat_allow_key(proposal, risk);
    let decision = permissions::decide_keyed(
        level,
        risk,
        chat_key.as_ref(),
        state.permissions.browsed.active(proposal.conversation_id),
        |key| state.permissions.chat_allows.allows(key),
    );
    audit_event(
        dir,
        AuditEntry {
            ts: audit::timestamp_now_rfc3339(),
            event: "approve".into(),
            action: proposal.action.kind().into(),
            outcome: if decision.runs() { "ok" } else { "asked" }.into(),
            grant_id: proposal.grant_id.clone(),
            profile_id: Some(proposal.profile_id.clone()),
            detail: Some(decision.audit_detail(level)),
        },
    )?;
    let after_browsing = decision == Decision::Ask(permissions::AskReason::Guard);
    let route = if decision.runs() {
        ApprovalRoute::Auto
    } else if touches_computer_wide(&store, proposal) {
        ApprovalRoute::Native
    } else {
        ApprovalRoute::Inline
    };
    let approved = match route {
        ApprovalRoute::Auto => true,
        ApprovalRoute::Native => {
            let (title, mut text) = confirmation_text(
                &proposal.action,
                &proposal.summary,
                proposal.diff.as_deref(),
            );
            if after_browsing {
                text = format!("{text}\n\n{AFTER_BROWSING_NOTE}");
            }
            approver.native(title, text).await
        }
        ApprovalRoute::Inline => {
            let mut request = approval_request(proposal);
            // The card says why it asks when only the guard made it ask.
            request.after_browsing = after_browsing;
            request.chat_allow = chat_key.map(|key| state.permissions.chat_allows.offer(key));
            approver.inline(request).await
        }
    };
    if !approved {
        deny(dir, state, &proposal.id).map_err(|msg| Rejection::new("io", msg))?;
        return Err(Rejection::new(
            "declined",
            "the user did not allow this action",
        ));
    }
    Ok(route)
}

/// Production approver: native dialogs through the dialog plugin, inline
/// cards through `tools://approval-request` / `tools_approval_respond`.
pub(crate) struct AppApprover {
    pub app: AppHandle,
}

/// Emits `tools://approval-resolved` for one inline request when dropped.
struct ResolvedOnDrop {
    app: AppHandle,
    approval_id: String,
    granted: bool,
}

impl Drop for ResolvedOnDrop {
    fn drop(&mut self) {
        let approval_id = std::mem::take(&mut self.approval_id);
        let resolved = ApprovalResolved {
            approval_id,
            granted: self.granted,
        };
        let _ = self.app.emit("tools://approval-resolved", resolved);
    }
}

impl Approver for AppApprover {
    fn native(&self, title: String, text: String) -> impl Future<Output = bool> + Send {
        let app = self.app.clone();
        async move {
            off_main_thread(move || native_confirm(&app, &title, text, "Permitir", "No permitir"))
                .await
                .unwrap_or(false)
        }
    }

    fn inline(&self, request: ApprovalRequest) -> impl Future<Output = bool> + Send {
        let app = self.app.clone();
        async move {
            let state = app.state::<ToolsState>();
            let Ok(ticket) = state.approvals.register(request.chat_allow.clone()) else {
                return false;
            };
            let Some(mut resolved) = show(&app, request, &ticket) else {
                return false;
            };
            resolved.granted = ticket.wait(PROPOSAL_TTL).await;
            resolved.granted
        }
    }

    fn question(
        &self,
        request: ApprovalRequest,
    ) -> impl Future<Output = Option<QuestionAnswer>> + Send {
        let app = self.app.clone();
        async move {
            let state = app.state::<ToolsState>();
            let question = request.confirm.clone()?;
            let wait = Duration::from_secs(request.expires_in_secs);
            let ticket = state.approvals.register_question(question).ok()?;
            let mut resolved = show(&app, request, &ticket)?;
            let answer = ticket.wait_question(wait).await;
            resolved.granted = matches!(answer, Some(QuestionAnswer::Accept { .. }));
            answer
        }
    }
}

/// Show the card of `request`, answered through `ticket`. The card closes
/// when the returned value drops: answered, expired, or its wait abandoned
/// (its task was stopped). `None` when it could not be shown.
fn show(
    app: &AppHandle,
    mut request: ApprovalRequest,
    ticket: &ApprovalTicket<'_>,
) -> Option<ResolvedOnDrop> {
    request.approval_id = ticket.id.clone();
    app.emit("tools://approval-request", &request).ok()?;
    Some(ResolvedOnDrop {
        app: app.clone(),
        approval_id: ticket.id.clone(),
        granted: false,
    })
}

#[cfg(test)]
mod tests {
    use super::super::question::{Choice, Field, Input};
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn renderer_cannot_answer_an_id_the_core_never_created() {
        let broker = ApprovalBroker::default();
        let err = broker.respond("forged-id", true).expect_err("forged");
        assert_eq!(err.kind, "unknown_approval");
        assert_eq!(broker.pending_count(), 0);
    }

    #[test]
    fn a_grant_resolves_the_waiting_request_once() {
        let broker = ApprovalBroker::default();
        let ticket = broker.register(None).expect("register");
        let id = ticket.id.clone();
        assert_eq!(broker.pending_count(), 1);
        broker.respond(&id, true).expect("answer");
        assert!(block_on(ticket.wait(Duration::from_secs(5))), "granted");
        // Single-use: replaying the same answer is rejected.
        assert_eq!(
            broker.respond(&id, true).expect_err("replay").kind,
            "unknown_approval"
        );
        assert_eq!(broker.pending_count(), 0);
    }

    #[test]
    fn a_deny_or_a_timeout_is_not_a_grant() {
        let broker = ApprovalBroker::default();
        let ticket = broker.register(None).expect("register");
        broker.respond(&ticket.id.clone(), false).expect("deny");
        assert!(!block_on(ticket.wait(Duration::from_secs(5))));

        let ticket = broker.register(None).expect("register");
        let id = ticket.id.clone();
        assert!(!block_on(ticket.wait(Duration::from_millis(20))), "timeout");
        assert_eq!(
            broker.respond(&id, true).expect_err("expired").kind,
            "unknown_approval",
            "an expired request can no longer be granted"
        );
    }

    #[test]
    fn dropping_the_ticket_withdraws_the_request() {
        let broker = ApprovalBroker::default();
        let ticket = broker.register(None).expect("register");
        let id = ticket.id.clone();
        drop(ticket); // the chat task was stopped / aborted
        assert_eq!(broker.pending_count(), 0);
        assert_eq!(
            broker.respond(&id, true).expect_err("withdrawn").kind,
            "unknown_approval"
        );
    }

    #[test]
    fn ids_are_unique_per_request() {
        let broker = ApprovalBroker::default();
        let a = broker.register(None).expect("a");
        let b = broker.register(None).expect("b");
        assert_ne!(a.id, b.id);
        assert_eq!(broker.pending_count(), 2);
    }

    #[test]
    fn allow_in_chat_answers_only_an_offered_request_and_records_its_key() {
        use crate::permissions::{ChatAllowKey, ChatAllows, Risk};
        let broker = ApprovalBroker::default();
        let allows = ChatAllows::default();
        let key = ChatAllowKey::new(7, Risk::FileChange, "g1");

        let plain = broker.register(None).expect("register");
        assert_eq!(
            broker.chat_offer(&plain.id).expect_err("not offered").kind,
            "not_offered"
        );
        let err = broker
            .allow_in_chat(&plain.id, &allows)
            .expect_err("not offered");
        assert_eq!(err.kind, "not_offered");
        assert_eq!(
            broker.pending_count(),
            1,
            "a refused allow keeps the card answerable"
        );
        drop(plain);

        let offered = broker
            .register(Some(allows.offer(key.clone())))
            .expect("register");
        let id = offered.id.clone();
        assert_eq!(broker.chat_offer(&id).expect("offer").key, key);
        broker.allow_in_chat(&id, &allows).expect("allow");
        assert!(allows.allows(&key));
        assert!(
            block_on(offered.wait(Duration::from_secs(1))),
            "the action runs"
        );
        assert_eq!(
            broker
                .allow_in_chat(&id, &allows)
                .expect_err("single use")
                .kind,
            "unknown_approval"
        );
        assert_eq!(
            broker
                .allow_in_chat("forged", &allows)
                .expect_err("forged")
                .kind,
            "unknown_approval"
        );
    }

    #[test]
    fn a_stale_or_abandoned_allow_in_chat_allows_nothing_and_runs_nothing() {
        use crate::permissions::{ChatAllowKey, ChatAllows, Risk};
        let broker = ApprovalBroker::default();
        let allows = ChatAllows::default();
        let key = ChatAllowKey::new(7, Risk::FileChange, "g1");

        // The account switched while the card was open.
        let ticket = broker
            .register(Some(allows.offer(key.clone())))
            .expect("register");
        let id = ticket.id.clone();
        allows.clear();
        assert_eq!(
            broker.allow_in_chat(&id, &allows).expect_err("stale").kind,
            "stale_approval"
        );
        assert!(!allows.allows(&key));
        assert!(
            !block_on(ticket.wait(Duration::from_secs(1))),
            "the action is declined"
        );

        // The conversation was deleted while the card was open.
        let ticket = broker
            .register(Some(allows.offer(key.clone())))
            .expect("register");
        let id = ticket.id.clone();
        allows.forget_conversation(7);
        assert_eq!(
            broker.allow_in_chat(&id, &allows).expect_err("stale").kind,
            "stale_approval"
        );
        assert!(!block_on(ticket.wait(Duration::from_secs(1))));
        assert!(!allows.allows(&key));
    }

    #[test]
    fn a_question_takes_only_an_answer_it_can_have() {
        let broker = ApprovalBroker::default();
        let wait = Duration::from_secs(1);
        let accept = |value: &str| QuestionAnswer::Accept {
            content: serde_json::Map::from_iter([("choice".to_owned(), value.into())]),
        };
        let ask = || {
            let options = ["ONCE", "DENY"].map(|value| Choice {
                value: value.into(),
                label: value.into(),
            });
            let question = Question::Form {
                message: "m".into(),
                fields: vec![Field {
                    name: "choice".into(),
                    title: None,
                    description: None,
                    required: true,
                    input: Input::One {
                        options: options.into(),
                        default: None,
                    },
                }],
            };
            broker.register_question(question).expect("register")
        };

        let ticket = ask();
        let id = ticket.id.clone();
        for refused in [
            broker.answer_question(&id, accept("ALWAYS")),
            broker.respond(&id, true),
        ] {
            assert_eq!(refused.expect_err("not offered").kind, "not_offered");
        }
        let allows = crate::permissions::ChatAllows::default();
        let chat = broker.allow_in_chat(&id, &allows);
        assert_eq!(chat.expect_err("no chat offer").kind, "not_offered");
        // None of those closed the card.
        broker.answer_question(&id, accept("ONCE")).expect("fits");
        assert_eq!(block_on(ticket.wait_question(wait)), Some(accept("ONCE")));
        let again = broker.answer_question(&id, accept("ONCE"));
        assert_eq!(again.expect_err("single use").kind, "unknown_approval");

        let ticket = ask();
        let declined = broker.answer_question(&ticket.id, QuestionAnswer::Decline);
        declined.expect("a question can be declined");
        assert_eq!(
            block_on(ticket.wait_question(wait)),
            Some(QuestionAnswer::Decline)
        );

        let ticket = ask();
        broker.respond(&ticket.id, false).expect("close");
        assert_eq!(block_on(ticket.wait_question(wait)), None);
        let expired = block_on(ask().wait_question(Duration::from_millis(1)));
        assert_eq!(expired, None);

        // A yes-or-no request asks no question.
        let plain = broker.register(None).expect("register");
        let answered = broker.answer_question(&plain.id, QuestionAnswer::Decline);
        assert_eq!(answered.expect_err("no question").kind, "not_offered");
    }

    #[test]
    fn the_card_sees_only_whether_allow_in_chat_is_offered() {
        use crate::permissions::{ChatAllowKey, ChatAllows, Risk};
        let mut request = ApprovalRequest {
            approval_id: "a".into(),
            conversation_id: Some(1),
            action: "write_file".into(),
            title: String::new(),
            text: String::new(),
            summary: String::new(),
            path: None,
            dest_path: None,
            command: None,
            diff_preview: None,
            permanent: false,
            expires_in_secs: 1,
            after_browsing: false,
            share: None,
            action_summary: None,
            in_chrome: false,
            confirm: None,
            chat_allow: None,
        };
        let json = serde_json::to_value(&request).expect("json");
        assert_eq!(json["allow_in_chat"], false);
        request.chat_allow =
            Some(ChatAllows::default().offer(ChatAllowKey::new(1, Risk::FileChange, "g1")));
        let json = serde_json::to_value(&request).expect("json");
        assert_eq!(json["allow_in_chat"], true);
        assert!(json.get("chat_allow").is_none() && !json.to_string().contains("g1"));
    }
}
