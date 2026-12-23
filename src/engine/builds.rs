//! Builds beside larp's official release, each from its maker's newest release in the repository
//! the signed list names.
//!
//! A source has its own `tools/maker-<digest>/`, including unfinished downloads. Its
//! `.installed.json` names the source and version in use. Only a complete version with the
//! selected executable replaces it, with one rename. A maker's checksums protect transfers,
//! not against the maker: the signed list pins no digest for these downloads.

mod release;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::engine::fetch::{
    self, Archive, Cancel, Conduct, Download, FetchError, Progress, Sha256, Sums, Unpinned,
};
use crate::engine::list::{self, Build};
#[cfg(target_os = "linux")]
use crate::engine::mods::{self, Tools};
#[cfg(target_os = "linux")]
use crate::engine::setup::{self, SetupError};
use crate::engine::state::DataFolder;

pub(crate) use release::{Pace, is_archive};

const TOOLS: &str = "tools";
const INSTALLED: &str = ".installed.json";
const INSTALLED_NEW: &str = ".installed.json.new";
const CLAIM: &str = ".builds.lock";
/// Below the tools.
#[cfg(target_os = "linux")]
const PREPARED: &str = ".setup/makers";

/// The signed fields that identify which code the person agreed to install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    id: String,
    pub(crate) repository: String,
    executable: String,
    tag_prefix: Option<String>,
    archive_name: Option<String>,
    archive_parts: Option<u16>,
    /// Fields a newer launcher wrote. The settings keep them, and such a source equals none that
    /// this launcher reads from the list, so it proves nothing here.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Source {
    /// Display text, list order, eligibility and the release version do not select a source.
    pub fn of(build: &Build) -> Self {
        Self {
            id: build.id.clone(),
            repository: build.repository.clone(),
            executable: build.executable.clone(),
            tag_prefix: build.tag_prefix.clone(),
            archive_name: build.archive_name.clone(),
            archive_parts: build.archive_parts,
            unknown: Map::new(),
        }
    }

    /// A fixed-length, case-independent folder key. The record also holds the fields themselves.
    pub fn key(&self) -> Sha256 {
        let bytes = serde_json::to_vec(self).expect("a source holds only strings and a count");
        let mut sum = [0; 32];
        sum.copy_from_slice(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes).as_ref());
        sum.into()
    }
}

/// A build's newest release, as its repository names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its tag, which names the version's folder.
    pub version: String,
    /// Whole seconds since 1970, then decimal digits without trailing zeroes.
    pub published: u64,
    pub fraction: String,
    /// The name of its one archive.
    pub asset: String,
    /// The archive's size in bytes, as the release names it.
    pub size: u64,
    pub(crate) source: Sha256,
    pub(crate) download: Download,
    pub(crate) sums: Option<Sums>,
    pub(crate) archive: Archive,
}

/// The installed version of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The source key also separates the prepared links of otherwise identical versions.
    pub source: Sha256,
    /// Identifies the downloaded bytes, not a signed checksum.
    pub sha256: Sha256,
    pub id: String,
    pub version: String,
    /// Whole seconds since 1970, then decimal digits without trailing zeroes.
    pub published: u64,
    pub fraction: String,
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
    /// An unavailable repository leaves the last offer alone. A refused release withdraws it.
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
        let found = release::newest(pace, build, cancel).inspect_err(|error| {
            if error.withdraws_offer()
                || self
                    .get(&build.id)
                    .is_some_and(|old| old.source != Source::of(build).key())
            {
                self.0.remove(&build.id);
            }
        })?;
        let kept = self.0.entry(build.id.clone()).insert_entry(found);
        Ok(kept.into_mut())
    }
}

impl LookupError {
    pub(crate) fn withdraws_offer(&self) -> bool {
        matches!(
            self,
            Self::NoArchive { .. }
                | Self::SeveralArchives { .. }
                | Self::BadVersion { .. }
                | Self::Unreadable { refused: true, .. }
                | Self::NoRelease { .. }
                | Self::Repository { .. }
        )
    }
}

