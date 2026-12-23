//! Shared skills (S4 of the skills-sharing design): "Share with my team" and
//! the team ("Equipo") library, on top of the local store in `skills.rs`.
//!
//! Two pieces live here, both scoped per profile (only a tenant with orgs,
//! Helmcode, ever reaches them; the renderer hides everything on NaN):
//!
//! - [`skills_team_request`]: the ONLY way the renderer talks to the org
//!   library API. The session JWT never leaves the core, so the renderer
//!   asks for a route and the core adds the Bearer. The route allowlist is
//!   closed: `GET /api/auth/me`, `GET|POST /api/skills`, `GET|PUT|DELETE
//!   /api/skills/{id}` and `GET /api/skills/people` (the members a skill
//!   can be shared with); a POST/PUT body must be exactly `{name, title,
//!   files:[{path, content}]}` plus, optionally, `audience` ("org" or
//!   "people") and, for "people", `recipients` (1..=50 member UUIDs)
//!   (enterprise-api's publish contract: it refuses a body without the slug
//!   and the title) and the files must pass the SAME bundle validator as a
//!   local save. The
//!   reply is handed back as `{status, etag, body}`; the renderer owns the
//!   sync decisions (ETag, 304, purge), which keeps them unit-testable.
//! - The offline cache: `app_data/skills-cache/<profile>/index.json` (the
//!   last list + its ETag, the skills in use, the cached bundles, the
//!   local->shared links) and one folder `<id>/<sha>/` per team skill in
//!   use ([`team_folder`](super::team_folder)), so a skill works offline.
//!   Storing a list downloads nothing: only "Use" ([`adopt`]) caches a
//!   bundle and records the skill as in use, and "Stop using"
//!   ([`stop_using`]) removes both. Every write is atomic. Revocation is
//!   effective: storing a list purges every skill in use that is no longer
//!   served, with its bundle and its switch state, and a bundle can only be
//!   cached or read while its id is served.
//!
//! Security posture (design section 5): a team skill is TEXT, exactly like
//! a local one. [`resolve_active`] turns a cached bundle into one delimited
//! system block with its provenance; tools, folder grants, approvals and
//! the model are never touched (`chat::tests` pins it for team skills too).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::skills::{self, ActiveSkill, SkillError, WireFile, team_folder};

/// Folder under the app data dir holding one sub-folder per profile.
pub const CACHE_DIR: &str = "skills-cache";
/// The per-profile cache index.
pub const INDEX_FILE: &str = "index.json";
/// Index schema version; anything else is reset (a cache, never data),
/// except the previous versions, which are migrated (see [`migrate_index`]).
pub const INDEX_VERSION: u32 = 4;
const INDEX_VERSION_V3: u32 = 3;
/// The index before skills were in use only after "Use": every cached
/// bundle had been downloaded by the sync.
const INDEX_VERSION_V2: u32 = 2;
/// The index before the rows carried `mine` / `audience` /
/// `shared_with_me` / `recipients`: migrated by dropping only its ETag.
const INDEX_VERSION_V1: u32 = 1;
/// The org library resource.
pub const API_SKILLS: &str = "/api/skills";
/// The account endpoint carrying the `skills_sharing` flag.
pub const API_ME: &str = "/api/auth/me";
/// What the renderer sends as `skill_id` for a team skill.
pub const TEAM_PREFIX: &str = "team:";
/// Longest accepted remote skill id.
pub const MAX_REMOTE_ID_LEN: usize = 64;
/// Largest reply body read from the library API.
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// The status a library row has once an admin approved it.
pub const APPROVED: &str = "approved";
/// The status of a row an admin hid: never served.
pub const HIDDEN: &str = "hidden";
/// The members a skill can be shared with (everyone in the org but the caller).
pub const API_PEOPLE: &str = "/api/skills/people";
/// Most people one skill can be shared with (enterprise-api's cap).
pub const MAX_RECIPIENTS: usize = 50;
/// Longest title the library accepts (enterprise-api `maxSkillTitleRunes`).
/// Local titles may be longer (`skills::MAX_TITLE_CHARS`), so sharing one
/// is refused here with `title_too_long` instead of a server 400.
pub const MAX_SHARED_TITLE_CHARS: usize = 80;

// ---------------------------------------------------------------- types --

/// Why a team operation was refused. Reaches the renderer as
/// `{ "code": "...", "detail": "<Display>" }` (plus `reason`, the
/// [`SkillError`], for `bundle`) so the UI can say exactly what failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamError {
    /// A route, method or body outside the allowlist.
    RequestInvalid,
    /// No platform for this profile (or an unknown profile).
    Unavailable,
    /// No session JWT in the vault: the user must sign in again.
    NoSession,
    /// The request did not complete (network, timeout, oversized reply).
    Offline,
    /// Not cached, or no longer listed as approved.
    NotFound,
    /// A bundle that fails the shared validator.
    Bundle {
        reason: SkillError,
    },
    Io,
}

impl TeamError {
    /// The stable machine code the renderer matches on.
    pub fn code(&self) -> &'static str {
        match self {
            TeamError::RequestInvalid => "request_invalid",
            TeamError::Unavailable => "unavailable",
            TeamError::NoSession => "no_session",
            TeamError::Offline => "offline",
            TeamError::NotFound => "not_found",
            TeamError::Bundle { .. } => "bundle",
            TeamError::Io => "io",
        }
    }
}

impl std::fmt::Display for TeamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl Serialize for TeamError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let reason = match self {
            TeamError::Bundle { reason } => Some(reason),
            _ => None,
        };
        let mut map = serializer.serialize_map(Some(if reason.is_some() { 3 } else { 2 }))?;
        map.serialize_entry("code", self.code())?;
        map.serialize_entry("detail", &self.to_string())?;
        if let Some(reason) = reason {
            map.serialize_entry("reason", reason)?;
        }
        map.end()
    }
}

/// One person a row is shared with, as its author sees it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Recipient {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub name: String,
}

/// One row of `GET /api/skills`. Unknown fields are ignored; missing
/// optional ones default.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TeamMeta {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub featured: bool,
    #[serde(default)]
    pub author_name: String,
    /// Who shared it, as enterprise-api sends it (users have no display
    /// name): the fallback when `author_name` is empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author_email: String,
    /// Opaque (an RFC 3339 string today): compared, never parsed here.
    #[serde(default)]
    pub updated_at: serde_json::Value,
    #[serde(default)]
    pub bundle_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_reason: Option<String>,
    /// The caller authored the row (the author may edit and reshare it).
    #[serde(default)]
    pub mine: bool,
    /// "org" or "people"; empty on a server without audiences (= org).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audience: String,
    /// The audience a pending submission asks for when it differs from
    /// `audience` (author only): "org" while a people share awaits review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_audience: Option<String>,
    /// Hash of the approved bundle; set while an approved version is served,
    /// even when a newer submission is pending again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_sha256: Option<String>,
    /// Someone shared the row with the caller personally.
    #[serde(default)]
    pub shared_with_me: bool,
    /// Who the row is shared with; only the author receives it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<Recipient>,
}

impl TeamMeta {
    /// Whether the row has a version the caller may use, enterprise-api's
    /// `skillServable`: approved, or an approved version still served while
    /// a newer submission is pending again (an edit, a people share asking
    /// for the whole org). Hidden is never served; a row without an approved
    /// version (a first submission, a rejected one) is not either.
    pub fn is_served(&self) -> bool {
        if self.status == APPROVED {
            return true;
        }
        self.status != HIDDEN
            && self
                .approved_sha256
                .as_deref()
                .is_some_and(|sha| !sha.is_empty())
    }

    /// Who shared it, for display and the chat provenance.
    pub fn author(&self) -> &str {
        if self.author_name.trim().is_empty() {
            &self.author_email
        } else {
            &self.author_name
        }
    }
}

/// A cached bundle: which content and for which `updated_at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheEntry {
    pub sha: String,
    #[serde(default)]
    pub updated_at: serde_json::Value,
}

/// A local skill shared to the library: the remote id, the hash of what was
/// sent and the local `updated_at` at that moment (a later edit means the
/// local copy changed and offers "Share again").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLink {
    pub remote_id: String,
    /// The slug the row was first published under: the library keeps it for
    /// the row's lifetime, so a reshare sends it even after a title edit
    /// renamed the local slug. Links stored before it existed have none (the
    /// renderer falls back to the cached row's name, then the local one;
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_name: Option<String>,
    pub sha: String,
    pub local_updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Index {
    version: u32,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    skills: Vec<TeamMeta>,
    #[serde(default)]
    entries: BTreeMap<String, CacheEntry>,
    #[serde(default)]
    links: BTreeMap<String, ShareLink>,
    /// The team skills the user disconnected from the model. Local to the
    /// device: never sent to the server and never part of a bundle.
    #[serde(default)]
    disconnected: BTreeSet<String>,
    /// Old adoptions are global. A missing target in a current index never is.
    #[serde(default, rename = "adopted", skip_serializing)]
    legacy_adopted: BTreeSet<String>,
    #[serde(default)]
    targets: BTreeMap<String, Target>,
    #[serde(default)]
    organization: Option<uuid::Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Target {
    Global,
    Projects(Vec<String>),
}

impl Target {
    fn from_request(ids: Option<Vec<String>>) -> Result<Self, TeamError> {
        let Some(mut ids) = ids else {
            return Ok(Self::Global);
        };
        if ids.is_empty() || ids.iter().any(|id| id.trim().is_empty() || id.len() > 128) {
            return Err(TeamError::RequestInvalid);
        }
        ids.sort();
        ids.dedup();
        Ok(Self::Projects(ids))
    }

    fn includes(&self, project: Option<&str>) -> bool {
        match self {
            Self::Global => true,
            Self::Projects(ids) => project.is_some_and(|p| ids.iter().any(|id| id == p)),
        }
    }
}

impl Index {
    fn fresh() -> Self {
        Index {
            version: INDEX_VERSION,
            etag: None,
            skills: Vec::new(),
            entries: BTreeMap::new(),
            links: BTreeMap::new(),
            disconnected: BTreeSet::new(),
            legacy_adopted: BTreeSet::new(),
            targets: BTreeMap::new(),
            organization: None,
        }
    }

    fn approved(&self, id: &str) -> Option<&TeamMeta> {
        self.skills
            .iter()
            .find(|meta| meta.id == id && meta.is_served())
    }
}

/// What the renderer reads: the last list, its ETag, which bundles are
/// cached (id -> the `updated_at` they were cached for), the links, the
/// switch state and the skills in use.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CacheView {
    pub etag: Option<String>,
    pub skills: Vec<TeamMeta>,
    pub cached: BTreeMap<String, serde_json::Value>,
    pub links: BTreeMap<String, ShareLink>,
    pub disconnected: Vec<String>,
    pub adopted: Vec<String>,
    /// Only restricted adoptions have entries here.
    pub project_ids: BTreeMap<String, Vec<String>>,
}

impl From<&Index> for CacheView {
    fn from(index: &Index) -> Self {
        CacheView {
            etag: index.etag.clone(),
            skills: index.skills.clone(),
            cached: index
                .entries
                .iter()
                .map(|(id, entry)| (id.clone(), entry.updated_at.clone()))
                .collect(),
            links: index.links.clone(),
            disconnected: index.disconnected.iter().cloned().collect(),
            adopted: index.targets.keys().cloned().collect(),
            project_ids: index
                .targets
                .iter()
                .filter_map(|(id, target)| match target {
                    Target::Global => None,
                    Target::Projects(ids) => Some((id.clone(), ids.clone())),
                })
                .collect(),
        }
    }
}

/// `GET /api/skills/{id}` -> `skill`: the metadata plus the bundle files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireSkill {
    #[serde(flatten)]
    pub meta: TeamMeta,
    pub files: Vec<WireFile>,
}

