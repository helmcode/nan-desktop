//! The layout rules of a skill folder: which paths may exist, which
//! extensions each root folder takes, what the bytes of a text or binary file
//! must look like, and the size caps. The store, the importer and the
//! migration all validate through [`check_files`] before anything is written.

use std::collections::HashSet;

use super::{
    BundleFile, MAX_SKILL_MD_BYTES, REFERENCES_DIR, SKILL_MD, SkillError, extension, refuse_secret,
    validate_path,
};

/// Root folder for scripts the skill tells the model to run.
pub const SCRIPTS_DIR: &str = "scripts";
/// Root folder for templates, images and other material.
pub const ASSETS_DIR: &str = "assets";
/// The only folders allowed at the root of a skill, next to `SKILL.md`.
pub const ROOTS: [&str; 3] = [REFERENCES_DIR, SCRIPTS_DIR, ASSETS_DIR];
/// Path segments per file, the file name included (`assets/img/logo.png`).
pub const MAX_SEGMENTS: usize = 3;
/// One text file other than `SKILL.md`, in bytes.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// One binary file, in bytes.
pub const MAX_BINARY_BYTES: usize = 2 * 1024 * 1024;
/// Files per skill, `SKILL.md` included.
pub const MAX_FILES: usize = 100;
/// Every file of a skill together, in bytes.
pub const MAX_SKILL_BYTES: usize = 8 * 1024 * 1024;

/// Text extensions under `references/` (and under `assets/`).
const TEXT_EXTENSIONS: [&str; 6] = ["md", "txt", "json", "yaml", "yml", "csv"];
/// Text extensions under `scripts/`.
const SCRIPT_EXTENSIONS: [&str; 8] = ["py", "sh", "bash", "js", "mjs", "cjs", "ts", "sql"];
/// Extra text extensions under `assets/`.
const ASSET_TEXT_EXTENSIONS: [&str; 3] = ["html", "css", "xml"];
/// Binary extensions under `assets/`.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// The extensions the "Add files" picker offers: everything the form's
/// reference picker does not already cover.
pub const ADDABLE_EXTENSIONS: [&str; 17] = [
    "py", "sh", "bash", "js", "mjs", "cjs", "ts", "sql", "csv", "html", "css", "xml", "png", "jpg",
    "jpeg", "gif", "webp",
];

/// File names Windows cannot create, whatever the extension.
pub const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Byte signatures of programs: refused in any file, whatever its name.
const EXECUTABLE_MAGICS: [&[u8]; 7] = [
    b"MZ",
    b"\x7fELF",
    b"\xfe\xed\xfa\xce",
    b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
];

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const PNG_TRAILER: &[u8] = b"IEND\xaeB`\x82";
const ZIP_END_MARKER: &[u8] = b"PK\x05\x06";
/// A zip's end record sits in the last 22 bytes plus a comment of at most
/// 65535 bytes.
const ZIP_END_WINDOW: usize = 22 + 65_535;
const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

/// How a file's bytes are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Binary,
}

/// Whether `segment` is one valid path segment: `[A-Za-z0-9][A-Za-z0-9._-]*`,
/// not ending in a dot, and not a name Windows reserves.
pub fn is_valid_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    let Some(first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() || segment.ends_with('.') {
        return false;
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    let stem = segment.split('.').next().unwrap_or(segment);
    !WINDOWS_RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(stem))
}

/// Entries that tools drop into folders on their own: operating system
/// files, Python caches and editor backups. Imports and folder scans skip
/// them instead of refusing the skill.
pub fn is_junk(name: &str) -> bool {
    matches!(
        name,
        ".DS_Store" | "Thumbs.db" | "desktop.ini" | "__MACOSX" | "__pycache__"
    ) || name.starts_with("._")
        || name.ends_with(".pyc")
        || name.ends_with(".swp")
        || name.ends_with('~')
}

/// The lowercase extension of the last segment of `path`, if it has one.
fn extension_of(path: &str) -> Option<String> {
    extension(path.rsplit('/').next().unwrap_or(path))
}

