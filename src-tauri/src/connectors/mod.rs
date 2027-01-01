//! MCP connectors (issue #99): remote MCP servers that are part of a plugin.
//!
//! Definitions and preferences are in the folders of the plugins
//! (`connectors.json` only has those not migrated yet), secrets live in the credential vault under
//! realm-scoped accounts, and a background manager keeps one MCP session per
//! enabled connector. Credentials only travel to the connector's own server
//! (OAuth tokens also to its authorization server) and are never logged.

pub mod apps;
pub mod chat;
mod client;
pub mod commands;
mod confirm;
pub(crate) mod defer;
pub mod history;
mod language;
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
