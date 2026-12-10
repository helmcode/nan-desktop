//! `connectors.json` in the active realm folder.

use std::path::{Path, PathBuf};

use super::model::ConnectorsFile;

const FILE_NAME: &str = "connectors.json";
/// Where an unreadable file is moved so the user starts clean without
/// losing it.
const CORRUPT_NAME: &str = "connectors.corrupt.json";

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// The realm's connectors. A missing file is an empty list; a corrupt one is
/// set aside as `connectors.corrupt.json`.
pub fn load(dir: &Path) -> ConnectorsFile {
    let path = path(dir);
    let Ok(bytes) = std::fs::read(&path) else {
        return ConnectorsFile::default();
    };
    match serde_json::from_slice(&bytes) {
        Ok(file) => file,
        Err(_) => {
            let _ = std::fs::rename(&path, dir.join(CORRUPT_NAME));
            ConnectorsFile::default()
        }
    }
}

/// Write the realm's connectors atomically.
pub fn save(dir: &Path, file: &ConnectorsFile) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(file).map_err(|e| e.to_string())?;
    crate::skills::write_atomic(&path(dir), &bytes)
        .map_err(|e| format!("Could not save the connectors: {e}"))
}

/// A fresh connector id.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::model::{ConnectorDef, ConnectorPrefs};

    fn sample() -> ConnectorsFile {
        let mut file = ConnectorsFile::default();
        file.connectors.push(ConnectorDef {
            id: "a".into(),
            name: "Docs".into(),
            url: "https://x.test/mcp".into(),
            origin: Default::default(),
            auth: Default::default(),
            header_names: Vec::new(),
            oauth: Default::default(),
        });
        file.prefs.insert(
            "a".into(),
            ConnectorPrefs {
                enabled: true,
                ..ConnectorPrefs::default()
            },
        );
        file
    }

    #[test]
    fn a_missing_file_is_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), ConnectorsFile::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &sample()).unwrap();
        assert_eq!(load(dir.path()), sample());
    }

    #[test]
    fn a_corrupt_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), b"{not json").unwrap();
        assert_eq!(load(dir.path()), ConnectorsFile::default());
        assert!(dir.path().join(CORRUPT_NAME).exists());
        assert!(!dir.path().join(FILE_NAME).exists());
    }

    #[test]
    fn saving_an_old_file_drops_its_modes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE_NAME),
            r#"{"connectors":[],"prefs":{},"default_mode":"allow"}"#,
        )
        .unwrap();
        let file = load(dir.path());
        save(dir.path(), &file).unwrap();
        let written = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert!(!written.contains("default_mode"));
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(new_id(), new_id());
        assert_eq!(new_id().len(), 32);
    }
}
