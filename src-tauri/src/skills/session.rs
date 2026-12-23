//! Skills in a conversation (SPEC section 9): the skills the model loaded,
//! recorded per conversation, and the skills of one reply.
//!
//! A skill the model loads is recorded by its origin and id, with its key and,
//! for a team skill the user did not write, the hash of its bundle.
//! From the next request on, every recorded skill is its own system block
//! after the catalog, sorted by the key it has in that reply, so it stays in
//! context after the tool result leaves the replay window. A record whose skill
//! is gone, disconnected or a changed team bundle is forgotten: the model has
//! to load it again. A record whose store could not be read is kept and left
//! out of that reply.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::catalog::Catalog;
use super::context::ActiveSkill;
use super::skills_dir_in;

/// The most bytes the recorded skill blocks of one request take together.
pub const RECORDED_BUDGET_BYTES: usize = 64 * 1024;

const ORIGIN_PROJECT: &str = "project";
const ORIGIN_TEAM: &str = "team";

/// The table of loaded skills; a conversation's rows go with it.
/// `key` is the one the skill had in the last reply that found it.
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS skill_loads (
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    origin TEXT NOT NULL,
    skill_id TEXT NOT NULL,
    sha TEXT,
    PRIMARY KEY (conversation_id, origin, skill_id)
);";

/// Create the table if missing, and rebuild one that holds a single skill per
/// key. Called from `chat_store::ensure_schema`.
pub fn migrate(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA)?;
    if !keyed_by_name(conn)? {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    // Another connection can have rebuilt it while this one waited.
    if keyed_by_name(&tx)? {
        tx.execute_batch("ALTER TABLE skill_loads RENAME TO skill_loads_by_key;")?;
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(
            "INSERT OR IGNORE INTO skill_loads (conversation_id, key, origin, skill_id, sha)
                 SELECT conversation_id, key, origin, skill_id, sha FROM skill_loads_by_key
                 WHERE conversation_id IN (SELECT id FROM conversations);
             DROP TABLE skill_loads_by_key;",
        )?;
    }
    tx.commit()
}

/// Whether the key is part of the table's primary key.
fn keyed_by_name(conn: &Connection) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('skill_loads')
             WHERE name = 'key' AND pk > 0)",
        [],
        |row| row.get(0),
    )
}

/// One recorded load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRecord {
    pub key: String,
    pub origin: String,
    pub skill_id: String,
    /// The bundle hash of a team skill the user did not write.
    pub sha: Option<String>,
}

impl LoadRecord {
    pub fn of(skill: &ActiveSkill) -> Self {
        LoadRecord {
            key: skill.key.clone(),
            origin: skill.origin().to_string(),
            skill_id: skill.skill.id.clone(),
            sha: if skill.is_outside() {
                skill.sha.clone()
            } else {
                None
            },
        }
    }

    fn is_team(&self) -> bool {
        self.origin == ORIGIN_TEAM
    }

    /// Whether this is a load of `skill`, whatever its key and content.
    fn is_of(&self, skill: &ActiveSkill) -> bool {
        self.origin == skill.origin() && self.skill_id == skill.skill.id
    }

    /// Whether `skill` is still the skill that was loaded.
    fn matches(&self, skill: &ActiveSkill) -> bool {
        self.is_of(skill) && self.sha == LoadRecord::of(skill).sha
    }

    /// Whether the skill may be missing only because its store, or a part of
    /// it, could not be read.
    fn unreadable(&self, catalog: &Catalog) -> bool {
        if self.is_team() {
            catalog.team_failed || catalog.team_unreadable.contains(&self.skill_id)
        } else if self.origin == ORIGIN_PROJECT {
            catalog.project_failed
        } else {
            catalog.local_failed
        }
    }
}

/// Record that the model loaded `skill` in the conversation.
pub fn record(
    conn: &Connection,
    conversation_id: i64,
    skill: &ActiveSkill,
) -> Result<(), rusqlite::Error> {
    let record = LoadRecord::of(skill);
    conn.execute(
        "INSERT OR REPLACE INTO skill_loads (conversation_id, key, origin, skill_id, sha) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            conversation_id,
            record.key,
            record.origin,
            record.skill_id,
            record.sha
        ],
    )
    .map(|_| ())
}

