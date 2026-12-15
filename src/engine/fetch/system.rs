//! Everything of [`super`] that differs between systems. These bodies are for Unix; another
//! system gets a file of its own with the same functions.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;

use rustix::fs::{CWD, RenameFlags, renameat_with, statvfs};
use rustix::io::Errno;

/// The bytes this user may still write in the folder.
pub(super) fn free_space(folder: &Path) -> io::Result<u64> {
    let space = statvfs(folder)?;
    Ok(space.f_bavail.saturating_mul(space.f_frsize))
}

/// Makes a file that must not be there yet. Of the packed mode only the executable mark counts.
pub(super) fn create_file(path: &Path, executable: bool) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if executable { 0o755 } else { 0o644 })
        .open(path)
}

pub(super) fn is_executable(metadata: &Metadata) -> bool {
    metadata.permissions().mode() & 0o111 != 0
}

pub(super) fn create_link(target: &OsStr, path: &Path) -> io::Result<()> {
    symlink(target, path)
}

/// Puts `new` in the place of `current`. Where the file system can exchange two names, `current`
/// is complete at every moment and `new` holds the other one afterwards. Elsewhere `current` is
/// put aside as `old` first.
pub(super) fn exchange(new: &Path, current: &Path, old: &Path) -> io::Result<()> {
    match renameat_with(CWD, new, CWD, current, RenameFlags::EXCHANGE) {
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => replace(new, current, old),
        other => Ok(other?),
    }
}

pub(super) fn replace(new: &Path, current: &Path, old: &Path) -> io::Result<()> {
    match fs::remove_dir_all(old) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        Ok(()) | Err(_) => {}
    }
    fs::rename(current, old)?;
    fs::rename(new, current).inspect_err(|_| {
        // The caller gets the error of the second rename; the next call puts `old` back if this
        // cannot.
        if let Err(_still_aside) = fs::rename(old, current) {}
    })
}

/// Returns once the folder's own list of names is on the disk, a rename in it included.
#[cfg(target_os = "linux")]
pub(super) fn flush_names(folder: &Path) -> io::Result<()> {
    File::open(folder)?.sync_all()
}

/// macOS cannot flush a directory, so the names reach the disk in the system's own time.
#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Linux body returns a real result, and the callers keep this one shape"
)]
pub(super) fn flush_names(_folder: &Path) -> io::Result<()> {
    Ok(())
}

/// Returns once everything written below the folder is on the disk.
#[cfg(target_os = "linux")]
pub(super) fn flush(folder: &Path) -> io::Result<()> {
    Ok(rustix::fs::syncfs(File::open(folder)?)?)
}

/// Returns once everything written below the folder is on its way to the disk.
#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Linux body returns a real result, and the callers keep this one shape"
)]
pub(super) fn flush(_folder: &Path) -> io::Result<()> {
    rustix::fs::sync();
    Ok(())
}
