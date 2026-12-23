//! Which installation the running program is.
//!
//! The table of `docs/research/v1/self-update.md`, "Which installation this is", answers from the
//! running program's own path and the file itself, before anything is offered as a one-click
//! update.

#[cfg(windows)]
use std::fs::OpenOptions;
use std::fs::{self, File};
use std::io;
#[cfg(windows)]
use std::path::Component;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt as _;

#[cfg(windows)]
pub(super) const SHARE_READ: u32 = 1;
#[cfg(windows)]
pub(super) const SHARE_WRITE: u32 = 2;
#[cfg(windows)]
pub(super) const SHARE_DELETE: u32 = 4;
#[cfg(windows)]
pub(super) const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// The running program's own file and the path it was started from.
#[derive(Debug)]
pub struct Running {
    path: PathBuf,
    file: File,
    identity: Identity,
}

/// What a file is to the system: on Unix the device and inode, on Windows the volume serial
/// number and file index.
#[cfg(unix)]
pub(super) type Identity = (u64, u64);
#[cfg(windows)]
pub(super) type Identity = (u64, u64);

/// Which installation the running file is, as [`Running::installation`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    /// A regular file the person owns, in a folder they may write: the launcher may replace it at
    /// `path`.
    Replaceable { path: PathBuf },
    /// A package's file or one owned by another account: nothing is replaced, and the window names
    /// the package manager where one is known.
    Package {
        path: PathBuf,
        manager: Option<PackageManager>,
    },
    /// A development build: nothing is offered.
    Development { path: PathBuf },
    /// Which file a replacement would touch cannot be told: nothing is replaced, and today's copy
    /// into the download folder stays.
    Unclear { path: PathBuf, reason: Unclear },
}

impl Installation {
    /// The running file's path, whichever row answered.
    pub fn path(&self) -> &Path {
        match self {
            Self::Replaceable { path }
            | Self::Package { path, .. }
            | Self::Development { path }
            | Self::Unclear { path, .. } => path,
        }
    }
}

/// The package manager a package install belongs to, where the system names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Pacman,
    Apt,
    Dnf,
    Zypper,
    Nix,
    Flatpak,
    Snap,
}

impl PackageManager {
    /// Its command name, as a person types it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pacman => "pacman",
            Self::Apt => "apt",
            Self::Dnf => "dnf",
            Self::Zypper => "zypper",
            Self::Nix => "nix",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
        }
    }
}

/// Why nothing is replaced at the running file's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unclear {
    /// The path no longer names the running file: deleted, moved, replaced by another program,
    /// or not a plain file.
    PathChanged,
    /// The running file has more than one hard link.
    Linked,
    /// The file lies inside a macOS `.app` bundle.
    Bundle,
    /// The folder the file lies in is not writable by the person.
    NotWritable,
}

impl Running {
    /// Asks the system for this program's own file. On Linux that is `/proc/self/exe`, which is the
    /// AppImage itself: nothing is mounted or unpacked.
    pub fn current() -> io::Result<Self> {
        let path = std::env::current_exe()?;
        #[cfg(target_os = "linux")]
        let file = File::open("/proc/self/exe")?;
        #[cfg(not(target_os = "linux"))]
        let file = open_following(&path)?;
        let identity = identity_of(&file)?;
        Ok(Self {
            path,
            file,
            identity,
        })
    }

    /// The file at `path`, taken as the running file: what a test hands in, and a caller that
    /// knows the program's own path already.
    pub fn at(path: &Path) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        let file = open_following(&path)?;
        let identity = identity_of(&file)?;
        Ok(Self {
            path,
            file,
            identity,
        })
    }

    /// The path the program was started from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Which installation this is, by the table.
    pub fn installation(&self) -> Installation {
        let path = self.path.clone();
        answer(&path, &self.facts(), &system_has_manager)
    }

    /// The running file's own handle.
    pub(super) fn file(&self) -> &File {
        &self.file
    }

    /// What tells the running file from another file at its path.
    pub(super) fn identity(&self) -> Identity {
        self.identity
    }

    /// What the table asks about the file and its folder now.
    fn facts(&self) -> Facts {
        let plain = open_plain(&self.path).ok().flatten();
        let names_running = plain
            .as_ref()
            .and_then(|file| identity_of(file).ok())
            .is_some_and(|identity| identity == self.identity);
        let links = if names_running {
            links_of(&self.file).unwrap_or(2)
        } else {
            1
        };
        let owner_self = if names_running {
            owner_is_self(&self.file).unwrap_or(false)
        } else {
            true
        };
        let folder_writable = self.path.parent().is_some_and(folder_writable);
        Facts {
            names_running,
            links,
            owner_self,
            folder_writable,
            bundle: inside_bundle(&self.path),
        }
    }
}

