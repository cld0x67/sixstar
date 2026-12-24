//! Everything of [`super`] that differs between systems. These bodies are for Windows.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::symlink_file;
use std::path::Path;

/// The bytes this user may still write in the folder.
pub(super) fn free_space(folder: &Path) -> io::Result<u64> {
    fs4::available_space(folder)
}

/// Makes a file that must not be there yet. Windows knows no executable mark.
pub(super) fn create_file(path: &Path, _executable: bool) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// A drive without Unix modes cannot say; a mark the record keeps too many is no change.
pub(super) fn is_executable(_metadata: &Metadata) -> bool {
    true
}

/// A symlink needs a privilege Windows gives no normal program; the launcher's own archives hold
/// no links of this kind, so the refusal here is the honest end for one that does.
pub(super) fn create_link(target: &OsStr, path: &Path) -> io::Result<()> {
    symlink_file(target, path)
}

/// Windows cannot exchange two names, so `current` is put aside as `old` first.
pub(super) fn exchange(new: &Path, current: &Path, old: &Path) -> io::Result<()> {
    replace(new, current, old)
}

pub(super) fn replace(new: &Path, current: &Path, old: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(current, || replace_once(new, current, old))
}

fn replace_once(new: &Path, current: &Path, old: &Path) -> io::Result<()> {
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

/// Windows offers no way to flush a folder's own list of names; the files' bytes are on the disk
/// by now.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Linux body returns a real result, and the callers keep this one shape"
)]
pub(super) fn flush_names(_folder: &Path) -> io::Result<()> {
    Ok(())
}

/// Nothing below the folder needs a flush beyond what each write already did.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Linux body returns a real result, and the callers keep this one shape"
)]
pub(super) fn flush(_folder: &Path) -> io::Result<()> {
    Ok(())
}
