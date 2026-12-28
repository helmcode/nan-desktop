//! `SubagentState`: the runs in flight, keyed by run id, and the inbox of
//! settled results per conversation. Independent of `ChatState`: a child
//! never occupies the conversation's stream slot.
//!
//! Whoever takes a run out of the registry first owns its end: the run's
//! own task when it finishes, or a Stop, a delete or a realm switch that
//! aborts it. The other side then finds nothing and does nothing, so a run
//! is settled exactly once. A taken run stays `ending` (live for the
//! recovery sweep) until its owner calls [`SubagentState::finish`], after
//! its final row is written.
//!
//! The registry also holds what decides whether a wake-up may start: the
//! realm epoch (bumped by every realm switch), a per-conversation stop
//! epoch (bumped by Stop and delete), the conversations whose last
//! delivery could not be recorded and the conversations a wake-up turn ran
//! for with no new result carried since. A wake-up carries a [`Ticket`]
//! taken where it began and starts only while that ticket still holds.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use tauri::async_runtime::JoinHandle;

use super::agents::{Agent, MAX_RUNNING};

/// The most wake-up turns a conversation runs in a row with no user send
/// in between. Past it, results wait undelivered and ride with the user's
/// next message, so a wake-up that launches more children cannot keep the
/// conversation going by itself.
pub const MAX_WAKE_UPS: usize = 3;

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
    /// A realm switch closed the registry, or the run belongs to a realm
    /// that is no longer open.
    Closed,
}

/// Where a wake-up began: the realm folder, the realm epoch and the
/// conversation's stop epoch at that moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub dir: PathBuf,
    pub epoch: u64,
    pub stops: u64,
}

#[derive(Default)]
struct Registry {
    runs: HashMap<i64, Run>,
    inbox: HashMap<i64, Vec<InboxItem>>,
    scopes: HashMap<i64, (crate::skills::scope::Scope, Option<String>)>,
    /// Runs taken out whose final row is not written yet: their realm
    /// folder and the realm epoch they were taken in.
    ending: HashMap<i64, (PathBuf, u64)>,
    /// Set by a realm switch until the next realm opens: no child is
    /// admitted and no wake-up starts meanwhile.
    closed: bool,
    /// The realm folder children run in once a realm opened.
    realm: Option<PathBuf>,
    /// Bumped by every realm switch.
    epoch: u64,
    /// Bumped per conversation by Stop and delete.
    stops: HashMap<i64, u64>,
    /// Conversations whose last delivery could not be recorded.
    held: HashSet<i64>,
    /// Conversations a wake-up turn ran for since a request last carried
    /// a result not carried before, or since a new result was queued.
    spent: HashSet<i64>,
    /// Wake-up turns per conversation since the user's last send.
    wake_ups: HashMap<i64, usize>,
}

impl Registry {
    fn honors(&self, conversation_id: i64, ticket: &Ticket) -> bool {
        !self.closed
            && self.epoch == ticket.epoch
            && self.stops.get(&conversation_id).copied().unwrap_or(0) == ticket.stops
            && !self.held.contains(&conversation_id)
            && !self.spent.contains(&conversation_id)
            && self.wake_ups.get(&conversation_id).copied().unwrap_or(0) < MAX_WAKE_UPS
    }

    fn take_run(&mut self, run_id: i64) -> Option<Run> {
        let run = self.runs.remove(&run_id)?;
        self.ending.insert(run_id, (run.dir.clone(), self.epoch));
        Some(run)
    }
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

