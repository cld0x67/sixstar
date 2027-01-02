//! Brings what the start needs on Windows into the data folder: larp's official Windows package for
//! the card's maker and `SDL3.dll`. larp itself is the runtime there, without Proton, umu or a
//! prefix.
//!
//! Each step is done only when it is not done yet, so a finished setup is checked within a second
//! and needs no network. Every call that writes takes the [`DataFolder`] that `engine/state` judged
//! against the game's paths. Below the data folder:
//!
//! - `tools/<name>/<version>/` what [`fetch`] brought.
//! - `tools/.setup/larp/<larp version>+<SDL3 version>+<larp checksum>+<SDL3 checksum>/` the larp
//!   folder the game starts in: the whole package with `SDL3.dll` beside `larp.exe`, made of hard
//!   links to the release, or copies where the drive makes none, never of symlinks, which need
//!   administrator rights. It stays writable for what larp writes there; the release itself is
//!   never written. Other packages get another folder and leave this one as it is, one named by
//!   the versions alone too.
//! - `game/data/` the shared saves and settings; `game/cache/larp-windows/` the
//!   shader caches of the official larp, `game/cache/<the build's key>-windows/` those of a build.
//!
//! Untested on Windows: the package's layout is the one larp's three Windows FULL archives of
//! v1.3.1 hold.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fmt::Write as _;
use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, Read, Write as _};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use aws_lc_rs::digest;
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::engine::builds;
use crate::engine::fetch::unpack::folded;
use crate::engine::fetch::{self, Cancel, Existing, FetchError, Package, Progress, Sha256, Step};
use crate::engine::find::{identity, same_name};
use crate::engine::hardware::Card;
use crate::engine::launch::lock::GameLock;
use crate::engine::launch::{LARP_LOG, LARP_LOGS};
use crate::engine::list::{self, CardMaker, Component, List, System};
use crate::engine::mods::{self, Tools};
use crate::engine::state::{DataFolder, Settings, SourcePart, Sources};
use crate::engine::storage::{Own, same_bytes};
use crate::engine::update::{Before, Updates, Use};
use crate::engine::victory::Folders;

const GAME: &str = "game";
const TOOLS: &str = "tools";
/// What [`fetch`] writes beside the files of a complete version.
const RECORD: &str = "record.json";
const SETUP: &str = "tools/.setup";
const LARP_FOLDERS: &str = "larp";
/// The file a prepared build's folder holds with the versions of the files placed in it and the
/// places of those files below the folder.
pub(crate) const PREPARED_MARK: &str = ".sixstar-prepared";
/// Where the mark is written before one rename puts it in place.
const PREPARED_TEMP: &str = ".sixstar-prepared.new";
/// Where a copy is written, beside its place, before one rename puts it there.
const HALF_COPY: &str = ".sixstar-copy.new";
/// Stands before the name of a prepared folder that an install or a removal moved aside.
pub(crate) const KEEPING: &str = ".keeping-";
/// The digits of a package's SHA-256 in the larp folder's name. All 64 of both would take larp's
/// longest file past the 260 characters of a Windows path below any person's own folder.
const CHECKSUM_DIGITS: usize = 16;
const BLOCK: usize = 128 * 1024;
/// The packages below `tools/` of the Windows start. Linux keeps its own `larp` and `sdl3`, whose
/// records carry Unix names, so a data folder both systems use keeps one of each.
const LARP_PACKAGE: &str = "larp-windows";
const SDL3_PACKAGE: &str = "sdl3-windows";
const SAVES: &str = "data";
const CACHES: &str = "cache";
/// Follows the key of the official larp or of a build in the name of its folder below the shader
/// caches: one data folder used by both systems keeps one cache for each.
const OWN_CACHE: &str = "-windows";
const BIN: &str = "bin";
const LARP_EXE: &str = "larp.exe";
const SDL3: &str = "SDL3.dll";
const DIRECT3D: &str = "direct3d";
const D3D12_CORE: (&str, &str) = ("build/native/bin/x64/D3D12Core.dll", "D3D12Core.dll");
const D3D12_LICENSE: (&str, &str) = ("LICENSE.txt", "LICENSE.txt");
/// The folder below `game\` the game loads the mods that are on from; a junction named `mods`
/// beside the program leads to it.
const GAME_MODS: &str = "mods-windows";
/// The folder the game loads mods from beside its program, and at the top of a release.
const MODS: &str = "mods";
/// Below `tools\.setup`: a copied `mods` folder on its way out.
const COPIED_MODS: &str = ".copied-mods";
/// The most UTF-16 units the path the game opens for a mod, `<start folder>\...\mods\<file>`,
/// may have.
const LONGEST_GAME_PATH: usize = 259;
/// The space a version takes unpacked, per byte of its download: the list names only the
/// download. The same bound as Linux's setup takes for every archive of the list.
const UNPACKED_PER_DOWNLOADED: u64 = 5;
/// What larp's complete Windows package holds below its root, with whether each is a folder. A
/// source-code archive has no `bin\larp.exe`, an UPDATE archive none of the folders.
const PACKAGE: [(&str, bool); 8] = [
    ("bin\\larp.exe", false),
    ("bin\\shader-replace", true),
    ("bin\\D3D12\\D3D12Core.dll", false),
    ("bin\\dlss", true),
    ("bin\\fsr", true),
    ("bin\\msvcp140.dll", false),
    ("bin\\vcruntime140.dll", false),
    ("bin\\vcruntime140_1.dll", false),
];

/// What the start needs, in [`fetch`]'s terms: [`Files::for_start`] reads it from the signed list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    /// The official larp's package, when the list names one for this card; a chosen build needs
    /// none.
    pub larp: Option<Package>,
    /// The installed build from its maker's release that starts in place of larp's official
    /// release, which is then neither fetched nor started; `None` starts larp's own.
    pub build: Option<builds::Installed>,
    /// The card maker the official larp release is for.
    pub maker: Option<CardMaker>,
    /// `SDL3.dll`, through which larp reads controllers other than Xbox ones.
    pub sdl3: Package,
    /// Microsoft's Direct3D 12 runtime package the chosen build's program loads, when it needs one.
    pub direct3d: Option<Package>,
}

/// One row of the list the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Larp,
    /// The build from its maker's release that starts in larp's place.
    Build,
    ControllerSupport,
    Direct3d,
}

/// The part's name in the log and the terminal; the window has its own words.
impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Larp => "larp",
            Self::Build => "the chosen build",
            Self::ControllerSupport => "SDL3.dll",
            Self::Direct3d => "Direct3D",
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
    /// A step without a byte count: larp's folder.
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
    pub version: String,
    /// Whether it was here before this setup, unpacked: an archive that is only downloaded is no
    /// part yet.
    pub is_here: bool,
    /// The bytes still to download for it.
    pub download: u64,
    /// The bytes it downloads when none of it is here yet: the package's size, 0 for a part that
    /// is installed already.
    pub size: u64,
}

/// Where everything lies after a setup, for the start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// The larp folder the game starts in, which holds `bin\larp.exe` for the official package or
    /// the build's executable at the place the list names.
    pub larp: PathBuf,
    pub larp_exe: PathBuf,
    /// The card maker the official larp release is for.
    pub maker: Option<CardMaker>,
    /// larp's `LARP_DATA_DIR`: the saves and the game's settings.
    pub saves: PathBuf,
    /// larp's `LARP_CACHE_DIR`: the shader caches.
    pub caches: PathBuf,
    /// Whether the official package starts: its crash reports and its administrator steps belong
    /// to it alone.
    pub official: bool,
    /// The folders that hold what this setup found in the place of the chosen build's program or of
    /// its `SDL3.dll`.
    pub set_aside: BTreeSet<PathBuf>,
    /// The files of the chosen build that were gone from its folder, by their places in it.
    pub put_back: BTreeSet<PathBuf>,
}

/// Which cards the list keeps a build for, where the computer's is none of them.
pub use crate::engine::builds::OtherCards;

/// Why the list in use cannot give the start what it needs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FilesError {
    #[error(
        "the build {} chosen to start is not installed",
        name.as_deref().unwrap_or(id.as_str())
    )]
    BuildNotInstalled { id: String, name: Option<String> },
    /// The chosen build's record cannot be read because another program keeps it open.
    #[error("{}", mods::in_use(path))]
    InUse { path: PathBuf },
    /// `name` is the build's name: a file its version's record names is missing or of another
    /// size, so the start needs a fresh install.
    #[error("the build {name} has files missing or changed; install it again")]
    BuildIncomplete { name: String },
    /// `name` is the own build's one-line form: the person has not confirmed it yet.
    #[error("{name} isn't confirmed yet. Confirm it on Builds.")]
    BuildNotConfirmed { name: String },
    /// `systems` are the ones the list names for the build, in its order.
    #[error("the build {name} chosen to start is made for another system")]
    BuildNotForSystem { name: String, systems: Vec<System> },
    #[error("the build {name} chosen to start is not for this computer's graphics card")]
    BuildNotForCard { name: String, cards: OtherCards },
    /// The list calls the build, or its installed version, malware; `text` is its sentence.
    // PLACEHOLDER(copy)
    #[error("{name} is blocked: {text}")]
    BuildBlocked { name: String, text: String },
    /// The list calls the installed version broken, and the person has not agreed to play it.
    // PLACEHOLDER(copy)
    #[error("{text} To play {name} anyway, press Play in SixStar's window.")]
    BuildBroken { name: String, text: String },
    #[error("the signed list names no larp for Windows")]
    NoLarpForWindows,
    /// The list's larps for Windows differ by card maker, and none is for this card's.
    #[error("the signed list names no larp for this graphics card on Windows")]
    NoLarpForCard,
    #[error("the signed list names no file of version {version}")]
    NoFile { version: String },
    #[error(
        "the signed list gives {name} {version} as a single file, where this launcher needs an \
         archive"
    )]
    NotArchive { name: String, version: String },
}

/// Why the start is not ready.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("cancelled")]
    Cancelled,
    #[error("another operation is using this data folder")]
    Busy,
    /// No connection to any host before the first byte of this call.
    #[error("offline, with {missing} bytes still to download: {source}")]
    Offline { missing: u64, source: FetchError },
    #[error("{}", fetch_sentence(*part, version, source))]
    Fetch {
        part: Part,
        version: String,
        source: FetchError,
    },
    #[error("the files of {part} have no {}", missing.display())]
    Incomplete { part: Part, missing: PathBuf },
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    /// Another program keeps a file open past the wait.
    #[error("{}", mods::in_use(path))]
    InUse { path: PathBuf },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    /// The mods of the data folder refused the start, as on Linux.
    #[error(transparent)]
    Mods(#[from] mods::Error),
    /// A mod that is on brings a file whose path the game opens is longer than Windows opens.
    #[error(transparent)]
    TooLong(#[from] TooLong),
}

/// What a failed download of a setup says, naming a held file as the window names it.
fn fetch_sentence(part: Part, version: &str, source: &FetchError) -> String {
    match source {
        FetchError::InUse { path } => mods::in_use(path),
        _ => format!("cannot get {part} {version}: {source}"),
    }
}

/// A mod whose file at the game is longer than Windows opens: 259 UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "The path of your data folder is too long for the mod {name:?}. Move the data folder to a \
     shorter path."
)]
pub struct TooLong {
    /// The mod's name.
    pub name: String,
    /// The path the game would open, in the start folder of the larp or build chosen now.
    pub path: PathBuf,
}

