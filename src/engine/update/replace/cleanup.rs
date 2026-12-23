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
#[cfg(not(windows))]
use super::{flush_file, flush_rename};
#[cfg(not(windows))]
use crate::engine::update::install::open_plain;
use crate::engine::update::install::{Entry, Running, entry_at, identity_of};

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
/// command. A swap that happened keeps its backup and record until [`first_usable_state`]. Gives
/// back the running file as it now stands: at the recorded path when the backup was put back
/// there, and unchanged otherwise.
///
/// # Errors
///
/// A [`CleanError`] when a name the record gives holds something that is not a plain file, when
/// the recorded path holds a link, a folder or a device, or a file cannot be removed or put back.
pub fn window_started(config: &Path, running: &Running) -> Result<Running, CleanError> {
    // Without a record there is nothing to clean; a fresh start writes nothing into the config
    // folder, not even the lock file.
    match record::read(config) {
        RecordRead::None | RecordRead::Unreadable { .. } => return same_running(running),
        RecordRead::Some(_) => {}
    }
    let _lock = match take_lock(config).map_err(|source| clean_io(lock_path(config), source))? {
        Lock::Held(lock) => lock,
        // Another launcher is replacing its file: its record and temporary are its own.
        Lock::Busy => return same_running(running),
    };
    let record = match record::read(config) {
        // A record this launcher cannot read is never acted on.
        RecordRead::None | RecordRead::Unreadable { .. } => return same_running(running),
        RecordRead::Some(record) => *record,
    };
    clean(config, &record, running)
}

/// Another handle on the same running file, at the same path.
fn same_running(running: &Running) -> Result<Running, CleanError> {
    running
        .at_same(running.path().to_owned())
        .map_err(|source| clean_io(running.path(), source))
}

