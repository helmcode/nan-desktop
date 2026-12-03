//! Folder grants for the desktop tools subsystem (T8 / spec S7).
//!
//! A grant is a user-approved folder the agent may operate on. Grants are
//! per profile, stored in `tools.json` under the app data dir, and are the
//! ONLY roots from which a tool action may read or write. Every path used
//! by an action is canonicalized (symlinks resolved) and verified to sit
//! component-wise under a granted root; lexical `..` components are
//! rejected before any I/O.
//!
//! Security invariants (enforced here, never in the renderer):
//! - grants are created only through explicit user action (native folder
//!   picker or a typed absolute path) — never inferred from chat context;
//! - the stored path is the canonical path, so a later symlink swap of any
//!   ancestor makes re-canonicalization disagree and the action fails
//!   closed (`verify_stable` / `verify_writable`);
//! - `tools_allow_run_command` defaults to TRUE since round 2 (S15: the
//!   tool is promoted; per-action approval still applies) and lives in the
//!   same store so the Rust core, not the renderer, owns the switch. Stores
//!   written before the promotion are migrated ON exactly once
//!   (`run_command_promoted`); a later explicit OFF is respected;
//! - every grant carries an approval mode (S13): `ask` (default, every
//!   action is approved one by one) or `allow` (covered actions run without
//!   a prompt). Switching a grant to `allow` requires a NATIVE confirmation
//!   in the command layer. The computer-wide grant carries the same two
//!   modes (R22); it can never loosen a folder grant's `ask` (see
//!   [`GrantsStore::governing_mode`]), and the sensitive-path deny-list and
//!   the protected app data dir are refused under every mode.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Rejection;

/// Name of the tools settings file under the app data dir.
pub const STORE_FILE: &str = "tools.json";
/// Store schema version. A mismatch refuses to load (fail closed).
pub const STORE_VERSION: u32 = 1;

/// How wide a grant is. `Folder` is the normal, user-picked private folder.
/// `ComputerWide` roots the grant at `$HOME` ("the whole computer" in the
/// UI): it is only ever created by `tools_grant_computer_wide` after the user
/// confirmed a NATIVE warning dialog. It carries an [`ApprovalMode`] like a
/// folder grant (R22): `ask` approves every action natively, `allow` runs
/// covered actions without a prompt except inside folders that ask (see
/// [`GrantsStore::governing_mode`]). The app data dir stays protected under
/// both scopes (see [`is_protected`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantScope {
    #[default]
    Folder,
    ComputerWide,
}

/// Per-grant approval mode (S13). `Ask` (the default, and what every grant
/// written before modes existed loads as) approves each action one by one;
/// `Allow` runs covered actions without a prompt. The same two modes apply
/// to the computer-wide grant (R22), under the precedence rule of
/// [`GrantsStore::governing_mode`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    #[default]
    Ask,
    Allow,
}

impl ApprovalMode {
    /// Parse the IPC string form (`"ask"` / `"allow"`); anything else is
    /// rejected (never silently mapped to a permissive mode).
    pub fn parse(raw: &str) -> Result<ApprovalMode, Rejection> {
        match raw.trim() {
            "ask" => Ok(ApprovalMode::Ask),
            "allow" => Ok(ApprovalMode::Allow),
            other => Err(Rejection::new(
                "protocol",
                format!("unknown approval mode {other:?} (expected ask or allow)"),
            )),
        }
    }
}

/// Which browser the assistant drives: the in-app window (`in_app`, the
/// default) or the user's Chrome through the NaN browser extension
/// (`extension`). Per account, like the rest of this store.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserBackendKind {
    #[default]
    InApp,
    Extension,
}

impl BrowserBackendKind {
    /// The wire name (the one `Serialize` writes).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InApp => "in_app",
            Self::Extension => "extension",
        }
    }
}

impl<'de> Deserialize<'de> for BrowserBackendKind {
    /// Tolerant: anything but `"extension"` (say, a value a newer version
    /// wrote) loads as `in_app`, which gives the assistant nothing the user
    /// did not have, instead of failing the whole store closed.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = serde_json::Value::deserialize(deserializer)?;
        Ok(if raw.as_str() == Some("extension") {
            Self::Extension
        } else {
            Self::InApp
        })
    }
}

/// One approved folder grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    /// Canonical (symlink-resolved) folder path at grant time.
    pub canonical_path: PathBuf,
    /// RFC 3339 UTC timestamp.
    pub granted_at: String,
    pub profile_id: String,
    /// Grant breadth. Files written before scopes existed have no field and
    /// load as `Folder` (no schema bump needed).
    #[serde(default)]
    pub scope: GrantScope,
    /// Approval mode (S13). Grants written before modes existed have no
    /// field and load as `Ask` (no schema bump needed).
    #[serde(default)]
    pub mode: ApprovalMode,
}

fn default_true() -> bool {
    true
}

/// On-disk tools settings: folder grants plus the `run_command` switch
/// (default ON since round 2, spec S15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantsStore {
    pub version: u32,
    #[serde(default = "default_true")]
    pub tools_allow_run_command: bool,
    /// One-shot migration marker: stores written while run_command was
    /// OFF-by-default carry an implicit `false`; they are switched ON once
    /// on load and marked, so a later explicit OFF sticks.
    #[serde(default)]
    pub run_command_promoted: bool,
    /// In-app browser permission mode (default `allow` since 0.2.16, see
    /// [`GrantsStore::browser_mode_promoted`]). `Ask`: the browser
    /// asks once per new public site and conversation, and after the
    /// assistant browsed, commands and file changes ask until the user's
    /// next message even in folders that allow. `Allow`: public sites run
    /// without the site card and that post-browsing guard is off. What
    /// always asks (local-network sites, sign-in and payment submits) and
    /// what is never typed (passwords, codes, cards) does not depend on it.
    #[serde(default)]
    pub browser_mode: ApprovalMode,
    /// One-shot migration marker (0.2.16): the browser default became
    /// `allow` because early testers found the per-site cards tiring and
    /// prefer to opt in to asking. Stores written before carry no marker and
    /// are switched to `allow` once on load; a later explicit `ask` sticks.
    #[serde(default)]
    pub browser_mode_promoted: bool,
    /// Legacy (<= 0.2.14) switch (`browser_guard: false` was "do not ask
    /// after browsing"). Accepted on read and dropped by [`parse_store`]:
    /// the 0.2.16 promotion to `allow` covers both of its values. Never
    /// written again.
    #[serde(default, rename = "browser_guard", skip_serializing)]
    pub legacy_browser_guard: Option<bool>,
    /// Which browser the assistant drives. Stores written before the
    /// setting existed have no field and load as `in_app` (no schema bump).
    #[serde(default)]
    pub browser_backend: BrowserBackendKind,
    #[serde(default)]
    pub grants: Vec<Grant>,
}

pub fn default_store() -> GrantsStore {
    GrantsStore {
        version: STORE_VERSION,
        tools_allow_run_command: true,
        run_command_promoted: true,
        browser_mode: ApprovalMode::Allow,
        browser_mode_promoted: true,
        legacy_browser_guard: None,
        browser_backend: BrowserBackendKind::InApp,
        grants: Vec::new(),
    }
}

/// Parse a stored file. Unknown schema versions and corrupt JSON fail
/// closed instead of being silently re-seeded. Pre-round-2 stores get the
/// one-shot run_command promotion (see [`GrantsStore::run_command_promoted`]).
pub fn parse_store(raw: &str) -> Result<GrantsStore, String> {
    let mut store: GrantsStore =
        serde_json::from_str(raw).map_err(|err| format!("corrupt {STORE_FILE}: {err}"))?;
    if store.version != STORE_VERSION {
        return Err(format!(
            "unsupported {STORE_FILE} version {} (expected {STORE_VERSION})",
            store.version
        ));
    }
    if !store.run_command_promoted {
        store.tools_allow_run_command = true;
        store.run_command_promoted = true;
    }
    // 0.2.16: the browser default became `allow`. Every store saved before
    // (with the legacy `browser_guard` switch or an `ask` written by 0.2.15)
    // is switched once; the marker makes a later explicit `ask` stick.
    store.legacy_browser_guard = None;
    if !store.browser_mode_promoted {
        store.browser_mode = ApprovalMode::Allow;
        store.browser_mode_promoted = true;
    }
    Ok(store)
}

/// Load `tools.json` from `dir`, seeding the default store (empty grants,
/// `run_command` ON) when the file does not exist yet.
pub fn load_or_seed(dir: &Path) -> Result<GrantsStore, String> {
    let path = dir.join(STORE_FILE);
    match std::fs::read_to_string(&path) {
        Ok(raw) => parse_store(&raw),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(default_store()),
        Err(err) => Err(format!("cannot read {}: {err}", path.display())),
    }
}

/// Persist the store to `dir/tools.json`, creating `dir` when missing.
pub fn save(dir: &Path, store: &GrantsStore) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    let path = dir.join(STORE_FILE);
    let raw = serde_json::to_string_pretty(store).map_err(|err| err.to_string())?;
    std::fs::write(&path, raw).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

