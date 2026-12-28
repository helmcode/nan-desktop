//! Image EDITING on the profile's platform API, a per-tenant route (see
//! [`images::edits_url`]): community `POST /v1/images/edits`, enterprise
//! `POST /v1/desktop/images/edits`. Both tenants serve it to DESKTOP
//! sessions only, so the request carries the profile's desktop session JWT
//! (vault account `<profile>.session`, the same credential web search and
//! memory sync use), never the inference key.
//!
//! Contract (multipart/form-data): `prompt` (the edit instruction,
//! 1..=2000 chars; OpenAI field name, the platform reads `prompt`),
//! `image[]` (1..=N image files, N set by the tenant's edit model: see
//! [`edit_caps_for`]), `n=1`. The reply is ALWAYS
//! `{"data":[{"b64_json": ...}]}`; a `url` reply is a protocol error and is
//! never fetched. Status mapping (UI kinds): 400 `invalid_request`, 401
//! `unauthorized`, 403 `tier_restricted`, 404 `not_available` (the feature
//! is not deployed or not enabled for this account, e.g. the enterprise
//! route briefly unmounted), 429 `rate_limited`, anything else `server`.
//!
//! Sources. The renderer only NAMES images; the bytes are read from disk
//! by this core and never cross the IPC boundary. A source is accepted
//! only when it is one of this app's own images:
//!
//! - a chat image (`<app data>/images/<uuid>.<png|jpg>`, a generated or edited
//!   result, referenced by its `media_path` or tool artifact path), or
//! - a STAGED copy (`<app data>/images/staged/<uuid>.<png|jpg|webp>`) of
//!   a user file: either chosen with the NATIVE multi-select dialog the
//!   core opens ([`image_edit_pick`]) or dropped on the chat window (the
//!   window's native drop event, [`stage_dropped`]), from ANY folder: the
//!   path comes from the OS, never from the renderer, so no folder grant is
//!   needed and none is widened; or a user file the chat or the preview
//!   pane shows ([`image_edit_stage`]), which the RENDERER names and which
//!   must therefore sit under one of the profile's folder grants. Every
//!   copy is refused on the sensitive-path deny-list (credentials, login
//!   items, shell startup files, key files, `.env`) and inside the app data
//!   folder. The validated bytes are copied into the staged folder so the
//!   tray can show a thumbnail through the asset protocol (scope
//!   `$APPDATA/images/**`), or
//! - an image the user attached to a sent message
//!   (`<app data>/images/attachments/<uuid>.jpg`, already prepared by the
//!   attachments core).
//!
//! - a MARKED copy (`<app data>/images/annotations/<uuid>.png`, the chat's
//!   region tools): the base with the user's magenta marks, rendered by the
//!   renderer and written by [`image_edit_stage_annotation`]. It is passed
//!   apart (`annotation_path`), goes SECOND (right after the base), rides in
//!   the one wire slot above the user's cap ([`EditCaps`]) and is deleted
//!   when its edit ends.
//!
//! Every source is re-verified at edit time: regular file (never a
//! symlink), inside those two folders, at most [`MAX_EDIT_IMAGE_BYTES`]
//! (one cap for both tenants, also enforced when a file is picked or
//! staged), PNG/JPEG/WebP by magic bytes, 1..=[`edit_caps_for`]
//! user sources (plus the marked copy) for the profile's edit model (refused locally first, before the
//! server would 400).
//!
//! Shrinking. Both platforms forward the images to the image bridge
//! (`platform/devops` `cloudflare/nan-images-bridge/src/index.js`), whose
//! limits are the real ones: `MAX_EDIT_IMAGE_BYTES = 4 MiB` decoded per
//! image and `MAX_EDIT_BODY_BYTES = 18 MiB` for the whole JSON body. A
//! normal phone photo is above the first, so right before the upload the
//! in-memory copy of a source that does not fit is downscaled and
//! re-encoded ([`crate::image_edit_fit`]); the file on disk is never
//! touched and an image that already fits is sent byte for byte.
//!
//! Lifecycle and persistence reuse the generation surface: the same
//! per-conversation registry (`image_cancel` stops an edit too) and the
//! same `images://started|done|error|stopped` events, plus
//! `images://progress {conversation_id, stage}` (`uploading`, `saving`).
//! The result is saved like a generated image (`images::save_image`:
//! `.jpg` for a JPEG reply, `.png` otherwise; R2-independent, the bytes
//! arrive inline) and persisted as a CHILD assistant row whose
//! `parent_message_id` links the message the source image came from.
//!
//! Privacy: the instruction and the image bytes are never logged; nothing
//! in this module logs at all.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Window};

use crate::chat;
use crate::chat_store;
use crate::images;
use crate::tools::grants;

/// The model the profile's edit route runs (stored on the result row; the
/// app never sends it). See [`crate::profile::image_edit_model`].
pub fn edit_model_for(profile_id: &str) -> Option<&'static str> {
    crate::profile::image_edit_model(profile_id)
}

/// Most images the USER sends per edit (the base plus up to 4 references).
pub const MAX_USER_EDIT_IMAGES: usize = 5;

/// Most images one edit REQUEST carries (bridge `MAX_EDIT_IMAGES`): the
/// user's [`MAX_USER_EDIT_IMAGES`] plus the region tools' marked copy.
pub const MAX_EDIT_REQUEST_IMAGES: usize = MAX_USER_EDIT_IMAGES + 1;

/// How many images an edit on a model takes: `user` images the user picks
/// (base + references) and `request` images on the wire (the marked copy
/// rides in the one extra slot).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditCaps {
    pub user: usize,
    pub request: usize,
}

/// The caps of an edit on `model` (the bridge's contract): the desktop
/// image model both tenants run ([`crate::profile::DESKTOP_IMAGE_MODEL`])
/// takes 5 user images and 6 on the wire. Unknown models get the strictest
/// caps (the base alone, no marked copy).
pub fn edit_caps_for(model: &str) -> EditCaps {
    match model {
        crate::profile::DESKTOP_IMAGE_MODEL => EditCaps {
            user: MAX_USER_EDIT_IMAGES,
            request: MAX_EDIT_REQUEST_IMAGES,
        },
        _ => EditCaps {
            user: 1,
            request: 1,
        },
    }
}

/// Largest source file accepted (20 MiB, both tenants). Larger than what
/// the bridge takes per image on purpose: a source over the bridge's limit
/// is shrunk before the upload ([`crate::image_edit_fit`]), so this only
/// bounds what the core reads and decodes.
pub const MAX_EDIT_IMAGE_BYTES: u64 = 20 << 20;

/// Longest instruction accepted, in characters (platform contract).
pub const MAX_INSTRUCTION_CHARS: usize = 2000;

/// Largest edit reply body read (base64 of a large PNG plus JSON framing).
pub const MAX_EDIT_RESPONSE_BYTES: u64 = 64 << 20;

/// Folder (under the images folder) holding the user's staged picks.
pub const STAGED_DIR: &str = "staged";

/// Folder (under the images folder) holding the region tools' MARKED
/// copies: the base with the user's region marks painted on (PNG, rendered
/// by the renderer). A marked copy is single-use: it rides along one edit as
/// the second image ([`edit_images`] `annotation_path`), is deleted when
/// that edit ends, and is never shown in the chat. Kept apart from the
/// staged picks so deleting it can never touch a pick the chat still reuses.
pub const ANNOTATIONS_DIR: &str = "annotations";

// ---------------------------------------------------------------------------
// Error kinds (serialized snake_case; the renderer maps them to copy)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EditErrorKind {
    // ---- local validation (before any network work) ----
    /// Blank, or longer than [`MAX_INSTRUCTION_CHARS`].
    InvalidInstruction,
    /// No source image.
    NoImages,
    /// More sources than the edit model accepts ([`edit_caps_for`]).
    TooManyImages,
    /// A source is larger than [`MAX_EDIT_IMAGE_BYTES`].
    ImageTooLarge,
    /// A source has more pixels than the core decodes to shrink it
    /// (50 MP, [`crate::attachments::MAX_DECODED_PIXELS`]).
    ImageTooManyPixels,
    /// A source is not PNG, JPEG or WebP (magic bytes).
    UnsupportedImage,
    /// A source is not one of this app's images, or a pick sits outside
    /// every folder grant / on the sensitive deny-list.
    SourceNotAllowed,
    /// The parent message is not a row of the conversation.
    InvalidParent,
    // ---- remote ----
    /// No desktop session in the vault for the profile.
    MissingKey,
    /// 401: the session is no longer valid.
    Unauthorized,
    /// 404: editing is not available for this account.
    NotAvailable,
    /// 403: the plan does not include image editing.
    TierRestricted,
    /// 400: the platform refused the request.
    InvalidRequest,
    /// 429.
    RateLimited,
    Busy,
    ServiceUnavailable,
    TimedOut,
    /// Other non-2xx status.
    Server,
    /// Transport failure.
    Network,
    /// Local failure (store, files) or a malformed reply.
    Protocol,
    /// The reply image could not be decoded.
    Decode,
}

impl EditErrorKind {
    /// The wire string (same as the serde form), for command errors.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInstruction => "invalid_instruction",
            Self::NoImages => "no_images",
            Self::TooManyImages => "too_many_images",
            Self::ImageTooLarge => "image_too_large",
            Self::ImageTooManyPixels => "image_too_many_pixels",
            Self::UnsupportedImage => "unsupported_image",
            Self::SourceNotAllowed => "source_not_allowed",
            Self::InvalidParent => "invalid_parent",
            Self::MissingKey => "missing_key",
            Self::Unauthorized => "unauthorized",
            Self::NotAvailable => "not_available",
            Self::TierRestricted => "tier_restricted",
            Self::InvalidRequest => "invalid_request",
            Self::RateLimited => "rate_limited",
            Self::Busy => "busy",
            Self::ServiceUnavailable => "service_unavailable",
            Self::TimedOut => "timed_out",
            Self::Server => "server",
            Self::Network => "network",
            Self::Protocol => "protocol",
            Self::Decode => "decode",
        }
    }
}

impl From<chat::ErrorKind> for EditErrorKind {
    fn from(kind: chat::ErrorKind) -> Self {
        match kind {
            chat::ErrorKind::MissingKey => Self::MissingKey,
            chat::ErrorKind::Unauthorized => Self::Unauthorized,
            chat::ErrorKind::RateLimited => Self::RateLimited,
            chat::ErrorKind::Server => Self::Server,
            chat::ErrorKind::Network => Self::Network,
            chat::ErrorKind::Protocol => Self::Protocol,
            chat::ErrorKind::Decode => Self::Decode,
        }
    }
}

/// Classify a non-2xx status of the edits endpoint.
pub fn classify_edit_status(status: u16) -> EditErrorKind {
    match status {
        400 => EditErrorKind::InvalidRequest,
        401 => EditErrorKind::Unauthorized,
        403 => EditErrorKind::TierRestricted,
        404 => EditErrorKind::NotAvailable,
        429 => EditErrorKind::RateLimited,
        _ => EditErrorKind::Server,
    }
}

// ---------------------------------------------------------------------------
// Pure validation
// ---------------------------------------------------------------------------

/// Image formats the edit endpoint accepts, detected by magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
}

impl ImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

/// Detect PNG / JPEG / WebP from the leading bytes (the extension is never
/// trusted).
pub fn sniff_format(bytes: &[u8]) -> Option<ImageFormat> {
    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.starts_with(&PNG) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    None
}

/// Trim and bound the instruction: non-blank, at most
/// [`MAX_INSTRUCTION_CHARS`] characters (not bytes).
pub fn validate_instruction(raw: &str) -> Result<String, EditErrorKind> {
    let instruction = raw.trim();
    if instruction.is_empty() || instruction.chars().count() > MAX_INSTRUCTION_CHARS {
        return Err(EditErrorKind::InvalidInstruction);
    }
    Ok(instruction.to_string())
}

/// 1..=`max` sources (`max` from [`edit_caps_for`]).
pub fn validate_source_count(count: usize, max: usize) -> Result<(), EditErrorKind> {
    match count {
        0 => Err(EditErrorKind::NoImages),
        n if n > max => Err(EditErrorKind::TooManyImages),
        _ => Ok(()),
    }
}

/// The staged-picks folder: `<app data>/images/staged`.
pub fn staged_dir(app_data: &Path) -> PathBuf {
    images::images_dir(app_data).join(STAGED_DIR)
}

/// The marked-copies folder: `<app data>/images/annotations`.
pub fn annotations_dir(app_data: &Path) -> PathBuf {
    images::images_dir(app_data).join(ANNOTATIONS_DIR)
}

/// `<uuid>.<ext>` with an allowed image extension.
fn is_app_image_name(name: &str, allowed: &[&str]) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    uuid::Uuid::parse_str(stem).is_ok() && allowed.iter().any(|a| ext.eq_ignore_ascii_case(a))
}

