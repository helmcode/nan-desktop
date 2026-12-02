//! "Send feedback" (helmcode/so FEEDBACK.md, phase F3 "Desktop").
//!
//! The user writes a report (type, message, up to 5 screenshots) in the
//! feedback modal; the core sends it to the ACTIVE profile's own backend:
//! `POST {inference_base}/feedback` (`api.nan.builders/v1/feedback` or
//! `api.helmcode.com/v1/feedback`) with the profile's vault-stored inference
//! key as the Bearer, JSON body with base64 attachments:
//!
//! ```jsonc
//! { "type": "bug", "message": "...", "channel": "desktop",
//!   "client": { "name": "nan-desktop", "version": "0.2.24" },
//!   "page": "/settings/folders",
//!   "attachments": [ { "mime": "image/png", "data_base64": "..." } ] }
//! ```
//!
//! Invariants:
//! - Only what the user typed and the screenshots they added are sent:
//!   never conversation content, file paths, conversation ids or telemetry.
//!   `page` is a coarse app view from a closed shape ([`sanitize_page`]).
//! - `reporter` is never sent (a person reports; the server defaults to
//!   `human`).
//! - The key and the URL never cross to the renderer (S4): the renderer gets
//!   success or an error kind, never server text (it shows its own,
//!   localized copy, thank-you included).
//! - Screenshots dropped on the window are read by the core from the native
//!   drop event ([`read_dropped_image`]); the renderer never names a path.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::{chat, image_edit, profile};

/// The report types the backends accept (closed set, FEEDBACK.md §4.2).
pub const FEEDBACK_TYPES: [&str; 6] = [
    "bug",
    "feature",
    "model_quality",
    "docs",
    "billing",
    "other",
];
/// Longest message, in characters (the server counts characters too).
pub const MAX_MESSAGE_CHARS: usize = 4000;
/// Most screenshots per report.
pub const MAX_ATTACHMENTS: usize = 5;
/// Largest screenshot, in bytes.
pub const MAX_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
/// The channel both backends record for this app.
pub const CHANNEL: &str = "desktop";
/// The client name both backends record for this app.
pub const CLIENT_NAME: &str = "nan-desktop";
/// Longest `page` kept (a coarse view path such as `/settings/folders`).
pub const MAX_PAGE_CHARS: usize = 64;
/// Largest reply body read (the replies are a few hundred bytes).
const MAX_REPLY_BYTES: usize = 16 * 1024;
/// Whole-request timeout (up to ~26 MB of JSON on a slow uplink).
const REQUEST_TIMEOUT_SECS: u64 = 120;

/// Event the core emits with the screenshots dropped on the window while the
/// feedback modal is open.
pub const DROPPED_EVENT: &str = "feedback://dropped";

/// Why a report was not sent. The renderer maps each kind to its own
/// localized copy; server text is never passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackErrorKind {
    /// No signed-in profile or no key in the vault.
    MissingKey,
    /// 401: the key is no longer valid.
    Unauthorized,
    /// Unknown type, or an empty / too long message.
    Invalid,
    /// More than [`MAX_ATTACHMENTS`] screenshots.
    TooManyAttachments,
    /// A screenshot over [`MAX_ATTACHMENT_BYTES`], or 413.
    TooLarge,
    /// A screenshot that is not PNG / JPEG / WebP, or 415.
    UnsupportedImage,
    /// 429: the server's message says when to try again.
    RateLimited,
    /// 503: the server is busy or screenshots are unavailable for a moment.
    Unavailable,
    /// Any other non-2xx answer.
    Server,
    /// Transport failure (offline, DNS, reset, timeout).
    Network,
    /// A local failure (store, malformed reply).
    Protocol,
}

/// A failed send, as the renderer receives it (`{"kind": ...}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeedbackError {
    pub kind: FeedbackErrorKind,
}

impl From<FeedbackErrorKind> for FeedbackError {
    fn from(kind: FeedbackErrorKind) -> Self {
        Self { kind }
    }
}

/// What the renderer sends: the user's own words and screenshots (base64,
/// no `data:` prefix) and the coarse view the modal was opened from.
#[derive(Debug, Clone, Deserialize)]
pub struct FeedbackDraft {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub attachments: Vec<String>,
}

