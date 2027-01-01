// nan-desktop Tauri v2 core: command registry and window setup.
//
// All HTTP, credentials and filesystem access live in this Rust core; the
// renderer only invokes the commands registered below and listens to the
// events they emit. Credentials live in the encrypted vault (`credentials`):
// one AES-256-GCM file whose master key is the app's only keychain item.
// Round 13 (S2): that item is stamped with the build's code-signing
// fingerprint, so an item created by another signature is deleted (never
// read) and macOS never asks for the login keychain password.
//
// Locked endpoints (S8): the app only talks to the two locked tenants' own
// URLs (plus the debug-only mock overrides documented in `device_flow` and
// `chat`). That includes telemetry (`telemetry`): technical usage and error
// metadata (never conversation content, files, paths or anything the user
// writes) goes only to the signed-in profile's own platform API.

// The model ↔ tool rounds loop shared by every run of the model with tools.
mod agent_loop;
// Shared artifacts (F1): snapshot upload of a granted file + link list/revoke.
mod artifacts;
// Chat attachments: composer files (pick, drop, paste), vision routing.
mod attachments;
// In-app browser the assistant drives (computer use, phase 1): isolated
// window, `browser_*` tools, approval policy.
mod browser;
mod chat;
mod chat_store;
// Older attachments of long conversations: references and read_attachment.
mod compaction;
mod conn_test;
// MCP connectors (issue #99): the services of the plugins and their sessions.
pub mod connectors;
mod context;
// Credential vault: one encrypted file, one master key (round 5).
mod credentials;
mod device_flow;
// "Send feedback" to the active profile's `/v1/feedback` (FEEDBACK.md F3).
mod feedback;
// Image editing (`/v1/images/edits`, desktop sessions only).
mod image_edit;
mod image_edit_fit;
mod images;
// Safe URL handling: open_external validation + main-window navigation
// guard (external review B3).
mod links;
// Conversation memory: account-synced (default) or this-device-only.
mod memory;
// Editing a sent user message: replaces it and removes every later message.
mod message_edit;
mod message_uuid;
// The chat-model catalog: allowlist, capabilities and limits of each model.
mod models;
// Centralized notifications (NaN and Helmcode): in-app channel + local images.
mod notifications;
// Native host transport to the browser extension (F1): framing, protocol,
// the app's IPC server and the relay Chrome launches.
mod native_host;
// Preview pane backends (S21): granted-file reads + platform page fetch.
mod preview;
// The global permission level: when the assistant asks.
mod permissions;
// Issue #57: shared artifact links shown with their content in the pane.
mod artifact_link;
pub mod plugins;
// Child processes: every spawn hides its console window on Windows.
mod process;
mod profile;
mod projects;
// R20-D: sandboxed preview of the websites write_website built.
mod site_download;
mod site_preview;
// Per-user data realms (privacy fix): user binding, realm folders, the
// one-time claim of pre-realm data.
mod realm;
// Skills: local store, bundle validation, the context block, the team
// library and the save_chat_as_skill tool.
mod skills;
use skills::team as skills_team;
// Subagents: the task tool, child runs, their store and live events.
mod subagents;
// Incremental SSE parser shared by the streaming chat surface.
mod sse;
mod stt;
// Technical usage/error telemetry to the profile's own platform (always on,
// metadata only; see the module doc for the exact events).
mod telemetry;
// Tool-call markup leaked into content (DSML): streaming filter + parser
// that turns it into real tool calls and keeps it out of the UI (S16).
mod tool_markup;
// Tools subsystem: folder grants + propose / approve
// (auto, inline card or native dialog) / execute tool actions.
mod tools;
mod tts;
// Turn continuity: end reasons, step budget, tool-trace replay, summary.
mod turn;
// R-V1: videos (HyperFrames projects): library, model tools, sandboxed
// preview, server-side MP4 export.
mod video;
// Auto-update (round 7): silent check, install only on the user's click.
mod updater;
// Built-in web search the model can call (proxied by the platform API).
mod web_search;

