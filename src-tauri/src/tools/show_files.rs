//! `show_files` selects command outputs from this reply for preview.
//! Direct writes and selected outputs share the same file chip limit.
//!
//! Each path must pass the conversation's `read_file` authorization and
//! preview checks, including on retries. Unauthorized paths always return
//! "outside the working folders". The tool reads metadata without prompting
//! for approval and checks at most [`MAX_CHECKS_PER_CALL`] paths per call.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::chat_store::{Artifact, ArtifactKind};

use super::audit::{self, AuditEntry};
use super::grants;
use super::{ActionScope, FileVersion, Rejection, ToolsState, Writes};

/// The tool name the model calls.
pub const TOOL_NAME: &str = "show_files";

/// Total file chips per reply, including automatic writes.
const MAX_PER_REPLY: usize = 3;

/// Only the first file artifacts become chips. Later writes remain preview candidates.
fn chips(artifacts: &[Artifact]) -> impl Iterator<Item = &Artifact> {
    artifacts
        .iter()
        .filter(|a| a.kind == ArtifactKind::File)
        .take(MAX_PER_REPLY)
}

/// Paths one call may check on disk; the rest are refused unchecked.
const MAX_CHECKS_PER_CALL: usize = 20;

/// Paths one call may list; a longer list is an invalid call.
const MAX_PATHS_PER_CALL: usize = 100;

/// Longest path accepted, in bytes (the usual PATH_MAX).
const MAX_PATH_BYTES: usize = 4096;

/// What the model is told about showing files (part of the workspace
/// description, so it only rides along when the tool is offered).
pub const GUIDANCE: &str = "Show at most 3 files per reply, including automatic chips for direct writes. \
Use show_files with the absolute paths of deliverables your commands created or changed \
this turn, as reported in their files list. Skip scratch files and files you only read \
or renamed. For a skill draft, present SKILL.md once its resources are ready. Do not paste file paths as a list in your reply.";

/// The OpenAI function definition offered to the main conversation.
pub fn tool_definition() -> serde_json::Value {
    serde_json::json!({ "type": "function", "function": {
        "name": TOOL_NAME,
        "description": format!("Show files you wrote this turn as clickable cards under your reply. Select deliverables from run_command outputs. Direct writes appear automatically and count toward the same limit of {MAX_PER_REPLY} files per reply."),
        "parameters": { "type": "object", "properties": {
            "paths": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Absolute paths of files you created or changed this turn inside the user's working folders."
            }
        }, "required": ["paths"] }
    }})
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    paths: Vec<String>,
}

/// The paths of one call, or the message for an invalid call.
fn parse_paths(arguments: &str) -> Result<Vec<String>, String> {
    let paths = serde_json::from_str::<Args>(arguments)
        .map(|args| args.paths)
        .map_err(|_| "show_files needs `paths`: a list of absolute file paths".to_string())?;
    if paths.len() > MAX_PATHS_PER_CALL {
        return Err(format!(
            "show_files takes at most {MAX_PATHS_PER_CALL} paths per call"
        ));
    }
    Ok(paths)
}

/// Why a path was not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// Relative, empty or with a `..` component.
    Invalid,
    NotFound,
    /// Not authorized for `read_file` in this conversation, or a path the
    /// preview never opens (the app's own data, the sensitive deny-list, a
    /// path through a symlink).
    Outside,
    NotAFile,
    NotWritten,
    OverLimit,
    /// Past the paths one call checks on disk.
    TooManyChecks,
}

impl Refusal {
    const ORDER: [Refusal; 7] = [
        Refusal::Invalid,
        Refusal::NotFound,
        Refusal::Outside,
        Refusal::NotAFile,
        Refusal::NotWritten,
        Refusal::OverLimit,
        Refusal::TooManyChecks,
    ];

    fn label(self) -> String {
        match self {
            Refusal::Invalid => "Not an absolute path without `..`".to_string(),
            Refusal::NotFound => "Not found".to_string(),
            Refusal::Outside => "Outside the working folders".to_string(),
            Refusal::NotAFile => "Not a file".to_string(),
            Refusal::NotWritten => "Not written this turn".to_string(),
            Refusal::OverLimit => format!("Limit of {MAX_PER_REPLY} per reply reached, not shown"),
            Refusal::TooManyChecks => {
                format!("Only {MAX_CHECKS_PER_CALL} paths are checked per call, not checked")
            }
        }
    }

    /// The reason for a preview check that failed on an authorized path.
    fn from_preview(rejection: &Rejection) -> Self {
        match rejection.kind.as_str() {
            "io" => Refusal::NotFound,
            "not_file" => Refusal::NotAFile,
            _ => Refusal::Outside,
        }
    }
}

/// What one call did.
#[derive(Debug, Default, PartialEq, Eq)]
struct Shown {
    /// Canonical paths of the valid files, in call order, once each
    /// (including files already on the reply).
    accepted: Vec<String>,
    /// The new chips for the reply (files not on it yet).
    added: Vec<Artifact>,
    /// Refused paths as the model wrote them, with the reason.
    refused: Vec<(Refusal, String)>,
}

impl Shown {
    fn refuse(&mut self, reason: Refusal, raw: &str) {
        let refused = (reason, raw.trim().to_string());
        if !self.refused.contains(&refused) {
            self.refused.push(refused);
        }
    }

    fn accept(&mut self, path: String) {
        if !self.accepted.contains(&path) {
            self.accepted.push(path);
        }
    }