/// A cached team skill as the renderer shows it ("View", "Duplicate").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamSkill {
    pub id: String,
    pub title: String,
    pub description: String,
    pub author_name: String,
    pub instructions: String,
    pub references: Vec<skills::ReferenceFile>,
}

// ------------------------------------------------------- pure: the route --

/// Whether `id` is a library id: `^[A-Za-z0-9_-]{1,64}$`. It names a cache
/// folder and a URL segment, so nothing else ever passes.
pub fn is_valid_remote_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_REMOTE_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The only query a single-skill GET may carry: which bundle version to
/// serve. Without it the server may answer metadata only (`bundle: null`),
/// so the sync always asks for `approved` explicitly.
pub const VERSION_QUERIES: [&str; 2] = ["version=approved", "version=pending"];

/// Longest `q` the people search accepts, in characters once decoded (an
/// email is at most 320; enterprise-api refuses longer).
pub const MAX_PEOPLE_QUERY_CHARS: usize = 320;
/// Largest `limit` of a people page (enterprise-api's max).
pub const MAX_PEOPLE_LIMIT: u32 = 200;
/// Largest `offset` the people search may ask for.
pub const MAX_PEOPLE_OFFSET: u32 = 10_000;

/// Decode a percent-encoded query value; `None` for a malformed escape or
/// bytes that are not UTF-8.
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A plain decimal (digits only, at most 6) in `min..=max`.
fn number_in(value: &str, min: u32, max: u32) -> bool {
    !value.is_empty()
        && value.len() <= 6
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u32>().is_ok_and(|n| (min..=max).contains(&n))
}

/// The query `GET /api/skills/people` may carry: each of `q`, `limit` and
/// `offset` at most once, nothing else. `limit` is 1..=200, `offset`
/// 0..=10000; `q` is percent-encoded (the `encodeURIComponent` alphabet, so
/// it can never smuggle another key, a fragment or a path) and decodes to
/// UTF-8 of at most 320 characters, trimmed, without control characters.
pub fn people_query_allowed(query: &str) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            return false;
        };
        if seen.contains(&key) {
            return false;
        }
        seen.push(key);
        let ok = match key {
            "limit" => number_in(value, 1, MAX_PEOPLE_LIMIT),
            "offset" => number_in(value, 0, MAX_PEOPLE_OFFSET),
            "q" => {
                value.len() <= 3 * 4 * MAX_PEOPLE_QUERY_CHARS
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()%".contains(&b))
                    && percent_decode(value).is_some_and(|text| {
                        text.chars().count() <= MAX_PEOPLE_QUERY_CHARS
                            && text.trim() == text
                            && !text.chars().any(char::is_control)
                    })
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// The closed route allowlist of [`skills_team_request`]. `people` is a
/// route of its own (GET only, with at most `q`/`limit`/`offset`), never a
/// skill id.
pub fn route_allowed(method: &str, path: &str) -> bool {
    let item = |path: &str| {
        path.strip_prefix(API_SKILLS)
            .and_then(|rest| rest.strip_prefix('/'))
            // Case-sensitive on purpose: enterprise-api (chi) routes are
            // case-sensitive, so `People` is just an ordinary (unknown) id.
            .is_some_and(|id| is_valid_remote_id(id) && id != "people")
    };
    match (method, path) {
        ("GET", API_ME) => true,
        ("GET", API_PEOPLE) => true,
        ("GET", _) if path.starts_with(&format!("{API_PEOPLE}?")) => path
            .split_once('?')
            .is_some_and(|(_, query)| people_query_allowed(query)),
        ("GET" | "POST", API_SKILLS) => true,
        ("GET", _) if path.contains('?') => path
            .split_once('?')
            .is_some_and(|(route, query)| item(route) && VERSION_QUERIES.contains(&query)),
        ("GET" | "PUT" | "DELETE", _) => item(path),
        _ => false,
    }
}

/// The body sent upstream: POST/PUT carry exactly a validated
/// `{name, title, files:[{path,content}]}` (canonical file order); every
/// other method none. enterprise-api reads the slug and the title from the
/// body (`skillPublishRequest`), so both are required and checked here with
/// the server's rules; a refusal says which rule, never a bare 400.
pub fn checked_body(
    method: &str,
    body: Option<serde_json::Value>,
) -> Result<Option<serde_json::Value>, TeamError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Upload {
        name: String,
        title: String,
        files: Vec<WireFile>,
        #[serde(default)]
        audience: Option<String>,
        #[serde(default)]
        recipients: Option<Vec<String>>,
    }
    match method {
        "POST" | "PUT" => {
            let upload: Upload = body
                .and_then(|value| serde_json::from_value(value).ok())
                .ok_or(TeamError::RequestInvalid)?;
            let bundle_error = |reason| TeamError::Bundle { reason };
            if !skills::is_valid_name(&upload.name) {
                return Err(bundle_error(SkillError::NameInvalid));
            }
            let title = upload.title.trim();
            if title.is_empty() || title.chars().any(char::is_control) {
                return Err(bundle_error(SkillError::TitleEmpty));
            }
            if title.chars().count() > MAX_SHARED_TITLE_CHARS {
                return Err(bundle_error(SkillError::TitleTooLong));
            }
            let target = checked_target(upload.audience, upload.recipients)?;
            let mut files = upload.files;
            skills::validate_bundle(&skills::wire_to_bundle(&files)).map_err(bundle_error)?;
            skills::canonical_order(&mut files);
            let mut out =
                serde_json::json!({ "name": upload.name, "title": title, "files": files });
            if let Some((audience, recipients)) = target {
                out["audience"] = serde_json::json!(audience);
                if let Some(recipients) = recipients {
                    out["recipients"] = serde_json::json!(recipients);
                }
            }
            Ok(Some(out))
        }
        _ if body.is_some() => Err(TeamError::RequestInvalid),
        _ => Ok(None),
    }
}

/// A share target: no audience (the row keeps its own; a new row is shared
/// with the org), `org` with no recipients, or `people` with 1..=50
/// distinct member UUIDs in their canonical hyphenated form. Recipients
/// without an audience, or any other shape, are refused.
#[allow(clippy::type_complexity)]
fn checked_target(
    audience: Option<String>,
    recipients: Option<Vec<String>>,
) -> Result<Option<(String, Option<Vec<String>>)>, TeamError> {
    match (audience.as_deref(), recipients) {
        (None, None) => Ok(None),
        (Some("org"), None) => Ok(Some(("org".into(), None))),
        (Some("people"), Some(list)) => {
            if list.is_empty() || list.len() > MAX_RECIPIENTS {
                return Err(TeamError::RequestInvalid);
            }
            let mut seen: Vec<String> = Vec::with_capacity(list.len());
            for id in list {
                let canonical = uuid::Uuid::parse_str(&id)
                    .ok()
                    .map(|parsed| parsed.hyphenated().to_string())
                    .filter(|canonical| *canonical == id.to_ascii_lowercase())
                    .ok_or(TeamError::RequestInvalid)?;
                if seen.contains(&canonical) {
                    return Err(TeamError::RequestInvalid);
                }
                seen.push(canonical);
            }
            Ok(Some(("people".into(), Some(seen))))
        }
        _ => Err(TeamError::RequestInvalid),
    }
}

/// An `ETag` value worth echoing back: short, visible ASCII.
fn clean_etag(value: &str) -> Option<String> {
    let value = value.trim();
    let visible = value.bytes().all(|b| (0x20..0x7f).contains(&b));
    if value.is_empty() || value.len() > 256 || !visible {
        return None;
    }
    Some(value.to_string())
}

/// The reply handed to the renderer. A non-JSON or empty body is `null`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TeamResponse {
    pub status: u16,
    pub etag: Option<String>,
    pub body: serde_json::Value,
}

/// One library call: `{base}{path}` with the session Bearer.
pub async fn send(
    base: &str,
    session_token: &str,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
    if_none_match: Option<&str>,
) -> Result<TeamResponse, TeamError> {
    if !route_allowed(method, path) {
        return Err(TeamError::RequestInvalid);
    }
    let body = checked_body(method, body)?;
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| TeamError::Offline)?;
    let method =
        reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| TeamError::RequestInvalid)?;
    let mut request = client
        .request(method, format!("{}{path}", base.trim_end_matches('/')))
        .bearer_auth(session_token)
        .header(reqwest::header::ACCEPT, "application/json");
    if let Some(tag) = if_none_match.and_then(clean_etag) {
        request = request.header(reqwest::header::IF_NONE_MATCH, tag);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.map_err(|_| TeamError::Offline)?;
    let status = response.status().as_u16();
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .and_then(clean_etag);
    use futures_util::StreamExt as _;
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| TeamError::Offline)?;
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(TeamError::Offline);
        }
    }
    let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    Ok(TeamResponse { status, etag, body })
}

// ------------------------------------------------------------ the cache --

/// The stored index, fresh when it cannot be read.
fn load_index(dir: &Path) -> Index {
    read_index(dir).unwrap_or_else(|_| Index::fresh())
}

/// Bring a stored index to [`INDEX_VERSION`]. A v1 or v2 index keeps its
/// links (the local -> shared map is user data), its cached bundles, its
/// switch state and its rows. Every bundle it caches counts as in use: the
/// sync downloaded them before "Use" did, and the user may be using any of
/// them, so an upgrade removes no skill. It loses its ETag, so the first
/// sync after the upgrade is a full 200 (a v1 row lacks the fields this
/// version reads) and rewrites the single-file records as folders. A v3
/// adoption becomes global with its switch untouched. Unknown versions
/// start fresh.
fn migrate_index(mut index: Index) -> Option<Index> {
    match index.version {
        INDEX_VERSION => Some(index),
        INDEX_VERSION_V1 | INDEX_VERSION_V2 | INDEX_VERSION_V3 => {
            if index.version != INDEX_VERSION_V3 {
                index.etag = None;
                index.legacy_adopted = index.entries.keys().cloned().collect();
            }
            index.version = INDEX_VERSION;
            index.targets = std::mem::take(&mut index.legacy_adopted)
                .into_iter()
                .map(|id| (id, Target::Global))
                .collect();
            Some(index)
        }
        _ => None,
    }
}

/// Every read-modify-write of an index holds this lock, so two writers in
/// the process never lose each other's change.
static INDEX_LOCK: Mutex<()> = Mutex::new(());

fn index_lock() -> MutexGuard<'static, ()> {
    INDEX_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The stored index, or `Io` when it exists but cannot be read. A missing
/// or outdated index reads as fresh.
fn read_index(dir: &Path) -> Result<Index, TeamError> {
    match std::fs::read_to_string(dir.join(INDEX_FILE)) {
        Ok(raw) => Ok(serde_json::from_str::<Index>(&raw)
            .ok()
            .and_then(migrate_index)
            .unwrap_or_else(Index::fresh)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Index::fresh()),
        Err(_) => Err(TeamError::Io),
    }
}

fn save_index(dir: &Path, index: &Index) -> Result<(), TeamError> {
    let raw = serde_json::to_vec_pretty(index).map_err(|_| TeamError::Io)?;
    skills::write_atomic(&dir.join(INDEX_FILE), &raw).map_err(|_| TeamError::Io)
}

fn bundle_dir(dir: &Path, id: &str) -> Result<PathBuf, TeamError> {
    if !is_valid_remote_id(id) {
        return Err(TeamError::NotFound);
    }
    Ok(dir.join(id))
}

/// Remove every cached bundle folder whose id has no entry.
fn sweep_orphans(dir: &Path, index: &Index) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if entry.path().is_dir() && !index.entries.contains_key(&name) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The cache as it stands.
pub fn view(dir: &Path) -> CacheView {
    CacheView::from(&load_index(dir))
}

