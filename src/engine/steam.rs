//! Adding SixStar to Steam's library: one non-Steam shortcut in every Steam user's `shortcuts.vdf`,
//! for the native Steam folders and on Linux for Flathub's Steam too. Only our own entry's bytes
//! are new; every other entry and every field Steam or a person set stay as they were.
//!
//! Everything the press reads lies in [`Places`], the Steam folders in [`Root`], and Steam's
//! running state comes from the closure given to [`add`], so tests give their own.

mod folder;
mod vdf;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use folder::{Folder, Over, Staged};
#[cfg(target_os = "linux")]
use rustix::io::Errno;
use vdf::Desired;

/// The most bytes a `shortcuts.vdf` may hold for this part to read it.
const MAX_FILE: u64 = 16 << 20;
/// The most bytes a Flatpak override file may hold for this part to read it.
const MAX_OVERRIDE: u64 = 1 << 20;
const SHORTCUT_FILE: &str = "shortcuts.vdf";
const BACKUP_FILE: &str = "shortcuts.vdf.sixstar-backup";
/// SixStar's icon in its own config folder, named by each native shortcut's `icon` field.
const ICON_FILE: &str = "steam-icon.png";
/// SixStar's icon under Flathub Steam's own folder, where its sandbox can read it.
const FLATPAK_ICON_FILE: &str = "sixstar-steam-icon.png";
/// The host-spawn wrapper under Flathub Steam's own folder, where its sandbox can read and run it.
const WRAPPER_FILE: &str = "sixstar-steam-wrapper.sh";
const FLATPAK_APP: &str = ".var/app/com.valvesoftware.Steam";
/// The talk-name Flatpak Steam needs to start SixStar on the host.
const TALK_NAME: &str = "org.freedesktop.Flatpak";
/// The bundled 256 pixel icon, the one the package installs for the application's own icon.
const ICON: &[u8] = include_bytes!("../../assets/icon-256.png");

/// A Steam folder to look at, and whether it is Flathub's Steam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    pub flatpak: bool,
}

/// Everything a press reads outside the Steam folders, passed in so tests give their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The person's home folder.
    pub home: PathBuf,
    /// `$XDG_DATA_HOME` on Linux; `None` when it is unset or not absolute.
    pub data_home: Option<PathBuf>,
    /// The folder `/` stands for on Linux, where Flatpak's system overrides lie.
    pub root: PathBuf,
    /// SixStar's own config folder, where the native shortcut's icon lies.
    pub config: PathBuf,
    /// This launcher's own host file path, put into each shortcut with `--play`.
    pub launcher: PathBuf,
}

impl Places {
    /// This computer's own places: the home folder, `$XDG_DATA_HOME` and `/` from the environment,
    /// and the launcher file this program runs from: the AppImage it really runs out of on Linux,
    /// else this program's own file, with the config folder given. `None` when there is no home
    /// folder to read, or that file was deleted or replaced while SixStar runs.
    #[must_use]
    pub fn this(config: PathBuf) -> Option<Self> {
        let home = std::env::home_dir()?;
        #[cfg(target_os = "linux")]
        let (data_home, root) = (
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute()),
            PathBuf::from("/"),
        );
        #[cfg(windows)]
        let (data_home, root) = (None, PathBuf::from("/"));
        #[cfg(target_os = "linux")]
        let launcher = own_file()?;
        #[cfg(windows)]
        let launcher = std::env::current_exe().ok().filter(|path| path.is_file())?;
        Some(Self {
            home,
            data_home,
            root,
            config,
            launcher,
        })
    }
}

/// This program's launcher file on Linux: the AppImage it really runs out of when one started it,
/// else the executable itself. `None` when that file was deleted or replaced while SixStar runs.
#[cfg(target_os = "linux")]
fn own_file() -> Option<PathBuf> {
    let exe = own_executable()?;
    let image = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let appdir = std::env::var_os("APPDIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.parent().is_some());
    match (image, appdir) {
        // Another program's AppImage leaves its own `APPIMAGE` and `APPDIR` in the environment;
        // only a running program inside the unpacked folder makes that AppImage its own. An
        // AppImage that is no longer a file leaves nothing good to name.
        (Some(image), Some(appdir)) if inside(&exe, &appdir) => image.is_file().then_some(image),
        _ => Some(exe),
    }
}

/// The executable this program runs from; `None` when it was deleted or replaced while SixStar
/// runs, which Linux spells as a path ending in ` (deleted)`.
#[cfg(target_os = "linux")]
fn own_executable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe.as_os_str().as_encoded_bytes().ends_with(b" (deleted)") {
        return None;
    }
    let named = fs::metadata(&exe).ok()?;
    if !named.is_file() {
        return None;
    }
    // AppImageLauncher preloads a library that rewrites `/proc/self/exe` to name the AppImage; the
    // running image and that path are then two files on purpose.
    if preloaded_shim() {
        return Some(exe);
    }
    let running = fs::metadata("/proc/self/exe").ok()?;
    ((running.dev(), running.ino()) == (named.dev(), named.ino())).then_some(exe)
}