    /// The tool result: `Shown: <n> file(s).` and one line per refusal
    /// reason; with no valid path, a soft failure carrying the reasons.
    fn result_for_model(&self) -> String {
        let reasons: Vec<String> = Refusal::ORDER
            .iter()
            .filter_map(|reason| {
                let paths: Vec<&str> = self
                    .refused
                    .iter()
                    .filter(|(refusal, _)| refusal == reason)
                    .map(|(_, path)| path.as_str())
                    .collect();
                (!paths.is_empty()).then(|| format!("{}: {}", reason.label(), paths.join(", ")))
            })
            .collect();
        if self.accepted.is_empty() {
            let mut message = vec!["No file shown.".to_string()];
            message.extend(reasons);
            return serde_json::json!({
                "ok": false,
                "error": "nothing_shown",
                "message": message.join("\n"),
            })
            .to_string();
        }
        let mut lines = vec![format!("Shown: {} file(s).", self.accepted.len())];
        lines.extend(reasons);
        lines.join("\n")
    }
}

/// The absolute path with a trailing separator and `.` components dropped,
/// so `/a/./b.md/` names the same file as `/a/b.md`. None for a relative,
/// empty or overlong path, or one with a `..` component.
fn normalized(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let path = Path::new(raw);
    (raw.len() <= MAX_PATH_BYTES && path.is_absolute() && !grants::has_parent_component(path))
        .then(|| path.components().collect::<PathBuf>().display().to_string())
}

/// Recheck every requested chip, including retries when the reply is full.
/// Only canonical paths reported by this turn's commands can add new chips.
fn show(
    paths: &[String],
    known: &[Artifact],
    mut resolve: impl FnMut(&str) -> Result<String, Refusal>,
) -> Shown {
    let is_known = |path: &str| chips(known).any(|a| a.path == path);
    let mut result = Shown::default();
    let mut seen: Vec<String> = Vec::new();
    let mut checks = 0;
    for raw in paths {
        let Some(path) = normalized(raw) else {
            result.refuse(Refusal::Invalid, raw);
            continue;
        };
        if seen.contains(&path) {
            continue;
        }
        seen.push(path.clone());
        if !is_known(&path) && !has_room(known, &result.added, &path) {
            result.refuse(Refusal::OverLimit, raw);
            continue;
        }
        if checks >= MAX_CHECKS_PER_CALL {
            result.refuse(Refusal::TooManyChecks, raw);
            continue;
        }
        checks += 1;
        match resolve(&path) {
            Err(reason) => result.refuse(reason, raw),
            Ok(canonical) if is_known(&canonical) => result.accept(canonical),
            Ok(canonical) if result.accepted.contains(&canonical) => {}
            Ok(canonical) if canonical != path && !has_room(known, &result.added, &canonical) => {
                result.refuse(Refusal::OverLimit, raw)
            }
            Ok(canonical) => {
                result.added.push(Artifact {
                    path: canonical.clone(),
                    kind: ArtifactKind::File,
                });
                result.accept(canonical);
            }
        }
    }
    result
}

/// Check one normalized path in the realm folder `dir`: authorized as
/// `read_file` would be, no symlink anywhere in it, and openable by the
/// preview. Any failure to authorize is [`Refusal::Outside`], so nothing
/// outside the conversation's folders is revealed.
fn check(
    scope: &ActionScope,
    dir: &Path,
    profile_id: &str,
    home: Option<&Path>,
    writes: &Writes,
    path: &str,
) -> Result<String, Refusal> {
    let (root, canonical) = scope
        .authorize_read(dir, profile_id, path)
        .map_err(|_| Refusal::Outside)?;
    // Canonicalizing hides a dangling symlink; without this it reads as "Not found".
    grants::reject_symlink_components(&canonical).map_err(|_| Refusal::Outside)?;
    let app_data = crate::realm::root_of(dir);
    crate::preview::check_previewable(&root, path, &canonical, app_data, home)
        .map_err(|rejection| Refusal::from_preview(&rejection))?;
    let written = writes.get(&canonical).ok_or(Refusal::NotWritten)?;
    if FileVersion::read(&canonical).as_ref() != Some(written) {
        return Err(Refusal::NotWritten);
    }
    Ok(canonical.display().to_string())
}

/// A reviewed bundle must still satisfy every file check used by show_files.
pub(crate) fn verified_outputs(
    dir: &Path,
    state: &ToolsState,
    profile: &str,
    conversation: i64,
    writes: &Writes,
) -> bool {
    let Ok(scope) = ActionScope::for_reading(dir, state, profile, conversation) else {
        return false;
    };
    let home = std::env::home_dir();
    writes.keys().all(|path| {
        path.to_str().is_some_and(|raw| {
            check(&scope, dir, profile, home.as_deref(), writes, raw)
                .is_ok_and(|canonical| canonical == raw)
        })
    })
}

/// Reserve one visible slot for a manifest and its resources. This is only
/// chip accounting. Authorization and final bundle validation are separate.
fn has_room(known: &[Artifact], added: &[Artifact], next: &str) -> bool {
    let paths = known
        .iter()
        .chain(added)
        .filter(|a| a.kind == ArtifactKind::File)
        .map(|a| Path::new(&a.path))
        .chain(std::iter::once(Path::new(next)));
    let manifests: std::collections::HashSet<_> = paths
        .clone()
        .filter(|p| p.file_name().and_then(|n| n.to_str()) == Some(crate::skills::SKILL_MD))
        .filter_map(Path::parent)
        .collect();
    let mut visible = std::collections::HashSet::new();
    for path in paths {
        let group = path
            .ancestors()
            .skip(2)
            .take(crate::skills::layout::MAX_SEGMENTS - 1)
            .find(|root| {
                manifests.contains(root)
                    && crate::skills::layout::ROOTS
                        .iter()
                        .any(|name| path.starts_with(root.join(name)))
            })
            .map(|root| root.join(crate::skills::SKILL_MD))
            .unwrap_or_else(|| path.to_owned());
        visible.insert(group);
        if visible.len() > MAX_PER_REPLY {
            return false;
        }
    }
    true
}

