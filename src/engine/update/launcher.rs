//! A newer launcher, brought into the person's download folder on one click. Nothing is replaced
//! or started: the person starts the new file.

use std::env;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use aws_lc_rs::digest;
use reqwest::Url;

use super::Updates;
use super::versions::SYSTEM;
use crate::engine::fetch::{
    self, Cancel, Conduct, Existing, FetchError, Kind, Package, Progress, Sha256,
};
use crate::engine::list;
use crate::engine::state::DataFolder;

/// The launcher's package below `tools/`: Linux keeps `sixstar`, and Windows its own name, as it
/// does larp and SDL3, so one data folder used by both keeps one launcher download for each.
#[cfg(target_os = "windows")]
const NAME: &str = "sixstar-windows";
#[cfg(not(target_os = "windows"))]
const NAME: &str = "sixstar";
/// More files of the same name in the download folder than this are not looked past.
const MOST_NAMES: u32 = 100;

/// Where the new launcher lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Got {
    pub version: String,
    /// In the download folder.
    pub path: PathBuf,
}

/// Why the new launcher is not in the download folder.
#[derive(Debug, thiserror::Error)]
pub enum LauncherError {
    #[error("the list names no launcher for this system")]
    NoFile,
    #[error("the download of launcher {version} was damaged and is deleted: {source}")]
    Damaged { version: String, source: FetchError },
    #[error("cannot get launcher {version}: {source}")]
    Fetch { version: String, source: FetchError },
    #[error("cannot put launcher {version} into {}: {source}", path.display())]
    Place {
        version: String,
        path: PathBuf,
        source: io::Error,
    },
}