/// What the build's card offers: the release when it is newer than the installed version, or when
/// no version is installed.
pub fn offer(release: &Release, installed: Option<&Installed>) -> Option<Offer> {
    let newer = installed.is_none_or(|installed| {
        installed.source != release.source
            || (installed.version != release.version
                && (release.published, &release.fraction)
                    > (installed.published, &installed.fraction))
    });
    newer.then(|| Offer {
        version: release.version.clone(),
        size: release.size,
    })
}

/// The build's installed version, when one is complete in the data folder and holds the executable
/// the list names for it. Asks no network and changes nothing.
pub fn installed(data_folder: &Path, build: &Build) -> Option<Installed> {
    installed_state(data_folder, build).ok().flatten()
}

/// `.installed.json` is there and cannot be read as a record of this source, so which version is
/// installed cannot be told.
#[derive(Debug)]
pub(crate) struct UnreadableInstalled;

/// The build's installed version, keeping apart a maker folder whose `.installed.json` is there
/// and cannot be read (`Err`) from one with no version installed (`Ok(None)`). Asks no network
/// and changes nothing.
pub(crate) fn installed_state(
    data_folder: &Path,
    build: &Build,
) -> Result<Option<Installed>, UnreadableInstalled> {
    let source = Source::of(build);
    let key = source.key();
    let Ok(name) = folder_name(build, key) else {
        return Ok(None);
    };
    let folder = data_folder.join(TOOLS).join(name);
    let record = match Record::state(&folder, &source) {
        Ok(RecordState::Read(record)) => *record,
        Ok(RecordState::Unreadable) => return Err(UnreadableInstalled),
        Err(InstallError::File { .. } | InstallError::DiskFull { .. }) => {
            return Err(UnreadableInstalled);
        }
        Ok(RecordState::Absent) | Err(_) => return Ok(None),
    };
    let Some(files) = fetch::complete_files(&folder.join(record.slot()), record.sha256) else {
        return Ok(None);
    };
    let executable = PathBuf::from(&build.executable);
    let Ok(root) = release_root(&files, &executable) else {
        return Ok(None);
    };
    Ok(Some(record.installed(key, root, executable)))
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
    refuse_taken(data_folder)?;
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
    let source = Source::of(build);
    let key = source.key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    if release.source != key {
        return Err(InstallError::Source {
            id: build.id.clone(),
        });
    }
    let folder = place.path().join(&name);
    let previous = Record::read(&folder, &source)?;
    // Two tags differing only in case can name the same folder on disk.
    let alternate = previous
        .as_ref()
        .is_some_and(|old| !old.alternate && old.version.eq_ignore_ascii_case(&release.version));
    let unpinned = Unpinned {
        name,
        version: release.version.clone(),
        alternate,
        download: release.download.clone(),
        sums: release.sums.clone(),
        size: release.size,
        archive: release.archive,
    };
    let failed = |source| match source {
        FetchError::Cancelled => InstallError::Cancelled,
        source => InstallError::Fetch {
            id: build.id.clone(),
            version: release.version.clone(),
            source: Box::new(source),
        },
    };
    let (files, sha256) = fetch::fetch_unpinned(conduct, place.path(), &unpinned, cancel, progress)
        .map_err(failed)?;
    // The download can have taken an hour.
    place.check()?;
    let record = Record {
        source,
        version: release.version.clone(),
        published: release.published,
        fraction: release.fraction.clone(),
        alternate,
        sha256,
    };
    let slot = record.slot();
    let candidate = folder.join(&slot);
    let executable = PathBuf::from(&build.executable);
    let root = release_root(&files, &executable).map_err(|missing| {
        if let Err(_leftover) = fetch::remove_version(&candidate) {}
        let (id, version) = (build.id.clone(), release.version.clone());
        let executable = build.executable.clone();
        match missing {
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
        }
    })?;
    if let Some(old) = previous
        && old.version == record.version
        && old.sha256 == sha256
        && old.published == record.published
        && old.fraction == record.fraction
        && let Some(current) = installed(data_folder, build)
        && fetch::same_build(&folder.join(old.slot()), &candidate, cancel, progress)
            .map_err(failed)?
    {
        place.check()?;
        clear_others(&folder, &old.slot());
        return Ok(current);
    }
    place.check()?;
    write_record(&folder, &record, cancel)?;
    place.check()?;
    clear_others(&folder, &slot);
    // As above, a leftover goes with the next install.
    if let Err(_leftover) = place.clear_prepared(key, &executable, Some(&record.version)) {}
    // As [`installed`] names it, whatever a link at `tools` leads to.
    let root = match root.strip_prefix(place.path()) {
        Ok(inside) => data_folder.join(TOOLS).join(inside),
        Err(_elsewhere) => root,
    };
    Ok(record.installed(key, root, executable))
}