/// One `show_files` call, owned so it can run on a blocking thread.
pub(crate) struct Job {
    /// The realm folder (tools store, audit log).
    dir: PathBuf,
    profile_id: String,
    conversation_id: i64,
    arguments: String,
    /// The reply's artifacts so far.
    known: Vec<Artifact>,
    writes: Writes,
    /// The user's home folder (the sensitive deny-list).
    home: Option<PathBuf>,
}

/// What a call returns to the chat loop, which records `added` on the reply.
#[derive(Debug)]
pub(crate) struct Done {
    pub(crate) content: String,
    pub(crate) added: Vec<Artifact>,
}

impl Job {
    pub(crate) fn new(
        dir: &Path,
        profile_id: &str,
        conversation_id: i64,
        arguments: &str,
        known: &[Artifact],
        writes: &Writes,
    ) -> Self {
        Job {
            dir: dir.to_path_buf(),
            profile_id: profile_id.to_string(),
            conversation_id,
            arguments: arguments.to_string(),
            known: known.to_vec(),
            writes: writes.clone(),
            home: std::env::home_dir(),
        }
    }

    /// Parse, check, record and audit (blocking: it reads the disk).
    fn run(self, state: &ToolsState) -> Done {
        let unchanged = |content: String| Done {
            content,
            added: Vec::new(),
        };
        let paths = match parse_paths(&self.arguments) {
            Ok(paths) => paths,
            Err(message) => return unchanged(crate::chat::invalid_call(&message)),
        };
        let scope = match ActionScope::for_reading(
            &self.dir,
            state,
            &self.profile_id,
            self.conversation_id,
        ) {
            Ok(scope) => scope,
            Err(rejection) => return unchanged(crate::chat::invalid_call(&rejection.message)),
        };
        let result = show(&paths, &self.known, |path| {
            check(
                &scope,
                &self.dir,
                &self.profile_id,
                self.home.as_deref(),
                &self.writes,
                path,
            )
        });
        let _ = audit::append(
            &self.dir,
            &AuditEntry {
                ts: audit::timestamp_now_rfc3339(),
                event: "execute".into(),
                action: TOOL_NAME.into(),
                outcome: if result.accepted.is_empty() {
                    "rejected"
                } else {
                    "ok"
                }
                .into(),
                grant_id: None,
                profile_id: Some(self.profile_id.clone()),
                detail: Some(format!(
                    "conversation {}: {} shown, {} refused",
                    self.conversation_id,
                    result.accepted.len(),
                    result.refused.len()
                )),
            },
        );
        Done {
            content: result.result_for_model(),
            added: result.added,
        }
    }
}

fn checked(result: tauri::Result<Done>) -> Done {
    if let Ok(done) = result {
        return done;
    }
    Done {
        content: serde_json::json!({
            "ok": false,
            "error": "io",
            "message": "the files could not be checked",
        })
        .to_string(),
        added: Vec::new(),
    }
}

