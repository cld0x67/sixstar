//! Brings everything the start needs into the data folder: larp, Proton, umu, `SDL3.dll`,
//! Microsoft's shader compiler and umu's runtime, then the game's Windows folder (the prefix).
//!
//! Each step is done only when it is not done yet, so a finished setup is checked within a second
//! and needs no network. Downloaded programs run only in the sandbox, the one that makes the prefix
//! too. Every call that writes takes the [`DataFolder`] that `engine/state` judged against the
//! game's paths. Below the data folder:
//!
//! - `tools/<name>/<version>/` what [`fetch`] brought; `tools/.setup/` larp's folder of links per
//!   larp and `SDL3.dll`, each build's per version in `makers/<source>/`, and the settings that the
//!   prefix gets.
//! - `game/prefix/` the prefix; `game/data/` the shared saves and settings; `game/cache/` one
//!   shader cache per build; `game/umu/` umu's folders, with a copy of
//!   umu's runtime.
//! - `logs/sixstar-setup.log` what Proton said while it made the prefix, and
//!   `logs/sixstar-winecfg.log` what it said while Wine's settings window was open.

mod files;
mod inside;
mod larp;
mod prefix;
mod python;
mod runtime;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) use files::SavedProton;
pub use files::{FilesError, OtherCards};
use inside::Folder;
pub(crate) use larp::clear_prepared;
pub(crate) use prefix::windows_path;

use crate::engine::builds;
use crate::engine::fetch::{
    self, Cancel, Existing, FetchError, Kind, Package, Progress, Sha256, Step,
};
use crate::engine::find;
use crate::engine::launch::GameLock;
use crate::engine::list::Overrides;
use crate::engine::mods::{self, Tools};
use crate::engine::sandbox::{self, Sandbox};
use crate::engine::state::DataFolder;
use crate::engine::victory::Folders;

const GAME: &str = "game";
const TOOLS: &str = "tools";
/// Below the tools.
const SETUP: &str = ".setup";
const LARP_FOLDERS: &str = "larp";
const SETTINGS_FILE: &str = "prefix.reg";
const SAVES: &str = "data";
const CACHES: &str = "cache";
/// The folder of NVIDIA's own shader cache, below larp's caches.
pub const NVIDIA_SHADER_CACHE: &str = "gl-shader-cache";
const UMU_FOLDERS: &str = "umu";
const LOGS: &str = "logs";
pub(crate) const LOG: &str = "sixstar-setup.log";
/// Wine's settings window, which umu starts as it starts a game.
const WINECFG: &str = "winecfg";
const WINECFG_LOG: &str = "sixstar-winecfg.log";
/// umu's name for a game it knows nothing about; larp's own scripts start it so.
const GAME_ID: &str = "umu-default";
/// Where Steam keeps the tools a person installs: below their home for the native Steam, and under
/// Flathub Steam's own folder for its sandboxed Steam; one may lead to the other.
const STEAM_TOOLS: [&str; 4] = [
    ".steam/root/compatibilitytools.d",
    ".local/share/Steam/compatibilitytools.d",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam/compatibilitytools.d",
    ".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d",
];
/// How the folder of each GE-Proton release is named.
const GE_PROTON: &str = "GE-Proton";

/// What the start needs, in [`fetch`]'s terms: [`Files::for_start`] reads it from the signed list,
/// and [`Files::choose_build`] puts the build the person chose in larp's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    pub larp: Package,
    /// The installed build from its maker's release that starts in place of larp's official
    /// release, which is then neither fetched nor started; `None` starts larp's own.
    pub build: Option<builds::Installed>,
    pub proton: Proton,
    pub umu: Package,
    /// `SDL3.dll`, through which larp reads controllers other than Xbox ones.
    pub sdl3: Package,
    /// Microsoft's `d3dcompiler_47.dll`, which larp's ray tracing needs: a
    /// [`Kind::CabinetMember`] or a [`Kind::File`].
    pub shader_compiler: Package,
    /// umu's runtime for the Proton.
    pub runtime: Package,
    /// Whether the lists are off for this start: an installed Proton that asks for a runtime
    /// SixStar does not bring is tried as it is.
    pub overrides: Overrides,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proton {
    Download(Package),
    /// A Proton the person installed, used read-only where it lies.
    Installed(PathBuf),
}

/// What the sandbox that makes the prefix must never show.
#[derive(Debug, Clone)]
pub struct Host {
    pub person_home: PathBuf,
    /// The launcher's settings folder.
    pub config: PathBuf,
}