/// The root folder a picked file goes to, from its extension. `None` for a
/// file the "Add files" picker does not take.
pub fn addable_folder(file_name: &str) -> Option<&'static str> {
    let ext = extension_of(file_name)?;
    let ext = ext.as_str();
    if SCRIPT_EXTENSIONS.contains(&ext) {
        Some(SCRIPTS_DIR)
    } else if ext == "csv" {
        Some(REFERENCES_DIR)
    } else if ASSET_TEXT_EXTENSIONS.contains(&ext) || IMAGE_EXTENSIONS.contains(&ext) {
        Some(ASSETS_DIR)
    } else {
        None
    }
}

/// The root folder of any file a skill can have, from its extension: what
/// [`addable_folder`] says, and the documents go with the references.
pub fn folder_for(file_name: &str) -> Option<&'static str> {
    addable_folder(file_name).or_else(|| {
        let ext = extension_of(file_name)?;
        super::REFERENCE_EXTENSIONS
            .contains(&ext.as_str())
            .then_some(REFERENCES_DIR)
    })
}

/// Check where a file may live and how its bytes are checked: `SKILL.md` at
/// the root, everything else under one of [`ROOTS`] with an extension that
/// root allows, at most [`MAX_SEGMENTS`] valid segments.
pub fn check_path(path: &str) -> Result<Kind, SkillError> {
    validate_path(path)?;
    if path == SKILL_MD {
        return Ok(Kind::Text);
    }
    let invalid = || SkillError::PathInvalid {
        path: path.to_string(),
    };
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() < 2 || segments.len() > MAX_SEGMENTS {
        return Err(invalid());
    }
    if !segments.iter().all(|segment| is_valid_segment(segment)) {
        return Err(invalid());
    }
    let not_allowed = || SkillError::ExtensionNotAllowed {
        path: path.to_string(),
    };
    let ext = extension_of(path).ok_or_else(not_allowed)?;
    let ext = ext.as_str();
    match segments.first().copied().unwrap_or_default() {
        REFERENCES_DIR if TEXT_EXTENSIONS.contains(&ext) => Ok(Kind::Text),
        SCRIPTS_DIR if SCRIPT_EXTENSIONS.contains(&ext) => Ok(Kind::Text),
        ASSETS_DIR if TEXT_EXTENSIONS.contains(&ext) || ASSET_TEXT_EXTENSIONS.contains(&ext) => {
            Ok(Kind::Text)
        }
        ASSETS_DIR if IMAGE_EXTENSIONS.contains(&ext) => Ok(Kind::Binary),
        root if ROOTS.contains(&root) => Err(not_allowed()),
        _ => Err(invalid()),
    }
}

/// Check one file: its path, then its bytes. Text is UTF-8 without BOM or
/// NUL and carries no credential; a binary file starts and ends the way its
/// format does and hides no zip. A file that starts with a program
/// signature and also holds a NUL byte is refused whatever its path.
pub fn check_file(path: &str, bytes: &[u8]) -> Result<Kind, SkillError> {
    let kind = check_path(path)?;
    let mismatch = || SkillError::ContentMismatch {
        path: path.to_string(),
    };
    let program = EXECUTABLE_MAGICS
        .iter()
        .any(|magic| bytes.starts_with(magic));
    if program && bytes.contains(&0) {
        return Err(mismatch());
    }
    match kind {
        Kind::Text => check_text(path, bytes)?,
        Kind::Binary => {
            if bytes.len() > MAX_BINARY_BYTES {
                return Err(SkillError::FileTooLarge {
                    path: path.to_string(),
                });
            }
            let ext = extension_of(path).unwrap_or_default();
            if !image_matches(&ext, bytes) || has_zip_end(bytes) {
                return Err(mismatch());
            }
        }
    }
    Ok(kind)
}