// ---------------------------------------------------------------------------
// Pure, unit-tested core
// ---------------------------------------------------------------------------

/// `{base}/feedback` on the profile's inference base (which ends in `/v1`).
pub fn feedback_url(base: &str) -> String {
    format!("{}/feedback", base.trim_end_matches('/'))
}

/// One of [`FEEDBACK_TYPES`].
pub fn validate_type(raw: &str) -> Result<&'static str, FeedbackErrorKind> {
    FEEDBACK_TYPES
        .iter()
        .copied()
        .find(|kind| *kind == raw)
        .ok_or(FeedbackErrorKind::Invalid)
}

/// Trimmed, 1..=[`MAX_MESSAGE_CHARS`] characters.
pub fn validate_message(raw: &str) -> Result<String, FeedbackErrorKind> {
    let message = raw.trim();
    let chars = message.chars().count();
    if chars == 0 || chars > MAX_MESSAGE_CHARS {
        return Err(FeedbackErrorKind::Invalid);
    }
    Ok(message.to_string())
}

/// The coarse app view: `/` followed by lowercase letters, digits, `-`, `_`
/// and `/`, at most [`MAX_PAGE_CHARS`]. Anything else (a path, an id with
/// other characters, a query) is dropped rather than sent.
pub fn sanitize_page(raw: Option<&str>) -> Option<String> {
    let page = raw?.trim();
    let valid = page.starts_with('/')
        && page.len() <= MAX_PAGE_CHARS
        && page.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'/' | b'-' | b'_')
        });
    valid.then(|| page.to_string())
}

/// A screenshot ready for the wire: its sniffed MIME and canonical base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WireAttachment {
    pub mime: &'static str,
    pub data_base64: String,
}

/// Decode one renderer screenshot, check its size and sniff its type from
/// the bytes (the renderer's MIME is never trusted).
pub fn prepare_attachment(raw_base64: &str) -> Result<WireAttachment, FeedbackErrorKind> {
    let encoded = raw_base64.trim();
    // base64 inflates by 4/3: refuse an oversized payload undecoded.
    if encoded.len() > MAX_ATTACHMENT_BYTES.div_ceil(3) * 4 + 4 {
        return Err(FeedbackErrorKind::TooLarge);
    }
    let bytes = BASE64_STANDARD
        .decode(encoded)
        .map_err(|_| FeedbackErrorKind::UnsupportedImage)?;
    attachment_from_bytes(&bytes)
}

/// Check and encode screenshot bytes (size, then PNG / JPEG / WebP).
pub fn attachment_from_bytes(bytes: &[u8]) -> Result<WireAttachment, FeedbackErrorKind> {
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err(FeedbackErrorKind::TooLarge);
    }
    let format = image_edit::sniff_format(bytes).ok_or(FeedbackErrorKind::UnsupportedImage)?;
    Ok(WireAttachment {
        mime: format.mime(),
        data_base64: BASE64_STANDARD.encode(bytes),
    })
}

/// The JSON body sent to `/v1/feedback`. Never has a `reporter` key.
pub fn build_body(
    draft: &FeedbackDraft,
    version: &str,
) -> Result<serde_json::Value, FeedbackErrorKind> {
    let kind = validate_type(&draft.kind)?;
    let message = validate_message(&draft.message)?;
    if draft.attachments.len() > MAX_ATTACHMENTS {
        return Err(FeedbackErrorKind::TooManyAttachments);
    }
    let attachments = draft
        .attachments
        .iter()
        .map(|raw| prepare_attachment(raw))
        .collect::<Result<Vec<_>, _>>()?;
    let mut body = serde_json::json!({
        "type": kind,
        "message": message,
        "channel": CHANNEL,
        "client": { "name": CLIENT_NAME, "version": version },
    });
    if let Some(page) = sanitize_page(draft.page.as_deref()) {
        body["page"] = serde_json::Value::String(page);
    }
    if !attachments.is_empty() {
        body["attachments"] =
            serde_json::to_value(attachments).map_err(|_| FeedbackErrorKind::Protocol)?;
    }
    Ok(body)
}

/// The POST request: URL from the profile base, Bearer key, JSON body.
pub fn build_request(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    body: &serde_json::Value,
) -> Result<reqwest::Request, FeedbackErrorKind> {
    client
        .post(feedback_url(base))
        .bearer_auth(key)
        .json(body)
        .build()
        .map_err(|_| FeedbackErrorKind::Protocol)
}