/// One row of the list the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Larp,
    /// The build from its maker's release that starts in larp's place.
    Build,
    Proton,
    Umu,
    ControllerSupport,
    ShaderCompiler,
    ProtonRuntime,
    /// The prefix.
    WindowsFolder,
}

/// The part's name in the log and the terminal; the window has its own words.
impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Larp => "larp",
            Self::Build => "the chosen build",
            Self::Proton => "Proton",
            Self::Umu => "umu",
            Self::ControllerSupport => "SDL3.dll",
            Self::ShaderCompiler => "d3dcompiler_47.dll",
            Self::ProtonRuntime => "umu's runtime",
            Self::WindowsFolder => "the prefix",
        })
    }
}

/// What a call reports, in this order: the plan once, then for each part what happens to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Every part in the order of the work.
    Plan(Vec<Planned>),
    Fetching {
        part: Part,
        progress: Progress,
    },
    /// Its files are here, unpacked: what is left of it is putting them in place, which can wait
    /// for the other parts.
    Fetched {
        part: Part,
    },
    /// A step without a byte count: larp's folder, the runtime's place, the prefix.
    Preparing {
        part: Part,
    },
    Done {
        part: Part,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub part: Part,
    /// The version, or the folder's name of an installed Proton; empty for the prefix.
    pub version: String,
    /// Whether it was here before this setup, unpacked. An archive that is only downloaded is no
    /// part yet, and what the prefix needs shows only at the end.
    pub is_here: bool,
    /// The bytes still to download for it: its size less the bytes of an unfinished download
    /// already in the data folder, and 0 when the version is here or made already.
    pub download: u64,
    /// The bytes it downloads when none of it is here yet: the package's size, 0 for a part that
    /// is made or installed already.
    pub size: u64,
}

/// Where everything lies after a setup, for the start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// The game's working folder. A private start hides shared data here.
    pub game: PathBuf,
    /// The folders the sandbox shows the game read-only.
    pub read_only: Vec<PathBuf>,
    pub larp_exe: PathBuf,
    /// The folder that holds Proton's `proton` script.
    pub proton: PathBuf,
    pub umu_run: PathBuf,
    /// `UMU_FOLDERS_PATH`.
    pub umu_folders: PathBuf,
    /// `WINEPREFIX`.
    pub prefix: PathBuf,
    /// larp's `LARP_DATA_DIR`: the saves and the game's settings.
    pub saves: PathBuf,
    /// larp's `LARP_CACHE_DIR`: the shader caches.
    pub caches: PathBuf,
    /// The `tools` folder all of it was checked in: the paths above name its place, also where a
    /// link at `tools` leads there. A start refuses another folder in its stead.
    pub tools: Tools,
}

impl Ready {
    /// The variables that umu needs for every start in this setup.
    pub fn environment(&self) -> Vec<(OsString, OsString)> {
        [
            ("GAMEID", OsString::from(GAME_ID)),
            ("PROTONPATH", self.proton.clone().into()),
            ("WINEPREFIX", self.prefix.clone().into()),
            ("UMU_FOLDERS_PATH", self.umu_folders.clone().into()),
            ("UMU_RUNTIME_UPDATE", "0".into()),
        ]
        .into_iter()
        .map(|(name, value)| (name.into(), value))
        .collect()
    }

    /// A sandbox that runs umu with `arguments` in this setup, without network, window, sound or
    /// the person's folders: the start adds what its switches allow.
    pub fn sandbox(&self, host: &Host, arguments: Vec<OsString>) -> Sandbox {
        Sandbox {
            person_home: host.person_home.clone(),
            config: host.config.clone(),
            game: self.game.clone(),
            saves: sandbox::SaveMounts::default(),
            read_only: self.read_only.clone(),
            extra: Vec::new(),
            controllers: Vec::new(),
            wayland: None,
            environment: self.environment(),
            overrides: Overrides::strict(),
            program: self.umu_run.clone(),
            arguments,
        }
    }
}

/// The folders of the data folder that a start shows the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The game's working folder. A private start hides shared data here.
    pub game: PathBuf,
    /// The folders the sandbox shows the game read-only.
    pub read_only: Vec<PathBuf>,
    /// The folder of the logs, where the start shows the game its own run log, writable.
    pub logs: PathBuf,
}

