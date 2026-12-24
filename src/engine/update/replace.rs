//! The launcher replaces its own file with the signed bytes of a newer version.
//!
//! The steps are those of `docs/research/v1/self-update.md`: the click names a launcher offer the
//! list in use still names; a lock beside the settings keeps a second launcher out; the new file
//! is downloaded through [`fetch`](crate::engine::fetch) and written beside the running one under
//! a temporary name of our own; a backup name is taken for the old file; a record in the config
//! folder names both; then one rename puts the new file at the path. The record is written before
//! the temporary file and the backup exist, so that a kill at any step leaves what a fresh window
//! start cleans by that record alone.

mod cleanup;
pub(super) mod record;

pub use cleanup::{CleanError, RetireError, first_usable_state, window_started};

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

#[cfg(not(windows))]
use rustix::fs::{CWD, RenameFlags, renameat_with};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

use aws_lc_rs::digest;

use super::Updates;
use super::install::{
    Entry, Identity, Installation, Running, Unclear, entry_at, identity_of, open_plain,
    path_identity, read_at,
};
use super::launcher::{self, LauncherError};
use super::versions::{OWN_VERSION, SYSTEM, is_newer};
use crate::engine::fetch::{Cancel, FetchError, Progress, Sha256};
use crate::engine::host_environment;
use crate::engine::list;
use crate::engine::state::DataFolder;

const LOCK_FILE: &str = "self-update.lock";
/// More backup names beside one file than this are not looked past.
const MOST_BACKUPS: u32 = 100;
/// `ERROR_SHARING_VIOLATION` of Windows: another program still holds the file.
#[cfg(windows)]
pub(super) const SHARING_VIOLATION: i32 = 32;

/// The newer launcher the list in use names for this system, as one click names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherOffer {
    /// The serial of the list that named it.
    pub serial: u64,
    pub version: String,
    /// Bytes to download.
    pub size: u64,
    pub sha256: Sha256,
}

/// The file at `path` is now `version`, and the old one was kept as its backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub version: String,
    pub path: PathBuf,
}

/// Which step of the replacement failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceStep {
    Offer,
    Lock,
    Download,
    Record,
    Temporary,
    Backup,
    Swap,
}

impl fmt::Display for ReplaceStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Offer => "the offer check",
            Self::Lock => "the lock",
            Self::Download => "the download",
            Self::Record => "writing the update record",
            Self::Temporary => "writing the new file",
            Self::Backup => "making the backup",
            Self::Swap => "the swap",
        })
    }
}

/// Why the launcher did not replace its own file. On every failure but [`Self::Displaced`] and
/// [`Self::AlreadyReplaced`] the old file stays at its path, and what the run made is removed.
#[derive(Debug, thiserror::Error)]
pub enum ReplaceError {
    #[error("the launcher offer changed since it was shown: check for updates again")]
    OfferChanged,
    #[error("this SixStar installation cannot replace itself")]
    NotReplaceable { installation: Installation },
    #[error("another SixStar update is under way: wait for it to finish")]
    UnderWay,
    #[error("cannot open the update lock {}: {source}", path.display())]
    Lock { path: PathBuf, source: io::Error },
    #[error(
        "another SixStar at {} has an update pending: start it once and try again",
        path.display()
    )]
    PendingElsewhere { path: PathBuf },
    #[error("the update record {} cannot be read: {source}", path.display())]
    RecordUnreadable {
        path: PathBuf,
        /// A newer launcher wrote it: it is not damaged.
        newer: bool,
        source: io::Error,
    },
    #[error("cannot read the running file {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("the launcher file {} changed while updating: it was moved or replaced by another program", path.display())]
    PathChanged { path: PathBuf },
    /// Another launcher already put the listed update at the running file's path: nothing was
    /// downloaded or swapped by this run, and the record written for it lets Relaunch start it.
    #[error(
        "the listed update {version} already lies at {}: another launcher put it there",
        path.display()
    )]
    AlreadyReplaced { path: PathBuf, version: String },
    #[error("the temporary name {} is taken: it is left in place", path.display())]
    TemporaryTaken { path: PathBuf },
    #[error("the new file at {} changed before the swap: nothing was replaced", path.display())]
    TemporaryChanged { path: PathBuf },
    #[error("the disk is full while writing {}: nothing was replaced", path.display())]
    DiskFull { path: PathBuf },
    #[error("{} is not writable: check its permissions and try again", path.display())]
    NotWritable { path: PathBuf },
    #[error("the bytes written to {} do not match the signed list: nothing was replaced", path.display())]
    WrongBytes { path: PathBuf },
    #[error("cannot download the new launcher: {0}")]
    Download(#[source] Box<LauncherError>),
    /// Windows: the old file was moved off its path for the swap and could not be moved back.
    #[error(
        "the old launcher lies at {} and could not be moved back to {}: {source}",
        kept.display(),
        path.display()
    )]
    Displaced {
        path: PathBuf,
        kept: PathBuf,
        source: Box<Self>,
    },
    #[error("{step} failed at {}: {source}", path.display())]
    Io {
        step: ReplaceStep,
        path: PathBuf,
        source: io::Error,
    },
}

/// Why the launcher did not start the new file.
#[derive(Debug, thiserror::Error)]
pub enum RelaunchError {
    #[error("no SixStar update is waiting to be started")]
    NoRecord,
    #[error("the update record {} cannot be read: {source}", path.display())]
    RecordUnreadable { path: PathBuf, source: io::Error },
    #[error("the file at {} is not the update this launcher put there", path.display())]
    Changed { path: PathBuf },
    #[error("nothing lies at {}, where this launcher put the update", path.display())]
    Missing { path: PathBuf },
    #[error("cannot read the new launcher at {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot start {}: {source}", path.display())]
    Spawn { path: PathBuf, source: io::Error },
}

/// What the replacement under way tells the window while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceProgress {
    /// How far its download is.
    Download(Progress),
    /// The swap is about to begin: a cancel no longer stops the replacement.
    Swapping,
}

/// Shared between a replacement and the window that started it. A window whose replacement has not
/// reached its swap stops it with the cancel and closes at once; once the swap began, the window
/// waits for it to end before the program can end, so that on Windows nothing lies at the launcher's
/// path between the swap's two renames.
#[derive(Clone, Debug, Default)]
pub struct SwapGate {
    phase: Arc<SwapPhase>,
}