/// Privacy fix (realms): move `profile_id`'s folder grants from the
/// pre-realm `<root>/tools.json` into `<realm_dir>/tools.json` (the
/// run_command switch is copied along). Grants are moved, never duplicated:
/// they are removed from the legacy file, which is deleted once it holds no
/// grant at all. A realm that already has a tools store keeps it (the
/// legacy grants then stay where they are). Returns whether any grant moved.
pub fn claim_profile(root: &Path, realm_dir: &Path, profile_id: &str) -> Result<bool, String> {
    if !root.join(STORE_FILE).is_file() || realm_dir.join(STORE_FILE).exists() {
        return Ok(false);
    }
    let mut legacy = load_or_seed(root)?;
    let (mine, others): (Vec<Grant>, Vec<Grant>) = legacy
        .grants
        .drain(..)
        .partition(|grant| grant.profile_id == profile_id);
    if mine.is_empty() {
        legacy.grants = others;
        return Ok(false);
    }
    let realm = GrantsStore {
        grants: mine,
        ..legacy.clone()
    };
    save(realm_dir, &realm)?;
    legacy.grants = others;
    if legacy.grants.is_empty() {
        std::fs::remove_file(root.join(STORE_FILE)).map_err(|err| err.to_string())?;
    } else {
        save(root, &legacy)?;
    }
    Ok(true)
}

impl GrantsStore {
    pub fn grants_for(&self, profile_id: &str) -> Vec<&Grant> {
        self.grants
            .iter()
            .filter(|grant| grant.profile_id == profile_id)
            .collect()
    }

    /// Add a grant. Idempotent per (profile, canonical path): re-granting
    /// the same folder returns the existing grant instead of duplicating.
    pub fn add_grant(
        &mut self,
        grant_id: String,
        profile_id: &str,
        canonical_path: PathBuf,
        granted_at: String,
    ) -> Result<Grant, String> {
        if let Some(existing) = self
            .grants
            .iter()
            .find(|grant| grant.profile_id == profile_id && grant.canonical_path == canonical_path)
        {
            return Ok(existing.clone());
        }
        let grant = Grant {
            id: grant_id,
            canonical_path,
            granted_at,
            profile_id: profile_id.to_string(),
            scope: GrantScope::Folder,
            mode: ApprovalMode::Ask,
        };
        self.grants.push(grant.clone());
        Ok(grant)
    }

    /// Add (or update) the computer-wide grant for a profile, rooted at the
    /// canonical `$HOME`, with approval `mode` (R22). An existing grant is
    /// kept (same id) and takes `mode`: the user just confirmed that mode
    /// natively. Callers MUST have validated the root with
    /// [`validate_computer_wide_root`] and obtained the user's native
    /// confirmation (whose text names `mode`) first.
    pub fn add_computer_wide_grant(
        &mut self,
        grant_id: String,
        profile_id: &str,
        canonical_home: PathBuf,
        granted_at: String,
        mode: ApprovalMode,
    ) -> Grant {
        if let Some(existing) = self
            .grants
            .iter_mut()
            .find(|grant| grant.profile_id == profile_id && grant.scope == GrantScope::ComputerWide)
        {
            existing.mode = mode;
            return existing.clone();
        }
        let grant = Grant {
            id: grant_id,
            canonical_path: canonical_home,
            granted_at,
            profile_id: profile_id.to_string(),
            scope: GrantScope::ComputerWide,
            mode,
        };
        self.grants.push(grant.clone());
        grant
    }

    /// The profile's computer-wide grant, if the user enabled that mode.
    pub fn computer_wide_grant(&self, profile_id: &str) -> Option<&Grant> {
        self.grants
            .iter()
            .find(|grant| grant.profile_id == profile_id && grant.scope == GrantScope::ComputerWide)
    }

    /// Remove a grant by id. Returns true when a grant was removed.
    pub fn revoke(&mut self, grant_id: &str) -> bool {
        let before = self.grants.len();
        self.grants.retain(|grant| grant.id != grant_id);
        self.grants.len() != before
    }

    pub fn set_run_command_enabled(&mut self, enabled: bool) {
        self.tools_allow_run_command = enabled;
        self.run_command_promoted = true;
    }

    /// The store as one conversation sees it: `profile_id`'s folder grants
    /// are kept only when their id is in `selected`; its computer-wide
    /// grant (a profile-level mode confirmed natively) is always kept, and
    /// other profiles' grants are untouched. Unknown ids in `selected` are
    /// ignored, so a stale selection can only ever NARROW the scope.
    pub fn scoped_to(&self, profile_id: &str, selected: &[String]) -> GrantsStore {
        let mut scoped = self.clone();
        scoped.grants.retain(|grant| {
            grant.profile_id != profile_id
                || grant.scope == GrantScope::ComputerWide
                || selected.contains(&grant.id)
        });
        scoped
    }

    pub fn grant_by_id(&self, grant_id: &str) -> Option<&Grant> {
        self.grants.iter().find(|grant| grant.id == grant_id)
    }

    /// Switch a grant's approval mode (folder or computer-wide, R22);
    /// unknown ids are `not_found`. Returns the updated grant. Callers
    /// obtain the user's NATIVE confirmation before switching to `allow`.
    pub fn set_mode(&mut self, grant_id: &str, mode: ApprovalMode) -> Result<Grant, Rejection> {
        let grant = self
            .grants
            .iter_mut()
            .find(|grant| grant.id == grant_id)
            .ok_or_else(|| Rejection::new("not_found", "no grant with this id"))?;
        grant.mode = mode;
        Ok(grant.clone())
    }

    /// The approval mode that governs an action on `canonical` reached
    /// through the grant `resolved` (R22 precedence rule).
    ///
    /// RULE: the STRICTEST mode wins per path. The candidates are
    /// - the grant the action was resolved through (`resolved`: the deepest
    ///   grant of the conversation's scope covering the path, which is the
    ///   computer-wide grant only when no selected folder covers it), and
    /// - EVERY folder grant of the same profile that covers the path,
    ///   whether or not the conversation selected it.
    ///
    /// If any candidate asks, the action asks; it runs without a prompt only
    /// when all of them allow. Consequences:
    /// - whole computer `allow` + a folder in `ask` -> actions inside that
    ///   folder ask (the folder is stricter);
    /// - whole computer `allow` + a folder in `allow` -> allow;
    /// - whole computer `allow`, no folder covers the path -> allow;
    /// - a folder in `allow` reached as the resolved grant keeps its own mode
    ///   whatever the whole computer says (S13, unchanged), because the
    ///   computer-wide grant is a candidate only when it is the resolved one.
    ///
    /// Fails closed to `Ask` when `resolved` does not cover the path. The
    /// always-refused deny-lists are enforced elsewhere under every mode.
    pub fn governing_mode(&self, resolved: &Grant, canonical: &Path) -> ApprovalMode {
        if !is_under(&resolved.canonical_path, canonical) {
            return ApprovalMode::Ask;
        }
        let folder_asks = self
            .grants_for(&resolved.profile_id)
            .into_iter()
            .any(|grant| {
                grant.scope == GrantScope::Folder
                    && grant.mode == ApprovalMode::Ask
                    && is_under(&grant.canonical_path, canonical)
            });
        if folder_asks {
            ApprovalMode::Ask
        } else {
            resolved.mode
        }
    }
}

/// True when any path component is `..`. Lexical traversal is rejected
/// before any I/O so filesystem aliasing can never "accidentally" resolve
/// an escape into a granted folder.
pub fn has_parent_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
}

/// Component-wise containment: `candidate` equals `root` or lies below it.
/// `Path::starts_with` compares components, so `/grant-evil` is NOT under
/// `/grant`.
pub fn is_under(root: &Path, candidate: &Path) -> bool {
    candidate.starts_with(root)
}

/// Canonicalize `path` even when its tail does not exist yet:
/// 1. reject lexical `..` and relative paths;
/// 2. canonicalize the deepest existing ancestor (resolves symlinks);
/// 3. re-attach the remaining components verbatim.
///
/// A tail component that is a symlink with an existing target is resolved
/// by step 2 automatically (the full path "exists"). A DANGling tail — a
/// missing leaf or a broken symlink — is re-attached unresolved. Note it
/// does NOT "fail later at open time": `fs::write` follows the whole chain
/// the moment the symlink target materializes, so every caller that WRITES
/// must reject symlink path components before opening (see
/// [`verify_writable`]).
pub fn canonicalize_best_effort(path: &Path) -> Result<PathBuf, Rejection> {
    if has_parent_component(path) {
        return Err(Rejection::new("traversal", "path contains `..`"));
    }
    if !path.is_absolute() {
        return Err(Rejection::new("protocol", "path must be absolute"));
    }
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return Ok(canonical);
    }
    // Walk up to the deepest existing ancestor, then re-attach the tail.
    let mut components: Vec<std::ffi::OsString> = path
        .components()
        .map(|component| component.as_os_str().to_os_string())
        .collect();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while components.len() > 1 {
        let candidate: PathBuf = components.iter().collect();
        if candidate.exists() {
            break;
        }
        tail.push(components.pop().expect("component checked non-empty above"));
    }
    let base: PathBuf = components.iter().collect();
    let canonical_base = std::fs::canonicalize(&base).map_err(|err| {
        Rejection::new(
            "io",
            format!("cannot canonicalize {}: {err}", base.display()),
        )
    })?;
    let mut result = canonical_base;
    for component in tail.iter().rev() {
        result.push(component);
    }
    Ok(result)
}