/// Map the reply status (and body, only to spot `too_many_attachments`)
/// to the outcome. Redirects are not followed, so a 3xx is a `Server` error.
pub fn classify_reply(status: u16, body: &str) -> Result<(), FeedbackError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let kind = match status {
        401 | 403 => FeedbackErrorKind::Unauthorized,
        429 => FeedbackErrorKind::RateLimited,
        413 => FeedbackErrorKind::TooLarge,
        415 => FeedbackErrorKind::UnsupportedImage,
        400 if body.contains("too_many_attachments") => FeedbackErrorKind::TooManyAttachments,
        400 | 422 => FeedbackErrorKind::Invalid,
        503 => FeedbackErrorKind::Unavailable,
        _ => FeedbackErrorKind::Server,
    };
    Err(kind.into())
}

// ---------------------------------------------------------------------------
// Drops
// ---------------------------------------------------------------------------

/// Whether the feedback modal takes dropped files (set by the renderer while
/// it is open). Defense in depth only: the PATHS come from the native drop
/// event, never from the renderer.
#[derive(Default)]
pub struct FeedbackDropState {
    accepting: AtomicBool,
}

impl FeedbackDropState {
    pub fn set_accepting(&self, accepting: bool) {
        self.accepting.store(accepting, Ordering::SeqCst);
    }

    pub fn accepts_drop(&self) -> bool {
        self.accepting.load(Ordering::SeqCst)
    }
}

/// Why one dropped file was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DropReject {
    TooLarge,
    UnsupportedImage,
    NotAllowed,
    Unreadable,
}

/// A dropped screenshot handed to the renderer (bytes only, no path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DroppedImage {
    pub mime: &'static str,
    pub data_base64: String,
}

/// What a drop produced, in drop order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DropOutcome {
    pub images: Vec<DroppedImage>,
    pub rejected: Vec<DropReject>,
}

/// Read one file the user dropped, with the attachment tray's guards: the
/// app's own data folder and the sensitive-path deny-list are refused,
/// symlinks are not followed, only regular files up to
/// [`MAX_ATTACHMENT_BYTES`] are read, and the type is sniffed from bytes.
pub fn read_dropped_image(
    app_data: &Path,
    home: Option<&Path>,
    path: &Path,
) -> Result<DroppedImage, DropReject> {
    let canonical = std::fs::canonicalize(path).map_err(|_| DropReject::Unreadable)?;
    // A FIFO or device would block the open (and the thread) forever:
    // refuse anything but a regular file before opening it.
    if !std::fs::metadata(&canonical)
        .map_err(|_| DropReject::Unreadable)?
        .is_file()
    {
        return Err(DropReject::UnsupportedImage);
    }
    let app_root = std::fs::canonicalize(crate::realm::root_of(app_data))
        .unwrap_or_else(|_| crate::realm::root_of(app_data).to_path_buf());
    if crate::tools::grants::is_protected(&app_root, &canonical)
        || crate::tools::grants::is_sensitive_write_target(home, &canonical)
        || crate::attachments::is_read_secret(home, &canonical)
    {
        return Err(DropReject::NotAllowed);
    }
    let file =
        crate::attachments::open_no_follow(&canonical).map_err(|_| DropReject::Unreadable)?;
    let meta = file.metadata().map_err(|_| DropReject::Unreadable)?;
    if !meta.is_file() {
        return Err(DropReject::UnsupportedImage);
    }
    if meta.len() > MAX_ATTACHMENT_BYTES as u64 {
        return Err(DropReject::TooLarge);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_ATTACHMENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| DropReject::Unreadable)?;
    match attachment_from_bytes(&bytes) {
        Ok(wire) => Ok(DroppedImage {
            mime: wire.mime,
            data_base64: wire.data_base64,
        }),
        Err(FeedbackErrorKind::TooLarge) => Err(DropReject::TooLarge),
        Err(_) => Err(DropReject::UnsupportedImage),
    }
}

