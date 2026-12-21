//! Builds beside larp's official release, each from its maker's newest release in the repository
//! the signed list names.
//!
//! A build's version lies in `tools/build-<id>/<version>/` as [`fetch`] leaves it, downloaded
//! without a SHA-256 of the list's, because the maker's newest release decides the files; the
//! unpacking rules keep all of it inside that folder. `tools/build-<id>/.installed.json` names the
//! version in use and is replaced with one rename once a new version is complete and its executable
//! found, so a failed, cancelled or killed update leaves the version before in use. One install or
//! removal at a time works on the builds of a data folder.

mod release;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engine::fetch::{self, Archive, Cancel, Conduct, FetchError, Progress, Unpinned};
use crate::engine::list::Build;
use crate::engine::state::DataFolder;

pub(crate) use release::Pace;

const TOOLS: &str = "tools";
/// Before a build's id in its folder's name, so that no id takes the name of another tool.
const FOLDER_START: &str = "build-";
const INSTALLED: &str = ".installed.json";
const INSTALLED_NEW: &str = ".installed.json.new";
const CLAIM: &str = ".builds.lock";
/// Where the start's folder of links for each build lies, one per version.
const PREPARED: &str = "tools/.setup/builds";

/// A build's newest release, as its repository names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its tag, which names the version's folder.
    pub version: String,
    /// When its maker published it, in seconds since 1970.
    pub published: u64,
    /// The name of its one archive.
    pub asset: String,
    /// The archive's size in bytes, as the release names it.
    pub size: u64,
    pub(crate) address: String,
    pub(crate) archive: Archive,
}

/// The installed version of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub version: String,
    /// When its maker published it, in seconds since 1970.
    pub published: u64,
    /// The folder of the release that holds the executable: its files, or their one folder.
    pub root: PathBuf,
    /// The executable's path below `root`, as the list names it.
    pub executable: PathBuf,
}

/// What a build's card offers to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    /// The download's size in bytes.
    pub size: u64,
}

/// The newest release each build's lookup found, by the build's id.
#[derive(Debug, Clone, Default)]
pub struct Newest(BTreeMap<String, Release>);

impl Newest {
    pub fn get(&self, id: &str) -> Option<&Release> {
        self.0.get(id)
    }

    /// Asks the build's repository for its newest release that is no test release, and keeps it.
    /// A lookup that fails keeps the release found before and gives its reason.
    ///
    /// Blocks until the repository answered, so it belongs on a thread of its own, outside any
    /// async runtime.
    pub fn look_up(&mut self, build: &Build, cancel: &Cancel) -> Result<&Release, LookupError> {
        self.look_up_with(&Pace::RELEASED, build, cancel)
    }

    pub(crate) fn look_up_with(
        &mut self,
        pace: &Pace,
        build: &Build,
        cancel: &Cancel,
    ) -> Result<&Release, LookupError> {
        let found = release::newest(pace, build, cancel)?;
        let kept = self.0.entry(build.id.clone()).insert_entry(found);
        Ok(kept.into_mut())
    }
}

/// What the build's card offers: the release when it is newer than the installed version, or when
/// no version is installed.
pub fn offer(release: &Release, installed: Option<&Installed>) -> Option<Offer> {
    let newer = installed.is_none_or(|installed| {
        installed.version != release.version && release.published > installed.published
    });
    newer.then(|| Offer {
        version: release.version.clone(),
        size: release.size,
    })
}

/// The build's installed version, when one is complete in the data folder and holds the executable
/// the list names for it. Asks no network and changes nothing.
pub fn installed(data_folder: &Path, build: &Build) -> Option<Installed> {
    let name = folder_name(&build.id)?;
    let text = fs::read(data_folder.join(TOOLS).join(&name).join(INSTALLED)).ok()?;
    let record: Record = serde_json::from_slice(&text).ok()?;
    let files = fetch::complete_files(data_folder, &name, &record.version)?;
    let executable = PathBuf::from(&build.executable);
    let root = release_root(&files, &executable).ok()?;
    Some(Installed {
        id: build.id.clone(),
        version: record.version,
        published: record.published,
        root,
        executable,
    })
}

/// Installs the release as the build's version in use, beside larp and every other build, and
/// gives it. The version before stays in use until the new one is complete and holds its
/// executable, and is removed afterwards.
///
/// Blocks until then, so it belongs on a thread of its own, outside any async runtime; `progress`
/// is called on that thread.
pub fn install(
    data_folder: &DataFolder,
    build: &Build,
    release: &Release,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    install_with(
        &Conduct::RELEASED,
        data_folder.path(),
        build,
        release,
        cancel,
        progress,
    )
}