/// What the rows after the path checks ask about the file.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per fact the table's rows ask about"
)]
pub(super) struct Facts {
    /// The path is a plain file with the running file's identity.
    pub(super) names_running: bool,
    pub(super) links: u64,
    pub(super) owner_self: bool,
    pub(super) folder_writable: bool,
    pub(super) bundle: bool,
}

/// The rows of the table, in its order.
pub(super) fn answer(
    path: &Path,
    facts: &Facts,
    has_manager: &dyn Fn(&str) -> bool,
) -> Installation {
    if in_package_place(path) {
        return Installation::Package {
            path: path.to_owned(),
            manager: manager_for(path, has_manager),
        };
    }
    if is_build_folder(path) {
        return Installation::Development {
            path: path.to_owned(),
        };
    }
    if !facts.names_running {
        return Installation::Unclear {
            path: path.to_owned(),
            reason: Unclear::PathChanged,
        };
    }
    if facts.links > 1 {
        return Installation::Unclear {
            path: path.to_owned(),
            reason: Unclear::Linked,
        };
    }
    if facts.bundle {
        return Installation::Unclear {
            path: path.to_owned(),
            reason: Unclear::Bundle,
        };
    }
    if !facts.owner_self {
        return Installation::Package {
            path: path.to_owned(),
            manager: manager_for(path, has_manager),
        };
    }
    if !facts.folder_writable {
        return Installation::Unclear {
            path: path.to_owned(),
            reason: Unclear::NotWritable,
        };
    }
    Installation::Replaceable {
        path: path.to_owned(),
    }
}

/// Whether the path lies where a package manager puts its files.
#[cfg(unix)]
fn in_package_place(path: &Path) -> bool {
    ["/usr", "/opt", "/nix", "/gnu", "/app", "/snap"]
        .iter()
        .any(|folder| path.starts_with(folder))
}

#[cfg(windows)]
fn in_package_place(path: &Path) -> bool {
    path.components().any(|part| match part {
        Component::Normal(name) => name.to_str().is_some_and(|name| {
            name.eq_ignore_ascii_case("Program Files")
                || name.eq_ignore_ascii_case("Program Files (x86)")
        }),
        _ => false,
    })
}

/// The package manager that owns a file at `path`, where the system and the file's place say.
/// Windows names none.
#[cfg(unix)]
pub(super) fn manager_for(
    path: &Path,
    has_manager: &dyn Fn(&str) -> bool,
) -> Option<PackageManager> {
    if path.starts_with("/nix") {
        return Some(PackageManager::Nix);
    }
    if path.starts_with("/snap") {
        return Some(PackageManager::Snap);
    }
    if path.starts_with("/app") {
        return Some(PackageManager::Flatpak);
    }
    // `/gnu` is Guix's, which the list of names does not hold, and the others are no package's.
    if path.starts_with("/gnu") {
        return None;
    }
    if path.starts_with("/usr") || path.starts_with("/opt") {
        for (program, manager) in [
            ("pacman", PackageManager::Pacman),
            ("apt", PackageManager::Apt),
            ("dnf", PackageManager::Dnf),
            ("zypper", PackageManager::Zypper),
        ] {
            if has_manager(program) {
                return Some(manager);
            }
        }
    }
    None
}

#[cfg(not(unix))]
pub(super) fn manager_for(
    _path: &Path,
    _has_manager: &dyn Fn(&str) -> bool,
) -> Option<PackageManager> {
    None
}

