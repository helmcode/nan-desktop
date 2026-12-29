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
use super::manifest::{ConnectorSpec, Manifest};
use super::store::{self, ConnectorState, Prefs, SkillState, State};
use super::{PluginError, disk};
use crate::connectors;
use crate::connectors::model::{AuthKind, ConnectorDef, ConnectorPrefs, ConnectorsFile};
use crate::skills::store::{
    self as skill_store, LocalSkill, Quarantine, UnreadableSkill, quarantined_paths,
};
use crate::skills::{self, BundleFile, SKILL_MD, SkillError};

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
    /// Empty when it is not known. It goes to the log, so never a name.
    pub id: String,
    /// `None` when not even that can be read.
    pub name: Option<String>,
    pub reason: PluginError,
}

/// Give every piece of the account in `realm` its plugin, and say which
/// ones could not have it. `connectors` is what `connectors.json` holds, and
/// `descriptions` says what the servers of the catalog are for, by address.
pub fn run(
    realm: &Path,
    connectors: &ConnectorsFile,
    descriptions: &BTreeMap<String, String>,
    now: i64,
) -> Outcome {
    let plugins = store::dir_in(realm);
    let ledger = read_ledger(&plugins);
    let mut done = ledger.done.clone();
    let (readable, unreadable) = match store::list(&plugins, now) {
        Ok(found) => found,
        Err(reason) => return none(realm, connectors, &done, &reason),
    };
    done.extend(readable.into_iter().map(|plugin| plugin.sidecar.id));
    done.extend(unreadable.into_iter().map(|plugin| plugin.id));

    let mut failed = unreachable(realm);
    // Skills go first: a skill keeps its folder name, and a connector takes
    // one that is left.
    let reserved = migrate_skills(realm, &plugins, &mut done, &mut failed);
    let descriptions: BTreeMap<String, &str> = descriptions
        .iter()
        .map(|(url, text)| (address(url), text.as_str()))
        .collect();
    for def in &connectors.connectors {
        let prefs = connectors.prefs.get(&def.id).cloned().unwrap_or_default();
        if done.contains(&def.id) || unfinished(def, &prefs) {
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
    let saved = match next == ledger {
        true => Ok(()),
        false => write_ledger(&plugins, &next),
    };
    Outcome { failed, saved }
}

/// An addition that was never finished: it is settled with the vault when the
/// connectors are loaded, and there is nothing to keep yet.
fn unfinished(def: &ConnectorDef, prefs: &ConnectorPrefs) -> bool {
    prefs.pending_setup && def.auth == AuthKind::Automatic
}

/// What a run says when it cannot read the plugins, so it does nothing: every
/// piece that is not in the ledger stays where it is.
fn none(
    realm: &Path,
    connectors: &ConnectorsFile,
    done: &BTreeSet<String>,
    reason: &PluginError,
) -> Outcome {
    let piece = |piece: Piece, id: &str, name: &str| Failed {
        piece,
        id: id.to_owned(),
        name: Some(name.to_owned()),
        reason: reason.clone(),
    };
    let waiting = connectors.connectors.iter().filter(|def| {
        let prefs = connectors.prefs.get(&def.id);
        !prefs.is_some_and(|prefs| unfinished(def, prefs))
    });
    let mut failed: Vec<Failed> = waiting
        .map(|def| piece(Piece::Connector, &def.id, &def.name))
        .collect();
    let dir = skills::skills_dir_in(realm);
    let (unreadable, _) = unreadable_skills(&dir, &store::dir_in(realm), done);
    let skills = skill_store::list_local(&dir).unwrap_or_default();
    let skills = skills.iter().map(|local| &local.skill);
    failed.extend(skills.map(|skill| piece(Piece::Skill, &skill.id, &skill.name)));
    failed.retain(|piece| !done.contains(&piece.id));
    failed.extend(unreadable);
    failed.extend(unreachable(realm));
    Outcome {
        failed,
        saved: Ok(()),
    }
}

/// The connectors and the skills that cannot even be listed.
fn unreachable(realm: &Path) -> Vec<Failed> {
    let skills = match std::fs::read_dir(skills::skills_dir_in(realm)) {
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
        Ok(_) => false,
    };
    let connectors = connectors::store::read(realm).is_err();
    [(Piece::Connector, connectors), (Piece::Skill, skills)]
        .into_iter()
        .filter(|(_, fails)| *fails)
        .map(|(piece, _)| Failed {
            piece,
            id: String::new(),
            name: None,
            reason: PluginError::Io,
        })
        .collect()
}

/// What a run could not do.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub failed: Vec<Failed>,
    /// Whether the ledger is on disk. Without it the next run finds the same
    /// plugins by their id.
    pub saved: Result<(), PluginError>,
}

/// Make sure that the connector `id`, whose plugin the user deletes, does not
/// come back if its original stays.
pub fn keep_out(realm: &Path, id: &str) -> Result<(), PluginError> {
    let original = connectors::store::read(realm);
    if original.is_ok_and(|file| file.connectors.iter().all(|def| def.id != id)) {
        return Ok(());
    }
    let plugins = store::dir_in(realm);
    let mut ledger = read_ledger(&plugins);
    match ledger.done.insert(id.to_owned()) {
        false => Ok(()),
        true => write_ledger(&plugins, &ledger).or_else(|_| delete_original(realm, id)),
    }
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

/// Whether any piece of the account already became a plugin.
pub fn any_done(realm: &Path) -> bool {
    !read_ledger(&store::dir_in(realm)).done.is_empty()
}

/// The ledger. One that cannot be read is empty: the plugins that exist say
/// the same. Only the ledger remembers a deleted plugin whose original
/// stayed, so that one comes back.
fn read_ledger(plugins: &Path) -> Ledger {
    let raw = disk::read(&plugins.join(LEDGER), MAX_LEDGER_BYTES, LEDGER);
    raw.ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn write_ledger(plugins: &Path, ledger: &Ledger) -> Result<(), PluginError> {
    let raw = serde_json::to_vec_pretty(ledger).map_err(|_| PluginError::Io)?;
    Ok(disk::write(&plugins.join(LEDGER), &raw)?)
}

/// How two spellings of one server address compare.
fn address(url: &str) -> String {
    url.trim().trim_end_matches('/').to_lowercase()
}

/// Whether `reason` is about the record of a skill and not about its files.
fn is_record(reason: &SkillError) -> bool {
    matches!(reason, SkillError::PathInvalid { path } if path.starts_with(skill_store::SIDECAR_DIR))
}

/// The skills in `dir` that cannot be read and are not in `done`, and the
/// names of all the folders that cannot be read as a skill.
fn unreadable_skills(
    dir: &Path,
    plugins: &Path,
    done: &BTreeSet<String>,
) -> (Vec<Failed>, Vec<String>) {
    let unreadable = skill_store::unreadable(dir);
    // A folder that no record points at: a skill if it looks like one, or
    // cannot be looked at, and no plugin has its name.
    let is_stray = |skill: &UnreadableSkill| {
        let name = skill.name.as_deref().unwrap_or_default();
        let text = std::fs::metadata(dir.join(name).join(SKILL_MD));
        let is_skill = match text {
            Ok(meta) => meta.is_file(),
            Err(err) => err.kind() != std::io::ErrorKind::NotFound,
        };
        skill.id.is_none() && is_skill && !plugins.join(name).exists()
    };
    let mut strays = unreadable.iter().filter(|skill| is_stray(skill)).count();
    let mut failed = Vec::new();
    let mut names = Vec::new();
    for skill in unreadable {
        names.extend(skill.name.clone());
        let tell = match (&skill.id, &skill.name) {
            (None, _) => is_stray(&skill),
            // A damaged record is the one of a stray folder, told by its name.
            (Some(_), None) if strays > 0 && is_record(&skill.reason) => {
                strays -= 1;
                false
            }
            (Some(id), _) => !done.contains(id),
        };
        if tell {
            failed.push(Failed {
                piece: Piece::Skill,
                id: skill.id.unwrap_or_default(),
                reason: PluginError::Skill {
                    name: skill.name.clone().unwrap_or_default(),
                    error: skill.reason,
                },
                name: skill.name,
            });
        }
    }
    (failed, names)
}

/// Returns the folder names that belong to skills without a plugin.
fn migrate_skills(
    realm: &Path,
    plugins: &Path,
    done: &mut BTreeSet<String>,
    failed: &mut Vec<Failed>,
) -> Vec<String> {
    let dir = skills::skills_dir_in(realm);
    let (unreadable, mut reserved) = unreadable_skills(&dir, plugins, done);
    failed.extend(unreadable);
    for local in skill_store::list_local(&dir).unwrap_or_default() {
        let (id, name) = (local.skill.id.clone(), local.skill.name.clone());
        if done.contains(&id) {
            continue;
        }
        let migrated = match local.migration_failed.clone() {
            Some(error) => Err(PluginError::Skill {
                name: name.clone(),
                error,
            }),
            None => migrate_skill(&dir, plugins, &local),
        };
        match migrated {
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
    let title = match skill.title.chars().all(char::is_control) {
        true => &skill.name,
        false => &skill.title,
    };
    let create = |files: Vec<BundleFile>| {
        let root = dir.join(&skill.name);
        let paths = files.iter().map(|file| file.path.as_str());
        let marked: Vec<String> = quarantined_paths(&root, paths)
            .into_iter()
            .map(|path| format!("{}/{}/{path}", folder::SKILLS_DIR, skill.name))
            .collect();
        let mut edit = Edit::new(Manifest::for_piece(title, Some(&skill.description)));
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
            skill_store::read_files(dir, &skill.id).map_err(|error| PluginError::Skill {
                name: skill.name.clone(),
                error,
            })?,
        ),
        result => result,
    }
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
    let mut manifest = Manifest::for_piece(&def.name, description);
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
                always_load: prefs.always_load,
                disabled_tools: prefs.disabled_tools,
            },
        },
    );
    let edit = Edit::new(manifest);
    let none = Quarantine::Paths(&[]);
    store::create(plugins, &def.id, &def.name, reserved, edit, state, none).map(drop)
}
