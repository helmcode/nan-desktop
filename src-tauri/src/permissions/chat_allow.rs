//! "Allow in this chat": in memory only, never written to disk.
//!
//! The core OFFERS a key when it registers a card ([`ChatAllows::offer`])
//! and COMMITS it only when the user answers that card
//! ([`ChatAllows::commit`]). Every check and change happens under one lock,
//! so an answer that arrives after the account switched ([`ChatAllows::clear`]
//! bumps the epoch) or after its conversation was deleted
//! ([`ChatAllows::forget_conversation`]) never allows anything.

use std::collections::HashSet;
use std::sync::Mutex;

use super::Risk;

/// One "Allow in this chat": an action class on a resource (a grant id for
/// file changes and commands, a website origin for the browser, or the
/// connector id, its server's host and the tool name
/// (`{connector_id}@{host}/{tool}`) for a connector tool) in one
/// conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChatAllowKey {
    pub conversation_id: i64,
    pub risk: Risk,
    pub resource: String,
}

impl ChatAllowKey {
    pub fn new(conversation_id: i64, risk: Risk, resource: &str) -> Self {
        Self {
            conversation_id,
            risk,
            resource: resource.to_string(),
        }
    }

    /// The key a card offers for `risk` on `resource`: `None` when the risk
    /// cannot be allowed in a chat. Pure.
    pub fn offered(conversation_id: i64, risk: Risk, resource: &str) -> Option<Self> {
        risk.chat_allowable()
            .then(|| Self::new(conversation_id, risk, resource))
    }
}

/// A key offered on one card, tied to the epoch it was offered in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatOffer {
    pub key: ChatAllowKey,
    epoch: u64,
}

/// Why an offer could not be committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitError {
    /// The account switched or the conversation was deleted since the
    /// card was shown.
    Stale,
    /// The waiting action was gone (cancelled, timed out).
    NotReleased,
}

#[derive(Default)]
struct Inner {
    keys: HashSet<ChatAllowKey>,
    /// Bumped by [`ChatAllows::clear`].
    epoch: u64,
    /// Deleted conversations of this epoch (ids are never reused within an
    /// account: `AUTOINCREMENT`).
    forgotten: HashSet<i64>,
}

/// The running app's "Allow in this chat" answers. Lives in `ToolsState`.
#[derive(Default)]
pub struct ChatAllows {
    inner: Mutex<Inner>,
}

impl ChatAllows {
    /// Offer `key` on a card shown now. A poisoned lock offers epoch
    /// `u64::MAX`, which never commits.
    pub fn offer(&self, key: ChatAllowKey) -> ChatOffer {
        let epoch = self.inner.lock().map_or(u64::MAX, |inner| inner.epoch);
        ChatOffer { key, epoch }
    }

    /// Commit `offer` if it is still current: `release` (which hands the
    /// waiting action its "yes") runs under the lock, and the key is added
    /// only when it returns true. Nothing is allowed on any error.
    pub fn commit(
        &self,
        offer: ChatOffer,
        release: impl FnOnce() -> bool,
    ) -> Result<(), CommitError> {
        let Ok(mut inner) = self.inner.lock() else {
            return Err(CommitError::Stale);
        };
        if offer.epoch != inner.epoch || inner.forgotten.contains(&offer.key.conversation_id) {
            return Err(CommitError::Stale);
        }
        if !release() {
            return Err(CommitError::NotReleased);
        }
        inner.keys.insert(offer.key);
        Ok(())
    }

