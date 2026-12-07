//! Native host transport to the Chrome extension (SPEC §4.1, phase F1).
//!
//! Chrome launches this same executable as a native messaging host (D01:
//! no extra binary); that relay process (`relay`) forwards framed messages
//! to the ONE IPC server inside the running app (`ipc`, D03), which
//! authenticates it with a per-launch token (D02). `host_manifest` keeps
//! Chrome's host manifest pointing at this executable.
//!
//! F1 is transport only: handshake, keepalive, status. The browser tools
//! that use it arrive in F2.

pub mod framing;
pub mod host_manifest;
pub mod ipc;
#[cfg(any(windows, test))]
pub mod owner_acl;
pub mod protocol;
pub mod relay;
#[cfg(test)]
pub(crate) mod test_support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tauri::Manager as _;

/// The app's bundle identifier (`tauri.conf.json`): the relay runs before
/// Tauri starts, so it resolves the app data dir from this constant.
pub const APP_IDENTIFIER: &str = "com.helmcode.nan.desktop";
/// Subdirectory of the app data dir for everything in this module.
pub const DIR_NAME: &str = "native-host";

/// The Chrome Web Store id of the published extension. This is the ONLY
/// place the store id lives (relay origin check + host manifest).
pub const STORE_EXTENSION_ID: &str = "hlekhjngblhcickdlaafkmmjjnljehde";
/// The extension's name as Chrome and its Web Store show it.
pub const EXTENSION_NAME: &str = "NaN";

/// The extension's page in the Chrome Web Store.
pub fn store_url() -> String {
    format!("https://chromewebstore.google.com/detail/{STORE_EXTENSION_ID}")
}
/// The id of the unpacked development extension: Chrome derives it from
/// the public key in nan-browser-extension's `keys/dev-public.pem`, which
/// its dev/test builds put in `manifest.json` as `key`. Allowed in debug
/// builds only; the extension's tests check this value.
pub const DEV_EXTENSION_ID: &str = "ahaggnlddbicnibflmgllhgkhnennpkj";

/// Chrome's prefix for an extension origin (`chrome-extension://<id>/`).
pub const ORIGIN_PREFIX: &str = "chrome-extension://";

/// The extension ids this build talks to.
pub fn extension_ids(debug_build: bool) -> Vec<&'static str> {
    let mut ids = vec![STORE_EXTENSION_ID];
    if debug_build {
        ids.push(DEV_EXTENSION_ID);
    }
    ids
}

/// The `chrome-extension://<id>/` origins this build accepts (relay
/// argument check and the host manifest's `allowed_origins`).
pub fn allowed_origins() -> Vec<String> {
    extension_ids(cfg!(debug_assertions))
        .into_iter()
        .map(|id| format!("{ORIGIN_PREFIX}{id}/"))
        .collect()
}

/// The files the app and the relay share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    /// The native host dir under an app data dir.
    pub fn under(app_data: &Path) -> Self {
        Self {
            dir: app_data.join(DIR_NAME),
        }
    }

    /// The paths without Tauri (relay mode): Tauri's `app_data_dir` is
    /// `dirs::data_dir()/<identifier>` on every desktop platform.
    pub fn resolve() -> Option<Self> {
        dirs::data_dir().map(|data| Self::under(&data.join(APP_IDENTIFIER)))
    }

    pub fn connection_file(&self) -> PathBuf {
        self.dir.join(ipc::CONNECTION_FILE)
    }

    pub fn seen_marker(&self) -> PathBuf {
        self.dir.join(ipc::SEEN_FILE)
    }
}

/// What the app knows about the extension (`extension_status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ExtensionStatus {
    /// No extension has ever completed a handshake with this app.
    NotInstalled,
    /// An extension connected before, none is connected now.
    Disconnected,
    Connected {
        ext_version: String,
    },
    /// The last extension that tried speaks an incompatible protocol;
    /// `update` says which side to update.
    Incompatible {
        ext_version: String,
        update: protocol::Update,
    },
}