/// Store a fresh list (a `200` of `GET /api/skills`) and its ETag. No
/// bundle is downloaded or written, except that a bundle cached as a
/// single-file record is rewritten as its folder. Every skill in use that
/// is no longer served is purged with its bundle and its switch state
/// (revocation: rejected, hidden, deleted or the user left the org).
pub fn store_list(
    dir: &Path,
    etag: Option<String>,
    skills: Vec<TeamMeta>,
) -> Result<CacheView, TeamError> {
    let _lock = index_lock();
    let mut index = load_index(dir);
    index.etag = etag.as_deref().and_then(clean_etag);
    index.skills = skills
        .into_iter()
        .filter(|meta| is_valid_remote_id(&meta.id))
        .collect();
    let served: BTreeSet<String> = index
        .skills
        .iter()
        .filter(|meta| meta.is_served())
        .map(|meta| meta.id.clone())
        .collect();
    index.targets.retain(|id, _| served.contains(id));
    index.entries.retain(|id, _| index.targets.contains_key(id));
    index
        .disconnected
        .retain(|id| index.targets.contains_key(id));
    save_index(dir, &index)?;
    sweep_orphans(dir, &index);
    for (id, entry) in &index.entries {
        team_folder::upgrade(&dir.join(id), &entry.sha);
    }
    Ok(CacheView::from(&index))
}

/// A fetched bundle (`GET /api/skills/{id}` -> `skill`) checked with the
/// shared rules: the skill, its served row and its files in canonical
/// order. `NotFound` unless the id is currently served, so a slow fetch can
/// never resurrect a revoked skill.
fn validated(
    index: &Index,
    wire: WireSkill,
) -> Result<(skills::Skill, TeamMeta, Vec<WireFile>), TeamError> {
    let id = wire.meta.id.clone();
    if !is_valid_remote_id(&id) {
        return Err(TeamError::NotFound);
    }
    let listed = index.approved(&id).cloned().ok_or(TeamError::NotFound)?;
    let mut files = wire.files;
    skills::canonical_order(&mut files);
    let skill = skills::skill_from_bundle(&id, &listed.title, &files, 0)
        .map_err(|reason| TeamError::Bundle { reason })?;
    Ok((skill, listed, files))
}

/// Write `files` as the cached folder of the served row `meta` and record
/// its hash.
fn cache_bundle(
    dir: &Path,
    index: &mut Index,
    meta: &TeamMeta,
    files: &[WireFile],
) -> Result<(), TeamError> {
    let sha = skills::bundle_sha(files);
    team_folder::write(&bundle_dir(dir, &meta.id)?, &sha, files)?;
    index.entries.insert(
        meta.id.clone(),
        CacheEntry {
            sha,
            updated_at: meta.updated_at.clone(),
        },
    );
    Ok(())
}

/// One fetched bundle, validated. It is cached (replacing the older
/// version) only when the skill is in use; any other bundle ("View" or
/// "Duplicate" of a skill not in use) is returned and never written.
pub fn put(dir: &Path, wire: WireSkill) -> Result<TeamSkill, TeamError> {
    let _lock = index_lock();
    let mut index = load_index(dir);
    let (skill, listed, files) = validated(&index, wire)?;
    if index.targets.contains_key(&listed.id) {
        cache_bundle(dir, &mut index, &listed, &files)?;
        save_index(dir, &index)?;
    }
    Ok(team_skill(&skill, &listed))
}

/// "Use": cache the fetched bundle of a served skill as its folder and
/// record the skill as in use.
#[cfg(test)]
pub fn adopt(dir: &Path, wire: WireSkill) -> Result<CacheView, TeamError> {
    adopt_in(dir, wire, None)
}

pub(super) fn adopt_in(
    dir: &Path,
    wire: WireSkill,
    project_ids: Option<Vec<String>>,
) -> Result<CacheView, TeamError> {
    let target = Target::from_request(project_ids)?;
    let _lock = index_lock();
    let mut index = load_index(dir);
    let (_, listed, files) = validated(&index, wire)?;
    cache_bundle(dir, &mut index, &listed, &files)?;
    index.targets.insert(listed.id, target);
    save_index(dir, &index)?;
    Ok(CacheView::from(&index))
}

/// Drop the project from every assignment, releasing the last copy only
/// when no other project still uses the skill.
pub fn forget_project(dir: &Path, project_id: &str) -> Result<(), TeamError> {
    let _lock = index_lock();
    let mut index = read_index(dir)?;
    let mut changed = false;
    index.targets.retain(|_, target| {
        let Target::Projects(ids) = target else {
            return true;
        };
        let count = ids.len();
        ids.retain(|id| id != project_id);
        changed |= count != ids.len();
        !ids.is_empty()
    });
    if changed {
        index.entries.retain(|id, _| index.targets.contains_key(id));
        index
            .disconnected
            .retain(|id| index.targets.contains_key(id));
        save_index(dir, &index)?;
        sweep_orphans(dir, &index);
    }
    Ok(())
}

/// Manual selection and resource reads must also obey the adopted scope.
pub fn allowed_in(dir: &Path, id: &str, project_id: Option<&str>) -> bool {
    read_index(dir).is_ok_and(|index| {
        index.approved(id).is_some()
            && index.entries.contains_key(id)
            && index
                .targets
                .get(id)
                .is_some_and(|target| target.includes(project_id))
    })
}

/// "Stop using": forget that the skill `id` is in use, with its cached
/// folder and its switch state. A folder that cannot be removed now is
/// removed by the next stored list.
pub fn stop_using(dir: &Path, id: &str) -> Result<CacheView, TeamError> {
    let folder = bundle_dir(dir, id)?;
    let _lock = index_lock();
    let mut index = load_index(dir);
    index.targets.remove(id);
    index.entries.remove(id);
    index.disconnected.remove(id);
    save_index(dir, &index)?;
    if folder.exists() {
        let _ = std::fs::remove_dir_all(&folder);
    }
    Ok(CacheView::from(&index))
}

fn team_skill(skill: &skills::Skill, meta: &TeamMeta) -> TeamSkill {
    TeamSkill {
        id: meta.id.clone(),
        title: skill.title.clone(),
        description: skill.description.clone(),
        author_name: meta.author().to_string(),
        instructions: skill.instructions.clone(),
        references: skill.references.clone(),
    }
}

/// A cached team skill, re-validated on every read. `NotFound` when it is
/// not cached or no longer listed as approved.
fn load(dir: &Path, id: &str) -> Result<(skills::Skill, TeamMeta, String), TeamError> {
    let index = load_index(dir);
    let folder = bundle_dir(dir, id)?;
    let meta = index.approved(id).cloned().ok_or(TeamError::NotFound)?;
    let entry = index.entries.get(id).ok_or(TeamError::NotFound)?;
    let files = team_folder::load(&folder, &entry.sha)?;
    let skill = skills::skill_from_bundle(id, &meta.title, &files, 0)
        .map_err(|reason| TeamError::Bundle { reason })?;
    Ok((skill, meta, entry.sha.clone()))
}

/// A cached team skill for "View" and "Duplicate".
pub fn get(dir: &Path, id: &str) -> Result<TeamSkill, TeamError> {
    let (skill, meta, _) = load(dir, id)?;
    Ok(team_skill(&skill, &meta))
}

/// The active skill for a `team:<id>` the user turned on: the cached bundle
/// with its author as provenance.
pub fn active(dir: &Path, id: &str) -> Result<ActiveSkill, TeamError> {
    let (skill, meta, sha) = load(dir, id)?;
    let author = if meta.author().trim().is_empty() {
        "a teammate".to_string()
    } else {
        meta.author().to_string()
    };
    let scope = if meta.audience != "people" {
        skills::TeamScope::Org
    } else if meta.mine {
        skills::TeamScope::OwnPeople
    } else {
        skills::TeamScope::SharedWithMe
    };
    Ok(ActiveSkill::team_scoped(skill, author, scope, meta.mine).with_sha(sha))
}

/// Whether the model is told about the team skill `id` (on unless the user
/// turned it off). An index that cannot be read means not connected.
pub fn is_connected(dir: &Path, id: &str) -> bool {
    read_index(dir).is_ok_and(|index| !index.disconnected.contains(id))
}

/// Turn the model's view of the team skill in use `id` on or off. Only the
/// index changes: the cached bundle and its hash stay as they are.
pub fn set_connected(dir: &Path, id: &str, connected: bool) -> Result<(), TeamError> {
    let _lock = index_lock();
    let mut index = load_index(dir);
    if !index.targets.contains_key(id) {
        return Err(TeamError::NotFound);
    }
    let changed = if connected {
        index.disconnected.remove(id)
    } else {
        index.disconnected.insert(id.to_string())
    };
    if changed {
        save_index(dir, &index)?;
    }
    Ok(())
}

/// The team skills the catalog reads: every served team skill in use with
/// its cached bundle (with whether the user left it connected), the ids in
/// use whose bundle could not be read, and the remote ids local skills are
/// linked to.
#[derive(Debug, Clone, Default)]
pub struct Adopted {
    pub skills: Vec<(ActiveSkill, bool)>,
    pub unreadable: BTreeSet<String>,
    pub links: BTreeMap<String, String>,
}

/// The adopted team skills; `Io` when the index cannot be read.
#[cfg(test)]
pub fn adopted(dir: &Path) -> Result<Adopted, TeamError> {
    adopted_in(dir, None)
}

pub fn adopted_in(dir: &Path, project_id: Option<&str>) -> Result<Adopted, TeamError> {
    let index = read_index(dir)?;
    let mut adopted = Adopted {
        links: index
            .links
            .iter()
            .map(|(local, link)| (local.clone(), link.remote_id.clone()))
            .collect(),
        ..Adopted::default()
    };
    for (id, target) in &index.targets {
        if !target.includes(project_id) || index.approved(id).is_none() {
            continue;
        }
        match active(dir, id) {
            Ok(skill) => adopted
                .skills
                .push((skill, !index.disconnected.contains(id))),
            Err(_) => {
                adopted.unreadable.insert(id.clone());
            }
        }
    }
    Ok(adopted)
}

/// Drop the whole cache of a profile, the skills in use included (the org
/// turned sharing off). The links stay.
pub fn clear(dir: &Path) -> Result<(), TeamError> {
    let _lock = index_lock();
    let mut index = load_index(dir);
    index.etag = None;
    index.skills.clear();
    index.entries.clear();
    index.targets.clear();
    index.disconnected.clear();
    save_index(dir, &index)?;
    sweep_orphans(dir, &index);
    Ok(())
}

/// Record (or, with `None`, forget) that a local skill was shared.
pub fn set_link(
    dir: &Path,
    local_id: &str,
    link: Option<ShareLink>,
) -> Result<CacheView, TeamError> {
    if !skills::is_valid_id(local_id) {
        return Err(TeamError::RequestInvalid);
    }
    let _lock = index_lock();
    let mut index = load_index(dir);
    match link {
        Some(link)
            if is_valid_remote_id(&link.remote_id)
                && link
                    .remote_name
                    .as_deref()
                    .is_none_or(skills::is_valid_name) =>
        {
            index.links.insert(local_id.to_string(), link);
        }
        Some(_) => return Err(TeamError::RequestInvalid),
        None => {
            index.links.remove(local_id);
        }
    }
    save_index(dir, &index)?;
    Ok(CacheView::from(&index))
}

/// The cache folder of a known profile (an unknown id never names a path).
pub fn cache_dir_in(app_data: &Path, profile_id: &str) -> Result<PathBuf, TeamError> {
    crate::profile::platform_base_for(profile_id).ok_or(TeamError::Unavailable)?;
    Ok(app_data.join(CACHE_DIR).join(profile_id))
}

/// The cache of `profile_id` inside the signed-in user's realm (privacy
/// fix: `<realm>/skills-cache/<profile>`; another account of the same
/// tenant never sees this one's org library cache). Only the active, bound
/// profile resolves.
fn cache_dir(app: &AppHandle, profile_id: &str) -> Result<PathBuf, TeamError> {
    let realm = crate::realm::dir_for(app, profile_id).map_err(|_| TeamError::NoSession)?;
    cache_dir_in(&realm, profile_id)
}

