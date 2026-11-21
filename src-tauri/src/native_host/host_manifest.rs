//! Chrome's native messaging host manifest (SPEC §4.1, D01): a JSON file
//! that names this executable as the host `com.helmcode.nan_desktop` and
//! lists the extension origins allowed to launch it.
//!
//! The app (re)writes it at every launch, in the background, so it always
//! points at the current executable (updates, moved bundles, AppImage):
//!
//! - macOS: `~/Library/Application Support/Google/Chrome/NativeMessagingHosts/`
//! - Linux: `$XDG_CONFIG_HOME/google-chrome/NativeMessagingHosts/`
//! - Windows: the file lives in the app's own `native-host` dir and
//!   `HKCU\Software\Google\Chrome\NativeMessagingHosts\<name>` points at it.
//!
//! Only when Chrome's user dir exists (macOS/Linux): the app never creates
//! a Chrome profile directory. Debug builds write nothing unless
//! `NAN_DESKTOP_INSTALL_NATIVE_HOST=1`, so tests and `tauri dev` never
//! touch the developer's real Chrome.
//!
//! Where things go is a pure function of the OS and injected roots
//! ([`target_for`], [`host_executable_from`]), and the Windows registry
//! sits behind [`Registry`], so every platform's paths and the full
//! install/uninstall cycle are tested on any OS. [`uninstall`] is the
//! exact inverse of the install (registry key, then file), idempotent; the
//! F6 uninstall path calls it, F1 ships it tested but uncalled.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Paths;

/// The native messaging host name the extension connects to.
pub const HOST_NAME: &str = "com.helmcode.nan_desktop";
/// Debug builds install the manifest only with this set to `1`.
pub const INSTALL_ENV: &str = "NAN_DESKTOP_INSTALL_NATIVE_HOST";

/// The manifest Chrome reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostManifest {
    pub name: String,
    pub description: String,
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub allowed_origins: Vec<String>,
}

impl HostManifest {
    pub fn new(exe: &Path, allowed_origins: Vec<String>) -> Self {
        Self {
            name: HOST_NAME.to_string(),
            description: "Helmcode Desktop browser extension bridge".to_string(),
            path: exe.to_string_lossy().into_owned(),
            kind: "stdio".to_string(),
            allowed_origins,
        }
    }
}

/// The manifest's file name (Chrome requires `<name>.json`).
pub fn file_name() -> String {
    format!("{HOST_NAME}.json")
}

/// The per-user registry key Chrome reads on Windows, in `reg.exe` form.
pub fn registry_key() -> String {
    format!(r"HKCU\Software\Google\Chrome\NativeMessagingHosts\{HOST_NAME}")
}

/// The platforms Chrome reads a host manifest on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

impl Os {
    /// This build's platform; `None` where Chrome has no host manifest.
    pub const CURRENT: Option<Os> = if cfg!(target_os = "macos") {
        Some(Os::Mac)
    } else if cfg!(target_os = "linux") {
        Some(Os::Linux)
    } else if cfg!(windows) {
        Some(Os::Windows)
    } else {
        None
    };
}

/// Where the manifest goes on one platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub manifest: PathBuf,
    /// Chrome's user dir, which must already exist (macOS/Linux).
    pub chrome_root: Option<PathBuf>,
    /// The key that points Chrome at `manifest` (Windows).
    pub registry_key: Option<String>,
}

/// Where the manifest goes on `os`, given the user's config dir
/// (`dirs::config_dir()`) and the app's native host dir ([`Paths::dir`]).
/// `None` when the platform needs a config dir and there is none.
pub fn target_for(os: Os, config_dir: Option<&Path>, native_host_dir: &Path) -> Option<Target> {
    let in_chrome = |root: PathBuf| Target {
        manifest: root.join("NativeMessagingHosts").join(file_name()),
        chrome_root: Some(root),
        registry_key: None,
    };
    match os {
        Os::Mac => Some(in_chrome(config_dir?.join("Google").join("Chrome"))),
        Os::Linux => Some(in_chrome(config_dir?.join("google-chrome"))),
        Os::Windows => Some(Target {
            manifest: native_host_dir.join(file_name()),
            chrome_root: None,
            registry_key: Some(registry_key()),
        }),
    }
}

/// The executable Chrome must launch: on Linux the AppImage itself when
/// running from one (`$APPIMAGE`; the running binary lives in a temporary
/// mount), else the current executable.
pub fn host_executable_from(
    os: Os,
    appimage: Option<OsString>,
    current_exe: Option<PathBuf>,
) -> Option<PathBuf> {
    match appimage.filter(|path| !path.is_empty()) {
        Some(appimage) if os == Os::Linux => Some(PathBuf::from(appimage)),
        _ => current_exe,
    }
}

