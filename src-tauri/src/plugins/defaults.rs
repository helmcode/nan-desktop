//! The skills that come with the app, as plugins of each account.
//!
//! The rules are those of [`crate::skills::defaults`], whose receipt is where
//! the one in the plugins folder starts: a default that was deleted stays
//! deleted, and only a verified previous release is updated.

use std::path::Path;

use super::PluginError;
use super::folder::Edit;
use super::manifest::Manifest;
use super::store::{self, Plugin, SkillState, State};
use crate::skills::defaults::{self, DEFAULTS, DefaultSkill, UNVERIFIED};
use crate::skills::store::{Quarantine, skill_md_extras};
use crate::skills::{
    BundleFile, SKILL_MD, SkillError, edit, hash_parts, parse_skill_md_strict, skills_dir_in,
};

/// Give the account in `realm` the defaults that it never had. What fails is
/// tried again the next time.
pub fn seed(realm: &Path, now: i64) -> Result<(), PluginError> {
    seed_with(realm, DEFAULTS, now)
}

pub(super) fn seed_with(
    realm: &Path,
    defaults: &[DefaultSkill],
    now: i64,
) -> Result<(), PluginError> {
    let plugins = store::dir_in(realm);
    let (installed, unreadable) = store::list(&plugins, now)?;
    let from = match defaults::received_path(&plugins).exists() {
        true => plugins.clone(),
        false => skills_dir_in(realm),
    };
    let failed = |name: &str, error: SkillError| PluginError::Skill {
        name: name.to_owned(),
        error,
    };
    let mut received = defaults::read_received(&from).map_err(|_| PluginError::Io)?;
    let mut result = Ok(());
    for default in defaults {
        let version = received.versions.get(default.name).copied();
        if version.is_some_and(|version| version >= default.version) {
            continue;
        }
        let known = received.names.iter().any(|name| name == default.name);
        let has = |plugin: &&Plugin| plugin.sidecar.state.skills.contains_key(default.name);
        let found = installed
            .iter()
            .filter(has)
            .max_by_key(|plugin| plugin.sidecar.dir == default.name);
        let there = plugins.join(default.name).exists()
            || unreadable
                .iter()
                .any(|p| p.dir.as_deref() == Some(default.name));
        let done = match found {
            Some(plugin) => {
                let verified = known && version != Some(UNVERIFIED);
                upgrade(&plugins, plugin, default, verified, now)
            }
            None if known || there => Ok(true),
            None => install(&plugins, default, now).map(|()| true),
        };
        match done {
            Ok(current) => {
                if !known {
                    received.names.push(default.name.to_owned());
                }
                let version = if current { default.version } else { UNVERIFIED };
                received.versions.insert(default.name.to_owned(), version);
                defaults::write_received(&plugins, &received)
                    .map_err(|error| failed(default.name, error))?;
            }
            Err(err) => result = result.and(Err(err)),
        }
    }
    result
}

fn install(plugins: &Path, default: &DefaultSkill, now: i64) -> Result<(), PluginError> {
    let failed = |error| PluginError::Skill {
        name: default.name.to_owned(),
        error,
    };
    let made = edit::from_import(defaults::bundle(default), &[]).map_err(failed)?;
    let text = made.files.iter().find(|file| file.path == SKILL_MD);
    let text = text.and_then(|file| std::str::from_utf8(&file.bytes).ok());
    let text = text.ok_or_else(|| failed(SkillError::NotFound))?;
    let (_, description, _) = parse_skill_md_strict(text).map_err(failed)?;
    let title = skill_md_extras(text).title;
    let title = title.as_deref().unwrap_or(&made.name);
    let mut edit = Edit::new(Manifest::for_piece(title, Some(&description)));
    let mut state = State::new(now);
    state.skills.insert(made.name.clone(), SkillState::new(now));
    edit.set_skill(&made.name, made.files);
    let id = store::new_id();
    store::create(
        plugins,
        &id,
        default.name,
        &[],
        edit,
        state,
        Quarantine::All,
    )
    .map(|_| ())
}

/// Whether the skill of `plugin` is the one in this release now.
fn upgrade(
    plugins: &Path,
    plugin: &Plugin,
    default: &DefaultSkill,
    verified: bool,
    now: i64,
) -> Result<bool, PluginError> {
    let sorted = |mut files: Vec<BundleFile>| {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    };
    let files = sorted(plugin.contents.skill_files(default.name));
    let next = sorted(defaults::bundle(default));
    if files == next {
        return Ok(true);
    }
    let parts = files
        .iter()
        .flat_map(|file| [file.path.as_bytes(), &file.bytes]);
    let previous = hash_parts(parts);
    if !verified || !default.previous.contains(&previous.as_str()) {
        return Ok(false);
    }
    let change = |edit: &mut Edit, state: &mut State| {
        edit.set_skill(default.name, next);
        if let Some(skill) = state.skills.get_mut(default.name) {
            skill.updated_at = now;
        }
        Ok(())
    };
    let (id, base) = (&plugin.sidecar.id, &plugin.contents.hash);
    store::update(plugins, id, base, now, change, |_, _| Ok(())).map(|_| true)
}