pub(crate) fn install_with(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Build,
    release: &Release,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    let name = folder_name(&build.id).ok_or_else(|| InstallError::BadId {
        id: build.id.clone(),
    })?;
    let _claim = Claim::acquire(data_folder)?;
    let unpinned = Unpinned {
        name: name.clone(),
        version: release.version.clone(),
        address: release.address.clone(),
        size: release.size,
        archive: release.archive,
    };
    let fetched = fetch::fetch_unpinned(conduct, data_folder, &unpinned, cancel, progress);
    let files = fetched.map_err(|source| match source {
        FetchError::Cancelled => InstallError::Cancelled,
        source => InstallError::Fetch {
            id: build.id.clone(),
            version: release.version.clone(),
            source: Box::new(source),
        },
    })?;
    let folder = data_folder.join(TOOLS).join(&name);
    let executable = PathBuf::from(&build.executable);
    let root = match release_root(&files, &executable) {
        Ok(root) => root,
        Err(missing) => {
            // A release the build cannot start from takes space for nothing.
            if let Err(_leftover) = fs::remove_dir_all(folder.join(&release.version)) {}
            let (id, version) = (build.id.clone(), release.version.clone());
            let executable = build.executable.clone();
            return Err(match missing {
                Missing::Nowhere => InstallError::NoExecutable {
                    id,
                    version,
                    executable,
                },
                Missing::Twice => InstallError::TwoExecutables {
                    id,
                    version,
                    executable,
                },
            });
        }
    };
    if cancel.is_cancelled() {
        return Err(InstallError::Cancelled);
    }
    let record = Record {
        version: release.version.clone(),
        published: release.published,
    };
    write_record(&folder, &record)?;
    clear_others(&folder, &record.version);
    clear_others(&prepared_folder(data_folder, &build.id), &record.version);
    Ok(Installed {
        id: build.id.clone(),
        version: record.version,
        published: record.published,
        root,
        executable,
    })
}

/// Removes every installed file of the build with this id, below the data folder's tools, and
/// nothing else.
pub fn remove(data_folder: &DataFolder, id: &str) -> Result<(), InstallError> {
    remove_in(data_folder.path(), id)
}

pub(crate) fn remove_in(data_folder: &Path, id: &str) -> Result<(), InstallError> {
    let name = folder_name(id).ok_or_else(|| InstallError::BadId { id: id.to_owned() })?;
    let _claim = Claim::acquire(data_folder)?;
    let folder = data_folder.join(TOOLS).join(name);
    // Without its record the build counts as not installed, whatever a kill leaves of the rest.
    remove_file(&folder.join(INSTALLED))?;
    remove_folder(&folder)?;
    remove_folder(&prepared_folder(data_folder, id))
}

/// The folder below which the start's folder of links for each version of the build lies.
pub(crate) fn prepared_folder(data_folder: &Path, id: &str) -> PathBuf {
    data_folder.join(PREPARED).join(id)
}

/// `build-<id>`, when the id alone is a plain name too: it also names a folder of its own below
/// [`PREPARED`].
fn folder_name(id: &str) -> Option<String> {
    let name = format!("{FOLDER_START}{id}");
    (fetch::is_plain_name(id) && fetch::is_plain_name(&name)).then_some(name)
}

/// What `.installed.json` holds.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: String,
    published: u64,
}

enum Missing {
    Nowhere,
    Twice,
}

/// The folder of the release that holds the executable: the files themselves, or their one
/// folder when every entry lies in it, but never both.
fn release_root(files: &Path, executable: &Path) -> Result<PathBuf, Missing> {
    let at_top = files.join(executable).is_file();
    let wrapper = only_folder(files).filter(|folder| folder.join(executable).is_file());
    match (at_top, wrapper) {
        (true, None) => Ok(files.to_owned()),
        (false, Some(folder)) => Ok(folder),
        (true, Some(_)) => Err(Missing::Twice),
        (false, None) => Err(Missing::Nowhere),
    }
}

/// The one entry of the folder, when it is a folder and not a link.
fn only_folder(files: &Path) -> Option<PathBuf> {
    let mut entries = fs::read_dir(files).ok()?;
    let only = entries.next()?.ok()?;
    if entries.next().is_some() {
        return None;
    }
    only.file_type().ok()?.is_dir().then(|| only.path())
}