/// The registry operations the Windows install and uninstall need.
pub trait Registry {
    /// Create `key` (if needed) with `value` as its default value.
    fn set_default(&mut self, key: &str, value: &Path) -> std::io::Result<()>;
    /// Delete `key`; `false` when there was none.
    fn delete(&mut self, key: &str) -> std::io::Result<bool>;
}

/// What an install did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    Written,
    /// Already identical (no write).
    Unchanged,
    /// No Chrome user dir: nothing written.
    ChromeNotFound,
    /// No manifest target on this platform, or no executable to point it
    /// at: nothing written.
    NotApplicable,
}

/// What an uninstall removed (`false`: it was already gone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uninstalled {
    pub manifest: bool,
    pub registry_key: bool,
}

/// Whether this build installs the manifest.
pub fn install_enabled(debug_build: bool, env: Option<&str>) -> bool {
    !debug_build || env == Some("1")
}

/// Write the manifest for `exe` at `manifest_path`, unless `chrome_root`
/// (when given) does not exist or the file is already identical.
pub fn install_at(
    manifest_path: &Path,
    chrome_root: Option<&Path>,
    exe: &Path,
    allowed_origins: Vec<String>,
) -> std::io::Result<Installed> {
    if chrome_root.is_some_and(|root| !root.is_dir()) {
        return Ok(Installed::ChromeNotFound);
    }
    let mut bytes = serde_json::to_vec_pretty(&HostManifest::new(exe, allowed_origins))
        .map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    if std::fs::read(manifest_path).is_ok_and(|current| current == bytes) {
        return Ok(Installed::Unchanged);
    }
    crate::skills::write_atomic(manifest_path, &bytes)?;
    Ok(Installed::Written)
}

/// The full install at `target`: the manifest file, then (Windows) the
/// registry key pointing at it, set on every launch in case it was removed.
pub fn install_with(
    target: &Target,
    exe: &Path,
    allowed_origins: Vec<String>,
    registry: &mut dyn Registry,
) -> std::io::Result<Installed> {
    let installed = install_at(
        &target.manifest,
        target.chrome_root.as_deref(),
        exe,
        allowed_origins,
    )?;
    if installed != Installed::ChromeNotFound
        && let Some(key) = &target.registry_key
    {
        registry.set_default(key, &target.manifest)?;
    }
    Ok(installed)
}

/// The exact inverse of [`install_with`]: the registry key first (Chrome
/// stops looking for the host), then the file. Idempotent.
pub fn uninstall_with(
    target: &Target,
    registry: &mut dyn Registry,
) -> std::io::Result<Uninstalled> {
    let registry_key = match &target.registry_key {
        Some(key) => registry.delete(key)?,
        None => false,
    };
    let manifest = match std::fs::remove_file(&target.manifest) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return Err(err),
    };
    Ok(Uninstalled {
        manifest,
        registry_key,
    })
}

/// `reg add` arguments: `key`'s default value is `value`.
#[cfg(any(windows, test))]
fn reg_add_args(key: &str, value: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "add".into(),
        key.into(),
        "/ve".into(),
        "/t".into(),
        "REG_SZ".into(),
        "/d".into(),
    ];
    args.push(value.as_os_str().to_owned());
    args.push("/f".into());
    args
}

/// `reg query` arguments: succeeds only when `key` exists.
#[cfg(any(windows, test))]
fn reg_query_args(key: &str) -> Vec<OsString> {
    vec!["query".into(), key.into()]
}

/// `reg delete` arguments: the key and its values, without a prompt.
#[cfg(any(windows, test))]
fn reg_delete_args(key: &str) -> Vec<OsString> {
    vec!["delete".into(), key.into(), "/f".into()]
}

/// The real registry: `reg.exe` on Windows. Elsewhere no target has a
/// registry key, so it is never asked to do anything.
struct SystemRegistry;

#[cfg(windows)]
fn reg(args: Vec<OsString>) -> std::io::Result<bool> {
    let status = crate::process::hidden_command("reg")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    Ok(status.success())
}

#[cfg(windows)]
impl Registry for SystemRegistry {
    fn set_default(&mut self, key: &str, value: &Path) -> std::io::Result<()> {
        if reg(reg_add_args(key, value))? {
            Ok(())
        } else {
            Err(std::io::Error::other("reg add failed"))
        }
    }