/// What a start in `data_folder` shows the game, also before [`prepare`] made it; `installed` is
/// the Proton the person installed, where they picked one.
pub fn shown_folders(data_folder: &Path, installed: Option<&Path>) -> Shown {
    Shown {
        game: data_folder.join(GAME),
        read_only: std::iter::once(data_folder.join(TOOLS))
            .chain(installed.map(Path::to_path_buf))
            .collect(),
        logs: data_folder.join(LOGS),
    }
}

/// Where a start in `data_folder` keeps NVIDIA's own shader cache, also before [`prepare`] made the
/// folder it lies in: the official larp's at the top of the caches, and a build's in its own cache
/// folder, named by the build's saves id as the start names it.
#[must_use]
pub fn nvidia_shader_cache(data_folder: &Path, build: Option<&str>) -> PathBuf {
    let caches = data_folder.join(GAME).join(CACHES);
    match build {
        None => caches.join(NVIDIA_SHADER_CACHE),
        Some(id) => caches
            .join(crate::engine::saves::key(Some(id)))
            .join(NVIDIA_SHADER_CACHE),
    }
}

/// A GE-Proton that the person installed for Steam.
#[derive(Debug)]
pub struct Installed {
    /// Its folder, without links.
    pub path: PathBuf,
    /// Why a start cannot use it: [`SetupError::OtherRuntime`], as [`prepare`] would refuse it.
    pub refused: Option<SetupError>,
}

/// The GE-Protons installed where Steam keeps a person's tools below `home`, each once, the newest
/// first. A folder that holds no Proton is left out.
pub fn installed_protons(home: &Path) -> Vec<Installed> {
    installed_protons_with(home, Overrides::strict())
}

/// [`installed_protons`] as the lists `overrides` holds let them be picked: with the lists off,
/// an installed Proton that asks for a runtime SixStar does not bring is not refused.
pub fn installed_protons_with(home: &Path, overrides: Overrides) -> Vec<Installed> {
    let mut found: Vec<Installed> = Vec::new();
    for folder in STEAM_TOOLS {
        // A folder Steam never made, or one that cannot be read, holds none Steam would list.
        let Ok(entries) = fs::read_dir(home.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(path) = fs::canonicalize(entry.path()) else {
                continue;
            };
            // Steam lists a build by the name in its folder, which can lead to another name.
            let ge_proton =
                |name: &OsStr| name.as_encoded_bytes().starts_with(GE_PROTON.as_bytes());
            let named = ge_proton(&entry.file_name()) || path.file_name().is_some_and(ge_proton);
            if !named
                || !path.join("proton").is_file()
                || found.iter().any(|known| known.path == path)
            {
                continue;
            }
            match check_installed_proton_with(&path, overrides) {
                Ok(()) => found.push(Installed {
                    path,
                    refused: None,
                }),
                Err(refused @ (SetupError::OtherRuntime { .. } | SetupError::Colon { .. })) => {
                    found.push(Installed {
                        path,
                        refused: Some(refused),
                    });
                }
                // No manifest, or one that cannot be read: a folder unpacked halfway.
                Err(_) => {}
            }
        }
    }
    found.sort_by_cached_key(|installed| {
        (
            std::cmp::Reverse(version_numbers(&installed.path)),
            installed.path.clone(),
        )
    });
    found
}

/// The numbers in a folder's name, in their order: `GE-Proton11-17` gives 11 and 17.
fn version_numbers(path: &Path) -> Vec<u64> {
    path.file_name()
        .map_or_default(|name| name.to_string_lossy())
        .split(|character: char| !character.is_ascii_digit())
        .filter(|number| !number.is_empty())
        .map(|number| number.parse().unwrap_or(u64::MAX))
        .collect()
}

/// Whether a start can use the Proton the person installed in `path`, as [`prepare`] judges it
/// first.
///
/// # Errors
///
/// [`SetupError::Colon`] where its path or the target of a link at it holds a colon, a path
/// Proton's container cannot be given; [`SetupError::ProtonGone`] where it holds no Proton;
/// [`SetupError::OtherRuntime`] where it needs a runtime SixStar does not bring.
pub fn check_installed_proton(path: &Path) -> Result<(), SetupError> {
    check_installed_proton_with(path, Overrides::strict())
}

/// [`check_installed_proton`] as the lists `overrides` holds let it be picked: with the lists
/// off, any installed GE-Proton is accepted, to be tried as it is.
///
/// # Errors
///
/// [`SetupError::Colon`] where its path or the target of a link at it holds a colon;
/// [`SetupError::ProtonGone`] where it holds no Proton; [`SetupError::OtherRuntime`] only with
/// the list on.
pub fn check_installed_proton_with(path: &Path, overrides: Overrides) -> Result<(), SetupError> {
    find::colon(path).map_err(|refused| SetupError::Colon { path: refused.path })?;
    runtime::required(path, overrides).map(drop)
}