/// Whether `exe` lies inside the folder `appdir` names, both resolved so that a link or another
/// spelling cannot make one look like the other.
#[cfg(target_os = "linux")]
fn inside(exe: &Path, appdir: &Path) -> bool {
    let (Ok(exe), Ok(appdir)) = (fs::canonicalize(exe), fs::canonicalize(appdir)) else {
        return false;
    };
    // The disk's own root holds every program, so it is no AppImage's folder.
    appdir.parent().is_some() && exe.starts_with(&appdir)
}

/// The library AppImageLauncher preloads so that a program's `/proc/self/exe` names the AppImage it
/// came from.
#[cfg(target_os = "linux")]
const LAUNCHER_LIBRARY: &str = "libbinfmt-bypass-preload.so";

#[cfg(target_os = "linux")]
fn preloaded_shim() -> bool {
    std::env::var_os("LD_PRELOAD").is_some_and(|libraries| {
        libraries
            .to_string_lossy()
            .split([':', ' '])
            .any(|library| Path::new(library).file_name() == Some(OsStr::new(LAUNCHER_LIBRARY)))
    })
}

/// Whether Flathub's Steam grants the `org.freedesktop.Flatpak` talk-name its shortcut's wrapper
/// needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlatpakGrant {
    /// Flathub's Steam is not installed here.
    NotInstalled,
    /// Its overrides grant the talk-name.
    Granted,
    /// Its overrides lack the talk-name; the wrapper can start nothing on the host.
    Missing,
}

/// Why nothing was written for one Steam user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("Steam is running, so its shortcut file was not changed")]
    SteamRunning,
    #[error(
        "could not tell whether Steam is running, so its shortcut file was not changed: {reason}"
    )]
    SteamUnknown { reason: String },
    #[error(
        "{} is not a shortcuts file Steam wrote, so it was left as it was",
        .0.display()
    )]
    NotShortcuts(PathBuf),
    #[error(
        "{} is too large for SixStar to change, so it was left as it was",
        .0.display()
    )]
    TooLarge(PathBuf),
    #[error("cannot read {}: {reason}", .path.display())]
    Read { path: PathBuf, reason: String },
    #[error("cannot write {}: {reason}", .path.display())]
    Write { path: PathBuf, reason: String },
    #[error("another program changed {} during the press, so it was left as it is", .0.display())]
    Changed(PathBuf),
    #[error("{} is a link or an unsafe entry, so it was left as it is", .0.display())]
    Unsafe(PathBuf),
    #[error("{} has no UTF-8 spelling for a shortcut", .0.display())]
    NotUtf8(PathBuf),
    #[error("{} did not read back as it was written", .0.display())]
    ReadBack(PathBuf),
}

/// What happened to one Steam user's shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Our shortcut was not there and is now added.
    Added,
    /// Our shortcut was there and is now corrected.
    Corrected,
    /// Our shortcut was already current; the file's bytes did not change.
    AlreadyThere,
    /// Nothing was written for this user.
    Failed(Failure),
}

/// What one press did for one Steam user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// The Steam folder this user belongs to.
    pub root: PathBuf,
    /// Whether that Steam folder is Flathub's.
    pub flatpak: bool,
    /// The `userdata` folder's name: a numeric Steam account id above 0.
    pub id: String,
    /// The user's `shortcuts.vdf`.
    pub file: PathBuf,
    /// What happened.
    pub outcome: Outcome,
}

/// A Steam folder whose accounts could not be read, and why nothing was written for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderFailure {
    /// The Steam folder that could not be read.
    pub root: PathBuf,
    /// Whether that Steam folder is Flathub's.
    pub flatpak: bool,
    /// What went wrong: the folder or its `userdata` could not be opened or listed.
    pub failure: Failure,
}

/// What one press found and did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Whether any Steam folder was found.
    pub found: bool,
    /// Whether Flathub's Steam has the talk-name its shortcut's wrapper needs.
    pub flatpak_grant: FlatpakGrant,
    /// One per Steam user, in Steam folder and account id order.
    pub users: Vec<User>,
    /// Steam folders whose accounts could not be read, in Steam folder order.
    pub folder_failures: Vec<FolderFailure>,
}

