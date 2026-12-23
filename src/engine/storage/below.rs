//! One way to reach a folder below the data folder: every folder on the way is checked, so a link
//! or a file where a folder belongs is refused wherever it lies.

use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

use super::Reason;

/// The outcome of opening a folder below the data folder.
pub(super) enum Below {
    /// A real folder below the data folder, and its path.
    Folder(PathBuf),
    /// The folder or a folder above it is not there.
    Missing,
    /// A link or a file lies where a folder belongs; it stays and is named.
    Refused { path: PathBuf, why: Reason },
    /// The system refused to look at a folder on the way.
    Unreadable { path: PathBuf, source: io::Error },
}

/// Opens `relative` below `root`, checking every folder on the way: a link is never followed and
/// a file where a folder belongs refuses the walk.
pub(super) fn reach(root: &Path, relative: &Path) -> Below {
    let mut path = root.to_owned();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Below::Refused {
                path,
                why: Reason::NotAFolder,
            };
        };
        path.push(name);
        match fs::symlink_metadata(&path) {
            Err(error) if vanished(&error) => return Below::Missing,
            Err(source) => return Below::Unreadable { path, source },
            Ok(meta) if is_link(&meta) => {
                return Below::Refused {
                    path,
                    why: Reason::Link,
                };
            }
            Ok(meta) if !meta.is_dir() => {
                return Below::Refused {
                    path,
                    why: Reason::NotAFolder,
                };
            }
            Ok(_) => {}
        }
    }
    Below::Folder(path)
}

/// Whether the entry is a link of any kind and is never followed.
#[cfg(not(windows))]
pub(super) fn is_link(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Whether the entry is a link of any kind and is never followed.
#[cfg(windows)]
pub(super) fn is_link(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Whether an error means an entry vanished between two looks.
pub(super) fn vanished(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// How many names point at the entry; `None` when the system cannot tell.
#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "Windows may fail to open a file for its link count"
)]
pub(super) fn link_count(_path: &Path, meta: &Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;

    Some(meta.nlink())
}

/// How many names point at the entry; `None` when the system cannot tell.
#[cfg(windows)]
pub(super) fn link_count(path: &Path, _meta: &Metadata) -> Option<u64> {
    use std::os::windows::fs::OpenOptionsExt;

    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let information = winapi_util::file::information(&file).ok()?;
    let links = information.number_of_links();
    (links > 0).then_some(links)
}

/// The reason a person reads for an IO error on a clear or a look.
pub(super) fn reason_of(error: &io::Error) -> Reason {
    if error.kind() == io::ErrorKind::PermissionDenied {
        return Reason::PermissionDenied;
    }
    #[cfg(windows)]
    if error.raw_os_error() == Some(32) {
        return Reason::InUse;
    }
    #[cfg(unix)]
    if matches!(error.raw_os_error(), Some(16 | 26)) {
        return Reason::InUse;
    }
    Reason::Other(error.kind())
}
