//! Centralized notifications ("notify", phase 1): the signed-in user's
//! in-app notifications, channel `app`, from the platform of their profile:
//! NaN or Helmcode. Both serve the same routes and shapes.
//!
//! The server decides the channel from the credential: the desktop session
//! JWT (sent here as a bearer) is the `app` channel; any other credential
//! answers 403 `channel_unavailable`.
//!
//! Five commands; an unknown profile, and any profile that is not the ACTIVE
//! one (or a signed-out app), is refused before any network call:
//!
//! - [`notify_unseen`]  `GET  /api/notifications/unseen`
//! - [`notify_history`] `GET  /api/notifications?cursor=&limit=`
//! - [`notify_get`]     `GET  /api/notifications/{id}`
//! - [`notify_seen`]    `POST /api/notifications/seen   {id}`
//! - [`notify_click`]   `POST /api/notifications/clicks {id, item}`
//!
//! The renderer never sees the token or a remote image URL. The session JWT
//! stays in the core (same as `artifacts.rs` / `skills_team.rs`): no
//! redirects, bounded timeouts and reply size, nothing logged.
//!
//! **Module off / channel unavailable.** 404 on a collection (`unseen`,
//! history) and 403 `channel_unavailable` anywhere map to
//! [`NotifyError::Unavailable`]: the renderer shows nothing and stays quiet.
//! A 404 on one notification (`get`, `seen`, `clicks`) is
//! [`NotifyError::NotFound`] (that notification is gone).
//!
//! **Active profile only.** As every other per-realm command, the notify
//! commands pin the profile to the active, bound one
//! (`realm::dir_for_in`): with two profiles linked, a renderer naming the
//! other one reads and marks nothing of that account.
//!
//! **Images (fail closed).** The app CSP only allows `asset:` images, so an
//! item image is downloaded by the core and served through the asset
//! protocol (scope `$APPDATA/images/**`, unchanged). A URL is fetched only
//! when [`allowed_image_url`] accepts it: https, host exactly
//! the profile's [`assets_host`] (the public domain of that platform's notify
//! images, never the other profile's), default port, no userinfo, query or
//! fragment, and the exact path the API produces (`/notify/<sha256>.webp`).
//! The download sends no credentials, follows no redirect, is capped at [`MAX_IMAGE_BYTES`], and needs a `png`/`jpeg`/`webp`
//! `Content-Type` that the magic bytes confirm. The file is stored as
//! `<app data>/images/notify/<sha256(url)>.<ext>` (the name never comes from
//! the URL path, so no traversal) and `image.url` is rewritten to that local
//! path, which the renderer turns into an asset URL with `convertFileSrc`
//! (as for generated images). Anything else sets `image` to null: the
//! notification is still shown, without its image. Only `items[0]` of a
//! `single`/`featured` notification may carry an image; any other image is
//! dropped without a download.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::profile::{HELMCODE_ID, NAN_ID};

/// The public domain of each platform's notify images. The single place to
/// change if one moves; every other host fails closed (no image). Each host
/// is a deploy precondition of its platform (DNS record, bucket and
/// `NOTIFY_ASSETS_PUBLIC_BASE_URL`, see `docs/NOTIFY.md`).
const NAN_ASSETS_HOST: &str = "assets.nan.builders";
const HELMCODE_ASSETS_HOST: &str = "assets.helmcode.com";

/// The only host `profile_id` downloads notify images from. `None`: the
/// profile has no notifications.
pub fn assets_host(profile_id: &str) -> Option<&'static str> {
    match profile_id {
        NAN_ID => Some(NAN_ASSETS_HOST),
        HELMCODE_ID => Some(HELMCODE_ASSETS_HOST),
        _ => None,
    }
}

/// The path prefix of every notify asset the API accepts on an item
/// (`<base>/notify/<sha256>.webp`, spec REQ-4).
pub const NOTIFY_ASSETS_PATH_PREFIX: &str = "/notify/";

/// Largest image downloaded: the upload cap is 500 KB (REQ-12); a little
/// headroom for the server's re-encode.
pub const MAX_IMAGE_BYTES: usize = 600 * 1024;

/// Largest JSON reply read from the notify API.
pub const MAX_RESPONSE_BYTES: usize = 256 * 1024;

/// Sub-folder of the shared images folder holding notify images.
pub const NOTIFY_IMAGES_SUBDIR: &str = "notify";

/// History page size bounds (REQ-11: 1-50, default 20).
pub const MAX_HISTORY_LIMIT: u32 = 50;

/// Longest opaque history cursor accepted from the renderer.
pub const MAX_CURSOR_LEN: usize = 512;

/// Item positions a click can name (1-5 items).
pub const MAX_ITEM_INDEX: u8 = 4;

const API: &str = "/api/notifications";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------- errors --

/// Why a notify call produced nothing to show. Reaches the renderer as
/// `{ "code": "..." }`; never a token, URL or body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyError {
    /// Module off (404 on a collection), 403 `channel_unavailable`, or a
    /// profile without notifications: nothing to show, no noise.
    Unavailable,
    /// 404 on one notification: it is gone (archived, expired, not visible).
    NotFound,
    /// No session JWT in the vault, or the server rejected it (401).
    NoSession,
    /// The request did not complete (network, timeout, oversized reply).
    Offline,
    /// Arguments outside the contract (bad id, cursor, limit or item), or a
    /// 400 from the server.
    InvalidRequest,
    /// Any other answer (5xx, unexpected 403, unparsable body).
    Server,
}

impl NotifyError {
    pub fn code(self) -> &'static str {
        match self {
            NotifyError::Unavailable => "unavailable",
            NotifyError::NotFound => "not_found",
            NotifyError::NoSession => "no_session",
            NotifyError::Offline => "offline",
            NotifyError::InvalidRequest => "invalid_request",
            NotifyError::Server => "server",
        }
    }
}

impl Serialize for NotifyError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("code", self.code())?;
        map.end()
    }
}