/// Resolve `raw` as an edit source this app owns (see module docs): a
/// regular file (never a symlink) directly inside the images folder
/// (`<uuid>.<png|jpg>`), the staged folder (`<uuid>.<png|jpg|webp>`) or the
/// sent attachments' folder (`<uuid>.jpg`), at most
/// [`MAX_EDIT_IMAGE_BYTES`]. Returns the canonical path. Magic bytes are
/// checked by [`load_source`].
pub fn resolve_edit_source(app_data: &Path, raw: &str) -> Result<PathBuf, EditErrorKind> {
    let raw = Path::new(raw.trim());
    let meta = std::fs::symlink_metadata(raw).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    if !meta.file_type().is_file() {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    let canonical = std::fs::canonicalize(raw).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    let images = std::fs::canonicalize(images::images_dir(app_data))
        .map_err(|_| EditErrorKind::SourceNotAllowed)?;
    let staged = images.join(STAGED_DIR);
    let attached = images.join(crate::attachments::IMAGES_SUBDIR);
    let name = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let parent = canonical.parent();
    let in_images = parent == Some(images.as_path());
    let in_staged = parent == Some(staged.as_path());
    let in_attached = parent == Some(attached.as_path());
    let owned = (in_images && is_app_image_name(name, &images::SAVED_EXTENSIONS))
        || (in_staged && is_app_image_name(name, &["png", "jpg", "jpeg", "webp"]))
        || (in_attached && is_app_image_name(name, &["jpg"]));
    if !owned {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    if meta.len() > MAX_EDIT_IMAGE_BYTES {
        return Err(EditErrorKind::ImageTooLarge);
    }
    Ok(canonical)
}

/// One source ready to upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSource {
    pub bytes: Vec<u8>,
    pub format: ImageFormat,
}

/// Read and check a source's bytes (size again, then magic bytes). Reads at
/// most one byte past the cap, so a file that grew after the metadata check
/// is refused without being read whole.
fn read_image_file(path: &Path) -> Result<EditSource, EditErrorKind> {
    let file =
        crate::attachments::open_no_follow(path).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    read_image_handle(file)
}

/// [`read_image_file`] on a handle that is already open (what was checked
/// is what is read).
fn read_image_handle(file: std::fs::File) -> Result<EditSource, EditErrorKind> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    file.take(MAX_EDIT_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| EditErrorKind::SourceNotAllowed)?;
    if bytes.len() as u64 > MAX_EDIT_IMAGE_BYTES {
        return Err(EditErrorKind::ImageTooLarge);
    }
    let format = sniff_format(&bytes).ok_or(EditErrorKind::UnsupportedImage)?;
    Ok(EditSource { bytes, format })
}

/// [`resolve_edit_source`] + read + magic-byte check.
pub fn load_source(app_data: &Path, raw: &str) -> Result<EditSource, EditErrorKind> {
    let path = resolve_edit_source(app_data, raw)?;
    read_image_file(&path)
}

/// Read only the leading bytes of a file (cheap magic check before the
/// edit task is spawned).
fn sniff_file(path: &Path) -> Result<ImageFormat, EditErrorKind> {
    use std::io::Read as _;
    let mut head = [0u8; 12];
    let mut file =
        crate::attachments::open_no_follow(path).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    let mut filled = 0;
    while filled < head.len() {
        match file.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return Err(EditErrorKind::SourceNotAllowed),
        }
    }
    sniff_format(&head[..filled]).ok_or(EditErrorKind::UnsupportedImage)
}

/// Everything the command validates before spawning the task: the
/// instruction, the source count against the edit model's cap (`max`, from
/// [`edit_caps_for`]), and each source (ownership, size, magic).
/// Returns the trimmed instruction and the canonical source paths.
pub fn validate_edit_request(
    app_data: &Path,
    instruction: &str,
    source_paths: &[String],
    max: usize,
) -> Result<(String, Vec<PathBuf>), EditErrorKind> {
    let instruction = validate_instruction(instruction)?;
    validate_source_count(source_paths.len(), max)?;
    let mut paths = Vec::with_capacity(source_paths.len());
    for raw in source_paths {
        let path = resolve_edit_source(app_data, raw)?;
        sniff_file(&path)?;
        paths.push(path);
    }
    Ok((instruction, paths))
}

/// Resolve `raw` as a marked copy this app wrote: a regular PNG file (never
/// a symlink) named `<uuid>.png` directly inside [`annotations_dir`], at
/// most [`MAX_EDIT_IMAGE_BYTES`]. Returns the canonical path.
pub fn resolve_annotation(app_data: &Path, raw: &str) -> Result<PathBuf, EditErrorKind> {
    let raw = Path::new(raw.trim());
    let meta = std::fs::symlink_metadata(raw).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    if !meta.file_type().is_file() {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    let canonical = std::fs::canonicalize(raw).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    let dir = std::fs::canonicalize(annotations_dir(app_data))
        .map_err(|_| EditErrorKind::SourceNotAllowed)?;
    let name = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if canonical.parent() != Some(dir.as_path()) || !is_app_image_name(name, &["png"]) {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    if meta.len() > MAX_EDIT_IMAGE_BYTES {
        return Err(EditErrorKind::ImageTooLarge);
    }
    if sniff_file(&canonical)? != ImageFormat::Png {
        return Err(EditErrorKind::UnsupportedImage);
    }
    Ok(canonical)
}

/// [`validate_edit_request`] for an edit that may carry a marked copy: the
/// user's sources are capped at `caps.user`; the marked copy rides in the
/// extra wire slot (`caps.request`) and goes SECOND, right after the base
/// (so it needs a base and a model that takes two images on the wire).
/// Returns the trimmed instruction, the canonical source paths in wire order
/// and the canonical marked copy (to delete once the edit ends).
pub fn validate_annotated_request(
    app_data: &Path,
    instruction: &str,
    source_paths: &[String],
    annotation_path: Option<&str>,
    caps: EditCaps,
) -> Result<(String, Vec<PathBuf>, Option<PathBuf>), EditErrorKind> {
    let Some(raw) = annotation_path else {
        let (instruction, paths) =
            validate_edit_request(app_data, instruction, source_paths, caps.user)?;
        return Ok((instruction, paths, None));
    };
    if caps.request < 2 {
        return Err(EditErrorKind::TooManyImages);
    }
    let max = caps.user.min(caps.request - 1);
    let (instruction, mut paths) = validate_edit_request(app_data, instruction, source_paths, max)?;
    let annotation = resolve_annotation(app_data, raw)?;
    paths.insert(1, annotation.clone());
    Ok((instruction, paths, Some(annotation)))
}

/// Write a marked copy the renderer drew: PNG by magic bytes, at most
/// [`MAX_EDIT_IMAGE_BYTES`], saved as `<app data>/images/annotations/<uuid>.png`.
pub fn stage_annotation(app_data: &Path, bytes: &[u8]) -> Result<StagedSource, EditErrorKind> {
    if bytes.len() as u64 > MAX_EDIT_IMAGE_BYTES {
        return Err(EditErrorKind::ImageTooLarge);
    }
    if sniff_format(bytes) != Some(ImageFormat::Png) {
        return Err(EditErrorKind::UnsupportedImage);
    }
    let dir = annotations_dir(app_data);
    std::fs::create_dir_all(&dir).map_err(|_| EditErrorKind::Protocol)?;
    let path = dir.join(format!("{}.png", uuid::Uuid::new_v4()));
    std::fs::write(&path, bytes).map_err(|_| EditErrorKind::Protocol)?;
    Ok(StagedSource {
        path: path.display().to_string(),
        name: "annotation.png".to_string(),
    })
}

/// [`stage_annotation`] from the renderer's base64 (no `data:` prefix). The
/// encoded length is bounded before decoding.
pub fn stage_annotation_base64(
    app_data: &Path,
    png_base64: &str,
) -> Result<StagedSource, EditErrorKind> {
    let encoded = png_base64.trim();
    if encoded.len() as u64 > MAX_EDIT_IMAGE_BYTES.div_ceil(3) * 4 {
        return Err(EditErrorKind::ImageTooLarge);
    }
    let bytes = BASE64_STANDARD
        .decode(encoded)
        .map_err(|_| EditErrorKind::UnsupportedImage)?;
    stage_annotation(app_data, &bytes)
}

/// Deletes the marked copy when the edit task ends, whatever the outcome
/// (done, error, or cancelled: an aborted task drops its future, and this
/// guard with it).
struct RemoveOnDrop(Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

// ---------------------------------------------------------------------------
// Staging a picked local file (grants + deny-list)
// ---------------------------------------------------------------------------

/// A local file the user picked, copied into the staged folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StagedSource {
    /// The staged copy (`<app data>/images/staged/<uuid>.<ext>`).
    pub path: String,
    /// The picked file's own name, for the tray label.
    pub name: String,
}

/// Validate a file the RENDERER named (the preview pane's "Edit image" on
/// a user file) through the tools core and stage a copy: it must resolve
/// under one of `profile_id`'s grants, then everything [`stage_checked`]
/// enforces. A renderer path therefore reaches exactly what
/// `preview_read_file` can already read, only as a staged copy.
pub fn stage_picked_source(
    app_data: &Path,
    store: &grants::GrantsStore,
    profile_id: &str,
    home: Option<&Path>,
    picked: &Path,
) -> Result<StagedSource, EditErrorKind> {
    let raw = picked.to_str().ok_or(EditErrorKind::SourceNotAllowed)?;
    let (_, canonical) = grants::resolve_under_grant(store, profile_id, raw)
        .map_err(|_| EditErrorKind::SourceNotAllowed)?;
    stage_checked(app_data, home, &canonical)
}

/// Stage a file the USER chose with the native dialog or dropped on the
/// window: the path comes from the OS (the dialog the core opened, or the
/// window's native drop event), never from the renderer, so no folder grant
/// is needed, and none is widened: the copy lives in the app's own staged
/// folder. Everything else of [`stage_checked`] still applies.
pub fn stage_user_file(
    app_data: &Path,
    home: Option<&Path>,
    chosen: &Path,
) -> Result<StagedSource, EditErrorKind> {
    let canonical = std::fs::canonicalize(chosen).map_err(|_| EditErrorKind::SourceNotAllowed)?;
    stage_checked(app_data, home, &canonical)
}

/// The checks every staged copy passes, whatever produced the path: never
/// inside the app data folder (its root, all realms), never on the
/// sensitive deny-list (credential folders, key files, shell startup files,
/// credential files such as `.env`), a regular file of at most
/// [`MAX_EDIT_IMAGE_BYTES`], PNG/JPEG/WebP by magic bytes and at most 50 MP
/// by its header (what the pre-upload shrink decodes). The bytes that were
/// checked are the bytes copied.
fn stage_checked(
    app_data: &Path,
    home: Option<&Path>,
    canonical: &Path,
) -> Result<StagedSource, EditErrorKind> {
    let app_root = crate::realm::root_of(app_data);
    if grants::is_protected(app_data, canonical)
        || grants::is_protected(app_root, canonical)
        || grants::is_sensitive_write_target(home, canonical)
        || crate::attachments::is_read_secret(home, canonical)
    {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    // Opened once without following a final symlink swapped in after the
    // canonicalize (Unix), then checked on the HANDLE: what is read is what
    // was checked (the attachments core does the same).
    let file = crate::attachments::open_no_follow(canonical)
        .map_err(|_| EditErrorKind::SourceNotAllowed)?;
    let meta = file
        .metadata()
        .map_err(|_| EditErrorKind::SourceNotAllowed)?;
    if !meta.is_file() {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    if meta.len() > MAX_EDIT_IMAGE_BYTES {
        return Err(EditErrorKind::ImageTooLarge);
    }
    let source = read_image_handle(file)?;
    crate::image_edit_fit::check_dimensions(&source.bytes, source.format)?;
    let dir = staged_dir(app_data);
    std::fs::create_dir_all(&dir).map_err(|_| EditErrorKind::Protocol)?;
    let staged = dir.join(format!(
        "{}.{}",
        uuid::Uuid::new_v4(),
        source.format.extension()
    ));
    std::fs::write(&staged, &source.bytes).map_err(|_| EditErrorKind::Protocol)?;
    let name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(StagedSource {
        path: staged.display().to_string(),
        name,
    })
}

/// A chosen file that could not be staged, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RejectedSource {
    pub name: String,
    pub kind: EditErrorKind,
}

/// The outcome of one multi-select pick or drop.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct StageOutcome {
    pub staged: Vec<StagedSource>,
    pub rejected: Vec<RejectedSource>,
}

/// Stage several user-chosen files ([`stage_user_file`]). At most `room`
/// (what the edit still takes, never more than [`MAX_USER_EDIT_IMAGES`])
/// are staged; the rest are rejected as `too_many_images` without being
/// read, so nothing is copied only to be thrown away.
pub fn stage_user_files(
    app_data: &Path,
    home: Option<&Path>,
    chosen: &[PathBuf],
    room: usize,
) -> StageOutcome {
    let room = room.min(MAX_USER_EDIT_IMAGES);
    let mut outcome = StageOutcome::default();
    for path in chosen {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        if outcome.staged.len() >= room {
            outcome.rejected.push(RejectedSource {
                name,
                kind: EditErrorKind::TooManyImages,
            });
            continue;
        }
        match stage_user_file(app_data, home, path) {
            Ok(staged) => outcome.staged.push(staged),
            Err(kind) => outcome.rejected.push(RejectedSource { name, kind }),
        }
    }
    outcome
}

/// Delete staged picks and marked copies (a marked copy is normally deleted
/// when its edit ends; this catches a crash) older than `min_age` (startup,
/// best effort). Only regular files directly inside those folders; never
/// follows symlinks. Returns how many were removed.
pub fn sweep_staged_sources(
    app_data: &Path,
    min_age: std::time::Duration,
    now: std::time::SystemTime,
) -> usize {
    sweep_dir(&staged_dir(app_data), min_age, now)
        + sweep_dir(&annotations_dir(app_data), min_age, now)
}

fn sweep_dir(dir: &Path, min_age: std::time::Duration, now: std::time::SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut deleted = 0;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let old_enough = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= min_age);
        if old_enough && std::fs::remove_file(entry.path()).is_ok() {
            deleted += 1;
        }
    }
    deleted
}