/// The loads recorded for the conversation, sorted by key.
pub fn recorded(
    conn: &Connection,
    conversation_id: i64,
) -> Result<Vec<LoadRecord>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT key, origin, skill_id, sha FROM skill_loads \
         WHERE conversation_id = ?1 ORDER BY key",
    )?;
    let rows = statement.query_map(params![conversation_id], |row| {
        Ok(LoadRecord {
            key: row.get(0)?,
            origin: row.get(1)?,
            skill_id: row.get(2)?,
            sha: row.get(3)?,
        })
    })?;
    rows.collect()
}

/// Drop the record of the skill that `record` names.
pub fn forget(
    conn: &Connection,
    conversation_id: i64,
    record: &LoadRecord,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "DELETE FROM skill_loads \
         WHERE conversation_id = ?1 AND origin = ?2 AND skill_id = ?3",
        params![conversation_id, record.origin, record.skill_id],
    )
    .map(|_| ())
}

/// The skills of one reply, built once before its first request: the
/// catalog, the skill the user picked and the recorded skills.
#[derive(Debug, Default)]
pub struct ReplySkills {
    pub scope: Option<super::scope::Scope>,
    pub catalog: Catalog,
    pub forced: Option<ActiveSkill>,
    pub recorded: Vec<ActiveSkill>,
    /// Recorded keys left out of the requests by the budget.
    pub left_out: Vec<String>,
    /// The keys already in context: the picked one, the recorded ones and
    /// the ones loaded during this reply.
    loaded: Mutex<BTreeSet<String>>,
}

impl ReplySkills {
    /// Start a separate load set. Only an explicit trial of the user's pick
    /// may use that pick's manual permission. It still needs a fresh read.
    pub(crate) fn child(&self, key: Option<&str>) -> Self {
        let mut child = Self {
            scope: self.scope.clone(),
            ..Self::default()
        };
        match key {
            None => child.catalog = self.catalog.clone(),
            Some(key) => {
                child.forced = self.forced.as_ref().filter(|s| s.key == key).cloned();
                child.catalog.all.extend(
                    self.catalog
                        .all
                        .iter()
                        .filter(|c| c.connected && c.skill.key == key)
                        .cloned(),
                );
            }
        }
        child
    }

    /// Recheck a manual project selection against this reply's approved
    /// snapshot. A change between send and prompt construction invalidates it.
    pub fn build_scoped(
        realm_dir: &Path,
        conn: &Connection,
        profile_id: &str,
        conversation_id: i64,
        forced: Option<ActiveSkill>,
        scope: Option<super::scope::Scope>,
    ) -> Self {
        let Some(scope) = scope else {
            return Self::build(realm_dir, conn, profile_id, conversation_id, forced);
        };
        let rows = scope.try_approved(realm_dir, profile_id);
        let project_failed = rows.is_err();
        let approved = rows.unwrap_or_default();
        let forced = forced.and_then(|picked| {
            if !picked.is_project() {
                return Some(picked);
            }
            approved
                .iter()
                .find(|candidate| candidate.skill.skill.id == picked.skill.id)
                .map(|candidate| candidate.skill.clone())
        });
        let team_dir = super::catalog::team_dir(realm_dir, profile_id);
        let mut catalog = Catalog::build_in(
            &skills_dir_in(realm_dir),
            team_dir.as_deref(),
            Some(&scope.project_id),
        )
        .with_project(approved, forced.as_ref());
        catalog.project_failed = project_failed;
        Self {
            scope: Some(scope),
            ..Self::from_catalog(catalog, conn, conversation_id, forced)
        }
    }

    /// Build the reply's skills from the stores.
    pub fn build(
        realm_dir: &Path,
        conn: &Connection,
        profile_id: &str,
        conversation_id: i64,
        forced: Option<ActiveSkill>,
    ) -> Self {
        let team_dir = super::catalog::team_dir(realm_dir, profile_id);
        let catalog = Catalog::build(&skills_dir_in(realm_dir), team_dir.as_deref());
        Self::from_catalog(
            catalog,
            conn,
            conversation_id,
            forced.filter(|p| !p.is_project()),
        )
    }