/// Whether a 404 means "the module is off" (a collection) or "this one is
/// gone" (a single notification).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Collection,
    Item,
}

/// Map a non-2xx answer to the renderer's error. `error_code` is the
/// contract's `{"error": "..."}` field, when present.
pub fn classify(status: u16, error_code: Option<&str>, scope: Scope) -> NotifyError {
    match status {
        403 if error_code == Some("channel_unavailable") => NotifyError::Unavailable,
        404 => match scope {
            Scope::Collection => NotifyError::Unavailable,
            Scope::Item => NotifyError::NotFound,
        },
        401 => NotifyError::NoSession,
        400 => NotifyError::InvalidRequest,
        _ => NotifyError::Server,
    }
}

// ----------------------------------------------------------------- types --

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemImage {
    /// Remote URL from the server; after [`localize_images`], the absolute
    /// local path the renderer passes to `convertFileSrc`.
    pub url: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

/// `{label, kind: "route", route}` or `{label, kind: "url", url}`. Kept
/// loose here; the renderer validates the target before using it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cta {
    pub label: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub title: String,
    pub body_md: String,
    #[serde(default)]
    pub image: Option<ItemImage>,
    #[serde(default)]
    pub cta: Option<Cta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: String,
    pub kind: String,
    pub priority: String,
    pub layout: String,
    pub dismissible: bool,
    pub published_at: String,
    pub items: Vec<Item>,
    /// Only `GET /{id}` carries it; null elsewhere.
    #[serde(default)]
    pub seen_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnseenResponse {
    pub notification: Option<Notification>,
    #[serde(default)]
    pub pending: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRow {
    pub id: String,
    pub kind: String,
    pub priority: String,
    pub published_at: String,
    pub title: String,
    #[serde(default)]
    pub extra: u32,
    #[serde(default)]
    pub seen_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub items: Vec<HistoryRow>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

// ------------------------------------------------------------ validation --

/// The notification id as the canonical hyphenated lowercase uuid, or
/// `InvalidRequest`.
pub fn checked_id(raw: &str) -> Result<String, NotifyError> {
    uuid::Uuid::parse_str(raw)
        .map(|id| id.hyphenated().to_string())
        .map_err(|_| NotifyError::InvalidRequest)
}

/// An opaque history cursor: 1..=[`MAX_CURSOR_LEN`] base64/base64url chars.
pub fn checked_cursor(raw: &str) -> Result<&str, NotifyError> {
    let ok = !raw.is_empty()
        && raw.len() <= MAX_CURSOR_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'));
    if ok {
        Ok(raw)
    } else {
        Err(NotifyError::InvalidRequest)
    }
}

pub fn checked_limit(limit: u32) -> Result<u32, NotifyError> {
    if (1..=MAX_HISTORY_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(NotifyError::InvalidRequest)
    }
}

pub fn checked_item(item: u8) -> Result<u8, NotifyError> {
    if item <= MAX_ITEM_INDEX {
        Ok(item)
    } else {
        Err(NotifyError::InvalidRequest)
    }
}

/// The history path with its (encoded) query.
pub fn history_path(cursor: Option<&str>, limit: Option<u32>) -> Result<String, NotifyError> {
    let mut query = Vec::new();
    if let Some(cursor) = cursor {
        // base64 `+`, `/` and `=` must be percent-encoded in a query.
        let encoded: String = checked_cursor(cursor)?
            .bytes()
            .map(|b| match b {
                b'+' => "%2B".to_string(),
                b'/' => "%2F".to_string(),
                b'=' => "%3D".to_string(),
                other => (other as char).to_string(),
            })
            .collect();
        query.push(format!("cursor={encoded}"));
    }
    if let Some(limit) = limit {
        query.push(format!("limit={}", checked_limit(limit)?));
    }
    Ok(if query.is_empty() {
        API.to_string()
    } else {
        format!("{API}?{}", query.join("&"))
    })
}

// ---------------------------------------------------------------- images --

/// Parse `raw` and accept it only as a notify image on `host` (see the
/// module docs). Returns the parsed URL to fetch.
pub fn allowed_image_url(host: &str, raw: &str) -> Option<reqwest::Url> {
    // Control characters or whitespace anywhere: refuse (the parser would
    // silently strip some of them).
    if raw.bytes().any(|b| b <= 0x20 || b == 0x7f || b == b'\\') {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str() != Some(host)
    {
        return None;
    }
    let name = url.path().strip_prefix(NOTIFY_ASSETS_PATH_PREFIX)?;
    let hash = name.strip_suffix(".webp")?;
    let is_sha256 =
        hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    is_sha256.then_some(url)
}

/// The local file stem of an image: hex sha256 of its URL. Never derived
/// from the URL path.
pub fn image_file_stem(url: &str) -> String {
    Sha256::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The saved extension for an allowed `Content-Type` (parameters ignored).
pub fn extension_for_content_type(raw: &str) -> Option<&'static str> {
    let mime = raw.split(';').next()?.trim().to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// Whether the magic bytes are those of the format `ext` names (the
/// signatures live in [`crate::image_edit::sniff_format`]).
pub fn magic_matches(ext: &str, bytes: &[u8]) -> bool {
    crate::image_edit::sniff_format(bytes).is_some_and(|format| format.extension() == ext)
}

/// `<app data>/images/notify` (inside the asset protocol scope).
pub fn notify_images_dir(app_data: &Path) -> PathBuf {
    crate::images::images_dir(app_data).join(NOTIFY_IMAGES_SUBDIR)
}

/// An image already saved for `stem`: a regular file (never a symlink)
/// within the size cap whose magic bytes match its extension, as for a
/// fresh download. A regular file that fails the magic check is removed so
/// the next pass downloads it again.
fn cached_image(dir: &Path, stem: &str) -> Option<PathBuf> {
    ["webp", "png", "jpg"].iter().find_map(|ext| {
        let path = dir.join(format!("{stem}.{ext}"));
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !(meta.file_type().is_file() && meta.len() > 0 && meta.len() <= MAX_IMAGE_BYTES as u64) {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        if magic_matches(ext, &bytes) {
            Some(path)
        } else {
            let _ = std::fs::remove_file(&path);
            None
        }
    })
}

/// Download one allowed image into `dir`. `None` on any failure.
async fn download_image(
    client: &reqwest::Client,
    url: reqwest::Url,
    dir: &Path,
) -> Option<PathBuf> {
    use futures_util::StreamExt as _;
    let stem = image_file_stem(url.as_str());
    if let Some(path) = cached_image(dir, &stem) {
        return Some(path);
    }
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "image/webp,image/png,image/jpeg")
        .send()
        .await
        .ok()?;
    // Redirects are not followed (policy none): a 3xx is a failure here.
    if response.status().as_u16() != 200 {
        return None;
    }
    let ext = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(extension_for_content_type)?;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_IMAGE_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk.ok()?);
        if bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
    }
    if !magic_matches(ext, &bytes) {
        return None;
    }
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join(format!("{stem}.{ext}"));
    let tmp = dir.join(format!("{stem}.{}.tmp", uuid::Uuid::new_v4()));
    if std::fs::write(&tmp, &bytes).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    if std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(path)
}

/// Replace every item image with a local copy, or null (fail closed).
/// `allow` is [`allowed_image_url`] on the profile's host (tests pass a
/// loopback rule).
pub async fn localize_images(
    notification: &mut Notification,
    dir: &Path,
    client: &reqwest::Client,
    allow: &(dyn Fn(&str) -> Option<reqwest::Url> + Sync),
) {
    let first_may_have_image = matches!(notification.layout.as_str(), "single" | "featured");
    for (index, item) in notification.items.iter_mut().enumerate() {
        let Some(image) = item.image.take() else {
            continue;
        };
        if index != 0 || !first_may_have_image {
            continue;
        }
        let Some(url) = allow(&image.url) else {
            continue;
        };
        if let Some(path) = download_image(client, url, dir).await
            && let Some(local) = path.to_str()
        {
            item.image = Some(ItemImage {
                url: local.to_string(),
                ..image
            });
        }
    }
}

fn image_client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(IMAGE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .https_only(!cfg!(test))
        .build()
        .ok()
}

// ------------------------------------------------------------------ http --

fn api_client() -> Result<reqwest::Client, NotifyError> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| NotifyError::Offline)
}

/// The `error` field of a contract error body, if any.
fn error_code(bytes: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    value.get("error")?.as_str().map(str::to_string)
}

/// One call to `{base}{path}` with the session bearer. Returns the body of
/// a 2xx answer; any other status is classified for `scope`.
pub async fn send(
    base: &str,
    session_token: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
    scope: Scope,
) -> Result<Vec<u8>, NotifyError> {
    use futures_util::StreamExt as _;
    let mut request = api_client()?
        .request(method, format!("{}{path}", base.trim_end_matches('/')))
        .bearer_auth(session_token)
        .header(reqwest::header::ACCEPT, "application/json");
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.map_err(|_| NotifyError::Offline)?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk.map_err(|_| NotifyError::Offline)?);
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(NotifyError::Offline);
        }
    }
    if (200..300).contains(&status) {
        Ok(bytes)
    } else {
        Err(classify(status, error_code(&bytes).as_deref(), scope))
    }
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, NotifyError> {
    serde_json::from_slice(bytes).map_err(|_| NotifyError::Server)
}

