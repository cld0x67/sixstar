//! The backup's end and what a stopped replacement left.
//!
//! What a fresh window start does is told apart from what the new program's first usable state
//! does: the first cleans a temporary file and a record without a swap, never the backup of a
//! swap that happened; only the matching program at the recorded path, with the recorded SHA-256,
//! retires the backup, and only when its window calls [`first_usable_state`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::record::{self, Read as RecordRead, Record};
use super::{
    Found, Lock, flush_folder, lock_path, look, path_identity, plain_sha, remove_plain, sha_of,
    take_lock,
};
use crate::engine::update::install::Running;

/// Why a fresh window start could not clean what a stopped replacement left.
#[derive(Debug, thiserror::Error)]
pub enum CleanError {
    #[error("cannot clean up {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("the file {} is not one this launcher left: it is left in place", path.display())]
    Left { path: PathBuf },
    #[error(
        "cannot put the launcher back from {} to {}: {source}",
        backup.display(),
        path.display()
    )]
    Restore {
        backup: PathBuf,
        path: PathBuf,
        source: io::Error,
    },
}

/// Why the first usable state did not retire the backup.
#[derive(Debug, thiserror::Error)]
pub enum RetireError {
    #[error("the update record {} cannot be read: {source}", path.display())]
    RecordUnreadable { path: PathBuf, source: io::Error },
    #[error("the file {} is not a plain file: it is left in place", path.display())]
    NotRegular { path: PathBuf },
    #[error("the file {} is not the one this update kept: it is left in place", path.display())]
    Foreign { path: PathBuf },
    #[error("cannot read {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot remove {}: {source}", path.display())]
    Remove { path: PathBuf, source: io::Error },
}

fn clean_io(path: impl Into<PathBuf>, source: io::Error) -> CleanError {
    CleanError::Io {
        path: path.into(),
        source,
    }
}

/// Cleans up what a stopped replacement left: a temporary file of ours and a record without a
/// swap, by the record alone and never by a pattern. Called when a window starts, not by a helper
/// command. A swap that happened keeps its backup and record until [`first_usable_state`].
///
/// # Errors
///
/// A [`CleanError`] when a name the record gives holds something that is not a plain file, or a
/// file cannot be removed or put back.
pub fn window_started(config: &Path, running: &Running) -> Result<(), CleanError> {
    // Without a record there is nothing to clean; a fresh start writes nothing into the config
    // folder, not even the lock file.
    match record::read(config) {
        RecordRead::None | RecordRead::Unreadable(_) => return Ok(()),
        RecordRead::Some(_) => {}
    }
    let _lock = match take_lock(config).map_err(|source| clean_io(lock_path(config), source))? {
        Lock::Held(lock) => lock,
        // Another launcher is replacing its file: its record and temporary are its own.
        Lock::Busy => return Ok(()),
    };
    let record = match record::read(config) {
        // A record this launcher cannot read is never acted on.
        RecordRead::None | RecordRead::Unreadable(_) => return Ok(()),
        RecordRead::Some(record) => *record,
    };
    clean(config, &record, running)
}

