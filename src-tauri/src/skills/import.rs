//! Bringing files into the skill store: a whole skill from a folder or a
//! zip, or single files added to an existing skill. Every file is read with
//! a size cap and checked against the layout before anything is written;
//! the native dialogs run in the core, so the renderer never names a path.

use std::path::Path;

use serde::Deserialize;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt as _;

use super::layout;
use super::store::{self, LocalSkill, io, read_capped};
use super::{BundleFile, SKILL_MD, SkillError, now_millis, skills_dir};

/// The largest zip file the importer opens, in bytes.
const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
/// The start of the footer of a zip, and its size without the comment.
const FOOTER: &[u8] = b"PK\x05\x06";
const FOOTER_SIZE: usize = 22;
/// The start, and the size, of what a zip that needs larger numbers has just
/// before its footer.
const LOCATOR: (&[u8], usize) = (b"PK\x06\x07", 20);
/// The most entries (folders included) a zip may list.
pub const MAX_ARCHIVE_ENTRIES: usize = 4 * layout::MAX_FILES;

#[derive(Debug, Deserialize)]
pub struct AddFilesRequest {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct RemoveFileRequest {
    pub id: String,
    pub path: String,
}

/// What a zip may hold.
pub(crate) struct ZipLimits {
    /// Of the zip itself.
    pub archive_bytes: usize,
    /// Listed, folders included.
    pub entries: usize,
    pub files: usize,
    /// Of one file, uncompressed.
    pub file_bytes: usize,
    /// Of every file, uncompressed.
    pub total_bytes: usize,
    /// The files and folders with these names are left out.
    pub skip: fn(&str) -> bool,
}

const SKILL_ZIP: ZipLimits = ZipLimits {
    archive_bytes: MAX_ARCHIVE_BYTES,
    entries: MAX_ARCHIVE_ENTRIES,
    files: layout::MAX_FILES,
    file_bytes: layout::MAX_BINARY_BYTES,
    total_bytes: layout::MAX_SKILL_BYTES,
    skip: layout::is_junk,
};

/// Add `bytes` to the running total, refusing to go over the limit.
fn count(total: &mut usize, bytes: usize) -> Result<(), SkillError> {
    *total = total.saturating_add(bytes);
    if *total > layout::MAX_SKILL_BYTES {
        return Err(SkillError::BundleTooLarge);
    }
    Ok(())
}

/// Every file of the folder `root`, paths relative to it. Symlinks and
/// anything that is not a plain file or folder are refused; folders deeper
/// than the layout allows are refused before they are opened.
pub fn read_folder(root: &Path) -> Result<Vec<BundleFile>, SkillError> {
    let meta = std::fs::symlink_metadata(root).map_err(io)?;
    if !meta.is_dir() {
        return Err(SkillError::PathInvalid {
            path: root.display().to_string(),
        });
    }
    let mut files = Vec::new();
    let mut total = 0;
    walk_folder(root, "", 0, &mut files, &mut total)?;
    Ok(files)
}

/// Open the plain file at `path`, without following a symlink. `None` if it
/// is anything else.
pub(crate) fn open_plain(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Ok(None);
    }
    let mut options = std::fs::File::options();
    options.read(true);
    // A link or a pipe put there since the check is refused by the open.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    // A link is opened itself, and is not a plain file.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    Ok(file.metadata()?.is_file().then_some(file))
}

/// The bytes of the plain file at `path` (`rel` names it in errors), read
/// up to the binary cap and added to the running `total`. A symlink or
/// anything else that is not a plain file is refused.
fn read_regular_file(path: &Path, rel: &str, total: &mut usize) -> Result<Vec<u8>, SkillError> {
    let Some(file) = open_plain(path).map_err(io)? else {
        return Err(SkillError::PathInvalid {
            path: rel.to_string(),
        });
    };
    let bytes = read_capped(file, layout::MAX_BINARY_BYTES, rel)?;
    count(total, bytes.len())?;
    Ok(bytes)
}