/// The Steam folders this computer has, each once: on Linux the native roots below the home folder
/// and `$XDG_DATA_HOME`, and Flathub Steam's; on Windows the folder the registry names.
#[must_use]
pub fn roots(places: &Places) -> Vec<Root> {
    #[cfg(target_os = "linux")]
    let candidates = {
        let mut candidates = vec![Root {
            path: places.home.join(".steam/steam"),
            flatpak: false,
        }];
        if let Some(data) = &places.data_home {
            candidates.push(Root {
                path: data.join("Steam"),
                flatpak: false,
            });
        }
        candidates.push(Root {
            path: places.home.join(".local/share/Steam"),
            flatpak: false,
        });
        candidates.push(Root {
            path: places.home.join(FLATPAK_APP).join(".local/share/Steam"),
            flatpak: true,
        });
        candidates
    };
    #[cfg(windows)]
    let candidates: Vec<Root> = {
        let _ = places;
        first_existing(crate::windows::steam_folders())
            .map(|path| Root {
                path,
                flatpak: false,
            })
            .into_iter()
            .collect()
    };
    existing(candidates)
}

/// The first of `candidates`, in the order the registry names them, that is an existing folder.
#[cfg(any(windows, test))]
fn first_existing(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|folder| folder.is_dir())
}

/// Whether Steam is running on this computer: on Linux a process named `steam`; on Windows a
/// process whose program is `steam.exe`, in any case.
///
/// # Errors
///
/// When whether Steam runs cannot be told: `/proc` cannot be listed on Linux, or Windows cannot
/// take a snapshot of its processes.
pub fn running() -> io::Result<bool> {
    #[cfg(target_os = "linux")]
    {
        running_in(Path::new("/proc"))
    }
    #[cfg(windows)]
    {
        crate::windows::steam_running()
    }
}