/// `GET /unseen`, images localized.
pub async fn fetch_unseen(
    base: &str,
    token: &str,
    dir: &Path,
    allow: &(dyn Fn(&str) -> Option<reqwest::Url> + Sync),
) -> Result<UnseenResponse, NotifyError> {
    let path = format!("{API}/unseen");
    let bytes = send(
        base,
        token,
        reqwest::Method::GET,
        &path,
        None,
        Scope::Collection,
    )
    .await?;
    let mut reply: UnseenResponse = parse(&bytes)?;
    if let Some(notification) = reply.notification.as_mut() {
        // A reply whose id is not a uuid is a bad server answer.
        checked_id(&notification.id).map_err(|_| NotifyError::Server)?;
        if let Some(client) = image_client() {
            localize_images(notification, dir, &client, allow).await;
        } else {
            strip_images(notification);
        }
    }
    Ok(reply)
}

/// `GET /{id}`, images localized.
pub async fn fetch_one(
    base: &str,
    token: &str,
    id: &str,
    dir: &Path,
    allow: &(dyn Fn(&str) -> Option<reqwest::Url> + Sync),
) -> Result<Notification, NotifyError> {
    let id = checked_id(id)?;
    let path = format!("{API}/{id}");
    let bytes = send(base, token, reqwest::Method::GET, &path, None, Scope::Item).await?;
    let mut notification: Notification = parse(&bytes)?;
    // A reply whose id is not a uuid is a bad server answer.
    checked_id(&notification.id).map_err(|_| NotifyError::Server)?;
    if let Some(client) = image_client() {
        localize_images(&mut notification, dir, &client, allow).await;
    } else {
        strip_images(&mut notification);
    }
    Ok(notification)
}

fn strip_images(notification: &mut Notification) {
    for item in &mut notification.items {
        item.image = None;
    }
}

pub async fn fetch_history(
    base: &str,
    token: &str,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> Result<HistoryPage, NotifyError> {
    let path = history_path(cursor, limit)?;
    let bytes = send(
        base,
        token,
        reqwest::Method::GET,
        &path,
        None,
        Scope::Collection,
    )
    .await?;
    parse(&bytes)
}

pub async fn post_seen(base: &str, token: &str, id: &str) -> Result<(), NotifyError> {
    let id = checked_id(id)?;
    let body = serde_json::json!({ "id": id });
    let path = format!("{API}/seen");
    send(
        base,
        token,
        reqwest::Method::POST,
        &path,
        Some(body),
        Scope::Item,
    )
    .await?;
    Ok(())
}

pub async fn post_click(base: &str, token: &str, id: &str, item: u8) -> Result<(), NotifyError> {
    let id = checked_id(id)?;
    let item = checked_item(item)?;
    let body = serde_json::json!({ "id": id, "item": item });
    let path = format!("{API}/clicks");
    send(
        base,
        token,
        reqwest::Method::POST,
        &path,
        Some(body),
        Scope::Item,
    )
    .await?;
    Ok(())
}

// -------------------------------------------------------------- commands --

/// The profile's image host, or `Unavailable` for one without notifications.
fn images_from(profile_id: &str) -> Result<&'static str, NotifyError> {
    assets_host(profile_id).ok_or(NotifyError::Unavailable)
}