fn walk_folder(
    dir: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<BundleFile>,
    total: &mut usize,
) -> Result<(), SkillError> {
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| SkillError::PathInvalid {
                path: prefix.to_string(),
            })?;
        if layout::is_junk(&name) {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let meta = std::fs::symlink_metadata(entry.path()).map_err(io)?;
        if meta.is_dir() && depth + 2 <= layout::MAX_SEGMENTS {
            walk_folder(&entry.path(), &rel, depth + 1, out, total)?;
            continue;
        }
        if !meta.is_file() {
            return Err(SkillError::PathInvalid { path: rel });
        }
        layout::check_path(&rel)?;
        if out.len() >= layout::MAX_FILES {
            return Err(SkillError::TooManyFiles);
        }
        let bytes = read_regular_file(&entry.path(), &rel, total)?;
        out.push(BundleFile { path: rel, bytes });
    }
    Ok(())
}

/// Whether a raw zip entry name could write outside the skill folder.
/// The archive is refused on such a name even when the entry is junk or a
/// folder, which [`read_zip`] skips and [`layout::check_files`] never sees.
fn escapes(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains('\0')
        || (bytes.len() >= 2 && bytes.get(1) == Some(&b':'))
        || raw.split('/').any(|segment| segment == "..")
}

/// Whether the mode of a zip entry, if it says one, is not of a pipe, a socket
/// or a device.
fn is_plain(mode: Option<u32>) -> bool {
    const TYPE: u32 = 0o170_000;
    const FILE: u32 = 0o100_000;
    const FOLDER: u32 = 0o040_000;
    mode.is_none_or(|mode| matches!(mode & TYPE, 0 | FILE | FOLDER))
}

/// Refuse a zip that says it has more than `entries`, before its list is read:
/// the space for it is reserved from the number in the footer. The library
/// goes back from the end to the first footer that it can use, so each one is
/// looked at. One in several disks reserves nothing. Only a zip64 can ask for
/// more than 65,535, and no archive of the size read here needs it.
fn check_footer(bytes: &[u8], entries: usize) -> Result<(), SkillError> {
    let (locator, size) = LOCATOR;
    let mut is_zip = false;
    for (at, found) in bytes.windows(FOOTER_SIZE).enumerate() {
        if !found.starts_with(FOOTER) || found.get(4..6) != found.get(6..8) {
            continue;
        }
        is_zip = true;
        let before = at.checked_sub(size).and_then(|start| bytes.get(start..at));
        if before.is_some_and(|before| before.starts_with(locator)) {
            return Err(SkillError::ArchiveInvalid);
        }
        let said = |from: usize| {
            let said = found.get(from..from + 2);
            said.and_then(|said| <[u8; 2]>::try_from(said).ok())
                .map_or(0, |said| usize::from(u16::from_le_bytes(said)))
        };
        if said(8).max(said(10)) > entries {
            return Err(SkillError::TooManyFiles);
        }
    }
    is_zip.then_some(()).ok_or(SkillError::ArchiveInvalid)
}

/// The skill in the file at `path`: a document is its `SKILL.md`, whatever
/// its name, and anything else is read as a zip.
pub fn read_file(path: &Path) -> Result<Vec<BundleFile>, SkillError> {
    let is_document = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    if !is_document {
        return read_zip(path);
    }
    let Some(file) = open_plain(path).map_err(io)? else {
        return Err(SkillError::PathInvalid {
            path: SKILL_MD.to_owned(),
        });
    };
    Ok(vec![BundleFile {
        path: SKILL_MD.to_owned(),
        bytes: read_capped(file, super::MAX_SKILL_MD_BYTES, SKILL_MD)?,
    }])
}

/// Every file of the zip at `path`. Entries that could escape the folder,
/// symlinks, encrypted entries and anything over the caps refuse the whole
/// archive; decompression stops at the cap, whatever the entry declares.
pub fn read_zip(path: &Path) -> Result<Vec<BundleFile>, SkillError> {
    match open_plain(path).map_err(io)? {
        Some(file) => read_archive(file),
        None => Err(SkillError::ArchiveInvalid),
    }
}

pub(crate) fn read_archive(file: std::fs::File) -> Result<Vec<BundleFile>, SkillError> {
    read_entries(file, &SKILL_ZIP, top_folder)
}