fn check_text(path: &str, bytes: &[u8]) -> Result<(), SkillError> {
    let cap = if path == SKILL_MD {
        MAX_SKILL_MD_BYTES
    } else {
        MAX_TEXT_BYTES
    };
    if bytes.len() > cap {
        return Err(SkillError::FileTooLarge {
            path: path.to_string(),
        });
    }
    if bytes.starts_with(UTF8_BOM) {
        return Err(SkillError::ContainsBom {
            path: path.to_string(),
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| SkillError::NotUtf8 {
        path: path.to_string(),
    })?;
    if text.contains('\0') {
        return Err(SkillError::ContainsNul {
            path: path.to_string(),
        });
    }
    refuse_secret(text, path)
}

/// Whether `bytes` start with the signature of `ext` and end where that
/// format ends, so nothing is appended after the image.
fn image_matches(ext: &str, bytes: &[u8]) -> bool {
    match ext {
        "png" => bytes.starts_with(PNG_MAGIC) && bytes.ends_with(PNG_TRAILER),
        "jpg" | "jpeg" => bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9"),
        "gif" => {
            (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) && bytes.ends_with(b";")
        }
        "webp" => webp_matches(bytes),
        _ => false,
    }
}

/// A RIFF/WEBP header whose declared size covers the file exactly.
fn webp_matches(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WEBP".as_slice()) {
        return false;
    }
    let declared = bytes
        .get(4..8)
        .and_then(|size| <[u8; 4]>::try_from(size).ok())
        .map(u32::from_le_bytes)
        .and_then(|size| usize::try_from(size).ok());
    declared.and_then(|size| size.checked_add(8)) == Some(bytes.len())
}

/// Whether a zip end record sits where a zip reader would look for it.
fn has_zip_end(bytes: &[u8]) -> bool {
    let start = bytes.len().saturating_sub(ZIP_END_WINDOW);
    bytes.get(start..).is_some_and(|tail| {
        tail.windows(ZIP_END_MARKER.len())
            .any(|w| w == ZIP_END_MARKER)
    })
}

/// Check a whole skill: every file ([`check_file`]), no two paths that
/// differ only in case, no file that is also another file's folder, a root
/// `SKILL.md`, and the file count and total size caps.
pub fn check_files(files: &[BundleFile]) -> Result<(), SkillError> {
    if files.len() > MAX_FILES {
        return Err(SkillError::TooManyFiles);
    }
    let mut folded: HashSet<String> = HashSet::with_capacity(files.len());
    let mut total = 0usize;
    for file in files {
        check_file(&file.path, &file.bytes)?;
        if !folded.insert(file.path.to_ascii_lowercase()) {
            return Err(SkillError::DuplicateFile {
                path: file.path.clone(),
            });
        }
        total = total.saturating_add(file.bytes.len());
    }
    for file in files {
        let segments: Vec<&str> = file.path.split('/').collect();
        for end in 1..segments.len() {
            let folder = segments
                .get(..end)
                .map(|parts| parts.join("/").to_ascii_lowercase())
                .unwrap_or_default();
            if folded.contains(&folder) {
                return Err(SkillError::PathInvalid {
                    path: file.path.clone(),
                });
            }
        }
    }
    if !files.iter().any(|file| file.path == SKILL_MD) {
        return Err(SkillError::PathInvalid {
            path: SKILL_MD.to_string(),
        });
    }
    if total > MAX_SKILL_BYTES {
        return Err(SkillError::BundleTooLarge);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SKILL_TEXT: &str =
        "---\nname: weekly\ndescription: \"Writes it. Use when: weekly.\"\n---\n\nStep one.\n";

    /// The smallest byte string [`check_file`] accepts as a PNG.
    pub(crate) fn png() -> Vec<u8> {
        let mut bytes = PNG_MAGIC.to_vec();
        bytes.extend_from_slice(b"\x00\x00\x00\x0dIHDR0000000000000");
        bytes.extend_from_slice(b"\x00\x00\x00\x00");
        bytes.extend_from_slice(PNG_TRAILER);
        bytes
    }

    fn file(path: &str, bytes: &[u8]) -> BundleFile {
        BundleFile {
            path: path.to_string(),
            bytes: bytes.to_vec(),
        }
    }

    fn with_skill(mut files: Vec<BundleFile>) -> Vec<BundleFile> {
        files.insert(0, file(SKILL_MD, SKILL_TEXT.as_bytes()));
        files
    }

    fn invalid(path: &str) -> SkillError {
        SkillError::PathInvalid {
            path: path.to_string(),
        }
    }

    #[test]
    fn accepts_a_standard_folder() {
        let files = with_skill(vec![
            file("references/template.md", b"# Template"),
            file("references/data.csv", b"a,b\n1,2\n"),
            file("scripts/build.py", b"print('ok')\n"),
            file("scripts/lib/util.sh", b"echo ok\n"),
            file("assets/page.html", b"<p>ok</p>"),
            file("assets/img/logo.png", &png()),
            file("assets/photo.JPG", b"\xff\xd8\xff\xe0data\xff\xd9"),
            file("assets/anim.gif", b"GIF89a....;"),
        ]);
        assert_eq!(check_files(&files), Ok(()));
        assert_eq!(check_path("assets/img/logo.png"), Ok(Kind::Binary));
        assert_eq!(check_path("scripts/build.py"), Ok(Kind::Text));
    }

    #[test]
    fn refuses_paths_outside_the_layout() {
        for path in [
            "../SKILL.md",
            "references/../SKILL.md",
            "/etc/passwd",
            "C:/x.md",
            "references\\x.md",
            ".hidden/x.md",
            "references/.env.md",
            "notes.md",
            "skill.md",
            "docs/x.md",
            "References/x.md",
            "references/a/b/c.md",
            "references/my file.md",
            "references/-x.md",
            "references/con.md",
            "references/x.md.",
        ] {
            assert!(check_path(path).is_err(), "{path}");
        }
        assert_eq!(
            check_path("references/a/b/c.md"),
            Err(invalid("references/a/b/c.md"))
        );
    }

    #[test]
    fn refuses_extensions_each_root_does_not_take() {
        for path in [
            "references/x.py",
            "references/x.png",
            "scripts/x.md",
            "scripts/x.exe",
            "assets/x.svg",
            "assets/x.exe",
            "references/noext",
        ] {
            assert_eq!(
                check_path(path),
                Err(SkillError::ExtensionNotAllowed {
                    path: path.to_string()
                }),
                "{path}"
            );
        }
    }

    #[test]
    fn refuses_case_duplicates_and_file_folder_clashes() {
        let dup = with_skill(vec![
            file("references/a.md", b"a"),
            file("references/A.md", b"b"),
        ]);
        assert_eq!(
            check_files(&dup),
            Err(SkillError::DuplicateFile {
                path: "references/A.md".into()
            })
        );
        let clash = with_skill(vec![
            file("assets/a.md", b"a"),
            file("assets/a.md/b.md", b"b"),
        ]);
        assert!(check_files(&clash).is_err());
        assert_eq!(
            check_files(&[file("references/a.md", b"a")]),
            Err(invalid(SKILL_MD))
        );
    }

    #[test]
    fn refuses_programs_and_images_that_are_not_what_they_say() {
        let exe = b"MZ\x90\x00\x03\x00\x00\x00";
        assert!(matches!(
            check_file("assets/logo.png", exe),
            Err(SkillError::ContentMismatch { .. })
        ));
        assert!(matches!(
            check_file("scripts/run.sh", b"\x7fELF\x02\x01\x01\x00"),
            Err(SkillError::ContentMismatch { .. })
        ));
        assert!(matches!(
            check_file("assets/logo.png", b"GIF89a;"),
            Err(SkillError::ContentMismatch { .. })
        ));
        let mut appended = png();
        appended.extend_from_slice(b"PK\x03\x04zip entry PK\x05\x06\x00\x00");
        assert!(matches!(
            check_file("assets/logo.png", &appended),
            Err(SkillError::ContentMismatch { .. })
        ));
        let mut inside = PNG_MAGIC.to_vec();
        inside.extend_from_slice(b"PK\x03\x04entry PK\x05\x06\x00\x00\x00\x00");
        inside.extend_from_slice(PNG_TRAILER);
        assert!(matches!(
            check_file("assets/logo.png", &inside),
            Err(SkillError::ContentMismatch { .. })
        ));
        let mut webp = b"RIFF\x08\x00\x00\x00WEBPVP8 ".to_vec();
        assert_eq!(check_file("assets/a.webp", &webp), Ok(Kind::Binary));
        webp.push(0);
        assert!(check_file("assets/a.webp", &webp).is_err());
    }

    #[test]
    fn refuses_text_that_is_not_clean_utf8() {
        assert!(matches!(
            check_file("references/a.md", b"a\0b"),
            Err(SkillError::ContainsNul { .. })
        ));
        assert!(matches!(
            check_file("references/a.md", b"\xef\xbb\xbfhola"),
            Err(SkillError::ContainsBom { .. })
        ));
        assert!(matches!(
            check_file("references/a.md", b"\xff\xfe"),
            Err(SkillError::NotUtf8 { .. })
        ));
        let script = format!("export KEY=sk-{}\n", "a".repeat(40));
        assert_eq!(
            check_file("scripts/run.sh", script.as_bytes()),
            Err(SkillError::SecretDetected {
                path: "scripts/run.sh".into()
            })
        );
    }

    #[test]
    fn enforces_every_size_limit() {
        let too_big = |path: &str| SkillError::FileTooLarge {
            path: path.to_string(),
        };
        let skill_md = format!("{SKILL_TEXT}{}", "a".repeat(MAX_SKILL_MD_BYTES));
        assert_eq!(
            check_file(SKILL_MD, skill_md.as_bytes()),
            Err(too_big(SKILL_MD))
        );
        let text = vec![b'a'; MAX_TEXT_BYTES + 1];
        assert_eq!(
            check_file("references/a.md", &text),
            Err(too_big("references/a.md"))
        );
        assert!(check_file("references/a.md", &text[1..]).is_ok());
        let mut image = PNG_MAGIC.to_vec();
        image.resize(MAX_BINARY_BYTES + 1 - PNG_TRAILER.len(), 0);
        image.extend_from_slice(PNG_TRAILER);
        assert_eq!(
            check_file("assets/a.png", &image),
            Err(too_big("assets/a.png"))
        );

        let many: Vec<BundleFile> = (0..MAX_FILES)
            .map(|n| file(&format!("references/{n}.md"), b"x"))
            .collect();
        assert_eq!(
            check_files(&with_skill(many)),
            Err(SkillError::TooManyFiles)
        );

        let heavy: Vec<BundleFile> = (0..33)
            .map(|n| file(&format!("references/{n}.md"), &vec![b'a'; MAX_TEXT_BYTES]))
            .collect();
        assert_eq!(
            check_files(&with_skill(heavy)),
            Err(SkillError::BundleTooLarge)
        );
    }

    #[test]
    fn routes_picked_files_by_extension() {
        assert_eq!(addable_folder("build.py"), Some(SCRIPTS_DIR));
        assert_eq!(addable_folder("data.CSV"), Some(REFERENCES_DIR));
        assert_eq!(addable_folder("logo.png"), Some(ASSETS_DIR));
        assert_eq!(addable_folder("notes.md"), None);
        assert_eq!(folder_for("notes.md"), Some(REFERENCES_DIR));
        assert_eq!(folder_for("build.py"), Some(SCRIPTS_DIR));
        assert_eq!(folder_for("Makefile"), None);
        assert_eq!(addable_folder("logo.svg"), None);
        assert_eq!(addable_folder("Makefile"), None);
        for ext in ADDABLE_EXTENSIONS {
            assert!(addable_folder(&format!("a.{ext}")).is_some(), "{ext}");
        }
        let known = TEXT_EXTENSIONS
            .iter()
            .chain(&SCRIPT_EXTENSIONS)
            .chain(&ASSET_TEXT_EXTENSIONS)
            .chain(&IMAGE_EXTENSIONS);
        for ext in known {
            if addable_folder(&format!("a.{ext}")).is_some() {
                assert!(ADDABLE_EXTENSIONS.contains(ext), "{ext}");
            }
        }
    }

    #[test]
    fn skips_what_tools_leave_behind() {
        for junk in [
            ".DS_Store",
            "._logo.png",
            "Thumbs.db",
            "__MACOSX",
            "__pycache__",
            "fill.cpython-312.pyc",
            ".fill.py.swp",
            "notes.md~",
        ] {
            assert!(is_junk(junk), "{junk}");
        }
        for kept in ["fill.py", "notes.md", "pycache.md", "logo.png"] {
            assert!(!is_junk(kept), "{kept}");
        }
    }
}
