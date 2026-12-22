//! Brings one version of a program into the data folder: download, check, unpack, switch.
//!
//! A version lies in `tools/<name>/<version>/`, and that folder appears with one rename after
//! everything in it was checked and written to the disk. What is still being worked on lies beside
//! it in `.<version>.work/`, where the next call goes on from it after a cut line or a kill.

mod download;
#[cfg(target_os = "linux")]
mod mods;
#[cfg(target_os = "linux")]
pub(crate) use mods::mod_files;
#[cfg(target_os = "linux")]
pub(super) use record::{Hasher, read_pieces};
mod record;
#[cfg(unix)]
mod system;
#[cfg(windows)]
#[path = "fetch/system/windows.rs"]
mod system;
mod unpack;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::engine::state::DataFolder;

pub use record::{ParseSha256Error, Sha256};

const TOOLS_FOLDER: &str = "tools";
const LONGEST_NAME: usize = 100;

/// One version of one program, as its maker published it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The folder below `tools/`, and the version's folder in that. Both are plain names of ASCII
    /// letters, digits, `.`, `-`, `_` and `+`.
    pub name: String,
    pub version: String,
    /// HTTPS addresses of the same file, tried in this order.
    pub addresses: Vec<String>,
    /// The size of the download in bytes.
    pub size: u64,
    pub sha256: Sha256,
    pub kind: Kind,
    /// The space the version takes beside the download, for the check before it: what the archive
    /// unpacks to, and nothing for a [`Kind::File`].
    pub unpacked_size: u64,
}

/// What the downloaded file is, and so what the version's folder holds afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// The file itself, under this name.
    File {
        name: String,
    },
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    /// One member of a Microsoft cabinet file, under a name of the caller's, with its own size and
    /// SHA-256.
    CabinetMember {
        member: String,
        name: String,
        size: u64,
        sha256: Sha256,
    },
}

/// One version of a build as its maker's newest release gives it. No list pins its SHA-256: the
/// release names its size, and the archive's own checks and the unpacking rules are all that
/// stand behind its bytes, so only a build source makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unpinned {
    /// Plain names, as a [`Package`]'s.
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) address: String,
    /// The size the release names.
    pub(crate) size: u64,
    pub(crate) archive: Archive,
}

/// The kinds of [`Kind`] that unpack into folders the unpacking rules judge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Archive {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
}

impl Archive {
    fn kind(self) -> Kind {
        match self {
            Self::Zip => Kind::Zip,
            Self::Tar => Kind::Tar,
            Self::TarGz => Kind::TarGz,
            Self::TarXz => Kind::TarXz,
            Self::TarZst => Kind::TarZst,
        }
    }
}

/// What to do with a version that is there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    /// Take it as it is.
    Trust,
    /// Read every file of it, and fetch it anew when one was changed or deleted.
    Check,
}

/// How far a call is. A download that starts over goes back to 0 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    /// Bytes done in this step.
    pub done: u64,
    /// Bytes this step has in all.
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Downloading,
    /// The connection was lost or never made, and the next try follows after a pause.
    Waiting,
    Checking,
    Unpacking,
}

/// Ends a running [`fetch`] from any thread; every clone belongs to the same call.
#[derive(Debug, Clone, Default)]
pub struct Cancel(watch::Sender<bool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub(crate) async fn cancelled(&self) {
        // The sender lives in `self`, so the wait ends only with the value.
        if let Err(_closed) = self.0.subscribe().wait_for(|cancelled| *cancelled).await {}
    }
}

/// Leaves the package complete under `tools/` in the judged data folder and gives the folder that
/// holds its files.
///
/// The call blocks until then, so it belongs on a thread of its own, outside any async runtime;
/// `progress` is called on that thread. A version that is complete already needs no network. After
/// an error or a kill the version that was there before is still in place (on a system that cannot
/// exchange folders, a kill between its two renames leaves it in the work folder, where the next
/// call puts it back), and the next call goes on from the bytes that were loaded.
pub fn fetch(
    data_folder: &DataFolder,
    package: &Package,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    fetch_with(
        &Conduct::RELEASED,
        data_folder.path(),
        package,
        existing,
        cancel,
        progress,
    )
}

/// Whether the package is complete in the data folder as [`Existing::Trust`] takes it, so that
/// [`fetch`] would need no network for it. Changes nothing.
pub fn is_complete(data_folder: &Path, package: &Package) -> bool {
    is_complete_in(&data_folder.join(TOOLS_FOLDER), package)
}

/// As [`is_complete`], in this tools folder.
pub(crate) fn is_complete_in(tools: &Path, package: &Package) -> bool {
    let job = package.job();
    let version = tools.join(job.name).join(job.version);
    job.check().is_ok() && record::made_from(&version, &job).is_some()
}