#[cfg(target_os = "linux")]
fn running_in(proc_root: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(proc_root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        match fs::read(entry.path().join("comm")) {
            Ok(comm) => {
                if comm.strip_suffix(b"\n").unwrap_or(&comm) == b"steam" {
                    return Ok(true);
                }
            }
            // One process ending between listing `/proc` and reading it is no failure: its file is
            // not found, or it was open already and its read answers `ESRCH`.
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || Errno::from_io_error(&error) == Some(Errno::SRCH) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

/// Why a write is refused for Steam's running state; `None` when Steam is not running.
fn steam_running_failure(steam_running: &dyn Fn() -> io::Result<bool>) -> Option<Failure> {
    match steam_running() {
        Ok(false) => None,
        Ok(true) => Some(Failure::SteamRunning),
        Err(error) => Some(Failure::SteamUnknown {
            reason: error.to_string(),
        }),
    }
}

/// One press on every Steam folder `roots` names: adds SixStar's shortcut for every numeric Steam
/// user above 0, or corrects the one already there. `steam_running` is asked before any write and
/// again before each file is written, for a `shortcuts.vdf` right before the new one takes its
/// place; when it says Steam runs or cannot tell, nothing is written. A `shortcuts.vdf` that
/// another program changed since it was read stays as that program left it.
pub fn add(
    roots: &[Root],
    places: &Places,
    steam_running: impl Fn() -> io::Result<bool>,
) -> Report {
    let found_roots = existing(roots.to_vec());
    let found = !found_roots.is_empty();
    let flatpak_grant = grant_for(&found_roots, places);
    let mut slots: Vec<UserSlot> = Vec::new();
    let mut groups: Vec<RootGroup> = Vec::new();
    let mut folder_failures: Vec<FolderFailure> = Vec::new();
    for root in &found_roots {
        let mut group = RootGroup {
            root: root.clone(),
            users: Vec::new(),
        };
        let resolved = crate::engine::state::resolve(&root.path);
        let userdata_path = root.path.join("userdata");
        let root_folder = match Folder::root(&resolved) {
            Ok(folder) => folder,
            Err(error) => {
                folder_failures.push(FolderFailure {
                    root: root.path.clone(),
                    flatpak: root.flatpak,
                    failure: read_failure(&root.path, &error),
                });
                groups.push(group);
                continue;
            }
        };
        let userdata = match root_folder.below(OsStr::new("userdata")) {
            Ok(folder) => folder,
            Err(error) => {
                folder_failures.push(FolderFailure {
                    root: root.path.clone(),
                    flatpak: root.flatpak,
                    failure: read_failure(&userdata_path, &error),
                });
                groups.push(group);
                continue;
            }
        };
        let names = match userdata.names() {
            Ok(names) => names,
            Err(error) => {
                folder_failures.push(FolderFailure {
                    root: root.path.clone(),
                    flatpak: root.flatpak,
                    failure: read_failure(&userdata_path, &error),
                });
                groups.push(group);
                continue;
            }
        };
        let mut ids: Vec<(u64, String)> = names
            .into_iter()
            .filter_map(|name| {
                let text = name.to_str()?;
                if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                let value = text.parse::<u64>().ok()?;
                (value > 0).then(|| (value, text.to_owned()))
            })
            .collect();
        ids.sort_by_key(|(value, _)| *value);
        for (_, id) in ids {
            if userdata.is_plain_file(OsStr::new(&id)) {
                continue;
            }
            let file = root
                .path
                .join("userdata")
                .join(&id)
                .join("config")
                .join(SHORTCUT_FILE);
            let opened = open_config(&userdata, &id, &file);
            let index = slots.len();
            match opened {
                Ok(None) => continue,
                Ok(Some(folder)) => slots.push(UserSlot {
                    root: root.clone(),
                    id,
                    file,
                    folder: Some(folder),
                    plan: None,
                    outcome: None,
                }),
                Err(failure) => slots.push(UserSlot {
                    root: root.clone(),
                    id,
                    file,
                    folder: None,
                    plan: Some(Plan::Failed(failure)),
                    outcome: None,
                }),
            }
            group.users.push(index);
        }
        groups.push(group);
    }
    if slots.is_empty() {
        return finish(slots, found, flatpak_grant, folder_failures);
    }
    if let Some(failure) = steam_running_failure(&steam_running) {
        mark_failed(&mut slots, &failure);
        return finish(slots, found, flatpak_grant, folder_failures);
    }
    for group in &groups {
        if group.users.is_empty() {
            continue;
        }
        let work = plan_group(&group.root, &group.users, places, &mut slots);
        let active = group.users.iter().any(|&index| {
            slots[index]
                .plan
                .as_ref()
                .is_some_and(|plan| !matches!(plan, Plan::Failed(_)))
        });
        if active {
            let mut artifact_failure = None;
            for artifact in work.artifacts.iter().filter(|artifact| artifact.changed) {
                if let Some(failure) = steam_running_failure(&steam_running) {
                    mark_failed(&mut slots, &failure);
                    return finish(slots, found, flatpak_grant, folder_failures);
                }
                if let Err(failure) = write_artifact(artifact) {
                    artifact_failure = Some(failure);
                    break;
                }
            }
            if let Some(failure) = artifact_failure {
                for &index in &group.users {
                    if !matches!(&slots[index].plan, Some(Plan::Failed(_))) {
                        slots[index].plan = Some(Plan::Failed(failure.clone()));
                    }
                }
            }
        }
        for &index in &group.users {
            let plan = slots[index].plan.take().expect("every user has a plan");
            let result = match slots[index].folder.as_ref() {
                Some(folder) => write_plan(folder, &slots[index].file, plan, &steam_running),
                None => Ok(match plan {
                    Plan::Failed(failure) => Outcome::Failed(failure),
                    _ => Outcome::Failed(Failure::Read {
                        path: slots[index].file.clone(),
                        reason: "the config folder was not found".to_owned(),
                    }),
                }),
            };
            match result {
                Ok(outcome) => slots[index].outcome = Some(outcome),
                Err(failure) => {
                    mark_failed(&mut slots, &failure);
                    return finish(slots, found, flatpak_grant, folder_failures);
                }
            }
        }
    }
    finish(slots, found, flatpak_grant, folder_failures)
}

#[derive(Debug)]
struct RootGroup {
    root: Root,
    users: Vec<usize>,
}

#[derive(Debug)]
struct UserSlot {
    root: Root,
    id: String,
    file: PathBuf,
    folder: Option<Folder>,
    plan: Option<Plan>,
    outcome: Option<Outcome>,
}

#[derive(Debug)]
enum Plan {
    /// The entry was not there; `old` is the file before the change, when there was one.
    Added {
        old: Option<Vec<u8>>,
        new: Vec<u8>,
    },
    /// The entry was there with other `Exe`, `StartDir` or `icon` values.
    Corrected {
        old: Vec<u8>,
        new: Vec<u8>,
    },
    /// The entry was current, and Flathub Steam's wrapper file was brought up to date instead.
    CorrectedWrapper,
    AlreadyThere,
    Failed(Failure),
}

#[derive(Debug)]
struct PendingArtifact {
    name: &'static str,
    path: PathBuf,
    folder_path: PathBuf,
    bytes: Vec<u8>,
    mode: u32,
}

#[derive(Debug)]
struct Artifact {
    name: &'static str,
    path: PathBuf,
    folder_path: PathBuf,
    bytes: Vec<u8>,
    mode: u32,
    changed: bool,
}

#[derive(Debug)]
struct Wanted {
    exe: String,
    start_dir: String,
    icon: String,
    artifacts: Vec<PendingArtifact>,
}

#[derive(Debug)]
struct RootWork {
    artifacts: Vec<Artifact>,
    wrapper_changed: bool,
}

fn existing(candidates: Vec<Root>) -> Vec<Root> {
    let mut seen = BTreeSet::new();
    let mut kept = Vec::new();
    for root in candidates {
        if !root.path.is_dir() {
            continue;
        }
        let resolved = crate::engine::state::resolve(&root.path);
        if seen.insert(resolved) {
            kept.push(root);
        }
    }
    kept
}

fn open_config(userdata: &Folder, id: &str, file: &Path) -> Result<Option<Folder>, Failure> {
    let user = match userdata.below(OsStr::new(id)) {
        Ok(folder) => folder,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(read_failure(file, &error)),
    };
    match user.below(OsStr::new("config")) {
        Ok(folder) => Ok(Some(folder)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let config = file.parent().unwrap_or(file).to_owned();
            Err(Failure::Read {
                path: config,
                reason: "the config folder was not found".to_owned(),
            })
        }
        Err(error) => Err(read_failure(file, &error)),
    }
}

fn read_failure(path: &Path, error: &io::Error) -> Failure {
    match error.kind() {
        io::ErrorKind::InvalidData => Failure::Unsafe(path.to_owned()),
        _ => Failure::Read {
            path: path.to_owned(),
            reason: error.to_string(),
        },
    }
}

fn wanted_for(root: &Root, places: &Places) -> Result<Wanted, Failure> {
    let launcher = places
        .launcher
        .to_str()
        .ok_or_else(|| Failure::NotUtf8(places.launcher.clone()))?;
    if root.flatpak {
        let dir = places.home.join(FLATPAK_APP);
        let icon_path = dir.join(FLATPAK_ICON_FILE);
        let wrapper_path = dir.join(WRAPPER_FILE);
        let dir_text = path_text(&dir)?;
        let icon_text = path_text(&icon_path)?;
        let wrapper_text = path_text(&wrapper_path)?;
        Ok(Wanted {
            exe: wrapper_text.to_owned(),
            start_dir: dir_text.to_owned(),
            icon: icon_text.to_owned(),
            artifacts: vec![
                PendingArtifact {
                    name: FLATPAK_ICON_FILE,
                    path: icon_path,
                    folder_path: dir.clone(),
                    bytes: ICON.to_vec(),
                    mode: 0o600,
                },
                PendingArtifact {
                    name: WRAPPER_FILE,
                    path: wrapper_path,
                    folder_path: dir,
                    bytes: wrapper_script(launcher),
                    mode: 0o700,
                },
            ],
        })
    } else {
        // The person's config folder may be a link to another place: the icon is written where it
        // really leads, and the entry names it through the link, which stays right when the person
        // moves what the link leads to.
        let config = crate::engine::state::resolve(&places.config);
        let named = places.config.join(ICON_FILE);
        let icon_text = path_text(&named)?;
        let start = places
            .launcher
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(&places.home);
        let start_text = path_text(start)?;
        Ok(Wanted {
            exe: launcher.to_owned(),
            start_dir: start_text.to_owned(),
            icon: icon_text.to_owned(),
            artifacts: vec![PendingArtifact {
                name: ICON_FILE,
                path: config.join(ICON_FILE),
                folder_path: config,
                bytes: ICON.to_vec(),
                mode: 0o600,
            }],
        })
    }
}

fn path_text(path: &Path) -> Result<&str, Failure> {
    path.to_str()
        .ok_or_else(|| Failure::NotUtf8(path.to_owned()))
}

fn fail_planned(users: &[usize], slots: &mut [UserSlot], failure: &Failure) {
    for &index in users {
        if slots[index].plan.is_none() {
            slots[index].plan = Some(Plan::Failed(failure.clone()));
        }
    }
}

fn plan_group(root: &Root, users: &[usize], places: &Places, slots: &mut [UserSlot]) -> RootWork {
    let mut work = RootWork {
        artifacts: Vec::new(),
        wrapper_changed: false,
    };
    let wanted = match wanted_for(root, places) {
        Ok(wanted) => wanted,
        Err(failure) => {
            fail_planned(users, slots, &failure);
            return work;
        }
    };
    let mut artifacts = Vec::new();
    let mut wrapper_changed = false;
    for artifact in wanted.artifacts {
        match needs_write(&artifact.folder_path, artifact.name, &artifact.bytes) {
            Ok(changed) => {
                if artifact.name == WRAPPER_FILE {
                    wrapper_changed = changed;
                }
                artifacts.push(Artifact {
                    name: artifact.name,
                    path: artifact.path,
                    folder_path: artifact.folder_path,
                    bytes: artifact.bytes,
                    mode: artifact.mode,
                    changed,
                });
            }
            Err(failure) => {
                fail_planned(users, slots, &failure);
                return work;
            }
        }
    }
    work.artifacts = artifacts;
    work.wrapper_changed = wrapper_changed;
    let desired = Desired {
        exe: &wanted.exe,
        start_dir: &wanted.start_dir,
        icon: &wanted.icon,
    };
    for &index in users {
        if slots[index].plan.is_some() {
            continue;
        }
        let plan = match slots[index].folder.as_ref() {
            Some(folder) => plan_user(
                folder,
                &slots[index].file,
                &desired,
                root.flatpak,
                wrapper_changed,
            ),
            None => Plan::Failed(Failure::Read {
                path: slots[index].file.clone(),
                reason: "the config folder was not found".to_owned(),
            }),
        };
        slots[index].plan = Some(plan);
    }
    work
}

fn needs_write(folder_path: &Path, name: &str, bytes: &[u8]) -> Result<bool, Failure> {
    let path = folder_path.join(name);
    let Some(folder) = open_folder(folder_path, &path)? else {
        return Ok(true);
    };
    match folder.read_file(OsStr::new(name), bytes.len() as u64) {
        Ok(Some(existing)) => Ok(existing != bytes),
        Ok(None) => Ok(true),
        Err(error) => Err(read_failure(&path, &error)),
    }
}

fn open_folder(folder_path: &Path, target: &Path) -> Result<Option<Folder>, Failure> {
    let meta = match fs::symlink_metadata(folder_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Failure::Read {
                path: target.to_owned(),
                reason: error.to_string(),
            });
        }
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(Failure::Unsafe(target.to_owned()));
    }
    let resolved = crate::engine::state::resolve(folder_path);
    match Folder::root(&resolved) {
        Ok(folder) => Ok(Some(folder)),
        Err(error) => Err(read_failure(target, &error)),
    }
}

fn plan_user(
    folder: &Folder,
    file: &Path,
    desired: &Desired<'_>,
    flatpak: bool,
    wrapper_changed: bool,
) -> Plan {
    let name = OsStr::new(SHORTCUT_FILE);
    let existing = match folder.read_file(name, MAX_FILE) {
        Ok(Some(bytes)) => Some(bytes),
        Ok(None) => None,
        Err(error) => return Plan::Failed(read_failure(file, &error)),
    };
    if let Some(bytes) = existing {
        if bytes.len() as u64 > MAX_FILE {
            return Plan::Failed(Failure::TooLarge(file.to_owned()));
        }
        let Some(parsed) = vdf::parse(&bytes) else {
            return Plan::Failed(Failure::NotShortcuts(file.to_owned()));
        };
        if let Some(entry) = parsed
            .entries
            .iter()
            .find(|entry| vdf::ours(&bytes, entry, WRAPPER_FILE))
        {
            let (next, changed) = vdf::correct(&bytes, entry, desired);
            if changed {
                if let Err(failure) = writable(folder, name, file) {
                    return Plan::Failed(failure);
                }
                return Plan::Corrected {
                    old: bytes,
                    new: next,
                };
            }
            if flatpak && wrapper_changed {
                return Plan::CorrectedWrapper;
            }
            return Plan::AlreadyThere;
        }
        if let Err(failure) = writable(folder, name, file) {
            return Plan::Failed(failure);
        }
        let next = vdf::insert(&bytes, &parsed, desired);
        Plan::Added {
            old: Some(bytes),
            new: next,
        }
    } else {
        Plan::Added {
            old: None,
            new: vdf::fresh(desired),
        }
    }
}

fn writable(folder: &Folder, name: &OsStr, file: &Path) -> Result<(), Failure> {
    folder
        .check_writable(name)
        .map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => Failure::Unsafe(file.to_owned()),
            _ => Failure::Write {
                path: file.to_owned(),
                reason: error.to_string(),
            },
        })
}

