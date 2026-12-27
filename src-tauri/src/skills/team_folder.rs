//! The cached bundle of a team skill in use, as a folder:
//! `skills-cache/<profile>/<id>/<sha>/`, one file per bundle path. A folder
//! is checked with the layout rules before it is written, built whole in a
//! staging folder and renamed into place, and checked against its hash on
//! every read. A bundle cached as a single record (`<id>/<sha>.json`) still
//! reads, and [`upgrade`] rewrites it as a folder.

use std::path::Path;

use serde::Deserialize;

use super::store::{self, Quarantine};
use super::team::TeamError;
use super::{WireFile, bundle_sha, canonical_order, layout, wire_to_bundle};

/// The most bytes a single-file record may take: a whole bundle at the
/// layout's size cap.
pub const MAX_RECORD_BYTES: usize = layout::MAX_SKILL_BYTES;

/// How a single-file record is named in a read error.
const SINGLE_RECORD: &str = "record.json";

/// Whether `sha` is a bundle hash (64 lowercase hex chars). The hash names
/// a folder, so nothing else ever passes.
pub fn is_sha(sha: &str) -> bool {
    sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Place `files` as `skill_dir/<sha>/` and remove every other entry of
/// `skill_dir` (older versions, single-file records, staging folders). A
/// folder that already holds the bundle `sha` is kept as it is. Every file
/// is written mode 0644 with the quarantine attribute: a team bundle comes
/// from someone else.
pub fn write(skill_dir: &Path, sha: &str, files: &[WireFile]) -> Result<(), TeamError> {
    if !is_sha(sha) || bundle_sha(files) != sha {
        return Err(TeamError::Io);
    }
    let bundle = wire_to_bundle(files);
    layout::check_files(&bundle).map_err(|reason| TeamError::Bundle { reason })?;
    if read(skill_dir, sha).is_err() {
        std::fs::create_dir_all(skill_dir).map_err(|_| TeamError::Io)?;
        let staging = skill_dir.join(format!(".{sha}.{}.tmp", uuid::Uuid::new_v4().simple()));
        let placed = store::write_tree(&staging, &bundle, Quarantine::All)
            .map_err(|_| TeamError::Io)
            .and_then(|()| place(skill_dir, sha, &staging));
        if placed.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        placed?;
    }
    prune(skill_dir, sha);
    Ok(())
}

/// Rename the built folder `staging` to `skill_dir/<sha>`. Whatever is
/// already there (a folder that no longer reads as the bundle) is renamed
/// aside first, put back when the rename in fails, and removed once the
/// new folder is in place.
fn place(skill_dir: &Path, sha: &str, staging: &Path) -> Result<(), TeamError> {
    let target = skill_dir.join(sha);
    let aside = std::fs::symlink_metadata(&target)
        .is_ok()
        .then(|| skill_dir.join(format!(".{sha}.{}.old", uuid::Uuid::new_v4().simple())));
    if let Some(aside) = &aside {
        std::fs::rename(&target, aside).map_err(|_| TeamError::Io)?;
    }
    if std::fs::rename(staging, &target).is_err() {
        if let Some(aside) = &aside {
            let _ = std::fs::rename(aside, &target);
        }
        return Err(TeamError::Io);
    }
    if let Some(aside) = &aside {
        remove_entry(aside);
    }
    Ok(())
}

/// The files of the folder `skill_dir/<sha>/`, in canonical order. `NotFound`
/// when it is missing, holds anything but plain UTF-8 files within the
/// layout caps, or is not the bundle `sha`.
pub fn read(skill_dir: &Path, sha: &str) -> Result<Vec<WireFile>, TeamError> {
    if !is_sha(sha) {
        return Err(TeamError::NotFound);
    }
    let mut files = Vec::new();
    let mut total = 0usize;
    collect(&skill_dir.join(sha), "", 0, &mut files, &mut total)?;
    canonical_order(&mut files);
    if bundle_sha(&files) != sha {
        return Err(TeamError::NotFound);
    }
    Ok(files)
}

/// The files of a bundle cached as a single record `skill_dir/<sha>.json`
/// (`{..., files}`), when the record holds the bundle `sha`. A record over
/// [`MAX_RECORD_BYTES`] is not read.
pub fn read_record(skill_dir: &Path, sha: &str) -> Result<Vec<WireFile>, TeamError> {
    #[derive(Deserialize)]
    struct Record {
        files: Vec<WireFile>,
    }
    if !is_sha(sha) {
        return Err(TeamError::NotFound);
    }
    let file = std::fs::File::open(skill_dir.join(format!("{sha}.json")))
        .map_err(|_| TeamError::NotFound)?;
    let raw = store::read_capped(file, MAX_RECORD_BYTES, SINGLE_RECORD)
        .map_err(|_| TeamError::NotFound)?;
    let mut record: Record = serde_json::from_slice(&raw).map_err(|_| TeamError::NotFound)?;
    canonical_order(&mut record.files);
    if bundle_sha(&record.files) != sha {
        return Err(TeamError::NotFound);
    }
    Ok(record.files)
}

/// The cached bundle `sha`: its folder, else its single-file record.
pub fn load(skill_dir: &Path, sha: &str) -> Result<Vec<WireFile>, TeamError> {
    read(skill_dir, sha).or_else(|_| read_record(skill_dir, sha))
}

/// Rewrite the single-file record of the bundle `sha` as its folder. A
/// record that cannot be rewritten stays where it is and keeps reading.
pub fn upgrade(skill_dir: &Path, sha: &str) {
    if !is_sha(sha) || skill_dir.join(sha).is_dir() {
        return;
    }
    if let Ok(files) = read_record(skill_dir, sha) {
        let _ = write(skill_dir, sha, &files);
    }
}

fn collect(
    dir: &Path,
    prefix: &str,
    depth: usize,
    files: &mut Vec<WireFile>,
    total: &mut usize,
) -> Result<(), TeamError> {
    if depth >= layout::MAX_SEGMENTS {
        return Err(TeamError::NotFound);
    }
    let entries = std::fs::read_dir(dir).map_err(|_| TeamError::NotFound)?;
    for entry in entries {
        let entry = entry.map_err(|_| TeamError::NotFound)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| TeamError::NotFound)?;
        if layout::is_junk(&name) {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry.file_type().map_err(|_| TeamError::NotFound)?;
        if kind.is_dir() {
            collect(&entry.path(), &rel, depth + 1, files, total)?;
        } else if kind.is_file() {
            let len = entry.metadata().map_err(|_| TeamError::NotFound)?.len();
            *total = total.saturating_add(usize::try_from(len).unwrap_or(usize::MAX));
            if files.len() >= layout::MAX_FILES || *total > layout::MAX_SKILL_BYTES {
                return Err(TeamError::NotFound);
            }
            let bytes = std::fs::read(entry.path()).map_err(|_| TeamError::NotFound)?;
            let content = String::from_utf8(bytes).map_err(|_| TeamError::NotFound)?;
            files.push(WireFile { path: rel, content });
        } else {
            return Err(TeamError::NotFound);
        }
    }
    Ok(())
}

fn prune(skill_dir: &Path, sha: &str) {
    let Ok(entries) = std::fs::read_dir(skill_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str() == Some(sha) {
            continue;
        }
        remove_entry(&entry.path());
    }
}

/// Remove a folder with everything in it, or a single file or link.
fn remove_entry(path: &Path) {
    let folder = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    let _ = if folder {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn files(body: &str) -> Vec<WireFile> {
        vec![
            WireFile {
                path: super::super::SKILL_MD.into(),
                content: super::super::skill_md("weekly", "Weekly report", body),
            },
            WireFile {
                path: "references/a.md".into(),
                content: "A".into(),
            },
        ]
    }

    #[test]
    fn a_bundle_round_trips_as_a_folder_and_replaces_the_older_version() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let old = files("v1");
        let old_sha = bundle_sha(&old);
        write(&skill_dir, &old_sha, &old).unwrap();
        assert!(skill_dir.join(&old_sha).join("SKILL.md").is_file());
        assert!(skill_dir.join(&old_sha).join("references/a.md").is_file());
        assert_eq!(read(&skill_dir, &old_sha).unwrap(), old);

        let new = files("v2");
        let new_sha = bundle_sha(&new);
        write(&skill_dir, &new_sha, &new).unwrap();
        assert_eq!(read(&skill_dir, &new_sha).unwrap(), new);
        assert!(!skill_dir.join(&old_sha).exists());
        let names: Vec<String> = std::fs::read_dir(&skill_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec![new_sha]);
    }

    #[test]
    fn every_file_is_written_0644_and_quarantined() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let bundle = files("v1");
        let sha = bundle_sha(&bundle);
        write(&skill_dir, &sha, &bundle).unwrap();
        for file in &bundle {
            let path = skill_dir.join(&sha).join(&file.path);
            assert!(path.is_file(), "{}", file.path);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o644, "{}", file.path);
            }
            #[cfg(target_os = "macos")]
            assert!(store::is_quarantined(&path), "{}", file.path);
        }
    }

    #[test]
    fn a_damaged_folder_or_file_in_place_is_replaced_and_leaves_nothing_aside() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let bundle = files("v1");
        let sha = bundle_sha(&bundle);
        write(&skill_dir, &sha, &bundle).unwrap();
        std::fs::write(skill_dir.join(&sha).join("SKILL.md"), "damaged").unwrap();
        write(&skill_dir, &sha, &bundle).unwrap();
        assert_eq!(read(&skill_dir, &sha).unwrap(), bundle);

        std::fs::remove_dir_all(skill_dir.join(&sha)).unwrap();
        std::fs::write(skill_dir.join(&sha), "not a folder").unwrap();
        write(&skill_dir, &sha, &bundle).unwrap();
        assert_eq!(read(&skill_dir, &sha).unwrap(), bundle);
        let names: Vec<String> = std::fs::read_dir(&skill_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec![sha]);
    }

    #[test]
    fn a_single_file_record_over_the_cap_does_not_read() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let bundle = files("v1");
        let sha = bundle_sha(&bundle);
        std::fs::create_dir_all(&skill_dir).unwrap();
        let record = serde_json::json!({ "pad": "x".repeat(MAX_RECORD_BYTES), "files": bundle });
        std::fs::write(skill_dir.join(format!("{sha}.json")), record.to_string()).unwrap();
        assert_eq!(read_record(&skill_dir, &sha), Err(TeamError::NotFound));
    }

    #[test]
    fn a_changed_or_extra_file_no_longer_reads() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let bundle = files("v1");
        let sha = bundle_sha(&bundle);
        write(&skill_dir, &sha, &bundle).unwrap();
        std::fs::write(skill_dir.join(&sha).join("references/a.md"), "changed").unwrap();
        assert_eq!(read(&skill_dir, &sha), Err(TeamError::NotFound));
        write(&skill_dir, &sha, &bundle).unwrap();
        assert!(read(&skill_dir, &sha).is_ok());
        std::fs::write(skill_dir.join(&sha).join("extra.md"), "x").unwrap();
        assert_eq!(read(&skill_dir, &sha), Err(TeamError::NotFound));
    }

    #[test]
    fn a_bundle_that_breaks_the_layout_or_its_hash_is_never_written() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let mut bad = files("v1");
        bad.push(WireFile {
            path: "notes.md".into(),
            content: "outside the roots".into(),
        });
        let sha = bundle_sha(&bad);
        assert!(matches!(
            write(&skill_dir, &sha, &bad),
            Err(TeamError::Bundle { .. })
        ));
        let good = files("v1");
        assert_eq!(write(&skill_dir, &sha, &good), Err(TeamError::Io));
        assert!(!skill_dir.exists());
    }

    #[test]
    fn a_hash_that_is_not_one_never_names_a_path() {
        let tmp = TempDir::new().unwrap();
        assert!(!is_sha("../x"));
        assert!(!is_sha(&"A".repeat(64)));
        assert_eq!(read(tmp.path(), ".."), Err(TeamError::NotFound));
        assert_eq!(read_record(tmp.path(), ".."), Err(TeamError::NotFound));
    }

    #[test]
    fn a_single_file_record_reads_and_upgrades_to_a_folder() {
        let tmp = TempDir::new().unwrap();
        let skill_dir = tmp.path().join("sk_1");
        let bundle = files("v1");
        let sha = bundle_sha(&bundle);
        std::fs::create_dir_all(&skill_dir).unwrap();
        let record = serde_json::json!({ "id": "sk_1", "files": bundle });
        std::fs::write(skill_dir.join(format!("{sha}.json")), record.to_string()).unwrap();
        assert_eq!(load(&skill_dir, &sha).unwrap(), bundle);

        upgrade(&skill_dir, &sha);
        assert!(skill_dir.join(&sha).is_dir());
        assert!(!skill_dir.join(format!("{sha}.json")).exists());
        assert_eq!(read(&skill_dir, &sha).unwrap(), bundle);
    }
}