/// The gate every notify command passes with the active, bound profile only,
/// as the other per-realm commands do (`realm::dir_for_in`): a stale or
/// forged `profileId` reads and marks nothing of another account. Signed
/// out, the other profile or an unreadable store: `Unavailable`, the code
/// that makes the renderer stay quiet.
fn active_realm(root: &Path, profile_id: &str) -> Result<(), NotifyError> {
    crate::realm::dir_for_in(root, profile_id)
        .map(|_| ())
        .map_err(|_| NotifyError::Unavailable)
}

/// Platform base and session JWT of the profile. One without notifications,
/// or one that is not the active profile, is `Unavailable` before the vault
/// or the network is touched.
fn session(root: &Path, profile_id: &str) -> Result<(String, String), NotifyError> {
    images_from(profile_id)?;
    active_realm(root, profile_id)?;
    let base = crate::device_flow::platform_base(profile_id).ok_or(NotifyError::Unavailable)?;
    let token = crate::chat::read_session_token(profile_id).ok_or(NotifyError::NoSession)?;
    Ok((base, token))
}

/// The app data ROOT: realms hang off it and notify images live in its
/// shared `images` folder.
fn app_data(app: &AppHandle) -> Result<PathBuf, NotifyError> {
    app.path().app_data_dir().map_err(|_| NotifyError::Server)
}

#[tauri::command]
pub async fn notify_unseen(
    app: AppHandle,
    profile_id: String,
) -> Result<UnseenResponse, NotifyError> {
    let root = app_data(&app)?;
    let (base, token) = session(&root, &profile_id)?;
    let dir = notify_images_dir(&root);
    let host = images_from(&profile_id)?;
    fetch_unseen(&base, &token, &dir, &|raw| allowed_image_url(host, raw)).await
}

#[tauri::command]
pub async fn notify_history(
    app: AppHandle,
    profile_id: String,
    cursor: Option<String>,
    limit: Option<u32>,
) -> Result<HistoryPage, NotifyError> {
    let (base, token) = session(&app_data(&app)?, &profile_id)?;
    fetch_history(&base, &token, cursor.as_deref(), limit).await
}

#[tauri::command]
pub async fn notify_get(
    app: AppHandle,
    profile_id: String,
    id: String,
) -> Result<Notification, NotifyError> {
    let root = app_data(&app)?;
    let (base, token) = session(&root, &profile_id)?;
    let dir = notify_images_dir(&root);
    let host = images_from(&profile_id)?;
    fetch_one(&base, &token, &id, &dir, &|raw| {
        allowed_image_url(host, raw)
    })
    .await
}

#[tauri::command]
pub async fn notify_seen(
    app: AppHandle,
    profile_id: String,
    id: String,
) -> Result<(), NotifyError> {
    let (base, token) = session(&app_data(&app)?, &profile_id)?;
    post_seen(&base, &token, &id).await
}

#[tauri::command]
pub async fn notify_click(
    app: AppHandle,
    profile_id: String,
    id: String,
    item: u8,
) -> Result<(), NotifyError> {
    let (base, token) = session(&app_data(&app)?, &profile_id)?;
    post_click(&base, &token, &id, item).await
}

