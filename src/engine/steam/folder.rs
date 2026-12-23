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
pub(crate) fn temp_name(name: &OsStr) -> OsString {
    let mut temp = name.to_os_string();
    temp.push(TEMP_SUFFIX);
    temp
}

/// Replaces `name` whole with `bytes`: writes them into a temporary beside it, syncs it, then
/// renames it over `name`. A failure leaves `name` as it was and removes the temporary.
pub(crate) fn write_whole(
    folder: &Folder,
    name: &OsStr,
    bytes: &[u8],
    mode: u32,
    replace: bool,
) -> io::Result<()> {
    let temp = temp_name(name);
    match folder.unlink(&temp) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let result = folder
        .write_new(&temp, bytes, mode)
        .and_then(|()| folder.rename(&temp, name, replace));
    if result.is_err() {
        drop(folder.unlink(&temp));
        return result;
    }
    folder.sync()
}
