//! An installed plugin, as the team library carries it.

use std::path::Path;

use super::folder::Contents;
use super::{PluginError, store};
use crate::skills::{
    REFERENCES_DIR, ReferenceFile, SKILL_MD, Skill, SkillError, WireBundle,
    validate_reference_name, wire_bundle_as,
};

/// What sharing the plugin `id` sends, as long as its files are those of the
/// version `base`. The skill is published as `name`, or with its own.
/// The library carries one skill with its references: a plugin with anything
/// else is [`SkillError::NotShareable`].
pub fn bundle(
    plugins: &Path,
    id: &str,
    base: &str,
    name: Option<&str>,
    now: i64,
) -> Result<WireBundle, PluginError> {
    let plugin = store::get(plugins, id, now)?;
    let contents = &plugin.contents;
    if contents.hash != base {
        return Err(PluginError::Stale);
    }
    let shared = |name: &str, error| PluginError::Skill {
        name: name.to_owned(),
        error,
    };
    let piece = match contents.skills.as_slice() {
        [only] if contents.manifest.connectors.is_empty() => only,
        _ => return Err(shared("", SkillError::NotShareable)),
    };
    let own = plugin.sidecar.state.skills.get(&piece.name);
    let own = own.ok_or(PluginError::NotFound)?;
    references(contents, &piece.name)
        .and_then(|references| {
            let skill = Skill {
                id: own.id.clone(),
                name: piece.name.clone(),
                title: piece.title.clone(),
                description: piece.description.clone(),
                instructions: piece.instructions.clone(),
                references,
                created_at: own.created_at,
                updated_at: own.updated_at,
            };
            wire_bundle_as(&skill, name)
        })
        .map_err(|error| shared(&piece.name, error))
}

fn references(contents: &Contents, name: &str) -> Result<Vec<ReferenceFile>, SkillError> {
    let files = contents.skill_files(name).into_iter();
    files
        .filter(|file| file.path != SKILL_MD)
        .map(|file| {
            let name = file
                .path
                .strip_prefix(REFERENCES_DIR)
                .and_then(|rest| rest.strip_prefix('/'))
                .filter(|name| !unsupported(name))
                .ok_or(SkillError::NotShareable)?;
            Ok(ReferenceFile {
                name: name.to_owned(),
                content: String::from_utf8(file.bytes).map_err(|_| SkillError::NotShareable)?,
            })
        })
        .collect()
}

/// Whether the library has no place for a reference with this name: it takes
/// fewer kinds of files than a skill of the app can have, and no folders.
fn unsupported(name: &str) -> bool {
    name.contains('/')
        || matches!(
            validate_reference_name(name),
            Err(SkillError::ExtensionNotAllowed { .. })
        )
}
