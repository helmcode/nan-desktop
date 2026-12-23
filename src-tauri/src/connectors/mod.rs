//! MCP connectors (issue #99): remote MCP servers the user adds in Settings.
//!
//! Definitions and preferences are JSON in the active realm
//! (`connectors.json`), secrets live in the credential vault under
//! realm-scoped accounts, and a background manager keeps one MCP session per
//! enabled connector. Credentials only travel to the connector's own server
//! (OAuth tokens also to its authorization server) and are never logged.

pub mod apps;
pub mod chat;
mod client;
pub mod commands;
pub mod history;
mod legacy_sse;
pub(crate) mod manager;
pub(crate) mod model;
mod oauth;
mod permissions;
pub(crate) mod secrets;
pub(crate) mod store;
#[cfg(test)]
pub(crate) mod test_support;
mod tools;
pub(crate) mod validate;

pub use manager::{Manager, Scope, init, sync_in_background};