impl TooLong {
    /// Whether the refusal still stands: a mod of this name is still on in `data`.
    pub(crate) fn still_holds(&self, data: &Path) -> bool {
        mods::Store::read(data).map_or(true, |store| {
            store
                .installed()
                .iter()
                .any(|item| item.enabled() && item.name() == self.name)
        })
    }
}

impl Files {
    /// What [`prepare`] brings for the next start: the Windows larp that `updates` keeps for
    /// `card`, and `SDL3.dll` from the list in use, with the person's addresses for each part
    /// before the list's own.
    ///
    /// Reads no file and asks no host.
    ///
    /// # Errors
    ///
    /// [`FilesError`] when the list names nothing this launcher can take for a part.
    pub fn for_start(
        updates: &Updates,
        card: Option<&Card>,
        sources: &Sources,
    ) -> Result<Self, FilesError> {
        updates.with_start(card.and_then(CardMaker::of), |list, kept| {
            Self::from_list(list, &kept, sources)?.require_official(list)
        })
    }

    /// The official start or the confirmed build the current list offers for this card. A chosen
    /// build needs no official larp for this card; the official larp asks for one.
    ///
    /// # Errors
    ///
    /// [`FilesError`] if the official parts or the selected installation are unavailable.
    pub fn for_start_chosen(
        updates: &Updates,
        card: Option<&Card>,
        settings: &Settings,
        data_folder: &Path,
    ) -> Result<Self, FilesError> {
        let files = if settings.build.is_some() {
            updates.with_start(card.and_then(CardMaker::of), |list, kept| {
                Self::from_list(list, &kept, &settings.sources)
            })?
        } else {
            Self::for_start(updates, card, &settings.sources)?
        };
        files.choose_build(updates, data_folder, card, settings)
    }

    /// Puts only the chosen source's installation in larp's place. Reads no network.
    ///
    /// # Errors
    ///
    /// [`FilesError::BuildNotForSystem`] if the list keeps the choice for other systems,
    /// [`FilesError::BuildNotForCard`] if the list keeps the choice for other cards,
    /// [`FilesError::BuildNotInstalled`] if it is unavailable or unconfirmed,
    /// [`FilesError::BuildIncomplete`] if files of it are missing or changed,
    /// [`FilesError::BuildBlocked`] if the list calls it malware,
    /// [`FilesError::BuildBroken`] if the list calls it broken and the person has not agreed,
    /// [`FilesError::InUse`] if another program keeps its record open.
    pub fn choose_build(
        mut self,
        updates: &Updates,
        data_folder: &Path,
        card: Option<&Card>,
        settings: &Settings,
    ) -> Result<Self, FilesError> {
        match builds::chosen(updates, data_folder, card, settings) {
            Ok(build) => {
                self.direct3d = build.as_ref().and_then(|b| direct3d_for(updates, b));
                self.build = build;
                Ok(self)
            }
            Err(builds::ChoiceError::NotInstalled { id, name }) => {
                Err(FilesError::BuildNotInstalled { id, name })
            }
            Err(builds::ChoiceError::Incomplete { name }) => {
                Err(FilesError::BuildIncomplete { name })
            }
            Err(builds::ChoiceError::NotConfirmed { name }) => {
                Err(FilesError::BuildNotConfirmed { name })
            }
            Err(builds::ChoiceError::NotForSystem { name, systems }) => {
                Err(FilesError::BuildNotForSystem { name, systems })
            }
            Err(builds::ChoiceError::NotForCard { name, cards }) => {
                Err(FilesError::BuildNotForCard { name, cards })
            }
            Err(builds::ChoiceError::Blocked { name, text }) => {
                Err(FilesError::BuildBlocked { name, text })
            }
            Err(builds::ChoiceError::Broken { name, text }) => {
                Err(FilesError::BuildBroken { name, text })
            }
            Err(builds::ChoiceError::InUse { path }) => Err(FilesError::InUse { path }),
        }
    }

    /// The official larp's files must be there for an official start; a chosen build has its own.
    fn require_official(self, list: &List) -> Result<Self, FilesError> {
        if self.larp.is_some() {
            return Ok(self);
        }
        Err(
            if list.larp.iter().any(|larp| larp.system == System::Windows) {
                FilesError::NoLarpForCard
            } else {
                FilesError::NoLarpForWindows
            },
        )
    }

    /// The files the start used before a yes the person has not started yet: `None` while no yes
    /// waits with a version before it.
    ///
    /// # Errors
    ///
    /// [`FilesError`] if that version cannot be put together for the card.
    pub fn for_start_before(
        updates: &Updates,
        card: Option<&Card>,
        settings: &Settings,
        data_folder: &Path,
    ) -> Option<Result<Self, FilesError>> {
        let sources = &settings.sources;
        let older = updates.with_start(card.and_then(CardMaker::of), |list, kept| {
            let Use {
                larp,
                proton,
                before,
            } = kept;
            if before.larp.is_none() && before.proton.is_none() {
                return None;
            }
            let older = Use {
                larp: before.larp.or(larp),
                proton: before.proton.unwrap_or(proton),
                before: Before::default(),
            };
            Some(Self::from_list(list, &older, sources))
        });
        older.map(|files| {
            let files = files?;
            files.choose_build(updates, data_folder, card, settings)
        })
    }

    /// The files of `list` with the larp of `kept`, when it names one for this card; a chosen build
    /// needs none.
    pub(crate) fn from_list(
        list: &List,
        kept: &Use,
        sources: &Sources,
    ) -> Result<Self, FilesError> {
        let (larp, maker) = match &kept.larp {
            Some(larp) => (
                Some(package(
                    LARP_PACKAGE,
                    &larp.version,
                    &larp.file,
                    SourcePart::Larp,
                    sources,
                )?),
                Some(larp.maker),
            ),
            None => (None, None),
        };
        Ok(Self {
            larp,
            build: None,
            maker,
            sdl3: package(
                SDL3_PACKAGE,
                &list.sdl3.version,
                first(&list.sdl3)?,
                SourcePart::Sdl3,
                sources,
            )?,
            direct3d: None,
        })
    }
}

fn direct3d_for(updates: &Updates, build: &builds::Installed) -> Option<Package> {
    let parent = build.executable.parent().unwrap_or_else(|| Path::new(""));
    if build.root.join(parent).join("D3D12").is_dir() {
        return None;
    }
    let version = build.direct3d.as_deref()?;
    let component = updates.with_lists(|lists| {
        let component = lists.current().direct3d.as_ref()?;
        (component.version == version).then(|| component.clone())
    })?;
    let file = component.files.first()?;
    Some(Package {
        name: DIRECT3D.to_owned(),
        version: component.version.clone(),
        addresses: file.addresses.clone(),
        size: file.size,
        sha256: Sha256::from(file.sha256),
        kind: fetch::Kind::Zip,
        unpacked_size: file.size.saturating_mul(UNPACKED_PER_DOWNLOADED),
    })
}

