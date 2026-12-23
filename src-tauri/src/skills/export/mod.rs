//! Archives to save outside the app, in a place that only the native Save
//! dialog says.
use super::{BundleFile, write_atomic};
use crate::tools::grants;
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};

#[cfg(test)]
mod tests;

/// A zip with `files` in the folder `name`.
pub(crate) fn compress(name: &str, files: &[BundleFile]) -> Result<Vec<u8>, String> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for file in files {
        writer
            .start_file(format!("{name}/{}", file.path), options)
            .map_err(|_| "archive")?;
        writer.write_all(&file.bytes).map_err(|_| "archive")?;
    }
    Ok(writer.finish().map_err(|_| "archive")?.into_inner())
}

/// Write the archive `bytes` where the user `picked`, with the extension
/// `kind`. A place that is not for it is the error `destination`.
pub(crate) fn save(kind: &str, app_data: &Path, picked: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = picked
        .parent()
        .ok_or("destination")?
        .canonicalize()
        .map_err(|_| "destination")?;
    // Adding the archive to a project bundle would invalidate its approval.
    let bundled = |path: &Path| path.ends_with(".nan/skills") || path.ends_with(".nan/plugins");
    if folder.ancestors().any(bundled) {
        return Err("destination".into());
    }
    let mut target = folder.join(picked.file_name().ok_or("destination")?);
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
        return Err("destination".into());
    }
    match fs::symlink_metadata(&target) {
        Ok(meta) if !implicit && meta.is_file() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err("destination".into()),
    }
    write_atomic(&target, bytes).map_err(|_| "write_failed".into())
}