fn clean(config: &Path, record: &Record, running: &Running) -> Result<(), CleanError> {
    let Some(folder) = record.path.parent() else {
        return Ok(());
    };
    let temp = record.temporary_path(folder);
    let backup = record.backup_path(folder);
    let at_path = path_identity(&record.path).map_err(|source| clean_io(&record.path, source))?;
    let running_at_path = at_path == Some(running.identity());
    let path_sha = if at_path.is_some() {
        if running_at_path {
            Some(
                sha_of(running.file())
                    .map_err(|source| clean_io(&record.path, source))?
                    .1,
            )
        } else {
            plain_sha(&record.path)
                .map_err(|source| clean_io(&record.path, source))?
                .map(|(_, sha256)| sha256)
        }
    } else {
        None
    };

    if at_path.is_some() && path_sha == Some(record.new_sha256) {
        // The swap is done and the new file lies at the path: the backup stays until that
        // program's window calls `first_usable_state`.
        return clean_when_new(config, record, folder, &temp, running, running_at_path);
    }

    if at_path.is_none() {
        // Windows between the two renames of the swap, or the path was taken away: put the
        // launcher back from its backup when the backup is ours.
        match look(&temp).map_err(|source| clean_io(&temp, source))? {
            Found::Other => return Err(CleanError::Left { path: temp }),
            Found::Missing | Found::Plain => {}
        }
        match look(&backup).map_err(|source| clean_io(&backup, source))? {
            Found::Missing => {}
            Found::Other => return Err(CleanError::Left { path: backup }),
            Found::Plain => {
                let kept = plain_sha(&backup)
                    .map_err(|source| clean_io(&backup, source))?
                    .map(|(_, sha256)| sha256);
                if kept != Some(record.old_sha256) {
                    return Err(CleanError::Left { path: backup });
                }
                fs::rename(&backup, &record.path).map_err(|source| CleanError::Restore {
                    backup: backup.clone(),
                    path: record.path.clone(),
                    source,
                })?;
            }
        }
        if matches!(
            look(&temp).map_err(|source| clean_io(&temp, source))?,
            Found::Plain
        ) {
            remove_plain(&temp).map_err(|source| clean_io(&temp, source))?;
        }
        let aside_gone = clear_aside(record, folder, running).map_err(clean_aside)?;
        flush_folder(folder).map_err(|source| clean_io(folder, source))?;
        if aside_gone {
            record::remove(config).map_err(|source| clean_io(record::path_in(config), source))?;
        }
        return Ok(());
    }

    // The path holds a plain file that is not the recorded new file.
    match look(&temp).map_err(|source| clean_io(&temp, source))? {
        Found::Missing => {
            // No stopped replacement before the swap. When the backup is still there the person
            // went back to it by hand: nothing is removed and the update is offered again.
            // Without a backup nothing of the run is left beside the path.
            if matches!(
                look(&backup).map_err(|source| clean_io(&backup, source))?,
                Found::Missing
            ) {
                clear_aside(record, folder, running).map_err(clean_aside)?;
                record::remove(config)
                    .map_err(|source| clean_io(record::path_in(config), source))?;
            }
            Ok(())
        }
        Found::Other => Err(CleanError::Left { path: temp }),
        Found::Plain => {
            // Stopped before the swap: remove what the run made, oldest first, so that a kill
            // during cleanup leaves a state the next start cleans again.
            let old_at_path = path_sha == Some(record.old_sha256);
            let mut keep_backup = false;
            match look(&backup).map_err(|source| clean_io(&backup, source))? {
                Found::Missing => {}
                Found::Plain => {
                    let kept = plain_sha(&backup)
                        .map_err(|source| clean_io(&backup, source))?
                        .map(|(_, sha256)| sha256);
                    if kept == Some(record.old_sha256) {
                        if old_at_path {
                            remove_plain(&backup).map_err(|source| clean_io(&backup, source))?;
                        } else {
                            // The old bytes no longer lie at the path: this is their only copy.
                            keep_backup = true;
                        }
                    }
                }
                // A link or another file under our backup name is left alone; when the old bytes
                // are gone from the path too, the record stays with it.
                Found::Other => keep_backup = !old_at_path,
            }
            remove_plain(&temp).map_err(|source| clean_io(&temp, source))?;
            clear_aside(record, folder, running).map_err(clean_aside)?;
            flush_folder(folder).map_err(|source| clean_io(folder, source))?;
            if !keep_backup {
                record::remove(config)
                    .map_err(|source| clean_io(record::path_in(config), source))?;
            }
            Ok(())
        }
    }
}

/// The new file is at the path: the backup and the record stay for its first usable state. A
/// temporary copy of the new bytes left by a stopped run is ours; anything else under our names
/// is left in place.
fn clean_when_new(
    config: &Path,
    record: &Record,
    folder: &Path,
    temp: &Path,
    running: &Running,
    running_at_path: bool,
) -> Result<(), CleanError> {
    match look(temp).map_err(|source| clean_io(temp, source))? {
        Found::Missing => {}
        Found::Other => {
            return Err(CleanError::Left {
                path: temp.to_owned(),
            });
        }
        Found::Plain => {
            let kept = plain_sha(temp)
                .map_err(|source| clean_io(temp, source))?
                .map(|(_, sha256)| sha256);
            if kept == Some(record.new_sha256) {
                remove_plain(temp).map_err(|source| clean_io(temp, source))?;
            } else {
                return Err(CleanError::Left {
                    path: temp.to_owned(),
                });
            }
        }
    }
    let aside_gone = clear_aside(record, folder, running).map_err(clean_aside)?;
    let backup_missing = matches!(
        look(&record.backup_path(folder)).map_err(|source| clean_io(folder, source))?,
        Found::Missing
    );
    if backup_missing && aside_gone && running_at_path {
        // Nothing is left for this program's first usable state to retire.
        record::remove(config).map_err(|source| clean_io(record::path_in(config), source))?;
    }
    Ok(())
}

enum AsideFailure {
    Left(PathBuf),
    Io(PathBuf, io::Error),
}