/// Brings everything into place that is not there yet in the judged data folder, and gives where
/// it lies.
///
/// Blocks until then, so it belongs on a thread of its own; `report` is called on that thread. A
/// cancel ends it within a second, and the next call goes on from where it ended.
///
/// # Errors
///
/// [`SetupError`]; what was there before stays usable.
pub fn prepare(
    data_folder: &DataFolder,
    files: &Files,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Ready, SetupError> {
    // A mod that is on whose path at the game is too long stops Play before anything is written.
    check_enabled_paths(data_folder, files)?;
    // The mark tells other launchers this Play gets the game ready; a DataFolder that already
    // holds it for its own start keeps it. A second setup or a clear is refused.
    if let Err(error) = data_folder.mark_setup() {
        return Err(match error.kind() {
            io::ErrorKind::WouldBlock => SetupError::Busy,
            _ => SetupError::File {
                path: data_folder.path().to_owned(),
                source: error,
            },
        });
    }
    // The game lock keeps a clear, a game and a second setup away for the whole setup, as on
    // Linux; it is let go when the setup returns, before a start takes it again.
    let Some(_lock) = GameLock::take(data_folder.path()).map_err(|source| SetupError::File {
        path: data_folder.path().to_owned(),
        source,
    })?
    else {
        return Err(SetupError::Busy);
    };
    prepare_with(
        &fetch::Conduct::RELEASED,
        data_folder.path(),
        files,
        cancel,
        report,
    )
}

/// Refuses Play when a mod that is on brings a file whose path the game opens at the start
/// folder of `files` is longer than Windows opens.
fn check_enabled_paths(data_folder: &DataFolder, files: &Files) -> Result<(), SetupError> {
    let Some(start) = start_folder(data_folder.path(), files) else {
        return Ok(());
    };
    let executable = start_executable(files);
    let mods_dir = game_mods_of(&start, &executable);
    let store = mods::Store::read(data_folder.path())?;
    for item in store.installed().iter().filter(|item| item.enabled()) {
        let package = item.folder(data_folder);
        let paths = match package_files(&package) {
            Ok(paths) => paths,
            // A missing package is the missing mod file `mods::active` names in the setup.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(mods::Error::File(error).into()),
        };
        check_paths_in(&mods_dir, item.name(), &paths)?;
        check_paths_in(&mods_dir, item.name(), store.helper_files(item))?;
    }
    Ok(())
}

/// The folder a start of `files` in `data_folder` lies in, whether it is there yet or not: the
/// prepared larp folder for the official larp, or the chosen build's prepared folder. VIctory,
/// which opens none of SixStar's mods, has none. Reads the installed list's record of a build's
/// release, and changes nothing.
pub fn start_folder(data_folder: &Path, files: &Files) -> Option<PathBuf> {
    if files.build.iter().any(builds::Installed::is_victorys) {
        None
    } else if let Some(build) = &files.build {
        let tools = data_folder.join(TOOLS);
        let mut folder = builds::prepared_program(&tools, build);
        for _ in build.executable.components() {
            folder.pop();
        }
        Some(folder)
    } else {
        prepared_larp(data_folder, files)
    }
}

/// Where the program of a start of `files` lies below its start folder.
fn start_executable(files: &Files) -> PathBuf {
    match &files.build {
        Some(build) => build.executable.clone(),
        None => Path::new(BIN).join(LARP_EXE),
    }
}

/// The folder the game opens the mods of `start` at: `mods` beside the program `executable`.
fn game_mods_of(start: &Path, executable: &Path) -> PathBuf {
    let parent = executable.parent().unwrap_or_else(|| Path::new(""));
    start.join(parent).join(MODS)
}

/// Refuses the mod `name` when the path the game opens for one of its `files` (places below the
/// mods folder, as the store keeps them: `m.asi`, `m/data.txt`) in the start folder of `files`
/// would be longer than Windows opens: 259 UTF-16 units. Called before a mod is downloaded or
/// copied, and by Play for a mod that is on.
///
/// # Errors
///
/// [`TooLong`] naming the mod and the path that is too long.
pub fn check_mod_paths<S: AsRef<str>>(
    data_folder: &Path,
    files: &Files,
    name: &str,
    paths: impl IntoIterator<Item = S>,
) -> Result<(), TooLong> {
    let Some(start) = start_folder(data_folder, files) else {
        return Ok(());
    };
    let mods_dir = game_mods_of(&start, &start_executable(files));
    check_paths_in(&mods_dir, name, paths)
}

/// As [`check_mod_paths`], for the folder the game opens the mods at itself.
fn check_paths_in<S: AsRef<str>>(
    mods_dir: &Path,
    name: &str,
    paths: impl IntoIterator<Item = S>,
) -> Result<(), TooLong> {
    for file in paths {
        let mut path = mods_dir.to_owned();
        for part in file.as_ref().split('/') {
            if !part.is_empty() {
                path.push(part);
            }
        }
        if path.as_os_str().encode_wide().count() > LONGEST_GAME_PATH {
            return Err(TooLong {
                name: name.to_owned(),
                path,
            });
        }
    }
    Ok(())
}

/// Every file below a mod's package folder, by its place in it as the store names it.
fn package_files(folder: &Path) -> io::Result<Vec<String>> {
    fn walk(root: &Path, folder: &Path, files: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                walk(root, &path, files)?;
            } else if meta.is_file() {
                let place = path
                    .strip_prefix(root)
                    .map_err(|_| io::Error::other("a file lies outside the package"))?;
                let parts: Vec<String> = place
                    .components()
                    .filter_map(|part| part.as_os_str().to_str().map(str::to_owned))
                    .collect();
                files.push(parts.join("/"));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(folder, folder, &mut files)?;
    Ok(files)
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

/// The larp folder [`prepare`] makes in `data_folder` for `files`, whether it is there yet or not.
/// Reads nothing. `None` when the list names no official larp for this card.
pub fn prepared_larp(data_folder: &Path, files: &Files) -> Option<PathBuf> {
    let larp = files.larp.as_ref()?;
    Some(
        data_folder
            .join(SETUP)
            .join(LARP_FOLDERS)
            .join(larp_name(files, larp)),
    )
}

/// The larp folder the system check may look at: [`prepared_larp`], unless it holds every part of
/// larp's package without being [proved](proved_larp). The check runs larp's `nv-profile` only from
/// a folder with every part, so it never runs one that nobody proved. A chosen build has none:
/// the official package's checks belong to it alone.
pub fn larp_to_check(data_folder: &Path, files: &Files) -> Option<PathBuf> {
    if files.build.is_some() {
        return None;
    }
    let larp = prepared_larp(data_folder, files)?;
    if has_every_part(&larp) {
        proved_larp(data_folder, files)
    } else {
        Some(larp)
    }
}

/// The prepared larp folder, when it comes from the very packages of `files`: every file they
/// brought is in it unchanged, and `bin\`, where Windows looks first for the libraries larp loads,
/// holds nothing else. What larp wrote outside `bin\` does not count. Reads every file of the
/// folder, and changes nothing. A chosen build has no official folder.
pub fn proved_larp(data_folder: &Path, files: &Files) -> Option<PathBuf> {
    if files.build.is_some() {
        return None;
    }
    let larp = prepared_larp(data_folder, files)?;
    let expected = expected_files(data_folder, files)?;
    holds_only(&larp, &expected, data_folder)
        .unwrap_or(false)
        .then_some(larp)
}

/// The larp folder's name: one for each pair of larp's package and `SDL3.dll`'s. The card makers'
/// packages of one version differ in their checksums alone.
fn larp_name(files: &Files, larp: &Package) -> String {
    let checksum = |package: &Package| {
        let mut digits = package.sha256.to_string();
        digits.truncate(CHECKSUM_DIGITS);
        digits
    };
    format!(
        "{}+{}+{}+{}",
        larp.version,
        files.sdl3.version,
        checksum(larp),
        checksum(&files.sdl3)
    )
}

pub(crate) fn prepare_with(
    conduct: &fetch::Conduct,
    data_folder: &Path,
    files: &Files,
    cancel: &Cancel,
    report: &mut dyn FnMut(Event),
) -> Result<Ready, SetupError> {
    let mut plan: Vec<Planned> = downloads(files)
        .into_iter()
        .map(|(part, package)| Planned {
            part,
            version: package.version.clone(),
            is_here: fetch::is_complete(data_folder, package),
            download: still_needed(data_folder, package),
            size: package.size,
        })
        .collect();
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
    report(Event::Plan(plan.clone()));
    let mut fetcher = Fetcher {
        conduct,
        data_folder,
        cancel,
        report,
        received: false,
        missing: plan.iter().map(|planned| planned.download).sum(),
    };
    let larp_files = match &files.build {
        Some(_) => None,
        None => {
            let larp = files.larp.as_ref().ok_or_else(|| SetupError::Incomplete {
                part: Part::Larp,
                missing: PathBuf::from("larp"),
            })?;
            Some(fetcher.fetch(Part::Larp, larp)?)
        }
    };
    let sdl3_files = fetcher.fetch(Part::ControllerSupport, &files.sdl3)?;
    let d3d12_files = match &files.direct3d {
        Some(package) => Some(fetcher.fetch(Part::Direct3d, package)?),
        None => None,
    };
    let report = fetcher.report;
    if let Some(build) = files.build.as_ref().filter(|build| build.is_victorys()) {
        report(Event::Done { part: Part::Build });
        report(Event::Done {
            part: Part::ControllerSupport,
        });
        return victorys_ready(data_folder, files, build);
    }
    let sdl3 = sdl3_files.join(SDL3);
    let tools = Tools::find(data_folder)?;
    let any_on = mods::active(&tools)?;
    let mut mended = Mended::default();
    let (larp, larp_exe, release, executable) = match (&files.build, larp_files) {
        (Some(build), _) => {
            report(Event::Preparing { part: Part::Build });
            if !sdl3.is_file() {
                return Err(SetupError::Incomplete {
                    part: Part::ControllerSupport,
                    missing: PathBuf::from(SDL3),
                });
            }
            let larp;
            let version = build.direct3d.as_deref();
            let before = start_folder(data_folder, files).unwrap_or_default();
            let kept = version.and_then(|version| fetch::unpacked(data_folder, DIRECT3D, version));
            let files12 = d3d12_files.as_deref().or(kept.as_deref());
            let d3d12 = version.map(|version| (version, files12, before.as_path()));
            (larp, mended) = prepare_build(data_folder, build, &sdl3, d3d12, cancel, any_on)?;
            let exe = larp.join(&build.executable);
            report(Event::Done { part: Part::Build });
            (larp, exe, build.root.clone(), build.executable.clone())
        }
        (None, Some(larp_files)) => {
            report(Event::Preparing { part: Part::Larp });
            let release = release_root(&larp_files)?;
            check_parts(&release)?;
            if !sdl3.is_file() {
                return Err(SetupError::Incomplete {
                    part: Part::ControllerSupport,
                    missing: PathBuf::from(SDL3),
                });
            }
            let folders = data_folder.join(SETUP).join(LARP_FOLDERS);
            let name = larp_name(
                files,
                files.larp.as_ref().ok_or_else(|| SetupError::Incomplete {
                    part: Part::Larp,
                    missing: PathBuf::from("larp"),
                })?,
            );
            let start = folders.join(&name);
            remove_copied_mods(data_folder, &start, &Path::new(BIN).join(LARP_EXE))?;
            if !any_on {
                // SixStar's junction goes first, so the release's own `mods` can come back in.
                remove_mods_junctions(&start).map_err(|source| on_disk(&start, source))?;
            }
            let larp = larp_folder(&folders, &name, &release, &sdl3, cancel)?;
            let exe = larp.join(BIN).join(LARP_EXE);
            report(Event::Done { part: Part::Larp });
            (larp, exe, release, Path::new(BIN).join(LARP_EXE))
        }
        (None, None) => unreachable!("an official start fetches larp's package"),
    };
    report(Event::Done {
        part: Part::ControllerSupport,
    });
    if d3d12_files.is_some() {
        report(Event::Done {
            part: Part::Direct3d,
        });
    }
    settle_mods(&tools, data_folder, &larp, &release, &executable, any_on)?;

    let game = data_folder.join(GAME);
    let saves = game.join(SAVES);
    let id = files.build.as_ref().map(builds::installed_saves_id);
    let key = crate::engine::saves::key(id.as_deref());
    let caches = game.join(CACHES).join(format!("{key}{OWN_CACHE}"));
    for folder in [&saves, &caches] {
        crate::engine::saves::prepare_folder(data_folder, folder)
            .map_err(|source| on_disk(folder, source))?;
    }
    Ok(Ready {
        larp_exe,
        larp,
        maker: files.maker,
        saves,
        caches,
        official: files.build.is_none(),
        set_aside: mended.set_aside,
        put_back: mended.put_back,
    })
}

/// Where a start of VIctory lies. That start makes the folder itself, a copy and no links, and
/// larp's mods are none of its own.
fn victorys_ready(
    data_folder: &Path,
    files: &Files,
    build: &builds::Installed,
) -> Result<Ready, SetupError> {
    let saves = data_folder.join(GAME).join(SAVES);
    crate::engine::saves::prepare_folder(data_folder, &saves)
        .map_err(|source| on_disk(&saves, source))?;
    let folders = Folders::of(data_folder, &build.id);
    Ok(Ready {
        larp_exe: folders.program.join(&build.executable),
        larp: folders.program,
        maker: files.maker,
        saves,
        caches: folders.cache,
        official: false,
        set_aside: BTreeSet::new(),
        put_back: BTreeSet::new(),
    })
}

/// Makes the folder a chosen build starts from, below `tools/.setup/makers/<key>/<version>`: hard
/// links or copies of the release's root with a copy of `SDL3.dll` beside the executable, no
/// symlink and no `mods` view. [`fill_prepared`] says what a start puts back in it and what stays;
/// while a mod is on, the release's own `mods` folders stay out of it.
/// The version's folder name is cut as the checksum digits are when the longest path would reach
/// 260.
fn prepare_build(
    data_folder: &Path,
    build: &builds::Installed,
    sdl3: &Path,
    direct3d: Option<(&str, Option<&Path>, &Path)>,
    cancel: &Cancel,
    any_on: bool,
) -> Result<(PathBuf, Mended), SetupError> {
    let executable = &build.executable;
    let no_program = || SetupError::Incomplete {
        part: Part::Build,
        missing: executable.clone(),
    };
    let parent = executable.parent().ok_or_else(no_program)?;
    if !executable
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return Err(no_program());
    }
    let beside = parent.join(SDL3);
    let mut entries =
        prepared_entries(&build.root, &beside).map_err(|source| on_disk(&build.root, source))?;
    if !entries
        .iter()
        .any(|(place, shape)| *shape == Shape::File && same_place(place, executable))
    {
        return Err(no_program());
    }
    let d3d12 = match direct3d.filter(|_| !build.root.join(parent).join("D3D12").is_dir()) {
        Some((version, files, before)) => {
            let folder = parent.join("D3D12");
            let mut hashes = Vec::new();
            for (from, name) in [D3D12_CORE, D3D12_LICENSE] {
                let place = folder.join(name);
                let source = files.map_or_else(|| before.join(&place), |files| files.join(from));
                if files.is_none() && !source.is_file() {
                    continue;
                }
                hashes.push(sha256_of(&source).map_err(|error| on_disk(&source, error))?);
                entries.insert(place, Shape::File);
            }
            if !hashes.is_empty() {
                entries.insert(folder, Shape::Dir);
            }
            Some((version.to_owned(), files.or(Some(before)), parent, hashes))
        }
        None => None,
    };
    let tools = data_folder.join(TOOLS);
    let maker = builds::maker_folder(&tools, build.source);
    let release = ReleaseFiles {
        root: &build.root,
        maker: &maker,
        executable,
        beside: &beside,
        sdl3,
        sdl3_sha256: crate::engine::saves::while_in_use(sdl3, || sha256_of(sdl3))
            .map_err(|source| on_disk(sdl3, source))?,
        d3d12,
    };
    let release_place = build.root.strip_prefix(&tools).unwrap_or(&build.root);
    let mark = mark_text(&build.sha256, &release, release_place, &entries);
    let makers = builds::prepared_folder(&tools, build.source);
    let longest = entries
        .keys()
        .map(|path| path.display().to_string().chars().count())
        .max()
        .unwrap_or(0)
        .max(PREPARED_MARK.len());
    let ready = makers.join(builds::prepared_name(&makers, &build.version, longest));
    remove_copied_mods(data_folder, &ready, executable)?;
    if !any_on {
        // SixStar's junction goes first, so the release's own `mods` can come back in.
        remove_mods_junctions(&ready).map_err(|source| on_disk(&ready, source))?;
    }
    let mended = fill_prepared(&ready, &release, &entries, &mark, cancel, any_on)?;
    Ok((ready, mended))
}

/// The release's files a prepared folder holds: its root, and `SDL3.dll` at its place beside the
/// program. The release lies in `maker` with the other versions of its build.
struct ReleaseFiles<'a> {
    root: &'a Path,
    maker: &'a Path,
    /// As the list spells it, whatever case the release has.
    executable: &'a Path,
    beside: &'a Path,
    sdl3: &'a Path,
    sdl3_sha256: Sha256,
    d3d12: Option<D3d12Files<'a>>,
}

type D3d12Files<'a> = (String, Option<&'a Path>, &'a Path, Vec<Sha256>);

/// What a prepared folder holds at a place: a file or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    File,
    Dir,
}

