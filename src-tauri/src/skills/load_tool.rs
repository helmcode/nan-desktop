//! `load_skill` (SPEC section 8): the model loads a skill from the catalog,
//! or one text file of a skill in context.
//!
//! Every load reads the skill again from the store, so a skill deleted,
//! revoked or disconnected after the catalog was built is refused. A skill
//! is text: loading one never changes the tools, the permissions or the
//! model.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::Connection;
use serde::Deserialize;

use super::catalog;
use super::context::ActiveSkill;
use super::session::{self, LoadRecord, ReplySkills};
use super::store;
use super::team as skills_team;
use super::{layout, skills_dir_in};
use crate::plugins::{PluginError, runtime};

pub const TOOL_NAME: &str = "load_skill";

pub const UNKNOWN_KEY: &str = "load_skill: unknown key. Use a key from the available skills list.";
pub const NOT_PERMITTED: &str =
    "load_skill: this skill cannot be loaded (the user disconnected it).";
pub const GONE: &str = "load_skill: this skill is no longer available.";
pub const UNREADABLE: &str = "load_skill: this skill cannot be read right now.";
pub const NOT_IN_INDEX: &str = "load_skill: that file is not in the skill's resource list.";
pub const BINARY: &str = "load_skill: that file is binary; only text files can be read.";
/// The longest file text a result carries, in characters.
pub const MAX_FILE_CHARS: usize = 60_000;
pub const TRUNCATED: &str =
    "load_skill: the file is longer than the result limit; only its start is shown above.";
pub const ALREADY_LOADED: &str = "load_skill: this skill is already loaded in this conversation. \
Its instructions are in your context; its resources:";

/// The tool offered to the model; `keys` are the keys it accepts.
pub fn tool_definition(keys: &[String]) -> serde_json::Value {
    serde_json::json!({ "type": "function", "function": {
        "name": TOOL_NAME,
        "description": "Load one of the user's skills by its key from the available skills list, before you start a task that matches its description. With `file`, read one text file of a skill instead.",
        "parameters": { "type": "object", "properties": {
            "key": { "type": "string", "enum": keys, "description": "The skill's key." },
            "file": { "type": "string", "description": "Optional. A text file from the skill's resource list, e.g. references/template.md" }
        }, "required": ["key"] }
    }})
}

#[derive(Debug, Deserialize)]
struct Arguments {
    key: String,
    #[serde(default)]
    file: Option<String>,
}

/// Where the reply's skills live: the local skills folder and the active
/// profile's team cache.
pub struct Stores<'a> {
    pub realm_dir: &'a Path,
    pub profile_id: &'a str,
    pub skills_dir: &'a Path,
    pub team_dir: Option<&'a Path>,
}

fn plugin_refusal(err: PluginError) -> &'static str {
    match err {
        PluginError::NotFound => GONE,
        _ => UNREADABLE,
    }
}

/// Where the skills of `reply` that come from plugins are read again.
fn plugins<'a>(stores: &Stores<'a>, reply: &'a ReplySkills) -> runtime::Source<'a> {
    runtime::Source {
        realm: stores.realm_dir,
        profile_id: stores.profile_id,
        scope: reply.scope.as_ref(),
    }
}

/// `target` read again from its store. A skill of the user's own that they
/// `picked` loads whether it is connected or not; any other must still be
/// connected.
fn fresh(
    stores: &Stores,
    reply: &ReplySkills,
    target: &ActiveSkill,
    picked: bool,
) -> Result<ActiveSkill, &'static str> {
    let id = target.skill.id.as_str();
    let skill = if target.is_team() {
        let dir = stores.team_dir.ok_or(GONE)?;
        let skill = skills_team::active(dir, id).map_err(|_| GONE)?;
        let project = reply.scope.as_ref().map(|s| s.project_id.as_str());
        if !skills_team::allowed_in(dir, id, project) {
            return Err(NOT_PERMITTED);
        }
        if !catalog::connected(skills_team::is_connected(dir, id), true) {
            return Err(NOT_PERMITTED);
        }
        skill
    } else {
        let candidate = if target.plugin.is_some() {
            plugins(stores, reply)
                .skill(target)
                .map_err(plugin_refusal)?
                .ok_or(NOT_PERMITTED)?
        } else if target.is_project() {
            reply
                .scope
                .as_ref()
                .ok_or(GONE)?
                .approved(stores.realm_dir, stores.profile_id)
                .into_iter()
                .find(|candidate| candidate.skill.skill.id == id)
                .ok_or(GONE)?
        } else {
            let local = store::get_local(stores.skills_dir, id).map_err(|_| GONE)?;
            catalog::local_candidate(stores.skills_dir, local)
        };
        if !picked && !candidate.connected {
            return Err(NOT_PERMITTED);
        }
        candidate.skill
    };
    Ok(skill.with_key(target.key.clone()))
}