use serde::Serialize;
use tauri::{AppHandle, Manager};

use profile::ProfileStore;

// ------------------------------------------------------- T3b / T13 ----
// Profile lockdown + device-flow login glue. Profile URLs are compiled-in
// constants (S2/S12) and never cross this boundary: the renderer sees only
// ids, names and masked key state. Secrets are written by the Rust core
// (`device_flow.rs`), never by the renderer.

/// A profile as seen by the UI: id, display name and credential state. No
/// base URL — the renderer never receives one (S4/S12).
#[derive(Clone, Serialize)]
struct ProfileView {
    id: String,
    name: String,
    has_key: bool,
    key_mask: Option<String>,
}

/// The account signed in to the active profile (privacy fix): the identity
/// chip shows it, and the renderer scopes its own per-conversation storage
/// with `realm` (the realm hash, never the raw user id). Only the ACTIVE
/// profile's user is ever exposed: the picker never names who used the
/// other profile, or this one before.
#[derive(Clone, Serialize, PartialEq, Eq, Debug)]
struct ActiveUser {
    email: Option<String>,
    realm: String,
}

#[derive(Clone, Serialize)]
struct ProfileOverview {
    profiles: Vec<ProfileView>,
    active_profile: Option<String>,
    active_user: Option<ActiveUser>,
    /// The app was updated from a pre-realm build and nobody has signed in
    /// since: the login screen tells everyone to sign in one more time.
    relogin_pending: bool,
}

fn profiles_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path().app_data_dir().map_err(|err| err.to_string())
}

/// Probe the vault for a profile's stored key without exposing it. Any
/// storage failure degrades to "no key" (logged out) so the profile list
/// always renders and the user can simply sign in again.
fn key_status(profile_id: &str) -> (bool, Option<String>) {
    // Privacy fix: only the bound user's realm-keyed slot counts.
    let Some((account, _)) = realm::accounts(profile_id) else {
        return (false, None);
    };
    match credentials::store().and_then(|store| store.get(&account)) {
        Ok(Some(value)) if !value.is_empty() => (true, Some(profile::mask_key(&value))),
        _ => (false, None),
    }
}

/// The active profile's signed-in user, when it has one.
fn active_user(store: &ProfileStore) -> Option<ActiveUser> {
    let (_, user) = store.active_binding()?;
    Some(ActiveUser {
        email: user.email.clone(),
        realm: user.realm.clone(),
    })
}

fn store_overview(store: &ProfileStore) -> Result<ProfileOverview, String> {
    Ok(overview_with(store, key_status))
}

/// [`store_overview`] with the credential probe injected (testable).
fn overview_with(
    store: &ProfileStore,
    key_status: impl Fn(&str) -> (bool, Option<String>),
) -> ProfileOverview {
    let mut profiles = Vec::with_capacity(store.profiles.len());
    for p in &store.profiles {
        let (has_key, key_mask) = key_status(&p.id);
        profiles.push(ProfileView {
            id: p.id.clone(),
            name: p.name.clone(),
            has_key,
            key_mask,
        });
    }
    // A user who signed out (or whose key is gone) is not "signed in": no
    // identity is exposed for them.
    let signed_in = profiles
        .iter()
        .any(|p| Some(&p.id) == store.active_profile.as_ref() && p.has_key);
    ProfileOverview {
        profiles,
        active_profile: store.active_profile.clone(),
        active_user: if signed_in { active_user(store) } else { None },
        relogin_pending: store.relogin_pending,
    }
}

/// List the two locked profiles with their credential state (no key material,
/// no URLs).
#[tauri::command]
fn profiles_load(app: AppHandle) -> Result<ProfileOverview, String> {
    let dir = profiles_dir(&app)?;
    let store = profile::load_or_seed(&dir)?;
    purge_legacy_credentials();
    connectors::sync_in_background(&app);
    plugins::commands::open_in_background(&app);
    store_overview(&store)
}