// ----------------------------------------------------------------- tests --

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use tempfile::TempDir;

    const ID: &str = "0b9c6f1e-2d3a-4b5c-8d7e-9f0a1b2c3d4e";
    const SHA: &str = "a3f1c2d4e5b6a7980123456789abcdef0123456789abcdef0123456789abcdef";
    const TOKEN: &str = "jwt-canary-notify";
    const WEBP: &[u8] = b"RIFF\x10\0\0\0WEBPVP8 \0\0\0\0";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    fn nan_image(raw: &str) -> Option<reqwest::Url> {
        allowed_image_url(NAN_ASSETS_HOST, raw)
    }

    fn asset(path: &str) -> String {
        format!("https://{NAN_ASSETS_HOST}{path}")
    }

    // ---- host allowlist ----------------------------------------------

    #[test]
    fn allowlist_accepts_only_the_exact_bucket_asset_shape() {
        let good = asset(&format!("/notify/{SHA}.webp"));
        assert!(nan_image(&good).is_some());
        // Host is compared after the parser lowercases it.
        assert!(nan_image(&format!("https://ASSETS.nan.builders/notify/{SHA}.webp")).is_some());
        // An explicit default port normalizes away.
        assert!(nan_image(&format!("https://{NAN_ASSETS_HOST}:443/notify/{SHA}.webp")).is_some());
    }

    #[test]
    fn allowlist_rejects_lookalikes_userinfo_http_ports_and_subdomains() {
        let path = format!("/notify/{SHA}.webp");
        for bad in [
            format!("http://{NAN_ASSETS_HOST}{path}"),
            format!("https://{NAN_ASSETS_HOST}.evil.example{path}"),
            format!("https://{NAN_ASSETS_HOST}@evil.example{path}"),
            format!("https://user:pw@{NAN_ASSETS_HOST}{path}"),
            format!("https://evil.example@{NAN_ASSETS_HOST}{path}"),
            format!("https://{NAN_ASSETS_HOST}:8443{path}"),
            format!("https://cdn.{NAN_ASSETS_HOST}{path}"),
            format!("https://x{NAN_ASSETS_HOST}{path}"),
            format!("https://nan.builders{path}"),
            format!("https://evilassets.nan.builders{path}"),
            format!("https://{NAN_ASSETS_HOST}{path}?x=1"),
            format!("https://{NAN_ASSETS_HOST}{path}#f"),
            format!("https://{NAN_ASSETS_HOST}/notify/../{SHA}.webp"),
            format!("https://{NAN_ASSETS_HOST}/notify/%2e%2e/{SHA}.webp"),
            format!("https://{NAN_ASSETS_HOST}/other/{SHA}.webp"),
            format!("https://{NAN_ASSETS_HOST}/notify/{SHA}.png"),
            format!(
                "https://{NAN_ASSETS_HOST}/notify/{}.webp",
                SHA.to_uppercase()
            ),
            format!("https://{NAN_ASSETS_HOST}/notify/abc.webp"),
            format!("https://{NAN_ASSETS_HOST}/notify/x/{SHA}.webp"),
            format!(" https://{NAN_ASSETS_HOST}{path}"),
            format!("https://{NAN_ASSETS_HOST}{path}\n"),
            format!("https:\\\\{NAN_ASSETS_HOST}{path}"),
            format!("//{NAN_ASSETS_HOST}{path}"),
            format!("javascript:alert(1)//{NAN_ASSETS_HOST}{path}"),
            format!("data:image/webp;base64,{SHA}"),
            format!("file:///notify/{SHA}.webp"),
            "https://127.0.0.1/notify/x.webp".to_string(),
            String::new(),
        ] {
            assert!(nan_image(&bad).is_none(), "accepted {bad:?}");
        }
    }

    #[test]
    fn each_profile_downloads_only_from_its_own_host() {
        let from = |profile: &str, host: &str| {
            let host_allowed = assets_host(profile)?;
            allowed_image_url(host_allowed, &format!("https://{host}/notify/{SHA}.webp"))
        };
        assert!(from("nan", "assets.nan.builders").is_some());
        assert!(from("helmcode", "assets.helmcode.com").is_some());
        assert!(from("nan", "assets.helmcode.com").is_none());
        assert!(from("helmcode", "assets.nan.builders").is_none());
        assert!(from("helmcode", "cloud.helmcode.com").is_none());
    }

    // ---- file names, types, sizes ------------------------------------

    #[test]
    fn file_stem_is_the_url_hash_never_the_url_path() {
        let stem = image_file_stem("https://assets.nan.builders/notify/../../etc/passwd");
        assert_eq!(stem.len(), 64);
        assert!(stem.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            stem,
            image_file_stem("https://assets.nan.builders/notify/../../etc/passwd")
        );
        assert_ne!(
            stem,
            image_file_stem("https://assets.nan.builders/notify/a.webp")
        );
    }

    #[test]
    fn content_type_allowlist_is_png_jpeg_webp() {
        assert_eq!(extension_for_content_type("image/webp"), Some("webp"));
        assert_eq!(
            extension_for_content_type("IMAGE/PNG; charset=binary"),
            Some("png")
        );
        assert_eq!(extension_for_content_type("image/jpeg"), Some("jpg"));
        for bad in [
            "image/svg+xml",
            "image/gif",
            "text/html",
            "",
            "application/octet-stream",
        ] {
            assert_eq!(extension_for_content_type(bad), None, "{bad}");
        }
    }

    #[test]
    fn magic_bytes_must_match_the_declared_type() {
        assert!(magic_matches("webp", WEBP));
        assert!(magic_matches("png", PNG));
        assert!(magic_matches("jpg", b"\xFF\xD8\xFF\xE0"));
        assert!(!magic_matches("webp", PNG));
        assert!(!magic_matches("png", b"<svg onload=x>"));
        assert!(!magic_matches("gif", b"GIF89a"));
    }

    #[test]
    fn a_cached_file_must_be_a_regular_valid_image_within_the_cap() {
        let dir = TempDir::new().unwrap();
        let stem = image_file_stem("https://assets.nan.builders/notify/x.webp");
        let path = dir.path().join(format!("{stem}.webp"));
        let other = dir.path().join("elsewhere.webp");
        std::fs::write(&other, WEBP).unwrap();

        std::fs::write(&path, b"").unwrap();
        assert_eq!(cached_image(dir.path(), &stem), None, "empty");
        std::fs::write(&path, [WEBP, &vec![0u8; MAX_IMAGE_BYTES]].concat()).unwrap();
        assert_eq!(cached_image(dir.path(), &stem), None, "over the cap");
        std::fs::write(&path, b"<svg onload=x>").unwrap();
        assert_eq!(cached_image(dir.path(), &stem), None, "wrong magic");
        assert!(!path.exists(), "a planted non-image is removed");
        std::fs::write(&path, PNG).unwrap();
        assert_eq!(
            cached_image(dir.path(), &stem),
            None,
            "magic of another type"
        );
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(&path);
            std::os::unix::fs::symlink(&other, &path).unwrap();
            assert_eq!(cached_image(dir.path(), &stem), None, "symlink");
            std::fs::remove_file(&path).unwrap();
        }
        std::fs::write(&path, WEBP).unwrap();
        assert_eq!(cached_image(dir.path(), &stem), Some(path));
    }

    #[test]
    fn notify_images_live_inside_the_asset_scope() {
        let root = Path::new("/data");
        assert_eq!(notify_images_dir(root), Path::new("/data/images/notify"));
    }

    // ---- arguments and status mapping --------------------------------

    #[test]
    fn unavailable_mapping() {
        assert_eq!(
            classify(404, None, Scope::Collection),
            NotifyError::Unavailable
        );
        assert_eq!(
            classify(404, Some("not_found"), Scope::Item),
            NotifyError::NotFound
        );
        assert_eq!(
            classify(403, Some("channel_unavailable"), Scope::Collection),
            NotifyError::Unavailable
        );
        assert_eq!(
            classify(403, Some("channel_unavailable"), Scope::Item),
            NotifyError::Unavailable
        );
        assert_eq!(
            classify(403, Some("other"), Scope::Collection),
            NotifyError::Server
        );
        assert_eq!(
            classify(401, None, Scope::Collection),
            NotifyError::NoSession
        );
        assert_eq!(
            classify(400, Some("invalid_item"), Scope::Item),
            NotifyError::InvalidRequest
        );
        assert_eq!(classify(500, None, Scope::Collection), NotifyError::Server);
        assert_eq!(
            serde_json::to_value(NotifyError::Unavailable).unwrap(),
            serde_json::json!({ "code": "unavailable" })
        );
    }

    /// A root with `profile` bound to a user and active, as a finished
    /// login leaves it. No vault is installed in the test process, so
    /// [`session`] stops at the missing token.
    fn bound_root(profile: &str) -> TempDir {
        let root = TempDir::new().unwrap();
        let identity = crate::realm::Identity {
            id: "user-a".into(),
            email: Some("ana@example.com".into()),
        };
        let (store, _) =
            crate::realm::bind_login_in(root.path(), profile, &identity).expect("bind");
        crate::profile::save(root.path(), &store).expect("save");
        root
    }

    #[test]
    fn an_unknown_profile_is_refused_before_any_lookup() {
        let root = TempDir::new().unwrap();
        for profile in ["", "other", "NAN", "helmcode "] {
            assert_eq!(session(root.path(), profile), Err(NotifyError::Unavailable));
        }
    }

    #[test]
    fn helmcode_passes_the_gate_up_to_the_session() {
        // Bound, active and without a vault session: the gate lets the
        // profile through and only the token is missing. A host or match
        // edit must not silently turn Helmcode off.
        let root = bound_root("helmcode");
        assert_eq!(
            session(root.path(), "helmcode"),
            Err(NotifyError::NoSession)
        );
    }

    #[test]
    fn only_the_active_profile_is_served() {
        let root = bound_root("nan");
        assert_eq!(session(root.path(), "nan"), Err(NotifyError::NoSession));
        // The other linked profile has notifications, but it is not active:
        // nothing of that account is read.
        assert_eq!(
            session(root.path(), "helmcode"),
            Err(NotifyError::Unavailable)
        );
        // Signed out: not even the bound profile is served.
        let mut store = crate::profile::load_or_seed(root.path()).expect("load");
        store.clear_active_profile();
        crate::profile::save(root.path(), &store).expect("save");
        assert_eq!(session(root.path(), "nan"), Err(NotifyError::Unavailable));
    }

    #[test]
    fn arguments_are_checked() {
        assert_eq!(checked_id(&ID.to_uppercase()).unwrap(), ID);
        for bad in [
            "",
            "../seen",
            "x",
            "0b9c6f1e-2d3a-4b5c-8d7e-9f0a1b2c3d4e/../x",
        ] {
            assert_eq!(checked_id(bad), Err(NotifyError::InvalidRequest), "{bad}");
        }
        assert!(checked_cursor("MjAyNi0xMS0xOVQwMDowMDowMFosYWJj=").is_ok());
        assert!(checked_cursor("a&limit=50").is_err());
        assert!(checked_cursor("").is_err());
        assert!(checked_cursor(&"a".repeat(MAX_CURSOR_LEN + 1)).is_err());
        assert!(
            checked_limit(0).is_err() && checked_limit(51).is_err() && checked_limit(20).is_ok()
        );
        assert!(checked_item(4).is_ok() && checked_item(5).is_err());
        assert_eq!(history_path(None, None).unwrap(), "/api/notifications");
        assert_eq!(
            history_path(Some("ab+/="), Some(20)).unwrap(),
            "/api/notifications?cursor=ab%2B%2F%3D&limit=20"
        );
        assert!(history_path(Some("a b"), None).is_err());
    }

    // ---- loopback HTTP -----------------------------------------------

    type Reply = (u16, Vec<(&'static str, String)>, Vec<u8>);

    /// Marker header: the mock sends no content-length for this reply.
    const NO_LENGTH: &str = "x-test-no-length";

    fn without_length(mut reply: Reply) -> Reply {
        reply.1.push((NO_LENGTH, String::new()));
        reply
    }

    fn mock_server(replies: Vec<Reply>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, headers, body) in replies {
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
                // NO_LENGTH: no content-length, the body ends when the
                // connection closes (a chunked or lying server).
                let sized = !headers.iter().any(|(k, _)| *k == NO_LENGTH);
                let extra: String = headers
                    .iter()
                    .filter(|(k, _)| *k != NO_LENGTH)
                    .map(|(k, v)| format!("{k}: {v}\r\n"))
                    .collect();
                let length = if sized {
                    format!("content-length: {}\r\n", body.len())
                } else {
                    String::new()
                };
                let head =
                    format!("HTTP/1.1 {status} X\r\n{extra}{length}connection: close\r\n\r\n");
                stream.write_all(head.as_bytes()).expect("write");
                // The client may hang up mid-body once over its cap.
                let _ = stream.write_all(&body);
            }
            seen
        });
        (base, handle)
    }

    fn json(status: u16, body: &str) -> Reply {
        (
            status,
            vec![("content-type", "application/json".into())],
            body.as_bytes().to_vec(),
        )
    }

    fn image(content_type: &str, bytes: &[u8]) -> Reply {
        (
            200,
            vec![("content-type", content_type.to_string())],
            bytes.to_vec(),
        )
    }

    fn notification(layout: &str, images: &[Option<&str>]) -> Notification {
        Notification {
            id: ID.into(),
            kind: "changelog".into(),
            priority: "info".into(),
            layout: layout.into(),
            dismissible: true,
            published_at: "2026-11-19T10:00:00Z".into(),
            items: images
                .iter()
                .map(|url| Item {
                    title: "t".into(),
                    body_md: "b".into(),
                    image: url.map(|url| ItemImage {
                        url: url.into(),
                        alt: "alt".into(),
                        width: 1600,
                        height: 900,
                    }),
                    cta: None,
                })
                .collect(),
            seen_at: None,
        }
    }

    /// Accept only loopback image URLs of `base` (the app uses the bucket
    /// allowlist; the download rules are the same).
    fn loopback(base: String) -> impl Fn(&str) -> Option<reqwest::Url> + Sync {
        move |raw: &str| {
            raw.starts_with(&format!("{base}/"))
                .then(|| reqwest::Url::parse(raw).ok())
                .flatten()
        }
    }

    fn test_client() -> reqwest::Client {
        image_client().expect("client")
    }

    #[test]
    fn a_valid_image_is_stored_under_a_hashed_name_and_rewritten_to_a_local_path() {
        let (base, server) = mock_server(vec![image("image/webp", WEBP)]);
        let dir = TempDir::new().unwrap();
        let url = format!("{base}/notify/{SHA}.webp");
        let mut n = notification("single", &[Some(&url)]);
        tauri::async_runtime::block_on(localize_images(
            &mut n,
            dir.path(),
            &test_client(),
            &loopback(base),
        ));
        let image = n.items[0].image.as_ref().expect("kept");
        let expected = dir.path().join(format!("{}.webp", image_file_stem(&url)));
        assert_eq!(Path::new(&image.url), expected);
        assert_eq!(std::fs::read(&expected).unwrap(), WEBP);
        assert_eq!(
            (image.alt.as_str(), image.width, image.height),
            ("alt", 1600, 900)
        );
        let requests = server.join().unwrap();
        assert!(
            !requests[0].to_ascii_lowercase().contains("authorization"),
            "no credentials sent"
        );
        // A second pass reuses the file without a request (the server is
        // gone, so a download would fail and null the image).
        let mut again = notification("single", &[Some(&url)]);
        let same_rule = loopback(url.rsplit_once("/notify/").unwrap().0.to_string());
        tauri::async_runtime::block_on(localize_images(
            &mut again,
            dir.path(),
            &test_client(),
            &same_rule,
        ));
        assert_eq!(
            again.items[0].image.as_ref().map(|i| Path::new(&i.url)),
            Some(expected.as_path())
        );
    }

    #[test]
    fn images_fail_closed_on_type_size_magic_redirect_and_status() {
        let big = [WEBP, &vec![0u8; MAX_IMAGE_BYTES]].concat();
        let (base, server) = mock_server(vec![
            image("image/svg+xml", b"<svg/>"),
            image("image/webp", PNG),
            image("image/webp", &big),
            (
                302,
                vec![("location", "https://evil.example/x.webp".into())],
                Vec::new(),
            ),
            (500, vec![], Vec::new()),
        ]);
        let dir = TempDir::new().unwrap();
        let allow = loopback(base.clone());
        for i in 0..5 {
            let url = format!("{base}/notify/{i}.webp");
            let mut n = notification("single", &[Some(&url)]);
            tauri::async_runtime::block_on(localize_images(
                &mut n,
                dir.path(),
                &test_client(),
                &allow,
            ));
            assert!(n.items[0].image.is_none(), "case {i} kept an image");
        }
        server.join().unwrap();
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .map(|d| d.flatten().collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "nothing written: {left:?}");
    }

    #[test]
    fn an_oversized_image_without_content_length_is_dropped_while_streaming() {
        let big = [WEBP, &vec![0u8; MAX_IMAGE_BYTES]].concat();
        let (base, server) = mock_server(vec![without_length(image("image/webp", &big))]);
        let dir = TempDir::new().unwrap();
        let url = format!("{base}/notify/{SHA}.webp");
        let mut n = notification("single", &[Some(&url)]);
        tauri::async_runtime::block_on(localize_images(
            &mut n,
            dir.path(),
            &test_client(),
            &loopback(base),
        ));
        assert!(n.items[0].image.is_none());
        server.join().unwrap();
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .map(|d| d.flatten().collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "nothing written: {left:?}");
    }

    #[test]
    fn an_oversized_api_reply_without_content_length_is_offline() {
        let padding = "x".repeat(MAX_RESPONSE_BYTES);
        let body = format!(r#"{{"notification":null,"pending":0,"pad":"{padding}"}}"#);
        let (base, server) = mock_server(vec![without_length(json(200, &body))]);
        let dir = TempDir::new().unwrap();
        let reply =
            tauri::async_runtime::block_on(fetch_unseen(&base, TOKEN, dir.path(), &nan_image));
        assert_eq!(reply.unwrap_err(), NotifyError::Offline);
        server.join().unwrap();
    }

    #[test]
    fn only_the_first_item_of_single_or_featured_may_carry_an_image() {
        let dir = TempDir::new().unwrap();
        let allow = |_: &str| -> Option<reqwest::Url> { panic!("no download expected") };
        let url = asset(&format!("/notify/{SHA}.webp"));
        let mut flat = notification("flat", &[Some(&url), Some(&url)]);
        let mut featured = notification("featured", &[None, Some(&url)]);
        tauri::async_runtime::block_on(async {
            localize_images(&mut flat, dir.path(), &test_client(), &allow).await;
            localize_images(&mut featured, dir.path(), &test_client(), &allow).await;
        });
        assert!(flat.items.iter().all(|i| i.image.is_none()));
        assert!(featured.items.iter().all(|i| i.image.is_none()));
    }

    #[test]
    fn a_disallowed_url_becomes_null_without_a_request() {
        let dir = TempDir::new().unwrap();
        let mut n = notification("single", &[Some("https://evil.example/notify/x.webp")]);
        tauri::async_runtime::block_on(localize_images(
            &mut n,
            dir.path(),
            &test_client(),
            &nan_image,
        ));
        assert!(n.items[0].image.is_none());
    }

    #[test]
    fn the_api_speaks_the_contract_with_the_session_bearer() {
        let unseen = format!(
            r#"{{"notification":{{"id":"{ID}","kind":"event","priority":"critical","layout":"single","dismissible":false,"published_at":"2026-11-19T10:00:00Z","items":[{{"title":"T","body_md":"**b**","image":{{"url":"https://evil.example/x.webp","alt":"a","width":16,"height":9}},"cta":{{"label":"Ir","kind":"route","route":"/chat"}}}}]}},"pending":2}}"#
        );
        let (base, server) = mock_server(vec![
            json(200, &unseen),
            json(
                200,
                r#"{"items":[{"id":"x","kind":"event","priority":"info","published_at":"p","title":"T","extra":1,"seen_at":null}],"next_cursor":"Yw=="}"#,
            ),
            (204, vec![], Vec::new()),
            (204, vec![], Vec::new()),
            json(404, r#"{"error":"not_found"}"#),
            json(403, r#"{"error":"channel_unavailable","message":"x"}"#),
            json(404, r#"{"error":"not_found"}"#),
        ]);
        let dir = TempDir::new().unwrap();
        let (reply, page, seen, click, gone, channel, off) =
            tauri::async_runtime::block_on(async {
                (
                    fetch_unseen(&base, TOKEN, dir.path(), &nan_image).await,
                    fetch_history(&base, TOKEN, Some("Yw=="), Some(20)).await,
                    post_seen(&base, TOKEN, ID).await,
                    post_click(&base, TOKEN, ID, 0).await,
                    fetch_one(&base, TOKEN, ID, dir.path(), &nan_image).await,
                    fetch_unseen(&base, TOKEN, dir.path(), &nan_image).await,
                    fetch_history(&base, TOKEN, None, None).await,
                )
            });
        let reply = reply.expect("unseen");
        assert_eq!(reply.pending, 2);
        let n = reply.notification.expect("notification");
        assert_eq!(n.priority, "critical");
        assert!(n.items[0].image.is_none(), "foreign image dropped");
        assert_eq!(
            n.items[0].cta.as_ref().unwrap().route.as_deref(),
            Some("/chat")
        );
        let page = page.expect("history");
        assert_eq!(
            (page.items.len(), page.next_cursor.as_deref()),
            (1, Some("Yw=="))
        );
        assert_eq!(seen, Ok(()));
        assert_eq!(click, Ok(()));
        assert_eq!(gone, Err(NotifyError::NotFound));
        assert_eq!(channel.unwrap_err(), NotifyError::Unavailable);
        assert_eq!(off.unwrap_err(), NotifyError::Unavailable);

        let requests = server.join().unwrap();
        let line = |i: usize| requests[i].lines().next().unwrap().to_string();
        assert_eq!(line(0), "GET /api/notifications/unseen HTTP/1.1");
        assert_eq!(
            line(1),
            "GET /api/notifications?cursor=Yw%3D%3D&limit=20 HTTP/1.1"
        );
        assert_eq!(line(2), "POST /api/notifications/seen HTTP/1.1");
        assert!(requests[2].ends_with(&format!(r#"{{"id":"{ID}"}}"#)));
        assert_eq!(line(3), "POST /api/notifications/clicks HTTP/1.1");
        assert!(requests[3].ends_with(&format!(r#"{{"id":"{ID}","item":0}}"#)));
        assert_eq!(line(4), format!("GET /api/notifications/{ID} HTTP/1.1"));
        for request in &requests {
            assert!(request.contains(&format!("authorization: Bearer {TOKEN}")));
        }
    }

    #[test]
    fn malformed_replies_are_server_errors_and_fetch_one_keeps_seen_at() {
        let one = format!(
            r#"{{"id":"{ID}","kind":"event","priority":"info","layout":"single","dismissible":true,"published_at":"2026-11-19T10:00:00Z","items":[{{"title":"T","body_md":"b","image":null,"cta":null}}],"seen_at":"2026-11-19T11:00:00Z"}}"#
        );
        let bad_id = r#"{"notification":{"id":"x","kind":"event","priority":"info","layout":"single","dismissible":true,"published_at":"p","items":[]},"pending":0}"#;
        let (base, server) = mock_server(vec![
            json(200, "not json"),
            json(200, bad_id),
            json(200, &one.replace(ID, "../x")),
            json(200, &one),
        ]);
        let dir = TempDir::new().unwrap();
        let (garbage, unseen_bad_id, one_bad_id, ok) = tauri::async_runtime::block_on(async {
            (
                fetch_unseen(&base, TOKEN, dir.path(), &nan_image).await,
                fetch_unseen(&base, TOKEN, dir.path(), &nan_image).await,
                fetch_one(&base, TOKEN, ID, dir.path(), &nan_image).await,
                fetch_one(&base, TOKEN, ID, dir.path(), &nan_image).await,
            )
        });
        assert_eq!(garbage.unwrap_err(), NotifyError::Server);
        assert_eq!(unseen_bad_id.unwrap_err(), NotifyError::Server);
        assert_eq!(one_bad_id.unwrap_err(), NotifyError::Server);
        let ok = ok.expect("fetch_one");
        assert_eq!(ok.seen_at.as_deref(), Some("2026-11-19T11:00:00Z"));
        let requests = server.join().unwrap();
        assert_eq!(
            requests[3].lines().next().unwrap(),
            format!("GET /api/notifications/{ID} HTTP/1.1")
        );
    }

    #[test]
    fn invalid_arguments_never_reach_the_network() {
        let unreachable = "http://127.0.0.1:9";
        let dir = TempDir::new().unwrap();
        let results = tauri::async_runtime::block_on(async {
            [
                post_seen(unreachable, TOKEN, "../x").await,
                post_click(unreachable, TOKEN, ID, 5).await,
                fetch_history(unreachable, TOKEN, Some("a&b"), None)
                    .await
                    .map(|_| ()),
                fetch_history(unreachable, TOKEN, None, Some(0))
                    .await
                    .map(|_| ()),
                fetch_one(unreachable, TOKEN, "nope", dir.path(), &nan_image)
                    .await
                    .map(|_| ()),
            ]
        });
        for result in results {
            assert_eq!(result, Err(NotifyError::InvalidRequest));
        }
    }
}
