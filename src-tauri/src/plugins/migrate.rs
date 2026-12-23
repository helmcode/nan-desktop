//! Turns the connectors and skills of an account into plugins, one to one.
//!
//! A piece keeps its id, and its plugin takes that same id. A run that stops
//! half way is therefore finished by the next one: [`store::create`] is all
//! or nothing, and a piece whose plugin exists is done.
//!
//! The originals are not changed. `.nan/migration.json` lists the pieces
//! already migrated, so that a plugin deleted later does not come back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::folder::{self, Edit};
use super::manifest::{ConnectorSpec, MAX_PLUGIN_NAME_CHARS, Manifest};
use super::store::{self, ConnectorState, Prefs, SkillState, State};
use super::{PluginError, disk};
use crate::connectors;
use crate::connectors::model::{AuthKind, ConnectorDef, ConnectorPrefs, ConnectorsFile};
use crate::skills::store::{self as skill_store, LocalSkill, Quarantine, is_quarantined};
use crate::skills::{self, BundleFile, MAX_DESCRIPTION_CHARS, SkillError, one_line};

const LEDGER: &str = ".nan/migration.json";
const MAX_LEDGER_BYTES: usize = 1024 * 1024;

#[derive(Default, PartialEq, Serialize, Deserialize)]
struct Ledger {
    /// The ids of the pieces that have, or had, their plugin.
    done: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Piece {
    Connector,
    Skill,
}

/// A piece that stays where it is. The next run tries it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failed {
    pub piece: Piece,
    pub id: String,
    /// `None` when not even that can be read.
    pub name: Option<String>,
    pub reason: PluginError,
}

/// Give every piece of the account in `realm` its plugin, and return the ones
/// that could not have it. `connectors` is what `connectors.json` holds, and
/// `descriptions` says what the servers of the catalog are for, by address.
pub fn run(
    realm: &Path,
    connectors: &ConnectorsFile,
    descriptions: &BTreeMap<String, String>,
    now: i64,
) -> Result<Vec<Failed>, PluginError> {
    let plugins = store::dir_in(realm);
    let ledger = read_ledger(&plugins)?;
    let (readable, unreadable) = store::list(&plugins, now)?;
    let mut done = ledger.done.clone();
    done.extend(readable.into_iter().map(|plugin| plugin.sidecar.id));
    done.extend(unreadable.into_iter().map(|plugin| plugin.id));

    let mut failed = Vec::new();
    // Skills go first: a skill keeps its folder name, and a connector takes
    // one that is left.
    let reserved = migrate_skills(realm, &plugins, &mut done, &mut failed);
    let descriptions: BTreeMap<String, &str> = descriptions
        .iter()
        .map(|(url, text)| (address(url), text.as_str()))
        .collect();
    for def in &connectors.connectors {
        let prefs = connectors.prefs.get(&def.id).cloned().unwrap_or_default();
        // An addition that was never finished: it is settled with the vault
        // when the connectors are loaded, and there is nothing to keep yet.
        let unfinished = prefs.pending_setup && def.auth == AuthKind::Automatic;
        if done.contains(&def.id) || unfinished {
            continue;
        }
        let description = descriptions.get(&address(&def.url)).copied();
        match migrate_connector(&plugins, &reserved, def, prefs, description, now) {
            Ok(()) => {
                done.insert(def.id.clone());
            }
            Err(reason) => failed.push(Failed {
                piece: Piece::Connector,
                id: def.id.clone(),
                name: Some(def.name.clone()),
                reason,
            }),
        }
    }
    let next = Ledger { done };
    if next != ledger {
        let raw = serde_json::to_vec_pretty(&next).map_err(|_| PluginError::Io)?;
        disk::write(&plugins.join(LEDGER), &raw)?;
    }
    Ok(failed)
}

/// Delete what the plugin `id` was migrated from, if it was. For a plugin the
/// user deletes, before the plugin itself.
pub fn delete_original(realm: &Path, id: &str) -> Result<(), PluginError> {
    let mut file = connectors::store::read(realm).map_err(|_| PluginError::Io)?;
    let before = file.connectors.len();
    file.connectors.retain(|def| def.id != id);
    if file.connectors.len() != before {
        file.prefs.remove(id);
        connectors::store::save(realm, &file).map_err(|_| PluginError::Io)?;
    }
    match skill_store::delete(&skills::skills_dir_in(realm), id) {
        Ok(()) | Err(SkillError::NotFound) => Ok(()),
        Err(_) => Err(PluginError::Io),
    }
}

/// The ledger. One that is missing or damaged is empty: the plugins that
/// exist say the same, and a deleted plugin has no original left.
fn read_ledger(plugins: &Path) -> Result<Ledger, PluginError> {
    match disk::read(&plugins.join(LEDGER), MAX_LEDGER_BYTES, LEDGER) {
        Ok(raw) => Ok(serde_json::from_slice(&raw).unwrap_or_default()),
        Err(PluginError::NotFound) => Ok(Ledger::default()),
        Err(err) => Err(err),
    }
}

/// How two spellings of one server address compare.
fn address(url: &str) -> String {
    url.trim().trim_end_matches('/').to_lowercase()
}

