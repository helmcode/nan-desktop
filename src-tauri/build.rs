// Build script: Tauri codegen + the app's command ACL.
//
// In-app browser isolation: declaring the app's own commands in an ACL
// manifest makes Tauri check EVERY app command against the capabilities
// (`capabilities/default.json`), which grant them to the `main` window
// only. Without a manifest, app commands are allowed to any window showing
// a local origin; with it, the assistant's browser window (label
// `browser`, in no capability) can reach no command at all, whatever page
// it shows. `lib.rs` tests that this list, `generate_handler!` and the
// capability stay identical: a command missing here is REFUSED at runtime.

const APP_COMMANDS: &[&str] = &[
    "profiles_load",
    "app_info",
    "connection_test",
    "device_login_start",
    "device_login_cancel",
    "device_logout",
    "chat_send",
    "chat_stop",
    "subagents_stop",
    "models_list",
    "models_catalog",
    "conversation_list",
    "conversation_create",
    "conversation_delete",
    "conversation_rename",
    "messages_list",
    "gallery_list",
    "message_edit_check",
    "memory_settings_get",
    "memory_set_mode",
    "memory_sync",
    "projects_bind_folder",
    "projects_resolve_folder",
    "skills_list",
    "skills_project_list",
    "skills_project_approve",
    "skills_unreadable",
    "skills_create",
    "skills_update",
    "skills_delete",
    "skills_bundle",
    "skills_chat_candidates",
    "skills_prepare_install",
    "skills_confirm_install",
    "skills_discard_install",
    "skills_add_files",
    "skills_remove_file",
    "skills_set_connected",
    "skills_team_request",
    "skills_team_parse_draft",
    "skills_team_cache_load",
    "skills_team_cache_store_list",
    "skills_team_cache_put",
    "skills_team_cache_get",
    "skills_team_cache_clear",
    "skills_team_link",
    "skills_team_use",
    "skills_team_forget_project",
    "skills_team_stop_using",
    "artifacts_request",
    "artifact_share",
    "notify_unseen",
    "notify_history",
    "notify_get",
    "notify_seen",
    "notify_click",
    "tts_speak",
    "tts_stop",
    "stt_transcribe",
    "image_generate",
    "image_cancel",
    "image_save_as",
    "edit_images",
    "feedback_send",
    "feedback_set_accepting",
    "image_edit_pick",
    "image_edit_stage",
    "image_edit_stage_annotation",
    "image_edit_drop_target",
    "tools_grant_add",
    "tools_grant_computer_wide",
    "tools_grant_list",
    "tools_grant_revoke",
    "tools_approval_respond",
    "tools_settings_get",
    "tools_set_run_command_enabled",
    "permissions_get_level",
    "permissions_set_level",
    "permissions_allow_in_chat",
    "preview_read_file",
    "site_download_save",
    "preview_release_site",
    "preview_reveal_location",
    "web_preview_fetch",
    "artifact_link_preview",
    "video_list",
    "video_preview",
    "video_layout_probe",
    "video_templates",
    "video_template_preview",
    "video_create_from_template",
    "video_get",
    "video_update",
    "video_pick_asset",
    "video_delete",
    "video_export_start",
    "video_export_abort",
    "video_export_status",
    "video_export_cancel",
    "video_export_quota",
    "video_export_download",
    "video_export_open",
    "video_export_reveal",
    "video_export_save_as",
    "open_external",
    "telemetry_renderer_crash",
    "update_check",
    "update_install",
    "attachments_pick",
    "attachments_stage_bytes",
    "attachment_read",
    "attachment_discard",
    "attachments_set_accepting",
    "attachments_internal_drag",
    "browser_state",
    "browser_control",
    "browser_set_language",
    "extension_status",
    "extension_store_url",
    "tools_set_browser_backend",
    "connectors_list",
    "connectors_save",
    "connectors_change",
    "connectors_authorize",
    "connectors_authorize_cancel",
    "connectors_call_history",
    "connectors_app_open",
    "connectors_app_call",
    "connectors_app_open_link",
    "plugins_list",
    "plugins_describe",
    "plugins_show_projects",
    "plugins_forget_project",
    "plugins_in_projects",
    "plugins_review",
    "plugins_approve",
    "plugins_get",
    "plugins_draft_open",
    "plugins_draft_discard",
    "plugins_draft_commit",
    "plugins_import_pick",
    "plugins_import_commit",
    "plugins_export",
    "plugins_copy_to_project",
    "plugins_update",
    "plugins_connector_save",
    "plugins_skill_save",
    "plugins_piece_remove",
    "plugins_set_enabled",
    "plugins_delete",
    "plugins_reveal",
    "plugins_share_bundle",
];

/// R-V1: embed every file under `video-templates/` (the bundled template
/// gallery and its shared OFL fonts) into the binary as
/// `$OUT_DIR/video_templates.rs`: `(relative path, bytes)` pairs, sorted.
fn embed_video_templates() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("video-templates");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        println!("cargo:rerun-if-changed={}", dir.display());
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let rel = path
                    .strip_prefix(&root)
                    .expect("inside root")
                    .to_string_lossy()
                    .replace('\\', "/");
                println!("cargo:rerun-if-changed={}", path.display());
                files.push((rel, path));
            }
        }
    }
    files.sort();
    let mut out = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (rel, path) in files {
        out.push_str(&format!(
            "    ({rel:?}, include_bytes!({:?})),\n",
            path.display().to_string()
        ));
    }
    out.push_str("];\n");
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR"))
        .join("video_templates.rs");
    std::fs::write(dest, out).expect("write video_templates.rs");
}

fn main() {
    embed_video_templates();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(APP_COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