/// The folder of a version's files when the version under `tools/<name>/` is complete, whatever
/// it was made from. Changes nothing.
pub(crate) fn complete_files(data_folder: &Path, name: &str, version: &str) -> Option<PathBuf> {
    if !is_plain_name(name) || !is_plain_name(version) {
        return None;
    }
    let version = data_folder.join(TOOLS_FOLDER).join(name).join(version);
    record::read(&version).map(|_| version.join(record::FILES_FOLDER))
}

/// How patient a call is. Only a test build has the door to a server without HTTPS.
#[derive(Debug, Clone)]
pub(crate) struct Conduct {
    /// How long a server may send nothing before the connection counts as cut.
    silence: Duration,
    connect: Duration,
    /// The pauses between the tries, so there is one more try than pauses.
    pauses: [Duration; 2],
    report_every: Duration,
    #[cfg(test)]
    door: Option<std::net::SocketAddr>,
}

impl Conduct {
    pub(crate) const RELEASED: Self = Self {
        silence: Duration::from_secs(30),
        connect: Duration::from_secs(15),
        pauses: [Duration::from_secs(1), Duration::from_secs(4)],
        report_every: Duration::from_millis(100),
        #[cfg(test)]
        door: None,
    };

    /// A quick conduct that also asks the test server at `door`, for the tests of other parts.
    #[cfg(test)]
    pub(crate) fn through(door: std::net::SocketAddr) -> Self {
        Self {
            silence: Duration::from_secs(60),
            connect: Duration::from_secs(60),
            pauses: [Duration::from_millis(1), Duration::from_millis(2)],
            report_every: Duration::ZERO,
            door: Some(door),
        }
    }
}

pub(crate) fn fetch_with(
    conduct: &Conduct,
    data_folder: &Path,
    package: &Package,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    let tools = data_folder.join(TOOLS_FOLDER);
    fetch_in(conduct, &tools, package, existing, cancel, progress)
}

/// As [`fetch_with`], into this tools folder, which is made when it is not there.
pub(crate) fn fetch_in(
    conduct: &Conduct,
    tools: &Path,
    package: &Package,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    run(conduct, tools, &package.job(), existing, cancel, progress)
}

/// Leaves a build's version complete under `tools/` as [`fetch`] leaves a package, and gives the
/// folder that holds its files. A version that is there already is read against its record first,
/// because a removal that a kill ends early can leave the record beside part of the files.
pub(crate) fn fetch_unpinned(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Unpinned,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    let job = Job {
        name: &build.name,
        version: &build.version,
        addresses: std::slice::from_ref(&build.address),
        size: build.size,
        sha256: None,
        kind: build.archive.kind(),
        // At least the archive itself; a disk that fills while unpacking says so then.
        unpacked_size: build.size,
    };
    let tools = data_folder.join(TOOLS_FOLDER);
    run(conduct, &tools, &job, Existing::Check, cancel, progress)
}

fn run(
    conduct: &Conduct,
    tools: &Path,
    job: &Job<'_>,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    job.check()?;
    let mut reporter = Reporter::new(cancel, progress, conduct.report_every);
    let places = Places::make(tools, job)?;
    let _claim = VersionClaim::acquire(&places, job)?;
    places.undo_half_switch()?;
    if record::holds(&places.version, job, existing, &mut reporter)? {
        places.clear_work();
        return Ok(places.files());
    }
    make_folder(&places.work)?;
    let sha256 = download::download(conduct, job, &places, &mut reporter)?;
    if let Err(error) = unpack_and_switch(job, sha256, &places, &mut reporter) {
        // Half of a version takes space for nothing. The next call deletes what stays here.
        if let Err(_leftover) = fs::remove_dir_all(&places.new) {}
        return Err(error);
    }
    places.clear_work();
    Ok(places.files())
}

/// `sha256` is the download's own, as the download proved or measured it.
fn unpack_and_switch(
    job: &Job<'_>,
    sha256: Sha256,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<(), FetchError> {
    let entries = unpack::unpack(job, sha256, places, reporter)?;
    record::write(&places.new, &job.kind, sha256, entries)?;
    flush(&places.new, reporter)?;
    reporter.check_cancel()?;
    places.switch()
}

/// What the work on one version needs, from a [`Package`] or an [`Unpinned`] build.
#[derive(Debug)]
struct Job<'a> {
    name: &'a str,
    version: &'a str,
    addresses: &'a [String],
    size: u64,
    /// What the download has to prove; nothing for an [`Unpinned`] build.
    sha256: Option<Sha256>,
    kind: Kind,
    unpacked_size: u64,
}