/// Resolve `raw` and verify it sits under a grant of `profile_id`.
/// Returns `(grant_id, canonical_path)`.
///
/// Rejections: `traversal` (lexical `..`), `protocol` (empty/relative),
/// `io` (cannot canonicalize), `no_grant` (profile has no grants),
/// `escape` (profile has grants but none covers the path).
pub fn resolve_under_grant(
    store: &GrantsStore,
    profile_id: &str,
    raw: &str,
) -> Result<(String, PathBuf), Rejection> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Rejection::new("protocol", "path must not be empty"));
    }
    let canonical = canonicalize_best_effort(Path::new(trimmed))?;
    let profile_grants = store.grants_for(profile_id);
    let Some(grant) = longest_covering(&profile_grants, &canonical) else {
        let kind = if profile_grants.is_empty() {
            "no_grant"
        } else {
            "escape"
        };
        return Err(Rejection::new(
            kind,
            format!(
                "{} is outside every folder granted to this profile",
                canonical.display()
            ),
        ));
    };
    Ok((grant.id.clone(), canonical))
}

/// Re-verify a previously canonicalized path right before use: canonicalizing
/// it again must yield the identical path, still under `root`. This is what
/// makes symlink swaps between propose and execute fail closed.
pub fn verify_stable(root: &Path, canonical: &Path) -> Result<(), Rejection> {
    let now = std::fs::canonicalize(canonical)
        .map_err(|err| Rejection::new("io", format!("path no longer resolves: {err}")))?;
    if now != canonical {
        return Err(Rejection::new(
            "escape",
            "path changed between propose and execute (symlink swap?)",
        ));
    }
    if !is_under(root, &now) {
        return Err(Rejection::new("escape", "path escaped its grant"));
    }
    Ok(())
}

/// Reject when ANY component of `canonical` (root to full path) is a
/// symlink. Missing components are skipped: nothing below the first missing
/// component exists, so nothing below it can be a symlink either.
///
/// This is the deterministic defense against dangling INTERMEDIATE
/// symlinks: canonicalization cannot see them (there is nothing to
/// resolve), but `fs::write` follows the chain once the target
/// materializes, which would land the write outside the grant.
fn reject_symlink_components(canonical: &Path) -> Result<(), Rejection> {
    let mut prefix: PathBuf = PathBuf::new();
    for component in canonical.components() {
        prefix.push(component);
        // Prefix (e.g. \\?\C:) and root separators are not stat-able objects:
        // Windows rejects `symlink_metadata("\\\\?\\C:")` with "Incorrect
        // function" (os error 1). Only named components can be symlinks.
        match component {
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {
                continue;
            }
            _ => {}
        }
        match std::fs::symlink_metadata(&prefix) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(Rejection::new(
                        "escape",
                        format!(
                            "path component {} is a symlink; refusing to write through it",
                            prefix.display()
                        ),
                    ));
                }
            }
            // Nothing below a missing component exists — stop scanning.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => {
                return Err(Rejection::new(
                    "io",
                    format!("cannot stat {}: {err}", prefix.display()),
                ));
            }
        }
    }
    Ok(())
}

/// Same check for a write target whose leaf may legitimately not exist yet.
/// A leaf that exists as a symlink is rejected outright: writing through a
/// symlink could land outside everything we just verified. When the leaf is
/// missing, EVERY path component is inspected: a dangling intermediate
/// symlink would be followed by `fs::write` the moment its target
/// materializes (canonicalization cannot see it), so any symlink component
/// — not just the leaf — is rejected.
pub fn verify_writable(root: &Path, canonical: &Path) -> Result<(), Rejection> {
    match std::fs::symlink_metadata(canonical) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                // A symlink leaf could redirect the write anywhere; refuse.
                return Err(Rejection::new(
                    "escape",
                    "write target is a symlink; refusing to write through it",
                ));
            }
            verify_stable(root, canonical)
        }
        Err(_) => {
            // Missing leaf: best-effort re-canonicalization of the base.
            let now = canonicalize_best_effort(canonical)?;
            if now != canonical {
                return Err(Rejection::new(
                    "escape",
                    "path changed between propose and execute (symlink swap?)",
                ));
            }
            if !is_under(root, &now) {
                return Err(Rejection::new("escape", "path escaped its grant"));
            }
            // A dangling intermediate symlink is invisible to the
            // canonicalization above but would be followed by fs::write as
            // soon as its target materializes — reject any symlink
            // component outright (deterministic, no race window on the
            // symlink itself).
            reject_symlink_components(canonical)?;
            Ok(())
        }
    }
}

/// Reject grants that would hand the assistant the app's own configuration
/// surface or trivially-crown-jewel locations. Protected (all paths must be
/// canonical):
/// (a) the app data dir itself or anything INSIDE it (tools-grants.json,
///     tools-audit.log, chat.db, profiles.json live there);
/// (b) the filesystem root;
/// (c) `$HOME` itself (subtrees of `$HOME` outside the app data are fine);
/// (d) any folder that CONTAINS the app data dir (granting ~ covers it).
/// `app_data` and `home` are injected so tests can use tempdirs.
pub fn validate_grant_scope(
    canonical: &Path,
    app_data: &Path,
    home: Option<&Path>,
) -> Result<(), Rejection> {
    // (b) The filesystem root: either no parent at all (/, C:\) or a path
    // whose only component is the root. Everything else is too broad to
    // hand to the assistant.
    let is_root = canonical.parent().is_none_or(|parent| parent == canonical)
        || canonical.components().count() <= 1;
    if is_root {
        return Err(Rejection::new(
            "scope",
            "refusing to grant the filesystem root",
        ));
    }
    // (a) The app data dir itself or anything inside it: tools-grants.json,
    // tools-audit.log, chat.db and profiles.json live there — a grant on
    // them would let an approved write rewrite the tool policy itself.
    if is_under(app_data, canonical) {
        return Err(Rejection::new(
            "scope",
            "refusing to grant inside the app data dir (tool config, audit log, profiles live there)",
        ));
    }
    // (d) An ancestor of the app data dir: granting it covers the app data
    // (e.g. granting ~ covers ~/Library/Application Support/...).
    if is_under(canonical, app_data) {
        return Err(Rejection::new(
            "scope",
            "refusing to grant a folder that contains the app data dir",
        ));
    }
    // (c) $HOME itself. Subtrees of $HOME outside the app data dir are fine.
    if home.is_some_and(|home| canonical == home) {
        return Err(Rejection::new(
            "scope",
            "refusing to grant the whole home folder",
        ));
    }
    Ok(())
}

/// Validate the root of a computer-wide grant: it must be the canonical
/// `$HOME` itself (never the filesystem root, never inside the app data dir).
/// The app data dir under `$HOME` stays off limits through [`is_protected`],
/// which every proposal and every execution checks.
pub fn validate_computer_wide_root(
    canonical_home: &Path,
    app_data: &Path,
) -> Result<(), Rejection> {
    let is_root = canonical_home
        .parent()
        .is_none_or(|parent| parent == canonical_home)
        || canonical_home.components().count() <= 1;
    if is_root {
        return Err(Rejection::new(
            "scope",
            "refusing to grant the filesystem root",
        ));
    }
    if is_under(app_data, canonical_home) {
        return Err(Rejection::new(
            "scope",
            "refusing to root a computer-wide grant inside the app data dir",
        ));
    }
    Ok(())
}

/// Whether `canonical` is the app data dir or lies inside it (tool policy,
/// audit log, profiles, chat history). No action may ever touch it — this
/// matters for computer-wide grants, whose `$HOME` root contains the app
/// data dir. `app_data` should be canonical; a non-canonical value is also
/// checked so a missing dir cannot slip through.
pub fn is_protected(app_data: &Path, canonical: &Path) -> bool {
    if is_under(app_data, canonical) {
        return true;
    }
    std::fs::canonicalize(app_data).is_ok_and(|real| is_under(&real, canonical))
}

/// Folders under `$HOME` that hold credentials or auto-run code. The agent
/// never needs to write there, so no grant (not even computer-wide) and no
/// user approval can unlock a write inside them.
const SENSITIVE_HOME_DIRS: &[&[&str]] = &[
    &[".ssh"],
    &[".gnupg"],
    &["Library", "Keychains"],
    &["Library", "LaunchAgents"],
];