/// Every entry a prepared folder holds for a release: the entries below `root`, and the list's
/// `SDL3.dll` at `beside`, also where the release has one of its own.
fn prepared_entries(root: &Path, beside: &Path) -> io::Result<BTreeMap<PathBuf, Shape>> {
    fn walk(root: &Path, folder: &Path, found: &mut BTreeMap<PathBuf, Shape>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            let place = path
                .strip_prefix(root)
                .map_err(|_| io::Error::other("an entry lies outside the release"))?
                .to_owned();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                found.insert(place, Shape::Dir);
                walk(root, &path, found)?;
            } else {
                found.insert(place, Shape::File);
            }
        }
        Ok(())
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found)?;
    found.retain(|place, _| !same_place(place, beside));
    found.insert(beside.to_owned(), Shape::File);
    Ok(found)
}

/// Whether two places below one folder are the same to Windows, which ignores the case of names.
fn same_place(one: &Path, other: &Path) -> bool {
    one.components().count() == other.components().count()
        && one
            .components()
            .zip(other.components())
            .all(|(one, other)| same_name(one.as_os_str(), other.as_os_str()))
}

/// The mark of a prepared folder: the checksums of the build's archive and of `SDL3.dll` itself,
/// with Direct3D's version and its two files' checksums where the build has them, and the
/// release's place below `tools/`, then every place of the build's files and folders, where a
/// later start or removal looks for what SixStar placed. A damaged release installed anew has the
/// same checksum and lies at another place: the links into the damaged one no longer fit the mark.
fn mark_text(
    build_sha256: &Sha256,
    release: &ReleaseFiles<'_>,
    release_place: &Path,
    entries: &BTreeMap<PathBuf, Shape>,
) -> String {
    let mut second = release.sdl3_sha256.to_string();
    if let Some((version, _, _, hashes)) = &release.d3d12 {
        let _ = write!(second, " {version}");
        for hash in hashes {
            let _ = write!(second, " {hash}");
        }
    }
    let mut text = format!("{build_sha256}\n{second}\n{}\n", release_place.display());
    for (path, shape) in entries {
        let tag = match shape {
            Shape::File => 'f',
            Shape::Dir => 'd',
        };
        let place: Vec<String> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let _ = writeln!(text, "{tag} {}", place.join("/"));
    }
    text
}

/// What [`mark_text`] wrote, but the checksum of the build's archive.
struct Mark {
    copies: Vec<Sha256>,
    release: PathBuf,
    places: BTreeMap<PathBuf, Shape>,
}

/// The mark in `bytes`, when it names any place: `None` for one this launcher no longer writes.
fn read_mark(bytes: &[u8]) -> Option<Mark> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.split('\n').skip(1);
    let copies: Vec<Sha256> = lines
        .next()?
        .split(' ')
        .filter_map(|token| token.parse().ok())
        .collect();
    let release = PathBuf::from(lines.next()?);
    let mut places = BTreeMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (tag, place) = line.split_once(' ')?;
        let shape = match tag {
            "f" => Shape::File,
            "d" => Shape::Dir,
            _ => return None,
        };
        let mut path = PathBuf::new();
        for part in place.split('/') {
            // A drive's name would lead out of the folder as `..` does.
            if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':']) {
                return None;
            }
            path.push(part);
        }
        places.insert(path, shape);
    }
    (!places.is_empty()).then_some(Mark {
        copies,
        release,
        places,
    })
}

/// The place below `tools/` of the release a prepared folder was made from.
pub(crate) fn prepared_from(folder: &Path) -> Option<PathBuf> {
    let bytes = fs::read(folder.join(PREPARED_MARK)).ok()?;
    read_mark(&bytes).map(|mark| mark.release)
}

fn matches_shape(path: &Path, shape: Shape) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| match shape {
        Shape::File => metadata.is_file(),
        Shape::Dir => metadata.is_dir(),
    })
}

/// Tells the files SixStar placed in a build's prepared folder from what a person put there.
struct PlacedFiles {
    own: Own,
    /// The checksums of the copies SixStar placed there: `SDL3.dll` and the two Direct3D 12 files.
    copies: Vec<Sha256>,
}

impl PlacedFiles {
    /// Whether SixStar placed the file at `path`; never of a folder or a link.
    fn holds(&self, path: &Path, meta: &Metadata) -> bool {
        self.own.placed(path, meta)
            || meta.is_file() && sha256_of(path).is_ok_and(|sum| self.copies.contains(&sum))
    }

    /// Takes away what a mark names at `place` of `folder`, when SixStar placed it. A folder goes
    /// only when it is empty.
    fn take_back(&self, folder: &Path, place: &Path, shape: Shape) -> io::Result<()> {
        if !lies_in_real_folders(folder, place) {
            return Ok(());
        }
        let target = folder.join(place);
        match (shape, metadata_if_there(&target)?) {
            (Shape::Dir, Some(_)) => remove_empty(&target),
            (Shape::File, Some(meta)) if self.holds(&target, &meta) => {
                remove_file_if_there(&target)
            }
            (Shape::File, Some(_)) | (_, None) => Ok(()),
        }
    }
}

/// Whether every folder between `folder` and `place` below it is there and no link: what lies
/// behind a link a person put there is none of SixStar's.
fn lies_in_real_folders(folder: &Path, place: &Path) -> bool {
    place
        .ancestors()
        .skip(1)
        .filter(|above| !above.as_os_str().is_empty())
        .all(|above| matches_shape(&folder.join(above), Shape::Dir))
}

/// What lies at `path`, a link itself and not where it leads, or `None` when nothing does.
fn metadata_if_there(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        found => found.map(Some),
    }
}

/// Where what stands in the place of the program or of `SDL3.dll` goes, each at its old place: a
/// folder beside the prepared folder `ready`, made for the first of them.
struct Aside<'a> {
    ready: &'a Path,
    made: Option<PathBuf>,
    /// The folders that hold what this start took away.
    holding: BTreeSet<PathBuf>,
}

impl Aside<'_> {
    /// Takes away what stands at `place`: a file, a link itself or a whole folder. A file that an
    /// earlier start already moved to such a folder is not kept twice.
    fn take(&mut self, place: &Path) -> Result<(), SetupError> {
        let from = self.ready.join(place);
        if let Some(holding) = self.kept(place) {
            remove_file(&from)?;
            self.holding.insert(holding);
            return Ok(());
        }
        let folder = match self.made.take() {
            Some(folder) => folder,
            None => self.make()?,
        };
        self.made = Some(folder.clone());
        let target = folder.join(place);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| on_disk(parent, source))?;
        }
        rename_in_use(&from, &target).map_err(|source| on_disk(&from, source))?;
        self.holding.insert(folder);
        Ok(())
    }

    /// The folder of an earlier start that holds the file at `place`, byte for byte.
    fn kept(&self, place: &Path) -> Option<PathBuf> {
        let from = self.ready.join(place);
        if !matches_shape(&from, Shape::File) {
            return None;
        }
        let name = self.ready.file_name()?.to_str()?;
        fs::read_dir(self.ready.parent()?)
            .ok()?
            .flatten()
            .filter(|entry| fetch::name_before(&entry.file_name()) == Some(name))
            .map(|entry| entry.path())
            .find(|folder| {
                let kept = folder.join(place);
                matches_shape(folder, Shape::Dir)
                    && lies_in_real_folders(folder, place)
                    && matches_shape(&kept, Shape::File)
                    && same_bytes(&from, &kept).unwrap_or(false)
            })
    }

    fn make(&self) -> Result<PathBuf, SetupError> {
        let name = self.ready.file_name().unwrap_or_default();
        let mut number = 1_u32;
        loop {
            let folder = self.ready.with_file_name(fetch::kept_name(number, name));
            match fs::DirBuilder::new().create(&folder) {
                Ok(()) => return Ok(folder),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    number = number.saturating_add(1);
                }
                Err(source) => return Err(on_disk(&folder, source)),
            }
        }
    }
}