#[derive(Debug, Default)]
struct SwapPhase {
    state: Mutex<SwapState>,
    ended: Condvar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum SwapState {
    #[default]
    Before,
    Begun,
    Done,
}

impl SwapGate {
    /// Waits until a swap that began has ended and says whether one began; returns at once when the
    /// replacement never reached its swap. Nothing in the program bounds a swap whose disk call
    /// hangs: a timeout there could end the program between the two renames.
    pub fn wait(&self) -> bool {
        let mut state = self.lock();
        while *state == SwapState::Begun {
            state = self
                .phase
                .ended
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *state != SwapState::Before
    }

    /// Begins the swap of a replacement that was not cancelled, and keeps it begun until the guard
    /// drops; `None` when a cancel came first.
    pub(crate) fn begin(&self, cancel: &Cancel) -> Option<Swapping<'_>> {
        let mut state = self.lock();
        if cancel.is_cancelled() {
            return None;
        }
        *state = SwapState::Begun;
        Some(Swapping(self))
    }

    fn lock(&self) -> MutexGuard<'_, SwapState> {
        self.phase
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// The swap under way, ended when it drops.
pub(crate) struct Swapping<'a>(&'a SwapGate);

impl Drop for Swapping<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        *state = SwapState::Done;
        self.0.phase.ended.notify_all();
    }
}

/// A place a test stops the replacement dead, as a power cut does, or makes one step fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// Step 1: the list in use still names the clicked offer.
    Offered,
    /// Step 2: the lock is held.
    Locked,
    /// Step 3: the new file is downloaded.
    Downloaded,
    /// The record is on the disk.
    Recorded,
    /// The temporary file is written and flushed, before it is checked again.
    Written,
    /// The temporary file's size and SHA-256 match the offer.
    Temporary,
    /// Step 4: the backup name is taken and, where a link or copy works, the backup lies there.
    Backup,
    /// The backup link is about to be made: an error here counts as its failure.
    #[cfg(not(windows))]
    Linked,
    /// The backup is being copied under its staging name, before it takes the backup's name.
    #[cfg(not(windows))]
    BackupCopy,
    /// Just before the swap, after the old file was checked at its path once more.
    BeforeSwap,
    /// A file was flushed to the disk; an error here counts as the flush failing.
    Flushed,
    /// Linux: a folder was flushed to the disk; an error here counts as the flush failing.
    #[cfg(target_os = "linux")]
    FolderFlushed,
    /// Windows: the old file was renamed to its backup or aside name, before the new one takes
    /// its place.
    #[cfg(windows)]
    Aside,
    /// Windows: the new file is about to be renamed to the path; an error here fails that rename.
    #[cfg(windows)]
    SecondSwap,
    /// Step 6: the new file is at the path.
    Swapped,
}

#[cfg(not(test))]
mod hook {
    use std::io;
    use std::path::Path;

    use super::Step;

    #[expect(
        clippy::unnecessary_wraps,
        reason = "the test hook's signature returns a result; the released build has no hook"
    )]
    pub(super) fn at(_step: Step, _path: &Path) -> io::Result<()> {
        Ok(())
    }
}

// The replacement lock keeps a second launcher from replacing a file at the same moment.
#[derive(Debug)]
pub(super) struct HeldLock {
    _file: File,
}

/// Whether the replacement lock was free.
pub(super) enum Lock {
    Held(HeldLock),
    Busy,
}

pub(super) fn lock_path(config: &Path) -> PathBuf {
    config.join(LOCK_FILE)
}

/// Takes the lock beside the launcher's settings, or says that another launcher holds it. The
/// lock file stays after it is let go, so two queued launchers never hold a lock on different
/// files of the same name.
pub(super) fn take_lock(config: &Path) -> io::Result<Lock> {
    fs::create_dir_all(config)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    options.mode(0o600);
    let file = options.open(lock_path(config))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock::Held(HeldLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(Lock::Busy),
        Err(TryLockError::Error(source)) => Err(source),
    }
}

/// What lies under a name.
pub(super) enum Found {
    Missing,
    Plain,
    Other,
}

/// Whether a plain file, nothing, or something else (a link, a folder, a device) lies at `path`.
/// A link is never followed here.
pub(super) fn look(path: &Path) -> io::Result<Found> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Found::Missing),
        Err(error) => Err(error),
        Ok(metadata) if metadata.is_file() => Ok(Found::Plain),
        Ok(_) => Ok(Found::Other),
    }
}

/// The size and SHA-256 of the plain file at `path`, or `None` when nothing plain lies there.
pub(super) fn plain_sha(path: &Path) -> io::Result<Option<(u64, Sha256)>> {
    match open_plain(path)? {
        Some(file) => sha_of(&file).map(Some),
        None => Ok(None),
    }
}

/// The size and SHA-256 of an open file, read from its start wherever the handle points.
pub(super) fn sha_of(file: &File) -> io::Result<(u64, Sha256)> {
    let mut hasher = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0_u8; 64 << 10];
    let mut offset = 0_u64;
    loop {
        let read = read_at(file, &mut buffer, offset)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        offset = offset
            .checked_add(read as u64)
            .ok_or_else(|| io::Error::other("the file is larger than its size counts"))?;
    }
    let digest: [u8; 32] = hasher
        .finish()
        .as_ref()
        .try_into()
        .map_err(|_| io::Error::other("a SHA-256 is 32 bytes"))?;
    Ok((offset, Sha256::from(digest)))
}

/// Returns once the folder's own list of names is on the disk, a rename in it included. On macOS
/// and Windows a folder cannot be flushed; the files' bytes are on the disk by then.
#[cfg_attr(
    not(target_os = "linux"),
    expect(
        clippy::unnecessary_wraps,
        reason = "the callers keep one shape; only Linux flushes a folder"
    )
)]
pub(super) fn flush_folder(folder: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        File::open(folder)?.sync_all()?;
        hook::at(Step::FolderFlushed, folder)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = folder;
        Ok(())
    }
}

/// Returns once the bytes of `file`, which lies at `path`, are on the disk.
pub(super) fn flush_file(file: &File, path: &Path) -> io::Result<()> {
    file.sync_all()?;
    hook::at(Step::Flushed, path)
}

/// Returns once the rename that gave `file` the name `path` is on the disk: the folder first, and
/// the file only after it.
///
/// FAT writes the entry at `path` with the file, and the removal of the name before it with the
/// folder. A power cut after the file alone leaves its bytes under both names, and removing the
/// old name then frees them for `path` too (measured 2026-12-23, FAT32 on Linux). A cut after the
/// folder alone leaves at `path` what the rename replaced, whole while a program holds it open, or
/// an unfinished file where nothing lay. A journal writes both names in one step.
#[cfg(not(windows))]
pub(super) fn flush_rename(file: &File, path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        flush_folder(folder)?;
    }
    flush_file(file, path)
}