    fn delete(&mut self, key: &str) -> std::io::Result<bool> {
        // `reg delete` fails the same way for "absent" and "denied":
        // query first so a missing key is success, not an error.
        if !reg(reg_query_args(key))? {
            return Ok(false);
        }
        if reg(reg_delete_args(key))? {
            Ok(true)
        } else {
            Err(std::io::Error::other("reg delete failed"))
        }
    }
}

#[cfg(not(windows))]
impl Registry for SystemRegistry {
    fn set_default(&mut self, _key: &str, _value: &Path) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    fn delete(&mut self, _key: &str) -> std::io::Result<bool> {
        Ok(false)
    }
}

/// This machine's target and executable.
fn current(paths: &Paths) -> Option<(Os, Target)> {
    let os = Os::CURRENT?;
    let config_dir = dirs::config_dir();
    Some((os, target_for(os, config_dir.as_deref(), &paths.dir)?))
}

fn install(paths: &Paths) -> std::io::Result<Installed> {
    let current = current(paths);
    let exe = current.as_ref().and_then(|(os, _)| {
        host_executable_from(
            *os,
            std::env::var_os("APPIMAGE"),
            std::env::current_exe().ok(),
        )
    });
    install_resolved(current.map(|(_, target)| target), exe, &mut SystemRegistry)
}

/// [`install_with`] when there is a target and an executable, else
/// [`Installed::NotApplicable`].
fn install_resolved(
    target: Option<Target>,
    exe: Option<PathBuf>,
    registry: &mut dyn Registry,
) -> std::io::Result<Installed> {
    match (target, exe) {
        (Some(target), Some(exe)) => {
            install_with(&target, &exe, super::allowed_origins(), registry)
        }
        _ => Ok(Installed::NotApplicable),
    }
}

/// Remove everything [`install_in_background`] created on this machine.
// Not even tests call it: it would remove the developer's real manifest.
#[expect(dead_code, reason = "called by the F6 uninstall path")]
pub fn uninstall(paths: &Paths) -> std::io::Result<Uninstalled> {
    match current(paths) {
        Some((_, target)) => uninstall_with(&target, &mut SystemRegistry),
        None => Ok(Uninstalled {
            manifest: false,
            registry_key: false,
        }),
    }
}

