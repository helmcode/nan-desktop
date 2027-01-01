//! The global permission level: ONE setting decides when the assistant
//! asks before acting, for files, commands, the browser, sharing and
//! connector tools, based on how risky each action is.
//!
//! - [`PermissionLevel`]: `ask`, `automatic` (the default) or `full`,
//!   stored per account in `tools.json` (`GrantsStore::permission_level`;
//!   read and written through [`store`]).
//! - [`Risk`]: the risk class of an action.
//! - [`decide`]: the pure decision table every caller goes through.
//! - [`ChatAllows`]: "Allow in this chat", in memory only.
//! - [`BrowsingGuard`]: the outside-content guard, in memory only.
//! - [`PermissionsState`]: both in-memory parts, held by `ToolsState`.
//! - [`commands`]: the IPC commands.
//!
//! What no level changes is enforced elsewhere: the sensitive deny-lists
//! and the app data folder (`tools::grants`), typing passwords, codes or
//! card numbers (`browser::policy`), and the folders and switches the user
//! turned on.

mod audit;
mod chat_allow;
pub(crate) mod commands;
mod decide;
mod guard;
mod level;
mod risk;
mod state;
mod store;

pub use chat_allow::{ChatAllowKey, ChatAllows, ChatOffer, CommitError};
pub use decide::{AskReason, Context, Decision, answers_server, decide, decide_keyed};
pub use guard::BrowsingGuard;
pub use level::PermissionLevel;
pub use risk::{BrowserStep, Risk};
pub use state::{FullDialogGate, PermissionsState};
pub use store::{current_level, migrate_level, save_level};