/// Start the IPC server (startup, never fails): manages the [`ipc::Hub`]
/// `extension_status` reads. Without an app data dir the hub accepts no
/// one and the status stays `not_installed`.
pub fn init(app: &tauri::App) {
    let app_version = app.package_info().version.to_string();
    let launched = app.path().app_data_dir().ok().and_then(|app_data| {
        let paths = Paths::under(&app_data);
        // Keep Chrome's host manifest pointing at this executable.
        host_manifest::install_in_background(paths.clone());
        let account: ipc::AccountFn = Arc::new(move || active_account(&app_data));
        launch(paths, app_version.clone(), account).ok()
    });
    let hub = match launched {
        Some((hub, _server)) => hub,
        None => Arc::new(ipc::Hub::disabled(app_version)),
    };
    let handle = app.handle().clone();
    hub.on_event(Arc::new(move |event| {
        crate::browser::extension_event(&handle, event)
    }));
    app.manage(hub);
}

/// One launch of the IPC server: a NEW token (never the previous launch's),
/// a hub for it, and the listener that publishes it in `connection.json`.
pub fn launch(
    paths: Paths,
    app_version: String,
    account: ipc::AccountFn,
) -> std::io::Result<(Arc<ipc::Hub>, tauri::async_runtime::JoinHandle<()>)> {
    let hub = Arc::new(ipc::Hub::new(
        ipc::new_token()?,
        app_version,
        Some(paths.seen_marker()),
        account,
    ));
    let server = Arc::clone(&hub);
    let task = tauri::async_runtime::spawn(async move {
        if let Err(err) = ipc::listen(server, paths.dir).await {
            eprintln!("helmcode-desktop: native host IPC unavailable ({err})");
        }
    });
    Ok((hub, task))
}

/// The signed-in account `welcome` names: the active profile (realm) and
/// its email, only while signed in (same rule as `profiles_load`).
fn active_account(app_data: &Path) -> ipc::Account {
    let Ok(store) = crate::profile::load_or_seed(app_data) else {
        return ipc::Account::default();
    };
    account_of(crate::overview_with(&store, crate::key_status))
}

fn account_of(overview: crate::ProfileOverview) -> ipc::Account {
    match overview.active_user {
        Some(user) => ipc::Account {
            realm: overview.active_profile,
            label: user.email,
        },
        None => ipc::Account::default(),
    }
}

/// The extension's Chrome Web Store page, for the UI's install links.
#[tauri::command]
pub async fn extension_store_url() -> String {
    store_url()
}

