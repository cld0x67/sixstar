//! Brings everything the start needs into the data folder: larp, Proton, umu, `SDL3.dll`,
//! Microsoft's shader compiler and umu's runtime, then the game's Windows folder (the prefix).
//!
//! Each step is done only when it is not done yet, so a finished setup is checked within a second
//! and needs no network. Downloaded programs run only in the sandbox, the one that makes the prefix
//! too. Below the data folder:
//!
//! - `tools/<name>/<version>/` what [`fetch`] brought; `tools/.setup/` larp's folder of links per
//!   larp and `SDL3.dll`, and the settings that the prefix gets.
//! - `game/prefix/` the prefix, which holds nothing the game keeps; `game/data/` the game's saves
//!   and settings; `game/cache/` its shader caches; `game/umu/` umu's folders, with a copy of
//!   umu's runtime.
//! - `logs/sixstar-setup.log` what Proton said while it made the prefix.

mod inside;
mod larp;
mod prefix;
mod python;
mod runtime;

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use inside::Folder;
pub(crate) use prefix::windows_path;

use crate::engine::fetch::{
    self, Cancel, Existing, FetchError, Kind, Package, Progress, Sha256, Step,
};
use crate::engine::sandbox::{self, Sandbox};

const GAME: &str = "game";
const TOOLS: &str = "tools";
const SETUP: &str = "tools/.setup";
const LARP_FOLDERS: &str = "larp";
const SETTINGS_FILE: &str = "prefix.reg";
const SAVES: &str = "data";
const CACHES: &str = "cache";
const UMU_FOLDERS: &str = "umu";
const LOGS: &str = "logs";
const LOG: &str = "sixstar-setup.log";
/// umu's name for a game it knows nothing about; larp's own scripts start it so.
const GAME_ID: &str = "umu-default";

/// What the start needs, in [`fetch`]'s terms.
#[derive(Debug, Clone)]
pub struct Files {
    pub larp: Package,
    pub proton: Proton,
    pub umu: Package,
    /// `SDL3.dll`, through which larp reads controllers other than Xbox ones.
    pub sdl3: Package,
    /// Microsoft's `d3dcompiler_47.dll`, which larp's ray tracing needs: a
    /// [`Kind::CabinetMember`] or a [`Kind::File`].
    pub shader_compiler: Package,
    /// umu's runtime for the Proton.
    pub runtime: Package,
}

#[derive(Debug, Clone)]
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
    /// The bytes still to download for it.
    pub download: u64,
}

/// Where everything lies after a setup, for the start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// The one folder the game may write.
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
            read_only: self.read_only.clone(),
            extra: Vec::new(),
            wayland: None,
            environment: self.environment(),
            program: self.umu_run.clone(),
            arguments,
        }
    }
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