/// Removes a plain file this launcher made: on Windows a read-only mark is cleared first, and a
/// file a scanner or an exiting program still holds is tried again for a short while.
#[cfg_attr(
    windows,
    expect(
        clippy::permissions_set_readonly_false,
        reason = "Windows only: clears the read-only attribute before removing a backup"
    )
)]
pub(super) fn remove_plain(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        if let Ok(metadata) = fs::symlink_metadata(path)
            && metadata.is_file()
            && metadata.permissions().readonly()
        {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
        }
        crate::engine::saves::while_in_use(path, || fs::remove_file(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

/// Windows keeps a read-only file from being renamed: clears the mark on the launcher that is
/// about to be moved aside or replaced.
#[cfg(windows)]
#[expect(
    clippy::permissions_set_readonly_false,
    reason = "Windows only: clears the read-only attribute of the launcher being replaced"
)]
fn make_renamable(path: &Path) -> io::Result<()> {
    if let Ok(metadata) = fs::symlink_metadata(path)
        && metadata.is_file()
        && metadata.permissions().readonly()
    {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// Moves the old launcher back to its path. Windows refuses while a scanner looks at the file it was
/// just moved to, and until this works nothing lies at the path: it is tried again for a while.
fn put_back(moved: &Path, path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(moved, || fs::rename(moved, path))
    }
    #[cfg(not(windows))]
    {
        fs::rename(moved, path)
    }
}

/// The backup name that is free beside `path`: `<name>.old`, then `<name>.old.1` and so on, as
/// `state.rs` takes another name beside a person's own file. A foreign file of a name, or of the
/// name a copy of the backup is made under, is left alone.
pub(super) fn choose_backup_name(folder: &Path, path: &Path) -> io::Result<OsString> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(ErrorKind::InvalidInput, "the launcher's path has no name")
    })?;
    let mut counter = 0_u32;
    loop {
        let mut candidate = name.to_os_string();
        candidate.push(".old");
        if counter > 0 {
            candidate.push(format!(".{counter}"));
        }
        let free = |name: PathBuf| match fs::symlink_metadata(name) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error),
            Ok(_) => Ok(false),
        };
        if free(folder.join(&candidate))? && free(folder.join(backup_staging_name(&candidate)))? {
            return Ok(candidate);
        }
        counter = counter
            .checked_add(1)
            .filter(|number| *number <= MOST_BACKUPS)
            .ok_or_else(|| {
                io::Error::new(
                    ErrorKind::AlreadyExists,
                    "every backup name beside the launcher is taken",
                )
            })?;
    }
}

/// The name a copy of the backup named `backup` is made under before it takes that name: the
/// backup's name with `.part` after it.
pub(super) fn backup_staging_name(backup: &OsStr) -> OsString {
    let mut name = backup.to_os_string();
    name.push(".part");
    name
}

/// The fixed temporary name of ours beside `path`: `<name>.new`.
pub(super) fn temporary_name(path: &Path) -> Option<OsString> {
    let mut name = path.file_name()?.to_os_string();
    name.push(".new");
    Some(name)
}

/// The address of the stand-in host the tests name in their signed lists.
#[cfg(test)]
const TEST_HOST: &str = "https://sixstar.example/";

/// The same launcher file, addressed to the local stand-in server of the tests.
#[cfg(test)]
fn to_door(file: &list::File, door: std::net::SocketAddr) -> list::File {
    let mut file = file.clone();
    for address in &mut file.addresses {
        if let Some(path) = address.strip_prefix(TEST_HOST) {
            *address = format!("http://{door}/{path}");
        }
    }
    file
}

fn step_error(step: ReplaceStep, path: PathBuf, source: io::Error) -> ReplaceError {
    match source.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ReplaceError::DiskFull { path },
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            ReplaceError::NotWritable { path }
        }
        _ => ReplaceError::Io { step, path, source },
    }
}

fn at_step(step: ReplaceStep, point: Step, path: &Path) -> Result<(), ReplaceError> {
    hook::at(point, path).map_err(|source| step_error(step, path.to_owned(), source))
}

fn verify_running(
    path: &Path,
    running: &Running,
    clicked: &LauncherOffer,
) -> Result<(), ReplaceError> {
    let at_path = path_identity(path).unwrap_or(None);
    if at_path == Some(running.identity()) {
        Ok(())
    } else if let Some(listed) = listed_at(path, clicked) {
        Err(listed)
    } else {
        Err(ReplaceError::PathChanged {
            path: path.to_owned(),
        })
    }
}

/// When the plain file at `path` is the update `clicked` names, another launcher already put it
/// there while this run was updating.
fn listed_at(path: &Path, clicked: &LauncherOffer) -> Option<ReplaceError> {
    let (size, sha256) = plain_sha(path).ok().flatten()?;
    (size == clicked.size && sha256 == clicked.sha256).then(|| ReplaceError::AlreadyReplaced {
        path: path.to_owned(),
        version: clicked.version.clone(),
    })
}

/// The record that lets Relaunch start the listed update another launcher already put at the
/// running file's path. This run made nothing beside the path: the backup name is the first free
/// one, and the first usable state passes by a backup that is not there.
fn record_listed(
    running: &Running,
    clicked: &LauncherOffer,
    folder: &Path,
    path: &Path,
) -> Result<record::Record, ReplaceError> {
    let (_, old_sha256) = sha_of(running.file()).map_err(|source| ReplaceError::Read {
        path: path.to_owned(),
        source,
    })?;
    let backup = choose_backup_name(folder, path)
        .map_err(|source| step_error(ReplaceStep::Backup, folder.to_owned(), source))?;
    let temporary = temporary_name(path).ok_or_else(|| ReplaceError::PathChanged {
        path: path.to_owned(),
    })?;
    #[cfg(not(windows))]
    let staging = Some(record::Name(backup_staging_name(&backup)));
    #[cfg(windows)]
    let staging = None;
    Ok(record::Record {
        format: record::FORMAT,
        path: path.to_owned(),
        old_version: OWN_VERSION.to_owned(),
        old_sha256,
        backup: record::Name(backup),
        temporary: record::Name(temporary),
        staging,
        new_version: clicked.version.clone(),
        new_sha256: clicked.sha256,
        aside: None,
        aside_sha256: None,
    })
}