/// Every file of the zip `file` within `limits`. `top` says, given every
/// path, which folder (`<top>/`) to take out of the start of them.
pub(crate) fn read_entries(
    file: std::fs::File,
    limits: &ZipLimits,
    top: impl FnOnce(&[String]) -> Option<String>,
) -> Result<Vec<BundleFile>, SkillError> {
    let size = usize::try_from(file.metadata().map_err(io)?.len()).map_err(io)?;
    if size > limits.archive_bytes {
        return Err(SkillError::BundleTooLarge);
    }
    let bytes = read_capped(file, limits.archive_bytes, "")?;
    check_footer(&bytes, limits.entries)?;
    let archive = zip::ZipArchive::new(std::io::Cursor::new(bytes));
    let mut archive = archive.map_err(|_| SkillError::ArchiveInvalid)?;
    if archive.len() > limits.entries {
        return Err(SkillError::TooManyFiles);
    }
    // The archive keeps one file for each name.
    if archive.has_duplicate_names() {
        return Err(SkillError::ArchiveInvalid);
    }
    let names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| !name.ends_with('/') && !name.split('/').any(limits.skip))
        .map(|name| name.into_owned())
        .collect();
    let top = top(&names);
    let mut files = Vec::new();
    let mut total = 0;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|_| SkillError::ArchiveInvalid)?;
        let raw = entry
            .name()
            .map_err(|_| SkillError::ArchiveInvalid)?
            .into_owned();
        if escapes(&raw) || entry.is_symlink() {
            return Err(SkillError::PathInvalid { path: raw });
        }
        if entry.encrypted() {
            return Err(SkillError::ArchiveInvalid);
        }
        let rel = raw.trim_end_matches('/').to_string();
        // A name that ends in `/` is a folder whatever its mode says.
        if !is_plain(entry.unix_mode()) {
            return Err(SkillError::PathInvalid { path: rel });
        }
        if rel.split('/').any(limits.skip) || entry.is_dir() {
            continue;
        }
        if !entry.is_file() {
            return Err(SkillError::PathInvalid { path: rel });
        }
        if files.len() >= limits.files {
            return Err(SkillError::TooManyFiles);
        }
        let path = match top.as_deref().and_then(|top| rel.strip_prefix(top)) {
            Some(inside) => inside.to_string(),
            None => rel,
        };
        let left = limits.total_bytes - total;
        let bytes = read_capped(entry, limits.file_bytes.min(left), &path);
        let bytes = bytes.map_err(|error| match error {
            SkillError::FileTooLarge { .. } if left < limits.file_bytes => {
                SkillError::BundleTooLarge
            }
            error => error,
        })?;
        total += bytes.len();
        files.push(BundleFile { path, bytes });
    }
    Ok(files)
}

/// The folder a zip made by compressing the skill folder holds everything
/// under (`<top>/`): every path of `paths` starts with it and none is a
/// root `SKILL.md`. Each file's bundle path is its path without it.
pub(crate) fn top_folder(paths: &[String]) -> Option<String> {
    let top = format!("{}/", paths.first()?.split_once('/')?.0);
    let shared = paths.iter().all(|path| path.starts_with(&top));
    (shared && !paths.iter().any(|path| path == SKILL_MD)).then_some(top)
}

/// Read the picked files for "Add files": names and bytes, each capped.
fn read_picked(paths: &[std::path::PathBuf]) -> Result<Vec<(String, Vec<u8>)>, SkillError> {
    let mut total = 0;
    paths
        .iter()
        .map(|path| {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .ok_or_else(|| SkillError::PathInvalid {
                    path: path.display().to_string(),
                })?;
            let bytes = read_regular_file(path, &name, &mut total)?;
            Ok((name, bytes))
        })
        .collect()
}

/// "Add files" in the skill form: scripts, data and assets picked with the
/// native dialog. `None` when the user cancels the dialog.
#[tauri::command]
pub async fn skills_add_files(
    app: AppHandle,
    request: AddFilesRequest,
) -> Result<Option<LocalSkill>, SkillError> {
    let dir = skills_dir(&app)?;
    store::blocking(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("Skill files", &layout::ADDABLE_EXTENSIONS)
            .blocking_pick_files();
        let paths: Vec<std::path::PathBuf> = picked
            .unwrap_or_default()
            .into_iter()
            .filter_map(|file| file.into_path().ok())
            .collect();
        if paths.is_empty() {
            return Ok(None);
        }
        let picked = read_picked(&paths)?;
        store::add_files_local(&dir, &request.id, picked, now_millis()).map(Some)
    })
    .await
}

