//! The claims on the launcher's files: one launcher per config folder and one per data folder.
//! Both are let go when the process ends, however it ends.
//!
//! The config folder is shared by every launcher of this user and holds the settings, so its
//! claim is a name in the abstract socket namespace: a refused start writes nothing at all. The
//! data folder's claim is a lock file inside it, because that folder is the person's to move.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::iter;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};

use super::{DataFolderError, StartError};

const LOCK_FILE: &str = "instance.lock";
const CLAIM_PREFIX: &str = "sixstar/";

#[derive(Debug)]
pub(super) struct ConfigClaim {
    _listener: UnixListener,
}

impl ConfigClaim {
    pub(super) fn acquire(config_folder: &Path) -> Result<Self, StartError> {
        let name = format!(
            "{CLAIM_PREFIX}{:016x}",
            fingerprint(&named_path(config_folder))
        );
        let address = SocketAddr::from_abstract_name(name.as_bytes()).map_err(|source| {
            StartError::ConfigFolder {
                path: config_folder.to_owned(),
                source,
            }
        })?;
        match UnixListener::bind_addr(&address) {
            Ok(listener) => Ok(Self {
                _listener: listener,
            }),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                Err(StartError::ConfigInUse {
                    path: config_folder.to_owned(),
                })
            }
            Err(source) => Err(StartError::ConfigFolder {
                path: config_folder.to_owned(),
                source,
            }),
        }
    }
}

/// The folder's canonical path, so that two spellings of it share one name; the folder itself may
/// not exist yet, then its parent is resolved and the name kept.
fn named_path(config_folder: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(config_folder) {
        return resolved;
    }
    match (config_folder.parent(), config_folder.file_name()) {
        (Some(parent), Some(name)) => fs::canonicalize(parent)
            .map_or_else(|_| config_folder.to_owned(), |parent| parent.join(name)),
        _ => config_folder.to_owned(),
    }
}

/// FNV-1a over the folder's bytes: the abstract name must not spell the person's path out.
fn fingerprint(path: &Path) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in path.as_os_str().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[derive(Debug)]
pub(super) struct DataClaim {
    _file: File,
}

/// Whether a launcher has claimed the data folder before: the lock file stays after the claim.
pub(super) fn was_claimed(data_folder: &Path) -> bool {
    fs::symlink_metadata(data_folder.join(LOCK_FILE)).is_ok()
}

/// Whether another launcher holds the data folder now. Only reads: it is asked before the folder
/// is judged, which may never let anything be written there.
pub(super) fn held_by_another(data_folder: &Path) -> bool {
    File::open(data_folder.join(LOCK_FILE))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

impl DataClaim {
    pub(super) fn acquire(data_folder: &Path) -> Result<Self, StartError> {
        fs::create_dir_all(data_folder).map_err(|source| data_folder_error(data_folder, source))?;
        let lock = data_folder.join(LOCK_FILE);
        // Where a launcher has been, one may be running, and nothing is written before the lock is
        // held. Where none has been, a refusal must leave no lock file behind.
        let claimed_before = lock.exists();
        if !claimed_before {
            check_takes_new_files(data_folder)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(lock)
            .map_err(|source| data_folder_error(data_folder, source))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(StartError::DataInUse {
                    path: data_folder.to_owned(),
                });
            }
            Err(TryLockError::Error(source)) => {
                return Err(data_folder_error(data_folder, source));
            }
        }
        if claimed_before {
            check_takes_new_files(data_folder)?;
        }
        Ok(Self { _file: file })
    }
}

/// Makes a new file in the data folder and in its log folder and removes it again: a file or
/// folder that an earlier run left there says nothing about what can be made now. A missing log
/// folder is left for the first log to make.
fn check_takes_new_files(data_folder: &Path) -> Result<(), StartError> {
    let logs = data_folder.join(super::log::FOLDER);
    let logs_exist = fs::symlink_metadata(&logs).is_ok();
    for folder in iter::once(data_folder).chain(logs_exist.then_some(logs.as_path())) {
        make_and_remove_file(folder).map_err(|source| data_folder_error(folder, source))?;
    }
    Ok(())
}

/// Anything can lie in the log folder of a chosen data folder, so a name that is taken is stepped
/// around and never opened: it can be a link to a file of the person.
fn make_and_remove_file(folder: &Path) -> io::Result<()> {
    let mut number = 0_u64;
    loop {
        let path = folder.join(format!(".write-check-{number}"));
        match File::create_new(&path) {
            Ok(_) => return fs::remove_file(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                number = number.wrapping_add(1);
            }
            Err(error) => return Err(error),
        }
    }
}

fn data_folder_error(folder: &Path, source: io::Error) -> StartError {
    let path = folder.to_owned();
    match source.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            DataFolderError::NotWritable { path }.into()
        }
        _ => DataFolderError::Io { path, source }.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_on_a_read_only_file_system_counts_as_not_writable() {
        let error = data_folder_error(Path::new("/data"), io::ErrorKind::ReadOnlyFilesystem.into());
        assert!(
            matches!(
                &error,
                StartError::DataFolder(DataFolderError::NotWritable { path }) if path == "/data"
            ),
            "{error:?}"
        );
    }
}