/// Returns the folder names that belong to skills without a plugin.
fn migrate_skills(
    realm: &Path,
    plugins: &Path,
    done: &mut BTreeSet<String>,
    failed: &mut Vec<Failed>,
) -> Vec<String> {
    let dir = skills::skills_dir_in(realm);
    let refused = |id: String, name: Option<String>, error: SkillError| Failed {
        piece: Piece::Skill,
        id,
        reason: PluginError::Skill {
            name: name.clone().unwrap_or_default(),
            error,
        },
        name,
    };
    let mut reserved = Vec::new();
    for skill in skill_store::unreadable(&dir) {
        // A folder without an id may be the one of a damaged sidecar.
        reserved.extend(skill.name.clone());
        if let Some(id) = skill.id.filter(|id| !done.contains(id)) {
            failed.push(refused(id, skill.name, skill.reason));
        }
    }
    for local in skill_store::list_local(&dir).unwrap_or_default() {
        let LocalSkill { skill, .. } = &local;
        let (id, name) = (skill.id.clone(), skill.name.clone());
        if done.contains(&id) {
            continue;
        }
        if let Some(error) = local.migration_failed {
            reserved.push(name.clone());
            failed.push(refused(id, Some(name), error));
            continue;
        }
        match migrate_skill(&dir, plugins, &local) {
            Ok(()) => {
                done.insert(id);
            }
            Err(reason) => {
                reserved.push(name.clone());
                failed.push(Failed {
                    piece: Piece::Skill,
                    id,
                    name: Some(name),
                    reason,
                });
            }
        }
    }
    reserved
}

fn migrate_skill(dir: &Path, plugins: &Path, local: &LocalSkill) -> Result<(), PluginError> {
    let skill = &local.skill;
    let create = |files: Vec<BundleFile>| {
        let root = dir.join(&skill.name);
        let marked: Vec<String> = files
            .iter()
            .filter(|file| is_quarantined(&root.join(&file.path)))
            .map(|file| format!("{}/{}/{}", folder::SKILLS_DIR, skill.name, file.path))
            .collect();
        let mut edit = Edit::new(manifest(
            &skill.title,
            &skill.name,
            Some(&skill.description),
        ));
        edit.set_skill(&skill.name, files);
        let mut state = State::new(skill.created_at);
        state.enabled = local.connected;
        state.updated_at = skill.updated_at;
        state.skills.insert(
            skill.name.clone(),
            SkillState {
                id: skill.id.clone(),
                created_at: skill.created_at,
                updated_at: skill.updated_at,
            },
        );
        store::create(
            plugins,
            &skill.id,
            &skill.name,
            &[],
            edit,
            state,
            Quarantine::Paths(&marked),
        )
        .map(drop)
    };
    // The whole folder, with the files the app does not load, unless a plugin
    // cannot hold one of those.
    match folder::read_files(&dir.join(&skill.name)).and_then(create) {
        Err(PluginError::PathInvalid { .. } | PluginError::TooLarge { .. }) => create(
            loaded_files(dir, &skill.id).map_err(|error| PluginError::Skill {
                name: skill.name.clone(),
                error,
            })?,
        ),
        result => result,
    }
}

/// The files of the skill `id` that the app loads.
fn loaded_files(dir: &Path, id: &str) -> Result<Vec<BundleFile>, SkillError> {
    skill_store::files(dir, id)?
        .into_iter()
        .map(|entry| {
            Ok(BundleFile {
                bytes: skill_store::read_file(dir, id, &entry.path)?,
                path: entry.path,
            })
        })
        .collect()
}

fn migrate_connector(
    plugins: &Path,
    reserved: &[String],
    def: &ConnectorDef,
    prefs: ConnectorPrefs,
    description: Option<&str>,
    now: i64,
) -> Result<(), PluginError> {
    let spec = ConnectorSpec::from_def(def);
    let mut manifest = manifest(&def.name, "plugin", description);
    let slug = manifest.add_connector(spec.clone());
    let mut state = State::new(now);
    state.enabled = prefs.enabled;
    state.connectors.insert(
        slug,
        ConnectorState {
            id: def.id.clone(),
            spec,
            prefs: Prefs {
                auth_blocked: prefs.auth_blocked,
                pending_setup: false,
                has_secret: def.oauth.has_secret,
                disabled_tools: prefs.disabled_tools,
            },
        },
    );
    let edit = Edit::new(manifest);
    let none = Quarantine::Paths(&[]);
    store::create(plugins, &def.id, &def.name, reserved, edit, state, none).map(drop)
}

/// A manifest for a piece called `name`, or `fallback` if that says nothing,
/// with both texts cut to what a manifest takes.
fn manifest(name: &str, fallback: &str, description: Option<&str>) -> Manifest {
    let cut = |text: &str, max: usize| -> String {
        let text: String = one_line(text).chars().filter(|c| !c.is_control()).collect();
        text.chars().take(max).collect()
    };
    let mut name = cut(name, MAX_PLUGIN_NAME_CHARS);
    if name.trim().is_empty() {
        name = fallback.to_owned();
    }
    let description = description.map(|text| cut(text, MAX_DESCRIPTION_CHARS));
    Manifest::new(&name, description.as_deref())
}