/// The newer launcher the list names for this system, when it is newer than this one.
fn offer_in(list: &list::List) -> Option<LauncherOffer> {
    let launcher = list.launcher.as_ref()?;
    let file = launcher.files.iter().find(|file| file.system == SYSTEM)?;
    is_newer(&launcher.version, OWN_VERSION).then(|| LauncherOffer {
        serial: list.serial,
        version: launcher.version.clone(),
        size: file.file.size,
        sha256: Sha256::from(file.file.sha256),
    })
}

/// The file of the launcher `clicked` named, when the list in use still names the same file and
/// is not older than the list the click named.
fn clicked_in(list: &list::List, clicked: &LauncherOffer) -> Option<(String, list::File)> {
    let launcher = list.launcher.as_ref()?;
    let file = launcher.files.iter().find(|file| file.system == SYSTEM)?;
    let same = is_newer(&launcher.version, OWN_VERSION)
        && list.serial >= clicked.serial
        && launcher.version == clicked.version
        && file.file.size == clicked.size
        && Sha256::from(file.file.sha256) == clicked.sha256;
    same.then(|| (launcher.version.clone(), file.file.clone()))
}

/// An old backup still beside the path from an earlier update.
struct Carried {
    backup: OsString,
    old_version: String,
    old_sha256: Sha256,
}