impl ReleaseFiles<'_> {
    fn d3d12_source(&self, place: &Path) -> Option<PathBuf> {
        let (_, files, parent, _) = self.d3d12.as_ref()?;
        let folder = parent.join("D3D12");
        let (from, _) = [D3D12_CORE, D3D12_LICENSE]
            .into_iter()
            .find(|(_, name)| folder.join(name) == place)?;
        let files = files.as_ref()?;
        let kept = files.join(place).is_file();
        Some(files.join(if kept { place } else { Path::new(from) }))
    }

    /// Whether every start needs the installed file at `place`: the program, the signed list's
    /// `SDL3.dll` and Microsoft's two Direct3D 12 files. Any other file is that person's.
    fn is_fixed(&self, place: &Path) -> bool {
        place == self.beside
            || same_place(place, self.executable)
            || self.d3d12_source(place).is_some()
    }

    /// Whether the file `target` is still the one that belongs at the [fixed](Self::is_fixed)
    /// `place`. A second name of the list's `SDL3.dll` is not.
    fn is_still(&self, place: &Path, target: &Path) -> io::Result<bool> {
        if let Some(source) = self.d3d12_source(place) {
            return same_bytes(target, &source);
        }
        if place == self.beside {
            return Ok(identity(target)? != identity(self.sdl3)? && same_bytes(target, self.sdl3)?);
        }
        let source = self.root.join(place);
        Ok(identity(target)? == identity(&source)? || same_bytes(target, &source)?)
    }

    /// As [`Self::is_still`], for what lies at `place` of the prepared folder `ready`, also behind
    /// a link in the place of a folder above it.
    fn has_still(&self, ready: &Path, place: &Path) -> Result<bool, SetupError> {
        let target = ready.join(place);
        if !matches_shape(&target, Shape::File) {
            return Ok(false);
        }
        crate::engine::saves::while_in_use(&target, || self.is_still(place, &target))
            .map_err(|source| on_disk(&target, source))
    }

    /// Puts the file that belongs at `place` to `target`, where nothing is. A build can write into
    /// its folder, and `SDL3.dll` is the signed list's: a second name of it would change the
    /// package and the official larp's folder too.
    fn put(&self, place: &Path, target: &Path) -> Result<(), SetupError> {
        if let Some(source) = self.d3d12_source(place) {
            copy(&source, target)
        } else if place == self.beside {
            copy(self.sdl3, target)
        } else {
            self::place(&self.root.join(place), target)
        }
    }
}

/// Whether two marks tell of the same release, whatever `SDL3.dll` and Direct3D files each names in
/// its second line.
fn same_release(one: &[u8], other: &[u8]) -> bool {
    fn lines(mark: &[u8]) -> impl Iterator<Item = &[u8]> {
        let lines = mark.split(|byte| *byte == b'\n').enumerate();
        lines.filter_map(|(at, line)| (at != 1).then_some(line))
    }
    lines(one).eq(lines(other))
}

/// What a start mended in a prepared folder.
#[derive(Default)]
struct Mended {
    /// The folders that hold what stood in the place of the program or of `SDL3.dll`.
    set_aside: BTreeSet<PathBuf>,
    /// The places of the files that were gone.
    put_back: BTreeSet<PathBuf>,
}

/// Makes `ready` hold `entries` from `release`, and gives what it mended since they were placed.
/// Every missing entry is put back. Another file in the place of a [fixed](ReleaseFiles::is_fixed)
/// one is moved to a folder beside `ready`. An entry takes the place of what SixStar placed for
/// another release, and what else a person put there stays, in the place of a release's file too.
/// The mark goes last, so a call cut off halfway is mended by the next one.
fn fill_prepared(
    ready: &Path,
    release: &ReleaseFiles<'_>,
    entries: &BTreeMap<PathBuf, Shape>,
    mark: &str,
    cancel: &Cancel,
    any_on: bool,
) -> Result<Mended, SetupError> {
    match metadata_if_there(ready).map_err(|source| on_disk(ready, source))? {
        None => fs::create_dir_all(ready).map_err(|source| on_disk(ready, source))?,
        Some(meta) if meta.is_dir() => {}
        Some(_) => return Err(on_disk(ready, io::ErrorKind::NotADirectory.into())),
    }
    let previous = fs::read(ready.join(PREPARED_MARK)).ok();
    let is_marked = previous.as_deref() == Some(mark.as_bytes());
    let is_filled = previous
        .as_deref()
        .is_some_and(|previous| same_release(previous, mark.as_bytes()));
    let previous = previous.as_deref().and_then(read_mark);
    // This looks at every file of the versions: a start that finds all as it was does without.
    let placed = LazyCell::new(|| PlacedFiles {
        own: Own::of_build(release.maker),
        copies: previous
            .iter()
            .flat_map(|previous| previous.copies.iter())
            .chain([&release.sdl3_sha256])
            .chain(release.d3d12.iter().flat_map(|(_, _, _, hashes)| hashes))
            .copied()
            .collect(),
    });
    let folder = release.executable.parent().unwrap_or_else(|| Path::new(""));
    let is_mod = |place: &Path| {
        starts_with_place(place, Path::new(MODS))
            || (!folder.as_os_str().is_empty() && starts_with_place(place, &folder.join(MODS)))
    };
    if let Some(previous) = &previous {
        for (place, shape) in previous.places.iter().rev() {
            if !entries.contains_key(place) || any_on && is_mod(place) {
                placed
                    .take_back(ready, place, *shape)
                    .map_err(|source| on_disk(&ready.join(place), source))?;
            }
        }
    }
    let mut aside = Aside {
        ready,
        made: None,
        holding: BTreeSet::new(),
    };
    if !(release.has_still(ready, release.executable)?
        && release.has_still(ready, release.beside)?)
    {
        // Nothing is written behind a link. What stands in the place of the program's folder makes
        // room for one of SixStar's, which gets below what the release holds there.
        let mut above: Vec<&Path> = folder.ancestors().collect();
        above.reverse();
        for place in above.into_iter().skip(1) {
            let target = ready.join(place);
            let there = metadata_if_there(&target).map_err(|source| on_disk(&target, source))?;
            if there.is_some_and(|meta| !meta.is_dir()) {
                aside.take(place)?;
            }
            fs::create_dir_all(&target).map_err(|source| on_disk(&target, source))?;
        }
    }
    let mut put_back = BTreeSet::new();
    // The list can spell a folder otherwise than the release: every folder is there before a file
    // goes into one.
    for wanted in [Shape::Dir, Shape::File] {
        for (place, _) in entries.iter().filter(|(_, shape)| **shape == wanted) {
            if cancel.is_cancelled() {
                return Err(SetupError::Cancelled);
            }
            if any_on && is_mod(place) {
                continue;
            }
            let is_fixed = wanted == Shape::File && release.is_fixed(place);
            if !lies_in_real_folders(ready, place) {
                continue;
            }
            let target = ready.join(place);
            let failed = |source| on_disk(&target, source);
            let there = metadata_if_there(&target).map_err(failed)?;
            if there.is_none() && is_filled && wanted == Shape::File && !is_mod(place) {
                put_back.insert(place.clone());
            }
            if let Some(meta) = there {
                let is_right = if is_fixed {
                    release.has_still(ready, place)?
                } else {
                    is_filled
                };
                if is_right {
                    continue;
                }
                if placed.holds(&target, &meta) {
                    remove_file(&target)?;
                } else if is_fixed {
                    aside.take(place)?;
                } else {
                    continue;
                }
            }
            match wanted {
                Shape::Dir => fs::create_dir_all(&target).map_err(failed)?,
                Shape::File => release.put(place, &target)?,
            }
        }
    }
    if !is_marked {
        write_mark(ready, mark)?;
    }
    Ok(Mended {
        set_aside: aside.holding,
        put_back,
    })
}

fn write_mark(ready: &Path, mark: &str) -> Result<(), SetupError> {
    let temp = ready.join(PREPARED_TEMP);
    let path = ready.join(PREPARED_MARK);
    remove_file(&temp)?;
    let write = || -> io::Result<()> {
        let mut file = File::create_new(&temp)?;
        file.write_all(mark.as_bytes())?;
        fetch::flush_file(&file, &temp)
    };
    write().map_err(|source| on_disk(&temp, source))?;
    rename_in_use(&temp, &path).map_err(|source| on_disk(&path, source))
}

/// Removes the junction at `path` itself: the reparse point goes by itself and nothing it leads
/// to is touched, then the empty folder it leaves behind.
fn remove_junction(path: &Path) -> Result<(), SetupError> {
    crate::engine::saves::while_in_use(path, || junction::delete(path))
        .map_err(|source| on_disk(path, source))?;
    // Deleting a junction's reparse point leaves an empty folder where the junction stood.
    match crate::engine::saves::while_in_use(path, || fs::remove_dir(path)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other.map_err(|source| on_disk(path, source)),
    }
}

/// Whether `path` is a junction SixStar made: one that leads to a folder named
/// `game\mods-windows`.
fn is_sixstar_junction(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink())
        && junction::get_target(path).is_ok_and(|target| ends_at_game_mods(&plain(&target)))
}

/// Removes the junctions SixStar made in the start folder `root`, each by itself, before anything
/// clears a start folder; nothing one leads to is touched.
///
/// # Errors
///
/// A junction another program holds open past the wait, or a folder that cannot be read.
pub(crate) fn remove_mods_junctions(root: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    if meta.is_symlink() || !meta.is_dir() {
        return Ok(());
    }
    let mut pending = vec![root.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_symlink() {
                if is_sixstar_junction(&path) {
                    crate::engine::saves::while_in_use(&path, || junction::delete(&path))?;
                    // Deleting a junction's reparse point leaves an empty folder; it goes too.
                    match crate::engine::saves::while_in_use(&path, || fs::remove_dir(&path)) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        other => other?,
                    }
                }
            } else if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

/// Brings the start folder's mods in line with the enabled mods: `game\mods-windows` holds the
/// mods that are on, a junction named `mods` beside the program leads to it, the release's own
/// `mods` folders lie outside the start folder while a mod is on and inside it as released when
/// none is, and a `mods` folder or junction of the person's is refused by its path while a mod is
/// on and left untouched otherwise.
fn settle_mods(
    tools: &Tools,
    data_folder: &Path,
    start: &Path,
    release: &Path,
    executable: &Path,
    any_on: bool,
) -> Result<(), SetupError> {
    let places = mods_places(executable);
    let own = own_mods(release, &places);
    if any_on {
        refuse_own_mods(release, &places, &own)?;
        refuse_added(release, executable)?;
        // Everything that can refuse the start does before the first file moves.
        refuse_start_mods(start, release, &places, &own, executable)?;
        mods::check_game(tools, release, executable)?;
        for place in &own {
            take_along(
                &start.join(place),
                &release.join(place),
                &data_folder.join(GAME).join(GAME_MODS),
                &data_folder.join(GAME),
            )?;
        }
        for place in &own {
            if matches_shape(&start.join(place), Shape::Dir) {
                same_as_release(&start.join(place), &release.join(place))?;
            }
        }
        mods::sync_game(tools, release, executable, true)?;
        // A file put into the release's own `mods` while the sync ran is refused too.
        refuse_added(release, executable)?;
        for place in &own {
            remove_release_mods(&start.join(place), &release.join(place))?;
        }
        make_junction(data_folder, start, &places, executable)?;
    } else {
        clear_junctions(start, &places, executable)?;
        mods::sync_game(tools, release, executable, false)?;
        restore_release_mods(start, release, &own)?;
    }
    Ok(())
}

/// Moves what the release's own mods wrote in their `mods` folder at `start` while no mod was on to
/// `into`, where they load from now, and a file whose place is taken there to the set-aside folder
/// of `game`. A code file and a link stay.
fn take_along(start: &Path, release: &Path, into: &Path, game: &Path) -> Result<(), SetupError> {
    // A file in the place of the folder below refuses the start by its path there.
    if !matches_shape(start, Shape::Dir)
        || fs::symlink_metadata(into).is_ok_and(|found| !found.is_dir())
    {
        return Ok(());
    }
    for entry in fs::read_dir(start).map_err(|source| on_disk(start, source))? {
        let entry = entry.map_err(|source| on_disk(start, source))?;
        let (from, name) = (entry.path(), entry.file_name());
        let (beside, target) = (release.join(&name), into.join(&name));
        if matches_shape(&from, Shape::Dir) {
            take_along(&from, &beside, &target, game)?;
            if !matches_shape(&beside, Shape::Dir) {
                remove_empty(&from).map_err(|source| on_disk(&from, source))?;
            }
            continue;
        }
        let is_code = is_code(&from);
        let is_released = matches_shape(&beside, Shape::File)
            && same_bytes(&from, &beside).map_err(|source| on_disk(&from, source))?;
        let is_taken = metadata_if_there(&target).map_err(|source| on_disk(&target, source))?;
        if is_code || is_released || !matches_shape(&from, Shape::File) {
            continue;
        }
        if is_taken.is_some() {
            mods::set_aside(game, &from)?;
            continue;
        }
        fs::create_dir_all(into).map_err(|source| on_disk(into, source))?;
        rename_in_use(&from, &target).map_err(|source| on_disk(&from, source))?;
    }
    Ok(())
}

fn is_code(path: &Path) -> bool {
    path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("dll") || ending.eq_ignore_ascii_case("asi")
    })
}