fn clean(config: &Path, record: &Record, running: &Running) -> Result<Running, CleanError> {
    let Some(folder) = record.path.parent() else {
        return same_running(running);
    };
    let temp = record.temporary_path(folder);
    let backup = record.backup_path(folder);
    let at_path = match entry_at(&record.path).map_err(|source| clean_io(&record.path, source))? {
        Entry::Missing => None,
        // A link, a folder, a device or anything else that is not a plain file at the recorded
        // path is not a missing path: it is left in place with the backup and the record.
        Entry::Other => {
            return Err(CleanError::Left {
                path: record.path.clone(),
            });
        }
        Entry::Plain(file) => Some(file),
    };
    let at_path_identity = match &at_path {
        Some(file) => Some(identity_of(file).map_err(|source| clean_io(&record.path, source))?),
        None => None,
    };
    let running_at_path = at_path_identity == Some(running.identity());
    let path_sha = match &at_path {
        Some(_) if running_at_path => Some(
            sha_of(running.file())
                .map_err(|source| clean_io(&record.path, source))?
                .1,
        ),
        Some(file) => Some(
            sha_of(file)
                .map_err(|source| clean_io(&record.path, source))?
                .1,
        ),
        None => None,
    };

    if at_path.is_some() && path_sha == Some(record.new_sha256) {
        // The swap is done and the new file lies at the path: the backup stays until that
        // program's window calls `first_usable_state`.
        clean_when_new(config, record, folder, &temp, running, running_at_path)?;
        return same_running(running);
    }

    if at_path.is_none() && matches!(look(folder), Ok(Found::Missing)) {
        // The drive is away: the record alone names what waits on it.
        return same_running(running);
    }

    if at_path.is_none() {
        // Windows between the two renames of the swap, or the path was taken away: put the
        // launcher back from its backup when the backup is ours.
        match look(&temp).map_err(|source| clean_io(&temp, source))? {
            Found::Other => return Err(CleanError::Left { path: temp }),
            Found::Missing | Found::Plain => {}
        }
        let mut restored_running = false;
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
                restored_running = path_identity(&backup)
                    .map_err(|source| clean_io(&backup, source))?
                    == Some(running.identity());
                // The temporary file leaves the disk first. A power cut after the restored file's
                // flush below can leave the launcher under both names on FAT, and a next start
                // that finds a temporary file would remove the backup, and the launcher's bytes
                // with it. Without one it removes nothing.
                #[cfg(not(windows))]
                if matches!(
                    look(&temp).map_err(|source| clean_io(&temp, source))?,
                    Found::Plain
                ) {
                    remove_plain(&temp).map_err(|source| clean_io(&temp, source))?;
                    flush_folder(folder).map_err(|source| clean_io(folder, source))?;
                }
                fs::rename(&backup, &record.path).map_err(|source| CleanError::Restore {
                    backup: backup.clone(),
                    path: record.path.clone(),
                    source,
                })?;
                // The file before the folder, the other way round than `flush_rename`: nothing lay
                // at the path, so the folder alone would leave an unfinished launcher there and no
                // backup.
                #[cfg(not(windows))]
                {
                    let flushed = if restored_running {
                        flush_file(running.file(), &record.path)
                    } else {
                        match open_plain(&record.path) {
                            Ok(Some(file)) => flush_file(&file, &record.path),
                            Ok(None) => Ok(()),
                            Err(source) => Err(source),
                        }
                    };
                    flushed.map_err(|source| clean_io(&record.path, source))?;
                }
            }
        }
        if matches!(
            look(&temp).map_err(|source| clean_io(&temp, source))?,
            Found::Plain
        ) {
            remove_plain(&temp).map_err(|source| clean_io(&temp, source))?;
        }
        let aside_gone = clear_aside(record, folder, running).map_err(clean_aside)?;
        let staging_gone = clear_staging(record, folder).map_err(clean_aside)?;
        flush_folder(folder).map_err(|source| clean_io(folder, source))?;
        if aside_gone && staging_gone {
            record::remove(config).map_err(|source| clean_io(record::path_in(config), source))?;
        }
        let at = if restored_running {
            record.path.clone()
        } else {
            running.path().to_owned()
        };
        return running
            .at_same(at)
            .map_err(|source| clean_io(running.path(), source));
    }

    // The path holds a plain file that is not the recorded new file.
    match look(&temp).map_err(|source| clean_io(&temp, source))? {
        Found::Missing => {
            // No stopped replacement before the swap. When the backup is still there the person
            // went back to it by hand: nothing is removed and the update is offered again.
            // Without a backup nothing of the run is left beside the path. A backup that is a
            // second name of the file at the path is what a stopped run left: removing it loses
            // no bytes, and leaving it would make the launcher look hard-linked for good.
            let backup_gone = match look(&backup).map_err(|source| clean_io(&backup, source))? {
                Found::Missing => true,
                Found::Plain
                    if at_path_identity.is_some()
                        && path_identity(&backup)
                            .map_err(|source| clean_io(&backup, source))?
                            == at_path_identity =>
                {
                    remove_plain(&backup).map_err(|source| clean_io(&backup, source))?;
                    true
                }
                Found::Plain | Found::Other => false,
            };
            if backup_gone {
                let aside_gone = clear_aside(record, folder, running).map_err(clean_aside)?;
                let staging_gone = clear_staging(record, folder).map_err(clean_aside)?;
                flush_folder(folder).map_err(|source| clean_io(folder, source))?;
                if aside_gone && staging_gone {
                    record::remove(config)
                        .map_err(|source| clean_io(record::path_in(config), source))?;
                }
            }
            same_running(running)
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
                    let same_as_path = at_path_identity.is_some()
                        && path_identity(&backup).map_err(|source| clean_io(&backup, source))?
                            == at_path_identity;
                    if same_as_path {
                        // A second name of the file at the path: no bytes are lost by removing it.
                        remove_plain(&backup).map_err(|source| clean_io(&backup, source))?;
                    } else {
                        let kept = plain_sha(&backup)
                            .map_err(|source| clean_io(&backup, source))?
                            .map(|(_, sha256)| sha256);
                        if kept == Some(record.old_sha256) {
                            if old_at_path {
                                remove_plain(&backup)
                                    .map_err(|source| clean_io(&backup, source))?;
                            } else {
                                // The old bytes no longer lie at the path: this is their only copy.
                                keep_backup = true;
                            }
                        }
                    }
                }
                // A link or another file under our backup name is left alone; when the old bytes
                // are gone from the path too, the record stays with it.
                Found::Other => keep_backup = !old_at_path,
            }
            remove_plain(&temp).map_err(|source| clean_io(&temp, source))?;
            let aside_gone = clear_aside(record, folder, running).map_err(clean_aside)?;
            let staging_gone = clear_staging(record, folder).map_err(clean_aside)?;
            flush_folder(folder).map_err(|source| clean_io(folder, source))?;
            if !keep_backup && aside_gone && staging_gone {
                record::remove(config)
                    .map_err(|source| clean_io(record::path_in(config), source))?;
            }
            same_running(running)
        }
    }
}