/// What a reset of the prefix kept, each with its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reset {
    pub ready: Ready,
    pub kept: Vec<(Kept, PathBuf)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Saves,
    GameSettings,
    ShaderCaches,
}

/// Brings everything into place that is not there yet in the judged data folder, and gives where
/// it lies.
///
/// Blocks until then, so it belongs on a thread of its own; `report` is called on that thread. A
/// cancel ends it within a second, and the next call goes on from where it ended.
pub fn prepare(
    data_folder: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Ready, SetupError> {
    begin(data_folder)?;
    prepare_with(
        &Conduct::released(),
        &Tools::judged(data_folder)?,
        files,
        host,
        cancel,
        report,
    )
}

/// Makes the folder a build starts from, as [`prepare`] makes larp's: links into the build's
/// release, with `SDL3.dll` from `sdl3`, the folder [`fetch`] gave for its package, beside the
/// build's executable and no `D3D12` folder there; gives the executable's path in it. Downloads
/// nothing.
pub fn prepare_build(
    data_folder: &DataFolder,
    build: &builds::Installed,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    data_folder
        .check_location()
        .map_err(mods::Error::GameState)?;
    prepare_build_in(&Tools::judged(data_folder)?, build, sdl3)
}

pub(crate) fn prepare_build_in(
    tools: &Tools,
    build: &builds::Installed,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    let lock = mods::lock(tools.data())?;
    prepare_locked(&tools.clone().made()?, &lock, build, sdl3)
}

/// The build and `sdl3` can be named through the data folder's `tools`.
fn prepare_locked(
    tools: &Tools,
    lock: &GameLock,
    build: &builds::Installed,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    if !fetch::is_plain_name(&build.id) || !fetch::is_plain_name(&build.version) {
        return Err(mods::Error::Path.into());
    }
    // The start makes its folder, a copy and no links, and larp's mods are none of its own.
    if build.is_victorys() {
        let folders = Folders::of(tools.data(), &build.id);
        return Ok(folders.program.join(&build.executable));
    }
    larp::prepare_build(
        tools,
        lock,
        &builds::prepared_folder(tools.path(), build.source),
        &build.version,
        &tools.resolve(&build.root),
        &build.executable,
        &tools.resolve(sdl3),
    )
}

/// Makes the prefix anew and keeps the game's saves, settings and shader caches, which lie outside
/// it. Brings first whatever else is missing, as [`prepare`] does.
pub fn reset_windows_folder(
    data_folder: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Reset, SetupError> {
    begin(data_folder)?;
    reset_with(
        &Conduct::released(),
        &Tools::judged(data_folder)?,
        files,
        host,
        cancel,
        report,
    )
}

/// Opens Wine's settings window on the game's Windows folder: in a sandbox as the game's own when
/// `wayland` names the session to show its window on, it may write the game's folders alone; without
/// the sandbox when the sandbox is off. Brings first whatever is missing, as [`prepare`] does, and
/// returns once the window is closed or `cancel` ended it.
pub fn winecfg(
    data_folder: &DataFolder,
    files: &Files,
    host: &Host,
    wayland: Option<&Path>,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<(), SetupError> {
    begin(data_folder)?;
    winecfg_with(
        &Conduct::released(),
        &Tools::judged(data_folder)?,
        files,
        host,
        wayland,
        cancel,
        report,
    )
}

/// Tells other launchers of this setup before it takes the game's lock, which a game holds too.
fn begin(data_folder: &DataFolder) -> Result<(), SetupError> {
    data_folder
        .check_location()
        .map_err(mods::Error::GameState)?;
    // Only what others are told depends on the mark.
    if let Err(_unmarked) = data_folder.mark_setup() {}
    Ok(())
}

/// Where a call looks for what it needs. Only a test build changes it.
#[derive(Debug, Clone)]
pub(crate) struct Conduct {
    fetch: fetch::Conduct,
    python: Vec<PathBuf>,
}

impl Conduct {
    fn released() -> Self {
        Self {
            fetch: fetch::Conduct::RELEASED,
            python: python::FOLDERS.iter().map(PathBuf::from).collect(),
        }
    }
}

pub(crate) fn reset_with(
    conduct: &Conduct,
    tools: &Tools,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Reset, SetupError> {
    let lock = mods::lock(tools.data())?;
    let game = tools.data().join(GAME);
    let prefix = prefix::path_of(&game);
    if game.try_exists().map_err(|source| on_disk(&game, source))? {
        mods::directory(&game).map_err(|source| on_disk(&game, source))?;
    }
    match fs::remove_dir_all(&prefix) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            return Err(on_disk(&prefix, source));
        }
        Ok(()) | Err(_) => {}
    }
    let ready = prepare_parts(conduct, tools, files, host, cancel, report, &lock)?;
    let kept = vec![
        (Kept::Saves, ready.saves.clone()),
        (Kept::GameSettings, ready.saves.clone()),
        (Kept::ShaderCaches, ready.caches.clone()),
    ];
    Ok(Reset { ready, kept })
}

pub(crate) fn winecfg_with(
    conduct: &Conduct,
    tools: &Tools,
    files: &Files,
    host: &Host,
    wayland: Option<&Path>,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<(), SetupError> {
    let ready = prepare_with(conduct, tools, files, host, cancel, report)?;
    let logs = tools.data().join(LOGS);
    fs::create_dir_all(&logs).map_err(|source| on_disk(&logs, source))?;
    match wayland {
        Some(wayland) => {
            let sandbox = Sandbox {
                wayland: Some(wayland.to_owned()),
                ..ready.sandbox(host, vec![WINECFG.into()])
            };
            prefix::run_until_closed(&sandbox, &logs.join(WINECFG_LOG), cancel)
        }
        None => prefix::run_until_closed_plain(
            &ready.umu_run,
            &[OsString::from(WINECFG)],
            &ready.game,
            &ready.environment(),
            &logs.join(WINECFG_LOG),
            cancel,
        ),
    }
}

pub(crate) fn prepare_with(
    conduct: &Conduct,
    tools: &Tools,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Ready, SetupError> {
    let lock = mods::lock(tools.data())?;
    prepare_parts(conduct, tools, files, host, cancel, report, &lock)
}

/// Everything goes into the folder `tools` found, and every path of the result names its place: a
/// link at that name is not followed a second time.
fn prepare_parts(
    conduct: &Conduct,
    tools: &Tools,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
    lock: &GameLock,
) -> Result<Ready, SetupError> {
    let data_folder = tools.data();
    let setup = tools.path().join(SETUP);
    match mods::directory(&setup) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            return Err(on_disk(&setup, source));
        }
        Ok(_) | Err(_) => {}
    }
    python::check(&conduct.python)?;
    let installed_runtime = match &files.proton {
        Proton::Installed(path) => {
            find::colon(path).map_err(|refused| SetupError::Colon { path: refused.path })?;
            Some(runtime::required(path, files.overrides)?)
        }
        Proton::Download(_) => None,
    };
    let mut plan: Vec<Planned> = downloads(files)
        .into_iter()
        .map(|(part, package)| Planned {
            part,
            version: package.version.clone(),
            is_here: fetch::is_complete_in(tools.path(), package),
            download: still_needed_in(tools.path(), package),
            size: package.size,
        })
        .collect();
    // In larp's place, and installed already.
    if let Some(build) = &files.build {
        plan.insert(
            0,
            Planned {
                part: Part::Build,
                version: build.version.clone(),
                is_here: true,
                download: 0,
                size: 0,
            },
        );
    }
    if let Proton::Installed(path) = &files.proton {
        let name = path.file_name().unwrap_or(path.as_os_str());
        plan.insert(
            1,
            Planned {
                part: Part::Proton,
                version: name.to_string_lossy().into_owned(),
                is_here: true,
                download: 0,
                size: 0,
            },
        );
    }
    plan.push(Planned {
        part: Part::WindowsFolder,
        version: String::new(),
        is_here: false,
        download: 0,
        size: 0,
    });
    report(Event::Plan(plan.clone()));

    let mut fetcher = Fetcher {
        conduct,
        tools,
        cancel,
        report,
        received: false,
        missing: plan.iter().map(|planned| planned.download).sum(),
    };
    // In the order of `downloads`.
    let starts = match &files.build {
        None => Starts::Larp(fetcher.fetch(Part::Larp, &files.larp)?),
        Some(build) => Starts::Build(build),
    };
    let proton = match &files.proton {
        Proton::Download(package) => {
            let proton = proton_root(&fetcher.fetch(Part::Proton, package)?)?;
            (fetcher.report)(Event::Done { part: Part::Proton });
            proton
        }
        Proton::Installed(path) => path.clone(),
    };
    let umu_files = fetcher.fetch(Part::Umu, &files.umu)?;
    let sdl3_files = fetcher.fetch(Part::ControllerSupport, &files.sdl3)?;
    let compiler_files = fetcher.fetch(Part::ShaderCompiler, &files.shader_compiler)?;
    // SixStar downloads no runtime for an installed Proton that asks for a runtime it does not
    // bring; a downloaded Proton's runtime is fetched as before.
    let runtime_files = if matches!(&installed_runtime, Some(runtime::Runtime::Other { .. })) {
        None
    } else {
        Some(fetcher.fetch(Part::ProtonRuntime, &files.runtime)?)
    };
    let report = fetcher.report;
    if let Proton::Installed(_) = &files.proton {
        report(Event::Done { part: Part::Proton });
    }

    lock.check_location(data_folder)
        .map_err(mods::Error::GameState)?;
    // The first download made the folder.
    let tools = tools.clone().made()?;
    let (started, larp_exe) = match starts {
        Starts::Larp(larp_files) => {
            let larp_name = format!("{}+{}", files.larp.version, files.sdl3.version);
            let larp_exe = larp::prepare(
                &tools,
                lock,
                &setup.join(LARP_FOLDERS),
                &larp_name,
                &larp_files,
                &sdl3_files,
            )?;
            (Part::Larp, larp_exe)
        }
        Starts::Build(build) => (
            Part::Build,
            prepare_locked(&tools, lock, build, &sdl3_files)?,
        ),
    };
    report(Event::Done { part: started });
    let umu_run = umu_files.join("umu/umu-run");
    if !umu_run.is_file() {
        return Err(SetupError::Incomplete {
            part: Part::Umu,
            missing: PathBuf::from("umu/umu-run"),
        });
    }
    report(Event::Done { part: Part::Umu });
    report(Event::Done {
        part: Part::ControllerSupport,
    });
    let compiler = compiler_files.join(prefix::SHADER_COMPILER);
    if !compiler.is_file() {
        return Err(SetupError::Incomplete {
            part: Part::ShaderCompiler,
            missing: PathBuf::from(prefix::SHADER_COMPILER),
        });
    }
    report(Event::Done {
        part: Part::ShaderCompiler,
    });

    let installed = match &files.proton {
        Proton::Installed(path) => Some(path.as_path()),
        Proton::Download(_) => None,
    };
    let Shown {
        game: game_path,
        read_only,
        ..
    } = shown_folders(data_folder, installed);
    make_folder(&game_path)?;
    let game = Folder::open(&game_path).map_err(|source| on_disk(&game_path, source))?;
    let known = match installed_runtime {
        Some(known) => known,
        None => runtime::required(&proton, files.overrides)?,
    };
    let umu_folders = game_folder(&game, UMU_FOLDERS)?;
    if let (runtime::Runtime::Brought(known), Some(runtime_files)) = (known, runtime_files) {
        runtime::place(&runtime_files, known, &umu_folders, cancel, &mut || {
            report(Event::Preparing {
                part: Part::ProtonRuntime,
            });
        })?;
    }
    report(Event::Done {
        part: Part::ProtonRuntime,
    });

    let ready = Ready {
        larp_exe,
        proton,
        umu_run,
        umu_folders: umu_folders.path().to_owned(),
        prefix: prefix::path_of(&game_path),
        saves: {
            let path = game_path.join(SAVES);
            crate::engine::saves::prepare_folder(data_folder, &path)
                .map_err(|source| on_disk(&path, source))?;
            path
        },
        caches: if let Some(build) = files.build.as_ref().filter(|build| build.is_victorys()) {
            Folders::of(data_folder, &build.id).cache
        } else {
            let caches = game_folder(&game, CACHES)?;
            let id = files
                .build
                .as_ref()
                .map(crate::engine::builds::installed_saves_id);
            let name = crate::engine::saves::key(id.as_deref());
            game_folder(&caches, &name)?.path().to_owned()
        },
        read_only: read_only.iter().map(|path| tools.resolve(path)).collect(),
        game: game_path,
        tools,
    };

    if cancel.is_cancelled() {
        return Err(SetupError::Cancelled);
    }
    let compiler_sha256 = shader_compiler_sha256(&files.shader_compiler);
    let need = prefix::need(&game, &ready.proton, compiler_sha256);
    if need != prefix::Need::Nothing {
        report(Event::Preparing {
            part: Part::WindowsFolder,
        });
        ready.tools.check()?;
        let settings = setup.join(SETTINGS_FILE);
        let content = prefix::settings_file();
        if fs::read(&settings).ok().as_deref() != Some(content.as_slice()) {
            fs::create_dir_all(&setup).map_err(|source| on_disk(&setup, source))?;
            fs::write(&settings, content).map_err(|source| on_disk(&settings, source))?;
        }
        let windows_settings =
            prefix::windows_path(&settings).ok_or_else(|| SetupError::NotUnicode {
                path: settings.clone(),
            })?;
        let logs = data_folder.join(LOGS);
        fs::create_dir_all(&logs).map_err(|source| on_disk(&logs, source))?;
        let sandbox = ready.sandbox(host, vec!["reg".into(), "import".into(), windows_settings]);
        prefix::make(need, &ready, &sandbox, &logs.join(LOG), &compiler, cancel)?;
    }
    ready.tools.check()?;
    report(Event::Done {
        part: Part::WindowsFolder,
    });
    Ok(ready)
}

/// The space that the parts of `files` still missing in `data_folder` take there, downloaded and
/// unpacked: what the system check asks for before a start. Reads, and changes nothing.
pub fn space_needed(data_folder: &Path, files: &Files) -> u64 {
    missing(data_folder, files)
        .map(|package| still_needed(data_folder, package).saturating_add(package.unpacked_size))
        .fold(0, u64::saturating_add)
}

/// The bytes still to download for `files` into `data_folder`, as [`prepare`]'s plan counts them.
/// Reads, and changes nothing.
pub fn still_to_download(data_folder: &Path, files: &Files) -> u64 {
    missing(data_folder, files)
        .map(|package| still_needed(data_folder, package))
        .fold(0, u64::saturating_add)
}

/// Whether every package of `files` is unpacked in `data_folder`: one whose archive is only
/// downloaded can still turn out damaged, or find no space. Reads, and changes nothing.
pub fn is_set_up(data_folder: &Path, files: &Files) -> bool {
    missing(data_folder, files).next().is_none()
}

/// The bytes of `package` still to download into `data_folder`: its size less the bytes of an
/// unfinished download that [`fetch`] goes on from, and none for a complete version.
fn still_needed(data_folder: &Path, package: &Package) -> u64 {
    package
        .size
        .saturating_sub(fetch::have(data_folder, package))
}

/// As [`still_needed`], in this tools folder.
fn still_needed_in(tools: &Path, package: &Package) -> u64 {
    package.size.saturating_sub(fetch::have_in(tools, package))
}

fn missing<'a>(data_folder: &'a Path, files: &'a Files) -> impl Iterator<Item = &'a Package> {
    downloads(files)
        .into_iter()
        .map(|(_, package)| package)
        .filter(|package| !fetch::is_complete(data_folder, package))
}

/// The packages a start with `files` fetches, in the order of the work: the small ones first. A
/// chosen build leaves larp's official release out, and an installed Proton is used where it lies.
pub(crate) fn downloads(files: &Files) -> Vec<(Part, &Package)> {
    let larp = files.build.is_none().then_some((Part::Larp, &files.larp));
    let (proton, asks_for) = match &files.proton {
        Proton::Download(package) => (Some((Part::Proton, package)), None),
        Proton::Installed(path) => (None, runtime::required(path, files.overrides).ok()),
    };
    // SixStar downloads no runtime for a Proton that asks for one it does not bring.
    let runtime = (!matches!(asks_for, Some(runtime::Runtime::Other { .. })))
        .then_some((Part::ProtonRuntime, &files.runtime));
    larp.into_iter()
        .chain(proton)
        .chain([
            (Part::Umu, &files.umu),
            (Part::ControllerSupport, &files.sdl3),
            (Part::ShaderCompiler, &files.shader_compiler),
        ])
        .chain(runtime)
        .collect()
}

/// What the game starts through: larp's official release, fetched into these files, or a build.
enum Starts<'a> {
    Larp(PathBuf),
    Build(&'a builds::Installed),
}

/// The SHA-256 of the shader compiler itself, wherever the package keeps it.
fn shader_compiler_sha256(package: &Package) -> Sha256 {
    match &package.kind {
        Kind::CabinetMember { sha256, .. } => *sha256,
        _ => package.sha256,
    }
}

/// The folder of a fetched Proton that holds its `proton` script: the files themselves, or the
/// one folder in them.
fn proton_root(files: &Path) -> Result<PathBuf, SetupError> {
    let holds = |folder: &Path| folder.join("proton").is_file();
    if holds(files) {
        return Ok(files.to_owned());
    }
    let mut found = fs::read_dir(files)
        .map_err(|source| on_disk(files, source))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| holds(path));
    match (found.next(), found.next()) {
        (Some(root), None) => Ok(root),
        _ => Err(SetupError::Incomplete {
            part: Part::Proton,
            missing: PathBuf::from("proton"),
        }),
    }
}

struct Fetcher<'a> {
    conduct: &'a Conduct,
    tools: &'a Tools,
    cancel: &'a Cancel,
    report: &'a mut dyn FnMut(Event),
    /// Whether a byte came in during this call.
    received: bool,
    /// The bytes of the plan still to download.
    missing: u64,
}