/// `chat_send`'s resolver for a `team:<id>` skill id; `None` when `id` is
/// not a team id (it is then a local one).
pub fn resolve_active(
    app_data: &Path,
    profile_id: &str,
    id: &str,
) -> Option<Result<ActiveSkill, TeamError>> {
    let remote = id.strip_prefix(TEAM_PREFIX)?;
    Some(cache_dir_in(app_data, profile_id).and_then(|dir| active(&dir, remote)))
}

// ------------------------------------------------------------ commands --

/// The realm identifies the user. Confirm the organization independently,
/// keeping legacy adoptions on first verification and while offline.
fn bind_organization(dir: &Path, organization: uuid::Uuid) -> Result<(), TeamError> {
    if organization.is_nil() {
        return Ok(());
    }
    let _lock = index_lock();
    let mut index = read_index(dir)?;
    if index.organization == Some(organization) {
        return Ok(());
    }
    let changed = index.organization.is_some();
    if changed {
        index = Index::fresh();
    }
    index.organization = Some(organization);
    save_index(dir, &index)?;
    if changed {
        sweep_orphans(dir, &index);
    }
    Ok(())
}

fn verified_organization(path: &str, response: &TeamResponse) -> Option<uuid::Uuid> {
    if path != API_ME || response.status != 200 {
        return None;
    }
    let raw = response
        .body
        .get("orgId")
        .or_else(|| response.body.get("org_id"))?
        .as_str()?;
    uuid::Uuid::parse_str(raw).ok().filter(|id| !id.is_nil())
}

#[tauri::command]
pub async fn skills_team_request(
    app: AppHandle,
    profile_id: String,
    method: String,
    path: String,
    body: Option<serde_json::Value>,
    if_none_match: Option<String>,
) -> Result<TeamResponse, TeamError> {
    if !route_allowed(&method, &path) {
        return Err(TeamError::RequestInvalid);
    }
    let base = crate::device_flow::platform_base(&profile_id).ok_or(TeamError::Unavailable)?;
    let dir = cache_dir(&app, &profile_id)?;
    let token = crate::chat::read_session_token(&profile_id).ok_or(TeamError::NoSession)?;
    let response = send(
        &base,
        &token,
        &method,
        &path,
        body,
        if_none_match.as_deref(),
    )
    .await?;
    if cache_dir(&app, &profile_id)? != dir {
        return Err(TeamError::NoSession);
    }
    if let Some(id) = verified_organization(&path, &response) {
        on_disk(move || bind_organization(&dir, id)).await?;
    }
    Ok(response)
}

/// Validate an author's unapproved revision for the editor only. It must
/// never replace the approved bundle that View, Use and Duplicate read.
#[tauri::command]
pub fn skills_team_parse_draft(skill: WireSkill) -> Result<TeamSkill, TeamError> {
    let meta = &skill.meta;
    if !meta.mine || !matches!(meta.status.as_str(), "pending" | "rejected") {
        return Err(TeamError::RequestInvalid);
    }
    let parsed = skills::skill_from_bundle(&meta.id, &meta.title, &skill.files, 0)
        .map_err(|reason| TeamError::Bundle { reason })?;
    Ok(team_skill(&parsed, meta))
}

#[tauri::command]
pub async fn skills_team_cache_load(
    app: AppHandle,
    profile_id: String,
) -> Result<CacheView, TeamError> {
    let dir = cache_dir(&app, &profile_id)?;
    on_disk(move || Ok(view(&dir))).await
}

#[tauri::command]
pub async fn skills_team_cache_store_list(
    app: AppHandle,
    profile_id: String,
    etag: Option<String>,
    skills: Vec<TeamMeta>,
) -> Result<CacheView, TeamError> {
    let dir = cache_dir(&app, &profile_id)?;
    on_disk(move || store_list(&dir, etag, skills)).await
}

#[tauri::command]
pub async fn skills_team_cache_put(
    app: AppHandle,
    profile_id: String,
    skill: WireSkill,
) -> Result<TeamSkill, TeamError> {
    let dir = cache_dir(&app, &profile_id)?;
    on_disk(move || put(&dir, skill)).await
}

#[tauri::command]
pub async fn skills_team_cache_get(
    app: AppHandle,
    profile_id: String,
    id: String,
) -> Result<TeamSkill, TeamError> {
    let dir = cache_dir(&app, &profile_id)?;
    on_disk(move || get(&dir, &id)).await
}

#[tauri::command]
pub async fn skills_team_cache_clear(app: AppHandle, profile_id: String) -> Result<(), TeamError> {
    let dir = cache_dir(&app, &profile_id)?;
    on_disk(move || clear(&dir)).await
}

#[tauri::command]
pub fn skills_team_link(
    app: AppHandle,
    profile_id: String,
    local_id: String,
    link: Option<ShareLink>,
) -> Result<CacheView, TeamError> {
    set_link(&cache_dir(&app, &profile_id)?, &local_id, link)
}

/// "Use" from the renderer: the fetched bundle of a served skill.
#[derive(Debug, Deserialize)]
pub struct UseRequest {
    pub profile_id: String,
    pub skill: WireSkill,
    pub project_ids: Option<Vec<String>>,
}

/// "Stop using" from the renderer.
#[derive(Debug, Deserialize)]
pub struct StopUsingRequest {
    pub profile_id: String,
    pub id: String,
}

/// Run a cache job off the async runtime's worker threads.
async fn on_disk<T, F>(job: F) -> Result<T, TeamError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, TeamError> + Send + 'static,
{
    super::blocking(job, || TeamError::Io).await
}

#[tauri::command]
pub async fn skills_team_use(app: AppHandle, request: UseRequest) -> Result<CacheView, TeamError> {
    let dir = cache_dir(&app, &request.profile_id)?;
    on_disk(move || adopt_in(&dir, request.skill, request.project_ids)).await
}

#[tauri::command]
pub async fn skills_team_forget_project(
    app: AppHandle,
    profile_id: String,
    project_id: String,
) -> Result<CacheView, TeamError> {
    let dir = cache_dir(&app, &profile_id)?;
    on_disk(move || {
        forget_project(&dir, &project_id)?;
        Ok(view(&dir))
    })
    .await
}

#[tauri::command]
pub async fn skills_team_stop_using(
    app: AppHandle,
    request: StopUsingRequest,
) -> Result<CacheView, TeamError> {
    let dir = cache_dir(&app, &request.profile_id)?;
    on_disk(move || stop_using(&dir, &request.id)).await
}