    /// The picked skill takes its catalog key. A recorded skill is resolved
    /// among every connected skill; a record that no longer matches is
    /// forgotten, one whose store could not be read is kept and left out.
    /// Recorded blocks over [`RECORDED_BUDGET_BYTES`] are left out from the
    /// last key on.
    pub fn from_catalog(
        catalog: Catalog,
        conn: &Connection,
        conversation_id: i64,
        forced: Option<ActiveSkill>,
    ) -> Self {
        let forced = forced.map(|skill| match catalog.key_of(&skill) {
            Some(key) => skill.with_key(key),
            None => skill,
        });
        let forced_key = forced.as_ref().map(|skill| skill.key.clone());
        let mut current = Vec::new();
        for load in recorded(conn, conversation_id).unwrap_or_default() {
            let picked = forced.as_ref().filter(|picked| load.is_of(picked));
            let skill = picked.or_else(|| catalog.by_id(&load.origin, &load.skill_id));
            let Some(skill) = skill.filter(|skill| load.matches(skill)) else {
                if !load.unreadable(&catalog) {
                    let _ = forget(conn, conversation_id, &load);
                }
                continue;
            };
            if skill.key != load.key {
                let _ = record(conn, conversation_id, skill);
            }
            if picked.is_none() {
                current.push(skill);
            }
        }
        current.sort_by(|a, b| a.key.cmp(&b.key));
        let mut kept = Vec::new();
        let mut left_out = Vec::new();
        let mut bytes = 0;
        for skill in current {
            bytes += skill.block(false).len();
            if bytes <= RECORDED_BUDGET_BYTES && left_out.is_empty() {
                kept.push(skill.clone());
            } else {
                left_out.push(skill.key.clone());
            }
        }
        let loaded: BTreeSet<String> = kept
            .iter()
            .map(|skill| skill.key.clone())
            .chain(forced_key)
            .collect();
        ReplySkills {
            scope: None,
            catalog,
            forced,
            recorded: kept,
            left_out,
            loaded: Mutex::new(loaded),
        }
    }

    /// A reply with only the picked skill (no catalog, nothing recorded).
    #[cfg(test)]
    pub fn picked_only(skill: ActiveSkill) -> Self {
        let loaded = Mutex::new(BTreeSet::from([skill.key.clone()]));
        ReplySkills {
            forced: Some(skill),
            loaded,
            ..Default::default()
        }
    }

    /// The system messages after the app's prompt: the catalog, the picked
    /// skill, the recorded skills by key, then one line naming the recorded
    /// skills left out.
    pub fn messages(&self) -> Vec<serde_json::Value> {
        let mut messages: Vec<serde_json::Value> = self.catalog.message().into_iter().collect();
        if let Some(skill) = &self.forced {
            messages.push(skill.context_message());
        }
        messages.extend(self.recorded.iter().map(ActiveSkill::loaded_message));
        if !self.left_out.is_empty() {
            messages.push(serde_json::json!({
                "role": "system",
                "content": format!(
                    "Skills loaded earlier in this conversation and left out here to save \
                     space: {}. Call load_skill again if you need one.",
                    self.left_out.join(", ")
                ),
            }));
        }
        messages
    }

    /// The keys `load_skill` accepts: every connected skill and the picked
    /// one.
    pub fn keys(&self) -> Vec<String> {
        let mut keys: BTreeSet<String> = self.catalog.connected_keys().into_iter().collect();
        keys.extend(self.forced.iter().map(|skill| skill.key.clone()));
        keys.into_iter().collect()
    }

    /// Whether `load_skill` is offered: a skill is connected, or a skill in
    /// context has files to read.
    pub fn offers_tool(&self) -> bool {
        !self.catalog.connected_keys().is_empty()
            || self
                .forced
                .iter()
                .chain(&self.recorded)
                .any(|skill| !skill.files.is_empty())
    }