impl Fetcher<'_> {
    fn fetch(&mut self, part: Part, package: &Package) -> Result<PathBuf, SetupError> {
        self.tools.check()?;
        let had = still_needed_in(self.tools.path(), package);
        let report = &mut *self.report;
        let received = &mut self.received;
        let result = fetch::fetch_in(
            &self.conduct.fetch,
            self.tools.path(),
            package,
            Existing::Trust,
            self.cancel,
            &mut |progress| {
                if progress.step == Step::Downloading && progress.done > 0 {
                    *received = true;
                }
                report(Event::Fetching { part, progress });
            },
        );
        match result {
            Ok(files) => {
                self.missing = self.missing.saturating_sub(had);
                (self.report)(Event::Fetched { part });
                Ok(files)
            }
            Err(FetchError::Cancelled) => Err(SetupError::Cancelled),
            Err(source @ FetchError::NoConnection { .. }) if !self.received => {
                Err(SetupError::Offline {
                    missing: self.missing,
                    source,
                })
            }
            Err(source) => Err(SetupError::Fetch {
                part,
                version: package.version.clone(),
                source,
            }),
        }
    }
}

fn game_folder(game: &Folder, name: &str) -> Result<Folder, SetupError> {
    game.folder(Path::new(name))
        .map_err(|source| on_disk(&game.path().join(name), source))
}