/// Privacy fix: the pre-realm, profile-keyed vault entries (`nan`,
/// `nan.session`, ...) do not say WHICH user they belong to, so they are
/// never read as credentials again. Dropping them on load means an upgraded
/// install shows the sign-in once; that login binds the user (realm.rs).
/// Best-effort: a failure only leaves unreadable entries behind.
fn purge_legacy_credentials() {
    let accounts: Vec<String> = profile::canonical_profiles()
        .iter()
        .flat_map(|p| {
            [
                profile::legacy_key_account(&p.id),
                profile::legacy_session_account(&p.id),
            ]
        })
        .collect();
    let refs: Vec<&str> = accounts.iter().map(String::as_str).collect();
    let _ = credentials::store().and_then(|store| store.delete_many(&refs));
}

/// Static app facts for the Settings "About" section and build flags.
#[derive(Clone, Serialize)]
struct AppInfo {
    version: String,
    /// S24: the voice UI (mic dictation + read-aloud) is parked this round.
    /// The renderer shows mic/listen controls ONLY when this is true; it is
    /// true only in builds with the `voice-ui` cargo feature (default OFF).
    /// The voice code (`stt.rs`, `tts.rs` and their commands) is kept and
    /// still compiled, so re-enabling is a build flag, not a rewrite.
    voice_ui: bool,
}

/// Whether this build ships the voice UI (S24, cargo feature `voice-ui`).
const fn voice_ui_enabled() -> bool {
    cfg!(feature = "voice-ui")
}

#[tauri::command]
fn app_info(app: AppHandle) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        voice_ui: voice_ui_enabled(),
    }
}

/// Only the chat window stages dropped files as attachments. Files dropped
/// on the assistant's browser window are swallowed by Tauri's drop handler
/// (left enabled there, so a page never receives the file) and ignored.
fn accepts_file_drops(window_label: &str) -> bool {
    window_label == "main"
}

/// Native host relay mode: the exit code when Chrome launched this
/// executable for the extension, `None` for a normal launch (see
/// `native_host::relay`).
pub fn native_host_relay(first_arg: Option<std::ffi::OsString>) -> Option<i32> {
    native_host::relay::main(first_arg.as_deref())
}

/// Where a native file drop on the chat window goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropRoute {
    /// The composer's attachment tray (it applies its own checks).
    Attachments,
    /// The chat's image edit mode (its image tray).
    ImageEdit,
    /// The feedback modal (its screenshot tray).
    Feedback,
    /// Nowhere: a drag that started inside the page.
    Ignore,
}