/// Read every dropped file (at most [`MAX_ATTACHMENTS`] are read; the
/// renderer blocks whatever does not fit its tray and says so).
pub fn read_dropped(app_data: &Path, home: Option<&Path>, paths: &[PathBuf]) -> DropOutcome {
    let mut outcome = DropOutcome::default();
    for (index, path) in paths.iter().enumerate() {
        if index > MAX_ATTACHMENTS {
            // One past the cap is enough for the renderer to say "up to 5".
            break;
        }
        match read_dropped_image(app_data, home, path) {
            Ok(image) => outcome.images.push(image),
            Err(reject) => outcome.rejected.push(reject),
        }
    }
    outcome
}

/// A drop on the main window while the modal is open.
pub fn stage_dropped(app: &AppHandle, paths: Vec<PathBuf>) {
    let Ok(app_data) = app.path().app_data_dir() else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let home = std::env::home_dir();
        let outcome = read_dropped(&app_data, home.as_deref(), &paths);
        let _ = app.emit_to("main", DROPPED_EVENT, outcome);
    });
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// The modal is open (drops go to it) or closed.
#[tauri::command]
pub fn feedback_set_accepting(app: AppHandle, accepting: bool) {
    app.state::<FeedbackDropState>().set_accepting(accepting);
}

/// Send the report to the active profile's backend.
#[tauri::command]
pub async fn feedback_send(app: AppHandle, draft: FeedbackDraft) -> Result<(), FeedbackError> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|_| FeedbackErrorKind::Protocol)?;
    let store = profile::load_or_seed(&dir).map_err(|_| FeedbackErrorKind::Protocol)?;
    let Some(active) = store.active_profile.clone() else {
        return Err(FeedbackErrorKind::MissingKey.into());
    };
    let version = app.package_info().version.to_string();
    // Decoding and re-encoding up to 25 MB of base64 is CPU work.
    let body = tauri::async_runtime::spawn_blocking(move || build_body(&draft, &version))
        .await
        .map_err(|_| FeedbackErrorKind::Protocol)??;
    let key = chat::read_profile_key(&active).map_err(|kind| match kind {
        chat::ErrorKind::MissingKey => FeedbackErrorKind::MissingKey,
        _ => FeedbackErrorKind::Protocol,
    })?;
    let base = chat::inference_base(&active).ok_or(FeedbackErrorKind::Protocol)?;
    send(&base, &key, &body).await
}