/// Whether another path's record still names something this launcher left beside that path: the
/// new file waiting for its first start, or a temporary file, backup or aside of a stopped run.
fn pending_elsewhere(record: &record::Record) -> io::Result<bool> {
    if record::holds_new(record)? {
        return Ok(true);
    }
    let Some(folder) = record.path.parent() else {
        return Ok(false);
    };
    for name in [
        Some(record.temporary_path(folder)),
        Some(record.backup_path(folder)),
        record.staging_path(folder),
        record.aside_path(folder),
    ]
    .into_iter()
    .flatten()
    {
        if matches!(look(&name)?, Found::Plain) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Updates {
    /// The newer launcher the list in use offers now, as one click names it.
    pub fn launcher_offer(&self) -> Option<LauncherOffer> {
        self.catch_up();
        self.with_lists(|lists| offer_in(lists.current()))
    }

    /// Replaces the running file with the launcher the person clicked, once the list in use still
    /// names it. Blocks until the swap is done, like [`crate::engine::fetch::fetch`]. A cancel stops
    /// the run until the swap begins; from then on the swap finishes, and the window that may close
    /// waits on `swap` only for a swap that began.
    ///
    /// # Errors
    ///
    /// A [`ReplaceError`] for each step that can fail. The old file stays at its path and what
    /// this run made is removed.
    pub fn replace_self(
        &self,
        running: &Running,
        data_folder: &DataFolder,
        clicked: &LauncherOffer,
        cancel: &Cancel,
        swap: &SwapGate,
        progress: &mut dyn FnMut(ReplaceProgress),
    ) -> Result<Replaced, ReplaceError> {
        self.catch_up();
        let config = self.shared.folder.clone();

        // 1. The click names an offer the list in use still names.
        let (version, file) = self
            .with_lists(|lists| clicked_in(lists.current(), clicked))
            .ok_or(ReplaceError::OfferChanged)?;
        at_step(ReplaceStep::Offer, Step::Offered, &config)?;

        // 2. A lock beside the launcher's settings, held for the whole replacement.
        let _lock = match take_lock(&config).map_err(|source| ReplaceError::Lock {
            path: lock_path(&config),
            source,
        })? {
            Lock::Held(lock) => lock,
            Lock::Busy => return Err(ReplaceError::UnderWay),
        };
        at_step(ReplaceStep::Lock, Step::Locked, &config)?;

        let path = running.path().to_owned();
        let folder = path
            .parent()
            .ok_or_else(|| ReplaceError::PathChanged { path: path.clone() })?
            .to_owned();
        let installation = running.installation();
        if installation != (Installation::Replaceable { path: path.clone() }) {
            if matches!(
                &installation,
                Installation::Unclear {
                    reason: Unclear::PathChanged,
                    ..
                }
            ) && let Some(error) = listed_at(&path, clicked)
            {
                // A record that is here names a backup nothing else names: it is never overwritten.
                let relaunches = match record::read(&config) {
                    record::Read::None => {
                        let record = record_listed(running, clicked, &folder, &path)?;
                        record::write(&config, &record).map_err(|source| {
                            step_error(ReplaceStep::Record, record::path_in(&config), source)
                        })?;
                        true
                    }
                    record::Read::Some(kept) => {
                        kept.path == path && kept.new_sha256 == clicked.sha256
                    }
                    record::Read::Unreadable { .. } => false,
                };
                if relaunches {
                    return Err(error);
                }
            }
            return Err(ReplaceError::NotReplaceable { installation });
        }

        // An earlier update's record: clean a stopped attempt's temporary, keep a backup that is
        // still there, and never overwrite a record that belongs to another path's pending update.
        let previous = match record::read(&config) {
            record::Read::None => None,
            record::Read::Unreadable { newer, source } => {
                return Err(ReplaceError::RecordUnreadable {
                    path: record::path_in(&config),
                    newer,
                    source,
                });
            }
            record::Read::Some(previous) => Some(*previous),
        };
        let mut carried = None;
        if let Some(old) = &previous {
            if old.path == path {
                let old_temp = old.temporary_path(&folder);
                match look(&old_temp).map_err(|source| {
                    step_error(ReplaceStep::Temporary, old_temp.clone(), source)
                })? {
                    Found::Missing => {}
                    // What a stopped run left under its record's temporary name is ours.
                    Found::Plain => remove_plain(&old_temp).map_err(|source| {
                        step_error(ReplaceStep::Temporary, old_temp.clone(), source)
                    })?,
                    Found::Other => return Err(ReplaceError::TemporaryTaken { path: old_temp }),
                }
                if let Some(old_staging) = old.staging_path(&folder) {
                    match look(&old_staging).map_err(|source| {
                        step_error(ReplaceStep::Backup, old_staging.clone(), source)
                    })? {
                        // A partial backup copy a stopped run left under its staging name is ours.
                        Found::Plain => remove_plain(&old_staging).map_err(|source| {
                            step_error(ReplaceStep::Backup, old_staging.clone(), source)
                        })?,
                        Found::Missing | Found::Other => {}
                    }
                }
                // An aside left by an earlier update that never retired its backup is removed
                // before a newer update takes its place, so no displaced file stays unnamed.
                if let Some(old_aside) = old.aside_path(&folder) {
                    match look(&old_aside).map_err(|source| {
                        step_error(ReplaceStep::Backup, old_aside.clone(), source)
                    })? {
                        Found::Plain => {
                            let kept = plain_sha(&old_aside)
                                .map_err(|source| {
                                    step_error(ReplaceStep::Backup, old_aside.clone(), source)
                                })?
                                .map(|(_, sha256)| sha256);
                            let identity = path_identity(&old_aside).map_err(|source| {
                                step_error(ReplaceStep::Backup, old_aside.clone(), source)
                            })?;
                            if kept == old.aside_sha256 && identity != Some(running.identity()) {
                                remove_plain(&old_aside).map_err(|source| {
                                    step_error(ReplaceStep::Backup, old_aside.clone(), source)
                                })?;
                            }
                        }
                        Found::Missing | Found::Other => {}
                    }
                }
                let old_backup = old.backup_path(&folder);
                if matches!(
                    look(&old_backup).map_err(|source| {
                        step_error(ReplaceStep::Backup, old_backup.clone(), source)
                    })?,
                    Found::Plain
                ) {
                    let kept = plain_sha(&old_backup)
                        .map_err(|source| {
                            step_error(ReplaceStep::Backup, old_backup.clone(), source)
                        })?
                        .map(|(_, sha256)| sha256);
                    if kept == Some(old.old_sha256) {
                        carried = Some(Carried {
                            backup: old.backup.0.clone(),
                            old_version: old.old_version.clone(),
                            old_sha256: old.old_sha256,
                        });
                    }
                }
            } else if pending_elsewhere(old).map_err(|source| ReplaceError::Io {
                step: ReplaceStep::Record,
                path: old.path.clone(),
                source,
            })? {
                return Err(ReplaceError::PendingElsewhere {
                    path: old.path.clone(),
                });
            }
        }

        let kept_old_backup = carried.is_some();
        let (old_version, old_sha256, backup) = match carried {
            Some(kept) => (kept.old_version, kept.old_sha256, kept.backup),
            None => {
                let old_sha256 = sha_of(running.file())
                    .map_err(|source| ReplaceError::Read {
                        path: path.clone(),
                        source,
                    })?
                    .1;
                let backup = choose_backup_name(&folder, &path)
                    .map_err(|source| step_error(ReplaceStep::Backup, folder.clone(), source))?;
                (OWN_VERSION.to_owned(), old_sha256, backup)
            }
        };
        let (aside, aside_sha256) = aside_for(&folder, &path, running, kept_old_backup)?;
        let temporary = temporary_name(&path)
            .ok_or_else(|| ReplaceError::PathChanged { path: path.clone() })?;
        let temp_path = folder.join(&temporary);
        match look(&temp_path)
            .map_err(|source| step_error(ReplaceStep::Temporary, temp_path.clone(), source))?
        {
            Found::Missing => {}
            Found::Plain | Found::Other => {
                return Err(ReplaceError::TemporaryTaken { path: temp_path });
            }
        }
        #[cfg(not(windows))]
        let staging = Some(record::Name(backup_staging_name(&backup)));
        #[cfg(windows)]
        let staging = None;
        #[cfg_attr(
            windows,
            expect(
                unused_mut,
                reason = "only the backup retry rewrites the record, which Unix alone makes"
            )
        )]
        let mut record = record::Record {
            format: record::FORMAT,
            path: path.clone(),
            old_version,
            old_sha256,
            backup: record::Name(backup),
            temporary: record::Name(temporary),
            staging,
            new_version: version.clone(),
            new_sha256: clicked.sha256,
            aside,
            aside_sha256,
        };
        let mut made = Made {
            config: config.clone(),
            previous,
            record_written: false,
            temp_made: None,
            temp_identity: None,
            #[cfg(not(windows))]
            temp_held: None,
            backup_made: None,
            moved_old: None,
        };

        let outcome = (|| -> Result<(), ReplaceError> {
            // 3. The new file is downloaded through `fetch` as today, into the judged data folder.
            #[cfg(test)]
            let routed = self.shared.door.get().map(|door| to_door(&file, *door));
            #[cfg(test)]
            let file = routed.as_ref().unwrap_or(&file);
            #[cfg(not(test))]
            let file = &file;
            let downloaded = launcher::download(
                &self.shared.conduct,
                data_folder.path(),
                &version,
                file,
                cancel,
                &mut |step| progress(ReplaceProgress::Download(step)),
            )
            .map_err(|source| ReplaceError::Download(Box::new(source)))?;
            at_step(ReplaceStep::Download, Step::Downloaded, &downloaded.path)?;
            if let Err(error) = verify_running(&path, running, clicked) {
                if matches!(error, ReplaceError::AlreadyReplaced { .. }) {
                    record::write(&config, &record).map_err(|source| {
                        step_error(ReplaceStep::Record, record::path_in(&config), source)
                    })?;
                }
                return Err(error);
            }

            // The record goes on the disk before the temporary file and the backup, so that a
            // kill from here on leaves what the next window start cleans by it alone.
            record::write(&config, &record).map_err(|source| {
                step_error(ReplaceStep::Record, record::path_in(&config), source)
            })?;
            made.record_written = true;
            at_step(
                ReplaceStep::Record,
                Step::Recorded,
                &record::path_in(&config),
            )?;

            // 4. The new file beside the running one, under a temporary name of our own, made new
            // and never through a link, with the old file's permissions plus execute, flushed,
            // and its size and SHA-256 taken once more from that file.
            let mode = running_mode(running)
                .map_err(|source| step_error(ReplaceStep::Temporary, temp_path.clone(), source))?;
            let mut temp = match create_new_file(&temp_path, mode) {
                Ok(file) => file,
                Err(source) if source.kind() == ErrorKind::AlreadyExists => {
                    return Err(ReplaceError::TemporaryTaken { path: temp_path });
                }
                Err(source) => {
                    return Err(step_error(
                        ReplaceStep::Temporary,
                        temp_path.clone(),
                        source,
                    ));
                }
            };
            made.temp_made = Some(temp_path.clone());
            made.temp_identity =
                Some(identity_of(&temp).map_err(|source| {
                    step_error(ReplaceStep::Temporary, temp_path.clone(), source)
                })?);
            write_temp(&mut temp, &downloaded.path, mode)
                .and_then(|()| flush_file(&temp, &temp_path))
                .map_err(|source| step_error(ReplaceStep::Temporary, temp_path.clone(), source))?;
            at_step(ReplaceStep::Temporary, Step::Written, &temp_path)?;
            let (size, sha256) = sha_of(&temp)
                .map_err(|source| step_error(ReplaceStep::Temporary, temp_path.clone(), source))?;
            if size != clicked.size || sha256 != clicked.sha256 {
                return Err(ReplaceError::WrongBytes { path: temp_path });
            }
            // Read-only, so that nothing keeps the swapped file open for writing when it starts.
            #[cfg(not(windows))]
            {
                made.temp_held = open_plain(&temp_path).map_err(|source| {
                    step_error(ReplaceStep::Temporary, temp_path.clone(), source)
                })?;
            }
            drop(temp);
            at_step(ReplaceStep::Temporary, Step::Temporary, &temp_path)?;

            // 5. The backup beside the running file, unless an older backup is kept. On Unix a
            // second name for the old file lies there before the swap; on Windows the swap makes
            // it by renaming the old file, so only its name is decided here.
            #[cfg(not(windows))]
            if !kept_old_backup {
                verify_running(&path, running, clicked)?;
                let mut backup_path = record.backup_path(&folder);
                loop {
                    let staging_path = folder.join(backup_staging_name(&record.backup.0));
                    match make_backup(&path, &backup_path, &staging_path, old_sha256) {
                        Ok(()) => {
                            made.backup_made = Some(backup_path.clone());
                            break;
                        }
                        Err(BackupFailure::Taken) => {
                            let name = choose_backup_name(&folder, &path).map_err(|source| {
                                step_error(ReplaceStep::Backup, folder.clone(), source)
                            })?;
                            record.staging = Some(record::Name(backup_staging_name(&name)));
                            record.backup = record::Name(name);
                            record::write(&config, &record).map_err(|source| {
                                step_error(ReplaceStep::Record, record::path_in(&config), source)
                            })?;
                            backup_path = record.backup_path(&folder);
                        }
                        Err(BackupFailure::Failed(source)) => {
                            return Err(step_error(ReplaceStep::Backup, backup_path, source));
                        }
                    }
                }
            }
            at_step(ReplaceStep::Backup, Step::Backup, &folder)?;

            // 6. The swap: one rename of the new file over the running one; on Windows the old
            // file is renamed to its backup (or aside) name first, and that rename is undone when
            // the second one fails.
            at_step(ReplaceStep::Swap, Step::BeforeSwap, &path)?;
            verify_running(&path, running, clicked)?;
            verify_temporary(&temp_path, made.temp_identity, clicked.size, clicked.sha256)?;
            // The last moment a cancel can stop the replacement: the swap begins here.
            let Some(_swapping) = swap.begin(cancel) else {
                return Err(ReplaceError::Download(Box::new(LauncherError::Fetch {
                    version: version.clone(),
                    source: FetchError::Cancelled,
                })));
            };
            progress(ReplaceProgress::Swapping);
            #[cfg(not(windows))]
            {
                fs::rename(&temp_path, &path)
                    .map_err(|source| step_error(ReplaceStep::Swap, path.clone(), source))?;
                // The swap is done; a flush that fails does not undo it. The backup goes only after
                // the new program has flushed both again.
                if let Some(new) = &made.temp_held {
                    drop(flush_rename(new, &path));
                }
            }
            #[cfg(windows)]
            {
                let moved_name = record
                    .aside
                    .as_ref()
                    .map_or_else(|| record.backup.0.clone(), |name| name.0.clone());
                let moved = folder.join(moved_name);
                match look(&moved)
                    .map_err(|source| step_error(ReplaceStep::Swap, moved.clone(), source))?
                {
                    Found::Missing => {}
                    Found::Plain | Found::Other => {
                        return Err(ReplaceError::Io {
                            step: ReplaceStep::Swap,
                            path: moved,
                            source: ErrorKind::AlreadyExists.into(),
                        });
                    }
                }
                make_renamable(&path)
                    .map_err(|source| step_error(ReplaceStep::Swap, path.clone(), source))?;
                fs::rename(&path, &moved)
                    .map_err(|source| step_error(ReplaceStep::Swap, moved.clone(), source))?;
                made.moved_old = Some(moved.clone());
                at_step(ReplaceStep::Swap, Step::Aside, &moved)?;
                let second =
                    hook::at(Step::SecondSwap, &path).and_then(|()| fs::rename(&temp_path, &path));
                if let Err(source) = second {
                    // Put the old file back at its path; if that cannot be done it stays under
                    // `moved`, where the next window start puts it back from there.
                    if put_back(&moved, &path).is_ok() {
                        made.moved_old = None;
                    }
                    return Err(step_error(ReplaceStep::Swap, path.clone(), source));
                }
            }
            drop(hook::at(Step::Swapped, &path));
            Ok(())
        })();

        if let Err(error) = outcome {
            if matches!(error, ReplaceError::AlreadyReplaced { .. }) {
                // The record names the listed update at the path for Relaunch: undo removes the
                // temporary file this run made and leaves the record in place.
                made.record_written = false;
            }
            made.undo(&record, running);
            return Err(match made.moved_old.take() {
                Some(kept) => ReplaceError::Displaced {
                    path,
                    kept,
                    source: Box::new(error),
                },
                None => error,
            });
        }
        Ok(Replaced { version, path })
    }
}

