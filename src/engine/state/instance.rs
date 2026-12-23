//! The claims on the launcher's files: one launcher per config folder and one per data folder.
//! Both are let go when the process ends, however it ends.
//!
//! The config folder is shared by every launcher of this user and holds the settings. On Linux its
//! claim is a name in the abstract socket namespace: a refused start writes nothing at all. Windows
//! and macOS have no such namespace, so there the claim is a lock file inside the folder, held like
//! the data folder's. The data folder's claim is a lock file inside it on every system, because
//! that folder is the person's to move.

#[cfg(not(target_os = "linux"))]
use std::fs::OpenOptions;
use std::fs::{self, File, TryLockError};
use std::io;
use std::iter;
#[cfg(target_os = "linux")]
use std::os::linux::net::SocketAddrExt;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
#[cfg(all(unix, not(target_os = "linux")))]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use super::{DataFolderError, StartError};
#[cfg(windows)]
use crate::engine::saves::while_in_use;

const LOCK_FILE: &str = "instance.lock";
#[cfg(target_os = "linux")]
const CLAIM_PREFIX: &str = "sixstar/";
/// How long a new launcher waits for one that is closing to let go of the config folder, so that
/// a relaunched launcher starts without meeting the old one's claim.
const CLOSING_WAIT: Duration = Duration::from_secs(2);
/// The wait between two tries at the config folder's claim.
const CLOSING_STEP: Duration = Duration::from_millis(25);

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct ConfigClaim {
    _listener: UnixListener,
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub(super) struct ConfigClaim {
    _file: File,
}

impl ConfigClaim {
    /// Takes the claim on the config folder, waiting a short, bounded time for a launcher that is
    /// closing to let go of it. A launcher that is still running keeps it past that wait, and the
    /// second start is then told the config folder is in use.
    pub(super) fn acquire(config_folder: &Path) -> Result<Self, StartError> {
        let deadline = Instant::now() + CLOSING_WAIT;
        loop {
            match Self::try_acquire(config_folder) {
                Err(StartError::ConfigInUse { .. }) if Instant::now() < deadline => {
                    thread::sleep(CLOSING_STEP);
                }
                result => return result,
            }
        }
    }

    fn try_acquire(config_folder: &Path) -> Result<Self, StartError> {
        #[cfg(target_os = "linux")]
        {
            let name = format!(
                "{CLAIM_PREFIX}{:016x}",
                fingerprint(&named_path(config_folder))
            );
            let address = SocketAddr::from_abstract_name(name.as_bytes()).map_err(|source| {
                StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }
            })?;
            match UnixListener::bind_addr(&address) {
                Ok(listener) => Ok(Self {
                    _listener: listener,
                }),
                Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                    Err(StartError::ConfigInUse {
                        path: config_folder.to_owned(),
                    })
                }
                Err(source) => Err(StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            // The lock file needs the folder. A launcher that is refused opens the lock of the one
            // before it and writes nothing; what the folder holds besides it is untouched.
            fs::create_dir_all(config_folder).map_err(|source| StartError::ConfigFolder {
                path: config_folder.to_owned(),
                source,
            })?;
            // A folder an earlier run closed to others would refuse the lock file; the caller
            // closes it again once the claim is held.
            super::settings::close_to_others(config_folder).map_err(|source| {
                StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }
            })?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(config_folder.join(LOCK_FILE))
                .map_err(|source| StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                })?;
            match file.try_lock() {
                Ok(()) => Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) => Err(StartError::ConfigInUse {
                    path: config_folder.to_owned(),
                }),
                Err(TryLockError::Error(source)) => Err(StartError::ConfigFolder {
                    path: config_folder.to_owned(),
                    source,
                }),
            }
        }
    }
}

/// The folder's canonical path, so that two spellings of it share one name; the folder itself may
/// not exist yet, then its parent is resolved and the name kept.
#[cfg(target_os = "linux")]
fn named_path(config_folder: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(config_folder) {
        return resolved;
    }
    match (config_folder.parent(), config_folder.file_name()) {
        (Some(parent), Some(name)) => fs::canonicalize(parent)
            .map_or_else(|_| config_folder.to_owned(), |parent| parent.join(name)),
        _ => config_folder.to_owned(),
    }
}