fn ensure_folder(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(path)
        }
        Err(error) => Err(error),
    }
}

fn write_artifact(artifact: &Artifact) -> Result<(), Failure> {
    let failure = |error: io::Error| match error.kind() {
        io::ErrorKind::InvalidData => Failure::Unsafe(artifact.path.clone()),
        _ => Failure::Write {
            path: artifact.path.clone(),
            reason: error.to_string(),
        },
    };
    if let Err(error) = ensure_folder(&artifact.folder_path) {
        return Err(failure(error));
    }
    let folder = match open_folder(&artifact.folder_path, &artifact.path) {
        Ok(Some(folder)) => folder,
        Ok(None) => {
            return Err(Failure::Write {
                path: artifact.path.clone(),
                reason: "the folder is missing".to_owned(),
            });
        }
        Err(failure) => return Err(failure),
    };
    folder::write_whole(
        &folder,
        OsStr::new(artifact.name),
        &artifact.bytes,
        artifact.mode,
    )
    .map_err(failure)
}

fn write_plan(
    folder: &Folder,
    file: &Path,
    plan: Plan,
    steam_running: &dyn Fn() -> io::Result<bool>,
) -> Result<Outcome, Failure> {
    match plan {
        Plan::Failed(failure) => Ok(Outcome::Failed(failure)),
        Plan::AlreadyThere => Ok(Outcome::AlreadyThere),
        Plan::CorrectedWrapper => Ok(Outcome::Corrected),
        Plan::Added { old, new } => write_shortcuts(
            folder,
            file,
            old.as_deref(),
            &new,
            Outcome::Added,
            steam_running,
        ),
        Plan::Corrected { old, new } => write_shortcuts(
            folder,
            file,
            Some(&old),
            &new,
            Outcome::Corrected,
            steam_running,
        ),
    }
}

