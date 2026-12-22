//! One game at a time for each data folder, across every launcher of this computer.
//!
//! The lock lies in the data folder itself, which the sandbox never shows, so the game cannot hold
//! or remove it. A setup, a change of the mods and a look at the saves take it too, so two more
//! locks beside it say who has it: one that a game holds as long as the first, and one that a Play
//! holds from its setup on until it is over.

use std::fs::{File, TryLockError};
use std::io;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::path::Path;
use std::thread;
use std::time::Duration;

pub(crate) const FILE: &str = "game.lock";
const PLAYING: &str = "playing.lock";
const SETUP: &str = "setup.lock";
/// A process that another thread of the launcher forks holds a copy of the lock's file until it
/// starts its own program, a game for as long as it runs. A lock still taken after these tries is
/// a game's.
const TRIES: u32 = 20;
const BETWEEN_TRIES: Duration = Duration::from_millis(5);

/// Held while a game of this data folder runs; the system lets it go when the last process that
/// holds it ends: the launcher, and umu for a game without the sandbox, which outlives a launcher
/// that is killed. On Windows the launcher alone holds it, as its job ends the game with it.
#[derive(Debug)]
pub(crate) struct GameLock {
    file: File,
    /// Held by a game alone. It goes after `file`: a game that ends is never taken for a setup.
    playing: Option<File>,
}

impl GameLock {
    /// `None` while another start holds it, in this launcher or another.
    pub(crate) fn take(data_folder: &Path) -> io::Result<Option<Self>> {
        Self::acquire(open(data_folder, FILE, true)?)
    }

    /// As [`Self::take`], for the game itself: [`holder`] then names a game.
    pub(super) fn take_for_game(data_folder: &Path) -> io::Result<Option<Self>> {
        let Some(mut lock) = Self::take(data_folder)? else {
            return Ok(None);
        };
        lock.playing = locked(data_folder, PLAYING)?;
        Ok(lock.playing.is_some().then_some(lock))
    }

    pub(crate) fn acquire(file: File) -> io::Result<Option<Self>> {
        Ok(try_a_few_times(|| file.try_lock())?.then_some(Self {
            file,
            playing: None,
        }))
    }

    /// Keep the same file open through the handoff, not a lock on the next file of that name.
    pub(crate) fn release(self) -> io::Result<File> {
        self.file.unlock()?;
        Ok(self.file)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn check_location(&self, data_folder: &Path) -> io::Result<()> {
        if !crate::engine::saves::lock_matches(&data_folder.join(FILE), &self.file)? {
            return Err(io::Error::other("the game lock was replaced"));
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn identity(&self) -> io::Result<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;

        let held = self.file.metadata()?;
        Ok((held.dev(), held.ino()))
    }

    /// The lock's files for a process that is to hold it too.
    #[cfg(unix)]
    pub(super) fn share(&self) -> io::Result<Vec<OwnedFd>> {
        std::iter::once(&self.file)
            .chain(&self.playing)
            .map(|file| file.try_clone().map(OwnedFd::from))
            .collect()
    }
}

/// Says that a Play of this data folder is getting its game ready, until the file is closed: also
/// between the setup's end and the game's start, when nobody holds the [`GameLock`]. `None` while
/// another process says so.
pub(crate) fn mark_setup(data_folder: &Path) -> io::Result<Option<File>> {
    // [`holder`] takes a folder without this file for one that says nothing about its games.
    open(data_folder, PLAYING, true)?;
    locked(data_folder, SETUP)
}

fn locked(data_folder: &Path, name: &str) -> io::Result<Option<File>> {
    let file = open(data_folder, name, true)?;
    Ok(try_a_few_times(|| file.try_lock())?.then_some(file))
}

/// Who keeps a data folder from another Play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// A launcher that is not playing: it gets a game ready, or changes the mods or the saves.
    Setup,
    /// A game, also one whose launcher was killed.
    Game,
}

/// Who holds this data folder now, in this launcher or another; `None` when nobody does. A process
/// that was killed holds nothing. Only reads, as [`is_running`] does.
///
/// In a folder where no launcher made the locks that tell the two apart, whoever holds the game's
/// lock counts as a game.
///
/// # Errors
///
/// When a lock in the data folder cannot be opened.
pub fn holder(data_folder: &Path) -> io::Result<Option<Holder>> {
    let playing = is_held(data_folder, PLAYING)?;
    if playing == Some(true) {
        return Ok(Some(Holder::Game));
    }
    let setting_up = is_held(data_folder, SETUP)? == Some(true);
    let locked = setting_up || is_held(data_folder, FILE)? == Some(true);
    if !locked {
        // A Play lets go of its setup's lock only after its game took this one.
        let started = is_held(data_folder, PLAYING)? == Some(true);
        return Ok(started.then_some(Holder::Game));
    }
    // Asked again: the game can have started since the first look.
    Ok(Some(match is_held(data_folder, PLAYING)? {
        Some(true) => Holder::Game,
        None if !setting_up => Holder::Game,
        Some(false) | None => Holder::Setup,
    }))
}

/// Whether somebody holds this lock of the data folder; `None` when there is no such file.
fn is_held(data_folder: &Path, name: &str) -> io::Result<Option<bool>> {
    // Before the claim, the picker or XDG may still name the data folder through an alias.
    // Resolve that folder as State does, never the lock inside it.
    match std::fs::canonicalize(data_folder).and_then(|folder| open(&folder, name, false)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        file => {
            let file = file?;
            Ok(Some(!try_a_few_times(|| file.try_lock_shared())?))
        }
    }
}

/// Whether a game of this data folder runs now, or a launcher prepares or changes something for one;
/// [`holder`] tells them apart. Only reads: it is asked before the data folder is judged, so it
/// writes nothing there, the lock included.
///
/// # Errors
///
/// When the lock in the data folder cannot be opened.
pub fn is_running(data_folder: &Path) -> io::Result<bool> {
    // A game that runs holds the lock's file, so a folder without one runs none.
    Ok(is_held(data_folder, FILE)? == Some(true))
}

/// Whether the lock was taken.
fn try_a_few_times(mut lock: impl FnMut() -> Result<(), TryLockError>) -> io::Result<bool> {
    for _ in 1..TRIES {
        match lock() {
            Ok(()) => return Ok(true),
            Err(TryLockError::WouldBlock) => thread::sleep(BETWEEN_TRIES),
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    match lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn open(data_folder: &Path, name: &str, create: bool) -> io::Result<File> {
    crate::engine::saves::lock_file(&data_folder.join(name), create)
}

#[cfg(test)]
#[path = "../../../tests/unit/launch/lock.rs"]
mod tests;