/// Refuses by its path what [`take_along`] moves nowhere: a code file that is not the release's
/// own, and a link.
fn refuse_code(start: &Path, release: &Path) -> Result<(), SetupError> {
    for entry in fs::read_dir(start).map_err(|source| on_disk(start, source))? {
        let entry = entry.map_err(|source| on_disk(start, source))?;
        let (path, beside) = (entry.path(), release.join(entry.file_name()));
        if matches_shape(&path, Shape::Dir) {
            refuse_code(&path, &beside)?;
        } else if !matches_shape(&path, Shape::File)
            || is_code(&path)
                && !(matches_shape(&beside, Shape::File)
                    && same_bytes(&path, &beside).map_err(|source| on_disk(&path, source))?)
        {
            return Err(mods::Error::Stray(path).into());
        }
    }
    Ok(())
}

/// Removes the folder that stands beside the program in the junction's place after the data folder
/// was copied by a program that copies what a junction leads to. It holds what `game\mods-windows`
/// does, byte for byte, and nothing else.
fn remove_copied_mods(
    data_folder: &Path,
    start: &Path,
    executable: &Path,
) -> Result<(), SetupError> {
    let copy = start.join(program_place(executable));
    let game = data_folder.join(GAME).join(GAME_MODS);
    // One rename takes the copy away whole: a cut or a held file leaves no part the game loads.
    let gone = data_folder.join(SETUP).join(COPIED_MODS);
    remove(&gone)?;
    if matches_shape(&copy, Shape::Dir)
        && matches_shape(&game, Shape::Dir)
        && same_as_release(&copy, &game).is_ok()
        && same_as_release(&game, &copy).is_ok()
    {
        rename_in_use(&copy, &gone).map_err(|source| on_disk(&copy, source))?;
        remove(&gone)?;
    }
    Ok(())
}

/// The places below a start folder or a release where a release brings its own `mods`: at its top
/// and beside its program, one place when the program lies at the top.
fn mods_places(executable: &Path) -> Vec<PathBuf> {
    let top = PathBuf::from(MODS);
    let beside = program_place(executable);
    if beside == top {
        vec![top]
    } else {
        vec![top, beside]
    }
}

/// The place of the junction beside the program `executable` lies at.
fn program_place(executable: &Path) -> PathBuf {
    executable
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(MODS)
}

/// Whether two names are the same to Windows, which ignores the case of letters.
fn folded_eq(one: &OsStr, other: &OsStr) -> bool {
    one == other
        || match (one.to_str(), other.to_str()) {
            (Some(one), Some(other)) => folded(one) == folded(other),
            _ => false,
        }
}

/// Whether `path` is `place` or lies below it, in the letters Windows compares names in.
fn starts_with_place(path: &Path, place: &Path) -> bool {
    let mut path = path.components();
    place.components().all(|part| {
        path.next()
            .is_some_and(|next| folded_eq(next.as_os_str(), part.as_os_str()))
    })
}

/// `path` without the `\\?\` prefix a canonical path carries, which a junction does not.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path.to_owned(),
    }
}

/// Whether `target`, a junction's target, is or ends in `game\mods-windows`.
fn ends_at_game_mods(target: &Path) -> bool {
    let parts: Vec<&OsStr> = target
        .components()
        .map(std::path::Component::as_os_str)
        .collect();
    parts.len() >= 2
        && folded_eq(parts[parts.len() - 2], OsStr::new(GAME))
        && folded_eq(parts[parts.len() - 1], OsStr::new(GAME_MODS))
}

/// Whether two paths name the same place, in the letters Windows compares names in.
fn same_path(one: &Path, other: &Path) -> bool {
    let (one, other) = (plain(one), plain(other));
    let mut one = one.components();
    let mut other = other.components();
    loop {
        match (one.next(), other.next()) {
            (None, None) => return true,
            (Some(one), Some(other)) if folded_eq(one.as_os_str(), other.as_os_str()) => {}
            _ => return false,
        }
    }
}

/// The `files` folder of the version `release` lies in and the place of `release` inside it.
fn version_files(release: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Some(version) = release
        .parent()
        .filter(|parent| fetch::record::read(parent).is_some())
    {
        return Some((version.to_owned(), PathBuf::new()));
    }
    let files = release.parent()?;
    let version = files.parent()?;
    fetch::record::read(version)?;
    let inside = release.strip_prefix(files).ok()?.to_owned();
    Some((version.to_owned(), inside))
}

/// The files the version `release` lies in holds, by their places below `release`; `None` without
/// a record this launcher reads.
fn release_files(release: &Path) -> Option<Vec<PathBuf>> {
    let (version, inside) = version_files(release)?;
    let files = fetch::record::files_of(&version)?;
    Some(
        files
            .into_iter()
            .filter_map(|file| file.strip_prefix(&inside).ok().map(Path::to_path_buf))
            .collect(),
    )
}

/// The places of `places` where `release` brings its own `mods`: a real folder there whose files
/// the version's record names, or one with no record to tell by.
fn own_mods(release: &Path, places: &[PathBuf]) -> Vec<PathBuf> {
    let packed = release_files(release);
    let mut own = Vec::new();
    for place in places {
        let Ok(meta) = fs::symlink_metadata(release.join(place)) else {
            continue;
        };
        if meta.is_symlink() || !meta.is_dir() {
            continue;
        }
        let named = packed
            .as_ref()
            .is_none_or(|files| files.iter().any(|file| starts_with_place(file, place)));
        // One that holds nothing is in nobody's way.
        let empty =
            fs::read_dir(release.join(place)).is_ok_and(|mut entries| entries.next().is_none());
        if named || empty {
            own.push(place.clone());
        }
    }
    own
}

/// Refuses a `mods` folder or junction of the person's in the release's version folder by its
/// path, while a mod is on.
fn refuse_own_mods(release: &Path, places: &[PathBuf], own: &[PathBuf]) -> Result<(), mods::Error> {
    for place in places {
        let path = release.join(place);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(mods::Error::File(source)),
            Ok(meta) if meta.is_symlink() || !meta.is_dir() || !own.contains(place) => {
                return Err(mods::Error::OwnFolder(path));
            }
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Refuses by its path a file the person put into the release's own `mods` folder, while a mod is
/// on.
fn refuse_added(release: &Path, executable: &Path) -> Result<(), SetupError> {
    let folders = mods_places(executable);
    match fetch::added(release, folders).map_err(mods::Error::File)? {
        Some(added) => Err(mods::Error::Stray(added).into()),
        None => Ok(()),
    }
}

/// Refuses a `mods` folder, junction or file of the person's in the start folder `start`, and a
/// file put into the release's own `mods` there, by its path, while a mod is on; changes nothing.
fn refuse_start_mods(
    start: &Path,
    release: &Path,
    places: &[PathBuf],
    own: &[PathBuf],
    executable: &Path,
) -> Result<(), SetupError> {
    let program = program_place(executable);
    for place in places {
        let path = start.join(place);
        let meta = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(source) => return Err(on_disk(&path, source)),
            Ok(meta) => meta,
        };
        if meta.is_symlink() {
            if junction::get_target(&path).is_ok_and(|target| ends_at_game_mods(&plain(&target))) {
                continue;
            }
            return Err(mods::Error::OwnFolder(path).into());
        }
        if !meta.is_dir() {
            return Err(mods::Error::OwnFolder(path).into());
        }
        if own.contains(place) {
            refuse_code(&path, &release.join(place))?;
            continue;
        }
        // An empty folder at the junction's place is what a cut start left: it is removed.
        if place == &program
            && fs::read_dir(&path)
                .map_err(|source| on_disk(&path, source))?
                .next()
                .is_none()
        {
            continue;
        }
        return Err(mods::Error::OwnFolder(path).into());
    }
    Ok(())
}

/// Checks that every entry of `start` is the release's own at `release`, by its place, kind and
/// bytes; anything else is refused by its path.
fn same_as_release(start: &Path, release: &Path) -> Result<(), mods::Error> {
    let entries = fs::read_dir(start).map_err(mods::Error::File)?;
    for entry in entries {
        let entry = entry.map_err(mods::Error::File)?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(mods::Error::File)?;
        if meta.is_symlink() {
            return Err(mods::Error::Stray(path));
        }
        let Some(beside) = find_named(release, &entry.file_name())? else {
            return Err(mods::Error::Stray(path));
        };
        let beside_meta = fs::symlink_metadata(&beside).map_err(mods::Error::File)?;
        if beside_meta.is_symlink() {
            return Err(mods::Error::Stray(path));
        }
        if meta.is_dir() && beside_meta.is_dir() {
            same_as_release(&path, &beside)?;
        } else if !(meta.is_file()
            && beside_meta.is_file()
            && same_bytes(&path, &beside).map_err(mods::Error::File)?)
        {
            return Err(mods::Error::Stray(path));
        }
    }
    Ok(())
}

/// The entry of `folder` whose name is `name` in the letters Windows compares names in.
fn find_named(folder: &Path, name: &OsStr) -> Result<Option<PathBuf>, mods::Error> {
    for entry in fs::read_dir(folder).map_err(mods::Error::File)? {
        let entry = entry.map_err(mods::Error::File)?;
        if folded_eq(&entry.file_name(), name) {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

/// Removes from the start folder the release's own `mods` at `start`, the same files as at
/// `release`; what else is there stays.
fn remove_release_mods(start: &Path, release: &Path) -> Result<(), SetupError> {
    let meta = match fs::symlink_metadata(start) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => return Err(on_disk(start, source)),
        Ok(meta) => meta,
    };
    if meta.is_symlink() || !meta.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(start).map_err(|source| on_disk(start, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| on_disk(start, source))?;
        let path = entry.path();
        let Some(beside) = find_named(release, &entry.file_name()).map_err(SetupError::Mods)?
        else {
            continue;
        };
        let (Ok(meta), Ok(beside_meta)) =
            (fs::symlink_metadata(&path), fs::symlink_metadata(&beside))
        else {
            continue;
        };
        if meta.is_symlink() || beside_meta.is_symlink() {
            continue;
        }
        if meta.is_dir() && beside_meta.is_dir() {
            remove_release_mods(&path, &beside)?;
            remove_empty(&path).map_err(|source| on_disk(&path, source))?;
        } else if meta.is_file()
            && beside_meta.is_file()
            && same_bytes(&path, &beside).unwrap_or(false)
        {
            remove_file(&path)?;
        }
    }
    remove_empty(start).map_err(|source| on_disk(start, source))?;
    Ok(())
}

/// Puts the junction named `mods` beside the program of the start folder `start`, leading to
/// `game\mods-windows` in `data_folder`. A junction of SixStar's that leads elsewhere is pointed at
/// the present data folder; the empty folder of a cut start is removed first.
fn make_junction(
    data_folder: &Path,
    start: &Path,
    places: &[PathBuf],
    executable: &Path,
) -> Result<(), SetupError> {
    let program = program_place(executable);
    let target = data_folder.join(GAME).join(GAME_MODS);
    for place in places {
        if place == &program {
            continue;
        }
        let path = start.join(place);
        if is_sixstar_junction(&path) {
            remove_junction(&path)?;
        }
    }
    let link = start.join(&program);
    match fs::symlink_metadata(&link) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(source) => return Err(on_disk(&link, source)),
        Ok(meta) if meta.is_symlink() => match junction::get_target(&link) {
            Ok(current) if same_path(&current, &target) => return Ok(()),
            Ok(current) if ends_at_game_mods(&plain(&current)) => remove_junction(&link)?,
            Ok(_) | Err(_) => return Err(mods::Error::OwnFolder(link).into()),
        },
        Ok(meta) if meta.is_dir() => {
            remove_empty(&link).map_err(|source| on_disk(&link, source))?;
        }
        Ok(_) => return Err(mods::Error::OwnFolder(link).into()),
    }
    junction::create(&target, &link).map_err(|source| on_disk(&link, source))
}

/// Removes SixStar's junctions from the start folder's mods places and the empty folder of a cut
/// start; what is the person's stays as it is.
fn clear_junctions(start: &Path, places: &[PathBuf], executable: &Path) -> Result<(), SetupError> {
    let program = program_place(executable);
    for place in places {
        let path = start.join(place);
        let meta = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(source) => return Err(on_disk(&path, source)),
            Ok(meta) => meta,
        };
        if meta.is_symlink() {
            if is_sixstar_junction(&path) {
                remove_junction(&path)?;
            }
            continue;
        }
        if place == &program && meta.is_dir() {
            remove_empty(&path).map_err(|source| on_disk(&path, source))?;
        }
    }
    Ok(())
}

/// Puts the release's own `mods` back into the start folder `start` from `release`, as the release
/// brings them; what is already there, and what is the person's, stays.
fn restore_release_mods(start: &Path, release: &Path, own: &[PathBuf]) -> Result<(), SetupError> {
    for place in own {
        if !lies_in_real_folders(start, place) {
            continue;
        }
        let target = start.join(place);
        match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_symlink() || !meta.is_dir() => continue,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(&target).map_err(|source| on_disk(&target, source))?;
            }
            Err(source) => return Err(on_disk(&target, source)),
        }
        copy_missing(&release.join(place), &target)?;
    }
    Ok(())
}