/// Removes only this source's files. Other sources of the same id keep their own versions.
///
/// # Errors
///
/// [`InstallError`] if the id is invalid, the folder is busy or removal fails.
pub fn remove(data_folder: &DataFolder, build: &Build) -> Result<(), InstallError> {
    refuse_taken(data_folder)?;
    remove_in(data_folder.path(), build)
}

fn remove_in(data_folder: &Path, build: &Build) -> Result<(), InstallError> {
    let key = Source::of(build).key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    remove_files(&place, &name, key, Path::new(&build.executable))
}

/// Removes the installation a person was shown, and refuses when another one is published by now.
pub(crate) fn remove_confirmed(
    data_folder: &DataFolder,
    build: &Build,
    expected: &Installed,
) -> Result<(), InstallError> {
    refuse_taken(data_folder)?;
    let data_folder = data_folder.path();
    let key = Source::of(build).key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    if installed(data_folder, build).as_ref() != Some(expected) {
        return Err(InstallError::Source {
            id: build.id.clone(),
        });
    }
    remove_files(&place, &name, key, Path::new(&build.executable))
}

/// The caller holds the claim.
fn remove_files(
    place: &Place,
    name: &str,
    key: Sha256,
    executable: &Path,
) -> Result<(), InstallError> {
    let folder = place.path().join(name);
    place.check()?;
    // Without its record the build counts as not installed, whatever a kill leaves of the rest.
    remove_file(&folder.join(INSTALLED))?;
    remove_folder(&folder)?;
    place.check()?;
    place.clear_prepared(key, executable, None)
}

/// Where the folders that `tools` starts this source's versions from lie.
#[cfg(target_os = "linux")]
pub(crate) fn prepared_folder(tools: &Path, key: Sha256) -> PathBuf {
    tools.join(PREPARED).join(key.to_string())
}

/// The `tools` folder one install or removal works in, made when it is not there. On Linux it can
/// lie behind a person's link: the way there is followed once, and nothing is published or deleted
/// once it leads elsewhere.
struct Place(
    #[cfg(target_os = "linux")] Tools,
    #[cfg(not(target_os = "linux"))] PathBuf,
);

