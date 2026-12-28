//! Plugins: a connector, a skill, or several of both, kept in one folder
//! with a `plugin.json`. The same folder format is used in the app, in a
//! project and in an exported zip (`docs/PLUGINS.md`).
//!
//! The folder carries no ids, switches or credentials: those are personal and
//! live in the realm's sidecars ([`store`]) and in the credential vault.

pub mod commands;
mod defaults;
pub mod diff;
mod disk;
pub mod drafts;
pub mod editor;
pub mod export;
pub mod folder;
pub mod import;
mod import_claude;
pub mod live;
pub mod manifest;
pub mod migrate;
mod open_projects;
pub mod project;
pub mod reply;
pub mod runtime;
pub mod share;
mod start;
pub mod store;
#[cfg(test)]
pub(crate) mod tests;

use serde::Serialize;

use crate::skills::SkillError;

/// The most connectors one plugin holds.
pub const MAX_CONNECTORS: usize = 10;
/// The most skills one plugin holds.
pub const MAX_SKILLS: usize = 20;
/// Every file of a plugin together, in bytes.
pub const MAX_PLUGIN_BYTES: usize = 16 * 1024 * 1024;

/// Why a plugin was refused or could not be read. Serialized as
/// `{ "code": "...", ... }` so the renderer localizes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum PluginError {
    /// A field of `plugin.json`: `connectors.<slug>.url`, `name`...
    Invalid {
        field: String,
        reason: &'static str,
    },
    /// `plugin.json` was written by a newer version of the app.
    NewerFormat,
    /// The app knows the plugin, but its folder is not there.
    MissingFolder,
    /// A symlink, a special file, a name that is not UTF-8 or not a plain
    /// file name, or two paths that a file system could take for the same.
    PathInvalid {
        path: String,
    },
    TooLarge {
        path: String,
    },
    SecretDetected {
        path: String,
    },
    /// One of its skills is not valid.
    Skill {
        name: String,
        error: SkillError,
    },
    /// The plugin on disk cannot be read, so it cannot be changed.
    Unreadable {
        reason: Box<PluginError>,
    },
    /// The files changed since the caller read them.
    Stale,
    NotFound,
    /// The project has no folder.
    NoFolder,
    /// The folder cannot be written.
    ReadOnly,
    Vault,
    Io,
}

impl std::fmt::Display for PluginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl From<std::io::Error> for PluginError {
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
                Self::ReadOnly
            }
            _ => Self::Io,
        }
    }
}

fn invalid(field: impl Into<String>, reason: &'static str) -> PluginError {
    PluginError::Invalid {
        field: field.into(),
        reason,
    }
}