/// Places below `into` every file of `from` that is missing there, and makes the folders; what is
/// there stays, also a link of the person's.
fn copy_missing(from: &Path, into: &Path) -> Result<(), SetupError> {
    for entry in fs::read_dir(from).map_err(|source| on_disk(from, source))? {
        let entry = entry.map_err(|source| on_disk(from, source))?;
        let source = entry.path();
        let meta = fs::symlink_metadata(&source).map_err(|error| on_disk(&source, error))?;
        if meta.is_symlink() {
            continue;
        }
        let target = into.join(entry.file_name());
        if meta.is_dir() {
            match fs::symlink_metadata(&target) {
                Ok(meta) if !meta.is_symlink() && meta.is_dir() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir_all(&target).map_err(|source| on_disk(&target, source))?;
                }
                Err(source) => return Err(on_disk(&target, source)),
            }
            copy_missing(&source, &target)?;
        } else if fs::symlink_metadata(&target)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            place(&source, &target)?;
        }
    }
    Ok(())
}

/// Deletes from the prepared folder of a build whose versions lie in `maker` what SixStar placed at
/// the places its mark names, the copy of the run log that the end of a game puts there and the
/// half of a file a kill left, then the mark, and the folder itself when nothing else is left. What
/// a person put there stays, in the place of a release's file and behind a link too. A folder
/// without a mark this launcher reads goes only when it is empty. SixStar's junction goes first,
/// by itself.
pub(crate) fn clear_prepared_folder(folder: &Path, maker: &Path) -> io::Result<()> {
    remove_mods_junctions(folder)?;
    let path = folder.join(PREPARED_MARK);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return remove_empty(folder),
        Err(source) => return Err(source),
    };
    let Some(mark) = read_mark(&bytes) else {
        return Ok(());
    };
    let logs = Path::new(LARP_LOGS);
    let mut by_name = BTreeSet::from([logs.join(LARP_LOG), PathBuf::from(PREPARED_TEMP)]);
    by_name.extend(
        mark.places
            .keys()
            .map(|place| place.with_file_name(HALF_COPY)),
    );
    for place in &by_name {
        let target = folder.join(place);
        if lies_in_real_folders(folder, place) && matches_shape(&target, Shape::File) {
            remove_file_if_there(&target)?;
        }
    }
    let placed = PlacedFiles {
        own: Own::of_build(maker),
        copies: mark.copies.clone(),
    };
    for (place, shape) in mark.places.iter().rev() {
        placed.take_back(folder, place, *shape)?;
    }
    remove_empty(&folder.join(logs))?;
    remove_file_if_there(&path)?;
    remove_empty(folder)
}

/// Whether one of the prepared folders in `folder` that were moved aside still holds files which
/// only the build's versions prove.
pub(crate) fn is_half_cleared(folder: &Path) -> bool {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry.file_name().to_string_lossy().starts_with(KEEPING)
                && prepared_from(&entry.path()).is_some()
        })
}

/// Moves the prepared folders of a build whose versions lie in `maker` aside, and gives where each
/// came from and went. One that another program keeps open stays where it is, and the error says
/// why.
pub(crate) fn stash_prepared(
    folder: &Path,
    maker: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>, SetupError> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(on_disk(folder, source)),
    };
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| on_disk(folder, source))?;
        let name = entry.file_name();
        let path = entry.path();
        let text = name.to_string_lossy();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if text.starts_with('.') {
            // A folder an earlier call could not put back can hold something of a person's.
            if text.starts_with(KEEPING)
                && let Err(_leftover) = clear_prepared_folder(&path, maker)
            {}
            continue;
        }
        let mut aside = folder.join(format!("{KEEPING}{text}"));
        let mut number = 2_u32;
        while fs::symlink_metadata(&aside).is_ok() {
            aside = folder.join(format!("{KEEPING}{text}-{number}"));
            number = number.saturating_add(1);
        }
        if let Err(source) = rename_in_use(&path, &aside) {
            restore_prepared(&moved);
            return Err(on_disk(&path, source));
        }
        moved.push((path, aside));
    }
    Ok(moved)
}

/// Puts back what [`stash_prepared`] moved, as best it can.
pub(crate) fn restore_prepared(moved: &[(PathBuf, PathBuf)]) {
    for (from, aside) in moved.iter().rev() {
        if let Err(_back) = rename_in_use(aside, from) {}
    }
}

/// Deletes the folders [`stash_prepared`] moved: the build's own entries go, and a folder that
/// holds something of a person's stays under its own name. A leftover goes with the next call, which
/// needs the versions in `maker` to know it by: gives whether there is none.
pub(crate) fn drop_prepared(moved: Vec<(PathBuf, PathBuf)>, maker: &Path) -> bool {
    let mut is_clear = true;
    for (from, aside) in moved {
        if clear_prepared_folder(&aside, maker).is_err() {
            is_clear = false;
            continue;
        }
        if fs::symlink_metadata(&aside).is_ok()
            && fs::symlink_metadata(&from).is_err()
            && let Err(_back) = rename_in_use(&aside, &from)
        {}
    }
    is_clear
}

fn missing<'a>(data_folder: &'a Path, files: &'a Files) -> impl Iterator<Item = &'a Package> {
    downloads(files)
        .into_iter()
        .map(|(_, package)| package)
        .filter(|package| !fetch::is_complete(data_folder, package))
}

/// The packages a start with `files` fetches, in the order of the work. A chosen build leaves
/// larp's official release out.
pub(crate) fn downloads(files: &Files) -> Vec<(Part, &Package)> {
    let larp = match (&files.build, &files.larp) {
        (None, Some(larp)) => Some((Part::Larp, larp)),
        _ => None,
    };
    let direct3d = files.direct3d.as_ref().map(|p| (Part::Direct3d, p));
    larp.into_iter()
        .chain([(Part::ControllerSupport, &files.sdl3)])
        .chain(direct3d)
        .collect()
}

fn first(component: &Component) -> Result<&list::File, FilesError> {
    component.files.first().ok_or_else(|| FilesError::NoFile {
        version: component.version.clone(),
    })
}

/// An archive of the list as [`fetch`] takes it.
fn package(
    name: &str,
    version: &str,
    file: &list::File,
    part: SourcePart,
    sources: &Sources,
) -> Result<Package, FilesError> {
    let kind = match file.kind {
        list::Kind::Zip => fetch::Kind::Zip,
        list::Kind::Tar => fetch::Kind::Tar,
        list::Kind::TarGz => fetch::Kind::TarGz,
        list::Kind::TarXz => fetch::Kind::TarXz,
        list::Kind::TarZst => fetch::Kind::TarZst,
        list::Kind::Plain => {
            return Err(FilesError::NotArchive {
                name: name.to_owned(),
                version: version.to_owned(),
            });
        }
    };
    Ok(Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: addresses(file, part, sources),
        size: file.size,
        sha256: Sha256::from(file.sha256),
        kind,
        unpacked_size: file.size.saturating_mul(UNPACKED_PER_DOWNLOADED),
    })
}

/// The person's addresses for `part`, in order, before the list's own.
fn addresses(file: &list::File, part: SourcePart, sources: &Sources) -> Vec<String> {
    let mut addresses: Vec<String> = sources.valid_addresses(part).map(str::to_owned).collect();
    addresses.extend(file.addresses.iter().cloned());
    addresses
}

/// The folder of the release that holds `bin\larp.exe`: the files themselves, or the one folder
/// in them.
fn release_root(files: &Path) -> Result<PathBuf, SetupError> {
    let inside = |folder: &Path| folder.join(BIN).join(LARP_EXE).is_file();
    if inside(files) {
        return Ok(files.to_owned());
    }
    let mut found = fs::read_dir(files)
        .map_err(|source| on_disk(files, source))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| inside(path));
    match (found.next(), found.next()) {
        (Some(root), None) => Ok(root),
        _ => Err(SetupError::Incomplete {
            part: Part::Larp,
            missing: Path::new(BIN).join(LARP_EXE),
        }),
    }
}

fn is_there(path: &Path, folder: bool) -> bool {
    if folder {
        path.is_dir()
    } else {
        path.is_file()
    }
}

/// Whether every part of larp's complete package is below `larp`.
fn has_every_part(larp: &Path) -> bool {
    check_parts(larp).is_ok()
}