    /// Admit `run` when the registry is open for its realm and its
    /// conversation runs fewer than [`MAX_RUNNING`] children: `insert`
    /// stores its row (under the lock, so two calls of one round cannot
    /// both take the last slot) and returns the run id.
    pub fn admit(
        &self,
        run: Run,
        insert: impl FnOnce() -> Result<i64, String>,
    ) -> Result<i64, Refused> {
        self.with(
            Err(Refused::Store("registry unavailable".into())),
            |registry| {
                if registry.closed || registry.realm.as_ref().is_some_and(|dir| *dir != run.dir) {
                    return Err(Refused::Closed);
                }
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

    /// Run `emit` only while the run is in the registry for the realm folder
    /// `dir` and the registry is open; returns whether it ran. It runs under
    /// the lock, so a card update either comes before the run is taken out
    /// (and so before its `done` event) or not at all.
    pub fn while_live(&self, run_id: i64, dir: &Path, emit: impl FnOnce()) -> bool {
        self.with(false, |registry| {
            let live =
                !registry.closed && registry.runs.get(&run_id).is_some_and(|run| run.dir == dir);
            if live {
                emit();
            }
            live
        })
    }

    /// Take one run out (its end is now the caller's, until
    /// [`SubagentState::finish`]).
    pub fn take(&self, run_id: i64) -> Option<Run> {
        self.with(None, |registry| registry.take_run(run_id))
    }

    /// Take every run of a conversation out, and drop its inbox.
    pub fn take_conversation(&self, conversation_id: i64) -> Vec<(i64, Run)> {
        self.with(Vec::new(), |registry| {
            registry.inbox.remove(&conversation_id);
            registry.scopes.remove(&conversation_id);
            let ids: Vec<i64> = registry
                .runs
                .iter()
                .filter(|(_, run)| run.conversation_id == conversation_id)
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| registry.take_run(id).map(|run| (id, run)))
                .collect()
        })
    }

    /// Take every run out, drop every inbox, bump the realm epoch and
    /// close the registry until [`SubagentState::reopen`] (a realm switch).
    pub fn take_all(&self) -> Vec<(i64, Run)> {
        self.with(Vec::new(), |registry| {
            registry.closed = true;
            registry.realm = None;
            registry.epoch += 1;
            registry.inbox.clear();
            registry.scopes.clear();
            registry.held.clear();
            registry.spent.clear();
            let ids: Vec<i64> = registry.runs.keys().copied().collect();
            ids.into_iter()
                .filter_map(|id| registry.take_run(id).map(|run| (id, run)))
                .collect()
        })
    }

    /// The realm folder `dir` opened: children of that realm are admitted
    /// and wake-ups may start again.
    pub fn reopen(&self, dir: &Path) {
        self.with((), |registry| {
            registry.closed = false;
            registry.realm = Some(dir.to_path_buf());
        });
    }

    /// The end of a taken run is written: it leaves the registry. Its
    /// result joins the conversation's inbox when no realm switch happened
    /// since the run was taken, and a wake-up may then start for it.
    pub fn finish(&self, run_id: i64, result: Option<(i64, InboxItem)>) {
        self.with((), |registry| {
            let taken_in = registry.ending.remove(&run_id).map(|(_, epoch)| epoch);
            if let Some((conversation_id, item)) = result
                && !registry.closed
                && taken_in == Some(registry.epoch)
            {
                registry.spent.remove(&conversation_id);
                registry
                    .inbox
                    .entry(conversation_id)
                    .or_default()
                    .push(item);
            }
        });
    }

    /// A ticket for a wake-up of the conversation that begins now.
    pub fn ticket(&self, dir: &Path, conversation_id: i64) -> Ticket {
        self.with(
            Ticket {
                dir: dir.to_path_buf(),
                epoch: u64::MAX,
                stops: u64::MAX,
            },
            |registry| Ticket {
                dir: dir.to_path_buf(),
                epoch: registry.epoch,
                stops: registry.stops.get(&conversation_id).copied().unwrap_or(0),
            },
        )
    }

    /// Whether a wake-up with `ticket` may still start: no realm switch and
    /// no Stop or delete of the conversation since it was taken, the
    /// conversation's last delivery was recorded, and no wake-up turn ran
    /// for it with nothing new carried since.
    pub fn honors(&self, conversation_id: i64, ticket: &Ticket) -> bool {
        self.with(false, |registry| registry.honors(conversation_id, ticket))
    }

    /// A wake-up turn with `ticket` is about to run: when the ticket still
    /// holds, record it, so no further wake-up starts until a request
    /// carries a new result ([`SubagentState::carried`]) or a new result is
    /// queued. Returns whether the turn may run.
    pub fn claim(&self, conversation_id: i64, ticket: &Ticket) -> bool {
        self.with(false, |registry| {
            let claimed =
                registry.honors(conversation_id, ticket) && registry.spent.insert(conversation_id);
            if claimed {
                *registry.wake_ups.entry(conversation_id).or_default() += 1;
            }
            claimed
        })
    }

    /// Wake-ups reuse the latest user-selected scope, never a child's skills.
    pub fn set_scope(
        &self,
        id: i64,
        scope: Option<crate::skills::scope::Scope>,
        instructions: Option<String>,
    ) {
        self.with((), |registry| {
            if let Some(scope) = scope {
                registry.scopes.insert(id, (scope, instructions));
            } else {
                registry.scopes.remove(&id);
            }
        });
    }

    pub fn scope(&self, id: i64) -> Option<crate::skills::scope::Scope> {
        self.with(None, |registry| {
            registry.scopes.get(&id).map(|pair| pair.0.clone())
        })
    }

    pub fn project_instructions(&self, id: i64) -> Option<String> {
        self.with(None, |registry| {
            registry.scopes.get(&id).and_then(|pair| pair.1.clone())
        })
    }

    /// The user sent a message in the conversation: the wake-ups count
    /// from zero again ([`MAX_WAKE_UPS`]).
    pub fn user_sent(&self, conversation_id: i64) {
        self.with((), |registry| {
            registry.wake_ups.remove(&conversation_id);
        });
    }

    /// A request of the conversation carried results not carried before.
    pub fn carried(&self, conversation_id: i64) {
        self.with((), |registry| {
            registry.spent.remove(&conversation_id);
        });
    }

    /// Stop or delete on a conversation: every wake-up taken before now is
    /// void.
    pub fn cancel(&self, conversation_id: i64) {
        self.with((), |registry| {
            *registry.stops.entry(conversation_id).or_default() += 1;
        });
    }

    /// Record whether the conversation's last delivery was written. While
    /// it was not, no wake-up starts for it.
    pub fn set_held(&self, conversation_id: i64, held: bool) {
        self.with((), |registry| {
            if held {
                registry.held.insert(conversation_id);
            } else {
                registry.held.remove(&conversation_id);
            }
        });
    }

    /// The ids of the runs in flight or ending in the realm folder `dir`.
    /// A run leaves this set only after its final row is written.
    pub fn live(&self, dir: &Path) -> Option<HashSet<i64>> {
        self.with(None, |registry| {
            Some(
                registry
                    .runs
                    .iter()
                    .filter(|(_, run)| run.dir == dir)
                    .map(|(id, _)| *id)
                    .chain(
                        registry
                            .ending
                            .iter()
                            .filter(|(_, (ending, _))| ending.as_path() == dir)
                            .map(|(id, _)| *id),
                    )
                    .collect(),
            )
        })
    }

    /// Whether a conversation runs a child now. A child never takes the
    /// conversation's stream slot, so this is how a deletion knows to wait.
    pub fn has_runs(&self, conversation_id: i64) -> bool {
        self.with(false, |registry| {
            registry
                .runs
                .values()
                .any(|run| run.conversation_id == conversation_id)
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
    #[cfg(test)]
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