// ---------------------------------------------------------------------------
// Request (multipart) + reply
// ---------------------------------------------------------------------------

/// One multipart part of the edit request, in wire order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditPart {
    Text {
        name: &'static str,
        value: String,
    },
    File {
        name: &'static str,
        file_name: String,
        mime: &'static str,
        bytes: Vec<u8>,
    },
}

/// The edit request body, part by part: `prompt` (the instruction — the
/// OpenAI field name the platform reads), one `image[]` per source
/// (`image-<n>.<ext>` with the sniffed MIME type), then `n=1`.
pub fn edit_parts(instruction: &str, sources: Vec<EditSource>) -> Vec<EditPart> {
    let mut parts = vec![EditPart::Text {
        name: "prompt",
        value: instruction.to_string(),
    }];
    for (index, source) in sources.into_iter().enumerate() {
        parts.push(EditPart::File {
            name: "image[]",
            file_name: format!("image-{}.{}", index + 1, source.format.extension()),
            mime: source.format.mime(),
            bytes: source.bytes,
        });
    }
    parts.push(EditPart::Text {
        name: "n",
        value: "1".to_string(),
    });
    parts
}

/// Turn [`edit_parts`] into a reqwest multipart form.
fn edit_form(parts: Vec<EditPart>) -> Result<reqwest::multipart::Form, EditErrorKind> {
    let mut form = reqwest::multipart::Form::new();
    for part in parts {
        form = match part {
            EditPart::Text { name, value } => form.text(name, value),
            EditPart::File {
                name,
                file_name,
                mime,
                bytes,
            } => form.part(
                name,
                reqwest::multipart::Part::bytes(bytes)
                    .file_name(file_name)
                    .mime_str(mime)
                    .map_err(|_| EditErrorKind::Protocol)?,
            ),
        };
    }
    Ok(form)
}

/// Parse the edit reply: `b64_json` only (the platform contract). A `url`
/// reply is never fetched (`protocol`); an undecodable or non-image payload
/// is `decode`.
pub fn parse_edit_response(body: &str) -> Result<Vec<u8>, EditErrorKind> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|_| EditErrorKind::Protocol)?;
    let b64 = value
        .get("data")
        .and_then(|data| data.as_array())
        .and_then(|data| data.first())
        .and_then(|item| item.get("b64_json"))
        .and_then(|b64| b64.as_str())
        .ok_or(EditErrorKind::Protocol)?;
    let bytes = BASE64_STANDARD
        .decode(b64)
        .map_err(|_| EditErrorKind::Decode)?;
    if sniff_format(&bytes).is_none() {
        return Err(EditErrorKind::Decode);
    }
    Ok(bytes)
}

/// POST the edit to `profile_id`'s edit route on `base` (see
/// [`images::edits_url`]) with the session `token` and return the decoded
/// result image. The reply body is read with a [`MAX_EDIT_RESPONSE_BYTES`]
/// cap.
pub async fn edit_at(
    base: &str,
    profile_id: &str,
    token: &str,
    instruction: &str,
    sources: Vec<EditSource>,
) -> Result<Vec<u8>, EditErrorKind> {
    use futures_util::StreamExt as _;
    let url = images::edits_url(base, profile_id).ok_or(EditErrorKind::Protocol)?;
    let form = edit_form(edit_parts(instruction, sources))?;
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(chat::CONNECT_TIMEOUT_SECS))
        .build()
        .map_err(|_| EditErrorKind::Protocol)?;
    // No overall timeout: an edit takes about a minute, like a generation.
    let response = client
        .post(url)
        .bearer_auth(token)
        .multipart(form)
        .send()
        .await
        .map_err(|_| EditErrorKind::Network)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        if status == 429
            && response
                .headers()
                .contains_key(reqwest::header::RETRY_AFTER)
        {
            return Err(EditErrorKind::Busy);
        }
        return Err(classify_edit_status(status));
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_EDIT_RESPONSE_BYTES)
    {
        return Err(EditErrorKind::Decode);
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| EditErrorKind::Network)?;
        if body.len() as u64 + chunk.len() as u64 > MAX_EDIT_RESPONSE_BYTES {
            return Err(EditErrorKind::Decode);
        }
        body.extend_from_slice(&chunk);
    }
    let body = String::from_utf8(body).map_err(|_| EditErrorKind::Protocol)?;
    parse_edit_response(&body)
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

/// Save the edit result like a generated image (`.jpg` for JPEG bytes) and
/// persist the CHILD row with the `model` that ran the edit (deleting the
/// file again if the row cannot be written). Returns the saved path.
pub fn persist_edit_result(
    app_data: &Path,
    conversation_id: i64,
    parent_message_id: Option<i64>,
    instruction: &str,
    model: &str,
    bytes: &[u8],
) -> Result<PathBuf, EditErrorKind> {
    let path =
        images::save_image(&images::images_dir(app_data), bytes).map_err(EditErrorKind::from)?;
    let media_path = path.to_string_lossy().to_string();
    let persisted = chat_store::open_db(app_data)
        .map_err(|_| EditErrorKind::Protocol)
        .and_then(|conn| {
            chat_store::insert_edited_image_message(
                &conn,
                conversation_id,
                instruction,
                model,
                &media_path,
                parent_message_id,
            )
            .and_then(|_| chat_store::touch_conversation(&conn, conversation_id))
            .map_err(|_| EditErrorKind::Protocol)
        });
    if let Err(kind) = persisted {
        let _ = std::fs::remove_file(&path);
        return Err(kind);
    }
    Ok(path)
}

// ---------------------------------------------------------------------------
// Events + commands
// ---------------------------------------------------------------------------

/// `images://error` for an edit (same event as generation, wider kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EditErrorPayload {
    pub conversation_id: i64,
    pub kind: EditErrorKind,
}

/// `images://progress`: the edit moved to `stage` (`uploading`, `saving`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EditProgressPayload {
    pub conversation_id: i64,
    pub stage: &'static str,
}

/// Edit images in a conversation. Validates everything locally first (the
/// renderer gets the kind string as the command error), then runs the edit
/// as a managed task in the image registry (one image job per
/// conversation; `image_cancel` stops it). Progress arrives as
/// `images://started|progress|done|error|stopped` events.
#[tauri::command]
pub fn edit_images(
    app: AppHandle,
    window: Window,
    conversation_id: i64,
    parent_message_id: Option<i64>,
    instruction: String,
    source_paths: Vec<String>,
    // Optional (older callers omit it): the region tools' marked copy, sent
    // as the SECOND image right after the base. See [`ANNOTATIONS_DIR`].
    annotation_path: Option<String>,
) -> Result<(), String> {
    // Privacy fix: the active user's realm (its chat.db); the shared images
    // folder is derived from it by `images::images_dir`.
    let app_data = crate::realm::active_dir(&app)?;
    let conn = chat_store::open_db(&app_data)?;
    let conversation = chat_store::conversation_get(&conn, conversation_id)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| chat_store::CONVERSATION_GONE.to_string())?;
    // The cap follows the model the conversation's tenant edits with:
    // refused here, before the server would 400.
    let model = edit_model_for(&conversation.profile_id)
        .ok_or_else(|| EditErrorKind::Protocol.as_str().to_string())?;
    // Validation reads and decodes files (seconds of disk work on a big
    // set): done before the turn gate is taken, so a deletion never waits on
    // it. The conversation is re-read under the gate below.
    let (instruction, sources, annotation) = validate_annotated_request(
        &app_data,
        &instruction,
        &source_paths,
        annotation_path.as_deref(),
        edit_caps_for(model),
    )
    .map_err(|kind| kind.as_str().to_string())?;
    if let Some(parent) = parent_message_id
        && !chat_store::message_in_conversation(&conn, conversation_id, parent)
            .map_err(|err| err.to_string())?
    {
        return Err(EditErrorKind::InvalidParent.as_str().to_string());
    }

    let state = app.state::<images::ImagesState>();
    let generation = reserve_edit(&state, &conn, conversation_id)?;
    let handle = tauri::async_runtime::spawn(run_image_edit(
        app.clone(),
        window,
        EditJob {
            realm: app_data,
            conversation_id,
            profile_id: conversation.profile_id,
            model,
            parent_message_id,
            instruction,
            sources,
            annotation,
            generation,
        },
    ));
    images::attach_image(&state, conversation_id, generation, handle)?;
    Ok(())
}

/// Reserve the edit of a conversation, re-reading it under the turn gate so
/// the request is ordered against a deletion from memory sync: the gate is
/// the one a deletion holds while it checks for a running turn and deletes,
/// so either the deletion sees the reserved generation and defers, or this
/// finds the conversation gone. Held only for the re-read and the
/// reservation (the files were validated before it).
fn reserve_edit(
    state: &images::ImagesState,
    conn: &rusqlite::Connection,
    conversation_id: i64,
) -> Result<u64, String> {
    let _turn = crate::chat::lock_turn_gate();
    if chat_store::conversation_get(conn, conversation_id)
        .map_err(|err| err.to_string())?
        .is_none()
    {
        return Err(chat_store::CONVERSATION_GONE.to_string());
    }
    images::reserve_image(state, conversation_id)
}

struct EditJob {
    /// The realm folder resolved by `edit_images` (never re-resolved: a
    /// realm switch mid-edit must not redirect the row).
    realm: PathBuf,
    conversation_id: i64,
    profile_id: String,
    model: &'static str,
    parent_message_id: Option<i64>,
    instruction: String,
    /// Wire order; includes the marked copy (second) when there is one.
    sources: Vec<PathBuf>,
    /// The marked copy, deleted when the job ends.
    annotation: Option<PathBuf>,
    generation: u64,
}

async fn run_image_edit(app: AppHandle, window: Window, job: EditJob) {
    let _annotation = RemoveOnDrop(job.annotation.clone());
    let conversation_id = job.conversation_id;
    let state = app.state::<images::ImagesState>();
    let _ = window.emit(
        "images://started",
        images::ImagesStartedPayload { conversation_id },
    );
    let emit_error = |kind: EditErrorKind| {
        crate::telemetry::record(
            Some(&job.profile_id),
            crate::telemetry::error_shown(crate::telemetry::Surface::Images, &kind),
        );
        images::release_image(&state, conversation_id, job.generation);
        let _ = window.emit(
            "images://error",
            EditErrorPayload {
                conversation_id,
                kind,
            },
        );
    };
    let app_data = job.realm.clone();

    // Re-verify and read every source right before the upload.
    let mut sources = Vec::with_capacity(job.sources.len());
    for path in &job.sources {
        let raw = path.to_string_lossy();
        let loaded = if job.annotation.as_ref() == Some(path) {
            resolve_annotation(&app_data, &raw).and_then(|path| read_image_file(&path))
        } else {
            load_source(&app_data, &raw)
        };
        match loaded {
            Ok(source) => sources.push(source),
            Err(kind) => return emit_error(kind),
        }
    }
    // Shrink, in memory, whatever the bridge would refuse (per-image and
    // whole-body limits); the files on disk stay as they are.
    let marked_index = job
        .annotation
        .as_ref()
        .and_then(|marked| job.sources.iter().position(|path| path == marked));
    // Decoding and re-encoding is CPU work: off the async runtime.
    let fitted = tauri::async_runtime::spawn_blocking(move || {
        crate::image_edit_fit::fit_for_bridge(sources, marked_index)
    })
    .await;
    let sources = match fitted {
        Ok(Ok(sources)) => sources,
        Ok(Err(kind)) => return emit_error(kind),
        Err(_) => return emit_error(EditErrorKind::Protocol),
    };
    let Some(token) = chat::read_session_token(&job.profile_id) else {
        return emit_error(EditErrorKind::MissingKey);
    };
    let Some(base) = images::images_base(&job.profile_id) else {
        return emit_error(EditErrorKind::Protocol);
    };
    let _ = window.emit(
        "images://progress",
        EditProgressPayload {
            conversation_id,
            stage: "uploading",
        },
    );
    let bytes = match edit_at(&base, &job.profile_id, &token, &job.instruction, sources).await {
        Ok(bytes) => bytes,
        Err(kind) => return emit_error(kind),
    };
    let _ = window.emit(
        "images://progress",
        EditProgressPayload {
            conversation_id,
            stage: "saving",
        },
    );
    let path = match persist_edit_result(
        &app_data,
        conversation_id,
        job.parent_message_id,
        &job.instruction,
        job.model,
        &bytes,
    ) {
        Ok(path) => path,
        Err(kind) => return emit_error(kind),
    };
    // Staged picks are NOT deleted here: the chat's edit mode keeps reusing
    // them (references for the next iteration). The startup sweep
    // ([`sweep_staged_sources`], 24 h) is what removes them.
    images::release_image(&state, conversation_id, job.generation);
    let _ = window.emit(
        "images://done",
        images::ImagesDonePayload {
            conversation_id,
            media_path: path.to_string_lossy().to_string(),
        },
    );
}