/// The extension's state for the UI: `not_installed`, `disconnected`,
/// `connected{ext_version}` or `incompatible{ext_version, update}`.
#[tauri::command]
pub fn extension_status(hub: tauri::State<'_, Arc<ipc::Hub>>) -> ExtensionStatus {
    hub.status()
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::test_support::{handshake, published};
    use super::*;
    use serde_json::json;

    #[test]
    fn the_store_url_points_at_the_published_extension() {
        assert_eq!(
            store_url(),
            "https://chromewebstore.google.com/detail/hlekhjngblhcickdlaafkmmjjnljehde"
        );
    }

    #[test]
    fn the_identifier_matches_tauri_conf() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], APP_IDENTIFIER);
    }

    #[test]
    fn the_status_serializes_with_a_state_tag() {
        assert_eq!(
            serde_json::to_value(ExtensionStatus::NotInstalled).unwrap(),
            json!({"state": "not_installed"})
        );
        assert_eq!(
            serde_json::to_value(ExtensionStatus::Disconnected).unwrap(),
            json!({"state": "disconnected"})
        );
        assert_eq!(
            serde_json::to_value(ExtensionStatus::Connected {
                ext_version: "0.1.0".into()
            })
            .unwrap(),
            json!({"state": "connected", "ext_version": "0.1.0"})
        );
        assert_eq!(
            serde_json::to_value(ExtensionStatus::Incompatible {
                ext_version: "0.1.0".into(),
                update: protocol::Update::Extension
            })
            .unwrap(),
            json!({"state": "incompatible", "ext_version": "0.1.0", "update": "extension"})
        );
    }

    #[test]
    fn the_account_is_named_only_while_signed_in() {
        let overview = |active_user| crate::ProfileOverview {
            profiles: Vec::new(),
            active_profile: Some("helmcode".into()),
            active_user,
            relogin_pending: false,
        };
        assert_eq!(account_of(overview(None)), ipc::Account::default());
        let user = crate::ActiveUser {
            email: Some("member@example.com".into()),
            realm: "realm-folder".into(),
        };
        assert_eq!(
            account_of(overview(Some(user))),
            ipc::Account {
                realm: Some("helmcode".into()),
                label: Some("member@example.com".into())
            }
        );
    }

    #[test]
    fn extension_ids_are_valid_and_the_dev_id_is_debug_only() {
        for id in extension_ids(true) {
            assert_eq!(id.len(), 32);
            assert!(id.bytes().all(|c| (b'a'..=b'p').contains(&c)), "{id}");
        }
        assert_eq!(extension_ids(false), vec![STORE_EXTENSION_ID]);
        assert_eq!(
            extension_ids(true),
            vec![STORE_EXTENSION_ID, DEV_EXTENSION_ID]
        );
        assert!(
            allowed_origins()
                .iter()
                .all(|o| o.starts_with(ORIGIN_PREFIX) && o.ends_with('/') && !o.contains('*'))
        );
    }

    #[test]
    fn the_dir_is_native_host_under_the_app_data_dir() {
        let paths = Paths::resolve().expect("a data dir");
        assert_eq!(
            paths.dir,
            dirs::data_dir()
                .unwrap()
                .join("com.helmcode.nan.desktop")
                .join("native-host")
        );
    }

    #[test]
    fn paths_live_in_the_native_host_dir() {
        let paths = Paths::under(Path::new("/data/app"));
        assert_eq!(paths.dir, Path::new("/data/app/native-host"));
        assert_eq!(
            paths.connection_file(),
            Path::new("/data/app/native-host/connection.json")
        );
        assert_eq!(
            paths.seen_marker(),
            Path::new("/data/app/native-host/extension-seen")
        );
    }

    #[cfg(unix)]
    #[test]
    fn every_launch_publishes_a_new_token_and_the_previous_one_stops_working() {
        // A short base: the socket must fit in sun_path.
        let base = tempfile::Builder::new()
            .prefix("nh")
            .tempdir_in("/tmp")
            .unwrap();
        let paths = Paths::under(base.path());
        let account: ipc::AccountFn = Arc::new(ipc::Account::default);
        tauri::async_runtime::block_on(async {
            let (_, first_server) =
                launch(paths.clone(), "0.2.16".into(), Arc::clone(&account)).unwrap();
            let first = published(&paths.connection_file(), None).await;
            assert!(handshake(&first.endpoint, &first.token).await.is_some());
            // The app quits and starts again on the same data dir.
            first_server.abort();
            let _ = first_server.await;
            let (_, second_server) = launch(paths.clone(), "0.2.16".into(), account).unwrap();
            let second = published(&paths.connection_file(), Some(&first.token)).await;
            assert_ne!(second.token, first.token, "a new token per launch");
            // The previous launch's token gets no answer at all...
            assert_eq!(handshake(&second.endpoint, &first.token).await, None);
            // ...the new one completes the handshake.
            let welcome = handshake(&second.endpoint, &second.token).await.unwrap();
            assert_eq!(welcome["type"], "welcome");
            assert!(welcome.get("error").is_none(), "{welcome}");
            second_server.abort();
        });
    }
}