/// POST `body` and classify the reply (body read with a small cap).
pub async fn send(base: &str, key: &str, body: &serde_json::Value) -> Result<(), FeedbackError> {
    use futures_util::StreamExt as _;
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(chat::CONNECT_TIMEOUT_SECS))
        .timeout(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| FeedbackErrorKind::Protocol)?;
    let request = build_request(&client, base, key, body)?;
    let response = client
        .execute(request)
        .await
        .map_err(|_| FeedbackErrorKind::Network)?;
    let status = response.status().as_u16();
    let mut reply = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else { break };
        let room = MAX_REPLY_BYTES.saturating_sub(reply.len());
        reply.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if reply.len() >= MAX_REPLY_BYTES {
            break;
        }
    }
    classify_reply(status, &String::from_utf8_lossy(&reply))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    fn png_b64() -> String {
        BASE64_STANDARD.encode(PNG)
    }

    fn draft() -> FeedbackDraft {
        FeedbackDraft {
            kind: "bug".into(),
            message: "  The export button does nothing.  ".into(),
            page: Some("/settings/folders".into()),
            attachments: vec![png_b64()],
        }
    }

    #[test]
    fn url_is_the_profile_inference_base_plus_feedback() {
        assert_eq!(
            feedback_url(profile::NAN_INFERENCE_BASE),
            "https://api.nan.builders/v1/feedback"
        );
        assert_eq!(
            feedback_url(profile::HELMCODE_INFERENCE_BASE),
            "https://api.helmcode.com/v1/feedback"
        );
        assert_eq!(
            feedback_url("http://127.0.0.1:9/v1/"),
            "http://127.0.0.1:9/v1/feedback"
        );
    }

    #[test]
    fn body_has_channel_desktop_client_and_no_reporter() {
        let body = build_body(&draft(), "1.2.3").unwrap();
        assert_eq!(body["type"], "bug");
        assert_eq!(body["message"], "The export button does nothing.");
        assert_eq!(body["channel"], "desktop");
        assert_eq!(body["client"]["name"], "nan-desktop");
        assert_eq!(body["client"]["version"], "1.2.3");
        assert_eq!(body["page"], "/settings/folders");
        assert!(body.get("reporter").is_none());
        assert_eq!(body["attachments"][0]["mime"], "image/png");
        assert_eq!(body["attachments"][0]["data_base64"], png_b64());
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        for key in keys {
            assert!(
                [
                    "type",
                    "message",
                    "channel",
                    "client",
                    "page",
                    "attachments"
                ]
                .contains(&key.as_str()),
                "unexpected key {key}"
            );
        }
    }

    #[test]
    fn body_without_screenshots_or_page_omits_them() {
        let mut d = draft();
        d.attachments.clear();
        d.page = None;
        let body = build_body(&d, "1.2.3").unwrap();
        assert!(body.get("attachments").is_none());
        assert!(body.get("page").is_none());
    }

    #[test]
    fn every_type_is_accepted_and_others_are_not() {
        for kind in FEEDBACK_TYPES {
            assert_eq!(validate_type(kind), Ok(kind));
        }
        assert_eq!(validate_type("praise"), Err(FeedbackErrorKind::Invalid));
        assert_eq!(validate_type("BUG"), Err(FeedbackErrorKind::Invalid));
    }

    #[test]
    fn message_bounds_count_characters() {
        assert_eq!(validate_message("   "), Err(FeedbackErrorKind::Invalid));
        assert_eq!(validate_message(""), Err(FeedbackErrorKind::Invalid));
        assert!(validate_message(&"é".repeat(MAX_MESSAGE_CHARS)).is_ok());
        assert_eq!(
            validate_message(&"a".repeat(MAX_MESSAGE_CHARS + 1)),
            Err(FeedbackErrorKind::Invalid)
        );
    }

    #[test]
    fn page_keeps_coarse_views_and_drops_anything_else() {
        assert_eq!(sanitize_page(Some("/chat")), Some("/chat".into()));
        assert_eq!(
            sanitize_page(Some("/settings/folders")),
            Some("/settings/folders".into())
        );
        assert_eq!(sanitize_page(Some("/Users/me/secret.txt")), None);
        assert_eq!(sanitize_page(Some("C:\\Users\\me")), None);
        assert_eq!(sanitize_page(Some("/chat?id=12")), None);
        assert_eq!(sanitize_page(Some("chat")), None);
        assert_eq!(
            sanitize_page(Some(&format!("/{}", "a".repeat(MAX_PAGE_CHARS)))),
            None
        );
        assert_eq!(sanitize_page(None), None);
    }

    #[test]
    fn a_sixth_screenshot_is_refused() {
        let mut d = draft();
        d.attachments = vec![png_b64(); MAX_ATTACHMENTS + 1];
        assert_eq!(
            build_body(&d, "1").unwrap_err(),
            FeedbackErrorKind::TooManyAttachments
        );
        d.attachments.pop();
        assert!(build_body(&d, "1").is_ok());
    }

    #[test]
    fn screenshots_are_sniffed_and_bounded() {
        let gif = BASE64_STANDARD.encode(b"GIF89a\x01\x00");
        assert_eq!(
            prepare_attachment(&gif),
            Err(FeedbackErrorKind::UnsupportedImage)
        );
        assert_eq!(
            prepare_attachment("%%%"),
            Err(FeedbackErrorKind::UnsupportedImage)
        );
        let mut big = PNG.to_vec();
        big.resize(MAX_ATTACHMENT_BYTES + 1, 0);
        assert_eq!(
            prepare_attachment(&BASE64_STANDARD.encode(&big)),
            Err(FeedbackErrorKind::TooLarge)
        );
        let mut ok = PNG.to_vec();
        ok.resize(MAX_ATTACHMENT_BYTES, 0);
        assert!(prepare_attachment(&BASE64_STANDARD.encode(&ok)).is_ok());
        let jpeg = BASE64_STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0]);
        assert_eq!(prepare_attachment(&jpeg).unwrap().mime, "image/jpeg");
        let webp = BASE64_STANDARD.encode(b"RIFF\0\0\0\0WEBPVP8 ");
        assert_eq!(prepare_attachment(&webp).unwrap().mime, "image/webp");
    }

    #[test]
    fn request_carries_bearer_json_and_profile_url() {
        let client = reqwest::Client::new();
        let body = build_body(&draft(), "0.2.24").unwrap();
        let request =
            build_request(&client, profile::HELMCODE_INFERENCE_BASE, "sk-test", &body).unwrap();
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(
            request.url().as_str(),
            "https://api.helmcode.com/v1/feedback"
        );
        assert_eq!(request.headers()["authorization"], "Bearer sk-test");
        assert_eq!(request.headers()["content-type"], "application/json");
        let sent: serde_json::Value =
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(sent, body);
    }

    #[test]
    fn success_and_rate_limit_carry_no_server_text() {
        let reply = r#"{"id":"fb_01","message":"Thanks for your feedback!"}"#;
        assert_eq!(classify_reply(201, reply), Ok(()));
        assert_eq!(classify_reply(201, "not json"), Ok(()));
        let openai = r#"{"error":{"message":"Try\u0007 again\u001b[31m","type":"rate_limit_exceeded","code":"rate_limited"}}"#;
        assert_eq!(
            classify_reply(429, openai),
            Err(FeedbackErrorKind::RateLimited.into())
        );
    }

    #[test]
    fn other_errors_map_to_kinds() {
        let cases = [
            (
                400,
                r#"{"error":{"message":"x","code":"invalid_payload"}}"#,
                FeedbackErrorKind::Invalid,
            ),
            (
                400,
                r#"{"error":{"message":"x","code":"too_many_attachments"}}"#,
                FeedbackErrorKind::TooManyAttachments,
            ),
            (401, "", FeedbackErrorKind::Unauthorized),
            (302, "", FeedbackErrorKind::Server),
            (413, "", FeedbackErrorKind::TooLarge),
            (415, "", FeedbackErrorKind::UnsupportedImage),
            (503, "", FeedbackErrorKind::Unavailable),
            (500, r#"{"message":"boom"}"#, FeedbackErrorKind::Server),
            (404, "", FeedbackErrorKind::Server),
        ];
        for (status, body, kind) in cases {
            assert_eq!(classify_reply(status, body), Err(kind.into()), "{status}");
        }
    }

    #[test]
    fn errors_serialize_as_a_bare_kind() {
        assert_eq!(
            serde_json::to_value(FeedbackError::from(FeedbackErrorKind::RateLimited)).unwrap(),
            serde_json::json!({"kind": "rate_limited"})
        );
    }

    // ---- send() against a local one-shot HTTP server ----------------------

    /// Serve ONE request with `reply` (raw HTTP bytes) and hand back what
    /// the client sent. The body is read to its Content-Length first.
    fn one_shot(reply: Vec<u8>) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 8192];
            let head_end = loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    return raw;
                }
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let head = String::from_utf8_lossy(&raw[..head_end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while raw.len() < head_end + length {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let _ = stream.write_all(&reply);
            let _ = stream.flush();
            raw
        });
        (base, handle)
    }

    fn http(status: &str, extra: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn send_posts_the_body_with_the_bearer_and_accepts_201() {
        let (base, server) = one_shot(http(
            "201 Created",
            "",
            br#"{"id":"fb_01","message":"Thanks for your feedback!"}"#,
        ));
        let body = build_body(&draft(), "0.2.24").unwrap();
        assert_eq!(block_on(send(&base, "sk-test", &body)), Ok(()));
        let raw = String::from_utf8(server.join().unwrap()).unwrap();
        assert!(raw.starts_with("POST /v1/feedback HTTP/1.1\r\n"), "{raw}");
        assert!(
            raw.to_lowercase()
                .contains("authorization: bearer sk-test\r\n")
        );
        let json_start = raw.find("\r\n\r\n").unwrap() + 4;
        let sent: serde_json::Value = serde_json::from_str(&raw[json_start..]).unwrap();
        assert_eq!(sent, body);
    }

    #[test]
    fn send_does_not_follow_a_redirect() {
        let (base, server) = one_shot(http(
            "302 Found",
            "Location: http://127.0.0.1:9/elsewhere\r\n",
            b"",
        ));
        let body = build_body(&draft(), "1").unwrap();
        assert_eq!(
            block_on(send(&base, "sk-test", &body)),
            Err(FeedbackErrorKind::Server.into())
        );
        server.join().unwrap();
    }

    #[test]
    fn send_caps_a_huge_reply_without_hanging() {
        let huge = vec![b'x'; MAX_REPLY_BYTES * 8];
        let (base, server) = one_shot(http("429 Too Many Requests", "", &huge));
        let body = build_body(&draft(), "1").unwrap();
        assert_eq!(
            block_on(send(&base, "sk-test", &body)),
            Err(FeedbackErrorKind::RateLimited.into())
        );
        server.join().unwrap();
    }

    #[test]
    fn send_to_a_closed_port_is_a_network_error() {
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let body = build_body(&draft(), "1").unwrap();
        assert_eq!(
            block_on(send(&format!("http://127.0.0.1:{port}/v1"), "sk", &body)),
            Err(FeedbackErrorKind::Network.into())
        );
    }

    #[test]
    fn drops_from_the_sensitive_deny_list_are_not_read() {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        let key = ssh.join("id_rsa.png");
        std::fs::write(&key, PNG).unwrap();
        let data = tempfile::tempdir().unwrap();
        assert_eq!(
            read_dropped_image(&data.path().join("app"), Some(home.path()), &key),
            Err(DropReject::NotAllowed)
        );
    }

    #[test]
    fn a_dotenv_renamed_to_png_is_not_read_anywhere() {
        // Only the read-secret rule covers it: outside $HOME's deny-list,
        // no home given, an image extension.
        let project = tempfile::tempdir().unwrap();
        let env = project.path().join(".env.png");
        std::fs::write(&env, PNG).unwrap();
        let data = tempfile::tempdir().unwrap();
        assert_eq!(
            read_dropped_image(&data.path().join("app"), None, &env),
            Err(DropReject::NotAllowed)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_fifo_is_refused_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.png");
        let status = crate::process::hidden_command("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        let data = tempfile::tempdir().unwrap();
        assert_eq!(
            read_dropped_image(&data.path().join("app"), None, &fifo),
            Err(DropReject::UnsupportedImage)
        );
    }

    #[test]
    fn dropped_files_are_read_sniffed_and_bounded() {
        let data = tempfile::tempdir().unwrap();
        let app_data = data.path().join("app");
        std::fs::create_dir_all(&app_data).unwrap();
        let user = tempfile::tempdir().unwrap();
        let png = user.path().join("shot.png");
        std::fs::write(&png, PNG).unwrap();
        let gif = user.path().join("anim.gif");
        std::fs::write(&gif, b"GIF89a\x01\x00").unwrap();
        let big = user.path().join("big.png");
        let mut bytes = PNG.to_vec();
        bytes.resize(MAX_ATTACHMENT_BYTES + 1, 0);
        std::fs::write(&big, bytes).unwrap();
        let missing = user.path().join("missing.png");

        let outcome = read_dropped(&app_data, None, &[png, gif, big, missing]);
        assert_eq!(outcome.images.len(), 1);
        assert_eq!(outcome.images[0].mime, "image/png");
        assert_eq!(outcome.images[0].data_base64, png_b64());
        assert_eq!(
            outcome.rejected,
            vec![
                DropReject::UnsupportedImage,
                DropReject::TooLarge,
                DropReject::Unreadable
            ]
        );
    }

    #[test]
    fn files_inside_the_app_data_folder_are_not_read() {
        let data = tempfile::tempdir().unwrap();
        let inside = data.path().join("shot.png");
        std::fs::write(&inside, PNG).unwrap();
        assert_eq!(
            read_dropped_image(data.path(), None, &inside),
            Err(DropReject::NotAllowed)
        );
    }

    #[test]
    fn a_large_drop_reads_one_past_the_cap_only() {
        let data = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = (0..9)
            .map(|i| {
                let path = user.path().join(format!("{i}.png"));
                std::fs::write(&path, PNG).unwrap();
                path
            })
            .collect();
        let outcome = read_dropped(&data.path().join("app"), None, &paths);
        assert_eq!(outcome.images.len(), MAX_ATTACHMENTS + 1);
    }

    #[test]
    fn drop_state_starts_closed() {
        let state = FeedbackDropState::default();
        assert!(!state.accepts_drop());
        state.set_accepting(true);
        assert!(state.accepts_drop());
    }
}