/// FNV-1a over the folder's bytes: the abstract name must not spell the person's path out.
#[cfg(target_os = "linux")]
fn fingerprint(path: &Path) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in path.as_os_str().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[derive(Debug)]
pub(super) struct DataClaim {
    file: File,
    #[cfg(any(target_os = "linux", windows))]
    pub(super) root: (u64, u64),
    #[cfg(any(target_os = "linux", windows))]
    pub(super) saving: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// What says to other launchers that this one gets a game ready, while a judgement keeps it.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) setup: std::sync::Mutex<std::sync::Weak<File>>,
}

/// Whether a launcher has claimed the data folder before: the lock file stays after the claim.
pub(super) fn was_claimed(data_folder: &Path) -> bool {
    fs::symlink_metadata(data_folder.join(LOCK_FILE)).is_ok()
}

/// Whether another launcher holds the data folder now. Only reads: it is asked before the folder
/// is judged, which may never let anything be written there.
pub(super) fn held_by_another(data_folder: &Path) -> bool {
    let path = data_folder.join(LOCK_FILE);
    if !path.symlink_metadata().is_ok_and(|entry| entry.is_file()) {
        return false;
    }
    File::open(path)
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

impl DataClaim {
    pub(super) fn acquire_with(
        data_folder: &Path,
        link: impl Fn(&Path, &Path) -> io::Result<()> + Copy,
    ) -> Result<Self, StartError> {
        fs::create_dir_all(data_folder).map_err(|source| data_folder_error(data_folder, source))?;
        let lock = data_folder.join(LOCK_FILE);
        // Where a launcher has been, one may be running, and a refusal must leave no lock file
        // behind; the probes leave no file behind in either phase.
        #[cfg(any(target_os = "linux", windows))]
        let claimed_before = crate::engine::saves::file_or_missing(&lock)
            .map_err(|source| data_folder_error(data_folder, source))?;
        #[cfg(not(any(target_os = "linux", windows)))]
        let claimed_before = lock.exists();
        if !claimed_before {
            check_takes_new_files(data_folder)?;
            check_makes_links(data_folder, link)?;
        }
        #[cfg(any(target_os = "linux", windows))]
        let root = crate::engine::saves::root_id(data_folder)
            .map_err(|source| data_folder_error(data_folder, source))?;
        #[cfg(any(target_os = "linux", windows))]
        let file = crate::engine::saves::lock_file(&lock, true);
        #[cfg(not(any(target_os = "linux", windows)))]
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(lock);
        let file = file.map_err(|source| data_folder_error(data_folder, source))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(StartError::DataInUse {
                    path: data_folder.to_owned(),
                });
            }
            Err(TryLockError::Error(source)) => {
                return Err(data_folder_error(data_folder, source));
            }
        }
        if claimed_before {
            check_takes_new_files(data_folder)?;
            check_makes_links(data_folder, link)?;
        }
        let claim = Self {
            file,
            #[cfg(any(target_os = "linux", windows))]
            root,
            #[cfg(any(target_os = "linux", windows))]
            saving: std::sync::Arc::default(),
            #[cfg(any(target_os = "linux", windows))]
            setup: std::sync::Mutex::default(),
        };
        claim
            .verify(data_folder)
            .map_err(|source| data_folder_error(data_folder, source))?;
        Ok(claim)
    }

    pub(super) fn verify(&self, folder: &Path) -> io::Result<()> {
        let path = folder.join(LOCK_FILE);
        #[cfg(any(target_os = "linux", windows))]
        let same = self.root == crate::engine::saves::root_id(folder)?
            && crate::engine::saves::lock_matches(&path, &self.file)?;
        #[cfg(not(any(target_os = "linux", windows)))]
        let same = {
            use std::os::unix::fs::MetadataExt;
            let metadata = path.symlink_metadata()?;
            let held = self.file.metadata()?;
            metadata.is_file()
                && metadata.nlink() == 1
                && metadata.dev() == held.dev()
                && metadata.ino() == held.ino()
        };
        if !same {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

/// Makes a new file in the data folder and in its log folder and removes it again: a file or
/// folder that an earlier run left there says nothing about what can be made now. A missing log
/// folder is left for the first log to make.
fn check_takes_new_files(data_folder: &Path) -> Result<(), StartError> {
    let logs = data_folder.join(super::log::FOLDER);
    let logs_exist = fs::symlink_metadata(&logs).is_ok();
    for folder in iter::once(data_folder).chain(logs_exist.then_some(logs.as_path())) {
        make_and_remove_file(folder).map_err(|source| data_folder_error(folder, source))?;
    }
    Ok(())
}

/// Anything can lie in the log folder of a chosen data folder, so a name that is taken is stepped
/// around and never opened: it can be a link to a file of the person.
fn make_and_remove_file(folder: &Path) -> io::Result<()> {
    let mut number = 0_u64;
    loop {
        let path = folder.join(format!(".write-check-{number}"));
        match File::create_new(&path) {
            Ok(_) => return remove_probe(&path),
            Err(error) if super::name_is_taken(&path, &error) => {
                number = number.wrapping_add(1);
            }
            Err(error) => return Err(error),
        }
    }
}

/// A virus scanner opens a file just made, and Windows removes none that it holds.
fn remove_probe(path: &Path) -> io::Result<()> {
    while_in_use(path, || fs::remove_file(path))
}

/// Only Windows refuses what another program has open.
#[cfg(not(windows))]
fn while_in_use<T>(_path: &Path, step: impl Fn() -> io::Result<T>) -> io::Result<T> {
    step()
}

/// Refuses a data folder where no hard link can be made, as FAT and exFAT allow none: an archive
/// with a link could not be unpacked there. A probe file is made and linked under the folder; any
/// failure but a name that is taken means the drive cannot link. A first claim probes before its
/// lock file is made; a folder claimed before is probed with the claim held.
fn check_makes_links(
    data_folder: &Path,
    link: impl Fn(&Path, &Path) -> io::Result<()> + Copy,
) -> Result<(), StartError> {
    links_can_be_made_with(data_folder, link).map_err(|_| {
        DataFolderError::NoLinks {
            path: data_folder.to_owned(),
        }
        .into()
    })
}

/// Whether a file just made in the folder can gain a second name through `link`. The probe's names
/// are stepped around whatever lies there already, as nothing in a chosen data folder is opened.
fn links_can_be_made_with(
    folder: &Path,
    link: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut number = 0_u64;
    loop {
        let source = folder.join(format!(".link-check-{number}"));
        let second = folder.join(format!(".link-check-{number}.link"));
        let file = match File::create_new(&source) {
            Ok(file) => file,
            Err(error) if super::name_is_taken(&source, &error) => {
                number = number.wrapping_add(1);
                continue;
            }
            Err(error) => return Err(error),
        };
        // Windows opens the folder for writing to link into it, as it does for a rename.
        match while_in_use(&second, || link(&source, &second)) {
            Ok(()) => {
                drop(file);
                remove_probe(&second)?;
                return remove_probe(&source);
            }
            Err(error) if super::name_is_taken(&second, &error) => {
                drop(file);
                remove_probe(&source)?;
                number = number.wrapping_add(1);
            }
            Err(error) => {
                drop(file);
                remove_probe(&source)?;
                return Err(error);
            }
        }
    }
}

fn data_folder_error(folder: &Path, source: io::Error) -> StartError {
    let path = folder.to_owned();
    match source.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            DataFolderError::NotWritable { path }.into()
        }
        _ => DataFolderError::Io { path, source }.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A folder of the tests' own: under the build's temporary folder when cargo names one, else
    /// the system's, neither of which is a person's path.
    fn test_folder(name: &str) -> PathBuf {
        let root =
            std::env::var_os("CARGO_TARGET_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        root.join(format!("{name}-{}", std::process::id()))
    }

    #[test]
    fn a_folder_on_a_read_only_file_system_counts_as_not_writable() {
        let error = data_folder_error(Path::new("/data"), io::ErrorKind::ReadOnlyFilesystem.into());
        assert!(
            matches!(
                &error,
                StartError::DataFolder(DataFolderError::NotWritable { path }) if path == "/data"
            ),
            "{error:?}"
        );
    }

    /// A drive where a link cannot be made refuses the data folder, and the probe leaves nothing
    /// behind.
    #[test]
    fn a_folder_that_cannot_make_links_is_refused() {
        let folder = test_folder("sixstar-link-check");
        fs::create_dir_all(&folder).expect("create the probe folder");
        let refuse = |_: &Path, _: &Path| Err(io::ErrorKind::Unsupported.into());
        let error = links_can_be_made_with(&folder, refuse).expect_err("no links");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(
            fs::read_dir(&folder)
                .expect("list the folder")
                .next()
                .is_none(),
            "the probe left a file behind"
        );
        let error = StartError::from(DataFolderError::NoLinks {
            path: folder.clone(),
        });
        assert!(
            error.to_string().contains(&folder.display().to_string()),
            "{error}"
        );
        fs::remove_dir(&folder).expect("remove the probe folder");
    }

    /// Nobody is told that their drive makes no links because another program had the folder open.
    #[cfg(windows)]
    #[test]
    fn a_link_refused_while_the_folder_is_in_use_is_made_a_moment_later() {
        let folder = test_folder("sixstar-link-in-use");
        fs::create_dir_all(&folder).expect("create the probe folder");
        let in_use = std::cell::Cell::new(true);
        links_can_be_made_with(&folder, |source, second| {
            if in_use.replace(false) {
                return Err(io::Error::from_raw_os_error(32));
            }
            fs::hard_link(source, second)
        })
        .expect("the link is made at the second try");
        fs::remove_dir(&folder).expect("the probe left nothing behind");
    }

    /// A data folder on a drive without links is refused when the launcher claims it, before a
    /// lock file is made, and the sentence names the folder.
    #[test]
    fn a_folder_that_cannot_make_links_is_refused_when_the_launcher_claims_it() {
        let root = test_folder("sixstar-open-no-links");
        fs::create_dir_all(&root).expect("create the test folder");
        let folders = crate::engine::state::Folders {
            config: root.join("config-home"),
            data: root.join("data-home"),
        };
        let data = super::super::resolve(&folders.data);
        let mut state =
            crate::engine::state::State::open(folders.clone()).expect("open the folders");
        state.settings_mut().game_folder = Some(root.join("game"));
        state.settings_mut().game_exe = Some(root.join("game").join("game.exe"));
        let result = state.judge_with_links(|_, _| Err(io::ErrorKind::Unsupported.into()), true);
        drop(state);
        let error = result.expect_err("no links");
        let sentence = error.to_string();
        assert!(sentence.contains(&data.display().to_string()), "{sentence}");
        assert!(
            matches!(
                &error,
                StartError::DataFolder(DataFolderError::NoLinks { path }) if path == &data
            ),
            "{error:?}"
        );
        assert!(
            !folders.data.join(LOCK_FILE).exists(),
            "the refusal left a lock file in the data folder"
        );
        fs::remove_dir_all(&root).expect("remove the test folder");
    }

    /// A folder where links work is accepted, and one where every probe name is taken steps past
    /// them without opening anything.
    #[test]
    fn a_folder_that_makes_links_is_accepted_and_taken_names_are_stepped_past() {
        let folder = test_folder("sixstar-link-ok");
        fs::create_dir_all(&folder).expect("create the probe folder");
        links_can_be_made_with(&folder, |source, second| fs::hard_link(source, second))
            .expect("links can be made");
        assert!(
            fs::read_dir(&folder)
                .expect("list the folder")
                .next()
                .is_none(),
            "the probe left a file behind"
        );

        // A folder and a file with the first names: the probe steps past them, untouched.
        fs::create_dir_all(folder.join(".link-check-0.link")).expect("take the link name");
        fs::write(folder.join(".link-check-1"), "a person's file").expect("take the source name");
        links_can_be_made_with(&folder, |source, second| fs::hard_link(source, second))
            .expect("links can be made beside the taken names");
        let mut left: Vec<String> = fs::read_dir(&folder)
            .expect("list the folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        left.sort();
        assert_eq!(left, [".link-check-0.link", ".link-check-1"]);
        fs::remove_dir_all(&folder).expect("remove the probe folder");
    }
}