/// Remove one file (never SKILL.md) from a skill.
#[tauri::command]
pub async fn skills_remove_file(
    app: AppHandle,
    request: RemoveFileRequest,
) -> Result<LocalSkill, SkillError> {
    let dir = skills_dir(&app)?;
    store::blocking(move || {
        store::remove_file_local(&dir, &request.id, &request.path, now_millis())
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write as _;

    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::skills::layout::tests::SKILL_TEXT;

    pub(crate) enum Entry<'a> {
        File(&'a str, &'a [u8]),
        Dir(&'a str),
        Link(&'a str, &'a str),
    }

    pub(crate) fn zip_of(path: &Path, entries: &[Entry<'_>]) {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for entry in entries {
            match entry {
                Entry::File(name, bytes) => {
                    writer.start_file(*name, options).unwrap();
                    writer.write_all(bytes).unwrap();
                }
                Entry::Dir(name) => writer.add_directory(*name, options).unwrap(),
                Entry::Link(name, target) => writer.add_symlink(*name, *target, options).unwrap(),
            }
        }
        writer.finish().unwrap();
    }

    /// Import the zip at `path` into `dir` the way the command does.
    fn import_zip(dir: &Path, path: &Path) -> Result<LocalSkill, SkillError> {
        store::import_files(dir, read_zip(path)?, 1)
    }

    #[test]
    fn a_document_is_the_skill_md_of_a_skill() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("Release notes.MD");
        std::fs::write(&path, SKILL_TEXT).unwrap();
        let files = read_file(&path).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, SKILL_MD);
        assert_eq!(files[0].bytes, SKILL_TEXT.as_bytes());

        std::fs::write(&path, vec![b'a'; crate::skills::MAX_SKILL_MD_BYTES + 1]).unwrap();
        assert!(matches!(
            read_file(&path),
            Err(SkillError::FileTooLarge { .. })
        ));
        let other = dir.path().join("notes.zip");
        std::fs::write(&other, "not a zip").unwrap();
        assert!(matches!(read_file(&other), Err(SkillError::ArchiveInvalid)));
    }

    #[cfg(unix)]
    #[test]
    fn a_picked_file_is_never_a_link_or_a_folder() {
        let dir = TempDir::new().unwrap();
        let real = dir.path().join("real.md");
        std::fs::write(&real, SKILL_TEXT).unwrap();
        for name in ["link.md", "link.zip"] {
            let link = dir.path().join(name);
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(read_file(&link).is_err());
            assert!(open_plain(&link).unwrap().is_none());
        }
        let folder = dir.path().join("folder.md");
        std::fs::create_dir(&folder).unwrap();
        assert!(matches!(
            read_file(&folder),
            Err(SkillError::PathInvalid { .. })
        ));
        assert!(open_plain(&real).unwrap().is_some());
    }

    #[test]
    fn imports_a_zip_of_the_skill_folder() {
        let tmp = TempDir::new().unwrap();
        let archive = tmp.path().join("weekly.zip");
        zip_of(
            &archive,
            &[
                Entry::Dir("weekly/"),
                Entry::File("weekly/SKILL.md", SKILL_TEXT.as_bytes()),
                Entry::File("weekly/scripts/run.py", b"print(1)\n"),
                Entry::File("__MACOSX/weekly/._SKILL.md", b"\0\0"),
                Entry::File("weekly/.DS_Store", b"\0\0"),
            ],
        );
        let dir = tmp.path().join("skills");
        let imported = import_zip(&dir, &archive).unwrap();
        assert_eq!(imported.skill.name, "weekly");
        assert_eq!(imported.skill.title, "weekly");
        assert_eq!(imported.files.len(), 1);
        assert_eq!(
            std::fs::read(dir.join("weekly/scripts/run.py")).unwrap(),
            b"print(1)\n"
        );
    }

    #[test]
    fn refuses_zip_slip_symlinks_and_oversized_zips_writing_nothing() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("skills");
        let big = vec![b'a'; layout::MAX_BINARY_BYTES + 1];
        let large = vec![b'a'; layout::MAX_TEXT_BYTES];
        let many: Vec<String> = (0..40).map(|n| format!("references/{n}.md")).collect();
        let mut heavy = vec![Entry::File("SKILL.md", SKILL_TEXT.as_bytes())];
        heavy.extend(many.iter().map(|name| Entry::File(name, &large)));
        let cases: Vec<(&str, Vec<Entry<'_>>)> = vec![
            (
                "slip.zip",
                vec![
                    Entry::File("SKILL.md", SKILL_TEXT.as_bytes()),
                    Entry::File("../evil.md", b"x"),
                ],
            ),
            (
                "deep-slip.zip",
                vec![
                    Entry::File("SKILL.md", SKILL_TEXT.as_bytes()),
                    Entry::File("references/../../evil.md", b"x"),
                ],
            ),
            (
                "absolute.zip",
                vec![
                    Entry::File("SKILL.md", SKILL_TEXT.as_bytes()),
                    Entry::File("/tmp/evil.md", b"x"),
                ],
            ),
            (
                "link.zip",
                vec![
                    Entry::File("SKILL.md", SKILL_TEXT.as_bytes()),
                    Entry::Link("references/hosts.md", "/etc/hosts"),
                ],
            ),
            (
                "bomb.zip",
                vec![
                    Entry::File("SKILL.md", SKILL_TEXT.as_bytes()),
                    Entry::File("assets/a.png", &big),
                ],
            ),
            (
                "bomb-in-folder.zip",
                vec![
                    Entry::File("weekly/SKILL.md", SKILL_TEXT.as_bytes()),
                    Entry::File("weekly/assets/img/a.png", &big),
                ],
            ),
            ("heavy.zip", heavy),
        ];
        for (name, entries) in &cases {
            let archive = tmp.path().join(name);
            zip_of(&archive, entries);
            assert!(import_zip(&dir, &archive).is_err(), "{name}");
        }
        assert_eq!(
            import_zip(&dir, &tmp.path().join("bomb.zip")),
            Err(SkillError::FileTooLarge {
                path: "assets/a.png".into()
            })
        );
        assert_eq!(
            import_zip(&dir, &tmp.path().join("bomb-in-folder.zip")),
            Err(SkillError::FileTooLarge {
                path: "assets/img/a.png".into()
            })
        );
        assert_eq!(
            import_zip(&dir, &tmp.path().join("heavy.zip")),
            Err(SkillError::BundleTooLarge)
        );
        let not_zip = tmp.path().join("not.zip");
        std::fs::write(&not_zip, b"plain text").unwrap();
        assert_eq!(import_zip(&dir, &not_zip), Err(SkillError::ArchiveInvalid));
        assert!(!dir.exists());
    }

    #[test]
    fn imports_a_folder_and_refuses_symlinks_inside_it() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("weekly");
        std::fs::create_dir_all(source.join("references")).unwrap();
        std::fs::write(source.join("SKILL.md"), SKILL_TEXT).unwrap();
        std::fs::write(source.join("references/a.md"), "A").unwrap();
        std::fs::write(source.join(".DS_Store"), [0u8, 0]).unwrap();
        let dir = tmp.path().join("skills");
        let files = read_folder(&source).unwrap();
        assert_eq!(files.len(), 2);
        let imported = store::import_files(&dir, files, 1).unwrap();
        assert!(imported.connected);
        assert_eq!(imported.skill.references.len(), 1);

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", source.join("references/hosts.md")).unwrap();
            assert_eq!(
                read_folder(&source),
                Err(SkillError::PathInvalid {
                    path: "references/hosts.md".into()
                })
            );
        }
        #[cfg(unix)]
        {
            std::fs::remove_file(source.join("references/hosts.md")).unwrap();
            let status = crate::process::hidden_command("mkfifo")
                .arg(source.join("scripts.fifo"))
                .status()
                .unwrap();
            assert!(status.success());
            assert_eq!(
                read_folder(&source),
                Err(SkillError::PathInvalid {
                    path: "scripts.fifo".into()
                })
            );
            std::fs::remove_file(source.join("scripts.fifo")).unwrap();
        }
        std::fs::create_dir_all(source.join("references/a/b")).unwrap();
        std::fs::write(source.join("references/a/b/deep.md"), "x").unwrap();
        assert!(read_folder(&source).is_err());
    }
}