/// Removes the staging file a record names (a copy of the backup being made), when a plain file
/// lies there. Anything else under that name is left in place. Says whether it is gone.
fn clear_staging(record: &Record, folder: &Path) -> Result<bool, AsideFailure> {
    let Some(path) = record.staging_path(folder) else {
        return Ok(true);
    };
    match look(&path).map_err(|source| AsideFailure::Io(path.clone(), source))? {
        Found::Missing => return Ok(true),
        Found::Other => return Err(AsideFailure::Left(path)),
        Found::Plain => {}
    }
    match remove_plain(&path) {
        Ok(()) => Ok(true),
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(super::SHARING_VIOLATION) => Ok(false),
        Err(source) => Err(AsideFailure::Io(path, source)),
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
    let staging_gone = clear_staging(record, folder).map_err(clean_aside)?;
    let backup_missing = matches!(
        look(&record.backup_path(folder)).map_err(|source| clean_io(folder, source))?,
        Found::Missing
    );
    if backup_missing && aside_gone && staging_gone && running_at_path {
        // Nothing is left for this program's first usable state to retire.
        flush_folder(folder).map_err(|source| clean_io(folder, source))?;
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

fn retire_staging(failure: AsideFailure) -> RetireError {
    match failure {
        AsideFailure::Left(path) => RetireError::NotRegular { path },
        AsideFailure::Io(path, source) => RetireError::Io { path, source },
    }
}

/// The window's first usable state: its first screen after the system check, painted. Removes the
/// backup an update kept, and then the record, only when this program is the file at the recorded
/// path with the recorded SHA-256. No helper command and no window that closes before this state
/// calls it, nor one that could not open its settings, as beside another open window: that one is
/// not usable yet, and this function cannot tell.
///
/// # Errors
///
/// A [`RetireError`] when the record cannot be read, or a name the record gives is not the plain
/// file this update kept; that file and the record stay.
pub fn first_usable_state(config: &Path, running: &Running) -> Result<(), RetireError> {
    match record::read(config) {
        RecordRead::None => return Ok(()),
        RecordRead::Unreadable { source, .. } => {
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
        RecordRead::Unreadable { source, .. } => {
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
    // The new file must be on the disk under this name alone before the backup goes, also when the
    // old launcher was stopped before it flushed its swap. A failure of either flush keeps the
    // backup and the record for the next start to try again; the update itself already finished.
    #[cfg(not(windows))]
    if flush_rename(running.file(), &record.path).is_err() {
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
            // A second name of this very file, linked while another launcher swapped it in: no
            // bytes are lost with it, and it would keep this file from ever replacing itself.
            let same = path_identity(&backup).map_err(|source| RetireError::Io {
                path: backup.clone(),
                source,
            })? == at_path;
            if kept != Some(record.old_sha256) && !same {
                return Err(RetireError::Foreign { path: backup });
            }
            remove_plain(&backup).map_err(|source| RetireError::Remove {
                path: backup.clone(),
                source,
            })?;
        }
    }
    let aside_gone = clear_aside(&record, folder, running).map_err(retire_aside)?;
    let staging_gone = clear_staging(&record, folder).map_err(retire_staging)?;
    if !aside_gone || !staging_gone {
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
