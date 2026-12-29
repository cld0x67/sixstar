//! Everything of [`super`] that differs between systems. These bodies are for Windows.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::symlink_file;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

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
    // The try before this one can have ended between the two renames, its way back refused too.
    // Then `old` is the only copy.
    if !is_there(current)? && is_there(old)? {
        fs::rename(old, current)?;
    }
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

/// Whether anything has this name, a link to nothing included.
fn is_there(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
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

/// Returns once the bytes of every file below the folder are on the disk. Windows flushes a whole
/// drive only for an administrator, so each file gets a flush of its own.
pub(in crate::engine) fn flush(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            flush(&path)?;
        } else if !kind.is_symlink() {
            flush_file(&open_to_flush(&path)?, &path)?;
        }
    }
    Ok(())
}

/// Opens a file as a flush needs it, which a virus scanner reading the new file can refuse. The
/// flush runs on a thread of its own, so it waits longer than the steps Stop and Quit wait for.
fn open_to_flush(path: &Path) -> io::Result<File> {
    const PATIENCE: Duration = Duration::from_secs(30);
    const BETWEEN_TRIES: Duration = Duration::from_millis(10);
    let asked = Instant::now();
    loop {
        match OpenOptions::new().write(true).open(path) {
            Err(error)
                if crate::engine::saves::is_sharing_violation(&error)
                    && asked.elapsed() < PATIENCE =>
            {
                thread::sleep(BETWEEN_TRIES);
            }
            // Without its code, which the caller would judge by the folder instead of this file.
            Err(error) if !crate::engine::saves::is_sharing_violation(&error) => {
                return Err(io::Error::new(error.kind(), error.to_string()));
            }
            opened => return opened,
        }
    }
}

/// Returns once the bytes written to `file`, which lies at `path`, are on the disk.
pub(in crate::engine) fn flush_file(file: &File, path: &Path) -> io::Result<()> {
    file.sync_all()?;
    #[cfg(test)]
    flushed::add(path);
    #[cfg(not(test))]
    let _ = path;
    Ok(())
}

/// Lets a test see which files were flushed, each under the name it had at that moment.
#[cfg(test)]
pub(in crate::engine) mod flushed {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(super) fn add(path: &Path) {
        FILES
            .lock()
            .expect("the flushed files")
            .push(path.to_owned());
    }

    /// The flushed files below `folder`, by their places in it, sorted.
    pub(in crate::engine) fn below(folder: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = FILES
            .lock()
            .expect("the flushed files")
            .iter()
            .filter_map(|path| path.strip_prefix(folder).ok().map(Path::to_owned))
            .collect();
        found.sort();
        found
    }
}
