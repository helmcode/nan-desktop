//! Tauri commands of the Plugins view. Every change emits
//! [`CHANGED_EVENT`]. Without anybody signed in there are no plugins:
//! [`PluginError::NotFound`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use super::diff::Review;
use super::editor::{
    ConnectorSaved, Editor, Import, InProject, Listed, Owner, Piece, Plugins, SkillChange, View,
    blocking,
};
use super::import::{Preview, is_plugin};
use super::manifest::PLUGIN_JSON;
use super::project::{self, Place};
use super::{PluginError, invalid, share, store};
use crate::connectors::manager::{Manager, SaveRequest};
use crate::skills::install::drafts::Registry;
use crate::skills::{BundleFile, SkillInput, WireBundle, import, now_millis};
use crate::tools::ToolsState;

/// Emitted to the main window whenever a plugin changed.
pub const CHANGED_EVENT: &str = "plugins://changed";

type Running<'a> = State<'a, Manager>;
type Edits<'a> = State<'a, Plugins>;

fn editor<'a>(manager: &'a Running<'_>, plugins: &'a Edits<'_>) -> Editor<'a> {
    Editor { manager, plugins }
}

fn changed<T>(app: &AppHandle, done: Result<T, PluginError>) -> Result<T, PluginError> {
    if done.is_ok() {
        let _ = app.emit_to("main", CHANGED_EVENT, ());
    }
    done
}

/// Get the plugins of the active realm ready without blocking (at launch and
/// after sign-in, sign-out and profile switches).
pub fn open_in_background(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let (Some(manager), Some(plugins)) =
            (app.try_state::<Manager>(), app.try_state::<Plugins>())
        {
            editor(&manager, &plugins).open_realm().await;
        }
    });
}

#[derive(Deserialize)]
pub struct ById {
    id: String,
}

#[derive(Deserialize)]
pub struct ByOwner {
    owner: Owner,
}

#[derive(Deserialize)]
pub struct ToShare {
    id: String,
    base: String,
    name: Option<String>,
}

#[derive(Deserialize)]
pub struct InProjects {
    projects: Vec<String>,
}

#[derive(Deserialize)]
pub struct ToReview {
    project: String,
    dir: String,
}

#[derive(Deserialize)]
pub struct Approve {
    project: String,
    dir: String,
    /// Of the files that were on screen.
    sha256: String,
}

#[derive(Deserialize)]
pub struct Commit {
    id: String,
    name: String,
    description: String,
    /// The app, without one.
    project: Option<String>,
}

#[derive(Deserialize)]
pub struct Update {
    owner: Owner,
    base: String,
    name: String,
    description: String,
}

/// No `Debug`: it carries secrets.
#[derive(Deserialize)]
pub struct SaveConnector {
    owner: Owner,
    base: Option<String>,
    #[serde(flatten)]
    request: SaveRequest,
}