fn write_shortcuts(
    folder: &Folder,
    file: &Path,
    old: Option<&[u8]>,
    new: &[u8],
    outcome: Outcome,
    steam_running: &dyn Fn() -> io::Result<bool>,
) -> Result<Outcome, Failure> {
    let name = OsStr::new(SHORTCUT_FILE);
    if let Some(old) = old {
        if let Some(failure) = steam_running_failure(steam_running) {
            return Err(failure);
        }
        if let Err(error) = folder::write_whole(folder, OsStr::new(BACKUP_FILE), old, 0o600) {
            return Ok(Outcome::Failed(Failure::Write {
                path: file.to_owned(),
                reason: format!("its backup could not be written: {error}"),
            }));
        }
    }
    let staged = match Staged::write(folder, name, new, 0o600) {
        Ok(staged) => staged,
        Err(error) => {
            return Ok(Outcome::Failed(Failure::Write {
                path: file.to_owned(),
                reason: error.to_string(),
            }));
        }
    };
    // The slow part, a sync of the drive, is over: Steam or another program that comes from here on
    // has only this check and the rename to fall into.
    if let Some(failure) = steam_running_failure(steam_running) {
        return Err(failure);
    }
    if let Err(error) = staged.take(old.map_or(Over::Nothing, Over::These)) {
        return Ok(Outcome::Failed(match error.kind() {
            io::ErrorKind::AlreadyExists => Failure::Changed(file.to_owned()),
            io::ErrorKind::InvalidData => Failure::Unsafe(file.to_owned()),
            _ => Failure::Write {
                path: file.to_owned(),
                reason: error.to_string(),
            },
        }));
    }
    match folder.read_file(name, new.len() as u64) {
        Ok(Some(read)) if read.as_slice() == new => Ok(outcome),
        _ => Ok(Outcome::Failed(Failure::ReadBack(file.to_owned()))),
    }
}

