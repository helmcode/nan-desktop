//! The outside-content guard: conversations whose current task fed web
//! pages or connector results to the model. In Automatic, file changes,
//! commands and connector tools that write ask in such a conversation
//! until the user's next message
//! ([`super::Context::guard`]). In memory only.

use std::collections::HashSet;
use std::sync::Mutex;

/// The running app's browsed conversations. Lives in `ToolsState`.
#[derive(Default)]
pub struct BrowsingGuard {
    browsed: Mutex<HashSet<i64>>,
}

impl BrowsingGuard {
    /// A web page or a connector result was fed to the model in this
    /// conversation.
    pub fn mark(&self, conversation_id: i64) {
        if let Ok(mut browsed) = self.browsed.lock() {
            browsed.insert(conversation_id);
        }
    }

    /// The user sent a new message, or the conversation was deleted: the
    /// guard of that conversation ends.
    pub fn clear(&self, conversation_id: i64) {
        if let Ok(mut browsed) = self.browsed.lock() {
            browsed.remove(&conversation_id);
        }
    }

    /// The account switched: every guard ends.
    pub fn clear_all(&self) {
        if let Ok(mut browsed) = self.browsed.lock() {
            browsed.clear();
        }
    }

    /// Did the current task of this conversation read outside content? No
    /// conversation reads as "no"; a poisoned lock reads as "yes" (fail
    /// closed).
    pub fn active(&self, conversation_id: Option<i64>) -> bool {
        let Some(id) = conversation_id else {
            return false;
        };
        self.browsed
            .lock()
            .map(|set| set.contains(&id))
            .unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_is_per_conversation_and_ends_when_cleared() {
        let guard = BrowsingGuard::default();
        guard.mark(1);
        assert!(guard.active(Some(1)));
        assert!(!guard.active(Some(2)));
        assert!(!guard.active(None));
        guard.mark(2);
        guard.clear(1);
        assert!(!guard.active(Some(1)));
        assert!(guard.active(Some(2)));
        guard.clear_all();
        assert!(!guard.active(Some(2)));
    }

    #[test]
    fn a_poisoned_guard_reads_as_browsed() {
        let guard = BrowsingGuard::default();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = guard.browsed.lock();
            panic!("poison the lock");
        }));
        assert!(guard.active(Some(1)));
        assert!(!guard.active(None));
    }
}