/// The text of `path` in `skill`: it must be in the index, pass the layout
/// rules and be UTF-8 text.
fn read_text(
    stores: &Stores,
    reply: &ReplySkills,
    skill: &ActiveSkill,
    path: &str,
) -> Result<String, &'static str> {
    let entry = skill
        .files
        .iter()
        .find(|entry| entry.path == path)
        .ok_or(NOT_IN_INDEX)?;
    if entry.binary {
        return Err(BINARY);
    }
    layout::check_path(path).map_err(|_| NOT_IN_INDEX)?;
    if skill.dir.is_none() {
        return skill
            .reference_text(path)
            .map(str::to_string)
            .ok_or(NOT_IN_INDEX);
    }
    let bytes = if skill.plugin.is_some() {
        plugins(stores, reply)
            .file(skill, path)
            .map_err(plugin_refusal)?
    } else if skill.is_project() {
        reply
            .scope
            .as_ref()
            .ok_or(GONE)?
            .read_file(stores.realm_dir, stores.profile_id, &skill.skill.id, path)
            .map_err(|_| GONE)?
    } else {
        store::read_file(stores.skills_dir, &skill.skill.id, path).map_err(|_| GONE)?
    };
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(text),
        _ => Err(BINARY),
    }
}

/// The result for the file `path` of `skill`: its block, cut to
/// [`MAX_FILE_CHARS`] characters with [`TRUNCATED`] after it when longer.
fn file_result(skill: &ActiveSkill, path: &str, text: &str) -> String {
    if let Some((end, _)) = text.char_indices().nth(MAX_FILE_CHARS) {
        format!("{}\n{TRUNCATED}", skill.file_block(path, &text[..end]))
    } else {
        skill.file_block(path, text)
    }
}

/// One call of the running app, run off the async runtime.
pub struct Call {
    pub realm_dir: PathBuf,
    pub profile_id: String,
    /// Absent for children, whose loads never read or write conversation history.
    pub conversation_id: Option<i64>,
    pub reply: Arc<ReplySkills>,
    pub arguments: String,
}

/// [`run`] for a reply of the running app, on a blocking thread, with the
/// stores of the realm.
pub async fn run_in(call: Call) -> String {
    store::blocking(move || {
        Ok(run_at(
            &call.realm_dir,
            &call.profile_id,
            call.conversation_id,
            &call.reply,
            &call.arguments,
        ))
    })
    .await
    .unwrap_or_else(|_| GONE.to_string())
}

/// [`run`] with the stores of `realm_dir` for `profile_id` and its
/// database.
pub fn run_at(
    realm_dir: &Path,
    profile_id: &str,
    conversation_id: Option<i64>,
    reply: &ReplySkills,
    arguments: &str,
) -> String {
    let skills_dir = skills_dir_in(realm_dir);
    let team_dir = catalog::team_dir(realm_dir, profile_id);
    let stores = Stores {
        realm_dir,
        profile_id,
        skills_dir: &skills_dir,
        team_dir: team_dir.as_deref(),
    };
    let Some(id) = conversation_id else {
        return run(&stores, None, reply, arguments);
    };
    let Ok(conn) = crate::chat_store::open_db(realm_dir) else {
        return GONE.to_string();
    };
    run(&stores, Some((&conn, id)), reply, arguments)
}

