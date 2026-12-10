//! Where the outside content of each conversation's current task came
//! from: web pages, and which connectors' results. Every mark also turns
//! on the outside-content guard of `crate::permissions`
//! (`ToolsState::mark_untrusted`); this record adds what the connectors'
//! own gate needs: a connector call runs under the guard after web pages
//! or another connector's results, never after its own connector's
//! results.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

/// Where untrusted content came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A page of the in-app browser or of the user's Chrome.
    Web,
    /// A result of a tool of the connector with this id.
    Connector(String),
}

/// What one conversation's current task read.
#[derive(Debug, Default)]
struct Marks {
    web: bool,
    /// The connectors whose results were read.
    connectors: BTreeSet<String>,
}

/// The guard state of every conversation (cleared by the user's next
/// message and on realm switches).
#[derive(Debug, Default)]
pub struct Untrusted(Mutex<HashMap<i64, Marks>>);

impl Untrusted {
    pub fn mark(&self, conversation_id: i64, source: Source) {
        if let Ok(mut marks) = self.0.lock() {
            let read = marks.entry(conversation_id).or_default();
            match source {
                Source::Web => read.web = true,
                Source::Connector(id) => {
                    read.connectors.insert(id);
                }
            }
        }
    }

    pub fn clear(&self, conversation_id: i64) {
        if let Ok(mut marks) = self.0.lock() {
            marks.remove(&conversation_id);
        }
    }

    pub fn clear_all(&self) {
        if let Ok(mut marks) = self.0.lock() {
            marks.clear();
        }
    }

    /// Whether a call of connector `connector_id` runs under the guard: the
    /// task read web pages or another connector's results. A poisoned lock
    /// says yes (fail closed).
    pub fn guards_connector(&self, conversation_id: i64, connector_id: &str) -> bool {
        self.0
            .lock()
            .map(|marks| {
                marks.get(&conversation_id).is_some_and(|read| {
                    read.web || read.connectors.iter().any(|id| id != connector_id)
                })
            })
            .unwrap_or(true)
    }
}

impl super::ToolsState {
    /// A web page or connector result was fed to the model in this
    /// conversation: the outside-content guard covers it until the user's
    /// next message.
    pub fn mark_untrusted(&self, conversation_id: i64, source: Source) {
        self.untrusted.mark(conversation_id, source);
        self.permissions.browsed.mark(conversation_id);
    }

    /// The user sent a new message: the outside-content guard of that
    /// conversation ends.
    pub fn clear_untrusted(&self, conversation_id: i64) {
        self.untrusted.clear(conversation_id);
        self.permissions.browsed.clear(conversation_id);
    }

    /// Whether a call of connector `connector_id` asks because the task
    /// read web pages or another connector's results.
    pub fn guards_connector(&self, conversation_id: i64, connector_id: &str) -> bool {
        self.untrusted
            .guards_connector(conversation_id, connector_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_per_conversation_and_cleared_by_the_next_message() {
        let untrusted = Untrusted::default();
        untrusted.mark(1, Source::Connector("docs".into()));
        untrusted.mark(1, Source::Web);
        assert!(untrusted.guards_connector(1, "docs"));
        assert!(!untrusted.guards_connector(2, "docs"));
        untrusted.clear(1);
        assert!(!untrusted.guards_connector(1, "docs"));
        untrusted.mark(3, Source::Web);
        untrusted.clear_all();
        assert!(!untrusted.guards_connector(3, "docs"));
    }

    #[test]
    fn a_connector_call_is_guarded_after_web_pages_or_another_connector_only() {
        let untrusted = Untrusted::default();
        assert!(!untrusted.guards_connector(1, "docs"));
        untrusted.mark(1, Source::Connector("docs".into()));
        assert!(!untrusted.guards_connector(1, "docs"));
        assert!(untrusted.guards_connector(1, "tickets"));
        assert!(!untrusted.guards_connector(2, "tickets"));
        untrusted.mark(2, Source::Web);
        assert!(untrusted.guards_connector(2, "docs"));
        untrusted.clear(1);
        assert!(!untrusted.guards_connector(1, "tickets"));
    }
}