/// Replaces the record with one rename, after its bytes are on the disk.
fn write_record(folder: &Path, record: &Record) -> Result<(), InstallError> {
    let (path, new) = (folder.join(INSTALLED), folder.join(INSTALLED_NEW));
    let write = || -> io::Result<()> {
        let mut file = File::create(&new)?;
        serde_json::to_writer(&mut file, record)?;
        file.flush()?;
        file.sync_all()?;
        fs::rename(&new, &path)?;
        // Windows cannot open a folder as a file; its renames need no flush of the folder.
        if let Ok(folder) = File::open(folder) {
            folder.sync_all()?;
        }
        Ok(())
    };
    write().map_err(|source| on_disk(&path, source))
}

/// Deletes everything in the folder but the version in use, its claim, its work and the record:
/// older versions and what killed calls left. A leftover is deleted at the next install, so a
/// failure here is none of the caller's.
fn clear_others(folder: &Path, version: &str) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let (lock, work) = (format!(".{version}.lock"), format!(".{version}.work"));
    let kept = [version, &lock, &work, INSTALLED].map(OsStr::new);
    for entry in entries.flatten() {
        if kept.contains(&entry.file_name().as_os_str()) {
            continue;
        }
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => fs::remove_dir_all(&path),
            Ok(_) | Err(_) => fs::remove_file(&path),
        };
        if let Err(_leftover) = removed {}
    }
}

/// The claim on the builds of one data folder, let go when the call or its process ends.
#[derive(Debug)]
struct Claim(File);

impl Claim {
    fn acquire(data_folder: &Path) -> Result<Self, InstallError> {
        let tools = data_folder.join(TOOLS);
        make_folder(&tools)?;
        let path = tools.join(CLAIM);
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|source| on_disk(&path, source))?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(InstallError::Busy),
            Err(TryLockError::Error(source)) => Err(on_disk(&path, source)),
        }
    }
}

impl Drop for Claim {
    /// Closing is not enough: a process that another thread forks at this moment holds a copy of
    /// the descriptor until its `exec`.
    fn drop(&mut self) {
        if let Err(_held_until_close) = self.0.unlock() {}
    }
}

#[expect(
    clippy::create_dir,
    reason = "a missing parent is a data folder that is gone, and must stay missing"
)]
fn make_folder(path: &Path) -> Result<(), InstallError> {
    match fs::create_dir(path) {
        Err(source) if source.kind() != ErrorKind::AlreadyExists => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_folder(path: &Path) -> Result<(), InstallError> {
    match fs::remove_dir_all(path) {
        Err(source) if source.kind() != ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result<(), InstallError> {
    match fs::remove_file(path) {
        Err(source) if source.kind() != ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn on_disk(path: &Path, source: io::Error) -> InstallError {
    let path = path.to_owned();
    match source.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => InstallError::DiskFull { path },
        _ => InstallError::File { path, source },
    }
}

/// Why a lookup found no release to offer. The text of the repository's answer in it is
/// shortened and quoted.
#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("cancelled")]
    Cancelled,
    #[error("{repository} is not a repository address like https://host/owner/name")]
    Repository { repository: String },
    #[error("no connection to {address}: {detail}")]
    NoConnection { address: String, detail: String },
    #[error("{address} answered with HTTP status {status}")]
    Status { address: String, status: u16 },
    #[error("{address} sent no whole answer within {limit} ms")]
    Slow { address: String, limit: u128 },
    #[error("{address} sent no release list: {detail}")]
    Unreadable { address: String, detail: String },
    #[error("{repository} has no release that is not a test release")]
    NoRelease { repository: String },
    #[error("the release {version:?} of {repository} cannot be a folder name")]
    BadVersion { repository: String, version: String },
    /// `build` is the build's name as the list names it, which the window says beside the release.
    #[error("the release {version:?} of {repository} has no archive")]
    NoArchive {
        build: String,
        repository: String,
        version: String,
    },
    #[error("the release {version:?} of {repository} has more than one archive: {names:?}")]
    SeveralArchives {
        build: String,
        repository: String,
        version: String,
        names: Vec<String>,
    },
}

/// Why a build is not installed or removed. The version that was in use before stays in use.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("cancelled")]
    Cancelled,
    #[error("another launcher is installing or removing a build")]
    Busy,
    #[error("the build id {id:?} cannot be part of a folder name")]
    BadId { id: String },
    #[error("cannot get {id} {version:?}: {source}")]
    Fetch {
        id: String,
        version: String,
        source: Box<FetchError>,
    },
    #[error("the release {version:?} of {id} has no {executable}")]
    NoExecutable {
        id: String,
        version: String,
        executable: String,
    },
    #[error("the release {version:?} of {id} holds {executable} both at its top and in its folder")]
    TwoExecutables {
        id: String,
        version: String,
        executable: String,
    },
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

#[cfg(test)]
#[path = "../../tests/builds/mod.rs"]
mod tests;
