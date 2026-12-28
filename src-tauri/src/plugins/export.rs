//! A plugin, or one of its skills, for other people: what an exported archive
//! and a copy in a project have.

use std::path::Path;

use super::folder::{Audience, Contents, SKILLS_DIR, split_skill_path};
use super::manifest::PLUGIN_JSON;
use super::{PluginError, invalid};
use crate::skills::export::{self, SaveError};
use crate::skills::{BundleFile, layout};

/// An archive to save: `<name>.<kind>`, with `files` in the folder `name`.
#[derive(Debug, PartialEq, Eq)]
pub struct Archive {
    pub name: String,
    pub kind: &'static str,
    files: Vec<BundleFile>,
}

impl Archive {
    /// The plugin with `contents`, whose folder is `dir`.
    pub fn of_plugin(dir: &str, contents: &Contents) -> Result<Self, PluginError> {
        // At the top of a zip, `skills` is the folder of the skills.
        let name = match dir {
            SKILLS_DIR => format!("plugin-{dir}"),
            _ => dir.to_owned(),
        };
        Ok(Self {
            name,
            kind: "zip",
            files: portable(contents)?.files().to_vec(),
        })
    }

    pub fn of_skill(contents: &Contents, name: &str) -> Result<Self, PluginError> {
        Ok(Self {
            name: name.to_owned(),
            kind: "skill",
            files: contents.shared_skill(name)?,
        })
    }

    /// Write it where the user `picked`. `app_data` is the app's own folder.
    pub fn save(&self, app_data: &Path, picked: &Path) -> Result<(), PluginError> {
        let bytes = export::compress(&self.name, &self.files).map_err(|_| PluginError::Io)?;
        export::save(self.kind, app_data, picked, &bytes).map_err(|err| match err {
            SaveError::Refused => invalid("destination", "refused"),
            SaveError::Failed => PluginError::Io,
        })
    }
}

/// `contents` with only what the app uses and checks: `plugin.json` and the
/// files of its skills that it can load.
pub fn portable(contents: &Contents) -> Result<Contents, PluginError> {
    let used = |file: &&BundleFile| match split_skill_path(&file.path) {
        Some((name, path)) => {
            contents.skills.iter().any(|skill| skill.name == name)
                && layout::check_path(path).is_ok()
        }
        None => file.path == PLUGIN_JSON,
    };
    let files = contents.files().iter().filter(used).cloned().collect();
    Contents::parse(files, Audience::Shared)
}