    /// A poisoned lock reads as "not allowed" (fail closed).
    pub fn allows(&self, key: &ChatAllowKey) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.keys.contains(key))
            .unwrap_or(false)
    }

    /// The conversation was deleted: drop its allows and refuse any later
    /// commit for it.
    pub fn forget_conversation(&self, conversation_id: i64) {
        if let Ok(mut inner) = self.inner.lock() {
            inner
                .keys
                .retain(|key| key.conversation_id != conversation_id);
            inner.forgotten.insert(conversation_id);
        }
    }

    /// The account switched: drop everything and make every offer made so
    /// far stale.
    pub fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.keys.clear();
            inner.forgotten.clear();
            inner.epoch = inner.epoch.wrapping_add(1);
        }
    }

    /// Test shortcut: offer and commit at once.
    #[cfg(test)]
    pub fn allow(&self, key: ChatAllowKey) {
        let offer = self.offer(key);
        let _ = self.commit(offer, || true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_allow_covers_only_the_same_class_resource_and_conversation() {
        let allows = ChatAllows::default();
        allows.allow(ChatAllowKey::new(1, Risk::FileChange, "g1"));
        assert!(allows.allows(&ChatAllowKey::new(1, Risk::FileChange, "g1")));
        assert!(
            !allows.allows(&ChatAllowKey::new(2, Risk::FileChange, "g1")),
            "other chat"
        );
        assert!(
            !allows.allows(&ChatAllowKey::new(1, Risk::FileChange, "g2")),
            "other folder"
        );
        assert!(
            !allows.allows(&ChatAllowKey::new(1, Risk::RunCommand, "g1")),
            "other class"
        );
        allows.allow(ChatAllowKey::new(
            1,
            Risk::BrowserSendOrPublish,
            "https://a.example",
        ));
        for other in [
            "http://a.example",
            "https://a.example:8443",
            "https://b.example",
        ] {
            assert!(
                !allows.allows(&ChatAllowKey::new(1, Risk::BrowserSendOrPublish, other)),
                "{other}"
            );
        }
    }

    #[test]
    fn a_key_is_offered_only_for_a_risk_that_can_be_allowed_in_a_chat() {
        assert_eq!(
            ChatAllowKey::offered(1, Risk::FileChange, "g1"),
            Some(ChatAllowKey::new(1, Risk::FileChange, "g1"))
        );
        assert_eq!(ChatAllowKey::offered(1, Risk::MoveOrDelete, "g1"), None);
    }

    #[test]
    fn a_commit_needs_a_current_offer_and_a_released_action() {
        let allows = ChatAllows::default();
        let key = ChatAllowKey::new(1, Risk::FileChange, "g1");

        let offer = allows.offer(key.clone());
        assert_eq!(
            allows.commit(offer, || false),
            Err(CommitError::NotReleased)
        );
        assert!(
            !allows.allows(&key),
            "a card nobody waits for allows nothing"
        );

        let offer = allows.offer(key.clone());
        allows.clear();
        let mut released = false;
        assert_eq!(
            allows.commit(offer, || {
                released = true;
                true
            }),
            Err(CommitError::Stale)
        );
        assert!(!released, "a stale answer never releases the action");
        assert!(!allows.allows(&key));

        let offer = allows.offer(key.clone());
        allows.forget_conversation(1);
        assert_eq!(allows.commit(offer, || true), Err(CommitError::Stale));
        assert!(!allows.allows(&key));

        let offer = allows.offer(ChatAllowKey::new(2, Risk::FileChange, "g1"));
        assert_eq!(allows.commit(offer, || true), Ok(()));
    }

    #[test]
    fn forgetting_a_conversation_or_clearing_drops_its_allows() {
        let allows = ChatAllows::default();
        allows.allow(ChatAllowKey::new(1, Risk::FileChange, "g1"));
        allows.allow(ChatAllowKey::new(2, Risk::RunCommand, "g1"));
        allows.forget_conversation(1);
        assert!(!allows.allows(&ChatAllowKey::new(1, Risk::FileChange, "g1")));
        assert!(allows.allows(&ChatAllowKey::new(2, Risk::RunCommand, "g1")));
        allows.clear();
        assert!(!allows.allows(&ChatAllowKey::new(2, Risk::RunCommand, "g1")));
    }
}