/// Names the first part of larp's complete package that is not below `larp`.
fn check_parts(larp: &Path) -> Result<(), SetupError> {
    match PACKAGE
        .into_iter()
        .find(|(path, folder)| !is_there(&larp.join(path), *folder))
    {
        Some((missing, _)) => Err(SetupError::Incomplete {
            part: Part::Larp,
            missing: PathBuf::from(missing),
        }),
        None => Ok(()),
    }
}

/// What [`fetch`]'s record of a version says of each entry of the package, as far as a prepared
/// folder is held against it.
#[derive(Deserialize)]
struct Record {
    entries: Vec<(OsString, Placed)>,
}

#[derive(Deserialize)]
enum Placed {
    Folder,
    File {
        size: u64,
        sha256: Sha256,
    },
    /// larp's Windows packages hold none, and a prepared folder never does.
    Link(IgnoredAny),
}

/// What the larp folder made of `files` holds, by its place below that folder; `None` while the
/// data folder does not hold these very packages whole.
fn expected_files(data_folder: &Path, files: &Files) -> Option<BTreeMap<PathBuf, Placed>> {
    let larp = placed_entries(data_folder, files.larp.as_ref()?)?;
    let sdl3 = placed_entries(data_folder, &files.sdl3)?
        .remove(Path::new(SDL3))
        .filter(|entry| matches!(entry, Placed::File { .. }))?;
    let larp_exe = Path::new(BIN).join(LARP_EXE);
    // The release's root, as `release_root` finds it.
    let root = if larp.contains_key(&larp_exe) {
        PathBuf::new()
    } else {
        let mut roots = larp.keys().filter_map(|path| {
            let root = path.parent()?.parent()?;
            (path.ends_with(&larp_exe) && root.components().count() == 1).then_some(root)
        });
        match (roots.next(), roots.next()) {
            (Some(root), None) => root.to_owned(),
            _ => return None,
        }
    };
    let mut expected: BTreeMap<PathBuf, Placed> = larp
        .into_iter()
        .filter_map(|(path, entry)| Some((path.strip_prefix(&root).ok()?.to_owned(), entry)))
        .collect();
    expected.insert(Path::new(BIN).join(SDL3), sdl3);
    Some(expected)
}

/// The entries of the package's record, when the data folder holds this very package whole.
fn placed_entries(data_folder: &Path, package: &Package) -> Option<BTreeMap<PathBuf, Placed>> {
    if !fetch::is_complete(data_folder, package) {
        return None;
    }
    let record = data_folder
        .join(TOOLS)
        .join(&package.name)
        .join(&package.version)
        .join(RECORD);
    let record: Record = serde_json::from_reader(BufReader::new(File::open(record).ok()?)).ok()?;
    Some(
        record
            .entries
            .into_iter()
            .map(|(path, entry)| (PathBuf::from(path), entry))
            .collect(),
    )
}

/// Whether `larp` holds each of `expected` unchanged, and its `bin\` nothing else. Looks at every
/// name before it reads a file.
fn holds_only(
    larp: &Path,
    expected: &BTreeMap<PathBuf, Placed>,
    data_folder: &Path,
) -> io::Result<bool> {
    if !fs::symlink_metadata(larp)?.is_dir() {
        return Ok(false);
    }
    for (path, entry) in expected {
        let metadata = fs::symlink_metadata(larp.join(path))?;
        let same = match entry {
            Placed::Folder => metadata.is_dir(),
            Placed::File { size, .. } => metadata.is_file() && metadata.len() == *size,
            Placed::Link(_) => false,
        };
        if !same {
            return Ok(false);
        }
    }
    if !adds_nothing(larp, Path::new(BIN), expected, data_folder)? {
        return Ok(false);
    }
    for (path, entry) in expected {
        if let Placed::File { sha256, .. } = entry
            && sha256_of(&larp.join(path))? != *sha256
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether everything in `folder` of `larp` is among `expected`, or a folder that leads there,
/// leaving out SixStar's junction at `bin\mods` and the empty folder of a cut start, and nothing
/// else.
fn adds_nothing(
    larp: &Path,
    folder: &Path,
    expected: &BTreeMap<PathBuf, Placed>,
    data_folder: &Path,
) -> io::Result<bool> {
    let whole = larp.join(folder);
    if !fs::symlink_metadata(&whole)?.is_dir() {
        return Ok(false);
    }
    for entry in fs::read_dir(&whole)? {
        let entry = entry?;
        let path = folder.join(entry.file_name());
        let known = if folder == Path::new(BIN) && folded_eq(&entry.file_name(), OsStr::new(MODS)) {
            is_mods_junction_or_empty(&larp.join(&path), data_folder)?
        } else if entry.file_type()?.is_dir() {
            expected.keys().any(|below| below.starts_with(&path))
                && adds_nothing(larp, &path, expected, data_folder)?
        } else {
            expected.contains_key(&path)
        };
        if !known {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether what lies at `path`, the place of the junction beside larp's program, is SixStar's
/// junction leading to a `game\mods-windows`, or the empty folder a cut start left.
fn is_mods_junction_or_empty(path: &Path, data_folder: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        return Ok(junction::get_target(path).is_ok_and(|target| {
            let target = plain(&target);
            ends_at_game_mods(&target)
                || same_path(&target, &data_folder.join(GAME).join(GAME_MODS))
        }));
    }
    if meta.is_dir() {
        return Ok(fs::read_dir(path)?.next().is_none());
    }
    Ok(false)
}

fn sha256_of(path: &Path) -> io::Result<Sha256> {
    let mut file = File::open(path)?;
    let mut sum = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; BLOCK];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => sum.update(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let mut bytes = [0; 32];
    bytes.copy_from_slice(sum.finish().as_ref());
    Ok(Sha256::from(bytes))
}

/// Makes the larp folder below `folders` for this larp and this `SDL3.dll`, when it is not whole
/// there yet. It is built whole beside its place first, and where a folder of this name lost a
/// part, only what is missing goes into it; another larp's folder is never touched.
fn larp_folder(
    folders: &Path,
    name: &str,
    release: &Path,
    sdl3: &Path,
    cancel: &Cancel,
) -> Result<PathBuf, SetupError> {
    let ready = folders.join(name);
    if has_every_part(&ready) && ready.join(BIN).join(SDL3).is_file() {
        return Ok(ready);
    }
    fs::create_dir_all(folders).map_err(|source| on_disk(folders, source))?;
    let work = folders.join(format!(".{name}.work"));
    remove(&work)?;
    place_all(release, &work, cancel)?;
    let beside = work.join(BIN).join(SDL3);
    remove_file(&beside)?;
    place(sdl3, &beside)?;
    if cancel.is_cancelled() {
        return Err(SetupError::Cancelled);
    }
    fill(&work, &ready)?;
    remove(&work)?;
    // Something of the person's can stand where a part belongs.
    check_parts(&ready)?;
    if !ready.join(BIN).join(SDL3).is_file() {
        return Err(SetupError::Incomplete {
            part: Part::ControllerSupport,
            missing: PathBuf::from(SDL3),
        });
    }
    Ok(ready)
}

/// Moves into `ready` what it lacks of `work`, each file or whole folder with one rename. What is
/// there stays: larp writes into this folder, and a person can put a mod or a library there.
fn fill(work: &Path, ready: &Path) -> Result<(), SetupError> {
    let there = match fs::symlink_metadata(ready) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return rename_in_use(work, ready).map_err(|source| on_disk(ready, source));
        }
        there => there.map_err(|source| on_disk(ready, source))?,
    };
    if there.is_dir() && work.is_dir() {
        for entry in fs::read_dir(work).map_err(|source| on_disk(work, source))? {
            let entry = entry.map_err(|source| on_disk(work, source))?;
            fill(&entry.path(), &ready.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Puts every file of `from` into `into`, keeping the folders.
fn place_all(from: &Path, into: &Path, cancel: &Cancel) -> Result<(), SetupError> {
    fs::create_dir_all(into).map_err(|source| on_disk(into, source))?;
    for entry in fs::read_dir(from).map_err(|source| on_disk(from, source))? {
        if cancel.is_cancelled() {
            return Err(SetupError::Cancelled);
        }
        let entry = entry.map_err(|source| on_disk(from, source))?;
        let source = entry.path();
        let target = into.join(entry.file_name());
        let metadata = fs::metadata(&source).map_err(|error| on_disk(&source, error))?;
        if metadata.is_dir() {
            place_all(&source, &target, cancel)?;
        } else {
            place(&source, &target)?;
        }
    }
    Ok(())
}

/// A hard link to `source` at `target`, which needs no administrator rights, or a copy where the
/// drive makes none.
fn place(source: &Path, target: &Path) -> Result<(), SetupError> {
    match crate::engine::saves::while_in_use(source, || fs::hard_link(source, target)) {
        Ok(()) => Ok(()),
        Err(_) => copy(source, target),
    }
}

/// A copy of `source` at `target`, where no file is yet. Its bytes are on the disk before it has its
/// name, so a kill or a power cut leaves no half under that name.
fn copy(source: &Path, target: &Path) -> Result<(), SetupError> {
    let half = target.with_file_name(HALF_COPY);
    remove_file(&half)?;
    let write = || -> io::Result<()> {
        let mut from = crate::engine::saves::while_in_use(source, || File::open(source))?;
        let mut file = File::create_new(&half)?;
        io::copy(&mut from, &mut file)?;
        fetch::flush_file(&file, &half)
    };
    write().map_err(|error| on_disk(target, error))?;
    rename_in_use(&half, target).map_err(|error| on_disk(target, error))
}

/// The parts that fetch brings, with what a call reports of them.
struct Fetcher<'a> {
    conduct: &'a fetch::Conduct,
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
        let had = still_needed(self.data_folder, package);
        let report = &mut *self.report;
        let received = &mut self.received;
        let result = fetch::fetch_with(
            self.conduct,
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

fn remove(folder: &Path) -> Result<(), SetupError> {
    match remove_tree(folder) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => Err(on_disk(folder, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result<(), SetupError> {
    remove_file_if_there(path).map_err(|source| on_disk(path, source))
}

fn remove_file_raw(path: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(path, || fs::remove_file(path))
}

fn remove_file_if_there(path: &Path) -> io::Result<()> {
    match remove_file_raw(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Removes the folder unless it is gone or something is in it. A link to a folder stays: Windows
/// would remove it whatever lies behind it.
fn remove_empty(folder: &Path) -> io::Result<()> {
    if !matches_shape(folder, Shape::Dir) {
        return Ok(());
    }
    match crate::engine::saves::while_in_use(folder, || fs::remove_dir(folder)) {
        Err(error)
            if !matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Err(error)
        }
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_tree(path: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(path, || fs::remove_dir_all(path))
}

fn rename_in_use(from: &Path, to: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(from, || fs::rename(from, to))
}

fn on_disk(path: &Path, source: io::Error) -> SetupError {
    if crate::engine::saves::is_in_use(path, &source) {
        return SetupError::InUse {
            path: path.to_owned(),
        };
    }
    let path = path.to_owned();
    match source.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => SetupError::DiskFull { path },
        _ => SetupError::File { path, source },
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/setup/windows.rs"]
mod tests;