/// Keep the manifest current, on a background thread (startup never
/// waits or fails on it).
pub fn install_in_background(paths: Paths) {
    let env = std::env::var(INSTALL_ENV).ok();
    if !install_enabled(cfg!(debug_assertions), env.as_deref()) {
        return;
    }
    std::thread::spawn(move || {
        if let Err(err) = install(&paths) {
            eprintln!("helmcode-desktop: native host manifest not installed ({err})");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn origins() -> Vec<String> {
        vec![format!("chrome-extension://{}/", "a".repeat(32))]
    }

    /// An in-memory registry that records every call.
    #[derive(Default)]
    struct FakeRegistry {
        keys: HashMap<String, PathBuf>,
        calls: usize,
        fail: bool,
    }

    impl Registry for FakeRegistry {
        fn set_default(&mut self, key: &str, value: &Path) -> std::io::Result<()> {
            self.calls += 1;
            if self.fail {
                return Err(std::io::Error::other("denied"));
            }
            self.keys.insert(key.to_string(), value.to_path_buf());
            Ok(())
        }

        fn delete(&mut self, key: &str) -> std::io::Result<bool> {
            self.calls += 1;
            if self.fail {
                return Err(std::io::Error::other("denied"));
            }
            Ok(self.keys.remove(key).is_some())
        }
    }

    const KEY: &str = r"HKCU\Software\Google\Chrome\NativeMessagingHosts\com.helmcode.nan_desktop";

    #[test]
    fn the_manifest_has_chromes_shape() {
        let manifest = HostManifest::new(Path::new("/Apps/Helmcode/nan-desktop"), origins());
        assert_eq!(
            serde_json::to_value(&manifest).unwrap(),
            json!({
                "name": "com.helmcode.nan_desktop",
                "description": "Helmcode Desktop browser extension bridge",
                "path": "/Apps/Helmcode/nan-desktop",
                "type": "stdio",
                "allowed_origins": [format!("chrome-extension://{}/", "a".repeat(32))]
            })
        );
        // Chrome: lowercase alphanumerics, `_` and `.`; file `<name>.json`.
        assert!(
            HOST_NAME
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'.')
        );
        assert_eq!(file_name(), "com.helmcode.nan_desktop.json");
        assert_eq!(registry_key(), KEY);
    }

    #[test]
    fn each_platform_puts_the_manifest_where_chrome_reads_it() {
        let own = Path::new("/data/com.helmcode.nan.desktop/native-host");
        let mac = target_for(
            Os::Mac,
            Some(Path::new("/Users/u/Library/Application Support")),
            own,
        );
        assert_eq!(
            mac,
            Some(Target {
                manifest: PathBuf::from(
                    "/Users/u/Library/Application Support/Google/Chrome/NativeMessagingHosts/com.helmcode.nan_desktop.json"
                ),
                chrome_root: Some(PathBuf::from(
                    "/Users/u/Library/Application Support/Google/Chrome"
                )),
                registry_key: None,
            })
        );
        let linux = target_for(Os::Linux, Some(Path::new("/home/u/.config")), own);
        assert_eq!(
            linux,
            Some(Target {
                manifest: PathBuf::from(
                    "/home/u/.config/google-chrome/NativeMessagingHosts/com.helmcode.nan_desktop.json"
                ),
                chrome_root: Some(PathBuf::from("/home/u/.config/google-chrome")),
                registry_key: None,
            })
        );
        // Windows: the app's own dir, whatever the config dir; Chrome finds
        // it through the registry, so there is no Chrome dir precondition.
        for config in [None, Some(Path::new("/roaming"))] {
            assert_eq!(
                target_for(Os::Windows, config, own),
                Some(Target {
                    manifest: own.join("com.helmcode.nan_desktop.json"),
                    chrome_root: None,
                    registry_key: Some(KEY.to_string()),
                })
            );
        }
        // macOS and Linux need a config dir.
        assert_eq!(target_for(Os::Mac, None, own), None);
        assert_eq!(target_for(Os::Linux, None, own), None);
    }

    #[test]
    fn the_appimage_is_the_host_on_linux_only() {
        let exe = || Some(PathBuf::from("/tmp/.mount_nanXYZ/usr/bin/nan-desktop"));
        let appimage = || Some(OsString::from("/home/u/Apps/Helmcode.AppImage"));
        assert_eq!(
            host_executable_from(Os::Linux, appimage(), exe()),
            Some(PathBuf::from("/home/u/Apps/Helmcode.AppImage"))
        );
        // Even when the running binary is unknown.
        assert_eq!(
            host_executable_from(Os::Linux, appimage(), None),
            Some(PathBuf::from("/home/u/Apps/Helmcode.AppImage"))
        );
        // Not an AppImage (deb/rpm), or an empty variable: the binary.
        assert_eq!(host_executable_from(Os::Linux, None, exe()), exe());
        assert_eq!(
            host_executable_from(Os::Linux, Some(OsString::new()), exe()),
            exe()
        );
        // `$APPIMAGE` means nothing elsewhere.
        assert_eq!(host_executable_from(Os::Mac, appimage(), exe()), exe());
        assert_eq!(host_executable_from(Os::Windows, appimage(), exe()), exe());
        assert_eq!(host_executable_from(Os::Mac, None, None), None);
    }

    #[test]
    fn install_is_idempotent_and_follows_the_executable() {
        let chrome = tempfile::tempdir().unwrap();
        let manifest = chrome.path().join("NativeMessagingHosts").join(file_name());
        let old = Path::new("/old/nan-desktop");
        let new = Path::new("/new/nan-desktop");
        let root = Some(chrome.path());
        assert_eq!(
            install_at(&manifest, root, old, origins()).unwrap(),
            Installed::Written
        );
        assert_eq!(
            install_at(&manifest, root, old, origins()).unwrap(),
            Installed::Unchanged
        );
        assert_eq!(
            install_at(&manifest, root, new, origins()).unwrap(),
            Installed::Written
        );
        let written: HostManifest =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(written, HostManifest::new(new, origins()));
    }

    #[test]
    fn without_a_target_or_an_executable_the_install_is_not_applicable() {
        let config = tempfile::tempdir().unwrap();
        let target = target_for(Os::Linux, Some(config.path()), Path::new("/unused")).unwrap();
        let mut registry = FakeRegistry::default();
        assert_eq!(
            install_resolved(None, Some(PathBuf::from("/x")), &mut registry).unwrap(),
            Installed::NotApplicable
        );
        assert_eq!(
            install_resolved(Some(target), None, &mut registry).unwrap(),
            Installed::NotApplicable
        );
        assert_eq!(registry.calls, 0);
        assert!(std::fs::read_dir(config.path()).unwrap().next().is_none());
    }

    #[test]
    fn nothing_is_written_without_a_chrome_user_dir() {
        let config = tempfile::tempdir().unwrap();
        let target = target_for(Os::Linux, Some(config.path()), Path::new("/unused")).unwrap();
        let mut registry = FakeRegistry::default();
        assert_eq!(
            install_with(&target, Path::new("/x"), origins(), &mut registry).unwrap(),
            Installed::ChromeNotFound
        );
        assert!(!config.path().join("google-chrome").exists());
        assert_eq!(registry.calls, 0);
    }

    #[test]
    fn unix_install_and_uninstall_touch_only_the_file() {
        let config = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(config.path().join("Google").join("Chrome")).unwrap();
        let target = target_for(Os::Mac, Some(config.path()), Path::new("/unused")).unwrap();
        let mut registry = FakeRegistry::default();
        assert_eq!(
            install_with(&target, Path::new("/x"), origins(), &mut registry).unwrap(),
            Installed::Written
        );
        assert!(target.manifest.is_file());
        assert_eq!(
            uninstall_with(&target, &mut registry).unwrap(),
            Uninstalled {
                manifest: true,
                registry_key: false
            }
        );
        assert!(!target.manifest.exists());
        // Chrome's own dir stays.
        assert!(target.chrome_root.as_deref().unwrap().is_dir());
        assert_eq!(registry.calls, 0);
    }

    #[test]
    fn windows_install_points_the_registry_at_the_manifest() {
        let own = tempfile::tempdir().unwrap();
        let target = target_for(Os::Windows, None, own.path()).unwrap();
        let mut registry = FakeRegistry::default();
        assert_eq!(
            install_with(&target, Path::new(r"C:\nan.exe"), origins(), &mut registry).unwrap(),
            Installed::Written
        );
        assert!(target.manifest.is_file());
        assert_eq!(registry.keys.get(KEY), Some(&target.manifest));
        // A later launch with an identical file still restores the key.
        registry.keys.clear();
        assert_eq!(
            install_with(&target, Path::new(r"C:\nan.exe"), origins(), &mut registry).unwrap(),
            Installed::Unchanged
        );
        assert_eq!(registry.keys.get(KEY), Some(&target.manifest));
    }

    #[test]
    fn windows_uninstall_removes_the_key_and_the_file_once() {
        let own = tempfile::tempdir().unwrap();
        let target = target_for(Os::Windows, None, own.path()).unwrap();
        let mut registry = FakeRegistry::default();
        install_with(&target, Path::new(r"C:\nan.exe"), origins(), &mut registry).unwrap();
        assert_eq!(
            uninstall_with(&target, &mut registry).unwrap(),
            Uninstalled {
                manifest: true,
                registry_key: true
            }
        );
        assert!(registry.keys.is_empty());
        assert!(!target.manifest.exists());
        // Idempotent: nothing left, nothing fails.
        assert_eq!(
            uninstall_with(&target, &mut registry).unwrap(),
            Uninstalled {
                manifest: false,
                registry_key: false
            }
        );
        // Each half also goes alone (half-installed or half-removed state).
        registry
            .keys
            .insert(KEY.to_string(), target.manifest.clone());
        assert_eq!(
            uninstall_with(&target, &mut registry).unwrap(),
            Uninstalled {
                manifest: false,
                registry_key: true
            }
        );
    }

    #[test]
    fn a_registry_failure_is_reported_and_keeps_the_file_on_uninstall() {
        let own = tempfile::tempdir().unwrap();
        let target = target_for(Os::Windows, None, own.path()).unwrap();
        let mut registry = FakeRegistry {
            fail: true,
            ..FakeRegistry::default()
        };
        assert!(install_with(&target, Path::new(r"C:\nan.exe"), origins(), &mut registry).is_err());
        // The key may still point at the file: never remove it first.
        assert!(uninstall_with(&target, &mut registry).is_err());
        assert!(target.manifest.is_file());
    }

    #[test]
    fn debug_builds_install_only_on_request() {
        assert!(install_enabled(false, None));
        assert!(install_enabled(false, Some("0")));
        assert!(!install_enabled(true, None));
        assert!(!install_enabled(true, Some("0")));
        assert!(!install_enabled(true, Some("true")));
        assert!(install_enabled(true, Some("1")));
    }

    #[test]
    fn the_reg_commands_are_exact() {
        let strings = |args: Vec<OsString>| -> Vec<String> {
            args.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let manifest = Path::new(r"C:\Users\u\AppData\Roaming\x\m.json");
        assert_eq!(
            strings(reg_add_args(KEY, manifest)),
            [
                "add",
                KEY,
                "/ve",
                "/t",
                "REG_SZ",
                "/d",
                r"C:\Users\u\AppData\Roaming\x\m.json",
                "/f"
            ]
        );
        assert_eq!(strings(reg_query_args(KEY)), ["query", KEY]);
        assert_eq!(strings(reg_delete_args(KEY)), ["delete", KEY, "/f"]);
    }
}