#[derive(Deserialize)]
pub struct AddedFile {
    name: String,
    /// Base64.
    data: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Folder,
    File,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillRequest {
    /// `name` is the skill being edited.
    Form {
        name: Option<String>,
        title: String,
        description: String,
        instructions: String,
        #[serde(default)]
        added: Vec<AddedFile>,
        #[serde(default)]
        removed: Vec<String>,
    },
    /// Ask for a folder, a zip or a `SKILL.md` with a native dialog.
    Pick { source: Source },
    /// The one that a card of a chat offers.
    Chat {
        conversation_id: i64,
        message_id: i64,
        path: String,
    },
}

#[derive(Deserialize)]
pub struct SaveSkill {
    owner: Owner,
    base: Option<String>,
    skill: SkillRequest,
}

#[derive(Deserialize)]
pub struct RemovePiece {
    owner: Owner,
    base: String,
    piece: Piece,
}

#[derive(Deserialize)]
pub struct Delete {
    owner: Owner,
    /// The content hash on screen, which a project plugin must still have.
    base: Option<String>,
}

#[derive(Deserialize)]
pub struct SetEnabled {
    owner: Owner,
    enabled: bool,
}

#[tauri::command]
pub async fn plugins_list(manager: Running<'_>, plugins: Edits<'_>) -> Result<Listed, PluginError> {
    editor(&manager, &plugins).list().await
}

/// The plugins of the projects of the request that have a folder.
#[tauri::command]
pub async fn plugins_in_projects(
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: InProjects,
) -> Result<Vec<InProject>, PluginError> {
    let editor = editor(&manager, &plugins);
    editor.in_projects(request.projects).await
}

#[tauri::command]
pub async fn plugins_review(
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: ToReview,
) -> Result<Review, PluginError> {
    let editor = editor(&manager, &plugins);
    editor.review(request.project, request.dir).await
}

#[tauri::command]
pub async fn plugins_approve(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: Approve,
) -> Result<View, PluginError> {
    let Approve {
        project,
        dir,
        sha256,
    } = request;
    let editor = editor(&manager, &plugins);
    changed(&app, editor.approve(project, dir, sha256).await)
}

#[tauri::command]
pub async fn plugins_get(
    manager: Running<'_>,
    plugins: Edits<'_>,
    owner: Owner,
) -> Result<View, PluginError> {
    editor(&manager, &plugins).get(owner).await
}

#[tauri::command]
pub async fn plugins_draft_open(
    manager: Running<'_>,
    plugins: Edits<'_>,
) -> Result<View, PluginError> {
    editor(&manager, &plugins).open_draft().await
}

#[tauri::command]
pub async fn plugins_draft_discard(
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: ById,
) -> Result<(), PluginError> {
    editor(&manager, &plugins).discard_draft(&request.id).await
}

#[tauri::command]
pub async fn plugins_draft_commit(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: Commit,
) -> Result<View, PluginError> {
    let Commit {
        id,
        name,
        description,
        project,
    } = request;
    let editor = editor(&manager, &plugins);
    let made = editor.commit_draft(&id, name, description, project).await;
    changed(&app, made)
}

#[derive(Debug, Deserialize)]
pub struct PickImport {
    source: Source,
}

/// Let the user pick a folder or a zip and read the plugin in it. `None` if
/// they cancel.
#[tauri::command]
pub async fn plugins_import_pick(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: PickImport,
) -> Result<Option<Preview>, PluginError> {
    let source = request.source;
    let session = plugins.imports.session();
    let realm = manager.realm().await.ok_or(PluginError::NotFound)?;
    let picked = blocking(move || pick_path(&app, source, "Zip", &["zip"]));
    let Some(path) = picked.await? else {
        return Ok(None);
    };
    let editor = editor(&manager, &plugins);
    let found = editor.review_import(session, realm, path, source == Source::Folder);
    found.await.map(Some)
}

#[tauri::command]
pub async fn plugins_import_commit(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: Import,
) -> Result<View, PluginError> {
    let made = editor(&manager, &plugins).import(request).await;
    changed(&app, made)
}

#[tauri::command]
pub async fn plugins_update(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: Update,
) -> Result<View, PluginError> {
    let Update {
        owner,
        base,
        name,
        description,
    } = request;
    let editor = editor(&manager, &plugins);
    changed(&app, editor.describe(owner, base, name, description).await)
}

#[tauri::command]
pub async fn plugins_connector_save(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: SaveConnector,
) -> Result<ConnectorSaved, PluginError> {
    let SaveConnector {
        owner,
        base,
        request,
    } = request;
    let editor = editor(&manager, &plugins);
    changed(&app, editor.save_connector(owner, base, request).await)
}

/// Add or edit a skill. `None` when the user closes the file dialog.
#[tauri::command]
pub async fn plugins_skill_save(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: SaveSkill,
) -> Result<Option<View>, PluginError> {
    let SaveSkill { owner, base, skill } = request;
    let change = match skill {
        SkillRequest::Form {
            name,
            title,
            description,
            instructions,
            added,
            removed,
        } => SkillChange::Form {
            name,
            input: SkillInput {
                title,
                description,
                instructions,
                references: Vec::new(),
            },
            added: decoded(added)?,
            removed,
        },
        SkillRequest::Pick { source } => {
            let dialogs = app.clone();
            let Some(files) = blocking(move || pick(&dialogs, source)).await? else {
                return Ok(None);
            };
            SkillChange::Import(files)
        }
        SkillRequest::Chat {
            conversation_id,
            message_id,
            path,
        } => {
            let app = app.clone();
            let offered = move || {
                let dir = crate::realm::active_dir(&app).map_err(|_| PluginError::NotFound)?;
                let files = app
                    .state::<Registry>()
                    .offered(
                        &app.state::<ToolsState>(),
                        &dir,
                        conversation_id,
                        message_id,
                        &path,
                    )
                    .ok_or(PluginError::NotFound)?;
                Ok(SkillChange::Offered { realm: dir, files })
            };
            blocking(offered).await?
        }
    };
    let saved = editor(&manager, &plugins)
        .save_skill(owner, base, change)
        .await;
    changed(&app, saved).map(Some)
}

fn decoded(files: Vec<AddedFile>) -> Result<Vec<(String, Vec<u8>)>, PluginError> {
    let files = files.into_iter().map(|file| {
        let bytes = STANDARD.decode(&file.data);
        Ok((file.name, bytes.map_err(|_| invalid("added", "invalid"))?))
    });
    files.collect()
}

/// Let the user pick a folder, or a file with one of the `extensions`. `None`
/// if they cancel.
fn pick_path(
    app: &AppHandle,
    source: Source,
    kind: &str,
    extensions: &[&str],
) -> Result<Option<PathBuf>, PluginError> {
    let dialog = app.dialog().file();
    let picked = match source {
        Source::Folder => dialog.blocking_pick_folder(),
        Source::File => dialog.add_filter(kind, extensions).blocking_pick_file(),
    };
    let path = picked.map(|picked| picked.into_path());
    path.transpose().map_err(|_| PluginError::Io)
}

fn pick(app: &AppHandle, source: Source) -> Result<Option<Vec<BundleFile>>, PluginError> {
    let path = pick_path(app, source, "Skill", &["zip", "skill", "md"])?;
    path.map(|path| read_skill(&path, source)).transpose()
}

/// The files of the skill at `path`. A whole plugin is refused as such.
pub(super) fn read_skill(path: &Path, source: Source) -> Result<Vec<BundleFile>, PluginError> {
    let refused = || PluginError::PathInvalid {
        path: PLUGIN_JSON.to_owned(),
    };
    let read = match source {
        Source::Folder if is_plugin(|name| path.join(name).exists()) => return Err(refused()),
        Source::Folder => import::read_folder(path),
        Source::File => import::read_file(path),
    };
    let files = read.map_err(|error| PluginError::Skill {
        name: String::new(),
        error,
    })?;
    let has = |name: &str| {
        let mut paths = files.iter().map(|file| file.path.as_str());
        paths.any(|path| Path::new(path).starts_with(name))
    };
    match is_plugin(has) {
        true => Err(refused()),
        false => Ok(files),
    }
}

#[tauri::command]
pub async fn plugins_piece_remove(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: RemovePiece,
) -> Result<View, PluginError> {
    let RemovePiece { owner, base, piece } = request;
    let editor = editor(&manager, &plugins);
    changed(&app, editor.remove_piece(owner, base, piece).await)
}

#[tauri::command]
pub async fn plugins_set_enabled(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: SetEnabled,
) -> Result<(), PluginError> {
    let editor = editor(&manager, &plugins);
    changed(
        &app,
        editor.set_enabled(request.owner, request.enabled).await,
    )
}

#[tauri::command]
pub async fn plugins_delete(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: Delete,
) -> Result<(), PluginError> {
    let editor = editor(&manager, &plugins);
    changed(&app, editor.delete(request.owner, request.base).await)
}

/// Show the folder of a plugin in the file manager.
#[tauri::command]
pub async fn plugins_reveal(app: AppHandle, request: ByOwner) -> Result<(), PluginError> {
    let realm = crate::realm::active_dir(&app).map_err(|_| PluginError::NotFound)?;
    blocking(move || {
        let folder = match &request.owner {
            Owner::App { id } => store::folder_of(&store::dir_in(&realm), id)?,
            Owner::Project { project, dir } => {
                project::folder_of(&Place::of(&realm, project)?, dir)?
            }
            Owner::Draft { .. } => return Err(PluginError::NotFound),
        };
        crate::preview::os_reveal(&folder).map_err(|_| PluginError::Io)
    })
    .await
}

#[derive(Deserialize)]
pub struct Descriptions {
    /// What each server of the catalog is for, by address.
    descriptions: BTreeMap<String, String>,
}

/// The window's texts are here, for the plugins made of older connectors.
#[tauri::command]
pub async fn plugins_describe(
    plugins: Edits<'_>,
    request: Descriptions,
) -> Result<(), PluginError> {
    plugins.start.describe(request.descriptions);
    Ok(())
}

#[derive(Deserialize)]
pub struct OnScreen {
    projects: Vec<String>,
}

/// Which projects are on screen: their connectors run, without waiting for
/// them.
#[tauri::command]
pub async fn plugins_show_projects(
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: OnScreen,
) -> Result<(), PluginError> {
    editor(&manager, &plugins)
        .show_projects(request.projects)
        .await;
    Ok(())
}

#[derive(Deserialize)]
pub struct Gone {
    project: String,
}

/// Forget the plugins of a project deleted from the app. Its folder stays.
#[tauri::command]
pub async fn plugins_forget_project(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: Gone,
) -> Result<(), PluginError> {
    let editor = editor(&manager, &plugins);
    changed(&app, editor.forget_project(request.project).await)
}

#[derive(Deserialize)]
pub struct ToExport {
    owner: Owner,
    base: String,
    /// The skill to export on its own, by its folder name.
    skill: Option<String>,
}

/// Save a plugin as a zip, or one of its skills as a `.skill`, where the user
/// says. `false` if they cancel.
#[tauri::command]
pub async fn plugins_export(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: ToExport,
) -> Result<bool, PluginError> {
    let ToExport { owner, base, skill } = request;
    let realm = manager.realm().await.ok_or(PluginError::NotFound)?;
    let pick = |name: String, kind: &'static str| {
        blocking(move || {
            let title = match kind {
                "zip" => "Zip",
                _ => "Skill",
            };
            let dialog = app.dialog().file().add_filter(title, &[kind]);
            let picked = dialog
                .set_file_name(format!("{name}.{kind}"))
                .blocking_save_file();
            let path = picked.map(|picked| picked.into_path());
            path.transpose().map_err(|_| PluginError::Io)
        })
    };
    let editor = editor(&manager, &plugins);
    editor.export(&realm, owner, base, skill, pick).await
}

#[derive(Deserialize)]
pub struct ToCopy {
    owner: Owner,
    base: String,
    project: String,
}

/// Write a copy of a plugin in a project.
#[tauri::command]
pub async fn plugins_copy_to_project(
    app: AppHandle,
    manager: Running<'_>,
    plugins: Edits<'_>,
    request: ToCopy,
) -> Result<View, PluginError> {
    let ToCopy {
        owner,
        base,
        project,
    } = request;
    let editor = editor(&manager, &plugins);
    changed(&app, editor.copy_to_project(owner, base, project).await)
}

/// What sharing a plugin of the app with the team sends.
#[tauri::command]
pub async fn plugins_share_bundle(
    app: AppHandle,
    request: ToShare,
) -> Result<WireBundle, PluginError> {
    let realm = crate::realm::active_dir(&app).map_err(|_| PluginError::NotFound)?;
    blocking(move || {
        let ToShare { id, base, name } = request;
        let plugins = store::dir_in(&realm);
        share::bundle(&plugins, &id, &base, name.as_deref(), now_millis())
    })
    .await
}