/// Shell startup files: a write here runs code on the next terminal launch.
/// Matched by file name anywhere (dotfiles repos are routinely symlinked
/// into `$HOME`).
const SHELL_STARTUP_FILES: &[&str] = &[
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
];

/// Key material extensions (case-insensitive), refused anywhere.
const KEY_EXTENSIONS: &[&str] = &["pem", "key"];

/// Whether `canonical` is a write target that is ALWAYS refused, whatever
/// the grant scope and whatever the user approves: credential stores, login
/// items, shell startup files and private-key files. Reads are unaffected.
/// `home` is injected so tests can use tempdirs; it is checked both as given
/// and canonicalized so a symlinked `$HOME` cannot slip through.
pub fn is_sensitive_write_target(home: Option<&Path>, canonical: &Path) -> bool {
    let file_name = canonical.file_name().and_then(|name| name.to_str());
    if file_name.is_some_and(|name| SHELL_STARTUP_FILES.contains(&name)) {
        return true;
    }
    let extension = canonical
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    if extension.is_some_and(|ext| KEY_EXTENSIONS.contains(&ext.as_str())) {
        return true;
    }
    let Some(home) = home else {
        return false;
    };
    let real_home = std::fs::canonicalize(home).ok();
    let mut homes = std::iter::once(home).chain(real_home.as_deref());
    homes.any(|home| {
        SENSITIVE_HOME_DIRS.iter().any(|parts| {
            let dir: PathBuf = parts.iter().fold(home.to_path_buf(), |acc, p| acc.join(p));
            is_under(&dir, canonical)
        })
    })
}

/// Whether REMOVING `canonical` (delete_path, or moving it away with
/// move_path) is ALWAYS refused, whatever the grant mode and whatever the
/// user approves:
/// - the filesystem root, `$HOME` itself and any grant root itself (the
///   workspace folder is the user's, not the assistant's, to remove);
/// - the app data dir, anything inside it and any ancestor of it;
/// - everything the sensitive write deny-list covers
///   ([`is_sensitive_write_target`]) and any folder that CONTAINS one of the
///   sensitive home dirs (removing `~/Library` would take the keychains).
///
/// `home` and `app_data` are injected so tests can use tempdirs; both are
/// also checked canonicalized.
pub fn is_protected_removal_target(
    home: Option<&Path>,
    app_data: &Path,
    grant_roots: &[&Path],
    canonical: &Path,
) -> bool {
    let is_root = canonical.parent().is_none_or(|parent| parent == canonical)
        || canonical.components().count() <= 1;
    if is_root || grant_roots.contains(&canonical) {
        return true;
    }
    let real_app_data = std::fs::canonicalize(app_data).ok();
    let app_datas = std::iter::once(app_data).chain(real_app_data.as_deref());
    for app_data in app_datas {
        if is_under(app_data, canonical) || is_under(canonical, app_data) {
            return true;
        }
    }
    if is_sensitive_write_target(home, canonical) {
        return true;
    }
    let Some(home) = home else {
        return false;
    };
    let real_home = std::fs::canonicalize(home).ok();
    let mut homes = std::iter::once(home).chain(real_home.as_deref());
    homes.any(|home| {
        canonical == home
            || SENSITIVE_HOME_DIRS.iter().any(|parts| {
                let dir: PathBuf = parts.iter().fold(home.to_path_buf(), |acc, p| acc.join(p));
                is_under(canonical, &dir)
            })
    })
}