    /// Whether the skill `key` is already in context.
    pub fn is_loaded(&self, key: &str) -> bool {
        self.loaded
            .lock()
            .map(|loaded| loaded.contains(key))
            .unwrap_or(false)
    }

    /// Note that the skill `key` is now in context.
    pub fn mark_loaded(&self, key: &str) {
        if let Ok(mut loaded) = self.loaded.lock() {
            loaded.insert(key.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::catalog::Candidate;
    use crate::skills::context::TeamScope;
    use crate::skills::{ReferenceFile, Skill};

    fn conn_with(conversations: &[i64]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::chat_store::ensure_schema(&conn).unwrap();
        for id in conversations {
            conn.execute(
                "INSERT INTO conversations (id, profile_id, created_at, updated_at) \
                 VALUES (?1, 'nan', 't', 't')",
                params![id],
            )
            .unwrap();
        }
        conn
    }

    fn candidate(id: &str, name: &str, on: bool, files: bool) -> Candidate {
        let references = if files {
            vec![ReferenceFile {
                name: "a.md".into(),
                content: "A".into(),
            }]
        } else {
            Vec::new()
        };
        Candidate {
            skill: ActiveSkill::local(Skill {
                id: id.into(),
                name: name.into(),
                title: name.into(),
                description: format!("{name} things"),
                instructions: format!("{name} steps"),
                references,
                created_at: 0,
                updated_at: 0,
            }),
            connected: on,
        }
    }

    fn team(id: &str, name: &str, on: bool, sha: &str, scope: TeamScope) -> Candidate {
        let local = candidate(id, name, on, false).skill.skill;
        Candidate {
            skill: ActiveSkill::team_scoped(
                local,
                "Ana".into(),
                scope,
                scope == TeamScope::OwnPeople,
            )
            .with_sha(sha.into()),
            connected: on,
        }
    }

    fn keys(conn: &Connection, conversation_id: i64) -> Vec<String> {
        recorded(conn, conversation_id)
            .unwrap()
            .into_iter()
            .map(|record| record.key)
            .collect()
    }

    fn record_key(conn: &Connection, conversation_id: i64, name: &str) {
        record(
            conn,
            conversation_id,
            &candidate(name, name, true, false).skill,
        )
        .unwrap();
    }

    #[test]
    fn recorded_project_loads_follow_the_approved_identity_and_never_switch_by_name()
    -> Result<(), rusqlite::Error> {
        let conn = conn_with(&[1]);
        let first = candidate("project:aa", "weekly", true, false);
        let second = candidate("project:bb", "weekly", true, false);
        let global = candidate("a", "weekly", true, false);
        assert_eq!(LoadRecord::of(&first.skill).origin, "project");
        for changed in [second, global] {
            record(&conn, 1, &first.skill)?;
            let mut failed = Catalog::from_candidates(vec![]);
            failed.project_failed = true;
            let skipped = ReplySkills::from_catalog(failed, &conn, 1, None);
            assert!(skipped.recorded.is_empty());
            assert_eq!(keys(&conn, 1).len(), 1);
            let catalog = Catalog::from_candidates(vec![first.clone()]);
            assert_eq!(
                ReplySkills::from_catalog(catalog, &conn, 1, None)
                    .recorded
                    .len(),
                1
            );
            let replaced = Catalog::from_candidates(vec![changed]);
            let reply = ReplySkills::from_catalog(replaced, &conn, 1, None);
            assert!(reply.recorded.is_empty());
            assert!(keys(&conn, 1).is_empty());
        }
        Ok(())
    }

    #[test]
    fn stale_manual_project_picks_are_discarded_before_building_context()
    -> Result<(), std::io::Error> {
        let dir = tempfile::tempdir()?;
        let conn = conn_with(&[1]);
        let picked = candidate("project:aa", "weekly", true, false).skill;
        let reply = ReplySkills::build_scoped(dir.path(), &conn, "nan", 1, Some(picked), None);
        assert!(reply.forced.is_none());
        Ok(())
    }

    #[test]
    fn the_record_is_per_conversation_and_goes_with_it() {
        let conn = conn_with(&[1, 2]);
        record_key(&conn, 1, "b");
        record_key(&conn, 1, "a");
        record_key(&conn, 1, "a");
        assert_eq!(keys(&conn, 1), ["a", "b"]);
        assert_eq!(
            recorded(&conn, 1).unwrap()[0],
            LoadRecord {
                key: "a".into(),
                origin: "local".into(),
                skill_id: "a".into(),
                sha: None,
            }
        );
        assert!(recorded(&conn, 2).unwrap().is_empty());
        let a = LoadRecord::of(&candidate("a", "a", true, false).skill);
        forget(&conn, 1, &a).unwrap();
        assert_eq!(keys(&conn, 1), ["b"]);
        conn.execute("DELETE FROM conversations WHERE id = 1", [])
            .unwrap();
        assert!(recorded(&conn, 1).unwrap().is_empty());
    }

    #[test]
    fn recorded_skills_follow_the_catalog_and_unlisted_ones_are_forgotten() {
        let conn = conn_with(&[1]);
        record(&conn, 1, &candidate("2", "b", true, false).skill).unwrap();
        record_key(&conn, 1, "gone");
        record(&conn, 1, &candidate("3", "off", true, false).skill).unwrap();
        let catalog = Catalog::from_candidates(vec![
            candidate("1", "a", true, false),
            candidate("2", "b", true, false),
            candidate("3", "off", false, false),
        ]);
        let reply = ReplySkills::from_catalog(catalog, &conn, 1, None);
        let messages = reply.messages();
        assert_eq!(messages.len(), 2);
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("<available_skills>")
        );
        assert!(messages[1]["content"].as_str().unwrap().contains("b steps"));
        assert_eq!(keys(&conn, 1), ["b"]);
        assert!(reply.is_loaded("b"));
        assert!(!reply.is_loaded("a"));
        reply.mark_loaded("a");
        assert!(reply.is_loaded("a"));
    }

    #[test]
    fn the_picked_skill_takes_its_catalog_key_and_is_not_repeated() {
        let conn = conn_with(&[1]);
        record(&conn, 1, &candidate("1", "a", true, false).skill).unwrap();
        let catalog = Catalog::from_candidates(vec![candidate("1", "a", true, false)]);
        let picked = candidate("1", "a", true, false)
            .skill
            .with_key("other".into());
        let reply = ReplySkills::from_catalog(catalog, &conn, 1, Some(picked));
        assert_eq!(reply.messages().len(), 2);
        assert_eq!(reply.forced.as_ref().map(|s| s.key.as_str()), Some("a"));
        assert!(reply.is_loaded("a"));
        assert_eq!(reply.keys(), ["a"]);
    }

    #[test]
    fn no_skills_means_no_catalog_and_no_tool() {
        let conn = conn_with(&[1]);
        let reply = ReplySkills::from_catalog(Catalog::default(), &conn, 1, None);
        assert!(reply.messages().is_empty());
        assert!(!reply.offers_tool());
        let off = Catalog::from_candidates(vec![candidate("1", "a", false, false)]);
        assert!(!ReplySkills::from_catalog(off, &conn, 1, None).offers_tool());
    }

    #[test]
    fn a_disconnected_picked_skill_with_files_still_offers_the_tool() {
        let conn = conn_with(&[1]);
        let off = Catalog::from_candidates(vec![candidate("1", "a", false, true)]);
        let picked = candidate("1", "a", false, true).skill;
        let reply = ReplySkills::from_catalog(off, &conn, 1, Some(picked));
        assert!(reply.offers_tool());
        assert_eq!(reply.keys(), ["a"]);
        assert_eq!(reply.messages().len(), 1);
    }

    #[test]
    fn a_loaded_skill_whose_key_changes_stays_loaded_next_to_the_one_that_takes_it() {
        let conn = conn_with(&[1]);
        let first = team("sk_1", "weekly", true, "s1", TeamScope::Org);
        let second = team("sk_2", "weekly", true, "s2", TeamScope::Org);
        let alone = Catalog::from_candidates(vec![second.clone()]);
        record(&conn, 1, alone.find("team:weekly").unwrap()).unwrap();

        let both = Catalog::from_candidates(vec![second, first]);
        let taker = both.find("team:weekly").unwrap().clone();
        assert_eq!(taker.skill.id, "sk_1");
        let reply = ReplySkills::from_catalog(both.clone(), &conn, 1, None);
        assert!(reply.is_loaded("team:weekly-2"));
        assert!(!reply.is_loaded("team:weekly"));
        assert_eq!(keys(&conn, 1), ["team:weekly-2"]);

        record(&conn, 1, &taker).unwrap();
        let reply = ReplySkills::from_catalog(both, &conn, 1, None);
        let loaded: Vec<_> = reply.recorded.iter().map(|s| s.skill.id.as_str()).collect();
        assert_eq!(loaded, ["sk_1", "sk_2"]);
    }

    #[test]
    fn a_table_with_one_skill_per_key_is_rebuilt_with_its_records() {
        let conn = conn_with(&[1]);
        conn.execute_batch(
            "DROP TABLE skill_loads;
             CREATE TABLE skill_loads (
                 conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                 key TEXT NOT NULL,
                 origin TEXT NOT NULL,
                 skill_id TEXT NOT NULL,
                 sha TEXT,
                 PRIMARY KEY (conversation_id, key)
             );
             INSERT INTO skill_loads VALUES (1, 'a', 'local', '1', NULL);
             INSERT INTO skill_loads VALUES (1, 'old-a', 'local', '1', NULL);
             INSERT INTO skill_loads VALUES (1, 'team:b', 'team', 'sk_1', 's1');
             PRAGMA foreign_keys = OFF;
             INSERT INTO skill_loads VALUES (9, 'a', 'local', '1', NULL);
             PRAGMA foreign_keys = ON;",
        )
        .unwrap();
        for _ in 0..2 {
            migrate(&conn).unwrap();
            assert!(!keyed_by_name(&conn).unwrap());
            let ids: Vec<_> = recorded(&conn, 1)
                .unwrap()
                .into_iter()
                .map(|r| (r.origin, r.skill_id, r.sha))
                .collect();
            assert_eq!(
                ids,
                [
                    ("local".to_string(), "1".to_string(), None),
                    ("team".into(), "sk_1".into(), Some("s1".into())),
                ]
            );
        }
        conn.execute("DELETE FROM conversations WHERE id = 1", [])
            .unwrap();
        assert!(recorded(&conn, 1).unwrap().is_empty());
        assert!(recorded(&conn, 9).unwrap().is_empty());
    }

    #[test]
    fn a_record_whose_key_now_names_another_team_skill_is_forgotten() {
        let conn = conn_with(&[1]);
        let first = team("sk_1", "weekly", true, "s1", TeamScope::Org);
        let second = team("sk_2", "weekly", true, "s2", TeamScope::Org);
        let both = Catalog::from_candidates(vec![first.clone(), second.clone()]);
        let loaded = both.find("team:weekly").unwrap();
        assert_eq!(loaded.skill.id, "sk_1");
        record(&conn, 1, loaded).unwrap();
        // sk_1 is revoked: sk_2 now takes `team:weekly`.
        let after = Catalog::from_candidates(vec![second]);
        assert_eq!(after.find("team:weekly").unwrap().skill.id, "sk_2");
        let reply = ReplySkills::from_catalog(after, &conn, 1, None);
        assert!(reply.recorded.is_empty());
        assert!(!reply.is_loaded("team:weekly"));
        assert!(recorded(&conn, 1).unwrap().is_empty());
    }

    #[test]
    fn an_updated_people_share_forgets_the_record_and_the_users_own_does_not() {
        let conn = conn_with(&[1]);
        let shared = team("sk_1", "notes", true, "s1", TeamScope::SharedWithMe);
        let own = team("sk_2", "mine", true, "m1", TeamScope::OwnPeople);
        record(&conn, 1, &shared.skill).unwrap();
        record(&conn, 1, &own.skill).unwrap();
        assert_eq!(recorded(&conn, 1).unwrap()[1].sha.as_deref(), Some("s1"));
        assert_eq!(recorded(&conn, 1).unwrap()[0].sha, None);
        let same = Catalog::from_candidates(vec![shared.clone(), own.clone()]);
        assert_eq!(
            ReplySkills::from_catalog(same, &conn, 1, None)
                .recorded
                .len(),
            2
        );

        let updated = Catalog::from_candidates(vec![
            team("sk_1", "notes", true, "s2", TeamScope::SharedWithMe),
            team("sk_2", "mine", true, "m2", TeamScope::OwnPeople),
        ]);
        let reply = ReplySkills::from_catalog(updated, &conn, 1, None);
        assert_eq!(reply.recorded.len(), 1);
        assert_eq!(reply.recorded[0].key, "team:mine");
        assert_eq!(keys(&conn, 1), ["team:mine"]);
    }

    #[test]
    fn a_record_whose_store_could_not_be_read_is_kept_and_left_out() {
        let conn = conn_with(&[1]);
        record(&conn, 1, &candidate("1", "a", true, false).skill).unwrap();
        let shared = team("sk_1", "notes", true, "s1", TeamScope::Org);
        record(&conn, 1, &shared.skill).unwrap();
        let mut failed = Catalog::default();
        failed.local_failed = true;
        failed.team_unreadable.insert("sk_1".to_string());
        let reply = ReplySkills::from_catalog(failed, &conn, 1, None);
        assert!(reply.recorded.is_empty());
        assert!(reply.messages().is_empty());
        assert_eq!(keys(&conn, 1), ["a", "team:notes"]);
        let mut team_down = Catalog::from_candidates(vec![candidate("1", "a", true, false)]);
        team_down.team_failed = true;
        let reply = ReplySkills::from_catalog(team_down, &conn, 1, None);
        assert_eq!(reply.recorded.len(), 1);
        assert_eq!(keys(&conn, 1), ["a", "team:notes"]);
    }

    #[test]
    fn a_recorded_skill_left_out_of_the_catalog_budget_stays_in_context() {
        let conn = conn_with(&[1]);
        let many: Vec<Candidate> = (0..80)
            .map(|n| {
                let mut c = candidate(&format!("id{n:02}"), &format!("s{n:02}"), true, false);
                c.skill.skill.description = "d".repeat(1000);
                c
            })
            .collect();
        record(&conn, 1, &many[79].skill).unwrap();
        let catalog = Catalog::from_candidates(many);
        assert!(!catalog.listed_keys().contains(&"s79".to_string()));
        let reply = ReplySkills::from_catalog(catalog, &conn, 1, None);
        assert_eq!(reply.recorded[0].key, "s79");
        assert!(reply.keys().contains(&"s79".to_string()));
    }

    #[test]
    fn recorded_blocks_over_the_budget_are_left_out_from_the_last_key() {
        let conn = conn_with(&[1]);
        let big: Vec<Candidate> = ["a", "b", "c"]
            .iter()
            .map(|name| {
                let mut c = candidate(name, name, true, false);
                c.skill.skill.instructions = "x".repeat(30 * 1024);
                c
            })
            .collect();
        for c in &big {
            record(&conn, 1, &c.skill).unwrap();
        }
        let reply = ReplySkills::from_catalog(Catalog::from_candidates(big), &conn, 1, None);
        let kept: Vec<&str> = reply.recorded.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(kept, ["a", "b"]);
        assert_eq!(reply.left_out, ["c"]);
        assert!(!reply.is_loaded("c"));
        let messages = reply.messages();
        let last = messages.last().unwrap()["content"].as_str().unwrap();
        assert!(last.contains("left out here to save space: c. Call load_skill again"));
        let recorded_bytes: usize = messages[1..3]
            .iter()
            .map(|m| m["content"].as_str().unwrap().len())
            .sum();
        assert!(recorded_bytes <= RECORDED_BUDGET_BYTES);
        assert_eq!(keys(&conn, 1), ["a", "b", "c"]);
    }
}