/// Removes the aside file a record names, when it is a plain file of this launcher's own that is
/// not the running file. Says whether it is gone (`false` while another program still holds it).
fn clear_aside(record: &Record, folder: &Path, running: &Running) -> Result<bool, AsideFailure> {
    let Some(path) = record.aside_path(folder) else {
        return Ok(true);
    };
    match look(&path).map_err(|source| AsideFailure::Io(path.clone(), source))? {
        Found::Missing => return Ok(true),
        Found::Other => return Err(AsideFailure::Left(path)),
        Found::Plain => {}
    }
    if record.aside_sha256.is_none() {
        return Err(AsideFailure::Left(path));
    }
    if path_identity(&path).map_err(|source| AsideFailure::Io(path.clone(), source))?
        == Some(running.identity())
    {
        // The running program itself is that file: it is not ours to remove.
        return Ok(false);
    }
    let kept = plain_sha(&path)
        .map_err(|source| AsideFailure::Io(path.clone(), source))?
        .map(|(_, sha256)| sha256);
    if kept != record.aside_sha256 {
        return Err(AsideFailure::Left(path));
    }
    match remove_plain(&path) {
        Ok(()) => Ok(true),
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(super::SHARING_VIOLATION) => Ok(false),
        Err(source) => Err(AsideFailure::Io(path, source)),
    }
}

fn clean_aside(failure: AsideFailure) -> CleanError {
    match failure {
        AsideFailure::Left(path) => CleanError::Left { path },
        AsideFailure::Io(path, source) => CleanError::Io { path, source },
    }
}

fn retire_aside(failure: AsideFailure) -> RetireError {
    match failure {
        AsideFailure::Left(path) => RetireError::Foreign { path },
        AsideFailure::Io(path, source) => RetireError::Io { path, source },
    }
}

/// The window's first usable state: its first screen after the system check, painted. Removes the
/// backup an update kept, and then the record, only when this program is the file at the recorded
/// path with the recorded SHA-256. No helper command and no window that closes before this state
/// calls it.
///
/// # Errors
///
/// A [`RetireError`] when the record cannot be read, or a name the record gives is not the plain
/// file this update kept; that file and the record stay.
pub fn first_usable_state(config: &Path, running: &Running) -> Result<(), RetireError> {
    match record::read(config) {
        RecordRead::None => return Ok(()),
        RecordRead::Unreadable(source) => {
            return Err(RetireError::RecordUnreadable {
                path: record::path_in(config),
                source,
            });
        }
        RecordRead::Some(_) => {}
    }
    let _lock = match take_lock(config).map_err(|source| RetireError::Io {
        path: lock_path(config),
        source,
    })? {
        Lock::Held(lock) => lock,
        Lock::Busy => return Ok(()),
    };
    let record = match record::read(config) {
        RecordRead::None => return Ok(()),
        RecordRead::Unreadable(source) => {
            return Err(RetireError::RecordUnreadable {
                path: record::path_in(config),
                source,
            });
        }
        RecordRead::Some(record) => *record,
    };
    let Some(folder) = record.path.parent() else {
        return Ok(());
    };
    // Only the program that is the file at the recorded path, with the recorded SHA-256.
    let at_path = path_identity(&record.path).map_err(|source| RetireError::Io {
        path: record.path.clone(),
        source,
    })?;
    if at_path != Some(running.identity()) {
        return Ok(());
    }
    let (_, sha256) = sha_of(running.file()).map_err(|source| RetireError::Io {
        path: record.path.clone(),
        source,
    })?;
    if sha256 != record.new_sha256 {
        return Ok(());
    }
    let backup = record.backup_path(folder);
    match look(&backup).map_err(|source| RetireError::Io {
        path: backup.clone(),
        source,
    })? {
        Found::Missing => {}
        Found::Other => return Err(RetireError::NotRegular { path: backup }),
        Found::Plain => {
            let kept = plain_sha(&backup)
                .map_err(|source| RetireError::Io {
                    path: backup.clone(),
                    source,
                })?
                .map(|(_, sha256)| sha256);
            if kept != Some(record.old_sha256) {
                return Err(RetireError::Foreign { path: backup });
            }
            remove_plain(&backup).map_err(|source| RetireError::Remove {
                path: backup.clone(),
                source,
            })?;
        }
    }
    let aside_gone = clear_aside(&record, folder, running).map_err(retire_aside)?;
    if !aside_gone {
        // The old process still holds its file: the record stays for the next window start.
        return Ok(());
    }
    flush_folder(folder).map_err(|source| RetireError::Io {
        path: folder.to_owned(),
        source,
    })?;
    record::remove(config).map_err(|source| RetireError::Remove {
        path: record::path_in(config),
        source,
    })?;
    Ok(())
}
