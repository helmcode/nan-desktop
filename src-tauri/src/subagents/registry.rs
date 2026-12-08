//! `SubagentState`: the runs in flight, keyed by run id, and the inbox of
//! settled results per conversation. Independent of `ChatState`: a child
//! never occupies the conversation's stream slot.
//!
//! Whoever takes a run out of the registry first owns its end: the run's
//! own task when it finishes, or a Stop, a delete or a realm switch that
//! aborts it. The other side then finds nothing and does nothing, so a run
//! is settled exactly once.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use tauri::async_runtime::JoinHandle;

use super::agents::{Agent, MAX_RUNNING};

/// One run in flight.
pub struct Run {
    pub conversation_id: i64,
    pub agent: Agent,
    pub description: String,
    pub model: String,
    pub profile_id: String,
    /// The realm folder holding the run's `chat.db`.
    pub dir: PathBuf,
    pub started: Instant,
    pub rounds: usize,
    pub tool_calls: usize,
    pub handle: Option<JoinHandle<()>>,
}

/// A settled result waiting for the parent loop: the `subagent_result`
/// row it was stored as, and that row's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxItem {
    pub row_id: i64,
    pub content: String,
}

/// Why a run was not admitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The conversation already runs [`MAX_RUNNING`] children.
    Full,
    /// Its row could not be stored.
    Store(String),
}

#[derive(Default)]
struct Registry {
    runs: HashMap<i64, Run>,
    inbox: HashMap<i64, Vec<InboxItem>>,
}

#[derive(Default)]
pub struct SubagentState(Mutex<Registry>);

impl SubagentState {
    fn with<T>(&self, fallback: T, work: impl FnOnce(&mut Registry) -> T) -> T {
        match self.0.lock() {
            Ok(mut registry) => work(&mut registry),
            Err(_) => fallback,
        }
    }

    /// Admit `run` when its conversation runs fewer than [`MAX_RUNNING`]
    /// children: `insert` stores its row (under the lock, so two calls of
    /// one round cannot both take the last slot) and returns the run id.
    pub fn admit(
        &self,
        run: Run,
        insert: impl FnOnce() -> Result<i64, String>,
    ) -> Result<i64, Refused> {
        self.with(
            Err(Refused::Store("registry unavailable".into())),
            |registry| {
                let running = registry
                    .runs
                    .values()
                    .filter(|other| other.conversation_id == run.conversation_id)
                    .count();
                if running >= MAX_RUNNING {
                    return Err(Refused::Full);
                }
                let run_id = insert().map_err(Refused::Store)?;
                registry.runs.insert(run_id, run);
                Ok(run_id)
            },
        )
    }

    /// Hand the run its task. When the run is already gone (stopped before
    /// its task was attached, or already finished) the handle comes back,
    /// so the caller aborts it.
    pub fn attach(&self, run_id: i64, handle: JoinHandle<()>) -> Result<(), JoinHandle<()>> {
        match self.0.lock() {
            Ok(mut registry) => match registry.runs.get_mut(&run_id) {
                Some(run) => {
                    run.handle = Some(handle);
                    Ok(())
                }
                None => Err(handle),
            },
            Err(_) => Err(handle),
        }
    }

    /// Record a run's counters (read when it is stopped).
    pub fn progress(&self, run_id: i64, rounds: usize, tool_calls: usize) {
        self.with((), |registry| {
            if let Some(run) = registry.runs.get_mut(&run_id) {
                run.rounds = rounds;
                run.tool_calls = tool_calls;
            }
        });
    }

    /// Take one run out (its end is now the caller's).
    pub fn take(&self, run_id: i64) -> Option<Run> {
        self.with(None, |registry| registry.runs.remove(&run_id))
    }

    /// Take every run of a conversation out, and drop its inbox.
    pub fn take_conversation(&self, conversation_id: i64) -> Vec<(i64, Run)> {
        self.with(Vec::new(), |registry| {
            registry.inbox.remove(&conversation_id);
            let ids: Vec<i64> = registry
                .runs
                .iter()
                .filter(|(_, run)| run.conversation_id == conversation_id)
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| registry.runs.remove(&id).map(|run| (id, run)))
                .collect()
        })
    }

    /// Take every run out and drop every inbox (a realm switch).
    pub fn take_all(&self) -> Vec<(i64, Run)> {
        self.with(Vec::new(), |registry| {
            registry.inbox.clear();
            registry.runs.drain().collect()
        })
    }

    /// How many children a conversation runs now.
    #[cfg(test)]
    pub fn running(&self, conversation_id: i64) -> usize {
        self.with(0, |registry| {
            registry
                .runs
                .values()
                .filter(|run| run.conversation_id == conversation_id)
                .count()
        })
    }

    /// Queue a settled result for the conversation's running turn.
    pub fn push_inbox(&self, conversation_id: i64, item: InboxItem) {
        self.with((), |registry| {
            registry
                .inbox
                .entry(conversation_id)
                .or_default()
                .push(item);
        });
    }

    /// Empty the conversation's inbox, oldest first. Results whose row is
    /// in `known` (the history the turn already sends) are dropped, so a
    /// result never reaches the model twice.
    pub fn drain_inbox(&self, conversation_id: i64, known: &HashSet<i64>) -> Vec<InboxItem> {
        self.with(Vec::new(), |registry| {
            registry
                .inbox
                .remove(&conversation_id)
                .unwrap_or_default()
                .into_iter()
                .filter(|item| !known.contains(&item.row_id))
                .collect()
        })
    }
}