fn mark_failed(slots: &mut [UserSlot], failure: &Failure) {
    for slot in slots {
        if slot.outcome.is_none() {
            slot.outcome = Some(Outcome::Failed(failure.clone()));
        }
    }
}

fn finish(
    slots: Vec<UserSlot>,
    found: bool,
    flatpak_grant: FlatpakGrant,
    folder_failures: Vec<FolderFailure>,
) -> Report {
    let users = slots
        .into_iter()
        .map(|slot| User {
            root: slot.root.path,
            flatpak: slot.root.flatpak,
            id: slot.id,
            file: slot.file,
            outcome: slot.outcome.expect("every user has an outcome"),
        })
        .collect();
    Report {
        found,
        flatpak_grant,
        users,
        folder_failures,
    }
}

fn wrapper_script(launcher: &str) -> Vec<u8> {
    let mut script = String::new();
    script.push_str("#!/bin/bash\n");
    script.push_str("# Starts SixStar on the host from a Flatpak Steam shortcut.\n");
    script.push_str("spawn=(flatpak-spawn --host --watch-bus)\n");
    script.push_str("while IFS= read -r name; do\n");
    script.push_str("    case \"$name\" in\n");
    script.push_str("        Steam*|SDL_*)\n");
    script.push_str("            spawn+=(\"--env=$name=${!name}\")\n");
    script.push_str("            ;;\n");
    script.push_str("    esac\n");
    script.push_str("done < <(compgen -e | LC_ALL=C sort)\n");
    script.push_str("exec \"${spawn[@]}\" ");
    script.push_str(&shell_quote(launcher));
    script.push_str(" --play\n");
    script.into_bytes()
}

