//! The connectors of the app's plugins as the manager runs them.

use std::path::Path;

use super::runtime::Installed;
use super::store::{self, Prefs};
use super::{PluginError, drafts, project};
use crate::connectors::model::ConnectorsFile;

/// The connectors of the plugins of the app in the folder `realm`.
pub fn load(realm: &Path) -> ConnectorsFile {
    // Reading the plugins creates their folder.
    match store::dir_in(realm).is_dir() {
        true => Installed::app(realm).connectors(),
        false => ConnectorsFile::default(),
    }
}

/// Store what the user chose for the connector `id`, as it is in `file`, in
/// the plugin, of the app or of a project, or the draft that has it. Fails
/// when none does: it was removed meanwhile.
pub fn save(realm: &Path, id: &str, file: &ConnectorsFile) -> Result<(), String> {
    let find = || {
        let prefs = file.prefs.get(id).ok_or(PluginError::NotFound)?;
        let change = |stored: &mut Prefs| {
            stored.auth_blocked = prefs.auth_blocked;
            stored.always_load = prefs.always_load;
            stored.disabled_tools = prefs.disabled_tools.clone();
        };
        let plugins = store::dir_in(realm);
        if !plugins.is_dir() {
            return Err(PluginError::NotFound);
        }
        if store::update_prefs(&plugins, id, change)?
            || project::update_prefs(&plugins, id, change)?
        {
            return Ok(());
        }
        for draft in drafts::ids(&plugins) {
            if store::update_prefs(&drafts::dir_of(&plugins, &draft)?, id, change)? {
                return Ok(());
            }
        }
        Err(PluginError::NotFound)
    };
    find().map_err(|err| err.to_string())
}