/// "Add images" in the chat's edit mode: the NATIVE file dialog is opened
/// by the core (multi-select, image filters; the chosen paths never come
/// from the renderer), so the user can add images from ANY folder without a
/// folder grant. Each chosen file is checked and copied into the app's
/// staged folder ([`stage_user_files`]); the folder grants are untouched.
/// A cancelled dialog is an empty outcome.
///
/// `async` on purpose (P0-3): the dialog's blocking call must never run on
/// the main thread.
#[tauri::command]
pub async fn image_edit_pick(
    app: AppHandle,
    profile_id: String,
    // How many more images the edit takes (the renderer's tray); optional
    // for older callers. It can only LOWER what is staged.
    room: Option<usize>,
) -> Result<StageOutcome, String> {
    use tauri_plugin_dialog::DialogExt;
    if !crate::profile::is_known_profile_id(&profile_id) {
        return Err(EditErrorKind::Protocol.as_str().to_string());
    }
    let app_data = app.path().app_data_dir().map_err(|err| err.to_string())?;
    let dialog_app = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        dialog_app
            .dialog()
            .file()
            .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
            .blocking_pick_files()
    })
    .await
    .map_err(|_| EditErrorKind::Protocol.as_str().to_string())?;
    let paths: Vec<PathBuf> = picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|file| file.into_path().ok())
        .collect();
    let home = std::env::home_dir();
    // Read the tray's room again now that the dialog is closed: files
    // dropped while it was open may have filled the edit meanwhile.
    let room = pick_room(room, app.state::<EditDropState>().room());
    tauri::async_runtime::spawn_blocking(move || {
        stage_user_files(&app_data, home.as_deref(), &paths, room)
    })
    .await
    .map_err(|_| EditErrorKind::Protocol.as_str().to_string())
}

/// The room a pick stages into: what the renderer asked for when the
/// dialog opened, lowered to what the tray has left once it closed (the
/// renderer keeps [`EditDropState`]'s room current).
pub fn pick_room(requested: Option<usize>, current: usize) -> usize {
    requested
        .unwrap_or(MAX_USER_EDIT_IMAGES)
        .min(current)
        .min(MAX_USER_EDIT_IMAGES)
}

/// Event the core emits with the [`StageOutcome`] of files dropped on the
/// chat window while the edit mode takes drops.
pub const DROPPED_EVENT: &str = "image_edit://dropped";

/// Whether the chat's edit mode takes dropped files (set by the renderer
/// while edit mode is open). Defense in depth only: the dropped PATHS
/// always come from the window's native drop event, never from the
/// renderer, so a compromised renderer can at most choose where the user's
/// own drop lands (the edit tray or the attachment tray).
pub struct EditDropState {
    accepting: std::sync::atomic::AtomicBool,
    /// How many more images the edit takes (only lowers what is staged).
    room: std::sync::atomic::AtomicUsize,
}

impl Default for EditDropState {
    /// Closed, with the full room (no edit holds any image yet).
    fn default() -> Self {
        Self {
            accepting: std::sync::atomic::AtomicBool::new(false),
            room: std::sync::atomic::AtomicUsize::new(MAX_USER_EDIT_IMAGES),
        }
    }
}