fn shell_quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for character in text.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

/// Whether Flathub's Steam, among `roots`, has the talk-name its shortcut's wrapper needs.
pub fn flatpak_grant(roots: &[Root], places: &Places) -> FlatpakGrant {
    grant_for(&existing(roots.to_vec()), places)
}

fn grant_for(roots: &[Root], places: &Places) -> FlatpakGrant {
    if roots.iter().any(|root| root.flatpak) {
        flatpak_grant_of(places)
    } else {
        FlatpakGrant::NotInstalled
    }
}

fn flatpak_grant_of(places: &Places) -> FlatpakGrant {
    let system = places.root.join("var/lib/flatpak/overrides");
    let home = places.home.join(".local/share/flatpak/overrides");
    let mut files = vec![system.join("global"), home.join("global")];
    if let Some(data) = &places.data_home {
        let custom = data.join("flatpak/overrides");
        if custom != home {
            files.push(custom.join("global"));
        }
    }
    files.push(system.join("com.valvesoftware.Steam"));
    files.push(home.join("com.valvesoftware.Steam"));
    if let Some(data) = &places.data_home {
        let custom = data.join("flatpak/overrides");
        if custom != home {
            files.push(custom.join("com.valvesoftware.Steam"));
        }
    }
    let mut grant = None;
    for file in files {
        apply_overrides(&file, &mut grant);
    }
    if grant == Some(true) {
        FlatpakGrant::Granted
    } else {
        FlatpakGrant::Missing
    }
}

fn apply_overrides(file: &Path, grant: &mut Option<bool>) {
    let Ok(metadata) = fs::metadata(file) else {
        return;
    };
    if !metadata.is_file() || metadata.len() > MAX_OVERRIDE {
        return;
    }
    let Ok(mut handle) = fs::File::open(file) else {
        return;
    };
    let mut text = String::new();
    if handle
        .by_ref()
        .take(MAX_OVERRIDE)
        .read_to_string(&mut text)
        .is_err()
    {
        return;
    }
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            section.clear();
            section.push_str(name);
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match section.as_str() {
            "Session Bus Policy" if key == TALK_NAME => match value {
                "talk" | "own" => *grant = Some(true),
                "none" | "see" => *grant = Some(false),
                _ => {}
            },
            "Context" if key == "talk-name" || key == "no-talk-name" => {
                let positive = key == "talk-name";
                for item in value.split(';') {
                    let item = item.trim();
                    if item == TALK_NAME {
                        *grant = Some(positive);
                    } else if item.strip_prefix('!') == Some(TALK_NAME) {
                        *grant = Some(false);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::fs;
    use std::io;
    use std::path::Path;

    use super::{first_existing, running_in};

    #[test]
    fn the_first_registry_folder_that_exists_wins() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("gone");
        let first = root.path().join("first");
        let second = root.path().join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        assert_eq!(
            first_existing(vec![missing.clone(), first.clone(), second.clone()]),
            Some(first)
        );
        assert_eq!(
            first_existing(vec![missing.clone(), second.clone()]),
            Some(second)
        );
        assert_eq!(
            first_existing(vec![missing, root.path().join("other")]),
            None
        );
    }

    #[test]
    fn only_a_process_named_exactly_steam_counts() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path();
        fs::write(proc_root.join("self"), "").unwrap();
        fs::create_dir_all(proc_root.join("42")).unwrap();
        fs::write(proc_root.join("42/comm"), "steamwebhelper\n").unwrap();
        fs::create_dir_all(proc_root.join("43")).unwrap();
        fs::write(proc_root.join("43/comm"), "sleep\n").unwrap();
        fs::create_dir_all(proc_root.join("44")).unwrap();
        assert!(!running_in(proc_root).unwrap());
        fs::create_dir_all(proc_root.join("45")).unwrap();
        fs::write(proc_root.join("45/comm"), "steam\n").unwrap();
        assert!(running_in(proc_root).unwrap());
        // A `/proc` that cannot be listed is no answer about Steam, not "not running".
        assert_eq!(
            running_in(Path::new("/no/such/proc/root"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }
}