/// The feedback modal, while open, takes the drop (it sits above
/// everything); otherwise the edit mode, while open; otherwise the
/// composer. An in-page drag (WebKitGTK may surface one as a native drop)
/// is never staged by the modal or the edit mode.
fn route_drop(feedback_accepting: bool, edit_accepting: bool, in_page_drag: bool) -> DropRoute {
    match (feedback_accepting, edit_accepting, in_page_drag) {
        (true, _, true) => DropRoute::Ignore,
        (true, _, false) => DropRoute::Feedback,
        (false, true, true) => DropRoute::Ignore,
        (false, true, false) => DropRoute::ImageEdit,
        (false, false, _) => DropRoute::Attachments,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Debug and release builds expose exactly the same IPC surface: the
    // product commands below and nothing else (no developer diagnostics).
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(device_flow::DeviceLoginState::default())
        .manage(chat::ChatState::default())
        .manage(subagents::SubagentState::default())
        .manage(attachments::AttachmentsState::default())
        .manage(skills::chat::Registry::default())
        .manage(image_edit::EditDropState::default())
        .manage(feedback::FeedbackDropState::default())
        .manage(tts::TtsState::default())
        .manage(images::ImagesState::default())
        .manage(tools::ToolsState::default())
        .manage(memory::MemoryState::default())
        .manage(updater::UpdaterState::default())
        .manage(site_preview::SiteRegistry::default())
        .manage(connectors::apps::Results::default())
        .manage(plugins::editor::Plugins::default())
        .manage(browser::BrowserState::default())
        .manage(video::UploadsState::default())
        // R20-D: the sandboxed website preview frame. Serves ONLY bytes
        // preview_read_file already gated and registered (never the disk),
        // under the site CSP header (no network) + a sandbox directive.
        .register_uri_scheme_protocol(site_preview::SCHEME, |ctx, request| {
            let registry = ctx.app_handle().state::<site_preview::SiteRegistry>();
            site_preview::respond(&registry, request.method().as_str(), request.uri().path())
        })
        // Signed auto-update (round 7). Used only from the core's own
        // update_check / update_install commands, so no updater permission
        // is granted to the renderer.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Native folder picker + confirmation dialogs for tools (S7).
        .plugin(tauri_plugin_dialog::init())
        // External review B3: the main window is created PROGRAMMATICALLY
        // (not from tauri.conf.json) so the navigation guard can be
        // attached — the renderer can never navigate the window to a remote
        // origin (in-window phishing). Markdown links go through
        // links::open_external instead.
        .setup(|app| {
            // Install the credential vault (round 5): one AES-256-GCM file
            // whose master key is the app's only keychain item. Round 13 (S2)
            // adds the startup stamp gate inside `credentials::init`: the
            // build's code-signing fingerprint is resolved here (one
            // non-interactive `codesign` probe, no network, no UI) and a
            // vault written by a different signature is deleted instead of
            // read, so upgrading never raises the macOS keychain dialog.
            // No disk or keychain access happens until the first credential
            // read. An unresolvable app data dir leaves the vault
            // uninitialized -> every profile reads as logged out (never a
            // panic).
            if let Ok(dir) = app.path().app_data_dir() {
                credentials::init(&dir);
                // Per-user realms: credential lookups resolve the bound
                // user from profiles.json under this root.
                realm::init(&dir);
                // Telemetry: install id, queue (+ last launch's crash),
                // panic hook, `app_start`; then the background flusher.
                telemetry::init(&dir, &app.package_info().version.to_string());
                // How the last update ended (`update_applied` /
                // `update_not_applied`), from the marker written before it.
                updater::report_pending_update(&dir, &app.package_info().version.to_string());
                telemetry::spawn_flusher();
                // Round 6: best-effort cleanup of generated images no
                // conversation references any more (background, never fails
                // startup).
                images::sweep_orphans_in_background(dir);
            }
            // Browser extension (F1): the local IPC server the native host
            // relay connects to. Background; never fails startup.
            native_host::init(app);
            connectors::init(app.handle());
            // The in-app browser's own WebView2 folder (Windows): start
            // every session from an empty one.
            browser::clear_profile_dir(app.handle());
            // The signed-in realm opens: subagent housekeeping (background),
            // and any reply a quit left half-written closes as `interrupted`
            // (the Continue notice), not as a Stop.
            subagents::open_realm(app.handle());
            memory::finalize_stale_replies(app.handle());
            let main = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                // S18: window/about name is "Helmcode Desktop".
                .title("Helmcode Desktop")
                .inner_size(1180.0, 780.0)
                .min_inner_size(820.0, 560.0)
                // Website downloads always require the native save dialog.
                .on_download(|_, _| false)
                .on_navigation(|url| links::navigation_allowed(url.as_str()));
            // macOS: no native title; the page runs to the top edge with the
            // traffic lights centred in its 52px header (src/titlebar).
            #[cfg(target_os = "macos")]
            let main = main
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true)
                .traffic_light_position(tauri::LogicalPosition::new(18.0, 24.0));
            // Windows and Linux: no native title either. The page draws the
            // same 52px strip with minimize, maximize/restore and close at
            // its right (src/titlebar). Resizing over the webview is
            // tauri-runtime-wry's undecorated_resizing handler on both
            // platforms; on Windows tao also keeps the undecorated window's
            // shadow and system menu (the GTK window claims neither).
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let main = main.decorations(false);
            main.build()?;
            Ok(())
        })
        // A (re)loaded chat page starts with the edit mode closed: a reload
        // or a renderer crash never leaves drops routed to an edit tray
        // nobody shows.
        .on_page_load(|webview, payload| {
            if accepts_file_drops(webview.label())
                && matches!(payload.event(), tauri::webview::PageLoadEvent::Started)
            {
                let app = webview.app_handle();
                app.state::<image_edit::EditDropState>().reset();
                app.state::<feedback::FeedbackDropState>()
                    .set_accepting(false);
            }
        })
        // Files dropped on the MAIN window are read by the core from the
        // native drop event (the renderer never names a path) and announced
        // as `attachments://dropped`, or `image_edit://dropped` while the
        // chat's image edit mode is open.
        .on_window_event(|window, event| {
            if accepts_file_drops(window.label())
                && let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, position }) =
                    event
                && !paths.is_empty()
            {
                let app = window.app_handle();
                let route = route_drop(
                    app.state::<feedback::FeedbackDropState>().accepts_drop(),
                    app.state::<image_edit::EditDropState>().accepts_drop(),
                    app.state::<attachments::AttachmentsState>().in_page_drag(),
                );
                match route {
                    DropRoute::ImageEdit => image_edit::stage_dropped(app, paths.clone()),
                    DropRoute::Feedback => feedback::stage_dropped(app, paths.clone()),
                    DropRoute::Attachments => {
                        if !app.state::<attachments::AttachmentsState>().in_page_drag()
                            && !projects::files::dropped(app, paths, position.x, position.y)
                        {
                            attachments::stage_dropped(app, paths.clone());
                        }
                    }
                    DropRoute::Ignore => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            profiles_load,
            app_info,
            conn_test::connection_test,
            device_flow::device_login_start,
            device_flow::device_login_cancel,
            device_flow::device_logout,
            chat::chat_send,
            chat::chat_stop,
            subagents::subagents_stop,
            models::models_list,
            models::models_catalog,
            chat::conversation_list,
            chat::conversation_create,
            chat::conversation_delete,
            chat::conversation_rename,
            chat::messages_list,
            chat::gallery_list,
            message_edit::message_edit_check,
            attachments::attachments_pick,
            attachments::attachments_stage_bytes,
            attachments::attachment_read,
            attachments::attachment_discard,
            attachments::attachments_set_accepting,
            attachments::attachments_internal_drag,
            memory::memory_settings_get,
            memory::memory_set_mode,
            memory::memory_sync,
            skills::chat::skills_chat_candidates,
            skills::catalog::skills_set_connected,
            skills_team::skills_team_request,
            skills_team::skills_team_parse_draft,
            skills_team::skills_team_cache_load,
            skills_team::skills_team_cache_store_list,
            skills_team::skills_team_cache_put,
            skills_team::skills_team_cache_get,
            skills_team::skills_team_cache_clear,
            skills_team::skills_team_link,
            skills_team::skills_team_use,
            skills_team::skills_team_forget_project,
            skills_team::skills_team_stop_using,
            artifacts::artifacts_request,
            artifacts::artifact_share,
            notifications::notify_unseen,
            notifications::notify_history,
            notifications::notify_get,
            notifications::notify_seen,
            notifications::notify_click,
            tts::tts_speak,
            tts::tts_stop,
            stt::stt_transcribe,
            images::image_generate,
            images::image_cancel,
            images::image_save_as,
            image_edit::edit_images,
            feedback::feedback_send,
            feedback::feedback_set_accepting,
            image_edit::image_edit_pick,
            image_edit::image_edit_stage,
            image_edit::image_edit_stage_annotation,
            image_edit::image_edit_drop_target,
            tools::tools_grant_add,
            tools::tools_grant_computer_wide,
            tools::tools_grant_list,
            projects::files::projects_drop_target,
            projects::files::projects_pick_files,
            projects::files::projects_files,
            projects::projects_bind_folder,
            projects::folders::projects_pick_folder,
            projects::folders::projects_prepare_folder,
            projects::folders::projects_release_folder,
            projects::projects_resolve_folder,
            tools::tools_grant_revoke,
            tools::tools_approval_respond,
            tools::tools_approval_answer,
            tools::tools_settings_get,
            tools::tools_set_run_command_enabled,
            permissions::commands::permissions_get_level,
            permissions::commands::permissions_set_level,
            permissions::commands::permissions_allow_in_chat,
            preview::preview_read_file,
            site_download::site_download_save,
            preview::preview_release_site,
            preview::preview_reveal_location,
            preview::web_preview_fetch,
            artifact_link::artifact_link_preview,
            video::video_list,
            video::video_preview,
            video::video_layout_probe,
            video::video_templates,
            video::video_template_preview,
            video::video_create_from_template,
            video::video_get,
            video::video_update,
            video::video_pick_asset,
            video::video_delete,
            video::video_export_start,
            video::video_export_abort,
            video::video_export_status,
            video::video_export_cancel,
            video::video_export_quota,
            video::video_export_download,
            video::video_export_open,
            video::video_export_reveal,
            video::video_export_save_as,
            links::open_external,
            telemetry::telemetry_renderer_crash,
            updater::update_check,
            updater::update_install,
            browser::browser_state,
            browser::browser_control,
            browser::browser_set_language,
            // Browser extension (F1).
            native_host::extension_status,
            native_host::extension_store_url,
            // Browser extension UX (F5).
            tools::tools_set_browser_backend,
            // MCP connectors (issue #99).
            connectors::commands::connectors_change,
            connectors::commands::connectors_authorize,
            connectors::commands::connectors_authorize_cancel,
            connectors::commands::connectors_set_language,
            connectors::history::connectors_call_history,
            connectors::apps::connectors_app_open,
            connectors::apps::connectors_app_call,
            connectors::apps::connectors_app_open_link,
            plugins::commands::plugins_list,
            plugins::commands::plugins_describe,
            plugins::commands::plugins_show_projects,
            plugins::commands::plugins_forget_project,
            plugins::commands::plugins_in_projects,
            plugins::commands::plugins_review,
            plugins::commands::plugins_approve,
            plugins::commands::plugins_get,
            plugins::commands::plugins_draft_open,
            plugins::commands::plugins_draft_discard,
            plugins::commands::plugins_draft_commit,
            plugins::commands::plugins_import_pick,
            plugins::commands::plugins_import_commit,
            plugins::commands::plugins_export,
            plugins::commands::plugins_copy_to_project,
            plugins::commands::plugins_update,
            plugins::commands::plugins_connector_save,
            plugins::commands::plugins_skill_save,
            plugins::commands::plugins_piece_remove,
            plugins::commands::plugins_set_enabled,
            plugins::commands::plugins_delete,
            plugins::commands::plugins_reveal,
            plugins::commands::plugins_share_bundle
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // Best-effort telemetry flush on the way out (bounded).
            if let tauri::RunEvent::Exit = event {
                telemetry::flush_on_exit();
            }
        });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_active_signed_in_user_is_exposed_to_the_renderer() {
        let mut store = profile::default_store();
        store
            .bind(
                "nan",
                profile::BoundUser::new("nan", "u-a", Some("a@example.com".into())),
            )
            .unwrap();
        store
            .bind(
                "helmcode",
                profile::BoundUser::new("helmcode", "u-h", Some("h@corp.com".into())),
            )
            .unwrap();
        let has_key = |_: &str| (true, Some("••••1234".to_string()));
        // Nothing active (signed out): nobody is named, not even the
        // profile's previous user (the picker must not reveal them).
        let overview = overview_with(&store, has_key);
        assert_eq!(overview.active_user, None);
        // Active + key: exactly that profile's user, by email + realm hash.
        store.set_active_profile("nan").unwrap();
        let overview = overview_with(&store, has_key);
        assert_eq!(
            overview.active_user,
            Some(ActiveUser {
                email: Some("a@example.com".into()),
                realm: realm::realm_hash("nan:u-a"),
            })
        );
        let json = serde_json::to_string(&overview.active_user).unwrap();
        assert!(!json.contains("u-a"), "the raw user id never crosses IPC");
        assert!(!json.contains("h@corp.com"));
        // Active but no key (revoked / signed out elsewhere): not exposed.
        let overview = overview_with(&store, |_| (false, None));
        assert_eq!(overview.active_user, None);
    }

    #[test]
    fn the_one_time_relogin_flag_reaches_the_renderer_until_the_first_bind() {
        let mut store = profile::default_store();
        let none = |_: &str| (false, None);
        assert!(!overview_with(&store, none).relogin_pending);
        store.relogin_pending = true;
        assert!(overview_with(&store, none).relogin_pending);
        store
            .bind("nan", profile::BoundUser::new("nan", "u-a", None))
            .unwrap();
        assert!(!overview_with(&store, none).relogin_pending);
    }

    /// The command names between `start` and the closing `]` of `text`.
    fn names_after(text: &str, start: &str) -> std::collections::BTreeSet<String> {
        let block = &text[text.find(start).expect("marker") + start.len()..];
        let block = &block[..block.find(']').expect("end")];
        block
            .split(',')
            .map(|item| {
                item.trim()
                    .trim_matches('"')
                    .rsplit("::")
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
            .filter(|name| !name.is_empty())
            .collect()
    }

    #[test]
    fn every_app_command_is_in_the_acl_manifest_and_granted_only_to_the_chat_window() {
        // In-app browser isolation: build.rs declares the app commands, so
        // Tauri checks each one against the capabilities. A command missing
        // from the manifest or the capability is refused at runtime.
        let lib = include_str!("lib.rs");
        let handler = names_after(lib, concat!("generate_handler", "!["));
        let manifest = names_after(include_str!("../build.rs"), "APP_COMMANDS: &[&str] = &[");
        assert_eq!(
            handler, manifest,
            "build.rs APP_COMMANDS != generate_handler!"
        );
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        assert_eq!(capability["windows"], serde_json::json!(["main"]));
        let granted: std::collections::BTreeSet<String> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .filter_map(|p| p.strip_prefix("allow-"))
            .map(|p| p.replace('-', "_"))
            .collect();
        assert_eq!(granted, handler, "capability allow-* != generate_handler!");
        // No capability file may name the browser window or a remote URL.
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities")).unwrap()
        {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains(&format!("\"{}\"", browser::LABEL)));
            assert!(!text.contains("\"remote\""));
        }
    }

    #[test]
    fn a_drop_goes_to_the_edit_mode_only_while_it_is_open() {
        assert_eq!(route_drop(false, false, false), DropRoute::Attachments);
        // The attachment tray applies its own in-page-drag check.
        assert_eq!(route_drop(false, false, true), DropRoute::Attachments);
        assert_eq!(route_drop(false, true, false), DropRoute::ImageEdit);
        assert_eq!(route_drop(false, true, true), DropRoute::Ignore);
    }

    #[test]
    fn the_open_feedback_modal_takes_the_drop_over_everything() {
        assert_eq!(route_drop(true, false, false), DropRoute::Feedback);
        assert_eq!(route_drop(true, true, false), DropRoute::Feedback);
        assert_eq!(route_drop(true, false, true), DropRoute::Ignore);
        assert_eq!(route_drop(true, true, true), DropRoute::Ignore);
    }

    #[test]
    fn only_the_chat_window_turns_dropped_files_into_attachments() {
        assert!(accepts_file_drops("main"));
        assert!(!accepts_file_drops(browser::LABEL));
        assert!(!accepts_file_drops(""));
    }

    #[test]
    fn voice_ui_is_parked_by_default() {
        // S24: default builds hide the voice UI; `--features voice-ui`
        // turns it back on.
        #[cfg(not(feature = "voice-ui"))]
        assert!(!super::voice_ui_enabled());
        #[cfg(feature = "voice-ui")]
        assert!(super::voice_ui_enabled());
    }
}
