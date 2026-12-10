//! The outside-content guard: conversations whose current task fed the
//! model outside content, web pages or a skill another person wrote. In
//! Automatic, file changes and commands ask in such a conversation until
//! the user's next message ([`super::Context::guard`]). In memory only.

use std::collections::HashSet;
use std::sync::Mutex;

/// The running app's guarded conversations: those fed web pages and those
/// fed a skill, or a file of one, that the user did not write. Lives in
/// `ToolsState`.
#[derive(Default)]
pub struct BrowsingGuard {
    /// Conversations fed a web page.
    browsed: Mutex<HashSet<i64>>,
    /// Conversations fed a skill, or a file of one, the user did not write.
    skills: Mutex<HashSet<i64>>,
}

fn insert(set: &Mutex<HashSet<i64>>, conversation_id: i64) {
    if let Ok(mut set) = set.lock() {
        set.insert(conversation_id);
    }
}

fn remove(set: &Mutex<HashSet<i64>>, conversation_id: Option<i64>) {
    if let Ok(mut set) = set.lock() {
        match conversation_id {
            Some(id) => {
                set.remove(&id);
            }
            None => set.clear(),
        }
    }
}

/// Whether `set` holds the conversation; a poisoned lock reads as "yes"
/// (fail closed).
fn holds(set: &Mutex<HashSet<i64>>, conversation_id: Option<i64>) -> bool {
    let Some(id) = conversation_id else {
        return false;
    };
    set.lock().map(|set| set.contains(&id)).unwrap_or(true)
}

impl BrowsingGuard {
    /// A browser result was fed to the model in this conversation.
    pub fn mark(&self, conversation_id: i64) {
        insert(&self.browsed, conversation_id);
    }

    /// The model loaded a skill, or a file of one, that the user did not
    /// write.
    pub fn mark_skill(&self, conversation_id: i64) {
        insert(&self.skills, conversation_id);
    }

    /// The user sent a new message, or the conversation was deleted: the
    /// guard of that conversation ends.
    pub fn clear(&self, conversation_id: i64) {
        remove(&self.browsed, Some(conversation_id));
        remove(&self.skills, Some(conversation_id));
    }

    /// The account switched: every guard ends.
    pub fn clear_all(&self) {
        remove(&self.browsed, None);
        remove(&self.skills, None);
    }

    /// Did the current task of this conversation read web pages?
    pub fn read_web(&self, conversation_id: Option<i64>) -> bool {
        holds(&self.browsed, conversation_id)
    }

    /// Did the current task of this conversation load a skill another
    /// person wrote?
    pub fn read_skill(&self, conversation_id: Option<i64>) -> bool {
        holds(&self.skills, conversation_id)
    }

    /// Did the current task of this conversation read outside content? No
    /// conversation reads as "no"; a poisoned lock reads as "yes".
    pub fn active(&self, conversation_id: Option<i64>) -> bool {
        self.read_web(conversation_id) || self.read_skill(conversation_id)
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
    fn a_skill_load_guards_the_conversation_apart_from_browsing() {
        let guard = BrowsingGuard::default();
        guard.mark_skill(3);
        assert!(guard.active(Some(3)));
        assert!(guard.read_skill(Some(3)));
        assert!(!guard.read_web(Some(3)));
        guard.mark(3);
        guard.clear(3);
        assert!(!guard.active(Some(3)));
        guard.mark_skill(4);
        guard.clear_all();
        assert!(!guard.active(Some(4)));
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
        let skills = BrowsingGuard::default();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = skills.skills.lock();
            panic!("poison the lock");
        }));
        assert!(skills.read_skill(Some(1)));
        assert!(skills.active(Some(1)));
    }
}
