//! The untrusted-content guard: which conversations' current task fed web
//! pages or connector results to the model, and where they came from.
//!
//! Web pages turn the guard on only while the browser itself asks (the
//! browser permission mode is "Preguntar siempre"). Connector results turn
//! it on in every browser mode, for commands, file changes and browser
//! actions alike: they reach the model without any site card. A connector
//! call in "Allow without asking" runs under the guard after web pages or
//! another connector's results, never after its own connector's results.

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

/// The sources one conversation's current task read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sources {
    pub web: bool,
    pub connector: bool,
}

impl Sources {
    /// Both sources: what a poisoned lock reads as (fail closed).
    const ALL: Sources = Sources {
        web: true,
        connector: true,
    };

    pub fn any(self) -> bool {
        self.web || self.connector
    }

    /// Whether the guard holds: connector content always, web content
    /// only while the browser permission does not allow without asking.
    pub fn guard_on(self, browser_allows: bool) -> bool {
        self.connector || (self.web && !browser_allows)
    }

    /// The audit detail of a prompt the guard caused.
    pub fn audit_detail(self) -> &'static str {
        match (self.web, self.connector) {
            (true, true) => {
                "allow mode suspended: the assistant read web pages and connector results in this task"
            }
            (false, true) => {
                "allow mode suspended: the assistant read connector results in this task"
            }
            _ => "allow mode suspended: the assistant read web pages in this task",
        }
    }
}

/// Whether a browser action runs without its site or send/publish/delete
/// card: the browser permission allows it and no connector result reached
/// the model in this task. Pure.
pub fn browser_runs_free(browser_allows: bool, sources: Sources) -> bool {
    browser_allows && !sources.connector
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

    /// What the conversation's current task read. A poisoned lock reads as
    /// both sources (fail closed).
    pub fn sources(&self, conversation_id: Option<i64>) -> Sources {
        let Some(id) = conversation_id else {
            return Sources::default();
        };
        self.0
            .lock()
            .map(|marks| {
                marks
                    .get(&id)
                    .map_or_else(Sources::default, |read| Sources {
                        web: read.web,
                        connector: !read.connectors.is_empty(),
                    })
            })
            .unwrap_or(Sources::ALL)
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

#[cfg(test)]
mod tests {
    use super::super::{ApprovalRoute, route_after_browsing};
    use super::*;

    fn read(source: Source) -> Sources {
        let untrusted = Untrusted::default();
        untrusted.mark(9, source);
        untrusted.sources(Some(9))
    }

    /// The route of an action a folder in allow mode would run without a
    /// prompt, with the browser permission in allow mode.
    fn route_with_browser_allowed(sources: Sources, action_kind: &str) -> ApprovalRoute {
        route_after_browsing(
            ApprovalRoute::Auto,
            action_kind,
            sources.any(),
            sources.guard_on(true),
            false,
        )
    }

    #[test]
    fn marks_are_per_conversation_and_cleared_by_the_next_message() {
        let untrusted = Untrusted::default();
        untrusted.mark(1, Source::Connector("docs".into()));
        untrusted.mark(1, Source::Web);
        assert_eq!(untrusted.sources(Some(1)), Sources::ALL);
        assert!(!untrusted.sources(Some(2)).any());
        assert!(!untrusted.sources(None).any());
        untrusted.clear(1);
        assert!(!untrusted.sources(Some(1)).any());
        untrusted.mark(3, Source::Web);
        untrusted.clear_all();
        assert!(!untrusted.sources(Some(3)).any());
    }

    #[test]
    fn after_a_connector_result_files_and_commands_ask_even_when_the_browser_allows() {
        let connector = read(Source::Connector("docs".into()));
        for kind in ["write_file", "run_command", "delete_path", "write_website"] {
            assert_eq!(
                route_with_browser_allowed(connector, kind),
                ApprovalRoute::Inline,
                "{kind}"
            );
        }
        assert_eq!(
            route_with_browser_allowed(connector, "read_file"),
            ApprovalRoute::Auto
        );
        assert_eq!(
            route_after_browsing(
                ApprovalRoute::Auto,
                "write_file",
                connector.any(),
                connector.guard_on(true),
                true,
            ),
            ApprovalRoute::Native
        );
    }

    #[test]
    fn web_pages_alone_keep_the_browser_allow_mode() {
        let web = read(Source::Web);
        assert_eq!(
            route_with_browser_allowed(web, "write_file"),
            ApprovalRoute::Auto
        );
        assert!(web.guard_on(false));
    }

    #[test]
    fn after_a_connector_result_browser_actions_ask_even_when_the_browser_allows() {
        assert!(!browser_runs_free(
            true,
            read(Source::Connector("docs".into()))
        ));
        assert!(browser_runs_free(true, read(Source::Web)));
        assert!(browser_runs_free(true, Sources::default()));
        assert!(!browser_runs_free(false, Sources::default()));
    }

    #[test]
    fn the_audit_detail_names_the_source() {
        assert!(
            read(Source::Connector("docs".into()))
                .audit_detail()
                .contains("connector results")
        );
        assert!(!read(Source::Web).audit_detail().contains("connector"));
        assert!(
            Sources::ALL
                .audit_detail()
                .contains("web pages and connector")
        );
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