/// What [`relaunch`] would refuse, asked before anything closes for it: the file lies at the
/// recorded path, its bytes are the recorded ones and it may be executed. Reads the whole file.
///
/// # Errors
///
/// The [`RelaunchError`] that [`relaunch`] would give now.
pub fn can_relaunch(config: &Path) -> Result<(), RelaunchError> {
    waiting_update(config).map(drop)
}

/// The path of the update that waits for its first start.
fn waiting_update(config: &Path) -> Result<PathBuf, RelaunchError> {
    let record = match record::read(config) {
        record::Read::None => return Err(RelaunchError::NoRecord),
        record::Read::Unreadable { source, .. } => {
            return Err(RelaunchError::RecordUnreadable {
                path: record::path_in(config),
                source,
            });
        }
        record::Read::Some(record) => record,
    };
    let path = record.path;
    let unread = |source| RelaunchError::Read {
        path: path.clone(),
        source,
    };
    let file = match entry_at(&path).map_err(unread)? {
        Entry::Plain(file) => file,
        Entry::Missing => return Err(RelaunchError::Missing { path }),
        Entry::Other => return Err(RelaunchError::Changed { path }),
    };
    let (_, sha256) = sha_of(&file).map_err(unread)?;
    if sha256 != record.new_sha256 {
        return Err(RelaunchError::Changed { path });
    }
    #[cfg(unix)]
    if let Err(refused) = rustix::fs::access(&path, rustix::fs::Access::EXEC_OK) {
        return Err(RelaunchError::Spawn {
            path,
            source: refused.into(),
        });
    }
    Ok(path)
}