#[expect(
    clippy::create_dir,
    reason = "a missing parent is a data folder that is gone, and must stay missing"
)]
fn make_folder(path: &Path) -> Result<(), SetupError> {
    match fs::create_dir(path) {
        Err(source) if source.kind() != io::ErrorKind::AlreadyExists => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn on_disk(path: &Path, source: io::Error) -> SetupError {
    let path = path.to_owned();
    match mods::Error::from(source) {
        mods::Error::File(source) => match source.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                SetupError::DiskFull { path }
            }
            _ => SetupError::File { path, source },
        },
        // A link in the way is named itself.
        link => link.into(),
    }
}

/// Why the start is not ready.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error(transparent)]
    Mods(#[from] mods::Error),
    #[error("cancelled")]
    Cancelled,
    /// umu is a Python program.
    #[error("umu needs python3 3.10 or newer, found {}", found.as_deref().unwrap_or("none"))]
    NoPython { found: Option<String> },
    /// No connection to any host before the first byte of this call.
    #[error("offline, with {missing} bytes still to download: {source}")]
    Offline { missing: u64, source: FetchError },
    #[error("cannot get {part} {version}: {source}")]
    Fetch {
        part: Part,
        version: String,
        source: FetchError,
    },
    /// The installed Proton the person picked is no longer there.
    #[error("there is no Proton at {}", path.display())]
    ProtonGone { path: PathBuf },
    #[error("{} holds a colon, which Proton's container cannot be given", path.display())]
    Colon { path: PathBuf },
    #[error(
        "the Proton at {} needs the runtime {}, which is not brought",
        proton.display(),
        appid.as_deref().unwrap_or("none")
    )]
    OtherRuntime {
        proton: PathBuf,
        appid: Option<String>,
    },
    /// Proton could not make the prefix; `log` holds all it said.
    #[error(
        "Proton does not run here ({}): {}",
        status.map_or_else(|| "it gave no result".to_owned(), |status| format!("exit code {status}")),
        last_lines.last().map_or("", String::as_str)
    )]
    ProtonFailed {
        log: PathBuf,
        status: Option<i32>,
        last_lines: Vec<String>,
    },
    #[error("the files of {part} have no {}", missing.display())]
    Incomplete { part: Part, missing: PathBuf },
    #[error("the sandbox cannot start: {0}")]
    Sandbox(#[from] sandbox::Error),
    #[error("{} is not Unicode, so Windows programs cannot be given it", path.display())]
    NotUnicode { path: PathBuf },
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

#[cfg(test)]
#[path = "../../tests/unit/setup/mod.rs"]
pub(crate) mod tests;