impl Updates {
    /// Downloads the launcher the list in use names for this system through [`fetch`] into the
    /// judged data folder, and puts a copy into `download_folder`, under a name no other file there
    /// has. Blocks until then, like [`fetch::fetch`].
    pub fn get_launcher(
        &self,
        data_folder: &DataFolder,
        download_folder: &Path,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Got, LauncherError> {
        let launcher = self.with_lists(|lists| lists.current().launcher.clone());
        let (version, file) = launcher
            .and_then(|launcher| {
                let file = launcher
                    .files
                    .into_iter()
                    .find(|file| file.system == SYSTEM)?;
                Some((launcher.version, file.file))
            })
            .ok_or(LauncherError::NoFile)?;
        let conduct = &self.shared.conduct;
        get(
            conduct,
            version,
            &file,
            data_folder.path(),
            download_folder,
            cancel,
            progress,
        )
    }
}

pub(super) fn get(
    conduct: &Conduct,
    version: String,
    file: &list::File,
    data_folder: &Path,
    download_folder: &Path,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Got, LauncherError> {
    let downloaded = download(conduct, data_folder, &version, file, cancel, progress)?;
    let path = place(
        &downloaded.path,
        download_folder,
        &downloaded.name,
        &downloaded.package,
    )
    .map_err(|(path, source)| LauncherError::Place {
        version: version.clone(),
        path,
        source,
    })?;
    Ok(Got { version, path })
}

/// The downloaded launcher file in the data folder.
pub(super) struct Downloaded {
    /// The file itself, in the version's folder of the data folder.
    pub(super) path: PathBuf,
    name: String,
    package: Package,
}

/// Downloads the launcher file through [`fetch`] into the data folder as today, and gives where it
/// lies: nothing is copied beside a download folder here.
pub(super) fn download(
    conduct: &Conduct,
    data_folder: &Path,
    version: &str,
    file: &list::File,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Downloaded, LauncherError> {
    let fetch_error = |source| match source {
        FetchError::WrongSize { .. } | FetchError::WrongSha256 { .. } => LauncherError::Damaged {
            version: version.to_owned(),
            source,
        },
        source => LauncherError::Fetch {
            version: version.to_owned(),
            source,
        },
    };
    // The file keeps the name its address gives it, when that is a plain name.
    let name = file
        .addresses
        .first()
        .and_then(|address| Url::parse(address).ok())
        .and_then(|address| Some(address.path_segments()?.next_back()?.to_owned()))
        .filter(|name| fetch::is_plain_name(name))
        .unwrap_or_else(|| format!("{NAME}-{version}"));
    let package = Package {
        name: NAME.to_owned(),
        version: version.to_owned(),
        addresses: file.addresses.clone(),
        size: file.size,
        sha256: Sha256::from(file.sha256),
        kind: Kind::File { name: name.clone() },
        unpacked_size: 0,
    };
    let folder = fetch::fetch_with(
        conduct,
        data_folder,
        &package,
        Existing::Check,
        cancel,
        progress,
    )
    .map_err(fetch_error)?;
    Ok(Downloaded {
        path: folder.join(&name),
        name,
        package,
    })
}

/// Copies the file into the folder under `name`, or under `name (2)` and so on when another file
/// has the name; a file of the same bytes is taken as it is.
fn place(
    from: &Path,
    folder: &Path,
    name: &str,
    package: &Package,
) -> Result<PathBuf, (PathBuf, io::Error)> {
    DirBuilder::new()
        .recursive(true)
        .create(folder)
        .map_err(|error| (folder.to_owned(), error))?;
    let name = Path::new(name);
    let stem = name.file_stem().and_then(OsStr::to_str).unwrap_or_default();
    let ending = name
        .extension()
        .and_then(OsStr::to_str)
        .map_or_else(String::new, |ending| format!(".{ending}"));
    for number in 1..=MOST_NAMES {
        let candidate = if number == 1 {
            folder.join(name)
        } else {
            folder.join(format!("{stem} ({number}){ending}"))
        };
        let mut new_file = OpenOptions::new();
        new_file.write(true).create_new(true);
        #[cfg(unix)]
        new_file.mode(0o755);
        match new_file.open(&candidate) {
            Ok(mut to) => {
                let copied = File::open(from)
                    .and_then(|mut from| io::copy(&mut from, &mut to))
                    .and_then(|_bytes| to.sync_all());
                if let Err(error) = copied {
                    // The file is the launcher's own: it was made by this call.
                    if let Err(_left) = fs::remove_file(&candidate) {}
                    return Err((candidate, error));
                }
                return Ok(candidate);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                if holds(&candidate, package) {
                    return Ok(candidate);
                }
            }
            Err(error) => return Err((candidate, error)),
        }
    }
    let taken = io::Error::new(ErrorKind::AlreadyExists, "every name is taken");
    Err((folder.join(name), taken))
}

/// Whether the file has the package's size and SHA-256.
fn holds(path: &Path, package: &Package) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() == package.size)
    {
        return false;
    }
    let mut hasher = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 64 << 10];
    let mut file = file;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => {
                let found = <[u8; 32]>::try_from(hasher.finish().as_ref()).ok();
                return found.map(Sha256::from) == Some(package.sha256);
            }
            Ok(read) => hasher.update(buffer.get(..read).unwrap_or_default()),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_unreadable) => return false,
        }
    }
}

/// The person's download folder: on Windows and macOS `Downloads` in the home folder, on Linux
/// `XDG_DOWNLOAD_DIR` in `user-dirs.dirs`, else `Downloads` in the home folder.
pub fn download_folder() -> Option<PathBuf> {
    let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let home = Path::new(&home);
    if !home.is_absolute() {
        return None;
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    return Some(home.join("Downloads"));
    #[cfg(target_os = "linux")]
    {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|config| config.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let named = fs::read_to_string(config.join("user-dirs.dirs"))
            .ok()
            .and_then(|dirs| download_in(&dirs, home));
        Some(named.unwrap_or_else(|| home.join("Downloads")))
    }
}

/// The folder a `user-dirs.dirs` file names: `"$HOME/..."` or an absolute path. The tests drive it
/// on every system, though only Linux reads such a file.
#[cfg(any(target_os = "linux", test))]
pub(super) fn download_in(dirs: &str, home: &Path) -> Option<PathBuf> {
    let value = dirs
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?;
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    let path = match value.strip_prefix("$HOME") {
        Some("") => home.to_owned(),
        Some(rest) => home.join(rest.strip_prefix('/')?.trim_start_matches('/')),
        None if value.starts_with('/') => PathBuf::from(value),
        None => return None,
    };
    // A value without a folder of its own is the home folder, which is no download folder.
    (path != home).then_some(path)
}
