//! One game at a time for each data folder, across every launcher of this computer.
//!
//! The lock lies in the data folder itself, which the sandbox never shows, so the game cannot hold
//! or remove it.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

const FILE: &str = "game.lock";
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
    #[cfg_attr(
        windows,
        expect(
            dead_code,
            reason = "held for its lock alone, which ends when it closes"
        )
    )]
    file: File,
}

impl GameLock {
    /// `None` while another start holds it, in this launcher or another.
    pub(crate) fn take(data_folder: &Path) -> io::Result<Option<Self>> {
        let file = lock_file(data_folder, true)?;
        Ok(try_a_few_times(|| file.try_lock())?.then_some(Self { file }))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn check_location(&self, data_folder: &Path) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;

        let now = lock_file(data_folder, false)?.metadata()?;
        if self.identity()? != (now.dev(), now.ino()) {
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

    /// The lock for a process that is to hold it too.
    #[cfg(unix)]
    pub(super) fn share(&self) -> io::Result<OwnedFd> {
        self.file.try_clone().map(OwnedFd::from)
    }
}

/// Whether a game of this data folder runs now, started by this launcher or another. Only reads:
/// it is asked before the data folder is judged, so it writes nothing there, the lock included.
///
/// # Errors
///
/// When the lock in the data folder cannot be opened.
pub fn is_running(data_folder: &Path) -> io::Result<bool> {
    // A game that runs holds the lock's file, so a folder without one runs none.
    let file = match lock_file(data_folder, false) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        file => file?,
    };
    Ok(!try_a_few_times(|| file.try_lock_shared())?)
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

fn lock_file(data_folder: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(create)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    options.mode(0o600);
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::OFlags;
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
        options.custom_flags(i32::try_from(flags.bits()).expect("open flags fit an int"));
    }
    let file = options.open(data_folder.join(FILE))?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(io::Error::other("the game lock is not a private file"));
        }
    }
    Ok(file)
}
