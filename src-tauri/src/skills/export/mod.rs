//! Archives to save outside the app, in a place that only the native Save
//! dialog says.
use super::{BundleFile, write_atomic};
use crate::tools::grants;
use std::{
    fs,
    io::{self, Cursor, Write},
    path::Path,
};

#[cfg(test)]
mod tests;

/// Why an archive is not saved.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SaveError {
    /// The place that was picked is not for an archive.
    Refused,
    /// It could not be written.
    Failed,
}

/// A zip with `files` in the folder `name`.
pub(crate) fn compress(name: &str, files: &[BundleFile]) -> io::Result<Vec<u8>> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for file in files {
        writer.start_file(format!("{name}/{}", file.path), options)?;
        writer.write_all(&file.bytes)?;
    }
    Ok(writer.finish()?.into_inner())
}

/// Write the archive `bytes` where the user `picked`, with the extension
/// `kind`.
pub(crate) fn save(
    kind: &str,
    app_data: &Path,
    picked: &Path,
    bytes: &[u8],
) -> Result<(), SaveError> {
    let folder = picked
        .parent()
        .ok_or(SaveError::Refused)?
        .canonicalize()
        .map_err(|_| SaveError::Refused)?;
    // Adding the archive to a project bundle would invalidate its approval.
    let bundled = |path: &Path| path.ends_with(".nan/skills") || path.ends_with(".nan/plugins");
    if folder.ancestors().any(bundled) {
        return Err(SaveError::Refused);
    }
    let mut target = folder.join(picked.file_name().ok_or(SaveError::Refused)?);
    let implicit = target.extension().is_none();
    if implicit {
        target.set_extension(kind);
    }
    if !target
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(kind))
        || grants::is_protected(app_data, &target)
        || grants::is_sensitive_write_target(std::env::home_dir().as_deref(), &target)
    {
        return Err(SaveError::Refused);
    }
    match fs::symlink_metadata(&target) {
        Ok(meta) if !implicit && meta.is_file() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return Err(SaveError::Refused),
    }
    write_atomic(&target, bytes).map_err(|_| SaveError::Failed)
}