/// Whether the system has a program of this name where packages of the system put theirs.
#[cfg(unix)]
fn system_has_manager(program: &str) -> bool {
    ["/usr/bin", "/usr/sbin", "/bin", "/sbin"]
        .iter()
        .any(|folder| Path::new(folder).join(program).is_file())
}

#[cfg(not(unix))]
fn system_has_manager(_program: &str) -> bool {
    false
}

/// `debug` or `release` directly under a folder that holds cargo's `CACHEDIR.TAG`.
fn is_build_folder(path: &Path) -> bool {
    let Some(folder) = path.parent() else {
        return false;
    };
    if !matches!(
        folder.file_name().and_then(|name| name.to_str()),
        Some("debug" | "release")
    ) {
        return false;
    }
    folder.parent().is_some_and(|target| {
        fs::symlink_metadata(target.join("CACHEDIR.TAG")).is_ok_and(|meta| meta.is_file())
    })
}

#[cfg(target_os = "macos")]
fn inside_bundle(path: &Path) -> bool {
    path.ancestors().skip(1).any(|folder| {
        folder
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
    })
}

#[cfg(not(target_os = "macos"))]
fn inside_bundle(_path: &Path) -> bool {
    false
}

/// The identity of the open file.
#[cfg(unix)]
pub(super) fn identity_of(file: &File) -> io::Result<Identity> {
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
pub(super) fn identity_of(file: &File) -> io::Result<Identity> {
    let info = winapi_util::file::information(file)?;
    Ok((info.volume_serial_number(), info.file_index()))
}

/// The identity of the plain file at `path`, or `None` when nothing plain lies there: a folder, a
/// link, a device or nothing at all.
pub(super) fn path_identity(path: &Path) -> io::Result<Option<Identity>> {
    match open_plain(path)? {
        Some(file) => identity_of(&file).map(Some),
        None => Ok(None),
    }
}

/// Opens `path` for reading only when it is a plain file, without following a link at it.
pub(super) fn open_plain(path: &Path) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let file = match open_nofollow(path) {
        Ok(file) => file,
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
            return Ok(None);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    Ok(Some(file))
}

#[cfg(unix)]
fn open_nofollow(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    match open(path, flags, Mode::empty()) {
        Ok(descriptor) => Ok(File::from(descriptor)),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
fn open_nofollow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .share_mode(SHARE_READ | SHARE_WRITE | SHARE_DELETE)
        .open(path)
}

/// Opens `path` for reading, following a link at it: the running file is always the file a link
/// leads to, and the table refuses the link itself as a place to replace.
#[cfg(unix)]
fn open_following(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn open_following(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ | SHARE_WRITE | SHARE_DELETE)
        .open(path)
}

#[cfg(unix)]
fn links_of(file: &File) -> Option<u64> {
    file.metadata().ok().map(|metadata| metadata.nlink())
}

#[cfg(windows)]
fn links_of(file: &File) -> Option<u64> {
    winapi_util::file::information(file)
        .ok()
        .map(|info| info.number_of_links())
}

#[cfg(unix)]
fn owner_is_self(file: &File) -> Option<bool> {
    let metadata = file.metadata().ok()?;
    Some(metadata.uid() == rustix::process::geteuid().as_raw())
}

#[cfg(windows)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Unix body reads the file's owner and may fail; the caller keeps one shape"
)]
fn owner_is_self(_file: &File) -> Option<bool> {
    // Windows decides who may write by the folder's ACLs, which the folder row below asks.
    Some(true)
}

#[cfg(unix)]
fn folder_writable(folder: &Path) -> bool {
    rustix::fs::access(folder, rustix::fs::Access::WRITE_OK).is_ok()
}

#[cfg(windows)]
fn folder_writable(folder: &Path) -> bool {
    // `FILE_ADD_FILE`: the right to make a file in this folder. `BACKUP_SEMANTICS` opens a folder
    // itself without opening something inside it.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_ADD_FILE: u32 = 0x0002;
    OpenOptions::new()
        .access_mode(FILE_ADD_FILE)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .share_mode(SHARE_READ | SHARE_WRITE | SHARE_DELETE)
        .open(folder)
        .is_ok()
}