#[cfg(target_os = "linux")]
impl Place {
    fn find(data_folder: &Path) -> Result<Self, InstallError> {
        Tools::find(data_folder)
            .and_then(Tools::made)
            .map(Self)
            .map_err(|error| refused(&data_folder.join(TOOLS), error))
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn check(&self) -> Result<(), InstallError> {
        self.0.check().map_err(|error| refused(self.path(), error))
    }

    /// Takes the start folders of the source's versions away, but the one of `kept` and any that
    /// holds a file of the person's.
    fn clear_prepared(
        &self,
        key: Sha256,
        executable: &Path,
        kept: Option<&str>,
    ) -> Result<(), InstallError> {
        let folder = prepared_folder(self.path(), key);
        setup::clear_prepared(&folder, executable, kept).map_err(|error| match error {
            SetupError::File { path, source } => InstallError::File { path, source },
            SetupError::DiskFull { path } => InstallError::DiskFull { path },
            SetupError::Mods(error) => refused(&folder, error),
            other => on_disk(&folder, io::Error::other(other)),
        })
    }
}

#[cfg(not(target_os = "linux"))]
impl Place {
    fn find(data_folder: &Path) -> Result<Self, InstallError> {
        let tools = data_folder.join(TOOLS);
        make_folder(&tools)?;
        Ok(Self(tools))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "only Linux follows a link at `tools`"
    )]
    fn check(&self) -> Result<(), InstallError> {
        Ok(())
    }

    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "only Linux starts a maker's build and has a folder for it"
    )]
    fn clear_prepared(
        &self,
        _key: Sha256,
        _executable: &Path,
        _kept: Option<&str>,
    ) -> Result<(), InstallError> {
        Ok(())
    }
}

/// Refuses a link at `tools` into the game's files or the launcher's own folders, as a start and a
/// change of the mods do.
#[cfg(target_os = "linux")]
fn refuse_taken(data_folder: &DataFolder) -> Result<(), InstallError> {
    Tools::judged(data_folder)
        .map(drop)
        .map_err(|error| refused(&data_folder.path().join(TOOLS), error))
}

#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "only Linux follows a link at `tools`"
)]
fn refuse_taken(_data_folder: &DataFolder) -> Result<(), InstallError> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn refused(tools: &Path, error: mods::Error) -> InstallError {
    match error {
        mods::Error::File(source) => on_disk(tools, source),
        error => InstallError::Tools(error),
    }
}

pub(crate) fn folder_name(build: &Build, key: Sha256) -> Result<String, InstallError> {
    if !fetch::is_plain_name(&build.id) {
        return Err(InstallError::BadId {
            id: build.id.clone(),
        });
    }
    Ok(format!("maker-{key}"))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    source: Source,
    version: String,
    published: u64,
    fraction: String,
    alternate: bool,
    sha256: Sha256,
}

/// What a maker folder's `.installed.json` says.
enum RecordState {
    /// No `.installed.json` is there.
    Absent,
    /// The file is there and does not read as a record of this source.
    Unreadable,
    /// The installed version's record.
    Read(Box<Record>),
}

impl Record {
    /// Nothing also where the record does not prove an installation of this source: nothing starts
    /// from it, and a fresh install replaces it.
    fn read(folder: &Path, source: &Source) -> Result<Option<Self>, InstallError> {
        Ok(match Self::state(folder, source)? {
            RecordState::Read(record) => Some(*record),
            RecordState::Absent | RecordState::Unreadable => None,
        })
    }

    /// What `.installed.json` says, keeping a record that is there and cannot be read apart from
    /// one that is not there.
    fn state(folder: &Path, source: &Source) -> Result<RecordState, InstallError> {
        let path = folder.join(INSTALLED);
        match fs::symlink_metadata(folder) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(InstallError::Source {
                    id: source.id.clone(),
                });
            }
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(RecordState::Absent),
            Err(error) => return Err(on_disk(folder, error)),
        }
        let Some(bytes) = list::read_whole(&path, release::MAX_ANSWER + list::MAX_LIST)
            .map_err(|error| on_disk(&path, error))?
        else {
            return Ok(RecordState::Absent);
        };
        let record = serde_json::from_slice(&bytes).ok().filter(|record: &Self| {
            record.source == *source
                && fetch::is_plain_name(&record.version)
                && !record.fraction.ends_with('0')
                && record.fraction.bytes().all(|byte| byte.is_ascii_digit())
        });
        Ok(match record {
            Some(record) => RecordState::Read(Box::new(record)),
            None => RecordState::Unreadable,
        })
    }

    fn slot(&self) -> String {
        fetch::build_slot(&self.version, self.alternate)
    }

    fn installed(self, source: Sha256, root: PathBuf, executable: PathBuf) -> Installed {
        Installed {
            source,
            sha256: self.sha256,
            id: self.source.id,
            version: self.version,
            published: self.published,
            fraction: self.fraction,
            root,
            executable,
        }
    }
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
fn write_record(folder: &Path, record: &Record, cancel: &Cancel) -> Result<(), InstallError> {
    let (path, new) = (folder.join(INSTALLED), folder.join(INSTALLED_NEW));
    remove_file(&new)?;
    let write = || -> io::Result<()> {
        let mut file = File::create_new(&new)?;
        file.write_all(&serde_json::to_vec(record)?)?;
        file.sync_all()
    };
    write().map_err(|source| on_disk(&new, source))?;
    if cancel.is_cancelled() {
        return Err(InstallError::Cancelled);
    }
    fs::rename(&new, &path).map_err(|source| on_disk(&path, source))?;
    #[cfg(target_os = "linux")]
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(|source| on_disk(folder, source))?;
    Ok(())
}

