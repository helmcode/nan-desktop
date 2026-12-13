//! Saving an embedded file is an explicit user action. The WebView never
//! downloads directly. Only the main renderer can request this dialog and
//! only a current website or HTML document can supply the bytes.

use std::{fs::File, io::Write, path::PathBuf, sync::Mutex};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::{artifacts::sanitize_filename, site_preview::SiteRegistry};

const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_ENCODED: usize = MAX_BYTES.div_ceil(3) * 4;
static DIALOG: Mutex<()> = Mutex::new(());

// Keep only a plain suggestion, without path components, hidden leading
// dots, format controls, NTFS stream syntax or Windows device names.
fn suggested_name(raw: &str) -> String {
    let clean: String = sanitize_filename(raw)
        .chars()
        .filter(|c| c.is_alphanumeric() || " ._()-".contains(*c))
        .collect();
    let name = clean.trim_matches([' ', '.']);
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    if name.is_empty()
        || matches!(stem.as_str(), "CON" | "NUL" | "AUX" | "PRN")
        || port.is_some_and(|s| s.chars().count() == 1 && s.chars().all(char::is_numeric))
    {
        return "download.bin".into();
    }
    name.to_owned()
}

fn save(
    pages: &SiteRegistry,
    gate: &Mutex<()>,
    url: &str,
    name: &str,
    encoded: &str,
    pick: impl FnOnce(String) -> Result<Option<PathBuf>, String>,
) -> Result<bool, String> {
    let _guard = gate.try_lock().map_err(|_| "busy")?;
    if !pages.allows_download(url) || encoded.is_empty() || encoded.len() > MAX_ENCODED {
        return Err("invalid".into());
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| "invalid")?;
    if bytes.len() > MAX_BYTES {
        return Err("invalid".into());
    }
    let Some(path) = pick(suggested_name(name))? else {
        return Ok(false);
    };
    // A profile switch or closing the document can revoke the URL while
    // the dialog is open. Do not retain a registry lock across the dialog.
    if !pages.allows_download(url) {
        return Err("invalid".into());
    }
    let mut file = File::create_new(path).map_err(|err| match err.kind() {
        std::io::ErrorKind::AlreadyExists => "exists",
        _ => "failed",
    })?;
    file.write_all(&bytes).map_err(|_| "failed")?;
    Ok(true)
}

#[tauri::command]
pub async fn site_download_save(
    app: AppHandle,
    site_url: String,
    name: String,
    bytes_b64: String,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let pages = app.state::<SiteRegistry>();
        save(
            &pages,
            &DIALOG,
            &site_url,
            &name,
            &bytes_b64,
            |suggestion| {
                app.dialog()
                    .file()
                    .set_file_name(suggestion)
                    .blocking_save_file()
                    .map(|file| file.into_path().map_err(|_| "failed".to_owned()))
                    .transpose()
            },
        )
    })
    .await
    .map_err(|_| "failed")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site_preview::site_url;

    #[test]
    fn only_a_registered_web_page_can_request_a_save() {
        let pages = SiteRegistry::default();
        let gate = Mutex::new(());
        for url in [
            site_url(&pages.register_video(vec![])),
            site_url(&pages.register_probe(vec![])),
            site_url("00000000000000000000000000000000"),
            "https://example.com".into(),
        ] {
            assert!(
                save(&pages, &gate, &url, "a.zip", "YQ==", |_| panic!(
                    "unexpected dialog"
                ))
                .is_err()
            );
        }
        let url = site_url(&pages.register_document(vec![]));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.zip");
        let revoked = save(&pages, &gate, &url, "a.zip", "YQ==", |_| {
            pages.clear();
            Ok(Some(dest.clone()))
        });
        assert!(revoked.is_err());
        assert!(!dest.exists());
    }

    #[test]
    fn confirmation_writes_exact_bytes_once_without_disclosing_a_path() {
        let pages = SiteRegistry::default();
        let url = site_url(&pages.register(vec![]));
        let gate = Mutex::new(());
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("chosen.zip");
        let ok = save(&pages, &gate, &url, "../kit.zip", "UEsDBA==", |name| {
            assert_eq!(name, "kit.zip");
            Ok(Some(dest.clone()))
        });
        assert_eq!(ok, Ok(true));
        let collision = save(&pages, &gate, &url, "kit.zip", "YQ==", |_| {
            Ok(Some(dest.clone()))
        });
        assert_eq!(collision, Err("exists".into()));
        assert_eq!(std::fs::read(dest).unwrap(), b"PK\x03\x04");
    }

    #[test]
    fn cancel_dismisses_one_dialog_and_releases_the_gate() {
        let pages = SiteRegistry::default();
        let url = site_url(&pages.register(vec![]));
        let gate = Mutex::new(());
        let result = save(&pages, &gate, &url, "kit.zip", "YQ==", |_| {
            assert!(
                save(&pages, &gate, &url, "b.zip", "YQ==", |_| panic!(
                    "second dialog"
                ))
                .is_err()
            );
            Ok(None)
        });
        assert_eq!(result, Ok(false));
        assert!(gate.try_lock().is_ok());
    }

    #[test]
    fn reject_invalid_or_oversized_content_before_the_dialog() {
        let pages = SiteRegistry::default();
        let url = site_url(&pages.register(vec![]));
        let gate = Mutex::new(());
        let reject = |bad: &str| {
            let result = save(&pages, &gate, &url, "a.zip", bad, |_| {
                panic!("unexpected dialog")
            });
            assert_eq!(result, Err("invalid".into()));
        };
        for bad in ["", "!!!", "data:text/plain;base64,YQ=="] {
            reject(bad);
        }
        // The largest permitted encoded length can have one excess
        // decoded byte when the final quartet contains no padding.
        let mut encoded = "A".repeat(MAX_ENCODED + 4);
        reject(&encoded);
        encoded.truncate(MAX_ENCODED);
        reject(&encoded);
        encoded.pop();
        encoded.push('=');
        assert_eq!(
            save(&pages, &gate, &url, "a.zip", &encoded, |_| Ok(None)),
            Ok(false)
        );
    }

    #[test]
    fn suggested_names_are_plain_portable_filenames() {
        assert_eq!(
            suggested_name(r"C:\temp\fotos verano.zip"),
            "fotos verano.zip"
        );
        assert_eq!(suggested_name("a/kit<:>\u{202e}?*|.zip. "), "kit.zip");
        assert_eq!(suggested_name("gráficos.zip"), "gráficos.zip");
        for bad in [
            "..",
            "/",
            "con",
            "com1.pdf",
            "LPT¹.txt",
            "aux .zip",
            "NUL.txt",
            "",
        ] {
            assert_eq!(suggested_name(bad), "download.bin");
        }
        assert!(suggested_name(&"á".repeat(220)).len() <= crate::artifacts::MAX_FILENAME_BYTES);
    }
}