/// Starts the file at the recorded path as a program of its own that outlives this one, with the
/// cleaned environment of [`host_environment`]. Says whether it started.
///
/// Call it once the window's `State` and every copy of its `DataFolder` are dropped: the new
/// program claims the same folders. Waiting for a game or a download is the caller's part.
///
/// # Errors
///
/// A [`RelaunchError`] when no update waits, the file at the path is gone or is not the update that
/// was put there, or the program could not be started.
pub fn relaunch(config: &Path) -> Result<(), RelaunchError> {
    let path = waiting_update(config)?;
    let mut command = Command::new(&path);
    command.env_clear().envs(host_environment::current());
    let child = command.spawn().map_err(|source| RelaunchError::Spawn {
        path: path.clone(),
        source,
    })?;
    // Dropping the handle neither waits for it nor ends it: the new launcher has a life of its own.
    drop(child);
    Ok(())
}

/// The name the old running file is moved to on Windows when an older backup is kept. On Unix the
/// swap renames the new file over the old one and the running file needs no second name.
#[cfg_attr(
    not(windows),
    expect(
        clippy::unnecessary_wraps,
        reason = "Windows chooses a name and can fail"
    )
)]
fn aside_for(
    folder: &Path,
    path: &Path,
    running: &Running,
    kept_old_backup: bool,
) -> Result<(Option<record::Name>, Option<Sha256>), ReplaceError> {
    #[cfg(windows)]
    if kept_old_backup {
        let (_, sha256) = sha_of(running.file()).map_err(|source| ReplaceError::Read {
            path: path.to_owned(),
            source,
        })?;
        let name = choose_backup_name(folder, path)
            .map_err(|source| step_error(ReplaceStep::Backup, folder.to_owned(), source))?;
        return Ok((Some(record::Name(name)), Some(sha256)));
    }
    let _ = (folder, path, running, kept_old_backup);
    Ok((None, None))
}

/// The permissions of the new file: the old file's, with execute wherever the old file may be
/// read, on Unix. Windows has no permission bits to keep.
#[cfg(unix)]
fn running_mode(running: &Running) -> io::Result<Option<u32>> {
    let metadata = running.file().metadata()?;
    let mode = metadata.permissions().mode() & 0o777;
    let execute = (mode & 0o444) >> 2;
    Ok(Some(mode | execute))
}

#[cfg(windows)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Unix body reads the old file's mode and may fail; the caller keeps one shape"
)]
fn running_mode(_running: &Running) -> io::Result<Option<u32>> {
    Ok(None)
}

/// Makes the new file under its temporary name and nothing that is already there.
fn create_new_file(path: &Path, mode: Option<u32>) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        if let Some(mode) = mode {
            options.mode(mode);
        }
    }
    #[cfg(not(unix))]
    let _ = mode;
    options.open(path)
}

/// Copies the downloaded file into `file` and sets the old file's permissions.
fn write_temp(file: &mut File, from: &Path, mode: Option<u32>) -> io::Result<()> {
    let mut source = open_plain(from)?
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the downloaded file is gone"))?;
    io::copy(&mut source, file)?;
    #[cfg(unix)]
    if let Some(mode) = mode
        && let Err(error) = file.set_permissions(fs::Permissions::from_mode(mode))
    {
        // A drive without permission bits, such as a stick formatted FAT, refuses the change:
        // the file is taken as it was made when it already carries execute permission.
        if file.metadata()?.permissions().mode() & 0o111 == 0 {
            return Err(error);
        }
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

/// Confirms that the temporary file at `path` is still the one this run made and still holds the
/// signed bytes, just before the swap renames it into the launcher's place.
fn verify_temporary(
    path: &Path,
    made: Option<Identity>,
    size: u64,
    sha256: Sha256,
) -> Result<(), ReplaceError> {
    let changed = || ReplaceError::TemporaryChanged {
        path: path.to_owned(),
    };
    let Some(wanted) = made else {
        return Err(changed());
    };
    let Some(file) = open_plain(path)
        .map_err(|source| step_error(ReplaceStep::Swap, path.to_owned(), source))?
    else {
        return Err(changed());
    };
    let found = identity_of(&file)
        .map_err(|source| step_error(ReplaceStep::Swap, path.to_owned(), source))?;
    if found != wanted {
        return Err(changed());
    }
    let (found_size, found_sha) =
        sha_of(&file).map_err(|source| step_error(ReplaceStep::Swap, path.to_owned(), source))?;
    if found_size != size || found_sha != sha256 {
        return Err(changed());
    }
    Ok(())
}

#[cfg(not(windows))]
enum BackupFailure {
    /// A file appeared under the backup's name.
    Taken,
    Failed(io::Error),
}

/// Takes a second name for the file at `from` at `to`: a hard link where the drive makes one, a
/// checked copy made under `staging` where it does not, as a stick formatted without links. The
/// backup's name holds a file only once the copy is whole.
#[cfg(not(windows))]
fn make_backup(
    from: &Path,
    to: &Path,
    staging: &Path,
    old_sha256: Sha256,
) -> Result<(), BackupFailure> {
    let linked = hook::at(Step::Linked, to).and_then(|()| fs::hard_link(from, to));
    match linked {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(BackupFailure::Taken);
        }
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::Unsupported | ErrorKind::PermissionDenied | ErrorKind::InvalidInput
            ) =>
        {
            // The drive may make no hard links: copy the old file instead.
        }
        Err(error) => return Err(BackupFailure::Failed(error)),
    }
    copy_backup(from, staging, to, old_sha256)
}