impl Package {
    fn job(&self) -> Job<'_> {
        Job {
            name: &self.name,
            version: &self.version,
            addresses: &self.addresses,
            size: self.size,
            sha256: Some(self.sha256),
            kind: self.kind.clone(),
            unpacked_size: self.unpacked_size,
        }
    }
}

impl Job<'_> {
    fn check(&self) -> Result<(), FetchError> {
        let file_name = match &self.kind {
            Kind::File { name } | Kind::CabinetMember { name, .. } => Some(name.as_str()),
            Kind::Zip | Kind::Tar | Kind::TarGz | Kind::TarXz | Kind::TarZst => None,
        };
        for name in [self.name, self.version].into_iter().chain(file_name) {
            if !is_plain_name(name) {
                return Err(FetchError::BadName {
                    name: name.to_owned(),
                });
            }
        }
        if self.addresses.is_empty() {
            return Err(FetchError::NoAddress {
                name: self.name.to_owned(),
            });
        }
        Ok(())
    }
}

/// Whether the name is one path component on every system, and none of the dotted names the work
/// on a version uses.
pub(crate) fn is_plain_name(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b".-_+".contains(&byte);
    !name.is_empty()
        && name.len() <= LONGEST_NAME
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.bytes().all(allowed)
}

/// Where one version and the work on it lie.
#[derive(Debug)]
struct Places {
    /// `tools/<name>/`
    folder: PathBuf,
    version: PathBuf,
    lock: PathBuf,
    work: PathBuf,
    download: PathBuf,
    source: PathBuf,
    /// The version while it is being unpacked.
    new: PathBuf,
    /// The version before, between the two renames of a system that cannot exchange folders.
    old: PathBuf,
}

impl Places {
    /// Makes the folders down to `tools/<name>/`, but never the data folder: one that is gone lies
    /// on a drive that is not there.
    fn make(tools: &Path, job: &Job<'_>) -> Result<Self, FetchError> {
        make_folder(tools)?;
        let folder = tools.join(job.name);
        make_folder(&folder)?;
        Ok(Self::in_folder(folder, job.version))
    }

    fn in_folder(folder: PathBuf, version: &str) -> Self {
        let work = folder.join(format!(".{version}.work"));
        Self {
            version: folder.join(version),
            lock: folder.join(format!(".{version}.lock")),
            download: work.join("download"),
            source: work.join("source.json"),
            new: work.join("new"),
            old: work.join("old"),
            work,
            folder,
        }
    }

    fn files(&self) -> PathBuf {
        self.version.join(record::FILES_FOLDER)
    }

    /// Puts the version before back when a kill fell between the two renames of
    /// [`system::exchange`].
    fn undo_half_switch(&self) -> Result<(), FetchError> {
        if exists(&self.version)? || !exists(&self.old)? {
            return Ok(());
        }
        fs::rename(&self.old, &self.version).map_err(|source| on_disk(&self.version, source))
    }

    fn switch(&self) -> Result<(), FetchError> {
        if exists(&self.version)? {
            system::exchange(&self.new, &self.version, &self.old)
        } else {
            fs::rename(&self.new, &self.version)
        }
        .and_then(|()| system::flush_names(&self.folder))
        .map_err(|source| on_disk(&self.version, source))
    }

    /// Deletes what is left of the work. The version is complete by then, and a leftover is
    /// deleted at the next call, so a failure here is none of the caller's.
    fn clear_work(&self) {
        if let Err(_leftover) = fs::remove_dir_all(&self.work) {}
    }
}

/// The claim on one version, let go when the call or its process ends.
#[derive(Debug)]
struct VersionClaim(File);

impl VersionClaim {
    fn acquire(places: &Places, job: &Job<'_>) -> Result<Self, FetchError> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&places.lock)
            .map_err(|source| on_disk(&places.lock, source))?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(FetchError::Busy {
                name: job.name.to_owned(),
                version: job.version.to_owned(),
            }),
            Err(TryLockError::Error(source)) => Err(on_disk(&places.lock, source)),
        }
    }
}

impl Drop for VersionClaim {
    /// Closing is not enough: a process that another thread forks at this moment holds a copy of
    /// the descriptor until its `exec`.
    fn drop(&mut self) {
        if let Err(_held_until_close) = self.0.unlock() {}
    }
}

