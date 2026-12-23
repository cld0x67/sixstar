//! Folder handles that cannot leave the folder they were opened on: every child is opened beneath
//! its parent without following a link, and every replacement is written beside its target and
//! renamed over it whole.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use std::ffi::{OsStr, OsString};
use std::io;

#[cfg(target_os = "linux")]
pub(crate) use linux::Folder;
#[cfg(windows)]
pub(crate) use windows::Folder;

/// The most entries any folder this module lists may hold.
pub(crate) const MAX_ENTRIES: usize = 65_536;
const TEMP_SUFFIX: &str = ".sixstar-tmp";

/// The name a temporary beside `name` goes by, in the same folder.
fn temp_name(name: &OsStr) -> OsString {
    let mut temp = name.to_os_string();
    temp.push(TEMP_SUFFIX);
    temp
}

/// What may lie at a name that a new file takes. Anything else there keeps the name, and the new
/// file fails with [`io::ErrorKind::AlreadyExists`].
#[derive(Debug, Clone, Copy)]
pub(crate) enum Over<'a> {
    Anything,
    Nothing,
    /// A file of exactly these bytes. It is read right before each try at the rename, so another
    /// program's save is lost only when it falls between those two system calls.
    These(&'a [u8]),
}

impl Over<'_> {
    /// Refuses the file at `name` when it does not hold the expected bytes.
    fn check(self, folder: &Folder, name: &OsStr) -> io::Result<()> {
        match self {
            Self::Anything | Self::Nothing => Ok(()),
            Self::These(bytes) => {
                let found = folder.read_file(name, bytes.len() as u64)?;
                if found.as_deref() == Some(bytes) {
                    Ok(())
                } else {
                    Err(io::ErrorKind::AlreadyExists.into())
                }
            }
        }
    }
}

/// New bytes for a name, whole and on the disk in a temporary beside it. Dropped without
/// [`Self::take`], they go and the name stays as it was.
#[derive(Debug)]
pub(crate) struct Staged<'a> {
    folder: &'a Folder,
    name: &'a OsStr,
}

impl<'a> Staged<'a> {
    pub(crate) fn write(
        folder: &'a Folder,
        name: &'a OsStr,
        bytes: &[u8],
        mode: u32,
    ) -> io::Result<Self> {
        let temp = temp_name(name);
        match folder.unlink(&temp) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            Ok(()) | Err(_) => {}
        }
        let staged = Self { folder, name };
        folder.write_new(&temp, bytes, mode)?;
        Ok(staged)
    }

    /// Gives the bytes their name.
    pub(crate) fn take(self, over: Over<'_>) -> io::Result<()> {
        self.folder.rename(&temp_name(self.name), self.name, over)?;
        self.folder.sync()
    }
}

impl Drop for Staged<'_> {
    /// Finds nothing once the temporary has its name.
    fn drop(&mut self) {
        drop(self.folder.unlink(&temp_name(self.name)));
    }
}

/// Replaces whatever is at `name` whole with `bytes`. A failure leaves it as it was.
pub(crate) fn write_whole(
    folder: &Folder,
    name: &OsStr,
    bytes: &[u8],
    mode: u32,
) -> io::Result<()> {
    Staged::write(folder, name, bytes, mode)?.take(Over::Anything)
}