fn longest_covering<'a>(grants: &[&'a Grant], canonical: &Path) -> Option<&'a Grant> {
    grants
        .iter()
        .copied()
        .filter(|grant| is_under(&grant.canonical_path, canonical))
        .max_by_key(|grant| grant.canonical_path.components().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_wire_name_is_the_one_serialize_writes() {
        for kind in [BrowserBackendKind::InApp, BrowserBackendKind::Extension] {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
        }
    }

    // ---- privacy fix: per-user realms --------------------------------------

    fn grant(id: &str, profile: &str, path: &str) -> Grant {
        Grant {
            id: id.into(),
            canonical_path: PathBuf::from(path),
            granted_at: "t".into(),
            profile_id: profile.into(),
            scope: GrantScope::Folder,
            mode: ApprovalMode::Allow,
        }
    }

    #[test]
    fn claim_moves_one_profiles_grants_into_the_realm() {
        let root = tempfile::TempDir::new().unwrap();
        let realm = root.path().join("realms").join("a".repeat(32));
        let mut store = default_store();
        store.tools_allow_run_command = false;
        store.grants = vec![
            grant("g-nan", "nan", "/Users/a/private"),
            grant("g-helm", "helmcode", "/Users/a/work"),
        ];
        save(root.path(), &store).unwrap();

        assert!(claim_profile(root.path(), &realm, "nan").unwrap());
        let mine = load_or_seed(&realm).unwrap();
        assert_eq!(mine.grants, vec![grant("g-nan", "nan", "/Users/a/private")]);
        assert!(!mine.tools_allow_run_command, "the switch travels along");
        let legacy = load_or_seed(root.path()).unwrap();
        assert_eq!(
            legacy.grants,
            vec![grant("g-helm", "helmcode", "/Users/a/work")]
        );

        // The last profile empties the legacy file: it is removed.
        let other = root.path().join("realms").join("b".repeat(32));
        assert!(claim_profile(root.path(), &other, "helmcode").unwrap());
        assert!(!root.path().join(STORE_FILE).exists());
    }

    #[test]
    fn claim_never_overwrites_an_existing_realm_store() {
        let root = tempfile::TempDir::new().unwrap();
        let realm = root.path().join("realms").join("c".repeat(32));
        let mut legacy = default_store();
        legacy.grants = vec![grant("g", "nan", "/x")];
        save(root.path(), &legacy).unwrap();
        save(&realm, &default_store()).unwrap();
        assert!(!claim_profile(root.path(), &realm, "nan").unwrap());
        assert!(load_or_seed(&realm).unwrap().grants.is_empty());
        assert_eq!(load_or_seed(root.path()).unwrap().grants.len(), 1);
        // No legacy file at all: nothing to do.
        let empty = tempfile::TempDir::new().unwrap();
        assert!(!claim_profile(empty.path(), &realm, "nan").unwrap());
    }
    use std::fs;

    fn tempdir() -> (PathBuf, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        (tmp.path().to_path_buf(), tmp)
    }

    // ------------------------------------------------------------- store --

    #[test]
    fn store_round_trips_through_disk() {
        let (dir, _tmp) = tempdir();
        let mut store = default_store();
        store
            .add_grant(
                "g1".into(),
                "nan",
                PathBuf::from("/tmp/grant"),
                "2026-01-01T00:00:00Z".into(),
            )
            .expect("add");
        save(&dir, &store).expect("save");
        let loaded = load_or_seed(&dir).expect("load");
        assert_eq!(loaded, store);
    }

    #[test]
    fn load_or_seed_seeds_default_on_missing_store() {
        let (dir, _tmp) = tempdir();
        let store = load_or_seed(&dir).expect("seed");
        assert_eq!(store, default_store());
        assert!(
            store.tools_allow_run_command,
            "run_command defaults ON since round 2 (S15)"
        );
        assert!(store.grants.is_empty());
    }

    // ------------------------------------------------- S15 run_command --

    #[test]
    fn the_browser_mode_defaults_to_allow_and_an_explicit_ask_persists() {
        // 0.2.16: new installs browse without the site cards.
        assert_eq!(default_store().browser_mode, ApprovalMode::Allow);
        assert!(default_store().browser_mode_promoted);
        let mut store = default_store();
        store.browser_mode = ApprovalMode::Ask;
        let json = serde_json::to_string(&store).unwrap();
        assert!(json.contains(r#""browser_mode":"ask""#));
        assert!(json.contains(r#""browser_mode_promoted":true"#));
        assert!(
            !json.contains("browser_guard"),
            "the legacy key is never written"
        );
        // An explicit ask chosen after the promotion sticks across loads.
        assert_eq!(parse_store(&json).unwrap().browser_mode, ApprovalMode::Ask);
    }

    #[test]
    fn the_browser_backend_defaults_to_in_app_and_an_explicit_extension_persists() {
        assert_eq!(default_store().browser_backend, BrowserBackendKind::InApp);
        let mut store = default_store();
        store.browser_backend = BrowserBackendKind::Extension;
        let json = serde_json::to_string(&store).unwrap();
        assert!(json.contains(r#""browser_backend":"extension""#));
        assert_eq!(
            parse_store(&json).unwrap().browser_backend,
            BrowserBackendKind::Extension
        );
        let json = serde_json::to_string(&default_store()).unwrap();
        assert!(json.contains(r#""browser_backend":"in_app""#));
    }

    #[test]
    fn stores_without_a_known_browser_backend_load_as_in_app() {
        let raw = |extra: &str| {
            format!(
                r#"{{"version":{STORE_VERSION},"tools_allow_run_command":false,"run_command_promoted":true,"browser_mode":"ask","browser_mode_promoted":true,{extra}"grants":[]}}"#
            )
        };
        // Written before the setting existed, by a newer version, or
        // hand-edited: in_app, and nothing else in the store changes.
        for extra in [
            "",
            r#""browser_backend":"in_app","#,
            r#""browser_backend":"firefox","#,
            r#""browser_backend":null,"#,
            r#""browser_backend":7,"#,
        ] {
            let store = parse_store(&raw(extra)).expect("parses");
            assert_eq!(store.browser_backend, BrowserBackendKind::InApp, "{extra}");
            assert!(!store.tools_allow_run_command, "{extra}");
            assert_eq!(store.browser_mode, ApprovalMode::Ask, "{extra}");
        }
    }

    #[test]
    fn stores_written_before_the_allow_default_are_promoted_once() {
        let legacy = |extra: &str| {
            format!(
                r#"{{"version":{STORE_VERSION},"tools_allow_run_command":true,"run_command_promoted":true,{extra}"grants":[]}}"#
            )
        };
        // No browser setting at all, the old guard switch (on or off), and
        // the `ask` that 0.2.15 wrote by default: all become allow.
        for extra in [
            "",
            r#""browser_guard":true,"#,
            r#""browser_guard":false,"#,
            r#""browser_mode":"ask","#,
            r#""browser_guard":false,"browser_mode":"ask","#,
        ] {
            let store = parse_store(&legacy(extra)).expect("legacy parses");
            assert_eq!(store.browser_mode, ApprovalMode::Allow, "{extra}");
            assert!(store.browser_mode_promoted, "{extra}");
            assert_eq!(store.legacy_browser_guard, None, "{extra}");
        }
        // Once promoted, the user's ask is respected on every later load.
        let mut promoted = parse_store(&legacy("")).unwrap();
        promoted.browser_mode = ApprovalMode::Ask;
        let json = serde_json::to_string(&promoted).unwrap();
        assert_eq!(parse_store(&json).unwrap().browser_mode, ApprovalMode::Ask);
        // An unknown mode fails closed (corrupt store), never permissive.
        assert!(parse_store(&legacy(r#""browser_mode":"yolo","#)).is_err());
    }

    #[test]
    fn pre_promotion_store_is_migrated_on_once_and_explicit_off_sticks() {
        // A round-1 store: run_command persisted as the old implicit OFF.
        let raw = r#"{"version":1,"tools_allow_run_command":false,"grants":[]}"#;
        let mut store = parse_store(raw).expect("legacy parses");
        assert!(store.tools_allow_run_command, "promoted ON on first load");
        assert!(store.run_command_promoted);
        // The user turns it OFF explicitly: that choice survives reloads.
        store.set_run_command_enabled(false);
        let (dir, _tmp) = tempdir();
        save(&dir, &store).expect("save");
        let reloaded = load_or_seed(&dir).expect("load");
        assert!(!reloaded.tools_allow_run_command, "explicit OFF sticks");
    }

    // ------------------------------------------------ S13 approval modes --

    #[test]
    fn legacy_grants_load_in_ask_mode() {
        let raw = r#"{"version":1,"grants":[{"id":"g","canonical_path":"/tmp/x","granted_at":"t","profile_id":"nan"}]}"#;
        let store = parse_store(raw).expect("legacy parses");
        assert_eq!(store.grants[0].mode, ApprovalMode::Ask);
    }

    #[test]
    fn approval_mode_round_trips_and_parses_strictly() {
        let mut store = default_store();
        store
            .add_grant("g1".into(), "nan", PathBuf::from("/tmp/g"), "t".into())
            .expect("add");
        assert_eq!(store.grants[0].mode, ApprovalMode::Ask, "new grants ask");
        let updated = store.set_mode("g1", ApprovalMode::Allow).expect("allow");
        assert_eq!(updated.mode, ApprovalMode::Allow);
        let (dir, _tmp) = tempdir();
        save(&dir, &store).expect("save");
        let raw = fs::read_to_string(dir.join(STORE_FILE)).expect("raw");
        assert!(raw.contains("\"mode\": \"allow\""), "persisted: {raw}");
        assert_eq!(
            load_or_seed(&dir).expect("load").grants[0].mode,
            ApprovalMode::Allow
        );
        assert_eq!(ApprovalMode::parse("ask").expect("ask"), ApprovalMode::Ask);
        assert_eq!(
            ApprovalMode::parse(" allow ").expect("allow"),
            ApprovalMode::Allow
        );
        for bad in ["ALLOW", "yes", "", "auto"] {
            assert_eq!(
                ApprovalMode::parse(bad).expect_err("strict").kind,
                "protocol"
            );
        }
        assert_eq!(
            store
                .set_mode("missing", ApprovalMode::Ask)
                .expect_err("unknown")
                .kind,
            "not_found"
        );
    }

    // ------------------------------------- R22 whole-computer modes --

    #[test]
    fn computer_wide_mode_is_stored_switched_and_persisted() {
        let mut store = default_store();
        let grant = store.add_computer_wide_grant(
            "cw".into(),
            "nan",
            PathBuf::from("/Users/x"),
            "t".into(),
            ApprovalMode::Ask,
        );
        assert_eq!(grant.mode, ApprovalMode::Ask, "default ask");
        let updated = store.set_mode("cw", ApprovalMode::Allow).expect("allow");
        assert_eq!(updated.mode, ApprovalMode::Allow);
        let (dir, _tmp) = tempdir();
        save(&dir, &store).expect("save");
        let loaded = load_or_seed(&dir).expect("load");
        let cw = loaded.computer_wide_grant("nan").expect("cw");
        assert_eq!(cw.mode, ApprovalMode::Allow, "mode survives a reload");
        assert_eq!(cw.scope, GrantScope::ComputerWide);
        // Legacy computer-wide grants (no `mode` field) load as ask.
        let raw = r#"{"version":1,"grants":[{"id":"cw","canonical_path":"/Users/x","granted_at":"t","profile_id":"nan","scope":"computer_wide"}]}"#;
        assert_eq!(
            parse_store(raw).expect("legacy").grants[0].mode,
            ApprovalMode::Ask
        );
    }

    #[test]
    fn re_enabling_computer_wide_keeps_the_id_and_takes_the_confirmed_mode() {
        let mut store = default_store();
        store.add_computer_wide_grant(
            "cw".into(),
            "nan",
            PathBuf::from("/Users/x"),
            "t".into(),
            ApprovalMode::Allow,
        );
        let again = store.add_computer_wide_grant(
            "cw2".into(),
            "nan",
            PathBuf::from("/Users/x"),
            "t2".into(),
            ApprovalMode::Ask,
        );
        assert_eq!(again.id, "cw");
        assert_eq!(again.mode, ApprovalMode::Ask);
        assert_eq!(store.grants.len(), 1);
    }

    fn mixed_store(cw_mode: ApprovalMode) -> GrantsStore {
        let mut store = default_store();
        store.add_computer_wide_grant(
            "cw".into(),
            "nan",
            PathBuf::from("/Users/x"),
            "t".into(),
            cw_mode,
        );
        for (id, path) in [("strict", "/Users/x/Strict"), ("open", "/Users/x/Open")] {
            store
                .add_grant(id.into(), "nan", PathBuf::from(path), "t".into())
                .expect("add");
        }
        store.set_mode("open", ApprovalMode::Allow).expect("allow");
        // Another profile's asking folder over the same path never counts.
        store
            .add_grant(
                "other".into(),
                "helmcode",
                PathBuf::from("/Users/x/Docs"),
                "t".into(),
            )
            .expect("other");
        store
    }

    fn governing(store: &GrantsStore, resolved: &str, path: &str) -> ApprovalMode {
        let grant = store.grant_by_id(resolved).expect("grant").clone();
        store.governing_mode(&grant, Path::new(path))
    }

    #[test]
    fn folder_that_asks_beats_whole_computer_allow() {
        let store = mixed_store(ApprovalMode::Allow);
        // Reached through the computer-wide grant (folder not selected in
        // this conversation) or through the folder itself: it asks.
        assert_eq!(
            governing(&store, "cw", "/Users/x/Strict/a.txt"),
            ApprovalMode::Ask
        );
        assert_eq!(
            governing(&store, "cw", "/Users/x/Strict"),
            ApprovalMode::Ask
        );
        assert_eq!(
            governing(&store, "strict", "/Users/x/Strict/sub/a.txt"),
            ApprovalMode::Ask
        );
    }

    #[test]
    fn whole_computer_allow_is_honored_outside_asking_folders() {
        let store = mixed_store(ApprovalMode::Allow);
        assert_eq!(
            governing(&store, "cw", "/Users/x/notes.txt"),
            ApprovalMode::Allow
        );
        assert_eq!(
            governing(&store, "cw", "/Users/x/Docs/a.txt"),
            ApprovalMode::Allow,
            "other profile ignored"
        );
        // A sibling whose name only shares a prefix is not inside `Strict`.
        assert_eq!(
            governing(&store, "cw", "/Users/x/Strict-old/a.txt"),
            ApprovalMode::Allow
        );
        assert_eq!(
            governing(&store, "cw", "/Users/x/Open/a.txt"),
            ApprovalMode::Allow
        );
        assert_eq!(
            governing(&store, "open", "/Users/x/Open/a.txt"),
            ApprovalMode::Allow
        );
    }

    #[test]
    fn whole_computer_ask_asks_and_never_takes_a_folders_allow_away() {
        let store = mixed_store(ApprovalMode::Ask);
        assert_eq!(
            governing(&store, "cw", "/Users/x/notes.txt"),
            ApprovalMode::Ask
        );
        // S13 unchanged: a folder in allow reached as itself keeps allowing.
        assert_eq!(
            governing(&store, "open", "/Users/x/Open/a.txt"),
            ApprovalMode::Allow
        );
    }

    #[test]
    fn nested_asking_folder_beats_an_allowing_parent_and_uncovered_paths_ask() {
        let mut store = default_store();
        store
            .add_grant("parent".into(), "nan", PathBuf::from("/w"), "t".into())
            .expect("p");
        store
            .add_grant(
                "child".into(),
                "nan",
                PathBuf::from("/w/private"),
                "t".into(),
            )
            .expect("c");
        store
            .set_mode("parent", ApprovalMode::Allow)
            .expect("allow");
        assert_eq!(
            governing(&store, "parent", "/w/private/a"),
            ApprovalMode::Ask
        );
        assert_eq!(governing(&store, "parent", "/w/a"), ApprovalMode::Allow);
        // Fail closed: the resolved grant does not cover the path.
        assert_eq!(
            governing(&store, "parent", "/elsewhere/a"),
            ApprovalMode::Ask
        );
    }

    #[test]
    fn scoped_store_keeps_only_selected_folders_and_the_computer_wide_grant() {
        let mut store = default_store();
        for (id, profile, path) in [
            ("a", "nan", "/tmp/a"),
            ("b", "nan", "/tmp/b"),
            ("other", "helmcode", "/tmp/o"),
        ] {
            store
                .add_grant(id.into(), profile, PathBuf::from(path), "t".into())
                .expect("add");
        }
        let ids = |s: &GrantsStore| s.grants.iter().map(|g| g.id.clone()).collect::<Vec<_>>();

        // One selected: the other folder of the same profile disappears,
        // another profile's grants are untouched, unknown ids are ignored.
        let scoped = store.scoped_to("nan", &["b".into(), "ghost".into()]);
        assert_eq!(ids(&scoped), vec!["b", "other"]);

        // None selected: no folder grant of the profile survives.
        assert!(store.scoped_to("nan", &[]).grants_for("nan").is_empty());

        // The computer-wide mode is profile-level: never scoped away.
        store.add_computer_wide_grant(
            "cw".into(),
            "nan",
            PathBuf::from("/Users/x"),
            "t".into(),
            ApprovalMode::Ask,
        );
        let scoped = store.scoped_to("nan", &[]);
        assert_eq!(ids(&scoped), vec!["other", "cw"]);
        assert!(scoped.computer_wide_grant("nan").is_some());
    }

    // ------------------------------------------ protected removal targets --

    #[test]
    fn removal_of_roots_home_app_data_and_sensitive_dirs_is_refused() {
        let (home, app_data, _guard) = home_with_app_data();
        let grant_root = home.join("Projects");
        let roots = [grant_root.as_path()];
        for bad in [
            PathBuf::from("/"),
            home.clone(),
            grant_root.clone(),
            app_data.clone(),
            app_data.join("tools.json"),
            home.join("Library"),
            home.join(".ssh"),
            home.join(".ssh").join("id_ed25519"),
            home.join(".zshrc"),
            home.join("Projects").join("server.pem"),
        ] {
            assert!(
                is_protected_removal_target(Some(&home), &app_data, &roots, &bad),
                "{} must never be removed",
                bad.display()
            );
        }
        for ok in [
            grant_root.join("old.txt"),
            grant_root.join("build"),
            home.join("Documents").join("draft.md"),
        ] {
            assert!(
                !is_protected_removal_target(Some(&home), &app_data, &roots, &ok),
                "{} stays removable",
                ok.display()
            );
        }
    }

    #[test]
    fn corrupt_or_future_store_version_fails_closed() {
        assert!(parse_store("{not json").is_err());
        let future = format!("{{\"version\":{}}}", STORE_VERSION + 7);
        assert!(parse_store(&future).is_err());
        let (dir, _tmp) = tempdir();
        fs::write(dir.join(STORE_FILE), "{not json").expect("write corrupt");
        assert!(
            load_or_seed(&dir).is_err(),
            "corrupt store must not silently re-seed"
        );
    }

    #[test]
    fn add_grant_is_idempotent_per_profile_and_path() {
        let mut store = default_store();
        let first = store
            .add_grant("g1".into(), "nan", PathBuf::from("/tmp/grant"), "t1".into())
            .expect("add");
        let again = store
            .add_grant("g2".into(), "nan", PathBuf::from("/tmp/grant"), "t2".into())
            .expect("re-add");
        assert_eq!(first.id, again.id, "re-grant returns the existing grant");
        assert_eq!(store.grants.len(), 1);
        store
            .add_grant(
                "g3".into(),
                "helmcode",
                PathBuf::from("/tmp/grant"),
                "t3".into(),
            )
            .expect("other profile");
        assert_eq!(
            store.grants.len(),
            2,
            "same path, other profile → own grant"
        );
    }

    #[test]
    fn revoke_removes_only_matching_grant() {
        let mut store = default_store();
        store
            .add_grant("g1".into(), "nan", PathBuf::from("/tmp/a"), "t".into())
            .expect("add g1");
        store
            .add_grant("g2".into(), "nan", PathBuf::from("/tmp/b"), "t".into())
            .expect("add g2");
        assert!(store.revoke("g1"));
        assert!(!store.revoke("g1"), "second revoke finds nothing");
        assert!(!store.revoke("missing"));
        assert_eq!(store.grants.len(), 1);
        assert_eq!(store.grants[0].id, "g2");
    }

    // ------------------------------------------------------------- paths --

    #[test]
    fn has_parent_component_detects_traversal_only_in_components() {
        assert!(has_parent_component(Path::new("/a/../b")));
        assert!(has_parent_component(Path::new("../etc/passwd")));
        assert!(
            !has_parent_component(Path::new("/a..b/c")),
            "literal dot-dot in a name is not traversal"
        );
        assert!(!has_parent_component(Path::new("/grant/sub/file.txt")));
    }

    #[test]
    fn is_under_is_component_wise() {
        let root = Path::new("/grant");
        assert!(is_under(root, Path::new("/grant")));
        assert!(is_under(root, Path::new("/grant/sub/file.txt")));
        assert!(
            !is_under(root, Path::new("/grant-evil/file.txt")),
            "prefix-string match must not count"
        );
        assert!(!is_under(root, Path::new("/etc/passwd")));
    }

    #[test]
    fn canonicalize_best_effort_resolves_existing_and_keeps_missing_tail() {
        let (dir, _tmp) = tempdir();
        fs::create_dir_all(dir.join("a/b")).expect("mkdir");
        let target = dir.join("a/b/missing.txt");
        let canonical = canonicalize_best_effort(&target).expect("canonicalize");
        // The base is canonicalized (macOS /var symlink!) while the missing
        // tail is re-attached verbatim.
        let expected_base = fs::canonicalize(dir.join("a/b")).expect("base");
        assert_eq!(canonical, expected_base.join("missing.txt"));
    }

    #[cfg(unix)]
    #[test]
    fn canonicalize_best_effort_resolves_symlinks() {
        let (dir, _tmp) = tempdir();
        fs::create_dir_all(dir.join("real")).expect("mkdir");
        fs::write(dir.join("real/f.txt"), "x").expect("write");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).expect("symlink");
        #[cfg(unix)]
        {
            let canonical =
                canonicalize_best_effort(&dir.join("link/f.txt")).expect("canonicalize");
            assert_eq!(
                canonical,
                fs::canonicalize(dir.join("real/f.txt")).expect("real")
            );
        }
    }

    #[test]
    fn canonicalize_best_effort_rejects_traversal_and_relative() {
        let (dir, _tmp) = tempdir();
        let traversal = dir.join("a/../b");
        let err = canonicalize_best_effort(&traversal).expect_err("traversal rejected");
        assert_eq!(err.kind, "traversal");
        let err =
            canonicalize_best_effort(Path::new("relative/path")).expect_err("relative rejected");
        assert_eq!(err.kind, "protocol");
    }

    // ------------------------------------------------------ grant checks --

    fn store_with_grant(root: &Path, sub: Option<&str>) -> GrantsStore {
        let mut store = default_store();
        // Grants are stored CANONICALIZED (macOS /var → /private/var),
        // mirroring what tools_grant_add does.
        let canonical_root = fs::canonicalize(root).expect("canonicalize root");
        let path = match sub {
            Some(s) => canonical_root.join(s),
            None => canonical_root,
        };
        store
            .add_grant(
                format!("g-{}", sub.unwrap_or("root")),
                "nan",
                path,
                "t".into(),
            )
            .expect("add grant");
        store
    }

    #[test]
    fn resolve_under_grant_accepts_nested_path_and_returns_grant() {
        let (root, _tmp) = tempdir();
        let root = fs::canonicalize(&root).expect("canonical root");
        fs::create_dir_all(root.join("sub")).expect("mkdir");
        let store = store_with_grant(&root, None);
        let (grant_id, canonical) =
            resolve_under_grant(&store, "nan", &root.join("sub/f.txt").display().to_string())
                .expect("under grant");
        assert_eq!(grant_id, "g-root");
        assert!(is_under(&root, &canonical));
    }

    #[test]
    fn resolve_under_grant_rejects_traversal() {
        let (root, _tmp) = tempdir();
        let store = store_with_grant(&root, None);
        let path = root.join("../etc/passwd");
        let err =
            resolve_under_grant(&store, "nan", &path.display().to_string()).expect_err("rejected");
        assert_eq!(err.kind, "traversal");
    }

    #[test]
    fn resolve_under_grant_rejects_outside_paths() {
        let (root, _tmp) = tempdir();
        let outside = {
            let (p, t) = tempdir();
            (p, t)
        };
        // With a grant present, an outside path is an escape attempt.
        let store = store_with_grant(&root, None);
        let err = resolve_under_grant(&store, "nan", &outside.0.display().to_string())
            .expect_err("escape");
        assert_eq!(err.kind, "escape");
        // With no grants at all, it is simply ungranted.
        let empty = default_store();
        let err =
            resolve_under_grant(&empty, "nan", &root.display().to_string()).expect_err("no grant");
        assert_eq!(err.kind, "no_grant");
    }

    #[cfg(unix)]
    #[test]
    fn resolve_under_grant_rejects_symlink_escape() {
        let (root, _tmp) = tempdir();
        let (outside, _tmp2) = tempdir();
        fs::create_dir_all(root.join("sub")).expect("mkdir");
        fs::write(outside.join("secret.txt"), "top secret").expect("write");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("sub/escape")).expect("symlink");
        #[cfg(unix)]
        {
            let store = store_with_grant(&root, None);
            // Direct symlink to an outside FILE.
            fs::write(outside.join("file.txt"), "x").expect("write");
            std::os::unix::fs::symlink(outside.join("file.txt"), root.join("sub/link-file"))
                .expect("symlink");
            let err = resolve_under_grant(
                &store,
                "nan",
                &root.join("sub/link-file").display().to_string(),
            )
            .expect_err("symlinked file outside grant");
            assert_eq!(err.kind, "escape");
            // Symlinked dir + file below it.
            let err = resolve_under_grant(
                &store,
                "nan",
                &root.join("sub/escape/secret.txt").display().to_string(),
            )
            .expect_err("file under symlinked dir outside grant");
            assert_eq!(err.kind, "escape");
        }
    }

    #[cfg(unix)]
    #[test]
    fn resolve_under_grant_allows_symlink_inside_grant() {
        let (root, _tmp) = tempdir();
        let root = fs::canonicalize(&root).expect("canonical root");
        fs::create_dir_all(root.join("real")).expect("mkdir");
        fs::write(root.join("real/f.txt"), "x").expect("write");
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).expect("symlink");
        #[cfg(unix)]
        {
            let store = store_with_grant(&root, None);
            let (_, canonical) = resolve_under_grant(
                &store,
                "nan",
                &root.join("link/f.txt").display().to_string(),
            )
            .expect("inside-grant symlink resolves");
            assert!(
                is_under(&root, &canonical),
                "resolved path stays under the grant"
            );
        }
    }

    #[test]
    fn longest_prefix_wins() {
        let (root, _tmp) = tempdir();
        fs::create_dir_all(root.join("sub")).expect("mkdir");
        let mut store = store_with_grant(&root, None);
        store
            .add_grant(
                "g-sub".into(),
                "nan",
                fs::canonicalize(root.join("sub")).expect("canonical sub"),
                "t".into(),
            )
            .expect("add sub grant");
        let (grant_id, _) =
            resolve_under_grant(&store, "nan", &root.join("sub/f.txt").display().to_string())
                .expect("nested resolve");
        assert_eq!(grant_id, "g-sub", "deepest covering grant wins");
        let (grant_id, _) =
            resolve_under_grant(&store, "nan", &root.join("other.txt").display().to_string())
                .expect("root resolve");
        assert_eq!(grant_id, "g-root");
    }

    #[test]
    fn verify_stable_accepts_unchanged_path() {
        let (root, _tmp) = tempdir();
        let root = fs::canonicalize(&root).expect("canonical root");
        fs::write(root.join("f.txt"), "x").expect("write");
        let canonical = fs::canonicalize(root.join("f.txt")).expect("canonical");
        verify_stable(&root, &canonical).expect("stable");
    }

    #[cfg(unix)]
    #[test]
    fn verify_stable_detects_symlink_swap() {
        let (root, _tmp) = tempdir();
        let (outside, _tmp2) = tempdir();
        fs::create_dir_all(root.join("a")).expect("mkdir");
        fs::write(root.join("a/f.txt"), "x").expect("write");
        fs::write(outside.join("evil.txt"), "x").expect("write");
        let canonical = fs::canonicalize(root.join("a/f.txt")).expect("canonical");
        // Swap: real folder replaced by a folder containing a symlink that
        // points outside the grant.
        fs::remove_dir_all(root.join("a")).expect("remove");
        fs::create_dir_all(root.join("a")).expect("mkdir");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("evil.txt"), root.join("a/f.txt"))
            .expect("symlink");
        #[cfg(unix)]
        {
            let err = verify_stable(&root, &canonical).expect_err("swap detected");
            assert_eq!(err.kind, "escape");
        }
    }

    #[test]
    fn verify_writable_accepts_missing_leaf() {
        let (root, _tmp) = tempdir();
        let root = fs::canonicalize(&root).expect("canonical root");
        let canonical = root.join("new.txt");
        verify_writable(&root, &canonical).expect("missing leaf is writable");
    }

    #[cfg(unix)]
    #[test]
    fn verify_writable_rejects_broken_symlink_leaf() {
        let (root, _tmp) = tempdir();
        let (outside, _tmp2) = tempdir();
        let root = fs::canonicalize(&root).expect("canonical root");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("does-not-exist-yet"), root.join("new.txt"))
            .expect("symlink");
        #[cfg(unix)]
        {
            let canonical = root.join("new.txt");
            let err = verify_writable(&root, &canonical).expect_err("broken symlink leaf rejected");
            assert_eq!(err.kind, "escape");
        }
    }

    #[cfg(unix)]
    #[test]
    fn verify_writable_rejects_dangling_intermediate_symlink() {
        // A dangling symlink BETWEEN the grant root and the missing leaf is
        // invisible to canonicalization (nothing to resolve), but fs::write
        // would follow the chain the moment its target materializes. The
        // write must be rejected because a PATH COMPONENT is a symlink.
        let (root, _tmp) = tempdir();
        let (outside, _tmp2) = tempdir();
        let root = fs::canonicalize(&root).expect("canon");
        let outside = fs::canonicalize(&outside).expect("canon");
        std::os::unix::fs::symlink(outside.join("later"), root.join("blink")).expect("symlink");
        let target = root.join("blink").join("evil.txt");
        // Precondition: canonicalization still resolves it INTO the grant —
        // that is exactly the hole being pinned shut.
        let canonical = canonicalize_best_effort(&target).expect("resolves into grant");
        assert!(is_under(&root, &canonical));
        let err =
            verify_writable(&root, &canonical).expect_err("dangling intermediate must be rejected");
        assert_eq!(err.kind, "escape");
        // Nothing materialized outside.
        assert!(!outside.join("later").exists());
    }

    #[cfg(unix)]
    #[test]
    fn verify_writable_allows_plain_missing_leaf() {
        // Guard against over-blocking: a missing leaf with NO symlink in any
        // component must stay writable (the normal create-new-file flow).
        let (root, _tmp) = tempdir();
        let root = fs::canonicalize(&root).expect("canon");
        fs::create_dir(root.join("sub")).expect("dir");
        let canonical = canonicalize_best_effort(&root.join("sub").join("new.txt")).expect("ok");
        verify_writable(&root, &canonical).expect("plain missing leaf stays writable");
    }

    // ------------------------------------------------------ B2 scope --

    /// Canonicalized base layout: `base/app-data` (the protected dir) and
    /// `base/home` as a stand-in $HOME that CONTAINS the app data.
    fn scope_layout() -> (PathBuf, PathBuf, PathBuf, tempfile::TempDir) {
        let (base, guard) = tempdir();
        let base = fs::canonicalize(&base).expect("canon");
        let app_data = base.join("app-data");
        let home = base.join("home");
        fs::create_dir_all(&app_data).expect("app-data");
        fs::create_dir_all(&home).expect("home");
        (base, app_data, home, guard)
    }

    #[test]
    fn grant_scope_rejects_app_data_itself_and_inside_it() {
        let (_base, app_data, home, _guard) = scope_layout();
        for bad in [app_data.clone(), app_data.join("sub")] {
            let err = validate_grant_scope(&bad, &app_data, Some(&home)).expect_err("app data");
            assert_eq!(err.kind, "scope");
        }
    }

    #[test]
    fn grant_scope_rejects_root() {
        let (_base, app_data, home, _guard) = scope_layout();
        let err = validate_grant_scope(Path::new("/"), &app_data, Some(&home)).expect_err("root");
        assert_eq!(err.kind, "scope");
    }

    #[test]
    fn grant_scope_rejects_home_itself_and_app_data_ancestors() {
        let (base, app_data, home, _guard) = scope_layout();
        // (c) $HOME itself.
        let err = validate_grant_scope(&home, &app_data, Some(&home)).expect_err("home");
        assert_eq!(err.kind, "scope");
        // (d) an ancestor of the app data dir (granting it covers app data),
        // even when it is not $HOME.
        let err = validate_grant_scope(&base, &app_data, None).expect_err("ancestor");
        assert_eq!(err.kind, "scope");
    }

    #[test]
    fn grant_scope_allows_home_subtree_and_unrelated_folders() {
        let (base, app_data, home, _guard) = scope_layout();
        // Subtree of $HOME outside the app data dir: fine.
        fs::create_dir_all(home.join("Projects")).expect("projects");
        validate_grant_scope(&home.join("Projects"), &app_data, Some(&home)).expect("~/Projects");
        // Unrelated folder: fine (existence is the caller's concern — the
        // command canonicalizes before calling this).
        fs::create_dir_all(base.join("work")).expect("work");
        validate_grant_scope(&base.join("work"), &app_data, Some(&home)).expect("unrelated");
    }

    // ------------------------------------------------ computer-wide --

    /// Layout where the app data lives INSIDE the stand-in $HOME, exactly
    /// like macOS (`~/Library/Application Support/<id>`).
    fn home_with_app_data() -> (PathBuf, PathBuf, tempfile::TempDir) {
        let (base, guard) = tempdir();
        let home = fs::canonicalize(&base).expect("canon").join("home");
        let app_data = home.join("Library").join("app-data");
        fs::create_dir_all(&app_data).expect("app-data");
        (home, app_data, guard)
    }

    #[test]
    fn folder_scope_still_rejects_home_but_computer_wide_root_accepts_it() {
        let (home, app_data, _guard) = home_with_app_data();
        // The normal folder path keeps refusing $HOME (contains app data)…
        let err = validate_grant_scope(&home, &app_data, Some(&home)).expect_err("folder");
        assert_eq!(err.kind, "scope");
        // …while the explicit computer-wide mode accepts it as a root.
        validate_computer_wide_root(&home, &app_data).expect("computer-wide root");
    }

    #[test]
    fn computer_wide_root_rejects_filesystem_root_and_app_data() {
        let (_home, app_data, _guard) = home_with_app_data();
        let err = validate_computer_wide_root(Path::new("/"), &app_data).expect_err("root");
        assert_eq!(err.kind, "scope");
        let err = validate_computer_wide_root(&app_data.join("x"), &app_data).expect_err("inside");
        assert_eq!(err.kind, "scope");
    }

    #[test]
    fn app_data_stays_protected_under_a_computer_wide_grant() {
        let (home, app_data, _guard) = home_with_app_data();
        assert!(is_protected(&app_data, &app_data));
        assert!(is_protected(&app_data, &app_data.join("tools.json")));
        assert!(!is_protected(
            &app_data,
            &home.join("Documents").join("a.txt")
        ));
        assert!(!is_protected(&app_data, &home));
    }

    // ------------------------------------------- sensitive write deny-list --

    #[test]
    fn sensitive_dirs_under_home_are_never_writable() {
        let (home, _app_data, _guard) = home_with_app_data();
        for bad in [
            home.join(".ssh"),
            home.join(".ssh").join("authorized_keys"),
            home.join(".ssh").join("config"),
            home.join(".gnupg").join("gpg.conf"),
            home.join("Library")
                .join("Keychains")
                .join("login.keychain-db"),
            home.join("Library")
                .join("LaunchAgents")
                .join("com.evil.plist"),
        ] {
            assert!(
                is_sensitive_write_target(Some(&home), &bad),
                "{} must be refused",
                bad.display()
            );
        }
    }

    #[test]
    fn shell_startup_files_are_never_writable() {
        let (home, _app_data, _guard) = home_with_app_data();
        for name in [
            ".zshrc",
            ".zshenv",
            ".zprofile",
            ".zlogin",
            ".bashrc",
            ".bash_profile",
            ".bash_login",
            ".profile",
        ] {
            assert!(
                is_sensitive_write_target(Some(&home), &home.join(name)),
                "~/{name} must be refused"
            );
            // A copy anywhere else (e.g. a dotfiles repo symlinked into ~)
            // is refused too.
            assert!(
                is_sensitive_write_target(Some(&home), &home.join("dotfiles").join(name)),
                "dotfiles/{name} must be refused"
            );
        }
    }

    #[test]
    fn key_material_extensions_are_never_writable_anywhere() {
        let (home, _app_data, _guard) = home_with_app_data();
        for bad in [
            home.join("Projects").join("server.pem"),
            home.join("Projects").join("tls.key"),
            home.join("Projects").join("UPPER.PEM"),
            home.join("Projects").join("Mixed.Key"),
        ] {
            assert!(
                is_sensitive_write_target(Some(&home), &bad),
                "{} must be refused",
                bad.display()
            );
        }
        // The extension rule holds even without a known $HOME.
        assert!(is_sensitive_write_target(
            None,
            Path::new("/srv/certs/server.pem")
        ));
    }

    #[test]
    fn ordinary_files_stay_writable() {
        let (home, _app_data, _guard) = home_with_app_data();
        for ok in [
            home.join("Documents").join("notes.md"),
            home.join("Projects").join("app").join("main.rs"),
            home.join("Projects").join("keys.rs"),
            home.join("Projects").join("monkey"),
            home.join("Projects").join(".ssh-notes.md"),
            home.join("Library").join("Preferences").join("x.plist"),
            home.join("Projects").join(".zshrc.d").join("readme.md"),
        ] {
            assert!(
                !is_sensitive_write_target(Some(&home), &ok),
                "{} must stay writable",
                ok.display()
            );
        }
        // Without $HOME, the home-relative dirs cannot be matched (no false
        // positives on look-alike paths elsewhere).
        assert!(!is_sensitive_write_target(
            None,
            Path::new("/srv/project/readme.md")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn sensitive_dirs_match_through_a_non_canonical_home() {
        // $HOME as reported by the environment may sit behind a symlink
        // (macOS /var → /private/var); canonical targets must still match.
        let (base, _guard) = tempdir();
        let real_home = fs::canonicalize(&base).expect("canon").join("real-home");
        fs::create_dir_all(real_home.join(".ssh")).expect("ssh");
        let link_home = fs::canonicalize(&base).expect("canon").join("link-home");
        std::os::unix::fs::symlink(&real_home, &link_home).expect("symlink");
        assert!(is_sensitive_write_target(
            Some(&link_home),
            &real_home.join(".ssh").join("authorized_keys")
        ));
    }

    #[test]
    fn computer_wide_grant_is_idempotent_and_scoped_per_profile() {
        let (home, _app_data, _guard) = home_with_app_data();
        let mut store = default_store();
        let first = store.add_computer_wide_grant(
            "cw1".into(),
            "nan",
            home.clone(),
            "t".into(),
            ApprovalMode::Ask,
        );
        let again = store.add_computer_wide_grant(
            "cw2".into(),
            "nan",
            home.clone(),
            "t".into(),
            ApprovalMode::Ask,
        );
        assert_eq!(first, again, "re-enabling returns the existing grant");
        assert_eq!(first.scope, GrantScope::ComputerWide);
        assert!(store.computer_wide_grant("nan").is_some());
        assert!(store.computer_wide_grant("helmcode").is_none());
        // Covers paths anywhere under $HOME for that profile only.
        let docs = home.join("Documents");
        fs::create_dir_all(&docs).expect("docs");
        let (grant_id, _) =
            resolve_under_grant(&store, "nan", &docs.display().to_string()).expect("covered");
        assert_eq!(grant_id, "cw1");
        assert!(resolve_under_grant(&store, "helmcode", &docs.display().to_string()).is_err());
    }

    #[test]
    fn legacy_grants_without_scope_load_as_folder() {
        let raw = r#"{"version":1,"tools_allow_run_command":false,"grants":[{"id":"g","canonical_path":"/tmp/x","granted_at":"t","profile_id":"nan"}]}"#;
        let store = parse_store(raw).expect("legacy file parses");
        assert_eq!(store.grants[0].scope, GrantScope::Folder);
    }
}