/// Deletes everything in the folder but the version in use, its claim, its work and the record:
/// older versions and what killed calls left. A leftover is deleted at the next install, so a
/// failure here is none of the caller's.
fn clear_others(folder: &Path, version: &str) {
    let (lock, work) = (format!(".{version}.lock"), format!(".{version}.work"));
    let kept = [version, &lock, &work, INSTALLED].map(OsStr::new);
    if let Err(_leftover) = clear(folder, &kept) {}
}

/// Deletes everything of this launcher's in the folder but what `kept` names: each version by its
/// record, the work on one whole, and the files, whose names all begin with a dot. What cannot be
/// deleted stops nothing; the first failure is given at the end.
fn clear(folder: &Path, kept: &[&OsStr]) -> Result<(), InstallError> {
    let entries = fs::read_dir(folder).map_err(|source| on_disk(folder, source))?;
    let mut outcome = Ok(());
    for entry in entries {
        let entry = entry.map_err(|source| on_disk(folder, source))?;
        let name = entry.file_name();
        if kept.contains(&name.as_os_str()) {
            continue;
        }
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() && fetch::is_work(&name) => fs::remove_dir_all(&path),
            Ok(kind) if kind.is_dir() => fetch::remove_version(&path),
            Ok(_) | Err(_) if name.as_encoded_bytes().starts_with(b".") => fs::remove_file(&path),
            Ok(_) | Err(_) => Ok(()),
        };
        if let Err(source) = removed
            && source.kind() != ErrorKind::NotFound
        {
            outcome = outcome.and_then(|()| Err(on_disk(&path, source)));
        }
    }
    outcome
}

/// The claim on the builds of one data folder, let go when the call or its process ends.
#[derive(Debug)]
pub(crate) struct Claim(File);

impl Claim {
    pub(crate) fn acquire(tools: &Path) -> Result<Self, InstallError> {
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

#[cfg(not(target_os = "linux"))]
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

/// Removes a source's folder, which stays while a version in it holds something of the person's.
fn remove_folder(path: &Path) -> Result<(), InstallError> {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            clear(path, &[])?;
            fs::remove_dir(path)
        }
        Ok(_) => fs::remove_dir_all(path),
        Err(source) => Err(source),
    };
    match removed {
        Err(source)
            if !matches!(
                source.kind(),
                ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Err(on_disk(path, source))
        }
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
    Unreadable {
        address: String,
        detail: String,
        /// A release list was received but cannot authorize a package.
        refused: bool,
    },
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
    #[error("the release was selected for a different source of {id:?}")]
    Source { id: String },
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
    /// A link at `tools` that leads to no folder of its own, or elsewhere by now.
    #[cfg(target_os = "linux")]
    #[error(transparent)]
    Tools(mods::Error),
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

#[cfg(test)]
#[path = "../../tests/builds/mod.rs"]
pub(crate) mod tests;
