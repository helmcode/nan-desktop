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
mod manager;
mod model;
mod oauth;
mod permissions;
mod secrets;
mod store;
#[cfg(test)]
mod test_support;
mod tools;
mod validate;

pub use manager::{init, sync_in_background};