/// Brings everything into place that is not there yet, and gives where it lies.
///
/// Blocks until then, so it belongs on a thread of its own; `report` is called on that thread. A
/// cancel ends it within a second, and the next call goes on from where it ended.
pub fn prepare(
    data_folder: &Path,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Ready, SetupError> {
    prepare_with(
        &Conduct::released(),
        data_folder,
        files,
        host,
        cancel,
        report,
    )
}

/// Makes the prefix anew and keeps the game's saves, settings and shader caches, which lie outside
/// it. Brings first whatever else is missing, as [`prepare`] does.
pub fn reset_windows_folder(
    data_folder: &Path,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Reset, SetupError> {
    reset_with(
        &Conduct::released(),
        data_folder,
        files,
        host,
        cancel,
        report,
    )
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
    data_folder: &Path,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Reset, SetupError> {
    let prefix = prefix::path_of(&data_folder.join(GAME));
    match fs::remove_dir_all(&prefix) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            return Err(on_disk(&prefix, source));
        }
        Ok(()) | Err(_) => {}
    }
    let ready = prepare_with(conduct, data_folder, files, host, cancel, report)?;
    let kept = vec![
        (Kept::Saves, ready.saves.clone()),
        (Kept::GameSettings, ready.saves.clone()),
        (Kept::ShaderCaches, ready.caches.clone()),
    ];
    Ok(Reset { ready, kept })
}

pub(crate) fn prepare_with(
    conduct: &Conduct,
    data_folder: &Path,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Ready, SetupError> {
    python::check(&conduct.python)?;
    if let Proton::Installed(path) = &files.proton {
        runtime::required(path)?;
    }
    let downloads = downloads(files);
    let mut plan: Vec<Planned> = downloads
        .iter()
        .map(|&(part, package)| Planned {
            part,
            version: package.version.clone(),
            download: if fetch::is_complete(data_folder, package) {
                0
            } else {
                package.size
            },
        })
        .collect();
    if let Proton::Installed(path) = &files.proton {
        let name = path.file_name().unwrap_or(path.as_os_str());
        plan.insert(
            1,
            Planned {
                part: Part::Proton,
                version: name.to_string_lossy().into_owned(),
                download: 0,
            },
        );
    }
    plan.push(Planned {
        part: Part::WindowsFolder,
        version: String::new(),
        download: 0,
    });
    report(Event::Plan(plan.clone()));

    let mut fetcher = Fetcher {
        conduct,
        data_folder,
        cancel,
        report,
        received: false,
        missing: plan.iter().map(|planned| planned.download).sum(),
    };
    // In the order of `downloads`.
    let larp_files = fetcher.fetch(Part::Larp, &files.larp)?;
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
    let runtime_files = fetcher.fetch(Part::ProtonRuntime, &files.runtime)?;
    let report = fetcher.report;
    if let Proton::Installed(_) = &files.proton {
        report(Event::Done { part: Part::Proton });
    }

    let setup = data_folder.join(SETUP);
    let larp_name = format!("{}+{}", files.larp.version, files.sdl3.version);
    let larp_exe = larp::prepare(
        &setup.join(LARP_FOLDERS),
        &larp_name,
        &larp_files,
        &sdl3_files,
    )?;
    report(Event::Done { part: Part::Larp });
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

    let game_path = data_folder.join(GAME);
    make_folder(&game_path)?;
    let game = Folder::open(&game_path).map_err(|source| on_disk(&game_path, source))?;
    let known = runtime::required(&proton)?;
    let umu_folders = game_folder(&game, UMU_FOLDERS)?;
    runtime::place(&runtime_files, known, &umu_folders, cancel)?;
    report(Event::Done {
        part: Part::ProtonRuntime,
    });

    let mut read_only = vec![data_folder.join(TOOLS)];
    if let Proton::Installed(path) = &files.proton {
        read_only.push(path.clone());
    }
    let ready = Ready {
        larp_exe,
        proton,
        umu_run,
        umu_folders: umu_folders.path().to_owned(),
        prefix: prefix::path_of(&game_path),
        saves: game_folder(&game, SAVES)?.path().to_owned(),
        caches: game_folder(&game, CACHES)?.path().to_owned(),
        read_only,
        game: game_path,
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
    report(Event::Done {
        part: Part::WindowsFolder,
    });
    Ok(ready)
}

/// The packages to fetch, in the order of the work: the small ones first.
fn downloads(files: &Files) -> Vec<(Part, &Package)> {
    let mut downloads = vec![
        (Part::Larp, &files.larp),
        (Part::Umu, &files.umu),
        (Part::ControllerSupport, &files.sdl3),
        (Part::ShaderCompiler, &files.shader_compiler),
        (Part::ProtonRuntime, &files.runtime),
    ];
    if let Proton::Download(package) = &files.proton {
        downloads.insert(1, (Part::Proton, package));
    }
    downloads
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
    data_folder: &'a Path,
    cancel: &'a Cancel,
    report: &'a mut dyn FnMut(Event),
    /// Whether a byte came in during this call.
    received: bool,
    /// The bytes of the plan still to download.
    missing: u64,
}

impl Fetcher<'_> {
    fn fetch(&mut self, part: Part, package: &Package) -> Result<PathBuf, SetupError> {
        let had = if fetch::is_complete(self.data_folder, package) {
            0
        } else {
            package.size
        };
        let report = &mut *self.report;
        let received = &mut self.received;
        let result = fetch::fetch_with(
            &self.conduct.fetch,
            self.data_folder,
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
    match source.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => SetupError::DiskFull { path },
        _ => SetupError::File { path, source },
    }
}

/// Why the start is not ready.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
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
mod tests;