/// [`Job::run`] against the running app's tools state, off the async
/// runtime.
pub(crate) async fn run_model_show(app: &tauri::AppHandle, job: Job) -> Done {
    use tauri::Manager as _;
    let app = app.clone();
    checked(tauri::async_runtime::spawn_blocking(move || job.run(&app.state::<ToolsState>())).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ToolAction;
    use crate::tools::grants::GrantsStore;
    use std::fs;
    use std::path::MAIN_SEPARATOR as SEP;
    use std::slice::from_ref;

    const NAN: &str = "nan";

    /// Canonical tempdir layout: `home/app-data` (the realm folder: tools
    /// store, audit log, protected), `home/proj` and `home/other` (folder
    /// grants `g0` and `g1`), `home/loose` (inside home, in no folder
    /// grant), `outside/` and `tmp/` (the session temp folders).
    struct Layout {
        _guard: tempfile::TempDir,
        realm: PathBuf,
        home: PathBuf,
        proj: PathBuf,
        other: PathBuf,
        outside: PathBuf,
        tmp: PathBuf,
    }

    fn layout() -> Layout {
        let guard = tempfile::tempdir().expect("tempdir");
        let base = fs::canonicalize(guard.path()).expect("canon");
        let home = base.join("home");
        let l = Layout {
            realm: home.join("app-data"),
            proj: home.join("proj"),
            other: home.join("other"),
            outside: base.join("outside"),
            tmp: base.join("tmp"),
            home,
            _guard: guard,
        };
        for dir in [
            &l.realm,
            &l.proj,
            &l.other,
            &l.outside,
            &l.tmp,
            &l.home.join("loose"),
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        l
    }

    fn folders(l: &Layout) -> GrantsStore {
        let mut store = grants::default_store();
        for (i, root) in [&l.proj, &l.other].into_iter().enumerate() {
            store
                .add_grant(format!("g{i}"), NAN, root.clone(), "t".into())
                .expect("grant");
        }
        store
    }

    fn state(l: &Layout) -> ToolsState {
        ToolsState {
            scratch_base: l.tmp.clone(),
            ..ToolsState::default()
        }
    }

    fn file(path: &Path) -> String {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir");
        }
        fs::write(path, "x").expect("write");
        path.display().to_string()
    }

    fn args(paths: &[&str]) -> String {
        serde_json::json!({ "paths": paths }).to_string()
    }

    fn work_path(name: &str) -> String {
        std::env::temp_dir()
            .join("w")
            .join(name)
            .display()
            .to_string()
    }

    fn chip(path: &str) -> Artifact {
        Artifact {
            path: path.to_string(),
            kind: ArtifactKind::File,
        }
    }

    #[test]
    fn manifest_and_resources_share_one_slot_before_the_chip_limit() {
        let known = vec![
            chip(&work_path(&format!("report{SEP}references{SEP}a.md"))),
            chip(&work_path(&format!("report{SEP}scripts{SEP}b.py"))),
            chip(&work_path(&format!("report{SEP}assets{SEP}c.csv"))),
        ];
        let paths = vec![
            work_path(&format!("report{SEP}SKILL.md")),
            work_path("extra.txt"),
        ];
        let result = show(&paths, &known, |path| Ok(path.into()));
        assert_eq!(result.accepted, paths);
        let all: Vec<_> = known
            .iter()
            .map(|a| a.path.clone())
            .chain(paths.clone())
            .collect();
        let same_call = show(&all, &[], |path| Ok(path.into()));
        assert_eq!(same_call.accepted, all);
        let unrelated = show(
            &[work_path(&format!("other{SEP}SKILL.md"))],
            &known,
            |path| Ok(path.into()),
        );
        assert!(unrelated.accepted.is_empty());
    }

    fn fixture_writes(paths: &[String]) -> Writes {
        paths
            .iter()
            .flat_map(|path| super::super::written_file(Path::new(path)))
            .collect()
    }

    /// One tool call in conversation `conv`, as the chat loop runs it.
    fn call(
        l: &Layout,
        state: &ToolsState,
        conv: i64,
        arguments: &str,
        known: &[Artifact],
        command_outputs: &[String],
    ) -> Done {
        let mut job = Job::new(
            &l.realm,
            NAN,
            conv,
            arguments,
            known,
            &fixture_writes(command_outputs),
        );
        job.home = Some(l.home.clone());
        job.run(state)
    }

    /// [`show`] with the real checks, against `store` with no folder
    /// selection (every grant applies).
    fn run(
        l: &Layout,
        store: &GrantsStore,
        paths: &[&str],
        known: &[Artifact],
        command_outputs: &[String],
    ) -> Shown {
        run_with_writes(l, store, paths, known, &fixture_writes(command_outputs))
    }

    fn run_with_writes(
        l: &Layout,
        store: &GrantsStore,
        paths: &[&str],
        known: &[Artifact],
        writes: &Writes,
    ) -> Shown {
        grants::save(&l.realm, store).expect("save");
        let state = state(l);
        let scope = ActionScope::for_reading(&l.realm, &state, NAN, 7).expect("scope");
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        show(&paths, known, |path| {
            check(&scope, &l.realm, NAN, Some(&l.home), writes, path)
        })
    }

    /// Whether `read_file` may read `path` in conversation `conv`.
    fn read_file_reaches(l: &Layout, state: &ToolsState, conv: i64, path: &str) -> bool {
        let action = ToolAction::ReadFile {
            path: path.to_string(),
        };
        crate::tools::propose(&l.realm, state, NAN, Some(conv), &action).is_ok()
    }

    #[test]
    fn fourth_write_reaches_the_stored_reply_for_auto_open()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::chat_store;
        let l = layout();
        let conn = chat_store::open_db(&l.realm)?;
        let conv = chat_store::insert_conversation(&conn, NAN, "t")?;
        let row = chat_store::insert_in_progress_assistant(&conn, conv, None)?;
        let mut artifacts = Vec::new();
        for name in ["measure.js", "debug.html", "build.sh", "report.md"] {
            let outcome = Ok(crate::tools::ToolOutcome {
                produced: vec![l.proj.join(name).display().to_string()],
                ..Default::default()
            });
            let files = crate::chat::file_artifacts("write_file", &outcome);
            if crate::chat::merge_artifacts(&mut artifacts, files) {
                chat_store::set_message_artifacts(&conn, row, &artifacts)?;
            }
        }
        let rows = chat_store::list_messages(&conn, conv)?;
        assert_eq!(rows[0].artifacts.len(), 4);
        let report = l.proj.join("report.md").display().to_string();
        assert_eq!(rows[0].artifacts.last(), Some(&chip(&report)));
        let retry = show(from_ref(&report), &artifacts, |p| Ok(p.to_string()));
        assert_eq!(retry.refused, vec![(Refusal::OverLimit, report)]);
        Ok(())
    }

    #[cfg(unix)]
    fn execute_action(l: &Layout, action: ToolAction) -> Result<crate::tools::ToolOutcome, String> {
        let mut store = folders(l);
        store.set_run_command_enabled(true);
        grants::save(&l.realm, &store)?;
        let state = state(l);
        let proposal = crate::tools::propose(&l.realm, &state, NAN, Some(7), &action)
            .map_err(|e| e.message)?;
        crate::tools::execute(&l.realm, &state, &proposal.id).map_err(|e| e.message)
    }

    #[cfg(unix)]
    fn command(l: &Layout, cmd: &str) -> Result<crate::tools::ToolOutcome, String> {
        let outcome = execute_action(
            l,
            ToolAction::RunCommand {
                cmd: cmd.into(),
                cwd_in_grant: l.proj.display().to_string(),
            },
        )?;
        assert_eq!(outcome.exit_code, Some(0));
        Ok(outcome)
    }

    #[cfg(unix)]
    fn mark_recent(path: &str) -> Result<(), String> {
        use std::time::{Duration, SystemTime};
        // Keep the timestamp inside the freshness window across second boundaries.
        fs::File::options()
            .write(true)
            .open(path)
            .and_then(|f| f.set_modified(SystemTime::now() + Duration::from_secs(30)))
            .map_err(|e| e.to_string())
    }

    #[cfg(unix)]
    #[test]
    fn read_only_command_cannot_claim_a_recent_file_but_a_write_can() -> Result<(), String> {
        let l = layout();
        let path = file(&l.proj.join("recent.md"));
        mark_recent(&path)?;
        let read = command(&l, "ls recent.md")?;
        let result = run_with_writes(&l, &folders(&l), &[&path], &[], &read.writes);
        assert_eq!(result.refused, vec![(Refusal::NotWritten, path.clone())]);
        assert!(read.produced.is_empty());
        let write = command(&l, "echo updated > recent.md")?;
        assert_eq!(write.produced, from_ref(&path));
        let result = run_with_writes(&l, &folders(&l), &[&path], &[], &write.writes);
        assert_eq!(result.added, vec![chip(&path)]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn move_over_command_output_revokes_show_even_on_retry() -> Result<(), String> {
        let l = layout();
        let from = file(&l.other.join("existing.md"));
        let path = l.proj.join("temporary.md").display().to_string();
        // Match size and mtime so replacing the output must change its identity.
        mark_recent(&from)?;
        let write = command(
            &l,
            "printf x > temporary.md && touch -r ../other/existing.md temporary.md",
        )?;
        assert_eq!(write.produced, from_ref(&path));
        let show_path =
            |known: &[Artifact]| run_with_writes(&l, &folders(&l), &[&path], known, &write.writes);
        let shown = show_path(&[]).added;
        assert_eq!(shown, vec![chip(&path)]);
        execute_action(
            &l,
            ToolAction::MovePath {
                from,
                to: path.clone(),
                overwrite: true,
            },
        )?;
        for known in [&[][..], shown.as_slice()] {
            let result = show_path(known);
            assert_eq!(result.refused, vec![(Refusal::NotWritten, path.clone())]);
            assert!(result.accepted.is_empty());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn renaming_an_existing_file_in_a_command_is_not_a_write() -> Result<(), String> {
        let l = layout();
        file(&l.proj.join("existing.md"));
        let moved = command(&l, "mv existing.md renamed.md")?;
        assert!(moved.produced.is_empty());
        // A hidden source is outside the scan, so its mtime must predate the tolerance.
        fs::File::create(l.proj.join(".cached.md"))
            .and_then(|f| f.set_modified(std::time::SystemTime::UNIX_EPOCH))
            .map_err(|e| e.to_string())?;
        let moved = command(&l, "mv .cached.md visible.md")?;
        assert!(moved.produced.is_empty());
        Ok(())
    }

    #[test]
    fn reply_shows_only_the_first_three_distinct_writes_across_calls() {
        let mut artifacts = Vec::new();
        for name in ["a", "a", "b", "c", "d", "e"] {
            let outcome = Ok(crate::tools::ToolOutcome {
                produced: vec![format!("/w/{name}.md")],
                ..Default::default()
            });
            let files = crate::chat::file_artifacts("write_file", &outcome);
            crate::chat::merge_artifacts(&mut artifacts, files);
        }
        assert_eq!(
            chips(&artifacts).cloned().collect::<Vec<_>>(),
            vec![chip("/w/a.md"), chip("/w/b.md"), chip("/w/c.md")]
        );
    }

    #[test]
    fn direct_writes_and_selected_outputs_share_three_places_without_limiting_media() {
        let image = Artifact {
            path: work_path("image.png"),
            kind: ArtifactKind::Image,
        };
        let video = Artifact {
            path: "project".into(),
            kind: ArtifactKind::Video,
        };
        let file_chip = |name| chip(&work_path(name));
        let mut known = vec![image.clone(), file_chip("a"), file_chip("b")];
        let outputs = [work_path("c"), work_path("d")];
        let result = show(&outputs, &known, |path| Ok(path.to_string()));
        assert_eq!(result.accepted, vec![work_path("c")]);
        assert_eq!(result.refused, vec![(Refusal::OverLimit, work_path("d"))]);
        assert!(crate::chat::merge_artifacts(&mut known, result.added));
        assert!(crate::chat::merge_artifacts(
            &mut known,
            vec![file_chip("e"), video.clone()]
        ));
        assert_eq!(
            known,
            vec![
                image,
                file_chip("a"),
                file_chip("b"),
                file_chip("c"),
                file_chip("e"),
                video
            ]
        );
    }

    #[test]
    fn readable_file_without_a_write_this_turn_is_refused() {
        let l = layout();
        let path = file(&l.proj.join("existing.md"));
        let result = run(&l, &folders(&l), &[&path], &[], &[]);
        assert!(result.added.is_empty());
        assert!(result.accepted.is_empty());
        assert!(result.result_for_model().contains("Not written this turn"));
    }

    #[test]
    fn retry_rechecks_a_deleted_file_even_when_the_reply_is_full() -> std::io::Result<()> {
        let l = layout();
        let store = folders(&l);
        let path = file(&l.proj.join("café Δ.txt"));
        let known = [chip(&path), chip("/w/b"), chip("/w/c")];
        let writes = fixture_writes(from_ref(&path));
        let retry = || run_with_writes(&l, &store, &[&path], &known, &writes);
        assert_eq!(retry().accepted, vec![path.clone()]);
        fs::remove_file(&path)?;
        let deleted = retry();
        assert!(deleted.accepted.is_empty());
        assert_eq!(deleted.refused, vec![(Refusal::NotFound, path)]);
        Ok(())
    }

    #[test]
    fn valid_files_are_recorded_as_file_chips_and_persisted_with_the_reply() {
        let l = layout();
        grants::save(&l.realm, &folders(&l)).expect("save");
        let report = file(&l.proj.join("probando desktop/report.md"));
        let notes = file(&l.other.join("notes.txt"));
        let state = state(&l);
        let conn = crate::chat_store::open_db(&l.realm).expect("db");
        let conv = crate::chat_store::insert_conversation(&conn, NAN, "t").expect("conv");
        let row =
            crate::chat_store::insert_in_progress_assistant(&conn, conv, Some("m")).expect("row");
        let mut artifacts: Vec<Artifact> = Vec::new();
        let done = call(
            &l,
            &state,
            conv,
            &args(&[&report, &notes]),
            &artifacts,
            &[report.clone(), notes.clone()],
        );
        assert_eq!(done.content, "Shown: 2 file(s).");
        assert_eq!(done.added, vec![chip(&report), chip(&notes)]);
        // The chat loop's own merge-and-persist path.
        assert!(crate::chat::merge_artifacts(&mut artifacts, done.added));
        crate::chat_store::set_message_artifacts(&conn, row, &artifacts).expect("persist");
        let rows = crate::chat_store::list_messages(&conn, conv).expect("list");
        assert_eq!(rows[0].artifacts, vec![chip(&report), chip(&notes)]);
        let audit = fs::read_to_string(l.realm.join(audit::AUDIT_FILE)).expect("audit");
        assert!(audit.contains(TOOL_NAME), "{audit}");
    }

    #[test]
    fn invalid_paths_are_refused_with_their_reason_and_never_recorded() {
        let l = layout();
        let store = folders(&l);
        let good = file(&l.proj.join("ok.md"));
        let outside = file(&l.outside.join("o.md"));
        let outside_missing = l.outside.join("nothing.md").display().to_string();
        let protected = file(&l.realm.join("tools-extra.json"));
        let missing = l.proj.join("missing.md").display().to_string();
        let folder = l.proj.display().to_string();
        let traversal = format!("{folder}{SEP}..{SEP}proj{SEP}ok.md");
        let overlong = work_path(&"a".repeat(MAX_PATH_BYTES));
        assert!(grants::has_parent_component(Path::new(&traversal)));
        assert!(Path::new(&overlong).is_absolute());
        let result = run(
            &l,
            &store,
            &[
                &good,
                &missing,
                &folder,
                &outside,
                &outside_missing,
                &protected,
                "proj/ok.md",
                &traversal,
                &overlong,
            ],
            &[],
            from_ref(&good),
        );
        assert_eq!(result.added, vec![chip(&good)]);
        assert_eq!(
            result.refused,
            vec![
                (Refusal::NotFound, missing.clone()),
                (Refusal::NotAFile, folder.clone()),
                (Refusal::Outside, outside.clone()),
                (Refusal::Outside, outside_missing.clone()),
                (Refusal::Outside, protected.clone()),
                (Refusal::Invalid, "proj/ok.md".to_string()),
                (Refusal::Invalid, traversal.clone()),
                (Refusal::Invalid, overlong.clone()),
            ]
        );
        let text = result.result_for_model();
        assert!(text.starts_with("Shown: 1 file(s)."), "{text}");
        assert!(text.contains(&format!("Not found: {missing}")), "{text}");
        assert!(text.contains(&format!("Not a file: {folder}")), "{text}");
        assert!(
            text.contains(&format!(
                "Outside the working folders: {outside}, {outside_missing}, {protected}"
            )),
            "{text}"
        );
        assert!(text.contains("proj/ok.md"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_leaving_the_folder_answers_the_same_whether_its_target_exists() {
        let l = layout();
        let store = folders(&l);
        let target = l.outside.join("target");
        std::os::unix::fs::symlink(&target, l.proj.join("link")).expect("link");
        let through = l.proj.join("link/child.md").display().to_string();
        // Dangling link: the target does not exist.
        let dangling = run(&l, &store, &[&through], &[], &[]);
        // The target folder exists, the file in it does not.
        fs::create_dir_all(&target).expect("mkdir");
        let empty_target = run(&l, &store, &[&through], &[], &[]);
        // Both exist.
        file(&target.join("child.md"));
        let full_target = run(&l, &store, &[&through], &[], &[]);
        for result in [dangling, empty_target, full_target] {
            assert!(result.added.is_empty());
            assert_eq!(result.refused, vec![(Refusal::Outside, through.clone())]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_and_the_deny_list_are_refused_even_where_read_file_reaches() {
        let l = layout();
        grants::save(&l.realm, &folders(&l)).expect("save");
        let state = state(&l);
        let real = file(&l.proj.join("sub/real.md"));
        let leaf = l.proj.join("leaf.md");
        std::os::unix::fs::symlink(&real, &leaf).expect("link");
        std::os::unix::fs::symlink(l.proj.join("sub"), l.proj.join("alias")).expect("link");
        let through_dir = l.proj.join("alias/real.md").display().to_string();
        let key = file(&l.proj.join("server.pem"));
        let leaf = leaf.display().to_string();
        for path in [&leaf, &through_dir, &key] {
            assert!(read_file_reaches(&l, &state, 1, path), "{path}");
            let done = call(&l, &state, 1, &args(&[path]), &[], from_ref(path));
            assert!(done.added.is_empty(), "{path}");
            assert!(
                done.content.contains("Outside the working folders"),
                "{path}: {}",
                done.content
            );
        }
        // The file itself, by its real path, is shown.
        let done = call(&l, &state, 1, &args(&[&real]), &[], from_ref(&real));
        assert_eq!(done.added, vec![chip(&real)]);
    }

    #[test]
    fn show_files_reaches_exactly_what_read_file_reaches_in_each_conversation() {
        let l = layout();
        grants::save(&l.realm, &folders(&l)).expect("save");
        let state = state(&l);
        // Conversations 1 and 2 selected no folder: each works in its own
        // session temp folder. Conversation 3 selected `g0` only.
        state.set_conversation_scope(1, Some(Vec::new()));
        state.set_conversation_scope(2, Some(Vec::new()));
        state.set_conversation_scope(3, Some(vec!["g0".into()]));
        for conv in [1, 2] {
            ActionScope::for_reading(&l.realm, &state, NAN, conv).expect("scratch");
        }
        let scratch_of = |conv: i64| fs::canonicalize(state.scratch_dir(conv)).expect("scratch");
        let in_one = file(&scratch_of(1).join("draft.md"));
        let in_two = file(&scratch_of(2).join("draft.md"));
        let in_proj = file(&l.proj.join("a.md"));
        let in_other = file(&l.other.join("b.md"));
        // The preview's session grant covers every conversation's folder;
        // show_files must not.
        let session = crate::tools::session_read_grant(&state, NAN).expect("session");
        assert!(grants::is_under(
            &session.canonical_path,
            Path::new(&in_two)
        ));
        let cases = [
            (1, &in_one, true),
            (1, &in_two, false),
            (2, &in_two, true),
            (2, &in_one, false),
            (3, &in_proj, true),
            (3, &in_other, false),
            (3, &in_one, false),
        ];
        for (conv, path, expected) in cases {
            assert_eq!(
                read_file_reaches(&l, &state, conv, path),
                expected,
                "{conv} {path}"
            );
            let done = call(&l, &state, conv, &args(&[path]), &[], from_ref(path));
            assert_eq!(
                !done.added.is_empty(),
                expected,
                "{conv} {path}: {}",
                done.content
            );
            if !expected {
                assert!(
                    done.content.contains("Outside the working folders"),
                    "{}",
                    done.content
                );
            }
        }
    }

    #[test]
    fn showing_a_file_never_asks_even_at_the_ask_level() {
        let l = layout();
        grants::save(&l.realm, &folders(&l)).expect("save");
        crate::permissions::save_level(&l.realm, crate::permissions::PermissionLevel::Ask)
            .expect("level");
        let state = state(&l);
        let report = file(&l.proj.join("report.md"));
        let done = call(&l, &state, 7, &args(&[&report]), &[], from_ref(&report));
        assert_eq!(done.added, vec![chip(&report)]);
        let audit = fs::read_to_string(l.realm.join(audit::AUDIT_FILE)).expect("audit");
        assert!(!audit.contains("\"propose\""), "{audit}");
        assert!(!audit.contains("\"approve"), "{audit}");
    }

    #[test]
    fn computer_wide_access_allows_a_file_outside_the_folders() {
        let l = layout();
        let loose = file(&l.home.join("loose/a.md"));
        let mut store = folders(&l);
        assert_eq!(
            run(&l, &store, &[&loose], &[], from_ref(&loose)).refused,
            vec![(Refusal::Outside, loose.clone())]
        );
        store.add_computer_wide_grant("cw".into(), NAN, l.home.clone(), "t".into());
        assert_eq!(
            run(&l, &store, &[&loose], &[], from_ref(&loose)).added,
            vec![chip(&loose)]
        );
        let protected = file(&l.realm.join("tools-extra.json"));
        assert_eq!(
            run(&l, &store, &[&protected], &[], &[]).refused,
            vec![(Refusal::Outside, protected.clone())],
            "the app's own data stays off limits"
        );
    }

    #[test]
    fn a_file_is_recorded_once_within_a_call_across_calls_and_after_write_file() {
        let l = layout();
        let store = folders(&l);
        let a = file(&l.proj.join("a.md"));
        let b = file(&l.proj.join("b.md"));
        let written = file(&l.proj.join("written.md"));
        let dotted = format!("{}/./a.md", l.proj.display());
        let slashed = format!("{a}/");
        // Within one call, whatever the spelling.
        let mut known = vec![chip(&written)];
        let first = run(
            &l,
            &store,
            &[&a, &dotted, &slashed, &a, &written],
            &known,
            &[a.clone(), written.clone()],
        );
        assert_eq!(
            first.added,
            vec![chip(&a)],
            "write_file already recorded `written`"
        );
        assert_eq!(first.accepted, vec![a.clone(), written.clone()]);
        assert!(crate::chat::merge_artifacts(&mut known, first.added));
        // Across calls of the same reply.
        let second = run(&l, &store, &[&a, &b], &known, &[a.clone(), b.clone()]);
        assert_eq!(second.added, vec![chip(&b)]);
        assert!(crate::chat::merge_artifacts(&mut known, second.added));
        assert_eq!(known, vec![chip(&written), chip(&a), chip(&b)]);
        assert_eq!(chips(&known).count(), MAX_PER_REPLY);
    }

    #[test]
    fn paths_past_the_replys_room_are_refused_without_touching_the_disk() {
        let paths: Vec<String> = (0..20).map(|i| work_path(&format!("f{i}.md"))).collect();
        let existing = work_path("known.md");
        let dotted = work_path(&format!(".{SEP}f0.md{SEP}"));
        let mut with_repeats = vec![paths[0].clone(), dotted, existing.clone()];
        with_repeats.extend(paths.iter().cloned());
        let mut known = vec![chip(&existing)];
        let mut resolved: Vec<String> = Vec::new();
        let result = show(&with_repeats, &known, |path| {
            resolved.push(path.to_string());
            Ok(path.to_string())
        });
        assert_eq!(
            resolved,
            [paths[0].clone(), existing.clone(), paths[1].clone()]
        );
        assert_eq!(result.added.len(), 2);
        assert!(result.accepted.contains(&existing));
        assert_eq!(result.refused.len(), 18);
        assert!(
            result
                .refused
                .iter()
                .all(|(reason, _)| *reason == Refusal::OverLimit)
        );
        let text = result.result_for_model();
        assert!(
            text.contains(&format!(
                "Limit of 3 per reply reached, not shown: {}, {}",
                paths[2], paths[3]
            )),
            "{text}"
        );
        // A later call of the same reply stays capped.
        assert!(crate::chat::merge_artifacts(&mut known, result.added));
        let later = show(&paths[19..], &known, |path| {
            resolved.push(path.to_string());
            Ok(path.to_string())
        });
        assert!(later.added.is_empty());
        assert_eq!(resolved.len(), 3);
        assert_eq!(later.refused, vec![(Refusal::OverLimit, paths[19].clone())]);
    }

    #[test]
    fn a_path_that_cannot_be_shown_does_not_use_a_place() {
        let paths = ["gone.md", "key.pem", "a.md", "b.md", "c.md", "d.md"].map(work_path);
        let result = show(&paths, &[], |path| match path {
            p if p == paths[0] => Err(Refusal::NotFound),
            p if p == paths[1] => Err(Refusal::Outside),
            _ => Ok(path.to_string()),
        });
        assert_eq!(
            result.added,
            ["a.md", "b.md", "c.md"].map(|name| chip(&work_path(name)))
        );
        assert_eq!(
            result.refused,
            vec![
                (Refusal::NotFound, work_path("gone.md")),
                (Refusal::Outside, work_path("key.pem")),
                (Refusal::OverLimit, work_path("d.md")),
            ]
        );
    }

    #[test]
    fn one_call_checks_at_most_twenty_paths_on_disk() -> serde_json::Result<()> {
        let paths: Vec<String> = (0..30)
            .map(|i| work_path(&format!("missing{i}.md")))
            .collect();
        let mut resolved = 0;
        let result = show(&paths, &[], |_| {
            resolved += 1;
            Err(Refusal::NotFound)
        });
        assert_eq!(resolved, MAX_CHECKS_PER_CALL);
        assert!(result.added.is_empty());
        let unchecked: Vec<&(Refusal, String)> = result
            .refused
            .iter()
            .filter(|(reason, _)| *reason == Refusal::TooManyChecks)
            .collect();
        assert_eq!(unchecked.len(), 10);
        let result: serde_json::Value = serde_json::from_str(&result.result_for_model())?;
        let message = result["message"].as_str().unwrap_or_default();
        assert!(
            message.contains(&format!(
                "Only 20 paths are checked per call, not checked: {}",
                paths[20]
            )),
            "{message}"
        );
        Ok(())
    }

    #[test]
    fn a_call_with_no_valid_path_fails_softly_with_the_reasons() {
        let l = layout();
        let missing = l.proj.join("missing.md").display().to_string();
        let result = run(&l, &folders(&l), &[&missing, "rel.md"], &[], &[]);
        assert!(result.added.is_empty());
        let content = result.result_for_model();
        let value: serde_json::Value = serde_json::from_str(&content).expect("json");
        assert_eq!(value["ok"], false);
        let message = value["message"].as_str().unwrap_or_default();
        assert!(
            message.contains(&format!("Not found: {missing}")),
            "{message}"
        );
        assert!(message.contains("rel.md"), "{message}");
        assert_eq!(
            crate::telemetry::tool_outcome_from_result(&content),
            crate::telemetry::ToolOutcome::Error
        );
    }

    #[test]
    fn malformed_arguments_are_an_invalid_call() {
        let l = layout();
        grants::save(&l.realm, &folders(&l)).expect("save");
        let state = state(&l);
        let too_many: Vec<String> = (0..=MAX_PATHS_PER_CALL)
            .map(|i| format!("/w/{i}.md"))
            .collect();
        let too_many = serde_json::json!({ "paths": too_many }).to_string();
        for arguments in [
            "",
            "{}",
            r#"{"paths":"/a.md"}"#,
            r#"{"paths":[],"x":1}"#,
            too_many.as_str(),
        ] {
            let done = call(&l, &state, 7, arguments, &[], &[]);
            assert!(done.added.is_empty());
            assert!(
                done.content.contains("invalid_call"),
                "{arguments}: {}",
                done.content
            );
        }
    }

    #[test]
    fn a_failed_check_reports_an_io_error() {
        let done = checked(Err(std::io::Error::other("disk check failed").into()));
        assert!(done.added.is_empty());
        let value: serde_json::Value = serde_json::from_str(&done.content).expect("json");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "io");
    }

    #[test]
    fn the_tool_and_its_guidance_ride_only_with_a_workspace() {
        use super::super::share_artifact::ShareOffer;
        let offered = |defs: Vec<serde_json::Value>| {
            defs.iter()
                .any(|d| d["function"]["name"].as_str() == Some(TOOL_NAME))
        };
        let ws = super::super::Workspace {
            roots: vec![PathBuf::from("/Users/me/Proyecto")],
            computer_wide: false,
            run_command: false,
            scratch: None,
        };
        assert!(offered(crate::chat::tool_definitions(Some(&ws))));
        assert!(crate::chat::system_prompt(Some(&ws)).contains(GUIDANCE));
        assert!(!offered(crate::chat::tool_definitions(None)));
        // Sharing is offered without a workspace too: nothing points to show_files there.
        let bare = crate::chat::with_share_guidance(
            crate::chat::compose_messages(None, None, vec![]),
            ShareOffer::On,
        );
        let bare = bare[0]["content"].as_str().unwrap_or_default();
        assert!(!bare.contains(TOOL_NAME), "{bare}");
        assert_eq!(crate::telemetry::tool_name(TOOL_NAME), TOOL_NAME);
    }
}