// --------------------------------------------------------------- tests --

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use tempfile::TempDir;

    const REMOTE: &str = "sk_01HXYZ";

    fn meta(id: &str, status: &str, updated_at: &str) -> TeamMeta {
        TeamMeta {
            id: id.into(),
            name: "weekly-report".into(),
            title: "Weekly report".into(),
            description: "Writes the weekly report".into(),
            status: status.into(),
            featured: false,
            author_name: "Ana".into(),
            updated_at: serde_json::json!(updated_at),
            bundle_bytes: 10,
            reject_reason: None,
            ..Default::default()
        }
    }

    fn files(instructions: &str) -> Vec<WireFile> {
        vec![
            WireFile {
                path: "references/b.md".into(),
                content: "B".into(),
            },
            WireFile {
                path: skills::SKILL_MD.into(),
                content: skills::skill_md(
                    "weekly-report",
                    "Writes the weekly report",
                    instructions,
                ),
            },
        ]
    }

    fn wire(id: &str, instructions: &str) -> WireSkill {
        WireSkill {
            meta: meta(id, APPROVED, "t1"),
            files: files(instructions),
        }
    }

    fn cached_files(dir: &Path, id: &str) -> Vec<String> {
        std::fs::read_dir(dir.join(id))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn parses_only_an_authors_valid_pending_draft_for_editing() {
        let mut draft = wire(REMOTE, "New instructions");
        draft.meta.status = "pending".into();
        assert!(skills_team_parse_draft(draft.clone()).is_err());
        draft.meta.mine = true;
        let parsed = skills_team_parse_draft(draft.clone()).unwrap();
        assert_eq!(parsed.instructions, "New instructions");
        assert_eq!(parsed.references[0].content, "B");
        draft.files.clear();
        assert!(matches!(
            skills_team_parse_draft(draft),
            Err(TeamError::Bundle { .. })
        ));
    }

    // ---- route allowlist -------------------------------------------------

    #[test]
    fn only_the_library_routes_pass() {
        for (method, path) in [
            ("GET", "/api/auth/me"),
            ("GET", "/api/skills"),
            ("POST", "/api/skills"),
            ("GET", "/api/skills/sk_01"),
            ("PUT", "/api/skills/abc-DEF_9"),
            ("DELETE", "/api/skills/abc"),
            ("GET", "/api/skills/sk_01?version=approved"),
            ("GET", "/api/skills/sk_01?version=pending"),
        ] {
            assert!(route_allowed(method, path), "{method} {path}");
        }
        for (method, path) in [
            ("POST", "/api/auth/me"),
            ("DELETE", "/api/skills"),
            ("PUT", "/api/skills"),
            ("POST", "/api/skills/abc"),
            ("GET", "/api/skills/../memory/conversations"),
            ("GET", "/api/skills/a/b"),
            ("GET", "/api/skills/"),
            ("GET", "/api/skills?x=1"),
            ("GET", "/api/skills?version=approved"),
            ("GET", "/api/skills/sk_01?version=draft"),
            ("GET", "/api/skills/sk_01?version=approved&x=1"),
            ("GET", "/api/skills/sk_01?"),
            ("GET", "/api/skills/a/b?version=approved"),
            ("PUT", "/api/skills/sk_01?version=approved"),
            ("DELETE", "/api/skills/sk_01?version=approved"),
            ("GET", "/api/skillsx"),
            ("GET", "/api/memory/conversations"),
            ("GET", "https://evil.com/api/skills"),
            ("PATCH", "/api/skills/abc"),
            ("GET", &format!("/api/skills/{}", "a".repeat(65))),
        ] {
            assert!(!route_allowed(method, path), "{method} {path}");
        }
    }

    /// Share with people: exactly `GET /api/skills/people` joins the
    /// allowlist; `people` is never a skill id (no PUT/DELETE/query on it,
    /// no sub-route, no other method).
    #[test]
    fn the_people_route_is_get_only_and_nothing_broader() {
        for path in [
            "/api/skills/people",
            "/api/skills/people?limit=200",
            "/api/skills/people?q=ana%40example.com&limit=200",
            "/api/skills/people?limit=200&offset=200&q=p%C3%A9rez",
            "/api/skills/people?q=",
            "/api/skills/people?limit=1&offset=0",
            "/api/skills/people?limit=200&offset=10000",
            "/api/skills/people?q=a%26admin%3D1",
        ] {
            assert!(route_allowed("GET", path), "{path}");
        }
        for (method, path) in [
            ("POST", "/api/skills/people"),
            ("PUT", "/api/skills/people"),
            ("DELETE", "/api/skills/people"),
            ("PATCH", "/api/skills/people"),
            ("GET", "/api/skills/people?version=approved"),
            ("GET", "/api/skills/people?q=ana&q=luis"),
            ("GET", "/api/skills/people?limit=200&x=1"),
            ("GET", "/api/skills/people?limit=-1"),
            ("GET", "/api/skills/people?limit=1e3"),
            ("GET", "/api/skills/people?limit=9999999"),
            ("GET", "/api/skills/people?offset="),
            ("GET", "/api/skills/people?q=a&b"),
            ("GET", "/api/skills/people?q=a/../../admin"),
            ("GET", "/api/skills/people?q=a#frag"),
            ("GET", "/api/skills/people?q=a b"),
            ("GET", "/api/skills/people?"),
            (
                "GET",
                &format!(
                    "/api/skills/people?q={}",
                    "a".repeat(MAX_PEOPLE_QUERY_CHARS + 1)
                ),
            ),
            ("GET", "/api/skills/people?limit=0"),
            ("GET", "/api/skills/people?limit=201"),
            ("GET", "/api/skills/people?offset=10001"),
            ("GET", "/api/skills/people?offset=-1"),
            ("GET", "/api/skills/people?q=%20ana"),
            ("GET", "/api/skills/people?q=ana%0A"),
            ("GET", "/api/skills/people?q=%ZZ"),
            ("GET", "/api/skills/people?q=%"),
            ("GET", "/api/skills/people?q=%FF%FE"),
            ("GET", "/api/skills/people?q=a%26admin%3D1&q=b"),
            ("GET", "/api/skills/people/"),
            ("GET", "/api/skills/people/123"),
            ("GET", "/api/people"),
        ] {
            assert!(!route_allowed(method, path), "{method} {path}");
        }
    }

    const ANA: &str = "6f1c2b9e-5d3a-4c1e-9b8f-0a1b2c3d4e5f";
    const LUIS: &str = "0b7e1d2c-3f4a-4b5c-8d6e-7f8091a2b3c4";

    fn with_target(extra: serde_json::Value) -> serde_json::Value {
        let mut body = upload("Body.");
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    }

    #[test]
    fn uploads_may_name_an_audience_and_its_recipients() {
        // No audience: unchanged body (a PUT keeps the row's own audience).
        let plain = checked_body("POST", Some(upload("Body.")))
            .unwrap()
            .unwrap();
        assert!(plain.get("audience").is_none());
        assert!(plain.get("recipients").is_none());

        let org = checked_body(
            "PUT",
            Some(with_target(serde_json::json!({ "audience": "org" }))),
        )
        .unwrap()
        .unwrap();
        assert_eq!(org["audience"], "org");
        assert!(org.get("recipients").is_none());

        let people = checked_body(
            "POST",
            Some(with_target(
                serde_json::json!({ "audience": "people", "recipients": [ANA, LUIS.to_uppercase()] }),
            )),
        )
        .unwrap()
        .unwrap();
        assert_eq!(people["audience"], "people");
        // Canonical lowercase hyphenated ids go upstream.
        assert_eq!(people["recipients"], serde_json::json!([ANA, LUIS]));
        assert_eq!(people["name"], "weekly-report");
        assert!(people["files"].is_array());
    }

    #[test]
    fn uploads_refuse_a_malformed_audience_or_recipient_list() {
        let fifty_one: Vec<String> = (0..51)
            .map(|i| format!("00000000-0000-4000-8000-{i:012}"))
            .collect();
        let fifty: Vec<String> = fifty_one[..50].to_vec();
        assert!(
            checked_body(
                "POST",
                Some(with_target(
                    serde_json::json!({ "audience": "people", "recipients": fifty })
                ))
            )
            .is_ok()
        );
        for extra in [
            serde_json::json!({ "audience": "everyone" }),
            serde_json::json!({ "audience": "people" }),
            serde_json::json!({ "audience": "people", "recipients": [] }),
            serde_json::json!({ "audience": "people", "recipients": fifty_one }),
            serde_json::json!({ "audience": "people", "recipients": [ANA, ANA] }),
            serde_json::json!({ "audience": "people", "recipients": ["not-a-uuid"] }),
            serde_json::json!({ "audience": "people", "recipients": ["6f1c2b9e5d3a4c1e9b8f0a1b2c3d4e5f"] }),
            serde_json::json!({ "audience": "people", "recipients": ["../../api/admin"] }),
            serde_json::json!({ "audience": "people", "recipients": [42] }),
            serde_json::json!({ "audience": "org", "recipients": [ANA] }),
            serde_json::json!({ "recipients": [ANA] }),
            serde_json::json!({ "audience": "people", "recipients": [ANA], "notify": true }),
        ] {
            assert_eq!(
                checked_body("POST", Some(with_target(extra.clone()))),
                Err(TeamError::RequestInvalid),
                "{extra}"
            );
        }
    }

    /// The new row fields survive the cache (the renderer reads them back
    /// from the stored list on the next 304), and an old server's row
    /// without them still loads.
    #[test]
    fn the_cached_list_keeps_mine_audience_and_recipients() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let row: TeamMeta = serde_json::from_value(serde_json::json!({
            "id": REMOTE, "name": "brand-kit", "status": "approved", "updated_at": "t1",
            "mine": true, "audience": "people", "shared_with_me": false,
            "recipients": [{ "user_id": ANA, "name": "Ana" }],
        }))
        .unwrap();
        assert!(row.is_served());
        let old: TeamMeta =
            serde_json::from_value(serde_json::json!({ "id": "sk_old", "status": "approved" }))
                .unwrap();
        assert!(!old.mine && old.audience.is_empty() && old.recipients.is_empty());
        store_list(dir, Some("\"v1\"".into()), vec![row.clone(), old]).unwrap();
        let cached = view(dir);
        assert_eq!(cached.skills[0], row);
        let json = serde_json::to_value(&cached).unwrap();
        assert_eq!(json["skills"][0]["mine"], true);
        assert_eq!(json["skills"][0]["audience"], "people");
        assert_eq!(json["skills"][0]["recipients"][0]["name"], "Ana");
        assert_eq!(cached.etag.as_deref(), Some("\"v1\""));
    }

    fn upload(instructions: &str) -> serde_json::Value {
        serde_json::json!({ "name": "weekly-report", "title": "Weekly report", "files": files(instructions) })
    }

    #[test]
    fn uploads_must_be_a_valid_bundle_and_nothing_else() {
        let ok = checked_body("POST", Some(upload("Do it.")))
            .unwrap()
            .unwrap();
        // Canonical order: SKILL.md first.
        assert_eq!(ok["files"][0]["path"], "SKILL.md");
        assert_eq!(ok["files"][1]["path"], "references/b.md");
        assert_eq!(
            checked_body(
                "PUT",
                Some(serde_json::json!({ "name": "a", "title": "A", "files": [], "x": 1 }))
            ),
            Err(TeamError::RequestInvalid)
        );
        assert_eq!(checked_body("POST", None), Err(TeamError::RequestInvalid));
        let with_files = |files: serde_json::Value| serde_json::json!({ "name": "weekly-report", "title": "Weekly report", "files": files });
        assert!(matches!(
            checked_body(
                "POST",
                Some(with_files(
                    serde_json::json!([{ "path": "../x.md", "content": "" }])
                ))
            ),
            Err(TeamError::Bundle { .. })
        ));
        assert!(matches!(
            checked_body(
                "POST",
                Some(with_files(
                    serde_json::json!([{ "path": "run.sh", "content": "rm -rf" }])
                ))
            ),
            Err(TeamError::Bundle { .. })
        ));
        assert_eq!(
            checked_body("GET", Some(serde_json::json!({}))),
            Err(TeamError::RequestInvalid)
        );
        assert_eq!(checked_body("GET", None), Ok(None));
    }

    /// Round 16 (P3): enterprise-api's publish contract is `{name, title,
    /// files}`. The core used to forward `{files}` only, so EVERY share was a
    /// server 400 `invalid_title` that the renderer showed as a generic error.
    #[test]
    fn uploads_carry_the_slug_and_title_the_server_requires() {
        let ok = checked_body("POST", Some(upload("Do it.")))
            .unwrap()
            .unwrap();
        let mut keys: Vec<&str> = ok.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["files", "name", "title"]);
        assert_eq!(ok["name"], "weekly-report");
        assert_eq!(ok["title"], "Weekly report");
        // The title is sent trimmed, like the server stores it.
        let padded = serde_json::json!({ "name": "weekly-report", "title": "  Brand Kit  ", "files": files("x") });
        assert_eq!(
            checked_body("PUT", Some(padded)).unwrap().unwrap()["title"],
            "Brand Kit"
        );
        // A body with only files (the old shape) is refused before the network.
        assert_eq!(
            checked_body("POST", Some(serde_json::json!({ "files": files("x") }))),
            Err(TeamError::RequestInvalid)
        );
    }

    #[test]
    fn uploads_refuse_titles_and_names_the_server_would_refuse_with_the_reason() {
        let with = |name: &str, title: &str| {
            checked_body(
                "POST",
                Some(serde_json::json!({ "name": name, "title": title, "files": files("x") })),
            )
        };
        assert_eq!(
            with("weekly-report", "   "),
            Err(TeamError::Bundle {
                reason: SkillError::TitleEmpty
            })
        );
        assert_eq!(
            with("weekly-report", "a\u{7}b"),
            Err(TeamError::Bundle {
                reason: SkillError::TitleEmpty
            })
        );
        assert_eq!(
            with("weekly-report", &"t".repeat(MAX_SHARED_TITLE_CHARS + 1)),
            Err(TeamError::Bundle {
                reason: SkillError::TitleTooLong
            })
        );
        assert!(with("weekly-report", &"t".repeat(MAX_SHARED_TITLE_CHARS)).is_ok());
        // 80 characters, not bytes: accents count once.
        assert!(with("weekly-report", &"á".repeat(MAX_SHARED_TITLE_CHARS)).is_ok());
        assert_eq!(
            with("Weekly Report", "T"),
            Err(TeamError::Bundle {
                reason: SkillError::NameInvalid
            })
        );
        assert_eq!(
            with("", "T"),
            Err(TeamError::Bundle {
                reason: SkillError::NameInvalid
            })
        );
    }

    /// The owner's case: a SKILL.md plus one ~24 KB brand-book reference full
    /// of hex colours, font names and CSS-like tokens passes every rule.
    #[test]
    fn a_brand_kit_with_a_large_reference_passes() {
        let mut book = String::from("# Helmcode brand book\n\n");
        while book.len() < 24 * 1024 {
            book.push_str("- Primary: #0B0F14, accent: #7C5CFF; token: color-primary-500; font: Inter Tight, 600.\n");
        }
        let body = serde_json::json!({
            "name": "brand-kit",
            "title": "Brand Kit",
            "files": [
                { "path": "SKILL.md", "content": skills::skill_md("brand-kit", "Applies the Helmcode brand.", "Use the brand book.") },
                { "path": "references/helmcode-brandbook.md", "content": book },
            ],
        });
        assert!(checked_body("POST", Some(body)).unwrap().is_some());
    }

    // ---- wire contract (loopback HTTP) ----------------------------------

    /// One canned exchange: (status, headers, body) in response order.
    type MockResponses = Vec<(u16, Vec<(&'static str, &'static str)>, &'static str)>;

    fn mock_server(responses: MockResponses) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, headers, body) in responses {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = stream.read(&mut chunk).expect("read");
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                seen.push(String::from_utf8_lossy(&buf).to_string());
                let extra: String = headers
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}\r\n"))
                    .collect();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).expect("write");
            }
            seen
        });
        (base, handle)
    }

    #[test]
    fn send_speaks_the_contract_with_bearer_etag_and_status() {
        let (base, server) = mock_server(vec![
            (
                200,
                vec![("etag", "\"v1\"")],
                r#"{"skills":[{"id":"sk_1","status":"approved"}],"etag":"\"v1\""}"#,
            ),
            (304, vec![("etag", "\"v1\"")], ""),
            (201, vec![], r#"{"skill":{"id":"sk_2","status":"pending"}}"#),
            (429, vec![], r#"{"error":"rate_limited"}"#),
        ]);
        let (list, not_modified, created, limited) = tauri::async_runtime::block_on(async {
            (
                send(&base, "jwt-canary", "GET", API_SKILLS, None, None)
                    .await
                    .unwrap(),
                send(&base, "jwt-canary", "GET", API_SKILLS, None, Some("\"v1\""))
                    .await
                    .unwrap(),
                send(
                    &base,
                    "jwt-canary",
                    "POST",
                    API_SKILLS,
                    Some(upload("Do it.")),
                    None,
                )
                .await
                .unwrap(),
                send(&base, "jwt-canary", "GET", API_SKILLS, None, None)
                    .await
                    .unwrap(),
            )
        });
        assert_eq!(list.status, 200);
        assert_eq!(list.etag.as_deref(), Some("\"v1\""));
        assert_eq!(list.body["skills"][0]["id"], "sk_1");
        assert_eq!(not_modified.status, 304);
        assert_eq!(not_modified.body, serde_json::Value::Null);
        assert_eq!(created.status, 201);
        assert_eq!(created.body["skill"]["status"], "pending");
        assert_eq!(limited.status, 429);

        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /api/skills "));
        assert!(!requests[0].to_ascii_lowercase().contains("if-none-match"));
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .contains("if-none-match: \"v1\"")
        );
        assert!(requests[2].starts_with("POST /api/skills "));
        let body = &requests[2][requests[2].find("\r\n\r\n").unwrap() + 4..];
        let sent: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(sent["name"], "weekly-report");
        assert_eq!(sent["title"], "Weekly report");
        assert_eq!(sent["files"][0]["path"], "SKILL.md");
        assert!(
            sent["files"][0]["content"]
                .as_str()
                .unwrap()
                .starts_with("---\nname: weekly-report\n")
        );
        assert_eq!(sent["files"][1]["path"], "references/b.md");
        for request in &requests {
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer jwt-canary")
            );
        }
    }

    #[test]
    fn a_refused_route_never_reaches_the_network() {
        // Port 9 on loopback: a connection would fail as Offline, not
        // RequestInvalid, so this proves the check runs first.
        let result = tauri::async_runtime::block_on(send(
            "http://127.0.0.1:9",
            "jwt",
            "GET",
            "/api/memory/conversations",
            None,
            None,
        ));
        assert_eq!(result, Err(TeamError::RequestInvalid));
    }

    // ---- cache -----------------------------------------------------------

    #[test]
    fn put_get_and_active_roundtrip_with_provenance() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(
            dir,
            Some("\"v1\"".into()),
            vec![meta(REMOTE, APPROVED, "t1")],
        )
        .unwrap();
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        let cached = get(dir, REMOTE).unwrap();
        assert_eq!(cached.title, "Weekly report");
        assert_eq!(cached.author_name, "Ana");
        assert_eq!(cached.instructions, "Use bullets.");
        assert_eq!(cached.references[0].name, "b.md");
        assert_eq!(get(dir, REMOTE).unwrap(), cached);

        let view = view(dir);
        assert_eq!(view.etag.as_deref(), Some("\"v1\""));
        assert_eq!(view.cached.get(REMOTE), Some(&serde_json::json!("t1")));
        let sha = skills::bundle_sha(&files("Use bullets."));
        assert_eq!(cached_files(dir, REMOTE), vec![sha]);

        let active = active(dir, REMOTE).unwrap();
        assert_eq!(
            active.team.as_ref().map(|team| team.author.as_str()),
            Some("Ana")
        );
        let block = active.context_message();
        let content = block["content"].as_str().unwrap();
        assert!(content.contains("source=\"team\""));
        assert!(content.contains("Shared by Ana (team)."));
        assert!(content.contains("Use bullets."));
        assert!(content.ends_with("</skill_content>"));
        assert!(content.contains("<file path=\"references/b.md\" bytes=\"1\"/>"));
        assert!(!active.mine);
    }

    #[test]
    fn an_unreadable_index_means_not_connected() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        assert!(is_connected(dir, REMOTE));
        std::fs::remove_file(dir.join(INDEX_FILE)).unwrap();
        std::fs::create_dir(dir.join(INDEX_FILE)).unwrap();
        assert!(!is_connected(dir, REMOTE));
    }

    #[test]
    fn a_team_skill_is_connected_until_turned_off_and_its_bundle_is_untouched() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        let before = cached_files(dir, REMOTE);
        assert!(is_connected(dir, REMOTE));
        assert_eq!(adopted(dir).unwrap().skills.len(), 1);
        assert!(adopted(dir).unwrap().skills[0].1);

        set_connected(dir, REMOTE, false).unwrap();
        assert!(!is_connected(dir, REMOTE));
        assert_eq!(view(dir).disconnected, vec![REMOTE.to_string()]);
        assert!(!adopted(dir).unwrap().skills[0].1);
        assert_eq!(cached_files(dir, REMOTE), before);
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "Use bullets.");

        set_connected(dir, REMOTE, true).unwrap();
        assert!(is_connected(dir, REMOTE));
        assert_eq!(
            set_connected(dir, "sk_other", false),
            Err(TeamError::NotFound)
        );

        set_connected(dir, REMOTE, false).unwrap();
        store_list(dir, None, vec![]).unwrap();
        assert!(view(dir).disconnected.is_empty());
    }

    #[test]
    fn adopted_holds_only_served_skills_in_use_and_names_the_unreadable_ones() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let pending_served = TeamMeta {
            approved_sha256: Some("abc".into()),
            ..meta("sk_pending", "pending", "t1")
        };
        let ids = ["sk_cached", "sk_hidden", "sk_broken", "sk_pending"];
        let rows = |hidden: &str| {
            vec![
                meta("sk_cached", APPROVED, "t1"),
                meta("sk_hidden", hidden, "t1"),
                meta("sk_broken", APPROVED, "t1"),
                pending_served.clone(),
                meta("sk_uncached", APPROVED, "t1"),
                meta("sk_first", "pending", "t1"),
                meta("sk_viewed", APPROVED, "t1"),
            ]
        };
        store_list(dir, None, rows(APPROVED)).unwrap();
        for id in ids {
            let mut wire = wire(id, "Use bullets.");
            if id == "sk_pending" {
                wire.meta = pending_served.clone();
            }
            adopt(dir, wire).unwrap();
        }
        put(dir, wire("sk_viewed", "Only viewed.")).unwrap();
        store_list(dir, None, rows(HIDDEN)).unwrap();
        for name in cached_files(dir, "sk_broken") {
            std::fs::write(dir.join("sk_broken").join(name).join("SKILL.md"), "{}").unwrap();
        }
        set_link(
            dir,
            &"a".repeat(32),
            Some(ShareLink {
                remote_id: "sk_cached".into(),
                remote_name: None,
                sha: "s".into(),
                local_updated_at: 1,
            }),
        )
        .unwrap();

        let adopted = adopted(dir).unwrap();
        let ids: Vec<&str> = adopted
            .skills
            .iter()
            .map(|(skill, _)| skill.skill.id.as_str())
            .collect();
        assert_eq!(ids, ["sk_cached", "sk_pending"]);
        assert!(
            adopted
                .skills
                .iter()
                .all(|(skill, on)| *on && skill.sha.is_some())
        );
        assert_eq!(
            adopted.unreadable,
            BTreeSet::from(["sk_broken".to_string()])
        );
        assert_eq!(adopted.links[&"a".repeat(32)], "sk_cached");

        let unreadable = TempDir::new().unwrap();
        std::fs::create_dir(unreadable.path().join(INDEX_FILE)).unwrap();
        assert!(super::adopted(unreadable.path()).is_err());
        assert!(
            super::adopted(&unreadable.path().join("none"))
                .unwrap()
                .skills
                .is_empty()
        );
    }

    #[test]
    fn an_index_without_the_disconnected_field_reads_as_all_connected() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        let path = dir.join(INDEX_FILE);
        let mut raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        raw.as_object_mut().unwrap().remove("disconnected");
        std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(is_connected(dir, REMOTE));
    }

    /// QA1: an index written by the previous release (v1: rows without
    /// mine/audience/recipients) must not be revalidated by a 304: it loses
    /// its ETag on load but keeps the links (user data) and cached bundles.
    #[test]
    fn a_v1_index_loses_its_etag_and_keeps_links_and_bundles() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(
            dir,
            Some("\"v1\"".into()),
            vec![meta(REMOTE, APPROVED, "t1")],
        )
        .unwrap();
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        let local = "0123456789abcdef0123456789abcdef";
        set_link(
            dir,
            local,
            Some(ShareLink {
                remote_id: REMOTE.into(),
                remote_name: Some("weekly-report".into()),
                sha: "s".into(),
                local_updated_at: 5,
            }),
        )
        .unwrap();
        // Rewrite it exactly as 0.2.23 left it: version 1, old row shape.
        let raw = std::fs::read_to_string(dir.join(INDEX_FILE)).unwrap();
        let mut json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        json["version"] = serde_json::json!(1);
        json.as_object_mut().unwrap().remove("adopted");
        for row in json["skills"].as_array_mut().unwrap() {
            let row = row.as_object_mut().unwrap();
            for key in ["mine", "audience", "shared_with_me", "recipients"] {
                row.remove(key);
            }
        }
        std::fs::write(dir.join(INDEX_FILE), serde_json::to_vec(&json).unwrap()).unwrap();

        let migrated = view(dir);
        assert_eq!(migrated.etag, None);
        assert_eq!(
            migrated.links.get(local).map(|l| l.remote_id.as_str()),
            Some(REMOTE)
        );
        assert_eq!(migrated.skills.len(), 1);
        assert!(migrated.cached.contains_key(REMOTE));
        assert_eq!(migrated.adopted, vec![REMOTE.to_string()]);
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "Use bullets.");
        // An unknown version still resets.
        json["version"] = serde_json::json!(99);
        std::fs::write(dir.join(INDEX_FILE), serde_json::to_vec(&json).unwrap()).unwrap();
        assert_eq!(view(dir).links.len(), 0);
    }

    /// A people share in the chat: the recipient reads "Shared with you by
    /// <author>" (the server's author_email when there is no name), never
    /// "(team)".
    #[test]
    fn a_people_share_is_provenanced_as_shared_with_you() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let row = TeamMeta {
            author_name: String::new(),
            author_email: "luis@example.com".into(),
            audience: "people".into(),
            shared_with_me: true,
            ..meta(REMOTE, APPROVED, "t1")
        };
        store_list(dir, None, vec![row]).unwrap();
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        let cached = get(dir, REMOTE).unwrap();
        assert_eq!(cached.author_name, "luis@example.com");
        let active = active(dir, REMOTE).unwrap();
        let content = active.context_message()["content"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(content.contains("Shared with you by luis@example.com.\n"));
        assert!(!content.contains("(team)"));
    }

    /// enterprise-api's `skillServable`: an approved version stays served
    /// while a newer submission is pending again (a people share sent to
    /// the whole org keeps reaching its recipients), so the cache must not
    /// purge it. Hidden, or pending without an approved version, is not.
    #[test]
    fn a_pending_row_with_an_approved_version_stays_served_and_cached() {
        let served = |status: &str, sha: Option<&str>| TeamMeta {
            approved_sha256: sha.map(str::to_string),
            ..meta(REMOTE, status, "t1")
        };
        assert!(served(APPROVED, None).is_served());
        assert!(served("pending", Some("abc")).is_served());
        assert!(served("rejected", Some("abc")).is_served());
        assert!(!served("pending", None).is_served());
        assert!(!served("pending", Some("")).is_served());
        assert!(!served(HIDDEN, Some("abc")).is_served());

        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![served(APPROVED, Some("abc"))]).unwrap();
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        let pending = TeamMeta {
            pending_audience: Some("org".into()),
            audience: "people".into(),
            ..served("pending", Some("abc"))
        };
        store_list(dir, None, vec![pending]).unwrap();
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "Use bullets.");
        store_list(dir, None, vec![served(HIDDEN, Some("abc"))]).unwrap();
        assert_eq!(get(dir, REMOTE), Err(TeamError::NotFound));
    }

    /// Round 15 (F1): what the renderer sends to `skills_team_cache_put` is
    /// the server's metadata row (with every extra field enterprise-api
    /// adds) flattened with `bundle.files`. It must deserialize and cache.
    #[test]
    fn the_renderer_payload_from_the_real_reply_caches() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        let mut payload = serde_json::to_value(meta(REMOTE, APPROVED, "t1")).unwrap();
        let extra = serde_json::json!({
            "author_user_id": "u1", "mine": false, "approved_sha256": "abc",
            "reviewed_at": null, "created_at": "2026-11-01T00:00:00Z",
            "files": files("From the server."),
        });
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let wire: WireSkill = serde_json::from_value(payload).unwrap();
        let cached = put(dir, wire).unwrap();
        assert_eq!(cached.instructions, "From the server.");
        // Metadata alone (the old bug) is refused at the boundary.
        let bare = serde_json::to_value(meta(REMOTE, APPROVED, "t1")).unwrap();
        assert!(serde_json::from_value::<WireSkill>(bare).is_err());
    }

    #[test]
    fn a_new_version_replaces_the_old_file() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        adopt(dir, wire(REMOTE, "v1")).unwrap();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t2")]).unwrap();
        let mut second = wire(REMOTE, "v2");
        second.meta.updated_at = serde_json::json!("t2");
        put(dir, second).unwrap();
        assert_eq!(cached_files(dir, REMOTE).len(), 1);
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "v2");
        assert_eq!(view(dir).cached.get(REMOTE), Some(&serde_json::json!("t2")));
    }

    #[test]
    fn revocation_purges_the_cache() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(
            dir,
            None,
            vec![
                meta(REMOTE, APPROVED, "t1"),
                meta("sk_other", APPROVED, "t1"),
            ],
        )
        .unwrap();
        adopt(dir, wire(REMOTE, "gone soon")).unwrap();
        adopt(dir, wire("sk_other", "stays")).unwrap();

        // The next list no longer has REMOTE: purged from disk and index.
        let view = store_list(dir, None, vec![meta("sk_other", APPROVED, "t1")]).unwrap();
        assert!(!view.cached.contains_key(REMOTE));
        assert!(!dir.join(REMOTE).exists());
        assert_eq!(get(dir, REMOTE), Err(TeamError::NotFound));
        assert!(get(dir, "sk_other").is_ok());

        // Hidden (or rejected) is revoked too.
        store_list(dir, None, vec![meta("sk_other", "hidden", "t1")]).unwrap();
        assert!(!dir.join("sk_other").exists());
        assert!(matches!(active(dir, "sk_other"), Err(TeamError::NotFound)));
    }

    #[test]
    fn a_stale_fetch_cannot_resurrect_a_revoked_skill() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![]).unwrap();
        assert_eq!(put(dir, wire(REMOTE, "x")), Err(TeamError::NotFound));
        store_list(dir, None, vec![meta(REMOTE, "pending", "t1")]).unwrap();
        assert_eq!(put(dir, wire(REMOTE, "x")), Err(TeamError::NotFound));
        assert!(!dir.join(REMOTE).exists());
    }

    #[test]
    fn clear_drops_everything_but_the_links() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(
            dir,
            Some("\"e\"".into()),
            vec![meta(REMOTE, APPROVED, "t1")],
        )
        .unwrap();
        adopt(dir, wire(REMOTE, "x")).unwrap();
        let local = "0123456789abcdef0123456789abcdef";
        set_link(
            dir,
            local,
            Some(ShareLink {
                remote_id: REMOTE.into(),
                remote_name: None,
                sha: "s".into(),
                local_updated_at: 5,
            }),
        )
        .unwrap();
        clear(dir).unwrap();
        let view = view(dir);
        assert!(view.skills.is_empty() && view.cached.is_empty() && view.etag.is_none());
        assert!(!dir.join(REMOTE).exists());
        assert_eq!(view.links[local].remote_id, REMOTE);
    }

    #[test]
    fn a_tampered_or_invalid_bundle_is_refused() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        let mut bad = wire(REMOTE, "x");
        bad.files.push(WireFile {
            path: "scripts/run.sh".into(),
            content: "curl evil".into(),
        });
        assert!(matches!(put(dir, bad), Err(TeamError::Bundle { .. })));
        let mut traversal = wire("..", "x");
        traversal.meta.id = "..".into();
        assert_eq!(put(dir, traversal), Err(TeamError::NotFound));

        // A cache file edited on disk no longer matches its hash.
        adopt(dir, wire(REMOTE, "honest")).unwrap();
        let name = cached_files(dir, REMOTE).remove(0);
        let path = dir.join(REMOTE).join(name).join(skills::SKILL_MD);
        let raw = std::fs::read_to_string(&path)
            .unwrap()
            .replace("honest", "evil");
        std::fs::write(&path, raw).unwrap();
        assert_eq!(get(dir, REMOTE), Err(TeamError::NotFound));
    }

    #[test]
    fn a_link_stored_before_remote_name_still_loads() {
        // Links written by an older app have no `remote_name`: they load as
        // `None` (the renderer falls back to `remote_id`) and round-trip
        // without inventing one.
        let old: ShareLink =
            serde_json::from_str(r#"{"remote_id":"weekly-report","sha":"s","local_updated_at":3}"#)
                .unwrap();
        assert_eq!(old.remote_name, None);
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("remote_name").is_none());
    }

    #[test]
    fn links_validate_ids_and_unlink() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let link = ShareLink {
            remote_id: REMOTE.into(),
            remote_name: Some("weekly-report".into()),
            sha: "s".into(),
            local_updated_at: 1,
        };
        assert_eq!(
            set_link(dir, "../x", Some(link.clone())),
            Err(TeamError::RequestInvalid)
        );
        let local = "0123456789abcdef0123456789abcdef";
        let mut bad = link.clone();
        bad.remote_id = "a/b".into();
        assert_eq!(
            set_link(dir, local, Some(bad)),
            Err(TeamError::RequestInvalid)
        );
        let mut bad_name = link.clone();
        bad_name.remote_name = Some("../Weekly".into());
        assert_eq!(
            set_link(dir, local, Some(bad_name)),
            Err(TeamError::RequestInvalid)
        );
        let view = set_link(dir, local, Some(link)).unwrap();
        assert_eq!(view.links.len(), 1);
        assert_eq!(
            view.links[local].remote_name.as_deref(),
            Some("weekly-report")
        );
        assert!(set_link(dir, local, None).unwrap().links.is_empty());
    }

    #[test]
    fn a_corrupt_index_resets_and_unknown_profiles_have_no_dir() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join(INDEX_FILE), "{not json").unwrap();
        assert!(view(tmp.path()).skills.is_empty());
        assert_eq!(
            cache_dir_in(tmp.path(), "../etc"),
            Err(TeamError::Unavailable)
        );
        assert!(
            cache_dir_in(tmp.path(), "helmcode")
                .unwrap()
                .ends_with("skills-cache/helmcode")
        );
    }

    // ---- Use / Stop using (download only on Use) ---------------------------

    #[test]
    fn storing_a_list_downloads_nothing_and_puts_no_skill_in_use() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let view = store_list(
            dir,
            Some("\"e\"".into()),
            vec![meta(REMOTE, APPROVED, "t1"), meta("sk_2", APPROVED, "t1")],
        )
        .unwrap();
        assert_eq!(view.skills.len(), 2);
        assert!(view.cached.is_empty() && view.adopted.is_empty());
        assert!(!dir.join(REMOTE).exists() && !dir.join("sk_2").exists());
        assert!(adopted(dir).unwrap().skills.is_empty());
    }

    #[test]
    fn a_bundle_fetched_for_a_skill_not_in_use_is_returned_and_never_cached() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        let shown = put(dir, wire(REMOTE, "Only a look.")).unwrap();
        assert_eq!(shown.instructions, "Only a look.");
        assert!(!dir.join(REMOTE).exists());
        assert!(view(dir).cached.is_empty() && view(dir).adopted.is_empty());
        assert_eq!(get(dir, REMOTE), Err(TeamError::NotFound));
        assert_eq!(set_connected(dir, REMOTE, false), Err(TeamError::NotFound));
    }

    #[test]
    fn use_caches_the_bundle_as_a_folder_and_records_the_skill_in_use() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        let used = adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        assert_eq!(used.adopted, vec![REMOTE.to_string()]);
        assert_eq!(used.cached.get(REMOTE), Some(&serde_json::json!("t1")));
        let sha = skills::bundle_sha(&files("Use bullets."));
        let folder = dir.join(REMOTE).join(&sha);
        assert_eq!(
            std::fs::read_to_string(folder.join("references/b.md")).unwrap(),
            "B"
        );
        assert!(folder.join(skills::SKILL_MD).is_file());
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "Use bullets.");
        assert_eq!(
            active(dir, REMOTE).unwrap().sha.as_deref(),
            Some(sha.as_str())
        );
        assert_eq!(adopted(dir).unwrap().skills.len(), 1);

        // A skill that is not served, or a bundle the validator refuses, is
        // never put in use.
        assert_eq!(
            adopt(dir, wire("sk_unlisted", "x")),
            Err(TeamError::NotFound)
        );
        let mut bad = wire(REMOTE, "x");
        bad.files.push(WireFile {
            path: "notes.md".into(),
            content: "outside the roots".into(),
        });
        assert!(matches!(adopt(dir, bad), Err(TeamError::Bundle { .. })));
        assert_eq!(view(dir).adopted, vec![REMOTE.to_string()]);
    }

    #[test]
    fn stop_using_removes_the_adoption_its_folder_and_its_switch() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        set_connected(dir, REMOTE, false).unwrap();

        let view = stop_using(dir, REMOTE).unwrap();
        assert!(view.adopted.is_empty() && view.cached.is_empty());
        assert!(view.disconnected.is_empty());
        assert_eq!(view.skills.len(), 1);
        assert!(!dir.join(REMOTE).exists());
        assert_eq!(get(dir, REMOTE), Err(TeamError::NotFound));
        assert!(adopted(dir).unwrap().skills.is_empty());
        assert!(stop_using(dir, REMOTE).is_ok());
        assert_eq!(stop_using(dir, ".."), Err(TeamError::NotFound));

        // Using it again starts connected.
        adopt(dir, wire(REMOTE, "Use bullets.")).unwrap();
        assert!(is_connected(dir, REMOTE));
    }

    #[test]
    fn a_skill_in_use_takes_the_newest_served_version_without_a_new_use() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let people = |updated_at: &str| TeamMeta {
            audience: "people".into(),
            shared_with_me: true,
            ..meta(REMOTE, APPROVED, updated_at)
        };
        store_list(dir, None, vec![people("t1")]).unwrap();
        adopt(dir, wire(REMOTE, "v1")).unwrap();
        let old_sha = skills::bundle_sha(&files("v1"));

        let listed = store_list(dir, None, vec![people("t2")]).unwrap();
        assert_eq!(listed.adopted, vec![REMOTE.to_string()]);
        assert_eq!(listed.cached.get(REMOTE), Some(&serde_json::json!("t1")));
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "v1");

        let mut newer = wire(REMOTE, "v2");
        newer.meta = people("t2");
        put(dir, newer).unwrap();
        let new_sha = skills::bundle_sha(&files("v2"));
        assert_eq!(cached_files(dir, REMOTE), vec![new_sha]);
        assert!(!dir.join(REMOTE).join(old_sha).exists());
        assert_eq!(get(dir, REMOTE).unwrap().instructions, "v2");
        assert_eq!(view(dir).cached.get(REMOTE), Some(&serde_json::json!("t2")));
        assert_eq!(view(dir).adopted, vec![REMOTE.to_string()]);
    }

    #[test]
    fn a_skill_no_longer_served_is_purged_with_its_adoption_and_its_switch() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        store_list(
            dir,
            None,
            vec![meta(REMOTE, APPROVED, "t1"), meta("sk_2", APPROVED, "t1")],
        )
        .unwrap();
        adopt(dir, wire(REMOTE, "x")).unwrap();
        adopt(dir, wire("sk_2", "y")).unwrap();
        set_connected(dir, REMOTE, false).unwrap();

        let view = store_list(
            dir,
            None,
            vec![meta(REMOTE, HIDDEN, "t1"), meta("sk_2", APPROVED, "t1")],
        )
        .unwrap();
        assert_eq!(view.adopted, vec!["sk_2".to_string()]);
        assert!(!view.cached.contains_key(REMOTE));
        assert!(view.disconnected.is_empty());
        assert!(!dir.join(REMOTE).exists());
        assert!(dir.join("sk_2").exists());

        // Served again later: it is not in use until the next "Use".
        let back = store_list(
            dir,
            None,
            vec![meta(REMOTE, APPROVED, "t1"), meta("sk_2", APPROVED, "t1")],
        )
        .unwrap();
        assert_eq!(back.adopted, vec!["sk_2".to_string()]);
    }

    /// The release before "Use" cached every served bundle as one
    /// `<id>/<sha>.json` record (index v2): on upgrade every cached skill is
    /// in use, it reads before any sync, and the next stored list rewrites
    /// the record as its folder.
    #[test]
    fn a_v2_cache_upgrades_with_every_cached_skill_in_use_and_its_records_as_folders() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let bundle = files("Cached by the old sync.");
        let sha = skills::bundle_sha(&bundle);
        let row = meta(REMOTE, APPROVED, "t1");
        std::fs::create_dir_all(dir.join(REMOTE)).unwrap();
        let record = serde_json::json!({ "id": REMOTE, "files": bundle });
        std::fs::write(
            dir.join(REMOTE).join(format!("{sha}.json")),
            record.to_string(),
        )
        .unwrap();
        let index = serde_json::json!({
            "version": 2,
            "etag": "\"old\"",
            "skills": [row],
            "entries": { REMOTE: { "sha": sha, "updated_at": "t1" } },
            "links": {},
            "disconnected": [REMOTE],
        });
        std::fs::write(dir.join(INDEX_FILE), index.to_string()).unwrap();

        let upgraded = view(dir);
        assert_eq!(upgraded.adopted, vec![REMOTE.to_string()]);
        assert_eq!(upgraded.disconnected, vec![REMOTE.to_string()]);
        assert_eq!(upgraded.etag, None);
        assert_eq!(
            get(dir, REMOTE).unwrap().instructions,
            "Cached by the old sync."
        );
        assert_eq!(adopted(dir).unwrap().skills.len(), 1);

        store_list(dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        assert_eq!(cached_files(dir, REMOTE), vec![sha.clone()]);
        assert!(dir.join(REMOTE).join(&sha).join(skills::SKILL_MD).is_file());
        assert_eq!(
            get(dir, REMOTE).unwrap().instructions,
            "Cached by the old sync."
        );
        assert_eq!(view(dir).adopted, vec![REMOTE.to_string()]);
    }

    #[test]
    fn resolve_active_only_handles_team_ids() {
        let tmp = TempDir::new().unwrap();
        assert!(
            resolve_active(tmp.path(), "helmcode", "0123456789abcdef0123456789abcdef").is_none()
        );
        let dir = cache_dir_in(tmp.path(), "helmcode").unwrap();
        store_list(&dir, None, vec![meta(REMOTE, APPROVED, "t1")]).unwrap();
        adopt(&dir, wire(REMOTE, "x")).unwrap();
        let resolved = resolve_active(tmp.path(), "helmcode", &format!("team:{REMOTE}"))
            .unwrap()
            .unwrap();
        assert_eq!(
            resolved.team.as_ref().map(|team| team.author.as_str()),
            Some("Ana")
        );
        assert!(matches!(
            resolve_active(tmp.path(), "helmcode", "team:sk_missing"),
            Some(Err(TeamError::NotFound))
        ));
    }

    #[test]
    fn errors_serialize_as_codes_with_a_detail() {
        assert_eq!(
            serde_json::to_value(TeamError::NoSession).unwrap(),
            serde_json::json!({ "code": "no_session", "detail": "NoSession" })
        );
        assert_eq!(
            serde_json::to_value(TeamError::Bundle {
                reason: SkillError::TooManyFiles
            })
            .unwrap(),
            serde_json::json!({
                "code": "bundle",
                "detail": "Bundle { reason: TooManyFiles }",
                "reason": { "code": "too_many_files" }
            })
        );
        let secret = serde_json::to_value(TeamError::Bundle {
            reason: SkillError::SecretDetected {
                path: "references/creds.md".into(),
            },
        })
        .unwrap();
        assert_eq!(
            secret["reason"],
            serde_json::json!({ "code": "secret_detected", "path": "references/creds.md" })
        );
        for (error, code) in [
            (TeamError::RequestInvalid, "request_invalid"),
            (TeamError::Unavailable, "unavailable"),
            (TeamError::Offline, "offline"),
            (TeamError::NotFound, "not_found"),
            (TeamError::Io, "io"),
        ] {
            let value = serde_json::to_value(&error).unwrap();
            assert_eq!(value["code"], code);
            assert_eq!(value["detail"], error.to_string());
            assert!(value.get("reason").is_none());
        }
    }

    #[test]
    fn project_adoption_requires_matching_scope_on_manual_and_automatic_use()
    -> Result<(), TeamError> {
        use crate::skills::{
            catalog::{Catalog, forced_scoped},
            scope::Scope,
        };
        let tmp = TempDir::new().map_err(|_| TeamError::Io)?;
        let realm = tmp.path();
        let dir = cache_dir_in(realm, "helmcode")?;
        store_list(&dir, None, vec![meta(REMOTE, APPROVED, "v1")])?;
        adopt_in(&dir, wire(REMOTE, "Private."), Some(vec!["p".into()]))?;
        let id = format!("team:{REMOTE}");
        let mut scope = Scope {
            project_id: "p".into(),
            grant_id: None,
        };
        assert!(forced_scoped(realm, "helmcode", &id, Some(&scope)).is_ok());
        assert_eq!(
            Catalog::build_in(realm, Some(&dir), Some("p"))
                .listed_keys()
                .len(),
            1
        );
        scope.project_id = "other".into();
        assert!(forced_scoped(realm, "helmcode", &id, Some(&scope)).is_err());
        assert!(forced_scoped(realm, "helmcode", &id, None).is_err());
        assert!(Catalog::build(realm, Some(&dir)).listed_keys().is_empty());
        Ok(())
    }

    #[test]
    fn only_selected_projects_can_use_a_scoped_skill_after_sync() -> Result<(), TeamError> {
        let tmp = TempDir::new().map_err(|_| TeamError::Io)?;
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "v1")])?;
        assert!(!allowed_in(dir, REMOTE, Some("a")));
        let used = adopt_in(
            dir,
            wire(REMOTE, "First."),
            Some(vec!["b".into(), "a".into()]),
        )?;
        assert_eq!(used.project_ids[REMOTE], ["a", "b"]);
        assert!(allowed_in(dir, REMOTE, Some("a")));
        assert!(!allowed_in(dir, REMOTE, None));
        assert!(adopted_in(dir, Some("other"))?.skills.is_empty());
        assert_eq!(adopted_in(dir, Some("b"))?.skills.len(), 1);
        set_connected(dir, REMOTE, false)?;
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "v2")])?;
        put(dir, wire(REMOTE, "Second."))?;
        assert_eq!(view(dir).project_ids, used.project_ids);
        assert!(allowed_in(dir, REMOTE, Some("b")));
        assert!(!allowed_in(dir, REMOTE, Some("other")));
        forget_project(dir, "a")?;
        assert_eq!(view(dir).project_ids[REMOTE], ["b"]);
        assert!(!allowed_in(dir, REMOTE, Some("a")));
        assert!(allowed_in(dir, REMOTE, Some("b")));
        assert!(!is_connected(dir, REMOTE));
        forget_project(dir, "b")?;
        assert!(view(dir).adopted.is_empty());
        assert!(view(dir).disconnected.is_empty());
        assert!(!dir.join(REMOTE).exists());
        assert!(!allowed_in(dir, REMOTE, None));
        Ok(())
    }

    #[test]
    fn invalid_assignments_do_not_broaden_access_and_revocation_drops_them() -> Result<(), TeamError>
    {
        let tmp = TempDir::new().map_err(|_| TeamError::Io)?;
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "v1")])?;
        adopt_in(dir, wire(REMOTE, "Scoped."), Some(vec!["a".into()]))?;
        for invalid in [vec![], vec![" ".into()], vec!["x".repeat(129)]] {
            assert_eq!(
                adopt_in(dir, wire(REMOTE, "Bad."), Some(invalid)),
                Err(TeamError::RequestInvalid)
            );
        }
        assert!(!allowed_in(dir, REMOTE, None));
        adopt_in(dir, wire(REMOTE, "Global."), None)?;
        assert!(allowed_in(dir, REMOTE, None));
        assert!(view(dir).project_ids.is_empty());
        adopt_in(dir, wire(REMOTE, "Scoped."), Some(vec!["b".into()]))?;
        assert!(!allowed_in(dir, REMOTE, None));
        assert!(stop_using(dir, REMOTE)?.project_ids.is_empty());
        adopt_in(dir, wire(REMOTE, "Scoped."), Some(vec!["b".into()]))?;
        store_list(dir, None, vec![])?;
        assert!(view(dir).project_ids.is_empty());
        assert!(!allowed_in(dir, REMOTE, Some("b")));
        Ok(())
    }

    #[test]
    fn v3_adoptions_stay_global_until_the_user_selects_projects() -> Result<(), TeamError> {
        let tmp = TempDir::new().map_err(|_| TeamError::Io)?;
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "v1")])?;
        adopt(dir, wire(REMOTE, "Global."))?;
        let mut old = serde_json::to_value(load_index(dir)).map_err(|_| TeamError::Io)?;
        old["version"] = serde_json::json!(3);
        old["adopted"] = serde_json::json!([REMOTE]);
        old.as_object_mut().ok_or(TeamError::Io)?.remove("targets");
        std::fs::write(dir.join(INDEX_FILE), old.to_string()).map_err(|_| TeamError::Io)?;
        assert!(allowed_in(dir, REMOTE, None));
        assert!(view(dir).project_ids.is_empty());
        assert!(!allowed_in(&dir.join("other-realm"), REMOTE, None));
        old["version"] = serde_json::json!(INDEX_VERSION);
        std::fs::write(dir.join(INDEX_FILE), old.to_string()).map_err(|_| TeamError::Io)?;
        assert!(!allowed_in(dir, REMOTE, None));
        Ok(())
    }

    #[test]
    fn only_a_successful_identity_response_can_bind_an_organization() {
        let id = uuid::Uuid::new_v4();
        for field in ["orgId", "org_id"] {
            let mut response = TeamResponse {
                status: 200,
                etag: None,
                body: serde_json::json!({(field): id}),
            };
            assert_eq!(verified_organization(API_ME, &response), Some(id));
            assert_eq!(verified_organization("/api/skills", &response), None);
            response.status = 401;
            assert_eq!(verified_organization(API_ME, &response), None);
            response.status = 200;
            response.body = serde_json::json!({(field): "invalid"});
            assert_eq!(verified_organization(API_ME, &response), None);
        }
    }

    #[test]
    fn only_a_verified_organization_change_drops_existing_adoptions() -> Result<(), TeamError> {
        let tmp = TempDir::new().map_err(|_| TeamError::Io)?;
        let dir = tmp.path();
        store_list(dir, None, vec![meta(REMOTE, APPROVED, "v1")])?;
        adopt_in(dir, wire(REMOTE, "Scoped."), Some(vec!["p".into()]))?;
        let first = uuid::Uuid::new_v4();
        bind_organization(dir, first)?;
        bind_organization(dir, uuid::Uuid::nil())?;
        assert_eq!(read_index(dir)?.organization, Some(first));
        assert!(allowed_in(dir, REMOTE, Some("p")));
        bind_organization(dir, first)?;
        assert!(allowed_in(dir, REMOTE, Some("p")));
        bind_organization(dir, uuid::Uuid::new_v4())?;
        assert!(!allowed_in(dir, REMOTE, Some("p")));
        assert!(view(dir).skills.is_empty());
        assert!(!dir.join(REMOTE).exists());
        Ok(())
    }
}