impl EditDropState {
    pub fn set_accepting(&self, accepting: bool, room: usize) {
        self.room.store(
            room.min(MAX_USER_EDIT_IMAGES),
            std::sync::atomic::Ordering::SeqCst,
        );
        self.accepting
            .store(accepting, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn accepts_drop(&self) -> bool {
        self.accepting.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn room(&self) -> usize {
        self.room.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The page (re)loaded: no edit mode is open any more, whatever the
    /// renderer said before (a reload or a crash never left it closed).
    pub fn reset(&self) {
        self.set_accepting(false, MAX_USER_EDIT_IMAGES);
    }
}

/// The edit mode is on screen (true) or not (false), with the `room` its
/// tray still has: files dropped on the chat window go to the edit tray
/// instead of the attachment tray meanwhile.
#[tauri::command]
pub fn image_edit_drop_target(
    state: tauri::State<'_, EditDropState>,
    accepting: bool,
    room: Option<usize>,
) {
    state.set_accepting(accepting, room.unwrap_or(MAX_USER_EDIT_IMAGES));
}

/// Files dropped on the chat window while the edit mode takes drops (wired
/// from the native drop event in `lib.rs`): staged like a pick and
/// announced as [`DROPPED_EVENT`].
pub fn stage_dropped(app: &AppHandle, paths: Vec<PathBuf>) {
    let Ok(app_data) = app.path().app_data_dir() else {
        return;
    };
    let room = app.state::<EditDropState>().room();
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let home = std::env::home_dir();
        let outcome = stage_user_files(&app_data, home.as_deref(), &paths, room);
        let _ = app.emit_to("main", DROPPED_EVENT, outcome);
    });
}

/// An image the chat already shows, made ready to edit. The app's own
/// images (chat results, staged copies, the user's sent attachments) are
/// returned as they are; anything else is a user file the renderer names
/// and is staged only through the folder grants ([`stage_picked_source`]).
pub fn prepare_shown_source(
    app_data: &Path,
    store: &grants::GrantsStore,
    profile_id: &str,
    home: Option<&Path>,
    raw: &str,
) -> Result<StagedSource, EditErrorKind> {
    let raw = raw.trim();
    if let Ok(owned) = resolve_edit_source(app_data, raw) {
        sniff_file(&owned)?;
        let name = owned
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        return Ok(StagedSource {
            path: owned.display().to_string(),
            name,
        });
    }
    stage_requested_source(app_data, store, profile_id, home, raw)
}

/// Stage a file the renderer names (a user file shown in the chat or the
/// preview pane). The path must be absolute; everything else is
/// [`stage_picked_source`]: it must resolve under one of `profile_id`'s
/// grants, the deny-list and the app data folder are always refused, and
/// size and magic bytes are checked.
pub fn stage_requested_source(
    app_data: &Path,
    store: &grants::GrantsStore,
    profile_id: &str,
    home: Option<&Path>,
    raw: &str,
) -> Result<StagedSource, EditErrorKind> {
    let raw = raw.trim();
    if raw.is_empty() || !Path::new(raw).is_absolute() {
        return Err(EditErrorKind::SourceNotAllowed);
    }
    stage_picked_source(app_data, store, profile_id, home, Path::new(raw))
}

/// "Edit" on an image shown in the chat or the preview pane: no dialog is
/// needed, the image is already on screen. See [`prepare_shown_source`]. A
/// refusal is the kind string.
#[tauri::command]
pub async fn image_edit_stage(
    app: AppHandle,
    profile_id: String,
    path: String,
) -> Result<StagedSource, String> {
    if !crate::profile::is_known_profile_id(&profile_id) {
        return Err(EditErrorKind::Protocol.as_str().to_string());
    }
    let app_data = app.path().app_data_dir().map_err(|err| err.to_string())?;
    // The grants are the signed-in user's; the protection covers the root.
    let realm = crate::realm::dir_for_in(&app_data, &profile_id)
        .map_err(|_| EditErrorKind::Protocol.as_str().to_string())?;
    let store =
        grants::load_or_seed(&realm).map_err(|_| EditErrorKind::Protocol.as_str().to_string())?;
    let home = std::env::home_dir();
    prepare_shown_source(&app_data, &store, &profile_id, home.as_deref(), &path)
        .map_err(|kind| kind.as_str().to_string())
}

/// Region tools: store the marked copy the chat's edit mode rendered (the
/// base with the user's marks painted on, PNG base64) so the next
/// [`edit_images`] can send it as `annotation_path`. Returns its path; a
/// refusal is the kind string.
#[tauri::command]
pub async fn image_edit_stage_annotation(
    app: AppHandle,
    profile_id: String,
    png_base64: String,
) -> Result<StagedSource, String> {
    if !crate::profile::is_known_profile_id(&profile_id) {
        return Err(EditErrorKind::Protocol.as_str().to_string());
    }
    let app_data = app.path().app_data_dir().map_err(|err| err.to_string())?;
    stage_annotation_base64(&app_data, &png_base64).map_err(|kind| kind.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// The edit model both tenants run (5 user images, 6 on the wire).
    const MODEL: &str = crate::profile::DESKTOP_IMAGE_MODEL;

    /// The community's caps.
    fn nan_caps() -> EditCaps {
        edit_caps_for(edit_model_for("nan").expect("nan model"))
    }
    /// The enterprise's caps (the same model).
    fn helmcode_caps() -> EditCaps {
        edit_caps_for(edit_model_for("helmcode").expect("helmcode model"))
    }
    /// A one-image model (an unknown one gets the strictest caps).
    fn one_image_caps() -> EditCaps {
        edit_caps_for("something-new")
    }
    /// The community's user-image cap (5).
    fn nan() -> usize {
        nan_caps().user
    }
    /// The enterprise's user-image cap (5).
    fn helmcode() -> usize {
        helmcode_caps().user
    }
    /// A one-image model's cap (1).
    fn one_image() -> usize {
        one_image_caps().user
    }

    /// A tiny valid 1x1 PNG (same fixture as images.rs and the mock).
    const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    fn png() -> Vec<u8> {
        BASE64_STANDARD.decode(TINY_PNG_B64).expect("fixture")
    }
    fn jpeg() -> Vec<u8> {
        vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1,
        ]
    }
    fn webp() -> Vec<u8> {
        let mut bytes = b"RIFF\x24\0\0\0WEBPVP8 ".to_vec();
        bytes.extend_from_slice(&[0; 16]);
        bytes
    }

    /// An app data dir with the images folder; returns (tempdir, app_data).
    fn app_data() -> (TempDir, PathBuf) {
        let dir = TempDir::new().expect("temp dir");
        let app = dir.path().join("app");
        std::fs::create_dir_all(images::images_dir(&app)).expect("images dir");
        (dir, app)
    }

    /// [`validate_edit_request`] with the community's limits.
    fn validate_nan_request(
        app: &Path,
        instruction: &str,
        paths: &[String],
    ) -> Result<(String, Vec<PathBuf>), EditErrorKind> {
        validate_edit_request(app, instruction, paths, nan())
    }

    /// A chat image `<app>/images/<uuid>.<png|jpg>` with `bytes`.
    fn chat_image(app: &Path, bytes: &[u8]) -> String {
        images::save_image(&images::images_dir(app), bytes)
            .expect("save")
            .display()
            .to_string()
    }

    // ---- URL + body builders ---------------------------------------------------

    #[test]
    fn edits_url_follows_the_profile_with_the_v1_rule() {
        let url = |base: &str, profile: &str| images::edits_url(base, profile).expect("known");
        assert_eq!(
            url("https://cloud-api.nan.builders", "nan"),
            "https://cloud-api.nan.builders/v1/images/edits"
        );
        assert_eq!(
            url("https://cloud-api.nan.builders/", "nan"),
            "https://cloud-api.nan.builders/v1/images/edits"
        );
        assert_eq!(
            url("http://127.0.0.1:14325/v1", "nan"),
            "http://127.0.0.1:14325/v1/images/edits"
        );
        assert_eq!(
            url("https://cloud-api.helmcode.com", "helmcode"),
            "https://cloud-api.helmcode.com/v1/desktop/images/edits"
        );
        assert_eq!(
            url("http://127.0.0.1:14325/v1/", "helmcode"),
            "http://127.0.0.1:14325/v1/desktop/images/edits"
        );
        for base in [
            "https://cloud-api.nan.builders",
            "https://api.nan.builders/v1",
            "http://127.0.0.1:9/v1/",
        ] {
            for (profile, suffix) in [
                ("nan", "/v1/images/edits"),
                ("helmcode", "/v1/desktop/images/edits"),
            ] {
                let full = url(base, profile);
                assert!(full.ends_with(suffix), "{full}");
                assert_eq!(full.matches("/v1/").count(), 1, "{full}");
            }
        }
        assert_eq!(images::edits_url("https://x", "unknown"), None);
    }

    #[test]
    fn production_edits_go_to_each_tenants_platform_api() {
        if std::env::var("NAN_DESKTOP_MOCK_IMAGE_EDITS").is_err()
            && std::env::var("NAN_DESKTOP_MOCK_IMAGES").is_err()
            && std::env::var("NAN_DESKTOP_MOCK_PLATFORM").is_err()
        {
            for (profile, expected) in [
                ("nan", "https://cloud-api.nan.builders/v1/images/edits"),
                (
                    "helmcode",
                    "https://cloud-api.helmcode.com/v1/desktop/images/edits",
                ),
            ] {
                let base = images::images_base(profile).expect("base");
                let url = images::edits_url(&base, profile);
                assert_eq!(url.as_deref(), Some(expected));
            }
        }
    }

    #[test]
    fn both_tenants_edit_with_the_desktop_image_model() {
        // enterprise-api + cloud-api: `EditModelName = DesktopImageModelName`.
        assert_eq!(edit_model_for("nan"), Some("gemini-nano-banana-2.1"));
        assert_eq!(edit_model_for("helmcode"), Some("gemini-nano-banana-2.1"));
        assert_eq!(edit_model_for("unknown"), None);
        // The user picks up to 5 images (base + 4 references) and the wire
        // carries one more for the marked copy (bridge `MaxEditImages = 6`).
        assert_eq!(
            edit_caps_for("gemini-nano-banana-2.1"),
            EditCaps {
                user: 5,
                request: 6
            }
        );
        assert_eq!(MAX_USER_EDIT_IMAGES, 5);
        assert_eq!(MAX_EDIT_REQUEST_IMAGES, 6);
        // Retired models and unknown ones get the strictest caps.
        assert_eq!(edit_caps_for("flux-3-image-klein").user, 1);
        assert_eq!(
            edit_caps_for("something-new"),
            EditCaps {
                user: 1,
                request: 1
            }
        );
    }

    #[test]
    fn a_helmcode_edit_takes_up_to_five_images() {
        let (_tmp, app) = app_data();
        let a = chat_image(&app, &png());
        assert!(validate_edit_request(&app, "snow", std::slice::from_ref(&a), helmcode()).is_ok());
        let five = vec![a.clone(); 5];
        assert_eq!(
            validate_edit_request(&app, "snow", &five, helmcode()).map(|ok| ok.1.len()),
            Ok(5)
        );
        assert_eq!(
            validate_edit_request(&app, "snow", &vec![a; 6], helmcode()),
            Err(EditErrorKind::TooManyImages)
        );
    }

    #[test]
    fn a_one_image_model_with_a_reference_is_refused_before_any_network() {
        let (_tmp, app) = app_data();
        let a = chat_image(&app, &png());
        assert!(validate_edit_request(&app, "snow", std::slice::from_ref(&a), one_image()).is_ok());
        assert_eq!(
            validate_edit_request(&app, "snow", &[a.clone(), a], one_image()),
            Err(EditErrorKind::TooManyImages)
        );
    }

    #[test]
    fn edit_parts_are_prompt_images_then_n_1() {
        let parts = edit_parts(
            "make it snowy",
            vec![
                EditSource {
                    bytes: png(),
                    format: ImageFormat::Png,
                },
                EditSource {
                    bytes: jpeg(),
                    format: ImageFormat::Jpeg,
                },
            ],
        );
        assert_eq!(parts.len(), 4);
        assert_eq!(
            parts[0],
            EditPart::Text {
                name: "prompt",
                value: "make it snowy".into()
            }
        );
        assert_eq!(
            parts[1],
            EditPart::File {
                name: "image[]",
                file_name: "image-1.png".into(),
                mime: "image/png",
                bytes: png()
            }
        );
        assert_eq!(
            parts[2],
            EditPart::File {
                name: "image[]",
                file_name: "image-2.jpg".into(),
                mime: "image/jpeg",
                bytes: jpeg()
            }
        );
        assert_eq!(
            parts[3],
            EditPart::Text {
                name: "n",
                value: "1".into()
            }
        );
        // The model is never sent: the platform picks it.
        assert!(
            !parts
                .iter()
                .any(|part| matches!(part, EditPart::Text { name: "model", .. }))
        );
    }

    #[test]
    fn status_mapping_follows_the_platform_contract() {
        assert_eq!(classify_edit_status(400), EditErrorKind::InvalidRequest);
        assert_eq!(classify_edit_status(401), EditErrorKind::Unauthorized);
        assert_eq!(classify_edit_status(403), EditErrorKind::TierRestricted);
        assert_eq!(classify_edit_status(404), EditErrorKind::NotAvailable);
        assert_eq!(classify_edit_status(429), EditErrorKind::RateLimited);
        for status in [500, 502, 503, 418] {
            assert_eq!(classify_edit_status(status), EditErrorKind::Server);
        }
    }

    #[test]
    fn error_kinds_serialize_as_their_wire_strings() {
        for kind in [
            EditErrorKind::InvalidInstruction,
            EditErrorKind::NoImages,
            EditErrorKind::TooManyImages,
            EditErrorKind::ImageTooLarge,
            EditErrorKind::ImageTooManyPixels,
            EditErrorKind::UnsupportedImage,
            EditErrorKind::SourceNotAllowed,
            EditErrorKind::InvalidParent,
            EditErrorKind::MissingKey,
            EditErrorKind::Unauthorized,
            EditErrorKind::NotAvailable,
            EditErrorKind::TierRestricted,
            EditErrorKind::InvalidRequest,
            EditErrorKind::RateLimited,
            EditErrorKind::Server,
            EditErrorKind::Network,
            EditErrorKind::Protocol,
            EditErrorKind::Decode,
        ] {
            assert_eq!(
                serde_json::to_value(kind).expect("json"),
                serde_json::json!(kind.as_str())
            );
        }
    }

    // ---- reply parsing ------------------------------------------------------------

    #[test]
    fn parses_the_b64_json_reply() {
        let body = format!(r#"{{"created":1,"data":[{{"b64_json":"{TINY_PNG_B64}"}}]}}"#);
        assert_eq!(parse_edit_response(&body), Ok(png()));
    }

    #[test]
    fn url_replies_are_never_fetched_and_garbage_is_classified() {
        assert_eq!(
            parse_edit_response(r#"{"data":[{"url":"https://x.r2.cloudflarestorage.com/a.png"}]}"#),
            Err(EditErrorKind::Protocol)
        );
        assert_eq!(
            parse_edit_response(r#"{"data":[]}"#),
            Err(EditErrorKind::Protocol)
        );
        assert_eq!(parse_edit_response("nope"), Err(EditErrorKind::Protocol));
        assert_eq!(
            parse_edit_response(r#"{"data":[{"b64_json":"!!"}]}"#),
            Err(EditErrorKind::Decode)
        );
        // Valid base64 that is not an image.
        assert_eq!(
            parse_edit_response(r#"{"data":[{"b64_json":"aGVsbG8gcG5n"}]}"#),
            Err(EditErrorKind::Decode)
        );
    }

    // ---- caps -------------------------------------------------------------------------

    #[test]
    fn instruction_is_trimmed_and_capped_at_2000_chars() {
        assert_eq!(validate_instruction("  brighter  "), Ok("brighter".into()));
        assert_eq!(
            validate_instruction(""),
            Err(EditErrorKind::InvalidInstruction)
        );
        assert_eq!(
            validate_instruction(" \n\t "),
            Err(EditErrorKind::InvalidInstruction)
        );
        let exactly = "a".repeat(MAX_INSTRUCTION_CHARS);
        assert_eq!(
            validate_instruction(&exactly).as_deref(),
            Ok(exactly.as_str())
        );
        let over = "a".repeat(MAX_INSTRUCTION_CHARS + 1);
        assert_eq!(
            validate_instruction(&over),
            Err(EditErrorKind::InvalidInstruction)
        );
        // Characters, not bytes: 2000 multibyte chars are fine.
        let accents = "é".repeat(MAX_INSTRUCTION_CHARS);
        assert!(validate_instruction(&accents).is_ok());
    }

    #[test]
    fn one_to_max_images_and_one_more_is_rejected() {
        assert_eq!(validate_source_count(0, 5), Err(EditErrorKind::NoImages));
        for n in 1..=5 {
            assert_eq!(validate_source_count(n, 5), Ok(()));
        }
        assert_eq!(
            validate_source_count(6, 5),
            Err(EditErrorKind::TooManyImages)
        );
        // A one-image model: the base only.
        assert_eq!(validate_source_count(1, 1), Ok(()));
        assert_eq!(
            validate_source_count(2, 1),
            Err(EditErrorKind::TooManyImages)
        );
        assert_eq!(validate_source_count(0, 1), Err(EditErrorKind::NoImages));
    }

    #[test]
    fn sniffs_png_jpeg_webp_and_rejects_everything_else() {
        assert_eq!(sniff_format(&png()), Some(ImageFormat::Png));
        assert_eq!(sniff_format(&jpeg()), Some(ImageFormat::Jpeg));
        assert_eq!(sniff_format(&webp()), Some(ImageFormat::Webp));
        assert_eq!(sniff_format(b"GIF89a......"), None);
        assert_eq!(sniff_format(b"%PDF-1.7"), None);
        assert_eq!(sniff_format(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(sniff_format(b""), None);
    }

    #[test]
    fn validate_edit_request_enforces_every_cap() {
        let (_tmp, app) = app_data();
        let a = chat_image(&app, &png());
        let ok = validate_nan_request(&app, "  snow ", std::slice::from_ref(&a)).expect("valid");
        assert_eq!(ok.0, "snow");
        assert_eq!(ok.1.len(), 1);

        let six = vec![a.clone(); 6];
        assert_eq!(
            validate_nan_request(&app, "snow", &six),
            Err(EditErrorKind::TooManyImages)
        );
        assert_eq!(
            validate_nan_request(&app, &"x".repeat(2001), std::slice::from_ref(&a)),
            Err(EditErrorKind::InvalidInstruction)
        );
        assert_eq!(
            validate_nan_request(&app, "snow", &[]),
            Err(EditErrorKind::NoImages)
        );
    }

    #[test]
    fn oversized_and_non_image_sources_are_rejected() {
        let (_tmp, app) = app_data();
        // Magic bytes win over the .png name.
        let fake = chat_image(&app, b"%PDF-1.7 not an image");
        assert_eq!(
            validate_nan_request(&app, "x", &[fake]),
            Err(EditErrorKind::UnsupportedImage)
        );
        // One byte over 20 MiB (sparse file: no real disk use).
        let big = images::images_dir(&app).join(format!("{}.png", uuid::Uuid::new_v4()));
        let file = std::fs::File::create(&big).expect("create");
        file.set_len(MAX_EDIT_IMAGE_BYTES + 1).expect("set_len");
        assert_eq!(
            validate_nan_request(&app, "x", &[big.display().to_string()]),
            Err(EditErrorKind::ImageTooLarge)
        );
    }

    #[test]
    fn only_this_apps_images_are_accepted_as_sources() {
        let (tmp, app) = app_data();
        // A file outside the images folder.
        let outside = tmp.path().join("photo.png");
        std::fs::write(&outside, png()).expect("write");
        assert_eq!(
            resolve_edit_source(&app, &outside.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // A non-uuid name inside the images folder.
        let named = images::images_dir(&app).join("notes.png");
        std::fs::write(&named, png()).expect("write");
        assert_eq!(
            resolve_edit_source(&app, &named.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // A missing file.
        assert_eq!(
            resolve_edit_source(&app, "/definitely/not/here.png"),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // A symlink planted in the images folder pointing outside.
        #[cfg(unix)]
        {
            let link = images::images_dir(&app).join(format!("{}.png", uuid::Uuid::new_v4()));
            std::os::unix::fs::symlink(&outside, &link).expect("symlink");
            assert_eq!(
                resolve_edit_source(&app, &link.display().to_string()),
                Err(EditErrorKind::SourceNotAllowed)
            );
        }
        // A staged JPEG is fine.
        std::fs::create_dir_all(staged_dir(&app)).expect("staged");
        let staged = staged_dir(&app).join(format!("{}.jpg", uuid::Uuid::new_v4()));
        std::fs::write(&staged, jpeg()).expect("write");
        let loaded = load_source(&app, &staged.display().to_string()).expect("staged ok");
        assert_eq!(loaded.format, ImageFormat::Jpeg);
    }

    // ---- staging picked files (grants + deny-list) -----------------------------------

    fn store_with_grant(profile: &str, root: &Path) -> grants::GrantsStore {
        let mut store = grants::default_store();
        store
            .add_grant(
                "g1".into(),
                profile,
                std::fs::canonicalize(root).expect("canonical"),
                "2026-11-04T00:00:00Z".into(),
            )
            .expect("grant");
        store
    }

    #[test]
    fn a_pick_under_a_grant_is_staged_with_its_sniffed_extension() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Photos");
        std::fs::create_dir_all(&granted).expect("dir");
        let picked = granted.join("cat.jpeg");
        std::fs::write(&picked, jpeg()).expect("write");
        let store = store_with_grant("nan", &granted);

        let staged = stage_picked_source(&app, &store, "nan", None, &picked).expect("staged");
        assert_eq!(staged.name, "cat.jpeg");
        let path = PathBuf::from(&staged.path);
        assert!(path.starts_with(staged_dir(&app)));
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("jpg"));
        assert_eq!(std::fs::read(&path).expect("read"), jpeg());
        // And the staged copy is a valid edit source.
        assert!(validate_nan_request(&app, "x", &[staged.path]).is_ok());
    }

    #[test]
    fn a_pick_outside_every_grant_or_for_another_profile_is_refused() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Photos");
        let other = tmp.path().join("Elsewhere");
        std::fs::create_dir_all(&granted).expect("dir");
        std::fs::create_dir_all(&other).expect("dir");
        let picked = other.join("a.png");
        std::fs::write(&picked, png()).expect("write");
        let store = store_with_grant("nan", &granted);
        assert_eq!(
            stage_picked_source(&app, &store, "nan", None, &picked),
            Err(EditErrorKind::SourceNotAllowed)
        );
        let inside = granted.join("b.png");
        std::fs::write(&inside, png()).expect("write");
        assert_eq!(
            stage_picked_source(&app, &store, "helmcode", None, &inside),
            Err(EditErrorKind::SourceNotAllowed),
            "grants are per profile"
        );
        assert!(!staged_dir(&app).exists(), "nothing staged");
    }

    #[test]
    fn the_sensitive_deny_list_wins_over_any_grant() {
        let (tmp, app) = app_data();
        let home = tmp.path().join("home");
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(&ssh).expect("dir");
        let picked = ssh.join("id.png");
        std::fs::write(&picked, png()).expect("write");
        // Even a grant on $HOME itself (computer-wide shape) cannot unlock it.
        let store = store_with_grant("nan", &home);
        assert_eq!(
            stage_picked_source(&app, &store, "nan", Some(&home), &picked),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // Key files are refused by extension anywhere (magic bytes aside).
        let key = home.join("server.pem");
        std::fs::write(&key, png()).expect("write");
        assert_eq!(
            stage_picked_source(&app, &store, "nan", Some(&home), &key),
            Err(EditErrorKind::SourceNotAllowed)
        );
    }

    #[test]
    fn picks_inside_the_app_data_folder_are_refused() {
        let (tmp, app) = app_data();
        let image = chat_image(&app, &png());
        let store = store_with_grant("nan", tmp.path());
        assert_eq!(
            stage_picked_source(&app, &store, "nan", None, Path::new(&image)),
            Err(EditErrorKind::SourceNotAllowed)
        );
    }

    #[test]
    fn picks_that_are_too_large_or_not_images_are_refused() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Docs");
        std::fs::create_dir_all(&granted).expect("dir");
        let store = store_with_grant("nan", &granted);
        let pdf = granted.join("scan.png");
        std::fs::write(&pdf, b"%PDF-1.7").expect("write");
        assert_eq!(
            stage_picked_source(&app, &store, "nan", None, &pdf),
            Err(EditErrorKind::UnsupportedImage)
        );
        let big = granted.join("huge.png");
        std::fs::File::create(&big)
            .expect("create")
            .set_len(MAX_EDIT_IMAGE_BYTES + 1)
            .expect("set_len");
        assert_eq!(
            stage_picked_source(&app, &store, "nan", None, &big),
            Err(EditErrorKind::ImageTooLarge)
        );
    }

    // ---- user-chosen files (native dialog / native drop): any folder -------------

    #[test]
    fn a_chosen_file_from_any_folder_is_staged_without_a_grant() {
        let (tmp, app) = app_data();
        // No grant at all: the dialog (or the drop) is the user's consent.
        let anywhere = tmp.path().join("Downloads").join("deep");
        std::fs::create_dir_all(&anywhere).expect("dir");
        let chosen = anywhere.join("Cat.WEBP");
        std::fs::write(&chosen, webp()).expect("write");
        let staged = stage_user_file(&app, None, &chosen).expect("staged");
        assert_eq!(staged.name, "Cat.WEBP");
        let path = PathBuf::from(&staged.path);
        assert!(
            path.starts_with(staged_dir(&app)),
            "copied into the app's staged folder"
        );
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("webp"));
        assert_eq!(std::fs::read(&path).expect("read"), webp());
        // The original is untouched, and the copy is a valid edit source.
        assert_eq!(std::fs::read(&chosen).expect("read"), webp());
        assert!(validate_nan_request(&app, "x", &[staged.path]).is_ok());
        // The folder grants are not widened by a pick: the same folder is
        // still not an edit source by itself.
        assert_eq!(
            resolve_edit_source(&app, &chosen.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
    }

    #[test]
    fn a_chosen_file_still_gets_every_safety_refusal() {
        let (tmp, app) = app_data();
        let home = tmp.path().join("home");
        // Credential folders and key files.
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(&ssh).expect("dir");
        let in_ssh = ssh.join("id.png");
        std::fs::write(&in_ssh, png()).expect("write");
        assert_eq!(
            stage_user_file(&app, Some(&home), &in_ssh),
            Err(EditErrorKind::SourceNotAllowed)
        );
        let key = home.join("server.pem");
        std::fs::write(&key, png()).expect("write");
        assert_eq!(
            stage_user_file(&app, Some(&home), &key),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // Credential files (read secrets) even with image bytes.
        let env = home.join(".env");
        std::fs::write(&env, png()).expect("write");
        assert_eq!(
            stage_user_file(&app, Some(&home), &env),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // The app's own data folder.
        let image = chat_image(&app, &png());
        assert_eq!(
            stage_user_file(&app, Some(&home), Path::new(&image)),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // A folder, a missing file, a non-image, an oversized file.
        assert_eq!(
            stage_user_file(&app, Some(&home), &home),
            Err(EditErrorKind::SourceNotAllowed)
        );
        assert_eq!(
            stage_user_file(&app, Some(&home), &home.join("missing.png")),
            Err(EditErrorKind::SourceNotAllowed)
        );
        let pdf = home.join("scan.png");
        std::fs::write(&pdf, b"%PDF-1.7").expect("write");
        assert_eq!(
            stage_user_file(&app, Some(&home), &pdf),
            Err(EditErrorKind::UnsupportedImage)
        );
        let big = home.join("huge.png");
        std::fs::File::create(&big)
            .expect("create")
            .set_len(MAX_EDIT_IMAGE_BYTES + 1)
            .expect("set_len");
        assert_eq!(
            stage_user_file(&app, Some(&home), &big),
            Err(EditErrorKind::ImageTooLarge)
        );
        assert!(!staged_dir(&app).exists(), "nothing staged");
    }

    #[cfg(unix)]
    #[test]
    fn a_chosen_symlink_is_judged_by_its_target() {
        let (tmp, app) = app_data();
        let home = tmp.path().join("home");
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(&ssh).expect("dir");
        let secret = ssh.join("id.png");
        std::fs::write(&secret, png()).expect("write");
        let link = tmp.path().join("innocent.png");
        std::os::unix::fs::symlink(&secret, &link).expect("symlink");
        assert_eq!(
            stage_user_file(&app, Some(&home), &link),
            Err(EditErrorKind::SourceNotAllowed)
        );
    }

    #[test]
    fn a_multi_select_stages_up_to_five_and_names_every_refusal() {
        let (tmp, app) = app_data();
        let dir = tmp.path().join("Pictures");
        std::fs::create_dir_all(&dir).expect("dir");
        let mut chosen = Vec::new();
        for n in 0..6 {
            let path = dir.join(format!("p{n}.png"));
            std::fs::write(&path, png()).expect("write");
            chosen.push(path);
        }
        let bad = dir.join("notes.png");
        std::fs::write(&bad, b"hello").expect("write");
        chosen.insert(1, bad);
        let outcome = stage_user_files(&app, None, &chosen, MAX_USER_EDIT_IMAGES);
        assert_eq!(outcome.staged.len(), MAX_USER_EDIT_IMAGES);
        let names: Vec<&str> = outcome.staged.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["p0.png", "p1.png", "p2.png", "p3.png", "p4.png"]);
        assert_eq!(
            outcome.rejected,
            vec![
                RejectedSource {
                    name: "notes.png".into(),
                    kind: EditErrorKind::UnsupportedImage
                },
                RejectedSource {
                    name: "p5.png".into(),
                    kind: EditErrorKind::TooManyImages
                },
            ]
        );
        // A cancelled dialog is an empty outcome.
        assert_eq!(
            stage_user_files(&app, None, &[], MAX_USER_EDIT_IMAGES),
            StageOutcome::default()
        );
        // The tray's room lowers what is staged (never raises it past 5):
        // the rest is refused without being read or copied.
        let before = std::fs::read_dir(staged_dir(&app)).expect("dir").count();
        let two = stage_user_files(&app, None, &chosen, 2);
        assert_eq!(two.staged.len(), 2);
        assert!(
            two.rejected
                .iter()
                .filter(|r| r.kind == EditErrorKind::TooManyImages)
                .count()
                >= 4
        );
        assert_eq!(
            std::fs::read_dir(staged_dir(&app)).expect("dir").count(),
            before + 2
        );
        assert!(stage_user_files(&app, None, &chosen, 0).staged.is_empty());
        assert_eq!(
            stage_user_files(&app, None, &chosen, 99).staged.len(),
            MAX_USER_EDIT_IMAGES
        );
        // The wire shape the renderer reads.
        let json = serde_json::to_value(&outcome).expect("json");
        assert_eq!(json["rejected"][0]["kind"], "unsupported_image");
        assert_eq!(json["rejected"][1]["kind"], "too_many_images");
        assert!(json["staged"][0]["path"].is_string());
    }

    #[test]
    fn a_pick_stages_into_the_room_left_after_the_dialog_closes() {
        // Asked for 4, but drops filled the tray to 2 left meanwhile.
        assert_eq!(pick_room(Some(4), 2), 2);
        assert_eq!(pick_room(Some(1), 5), 1);
        assert_eq!(pick_room(None, 5), MAX_USER_EDIT_IMAGES);
        assert_eq!(pick_room(Some(99), 99), MAX_USER_EDIT_IMAGES);
        assert_eq!(pick_room(Some(3), 0), 0);
    }

    #[test]
    fn the_drop_switch_carries_the_room_and_resets_on_page_load() {
        let state = EditDropState::default();
        assert!(!state.accepts_drop());
        state.set_accepting(true, 3);
        assert!(state.accepts_drop());
        assert_eq!(state.room(), 3);
        state.set_accepting(true, 42);
        assert_eq!(state.room(), MAX_USER_EDIT_IMAGES, "never above the cap");
        state.reset();
        assert!(!state.accepts_drop());
        assert_eq!(
            state.room(),
            MAX_USER_EDIT_IMAGES,
            "no edit holds images after a reload"
        );
        assert_eq!(EditDropState::default().room(), MAX_USER_EDIT_IMAGES);
    }

    #[test]
    fn a_shown_app_image_is_used_in_place_and_a_user_file_needs_a_grant() {
        let (tmp, app) = app_data();
        let store = grants::default_store();
        // A chat result: returned as it is, nothing staged.
        let image = chat_image(&app, &png());
        let ready = prepare_shown_source(&app, &store, "nan", None, &image).expect("ready");
        assert_eq!(
            PathBuf::from(&ready.path),
            PathBuf::from(&image).canonicalize().expect("canon")
        );
        assert!(!staged_dir(&app).exists());
        // A sent attachment (the attachments core's prepared JPEG).
        let attached_dir = crate::attachments::images_dir(&app);
        std::fs::create_dir_all(&attached_dir).expect("dir");
        let attached = attached_dir.join(format!("{}.jpg", uuid::Uuid::new_v4()));
        std::fs::write(&attached, jpeg()).expect("write");
        let ready =
            prepare_shown_source(&app, &store, "nan", None, &attached.display().to_string())
                .expect("ready");
        assert!(ready.path.ends_with(".jpg"));
        // A user file the renderer names, with no grant: refused (the
        // renderer can never read an arbitrary path this way).
        let outside = tmp.path().join("photo.png");
        std::fs::write(&outside, png()).expect("write");
        assert_eq!(
            prepare_shown_source(&app, &store, "nan", None, &outside.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // With a grant on its folder it is staged.
        let granted = store_with_grant("nan", tmp.path());
        let staged =
            prepare_shown_source(&app, &granted, "nan", None, &outside.display().to_string())
                .expect("staged");
        assert!(PathBuf::from(&staged.path).starts_with(staged_dir(&app)));
    }

    #[test]
    fn a_sent_attachment_is_an_edit_source_but_only_a_uuid_jpeg() {
        let (_tmp, app) = app_data();
        let dir = crate::attachments::images_dir(&app);
        std::fs::create_dir_all(&dir).expect("dir");
        let ok = dir.join(format!("{}.jpg", uuid::Uuid::new_v4()));
        std::fs::write(&ok, jpeg()).expect("write");
        assert!(validate_nan_request(&app, "x", &[ok.display().to_string()]).is_ok());
        let png_name = dir.join(format!("{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&png_name, png()).expect("write");
        let named = dir.join("notes.jpg");
        std::fs::write(&named, jpeg()).expect("write");
        for raw in [png_name, named] {
            assert_eq!(
                resolve_edit_source(&app, &raw.display().to_string()),
                Err(EditErrorKind::SourceNotAllowed),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn a_requested_path_is_staged_like_a_pick_and_only_when_absolute() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Photos");
        std::fs::create_dir_all(&granted).expect("dir");
        let shown = granted.join("dog.png");
        std::fs::write(&shown, png()).expect("write");
        let store = store_with_grant("nan", &granted);

        let shown_path = shown.display().to_string();
        let staged =
            stage_requested_source(&app, &store, "nan", None, &shown_path).expect("staged");
        assert_eq!(staged.name, "dog.png");
        assert!(PathBuf::from(&staged.path).starts_with(staged_dir(&app)));
        assert!(validate_nan_request(&app, "x", &[staged.path]).is_ok());

        for raw in ["", "   ", "dog.png", "Photos/dog.png"] {
            assert_eq!(
                stage_requested_source(&app, &store, "nan", None, raw),
                Err(EditErrorKind::SourceNotAllowed),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn a_requested_path_gets_the_same_refusals_as_a_pick() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Photos");
        let other = tmp.path().join("Elsewhere");
        std::fs::create_dir_all(&granted).expect("dir");
        std::fs::create_dir_all(&other).expect("dir");
        let outside = other.join("a.png");
        std::fs::write(&outside, png()).expect("write");
        let store = store_with_grant("nan", &granted);
        assert_eq!(
            stage_requested_source(&app, &store, "nan", None, &outside.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // Climbing out of the grant is refused too.
        let climb = format!("{}/../Elsewhere/a.png", granted.display());
        assert_eq!(
            stage_requested_source(&app, &store, "nan", None, &climb),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // App data (the chat's own images) never goes through this path.
        let image = chat_image(&app, &png());
        let wide = store_with_grant("nan", tmp.path());
        assert_eq!(
            stage_requested_source(&app, &wide, "nan", None, &image),
            Err(EditErrorKind::SourceNotAllowed)
        );
        assert!(!staged_dir(&app).exists(), "nothing staged");
    }

    #[test]
    fn the_staged_sweep_removes_only_old_files() {
        let (_tmp, app) = app_data();
        std::fs::create_dir_all(staged_dir(&app)).expect("staged");
        let file = staged_dir(&app).join(format!("{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&file, png()).expect("write");
        let now = std::time::SystemTime::now();
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        assert_eq!(sweep_staged_sources(&app, day, now), 0, "fresh file kept");
        assert!(file.exists());
        assert_eq!(sweep_staged_sources(&app, day, now + day * 2), 1);
        assert!(!file.exists());
        // No staged folder at all: nothing to do.
        let (_tmp2, empty) = app_data();
        assert_eq!(sweep_staged_sources(&empty, day, now), 0);
    }

    #[test]
    fn a_staged_source_survives_a_successful_edit_and_stays_reusable() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Photos");
        std::fs::create_dir_all(&granted).expect("dir");
        let picked = granted.join("cat.png");
        std::fs::write(&picked, png()).expect("write");
        let store = store_with_grant("nan", &granted);
        let staged = stage_picked_source(&app, &store, "nan", None, &picked).expect("staged");
        let conn = chat_store::open_db(&app).expect("db");
        let conv = chat_store::insert_conversation(&conn, "nan", "t").expect("conv");

        // First edit succeeds and is persisted…
        assert!(
            validate_nan_request(&app, "add a hat", std::slice::from_ref(&staged.path)).is_ok()
        );
        persist_edit_result(&app, conv, None, "add a hat", MODEL, &png()).expect("persisted");
        // …and the staged copy is still there for the next one (edit mode
        // session); only the 24 h startup sweep removes it.
        assert!(PathBuf::from(&staged.path).exists(), "staged copy kept");
        assert!(
            validate_nan_request(&app, "add a scarf", std::slice::from_ref(&staged.path)).is_ok()
        );
        let now = std::time::SystemTime::now();
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        assert_eq!(sweep_staged_sources(&app, day, now), 0);
        assert_eq!(sweep_staged_sources(&app, day, now + day * 2), 1);
        assert!(!PathBuf::from(&staged.path).exists());
    }

    // ---- child-message linkage ----------------------------------------------------------

    #[test]
    fn the_result_is_saved_and_persisted_as_a_child_of_its_parent() {
        let (_tmp, app) = app_data();
        let conn = chat_store::open_db(&app).expect("db");
        let conv = chat_store::insert_conversation(&conn, "nan", "t").expect("conv");
        let parent_path = chat_image(&app, &png());
        let parent =
            chat_store::insert_image_message(&conn, conv, "a fox", "qwen-image-2.1", &parent_path)
                .expect("parent");

        let saved = persist_edit_result(&app, conv, Some(parent), "make it snowy", MODEL, &png())
            .expect("persisted");
        assert!(saved.starts_with(images::images_dir(&app)));
        assert_eq!(std::fs::read(&saved).expect("read"), png());
        assert_eq!(saved.extension().and_then(|e| e.to_str()), Some("png"));

        let rows = chat_store::list_messages(&conn, conv).expect("list");
        let child = rows.last().expect("child row");
        assert_eq!(child.parent_message_id, Some(parent));
        assert_eq!(child.content, "make it snowy");
        assert_eq!(child.model.as_deref(), Some(MODEL));
        let saved_text = saved.to_string_lossy().to_string();
        assert_eq!(child.media_path.as_deref(), Some(saved_text.as_str()));
        // The result is itself a valid source for the next edit.
        assert!(validate_nan_request(&app, "more", &[saved.display().to_string()]).is_ok());
    }

    #[test]
    fn a_helmcode_jpeg_result_is_saved_as_jpg_and_stays_editable() {
        let (_tmp, app) = app_data();
        let conn = chat_store::open_db(&app).expect("db");
        let conv = chat_store::insert_conversation(&conn, "helmcode", "t").expect("conv");
        // The desktop image model may answer JPEG or PNG: the bytes decide.
        let model = edit_model_for("helmcode").expect("model");
        let saved = persist_edit_result(&app, conv, None, "snow", model, &jpeg()).expect("saved");
        assert_eq!(saved.extension().and_then(|e| e.to_str()), Some("jpg"));
        assert_eq!(std::fs::read(&saved).expect("read"), jpeg());
        let rows = chat_store::list_messages(&conn, conv).expect("list");
        assert_eq!(rows.last().and_then(|r| r.model.as_deref()), Some(model));
        // A `.jpg` chat image is a valid source (the next edit in the chat).
        let source = load_source(&app, &saved.display().to_string()).expect("source");
        assert_eq!(source.format, ImageFormat::Jpeg);
    }

    #[test]
    fn a_failed_persist_leaves_no_orphan_file() {
        let (_tmp, app) = app_data();
        let conn = chat_store::open_db(&app).expect("db");
        let conv = chat_store::insert_conversation(&conn, "nan", "t").expect("conv");
        let before = std::fs::read_dir(images::images_dir(&app))
            .expect("dir")
            .count();
        assert_eq!(
            persist_edit_result(&app, conv, Some(424242), "x", MODEL, &png()),
            Err(EditErrorKind::Protocol)
        );
        let after = std::fs::read_dir(images::images_dir(&app))
            .expect("dir")
            .count();
        assert_eq!(before, after, "the saved file was removed again");
    }

    // ---- loopback E2E (multipart wire shape + status mapping) ---------------------------

    /// One-request loopback server: returns (base, receiver of the raw
    /// request bytes). Answers `status` with `body`.
    fn serve_once(status: &str, body: String) -> (String, std::sync::mpsc::Receiver<Vec<u8>>) {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}/v1", listener.local_addr().expect("addr"));
        let (tx, rx) = std::sync::mpsc::channel();
        let status = status.to_string();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut raw = Vec::new();
            let mut buf = [0u8; 65536];
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if raw.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = tx.send(raw);
        });
        (base, rx)
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn e2e_the_edit_posts_multipart_with_the_session_and_saves_b64() {
        let (base, rx) = serve_once(
            "200 OK",
            format!(r#"{{"created":1,"data":[{{"b64_json":"{TINY_PNG_B64}"}}]}}"#),
        );
        let sources = vec![
            EditSource {
                bytes: png(),
                format: ImageFormat::Png,
            },
            EditSource {
                bytes: webp(),
                format: ImageFormat::Webp,
            },
        ];
        let bytes = block_on(edit_at(
            &base,
            "nan",
            "fake-session-jwt",
            "make it snowy",
            sources,
        ))
        .expect("edit ok");
        assert_eq!(bytes, png());

        let raw = rx.recv().expect("request");
        let text = String::from_utf8_lossy(&raw);
        let lower = text.to_lowercase();
        assert!(
            text.starts_with("POST /v1/images/edits "),
            "{}",
            text.lines().next().unwrap_or_default()
        );
        assert!(lower.contains("authorization: bearer fake-session-jwt"));
        assert!(lower.contains("content-type: multipart/form-data; boundary="));
        assert!(lower.contains("name=\"prompt\"\r\n\r\nmake it snowy\r\n"));
        assert!(!lower.contains("name=\"instruction\""));
        assert_eq!(lower.matches("name=\"image[]\"").count(), 2);
        assert!(lower.contains("filename=\"image-1.png\"\r\ncontent-type: image/png"));
        assert!(lower.contains("filename=\"image-2.webp\"\r\ncontent-type: image/webp"));
        assert!(lower.contains("name=\"n\"\r\n\r\n1\r\n"));
        assert!(!lower.contains("name=\"model\""));
    }

    #[test]
    fn e2e_statuses_map_to_ui_kinds() {
        for (status, kind) in [
            ("400 Bad Request", EditErrorKind::InvalidRequest),
            ("401 Unauthorized", EditErrorKind::Unauthorized),
            ("403 Forbidden", EditErrorKind::TierRestricted),
            ("404 Not Found", EditErrorKind::NotAvailable),
            ("429 Too Many Requests", EditErrorKind::RateLimited),
            (
                "429 Too Many Requests\r\nRetry-After: 1",
                EditErrorKind::Busy,
            ),
            ("502 Bad Gateway", EditErrorKind::Server),
            ("503 Service Unavailable", EditErrorKind::Server),
        ] {
            for profile in ["nan", "helmcode"] {
                let (base, _rx) = serve_once(status, r#"{"error":"x"}"#.into());
                let sources = vec![EditSource {
                    bytes: png(),
                    format: ImageFormat::Png,
                }];
                assert_eq!(
                    block_on(edit_at(&base, profile, "t", "x", sources)),
                    Err(kind),
                    "{profile} {status}"
                );
            }
        }
    }

    #[test]
    fn marked_multi_image_edits_reach_each_tenant_with_all_sources() {
        for (profile, route, caps) in [
            ("nan", "/v1/images/edits", nan_caps()),
            ("helmcode", "/v1/desktop/images/edits", helmcode_caps()),
        ] {
            for count in [4, 5] {
                let (_tmp, app) = app_data();
                let images: Vec<_> = (0..count).map(|_| chat_image(&app, &png())).collect();
                let marked = stage_annotation(&app, &png()).unwrap();
                let (prompt, paths, annotation) =
                    validate_annotated_request(&app, "snow", &images, Some(&marked.path), caps)
                        .unwrap();
                assert_eq!(paths.get(1), annotation.as_ref());
                let sources = paths.iter().map(|p| read_image_file(p).unwrap()).collect();
                let fitted = crate::image_edit_fit::fit_for_bridge(sources, Some(1)).unwrap();
                let (base, rx) = serve_once(
                    "200 OK",
                    format!(r#"{{"data":[{{"b64_json":"{TINY_PNG_B64}"}}]}}"#),
                );
                let result = block_on(edit_at(&base, profile, "test", &prompt, fitted)).unwrap();
                assert_eq!(result, png());
                let request = rx.recv().unwrap();
                let text = String::from_utf8_lossy(&request);
                assert!(text.starts_with(&format!("POST {route} ")));
                assert_eq!(text.matches("name=\"image[]\"").count(), count + 1);
            }
        }
    }

    #[test]
    fn e2e_the_enterprise_edit_posts_to_the_desktop_twin_and_keeps_jpeg() {
        let jpeg_b64 = BASE64_STANDARD.encode(jpeg());
        let (base, rx) = serve_once(
            "200 OK",
            format!(r#"{{"created":1,"data":[{{"b64_json":"{jpeg_b64}"}}]}}"#),
        );
        let sources = vec![EditSource {
            bytes: png(),
            format: ImageFormat::Png,
        }];
        let bytes = block_on(edit_at(&base, "helmcode", "jwt", "snow", sources)).expect("edit ok");
        assert_eq!(bytes, jpeg());
        let raw = rx.recv().expect("request");
        let text = String::from_utf8_lossy(&raw);
        assert!(
            text.starts_with("POST /v1/desktop/images/edits "),
            "{}",
            text.lines().next().unwrap_or_default()
        );
        assert_eq!(text.to_lowercase().matches("name=\"image[]\"").count(), 1);
    }

    #[test]
    fn e2e_an_unknown_profile_never_reaches_the_network() {
        let sources = vec![EditSource {
            bytes: png(),
            format: ImageFormat::Png,
        }];
        assert_eq!(
            block_on(edit_at("http://127.0.0.1:9", "other", "t", "x", sources)),
            Err(EditErrorKind::Protocol)
        );
    }

    // ---- Marked copy (region tools) --------------------------------

    #[test]
    fn a_marked_copy_is_staged_as_a_png_in_its_own_folder() {
        let (_tmp, app) = app_data();
        let staged = stage_annotation_base64(&app, TINY_PNG_B64).expect("staged");
        let path = PathBuf::from(&staged.path);
        assert!(path.starts_with(annotations_dir(&app)));
        assert!(
            !path.starts_with(staged_dir(&app)),
            "never next to the picks"
        );
        assert!(path.to_string_lossy().ends_with(".png"));
        assert_eq!(std::fs::read(&path).expect("read"), png());
        assert_eq!(
            resolve_annotation(&app, &staged.path).ok(),
            path.canonicalize().ok()
        );
    }

    #[test]
    fn a_marked_copy_must_be_a_bounded_png() {
        let (_tmp, app) = app_data();
        let jpeg_b64 = BASE64_STANDARD.encode(jpeg());
        assert_eq!(
            stage_annotation_base64(&app, &jpeg_b64),
            Err(EditErrorKind::UnsupportedImage)
        );
        assert_eq!(
            stage_annotation_base64(&app, "not base64!"),
            Err(EditErrorKind::UnsupportedImage)
        );
        let huge = "A".repeat((MAX_EDIT_IMAGE_BYTES.div_ceil(3) * 4 + 4) as usize);
        assert_eq!(
            stage_annotation_base64(&app, &huge),
            Err(EditErrorKind::ImageTooLarge)
        );
        assert!(!annotations_dir(&app).exists(), "nothing written");
    }

    #[test]
    fn only_a_marked_copy_resolves_as_one() {
        let (_tmp, app) = app_data();
        // A chat image and a staged pick are sources, not marked copies.
        let chat = chat_image(&app, &png());
        assert_eq!(
            resolve_annotation(&app, &chat),
            Err(EditErrorKind::SourceNotAllowed)
        );
        std::fs::create_dir_all(staged_dir(&app)).expect("staged");
        let pick = staged_dir(&app).join(format!("{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&pick, png()).expect("write");
        assert_eq!(
            resolve_annotation(&app, &pick.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
        // Not a uuid name, or a PNG name with other bytes.
        std::fs::create_dir_all(annotations_dir(&app)).expect("dir");
        let named = annotations_dir(&app).join("evil.png");
        std::fs::write(&named, png()).expect("write");
        assert_eq!(
            resolve_annotation(&app, &named.display().to_string()),
            Err(EditErrorKind::SourceNotAllowed)
        );
        let fake = annotations_dir(&app).join(format!("{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&fake, jpeg()).expect("write");
        assert_eq!(
            resolve_annotation(&app, &fake.display().to_string()),
            Err(EditErrorKind::UnsupportedImage)
        );
        // And a marked copy is never accepted as a plain source.
        let marked = stage_annotation(&app, &png()).expect("staged");
        assert_eq!(
            validate_nan_request(&app, "x", &[marked.path]),
            Err(EditErrorKind::SourceNotAllowed)
        );
    }

    #[test]
    fn an_annotated_edit_sends_the_marked_copy_second_within_the_cap() {
        let (_tmp, app) = app_data();
        let base = chat_image(&app, &png());
        let reference = chat_image(&app, &png());
        let marked = stage_annotation(&app, &png()).expect("staged");
        let (instruction, paths, annotation) = validate_annotated_request(
            &app,
            " snow ",
            std::slice::from_ref(&base),
            Some(&marked.path),
            nan_caps(),
        )
        .expect("valid");
        assert_eq!(instruction, "snow");
        let marked_canonical = PathBuf::from(&marked.path).canonicalize().expect("canon");
        assert_eq!(annotation.as_ref(), Some(&marked_canonical));
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[1], marked_canonical, "the marked copy goes second");
        assert_eq!(
            paths[0],
            PathBuf::from(&base).canonicalize().expect("canon")
        );

        // Base + 4 references + marked copy fills the model's six wire slots:
        // the marked copy never takes a user slot...
        let refs: Vec<String> = (0..4).map(|_| chat_image(&app, &png())).collect();
        let mut five = vec![base.clone()];
        five.extend(refs.iter().cloned());
        let six = validate_annotated_request(&app, "x", &five, Some(&marked.path), nan_caps())
            .expect("valid");
        assert_eq!(six.1.len(), 6);
        assert_eq!(six.1[1], marked_canonical);
        // ...and a sixth user image is one too many, marks or not.
        let mut too_many = five.clone();
        too_many.push(reference);
        assert_eq!(
            validate_annotated_request(&app, "x", &too_many, Some(&marked.path), nan_caps())
                .map(|_| ()),
            Err(EditErrorKind::TooManyImages)
        );
        assert_eq!(
            validate_annotated_request(&app, "x", &too_many, None, nan_caps()).map(|_| ()),
            Err(EditErrorKind::TooManyImages)
        );
        // A one-image model never takes a marked copy.
        assert_eq!(
            validate_annotated_request(
                &app,
                "x",
                std::slice::from_ref(&base),
                Some(&marked.path),
                one_image_caps(),
            )
            .map(|_| ()),
            Err(EditErrorKind::TooManyImages)
        );
        // A marked copy alone (no base) is refused.
        assert_eq!(
            validate_annotated_request(&app, "x", &[], Some(&marked.path), nan_caps()).map(|_| ()),
            Err(EditErrorKind::NoImages)
        );
    }

    #[test]
    fn without_a_marked_copy_the_request_is_unchanged() {
        let (_tmp, app) = app_data();
        let base = chat_image(&app, &png());
        let plain = validate_nan_request(&app, "x", std::slice::from_ref(&base)).expect("ok");
        let (instruction, paths, annotation) =
            validate_annotated_request(&app, "x", &[base], None, nan_caps()).expect("ok");
        assert_eq!((instruction, paths), plain);
        assert_eq!(annotation, None);
    }

    #[test]
    fn a_helmcode_annotated_edit_carries_the_marked_copy_in_the_extra_slot() {
        let (_tmp, app) = app_data();
        let base = chat_image(&app, &png());
        let marked = stage_annotation(&app, &png()).expect("staged");
        let marked_canonical = PathBuf::from(&marked.path).canonicalize().expect("canon");
        // Base + marked copy.
        let two = validate_annotated_request(
            &app,
            "x",
            std::slice::from_ref(&base),
            Some(&marked.path),
            helmcode_caps(),
        )
        .expect("valid");
        assert_eq!(two.1.len(), 2);
        assert_eq!(two.1[1], marked_canonical, "the marked copy goes second");
        // Base + 4 references + marked copy: the six images Helmcode takes.
        let mut five = vec![base.clone()];
        five.extend((0..4).map(|_| chat_image(&app, &png())));
        let six = validate_annotated_request(&app, "x", &five, Some(&marked.path), helmcode_caps())
            .expect("valid");
        assert_eq!(six.1.len(), 6);
        assert_eq!(six.1[1], marked_canonical);
        assert_eq!(six.2, Some(marked_canonical));
        // Without marks the same five sources are fine.
        assert!(validate_annotated_request(&app, "x", &five, None, helmcode_caps()).is_ok());
    }

    #[test]
    fn a_2048_px_marked_copy_of_a_24_mp_photo_is_staged_and_fits_the_bridge() {
        // The renderer rasterises the marked copy at a long side of 2048 px
        // (annotate.ts `annotationCanvasSize`): a 5712x4284 base becomes a
        // 2048x1536 PNG. Photo-like content with magenta marks on top.
        let (_tmp, app) = app_data();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let marked = image::RgbaImage::from_fn(2048, 1536, |x, y| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            if (600..900).contains(&x) && (400..700).contains(&y) {
                image::Rgba([255, 0, 255, 255])
            } else {
                let jitter = (seed >> 56) as u8 % 24;
                image::Rgba([
                    ((x / 8) as u8).wrapping_add(jitter),
                    ((y / 6) as u8).wrapping_add(jitter),
                    (((x + y) / 16) as u8).wrapping_add(jitter),
                    255,
                ])
            }
        });
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(marked)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .expect("png");
        assert!(
            png_bytes.len() as u64 <= MAX_EDIT_IMAGE_BYTES,
            "under the core's cap"
        );
        let staged = stage_annotation(&app, &png_bytes).expect("staged");
        let base = chat_image(&app, &png());
        let (_, paths, annotation) = validate_annotated_request(
            &app,
            "x",
            std::slice::from_ref(&base),
            Some(&staged.path),
            helmcode_caps(),
        )
        .expect("valid");
        assert_eq!(paths.len(), 2);
        // What the upload task does next: read each source, then fit.
        let sources: Vec<EditSource> = paths
            .iter()
            .map(|path| {
                if Some(path) == annotation.as_ref() {
                    resolve_annotation(&app, &path.to_string_lossy())
                        .and_then(|path| read_image_file(&path))
                } else {
                    load_source(&app, &path.to_string_lossy())
                }
                .expect("read")
            })
            .collect();
        let fitted = crate::image_edit_fit::fit_for_bridge(sources, Some(1)).expect("fits");
        for source in &fitted {
            assert!(source.bytes.len() as u64 <= crate::image_edit_fit::IMAGE_BUDGET_BYTES);
        }
        let marked_out = image::load_from_memory(&fitted[1].bytes).expect("decodes");
        assert_eq!(
            (marked_out.width(), marked_out.height()),
            (2048, 1536),
            "not shrunk further"
        );
    }

    #[test]
    fn a_pick_over_50_megapixels_is_refused_by_its_header() {
        let (tmp, app) = app_data();
        let granted = tmp.path().join("Photos");
        std::fs::create_dir_all(&granted).expect("dir");
        let store = store_with_grant("nan", &granted);
        let huge = granted.join("panorama.png");
        std::fs::write(&huge, crate::image_edit_fit::tests::png_header(8000, 7000)).expect("write");
        assert_eq!(
            stage_picked_source(&app, &store, "nan", None, &huge),
            Err(EditErrorKind::ImageTooManyPixels)
        );
        assert!(!staged_dir(&app).exists(), "nothing staged");
        // A 24 MP header is fine.
        let phone = granted.join("phone.png");
        std::fs::write(&phone, crate::image_edit_fit::tests::png_header(5712, 4284))
            .expect("write");
        assert!(stage_picked_source(&app, &store, "nan", None, &phone).is_ok());
    }

    #[test]
    fn an_edit_of_a_gone_conversation_is_refused_and_reserves_nothing() {
        let tmp = TempDir::new().expect("dir");
        let conn = chat_store::open_db(tmp.path()).expect("db");
        let state = images::ImagesState::default();
        assert_eq!(
            reserve_edit(&state, &conn, 42),
            Err(chat_store::CONVERSATION_GONE.to_string())
        );
        assert!(
            !images::has_active_image(&state, 42),
            "nothing is reserved for a conversation that is gone"
        );
    }

    #[test]
    fn an_edit_waits_for_a_deletion_running_under_the_turn_gate() {
        // The deletion holds the gate while it checks for a running turn and
        // deletes: an edit taking it cannot read the conversation in the gap.
        let tmp = TempDir::new().expect("dir");
        let conn = chat_store::open_db(tmp.path()).expect("db");
        let id = chat_store::insert_conversation(&conn, "nan", "chat").expect("conv");
        let turn = crate::chat::lock_turn_gate();
        let (done, probe) = std::sync::mpsc::channel();
        let path = tmp.path().to_path_buf();
        let edit = std::thread::spawn(move || {
            let conn = chat_store::open_db(&path).expect("db");
            let state = images::ImagesState::default();
            let reserved = reserve_edit(&state, &conn, id);
            let _ = done.send(());
            (reserved, images::has_active_image(&state, id))
        });
        assert!(
            probe
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err(),
            "the edit ran while the deletion held the gate"
        );
        // The deletion wins: the row is gone before the edit is let through.
        chat_store::delete_synced_conversation(&conn, id).expect("deleted");
        drop(turn);
        let (reserved, active) = edit.join().expect("thread");
        assert_eq!(reserved, Err(chat_store::CONVERSATION_GONE.to_string()));
        assert!(!active, "no generation is reserved behind a deletion");
    }

    #[test]
    fn the_marked_copy_is_removed_when_its_job_ends_and_swept_otherwise() {
        let (_tmp, app) = app_data();
        let marked = PathBuf::from(stage_annotation(&app, &png()).expect("staged").path);
        drop(RemoveOnDrop(Some(marked.clone())));
        assert!(!marked.exists(), "deleted with the job");
        drop(RemoveOnDrop(None));

        // A crash leaves one behind: the startup sweep takes it with the picks.
        let left = PathBuf::from(stage_annotation(&app, &png()).expect("staged").path);
        let now = std::time::SystemTime::now();
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        assert_eq!(sweep_staged_sources(&app, day, now), 0);
        assert_eq!(sweep_staged_sources(&app, day, now + day * 2), 1);
        assert!(!left.exists());
    }
}