/// Run one `load_skill` call and return the tool result.
pub fn run(
    stores: &Stores,
    history: Option<(&Connection, i64)>,
    reply: &ReplySkills,
    arguments: &str,
) -> String {
    let Ok(args) = serde_json::from_str::<Arguments>(arguments) else {
        return "load_skill needs a key".to_string();
    };
    let picked = reply.forced.as_ref().filter(|skill| skill.key == args.key);
    let Some(target) = picked.or_else(|| reply.catalog.find(&args.key)) else {
        return UNKNOWN_KEY.to_string();
    };
    let skill = match fresh(stores, reply, target, picked.is_some()) {
        Ok(skill) => skill,
        Err(refusal) => {
            if refusal != UNREADABLE
                && let Some((conn, conversation_id)) = history
            {
                let _ = session::forget(conn, conversation_id, &LoadRecord::of(target));
            }
            return refusal.to_string();
        }
    };
    match args.file.as_deref().filter(|file| !file.is_empty()) {
        Some(path) => match read_text(stores, reply, &skill, path) {
            Ok(text) => file_result(&skill, path, &text),
            Err(refusal) => refusal.to_string(),
        },
        None if reply.is_loaded(&skill.key) => {
            format!("{ALREADY_LOADED}\n{}", skill.resources())
        }
        None => {
            if picked.is_none()
                && let Some((conn, conversation_id)) = history
            {
                let _ = session::record(conn, conversation_id, &skill);
            }
            reply.mark_loaded(&skill.key);
            skill.block(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::{ReferenceFile, SkillInput};
    use rusqlite::params;
    use tempfile::TempDir;

    const PROFILE: &str = "nan";

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::chat_store::ensure_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO conversations (id, profile_id, created_at, updated_at) \
             VALUES (1, 'nan', 't', 't')",
            params![],
        )
        .unwrap();
        conn
    }

    fn input(title: &str) -> SkillInput {
        SkillInput {
            title: title.into(),
            description: format!("{title}. Use when: {title}."),
            instructions: format!("{title} steps."),
            references: vec![ReferenceFile {
                name: "plantilla.md".into(),
                content: "# Plantilla".into(),
            }],
        }
    }

    struct Fixture {
        tmp: TempDir,
        conn: Connection,
    }

    impl Fixture {
        fn new() -> Self {
            Fixture {
                tmp: TempDir::new().unwrap(),
                conn: conn(),
            }
        }

        fn skills_dir(&self) -> std::path::PathBuf {
            skills_dir_in(self.tmp.path())
        }

        fn create(&self, title: &str) -> String {
            store::create_local(&self.skills_dir(), &input(title), 1)
                .unwrap()
                .skill
                .id
        }

        fn reply(&self, forced: Option<ActiveSkill>) -> ReplySkills {
            ReplySkills::build(self.tmp.path(), &self.conn, PROFILE, 1, forced)
        }

        fn run(&self, reply: &ReplySkills, arguments: serde_json::Value) -> String {
            let skills_dir = self.skills_dir();
            let team_dir = self.tmp.path().join("team");
            let stores = Stores {
                realm_dir: self.tmp.path(),
                profile_id: PROFILE,
                skills_dir: &skills_dir,
                team_dir: Some(&team_dir),
            };
            run(
                &stores,
                Some((&self.conn, 1)),
                reply,
                &arguments.to_string(),
            )
        }
    }

    fn recorded_keys(conn: &Connection) -> Vec<String> {
        session::recorded(conn, 1)
            .unwrap()
            .into_iter()
            .map(|record| record.key)
            .collect()
    }

    #[test]
    fn a_stale_project_candidate_cannot_read_instructions_or_resources() {
        let f = Fixture::new();
        let id = f.create("Informe");
        let mut picked = catalog::forced(f.tmp.path(), PROFILE, &id).ok();
        if let Some(skill) = picked.as_mut() {
            skill.skill.id = "project:lost".into();
        }
        let reply = ReplySkills::from_catalog(catalog::Catalog::default(), &f.conn, 1, picked);
        assert_eq!(f.run(&reply, serde_json::json!({"key": "informe"})), GONE);
        assert_eq!(
            f.run(
                &reply,
                serde_json::json!({"key": "informe", "file": "references/plantilla.md"})
            ),
            GONE
        );
    }

    #[test]
    fn a_file_over_the_result_limit_is_cut_and_says_so() {
        let f = Fixture::new();
        f.create("Informe");
        let long = format!("{}{}", "ñ".repeat(MAX_FILE_CHARS), "tail");
        std::fs::write(
            f.skills_dir().join("informe/references/plantilla.md"),
            &long,
        )
        .unwrap();
        let reply = f.reply(None);
        let out = f.run(
            &reply,
            serde_json::json!({ "key": "informe", "file": "references/plantilla.md" }),
        );
        assert!(
            out.ends_with(&format!("</skill_content>\n{TRUNCATED}")),
            "{}",
            &out[out.len() - 200..]
        );
        assert!(out.contains(&"ñ".repeat(MAX_FILE_CHARS)));
        assert!(!out.contains("tail"));
        assert!(out.chars().count() < MAX_FILE_CHARS + 300);
    }

    #[test]
    fn a_skill_left_out_of_the_catalog_budget_still_loads() {
        let f = Fixture::new();
        for n in 0..80 {
            let mut skill = input(&format!("S{n:02}"));
            skill.description = format!("{}. Use when: {}.", "d".repeat(1000), n);
            store::create_local(&f.skills_dir(), &skill, 1).unwrap();
        }
        let reply = f.reply(None);
        assert!(!reply.catalog.listed_keys().contains(&"s79".to_string()));
        assert!(reply.keys().contains(&"s79".to_string()));
        let out = f.run(&reply, serde_json::json!({ "key": "s79" }));
        assert!(out.starts_with("<skill_content key=\"s79\""), "{out}");
    }

    #[test]
    fn activation_returns_the_block_and_records_the_key() {
        let f = Fixture::new();
        f.create("Informe");
        let reply = f.reply(None);
        let out = f.run(&reply, serde_json::json!({ "key": "informe" }));
        assert!(out.starts_with("<skill_content key=\"informe\""), "{out}");
        assert!(out.contains("Informe steps."));
        assert!(out.contains(&format!(
            "Skill directory: {}",
            f.skills_dir().join("informe").display()
        )));
        assert!(out.contains("<file path=\"references/plantilla.md\" bytes=\"11\"/>"));
        assert!(!out.contains("# Plantilla"));
        assert_eq!(recorded_keys(&f.conn), ["informe"]);
        let again = f.run(&reply, serde_json::json!({ "key": "informe" }));
        assert!(again.starts_with(ALREADY_LOADED), "{again}");
    }

    #[test]
    fn a_recorded_skill_stays_in_context_and_is_already_loaded() {
        let f = Fixture::new();
        f.create("Informe");
        f.run(&f.reply(None), serde_json::json!({ "key": "informe" }));
        let next = f.reply(None);
        let messages = next.messages();
        assert_eq!(messages.len(), 2);
        assert!(
            messages[1]["content"]
                .as_str()
                .unwrap()
                .contains("Informe steps.")
        );
        let out = f.run(&next, serde_json::json!({ "key": "informe" }));
        assert!(out.starts_with(ALREADY_LOADED));
    }

    #[test]
    fn the_picked_skill_is_already_loaded_and_not_recorded() {
        let f = Fixture::new();
        let id = f.create("Informe");
        let picked = catalog::forced(f.tmp.path(), PROFILE, &id).unwrap();
        let reply = f.reply(Some(picked));
        let out = f.run(&reply, serde_json::json!({ "key": "informe" }));
        assert!(out.starts_with(ALREADY_LOADED));
        assert!(out.contains("references/plantilla.md"));
        assert!(recorded_keys(&f.conn).is_empty());
    }

    #[test]
    fn a_file_is_read_by_its_index_path_and_never_sticks() {
        let f = Fixture::new();
        let id = f.create("Informe");
        std::fs::create_dir_all(f.skills_dir().join("informe/assets")).unwrap();
        std::fs::write(
            f.skills_dir().join("informe/assets/logo.png"),
            [0x89, b'P', b'N', b'G', 0, 1, 2],
        )
        .unwrap();
        let reply = f.reply(None);
        let out = f.run(
            &reply,
            serde_json::json!({ "key": "informe", "file": "references/plantilla.md" }),
        );
        assert_eq!(
            out,
            "<skill_content key=\"informe\" file=\"references/plantilla.md\">\n# Plantilla\n</skill_content>"
        );
        assert!(recorded_keys(&f.conn).is_empty());
        let binary = f.run(
            &reply,
            serde_json::json!({ "key": "informe", "file": "assets/logo.png" }),
        );
        assert_eq!(binary, BINARY);
        let outside = f.run(
            &reply,
            serde_json::json!({ "key": "informe", "file": "../../etc/passwd" }),
        );
        assert_eq!(outside, NOT_IN_INDEX);
        let missing = f.run(
            &reply,
            serde_json::json!({ "key": "informe", "file": "references/other.md" }),
        );
        assert_eq!(missing, NOT_IN_INDEX);
        assert!(!id.is_empty());
    }

    #[test]
    fn unknown_disconnected_and_deleted_skills_are_refused() {
        let f = Fixture::new();
        let id = f.create("Informe");
        let other = f.create("Notas");
        let reply = f.reply(None);
        assert_eq!(
            f.run(&reply, serde_json::json!({ "key": "nope" })),
            UNKNOWN_KEY
        );
        assert_eq!(
            f.run(&reply, serde_json::json!({})),
            "load_skill needs a key"
        );

        store::set_connected(&f.skills_dir(), &id, false).unwrap();
        assert_eq!(
            f.run(&reply, serde_json::json!({ "key": "informe" })),
            NOT_PERMITTED
        );
        assert_eq!(
            f.run(&f.reply(None), serde_json::json!({ "key": "informe" })),
            UNKNOWN_KEY,
            "a disconnected skill is not in the next catalog even if the key is guessed"
        );

        store::delete(&f.skills_dir(), &other).unwrap();
        assert_eq!(f.run(&reply, serde_json::json!({ "key": "notas" })), GONE);
    }

    #[test]
    fn turning_a_recorded_skill_off_drops_it_and_the_picker_still_works() {
        let f = Fixture::new();
        let id = f.create("Informe");
        f.run(&f.reply(None), serde_json::json!({ "key": "informe" }));
        store::set_connected(&f.skills_dir(), &id, false).unwrap();
        let next = f.reply(None);
        assert!(next.messages().is_empty());
        assert!(!next.offers_tool());
        assert!(recorded_keys(&f.conn).is_empty());
        let picked = catalog::forced(f.tmp.path(), PROFILE, &id).unwrap();
        let with_picker = f.reply(Some(picked));
        assert_eq!(with_picker.messages().len(), 1);
        let out = f.run(
            &with_picker,
            serde_json::json!({ "key": "informe", "file": "references/plantilla.md" }),
        );
        assert!(out.contains("# Plantilla"));
    }

    fn team_reply(f: &Fixture, mine: bool, remote: &str) -> (std::path::PathBuf, ReplySkills) {
        let team = f.tmp.path().join("team");
        let meta = skills_team::TeamMeta {
            id: remote.into(),
            name: "weekly".into(),
            title: "Weekly".into(),
            description: "Weekly report".into(),
            status: skills_team::APPROVED.into(),
            author_name: "Ana".into(),
            updated_at: serde_json::json!("t1"),
            mine,
            ..Default::default()
        };
        skills_team::store_list(&team, None, vec![meta.clone()]).unwrap();
        skills_team::adopt(
            &team,
            skills_team::WireSkill {
                meta,
                files: vec![
                    crate::skills::WireFile {
                        path: crate::skills::SKILL_MD.into(),
                        content: crate::skills::skill_md("weekly", "Weekly report", "Use bullets."),
                    },
                    crate::skills::WireFile {
                        path: "references/b.md".into(),
                        content: "B text".into(),
                    },
                ],
            },
        )
        .unwrap();
        let candidates = skills_team::adopted(&team)
            .unwrap()
            .skills
            .into_iter()
            .map(|(skill, on)| catalog::Candidate {
                skill,
                connected: on,
            })
            .collect();
        let reply = ReplySkills::from_catalog(
            catalog::Catalog::from_candidates(candidates),
            &f.conn,
            1,
            None,
        );
        (team, reply)
    }

    #[test]
    fn moving_a_team_skill_stops_resource_reads_in_an_existing_reply()
    -> Result<(), skills_team::TeamError> {
        let f = Fixture::new();
        let (team, mut reply) = team_reply(&f, false, "sk_1");
        let meta = skills_team::view(&team).skills.remove(0);
        let wire = skills_team::WireSkill {
            meta,
            files: vec![crate::skills::WireFile {
                path: crate::skills::SKILL_MD.into(),
                content: crate::skills::skill_md("weekly", "Weekly report", "Use bullets."),
            }],
        };
        skills_team::adopt_in(&team, wire, Some(vec!["other".into()]))?;
        let args = serde_json::json!({"key":"team:weekly","file":"references/b.md"});
        assert_eq!(f.run(&reply, args.clone()), NOT_PERMITTED);
        reply.scope = Some(crate::skills::scope::Scope {
            project_id: "first".into(),
            grant_id: None,
        });
        assert_eq!(f.run(&reply, args), NOT_PERMITTED);
        Ok(())
    }

    #[test]
    fn a_team_skill_another_person_wrote_loads_and_reads_its_references() {
        let f = Fixture::new();
        let (_, reply) = team_reply(&f, false, "sk_1");
        let out = f.run(&reply, serde_json::json!({ "key": "team:weekly" }));
        assert!(out.contains("source=\"team\""));
        assert!(out.contains("Shared by Ana (team)."));
        assert!(!out.contains("Skill directory:"));
        let file = f.run(
            &reply,
            serde_json::json!({ "key": "team:weekly", "file": "references/b.md" }),
        );
        assert!(file.contains("B text"));
    }

    #[test]
    fn a_team_skill_revoked_or_disconnected_after_the_catalog_was_built_is_refused() {
        let f = Fixture::new();
        let (team, reply) = team_reply(&f, false, "sk_3");
        skills_team::set_connected(&team, "sk_3", false).unwrap();
        assert_eq!(
            f.run(&reply, serde_json::json!({ "key": "team:weekly" })),
            NOT_PERMITTED
        );
        skills_team::store_list(&team, None, vec![]).unwrap();
        assert_eq!(
            f.run(&reply, serde_json::json!({ "key": "team:weekly" })),
            GONE
        );
    }

    #[test]
    fn child_loads_are_private_revalidated_and_omit_parent_context() -> Result<(), String> {
        let f = Fixture::new();
        let id = f.create("Informe");
        f.create("Notas");
        let parent = f.reply(None);
        let args = r#"{"key":"informe"}"#;
        let load = |reply: &ReplySkills, arguments: &str| {
            run_at(f.tmp.path(), PROFILE, None, reply, arguments)
        };
        let child = parent.child(None);
        assert!(load(&child, args).contains("Informe steps."));
        assert!(!parent.is_loaded("informe"));
        assert!(recorded_keys(&f.conn).is_empty());
        assert!(load(&child, args).contains(ALREADY_LOADED));
        f.run(&parent, serde_json::json!({"key":"informe"}));
        let sibling = f.reply(None).child(None);
        assert!(!sibling.is_loaded("informe"));
        assert_eq!(sibling.messages().len(), 1);
        assert!(load(&sibling, args).contains("Informe steps."));
        let trial = parent.child(Some("informe"));
        assert_eq!(trial.keys(), ["informe"]);
        assert_eq!(load(&trial, r#"{"key":"notas"}"#), UNKNOWN_KEY);
        let file = r#"{"key":"informe","file":"references/plantilla.md"}"#;
        assert!(load(&trial, file).contains("# Plantilla"));
        store::set_connected(&f.skills_dir(), &id, false).map_err(|e| format!("{e:?}"))?;
        assert_eq!(load(&trial, file), NOT_PERMITTED);
        assert_eq!(recorded_keys(&f.conn), ["informe"]);
        let picked = catalog::forced(f.tmp.path(), PROFILE, &id).map_err(|e| format!("{e:?}"))?;
        let manual = f.reply(Some(picked));
        assert_eq!(load(&manual.child(None), args), UNKNOWN_KEY);
        assert!(load(&manual.child(Some("informe")), args).contains("Informe steps."));
        Ok(())
    }
}
