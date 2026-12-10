//! Inline approval requests (S14).
//!
//! When the permission level asks, an action is approved through a card in
//! the chat stream instead of a native dialog. The card is only the AFFORDANCE: the core
//! creates every request ([`ApprovalBroker::register`]), emits it as a
//! `tools://approval-request` event and waits for the answer. The renderer
//! can only ANSWER a request that is currently pending
//! (`tools_approval_respond` → [`ApprovalBroker::respond`]): unknown,
//! answered, expired or abandoned ids are rejected, so a compromised
//! renderer can neither originate an approval nor replay one. Each answer
//! is single-use. A request may also offer "Allow in this chat"
//! ([`ApprovalBroker::allow_in_chat`]): what it would allow is set by the
//! core when it registers the request, never by the renderer, and is
//! committed only while the account and the conversation are the ones
//! the card was shown for (`crate::permissions::ChatAllows`). A request
//! that is not answered within its deadline counts
//! as declined.
//!
//! The pending entry is owned by an RAII [`ApprovalTicket`]: when the
//! waiting chat task finishes or is aborted (stop button, new message), the
//! ticket drops and the id stops being answerable.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::oneshot;

use super::Rejection;
use crate::permissions::{ChatAllowKey, ChatAllows, ChatOffer, CommitError};

/// `tools://approval-request` payload: everything the card shows. Built by
/// the core from the STORED proposal (never from renderer input). `title`
/// and `text` are ready-made Spanish copy (the native dialog wording); the
/// structured fields let the renderer localize.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    /// The folder allows this action without asking, but the assistant
    /// browsed the web in this task (in-app browser protection).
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
    sender: oneshot::Sender<bool>,
    chat_offer: Option<ChatOffer>,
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
    receiver: Option<oneshot::Receiver<bool>>,
}

impl ApprovalBroker {
    /// Create a pending request with a fresh unguessable id; `chat_offer`
    /// is what "Allow in this chat" would allow, when the card offers it.
    pub fn register(&self, chat_offer: Option<ChatOffer>) -> Result<ApprovalTicket<'_>, Rejection> {
        let (sender, receiver) = oneshot::channel();
        let id = uuid::Uuid::new_v4().to_string();
        self.pending
            .lock()
            .map_err(|_| Rejection::new("io", "approval state poisoned"))?
            .insert(id.clone(), Pending { sender, chat_offer });
        Ok(ApprovalTicket {
            broker: self,
            id,
            receiver: Some(receiver),
        })
    }

    /// Answer a pending request (single-use). Unknown, already answered or
    /// withdrawn ids are rejected with `unknown_approval`.
    pub fn respond(&self, approval_id: &str, granted: bool) -> Result<(), Rejection> {
        let pending = self
            .pending
            .lock()
            .map_err(|_| Rejection::new("io", "approval state poisoned"))?
            .remove(approval_id)
            .ok_or_else(unknown_approval)?;
        pending.sender.send(granted).map_err(|_| {
            Rejection::new(
                "unknown_approval",
                "the approval request is no longer waiting",
            )
        })
    }

    /// What "Allow in this chat" would allow on a pending request, without
    /// answering it.
    pub fn chat_offer(&self, approval_id: &str) -> Result<ChatOffer, Rejection> {
        self.pending
            .lock()
            .map_err(|_| Rejection::new("io", "approval state poisoned"))?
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
    pub fn allow_in_chat(
        &self,
        approval_id: &str,
        allows: &ChatAllows,
    ) -> Result<ChatAllowKey, Rejection> {
        let pending = {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| Rejection::new("io", "approval state poisoned"))?;
            let offered = map.get(approval_id).ok_or_else(unknown_approval)?;
            if offered.chat_offer.is_none() {
                return Err(not_offered());
            }
            map.remove(approval_id).ok_or_else(unknown_approval)?
        };
        let Some(offer) = pending.chat_offer else {
            return Err(not_offered());
        };
        let key = offer.key.clone();
        let sender = pending.sender;
        allows
            .commit(offer, move || sender.send(true).is_ok())
            .map_err(|err| match err {
                CommitError::Stale => Rejection::new(
                    "stale_approval",
                    "the conversation or the account changed since this card was shown",
                ),
                CommitError::NotReleased => Rejection::new(
                    "unknown_approval",
                    "the approval request is no longer waiting",
                ),
            })?;
        Ok(key)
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
    pub async fn wait(mut self, timeout: Duration) -> bool {
        let Some(receiver) = self.receiver.take() else {
            return false;
        };
        matches!(tokio::time::timeout(timeout, receiver).await, Ok(Ok(true)))
    }
}

impl Drop for ApprovalTicket<'_> {
    fn drop(&mut self) {
        self.broker.withdraw(&self.id);
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(broker.allow_in_chat(&id, &allows).expect("allow"), key);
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