/// Writes everything below the folder to the disk. That can take many seconds on a slow drive, so
/// it runs beside the call, and a cancelled call does not wait for its end.
fn flush(folder: &Path, reporter: &Reporter<'_>) -> Result<(), FetchError> {
    let path = folder.to_owned();
    let flushing = std::thread::spawn(move || system::flush(&path));
    while !flushing.is_finished() {
        reporter.check_cancel()?;
        std::thread::sleep(Duration::from_millis(10));
    }
    match flushing.join() {
        Ok(result) => result.map_err(|source| on_disk(folder, source)),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Hands progress to the caller, not more often than it can be drawn, and notices a cancel.
struct Reporter<'a> {
    cancel: &'a Cancel,
    progress: &'a mut dyn FnMut(Progress),
    every: Duration,
    current: Progress,
    reported: Instant,
}

impl<'a> Reporter<'a> {
    fn new(cancel: &'a Cancel, progress: &'a mut dyn FnMut(Progress), every: Duration) -> Self {
        Self {
            cancel,
            progress,
            every,
            current: Progress {
                step: Step::Checking,
                done: 0,
                total: 0,
            },
            reported: Instant::now(),
        }
    }

    fn check_cancel(&self) -> Result<(), FetchError> {
        if self.cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        Ok(())
    }

    fn begin(&mut self, step: Step, done: u64, total: u64) -> Result<(), FetchError> {
        self.current = Progress { step, done, total };
        self.report()
    }

    fn advance(&mut self, done: u64) -> Result<(), FetchError> {
        self.current.done = done.min(self.current.total);
        if self.reported.elapsed() < self.every {
            return self.check_cancel();
        }
        self.report()
    }

    fn finish(&mut self) -> Result<(), FetchError> {
        self.current.done = self.current.total;
        self.report()
    }

    fn report(&mut self) -> Result<(), FetchError> {
        self.check_cancel()?;
        (self.progress)(self.current);
        self.reported = Instant::now();
        Ok(())
    }
}

#[expect(
    clippy::create_dir,
    reason = "a missing parent is a data folder that is gone, and must stay missing"
)]
fn make_folder(path: &Path) -> Result<(), FetchError> {
    match fs::create_dir(path) {
        Err(source) if source.kind() != ErrorKind::AlreadyExists => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Whether anything has this name, a link to nothing included.
fn exists(path: &Path) -> Result<bool, FetchError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(source) => Err(on_disk(path, source)),
    }
}

fn remove_folder(path: &Path) -> Result<(), FetchError> {
    match fs::remove_dir_all(path) {
        Err(source) if source.kind() != ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn on_disk(path: &Path, source: io::Error) -> FetchError {
    let path = path.to_owned();
    match source.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => FetchError::DiskFull { path },
        _ => FetchError::File { path, source },
    }
}

/// Why a package is not there. With several addresses it is the reason of the last one.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("cancelled")]
    Cancelled,
    #[error("another launcher is working on {name} {version}")]
    Busy { name: String, version: String },
    #[error("no connection to {address}: {detail}")]
    NoConnection { address: String, detail: String },
    #[error("the connection to {address} was cut after {received} of {size} bytes: {detail}")]
    Cut {
        address: String,
        received: u64,
        size: u64,
        detail: String,
    },
    #[error("{address} answered with HTTP status {status}")]
    Status { address: String, status: u16 },
    #[error("{address} is not an HTTPS address")]
    NotHttps { address: String },
    #[error("{address} sends {}, expected {expected} bytes", found.map_or_else(|| "another size".to_owned(), |found| format!("{found} bytes")))]
    WrongSize {
        address: String,
        expected: u64,
        /// The size the server named, when it named one.
        found: Option<u64>,
    },
    #[error("the file from {address} has the SHA-256 {found}, expected {expected}")]
    WrongSha256 {
        address: String,
        expected: Sha256,
        found: Sha256,
    },
    #[error("{missing} bytes of space are missing in {}", path.display())]
    NoSpace { path: PathBuf, missing: u64 },
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    #[error("cannot unpack {name} {version}: {reason}")]
    Archive {
        name: String,
        version: String,
        reason: ArchiveError,
    },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error("{name:?} cannot be a file name")]
    BadName { name: String },
    #[error("{name} has no address")]
    NoAddress { name: String },
}

/// What is wrong with an archive whose size and SHA-256 were right.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("{detail}")]
    Unreadable { detail: String },
    #[error("it holds nothing")]
    Empty,
    #[error("the entry {} leads outside the folder", entry.display())]
    Outside { entry: PathBuf },
    #[error("the entry {} has the name of another one, or lies below a file or a link", entry.display())]
    Clash { entry: PathBuf },
    #[error("the entry {} is neither a file nor a folder nor a link", entry.display())]
    Special { entry: PathBuf },
    #[error("it has no member {member:?}")]
    NoMember { member: String },
    #[error("the member {member:?} has another size or SHA-256 than expected")]
    WrongMember { member: String },
}

#[cfg(test)]
#[path = "../../tests/unit/fetch/mod.rs"]
mod tests;