/// Copies the file at `from` into a new file at `staging`, checks its bytes against `want`, and
/// then puts it at `to` without replacing anything that lies there, flushed under its new name
/// before the swap. A kill leaves the partial copy under `staging`, never under the backup's name.
#[cfg(not(windows))]
fn copy_backup(from: &Path, staging: &Path, to: &Path, want: Sha256) -> Result<(), BackupFailure> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut output = match options.open(staging) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(BackupFailure::Taken);
        }
        Err(error) => return Err(BackupFailure::Failed(error)),
    };
    let copied = (|| -> io::Result<()> {
        let mut input = open_plain(from)?
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the running file vanished"))?;
        io::copy(&mut input, &mut output)?;
        hook::at(Step::BackupCopy, staging)?;
        #[cfg(unix)]
        if let Ok(metadata) = fs::symlink_metadata(from)
            && output.set_permissions(metadata.permissions()).is_err()
        {
            // A drive without permission bits keeps the mode it gave the copy.
        }
        flush_file(&output, staging)?;
        let (_, sha256) = sha_of(&output)?;
        if sha256 != want {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "the backup copy differs from the old file",
            ));
        }
        Ok(())
    })();
    if let Err(error) = copied {
        // The file is this run's own: it was made with `create_new`.
        drop(output);
        drop(remove_plain(staging));
        return Err(BackupFailure::Failed(error));
    }
    let published = publish_backup(staging, to);
    if let Err(failure) = published {
        drop(output);
        return match remove_plain(staging) {
            Ok(()) => Err(failure),
            Err(error) => Err(BackupFailure::Failed(error)),
        };
    }
    // The backup must lie under its name on the disk before the swap frees the old file. A power
    // cut between the two flushes leaves an unfinished file under that name while the old launcher
    // is whole. Nothing tells that file from one a person made there, so no cleanup removes it, and
    // the next update takes another name.
    let flushed = flush_rename(&output, to);
    drop(output);
    if let Err(source) = flushed {
        // The backup just published is this run's own copy.
        drop(remove_plain(to));
        return Err(BackupFailure::Failed(source));
    }
    Ok(())
}

/// Puts the staged copy at `to`, and fails with `Taken` when a file lies there now, so that a
/// foreign file that appeared under the backup's name is never replaced.
#[cfg(not(windows))]
fn publish_backup(staging: &Path, to: &Path) -> Result<(), BackupFailure> {
    match renameat_with(CWD, staging, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // Not every file system takes the flag: look once, then rename.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::NOTSUP) => {
            match fs::symlink_metadata(to) {
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    fs::rename(staging, to).map_err(BackupFailure::Failed)
                }
                Err(error) => Err(BackupFailure::Failed(error)),
                Ok(_) => Err(BackupFailure::Taken),
            }
        }
        Err(rustix::io::Errno::EXIST) => Err(BackupFailure::Taken),
        Err(error) => Err(BackupFailure::Failed(error.into())),
    }
}

/// The identity of the plain file at `path`, waiting on Windows while another program holds it.
fn free_identity(path: &Path) -> io::Result<Option<Identity>> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || path_identity(path))
    }
    #[cfg(not(windows))]
    {
        path_identity(path)
    }
}

/// What this run made, for removing when a later step fails.
struct Made {
    config: PathBuf,
    previous: Option<record::Record>,
    record_written: bool,
    temp_made: Option<PathBuf>,
    temp_identity: Option<Identity>,
    /// The temporary file, open until the run ends: once it is closed and removed, the system can
    /// give its number to somebody else's file, which would then pass for ours.
    #[cfg(not(windows))]
    temp_held: Option<File>,
    backup_made: Option<PathBuf>,
    /// Windows: the old file was moved off its path to this name.
    moved_old: Option<PathBuf>,
}

impl Made {
    /// Leaves the old file at its path and removes what this run made. A failure that leaves
    /// something of the old file only under a backup name keeps the record that names it.
    fn undo(&mut self, record: &record::Record, running: &Running) {
        if let Some(moved) = self.moved_old.take()
            && put_back(&moved, &record.path).is_err()
        {
            self.moved_old = Some(moved);
        }
        let identity = self.temp_identity.take();
        let mut left = self.temp_made.take().is_some_and(|temp| {
            let ours = match identity {
                Some(identity) => free_identity(&temp).map(|found| found == Some(identity)),
                None => Ok(true),
            };
            // A file another program holds cannot be told: the record keeps its name then, or it
            // would lie in the way of every later update.
            match ours {
                Ok(true) => remove_plain(&temp).is_err(),
                Ok(false) => false,
                Err(_) => true,
            }
        });
        let old_at_path = path_identity(&record.path).ok().flatten() == Some(running.identity());
        if let Some(backup) = self.backup_made.take() {
            if !old_at_path {
                // The old bytes no longer lie at the path: the backup is the only named copy.
                self.backup_made = Some(backup);
            } else if remove_plain(&backup).is_err() {
                left = true;
                self.backup_made = Some(backup);
            }
        }
        drop(remove_plain(&record::temp_path_in(&self.config)));
        if !self.record_written {
            return;
        }
        if let Some(folder) = record.path.parent()
            && let Some(staging) = record.staging_path(folder)
        {
            match look(&staging) {
                Ok(Found::Missing) => {}
                Ok(Found::Plain) => {
                    if remove_plain(&staging).is_err() {
                        left = true;
                    }
                }
                // Anything else under the staging name is left for the record's cleanup to report.
                Ok(Found::Other) | Err(_) => left = true,
            }
        }
        if let Some(folder) = record.path.parent()
            && flush_folder(folder).is_err()
        {
            // What this undo removed may not be on the disk yet: keep the record so the next
            // window start cleans again.
            left = true;
        }
        if self.moved_old.is_some() || (!old_at_path && self.backup_made.is_some()) || left {
            // Keep the record for the next window start to clean what could not be removed now.
            return;
        }
        match &self.previous {
            Some(previous) => {
                drop(record::write(&self.config, previous));
            }
            None => {
                drop(record::remove(&self.config));
            }
        }
        self.record_written = false;
    }
}

#[cfg(test)]
pub(crate) mod hook {
    use std::cell::RefCell;
    use std::io;
    use std::path::Path;

    use super::Step;

    type Hook = Box<dyn FnMut(Step, &Path) -> io::Result<()>>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    struct Clear;

    impl Drop for Clear {
        fn drop(&mut self) {
            HOOK.with_borrow_mut(|slot| *slot = None);
        }
    }

    /// Runs `run` with `hook` called at every step the replacement passes.
    pub(crate) fn during<T>(
        mut hook: impl FnMut(Step, &Path) -> io::Result<()> + 'static,
        run: impl FnOnce() -> T,
    ) -> T {
        HOOK.with_borrow_mut(|slot| *slot = Some(Box::new(move |step, path| hook(step, path))));
        let _clear = Clear;
        run()
    }

    pub(super) fn at(step: Step, path: &Path) -> io::Result<()> {
        HOOK.with_borrow_mut(|slot| match slot {
            Some(run) => run(step, path),
            None => Ok(()),
        })
    }
}
