//! The file operations behind a plugin write. Every step that can fail goes
//! through [`step`], so the tests can make each one fail in turn.

use std::fs::File;
use std::io;
use std::path::Path;

use super::PluginError;
use crate::skills::store::{self, Quarantine, read_capped};
use crate::skills::{BundleFile, SkillError, write_atomic};

/// The file whose lock serializes the work on a plugins folder.
const LOCK_FILE: &str = "lock";

fn step(run: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    #[cfg(test)]
    super::tests::fault::check()?;
    run()
}

/// A step made of many: it can also fail with its work done.
fn long_step(run: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    step(run)?;
    step(|| Ok(()))
}

pub fn write_tree(root: &Path, files: &[BundleFile], marked: Quarantine<'_>) -> io::Result<()> {
    long_step(|| store::write_tree(root, files, marked))
}

pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    step(|| std::fs::rename(from, to))
}

pub fn remove_file(path: &Path) -> io::Result<()> {
    step(|| std::fs::remove_file(path))
}

pub fn remove_dir_all(path: &Path) -> io::Result<()> {
    long_step(|| std::fs::remove_dir_all(path))
}

pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    step(|| write_atomic(path, bytes))
}

/// Exclusive use of a plugins folder, across threads and processes, until it
/// is dropped. Taking it twice in one thread waits forever.
pub struct Lock {
    _file: File,
}

/// Wait for the lock kept in the folder `dir`, which is created if missing.
pub fn lock(dir: &Path) -> Result<Lock, PluginError> {
    std::fs::create_dir_all(dir)?;
    if !std::fs::symlink_metadata(dir)?.is_dir() {
        return Err(PluginError::PathInvalid {
            path: dir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        });
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))?;
    file.lock()?;
    Ok(Lock { _file: file })
}

/// Read the regular file `path`, of at most `cap` bytes, without following a
/// symlink. `rel` names it in the error.
pub fn read(path: &Path, cap: usize, rel: &str) -> Result<Vec<u8>, PluginError> {
    let refused = || PluginError::PathInvalid {
        path: rel.to_owned(),
    };
    let read_error = |err: io::Error| match err.kind() {
        io::ErrorKind::NotFound => PluginError::NotFound,
        _ => PluginError::Io,
    };
    if !std::fs::symlink_metadata(path)
        .map_err(read_error)?
        .is_file()
    {
        return Err(refused());
    }
    let mut options = File::options();
    options.read(true);
    // A link or a pipe put there since the check is refused by the open.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(read_error)?;
    if !file.metadata().map_err(read_error)?.is_file() {
        return Err(refused());
    }
    read_capped(file, cap, rel).map_err(|err| match err {
        SkillError::FileTooLarge { path } => PluginError::TooLarge { path },
        _ => PluginError::Io,
    })
}
