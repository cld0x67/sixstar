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
//! - `game/data/` the shared saves and settings; `game/cache/larp/` the
//!   shader caches of the official larp.
//!
//! Untested on Windows: the package's layout is the one larp's three Windows FULL archives of
//! v1.3.1 hold.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use aws_lc_rs::digest;
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::engine::builds;
use crate::engine::fetch::{self, Cancel, Existing, FetchError, Package, Progress, Sha256, Step};
use crate::engine::hardware::Card;
use crate::engine::launch::lock::GameLock;
use crate::engine::list::{self, CardMaker, Component, List, System};
use crate::engine::state::{DataFolder, Settings, SourcePart, Sources};
use crate::engine::update::{Before, Updates, Use};

const GAME: &str = "game";
const TOOLS: &str = "tools";
/// What [`fetch`] writes beside the files of a complete version.
const RECORD: &str = "record.json";
const SETUP: &str = "tools/.setup";
const LARP_FOLDERS: &str = "larp";
/// The file a prepared build's folder holds with the versions of the files placed in it.
const PREPARED_MARK: &str = ".sixstar-prepared";
/// The digits of a package's SHA-256 in the larp folder's name. All 64 of both would take larp's
/// longest file past the 260 characters of a Windows path below any person's own folder.
const CHECKSUM_DIGITS: usize = 16;
const BLOCK: usize = 128 * 1024;
const SAVES: &str = "data";
const CACHES: &str = "cache";
const BIN: &str = "bin";
const LARP_EXE: &str = "larp.exe";
const SDL3: &str = "SDL3.dll";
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
    pub larp: Package,
    /// The installed build from its maker's release that starts in place of larp's official
    /// release, which is then neither fetched nor started; `None` starts larp's own.
    pub build: Option<builds::Installed>,
    /// The card maker the list names the larp release for.
    pub maker: CardMaker,
    /// `SDL3.dll`, through which larp reads controllers other than Xbox ones.
    pub sdl3: Package,
}

/// One row of the list the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Larp,
    /// The build from its maker's release that starts in larp's place.
    Build,
    ControllerSupport,
}

/// The part's name in the log and the terminal; the window has its own words.
impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Larp => "larp",
            Self::Build => "the chosen build",
            Self::ControllerSupport => "SDL3.dll",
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
    /// The bytes still to download for it.
    pub download: u64,
}

/// Where everything lies after a setup, for the start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// The larp folder the game starts in, which holds `bin\larp.exe` for the official package or
    /// the build's executable at the place the list names.
    pub larp: PathBuf,
    pub larp_exe: PathBuf,
    /// The card maker the larp release is for.
    pub maker: CardMaker,
    /// larp's `LARP_DATA_DIR`: the saves and the game's settings.
    pub saves: PathBuf,
    /// larp's `LARP_CACHE_DIR`: the shader caches.
    pub caches: PathBuf,
    /// Whether the official package starts: its crash reports and its administrator steps belong
    /// to it alone.
    pub official: bool,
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
    #[error("the build {name} chosen to start is not for this computer's graphics card")]
    BuildNotForCard { name: String, cards: OtherCards },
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
    #[error("cannot get {part} {version}: {source}")]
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
    #[error("a file is in use: {}", path.display())]
    InUse { path: PathBuf },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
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
            Self::from_list(list, &kept, sources)
        })
    }

    /// The official start or the confirmed build the current list offers for this card.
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
        Self::for_start(updates, card, &settings.sources)?.choose_build(
            updates,
            data_folder,
            card,
            settings,
        )
    }

    /// Puts only the chosen source's installation in larp's place. Reads no network.
    ///
    /// # Errors
    ///
    /// [`FilesError::BuildNotForCard`] if the list keeps the choice for other cards,
    /// [`FilesError::BuildNotInstalled`] if it is unavailable or unconfirmed.
    pub fn choose_build(
        mut self,
        updates: &Updates,
        data_folder: &Path,
        card: Option<&Card>,
        settings: &Settings,
    ) -> Result<Self, FilesError> {
        match builds::chosen(updates, data_folder, card, settings) {
            Ok(build) => {
                self.build = build;
                Ok(self)
            }
            Err(builds::ChoiceError::NotInstalled { id, name }) => {
                Err(FilesError::BuildNotInstalled { id, name })
            }
            Err(builds::ChoiceError::NotForCard { name, cards }) => {
                Err(FilesError::BuildNotForCard { name, cards })
            }
        }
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

    /// The files of `list` with the larp of `kept`.
    pub(crate) fn from_list(
        list: &List,
        kept: &Use,
        sources: &Sources,
    ) -> Result<Self, FilesError> {
        let larp = kept.larp.as_ref().ok_or_else(|| {
            if list.larp.iter().any(|larp| larp.system == System::Windows) {
                FilesError::NoLarpForCard
            } else {
                FilesError::NoLarpForWindows
            }
        })?;
        Ok(Self {
            larp: package("larp", &larp.version, &larp.file, SourcePart::Larp, sources)?,
            build: None,
            maker: larp.maker,
            sdl3: package(
                "sdl3",
                &list.sdl3.version,
                first(&list.sdl3)?,
                SourcePart::Sdl3,
                sources,
            )?,
        })
    }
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

/// The space that the parts of `files` still missing in `data_folder` take there, downloaded and
/// unpacked: what the system check asks for before a start. Reads, and changes nothing.
pub fn space_needed(data_folder: &Path, files: &Files) -> u64 {
    missing(data_folder, files)
        .map(|package| package.size.saturating_add(package.unpacked_size))
        .fold(0, u64::saturating_add)
}

/// The bytes still to download for `files` into `data_folder`, as [`prepare`]'s plan counts them.
/// Reads, and changes nothing.
pub fn still_to_download(data_folder: &Path, files: &Files) -> u64 {
    missing(data_folder, files)
        .map(|package| package.size)
        .fold(0, u64::saturating_add)
}

/// The larp folder [`prepare`] makes in `data_folder` for `files`, whether it is there yet or not.
/// Reads nothing.
pub fn prepared_larp(data_folder: &Path, files: &Files) -> PathBuf {
    data_folder
        .join(SETUP)
        .join(LARP_FOLDERS)
        .join(larp_name(files))
}

/// The larp folder the system check may look at: [`prepared_larp`], unless it holds every part of
/// larp's package without being [proved](proved_larp). The check runs larp's `nv-profile` only from
/// a folder with every part, so it never runs one that nobody proved. A chosen build has none:
/// the official package's checks belong to it alone.
pub fn larp_to_check(data_folder: &Path, files: &Files) -> Option<PathBuf> {
    if files.build.is_some() {
        return None;
    }
    let larp = prepared_larp(data_folder, files);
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
    let larp = prepared_larp(data_folder, files);
    let expected = expected_files(data_folder, files)?;
    holds_only(&larp, &expected)
        .unwrap_or(false)
        .then_some(larp)
}

/// The larp folder's name: one for each pair of larp's package and `SDL3.dll`'s. The card makers'
/// packages of one version differ in their checksums alone.
fn larp_name(files: &Files) -> String {
    let checksum = |package: &Package| {
        let mut digits = package.sha256.to_string();
        digits.truncate(CHECKSUM_DIGITS);
        digits
    };
    format!(
        "{}+{}+{}+{}",
        files.larp.version,
        files.sdl3.version,
        checksum(&files.larp),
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
            download: if fetch::is_complete(data_folder, package) {
                0
            } else {
                package.size
            },
        })
        .collect();
    if let Some(build) = &files.build {
        plan.insert(
            0,
            Planned {
                part: Part::Build,
                version: build.version.clone(),
                download: 0,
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
        None => Some(fetcher.fetch(Part::Larp, &files.larp)?),
    };
    let sdl3_files = fetcher.fetch(Part::ControllerSupport, &files.sdl3)?;
    let report = fetcher.report;
    let sdl3 = sdl3_files.join(SDL3);
    let (larp, larp_exe) = match (&files.build, larp_files) {
        (Some(build), _) => {
            report(Event::Preparing { part: Part::Build });
            if !sdl3.is_file() {
                return Err(SetupError::Incomplete {
                    part: Part::ControllerSupport,
                    missing: PathBuf::from(SDL3),
                });
            }
            let larp = prepare_build(data_folder, build, &files.sdl3.sha256, &sdl3, cancel)?;
            let exe = larp.join(&build.executable);
            report(Event::Done { part: Part::Build });
            (larp, exe)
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
            let larp = larp_folder(
                &data_folder.join(SETUP).join(LARP_FOLDERS),
                &larp_name(files),
                &release,
                &sdl3,
                cancel,
            )?;
            let exe = larp.join(BIN).join(LARP_EXE);
            report(Event::Done { part: Part::Larp });
            (larp, exe)
        }
        (None, None) => unreachable!("an official start fetches larp's package"),
    };
    report(Event::Done {
        part: Part::ControllerSupport,
    });

    let game = data_folder.join(GAME);
    let saves = game.join(SAVES);
    let caches = game.join(CACHES).join({
        let id = files.build.as_ref().map(builds::installed_saves_id);
        crate::engine::saves::key(id.as_deref())
    });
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
    })
}

/// Makes the folder a chosen build starts from, below `tools/.setup/makers/<key>/<version>`: hard
/// links or copies of the release's root with `SDL3.dll` beside the executable, no symlink and no
/// `mods` view. A folder already made from these very files is taken as it is.
fn prepare_build(
    data_folder: &Path,
    build: &builds::Installed,
    sdl3_sha256: &Sha256,
    sdl3: &Path,
    cancel: &Cancel,
) -> Result<PathBuf, SetupError> {
    let executable = &build.executable;
    let parent = executable.parent().ok_or_else(|| SetupError::Incomplete {
        part: Part::Build,
        missing: executable.clone(),
    })?;
    if !executable
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return Err(SetupError::Incomplete {
            part: Part::Build,
            missing: executable.clone(),
        });
    }
    let makers = builds::prepared_folder(&data_folder.join(TOOLS), build.source);
    let ready = makers.join(&build.version);
    let mark = format!("{}\n{}", build.sha256, sdl3_sha256);
    let proved = |folder: &Path| {
        folder.join(executable).is_file()
            && folder.join(parent).join(SDL3).is_file()
            && fs::read(folder.join(PREPARED_MARK)).ok().as_deref() == Some(mark.as_bytes())
    };
    if proved(&ready) {
        return Ok(ready);
    }
    fs::create_dir_all(&makers).map_err(|source| on_disk(&makers, source))?;
    let work = makers.join(format!(".{}.work", build.version));
    remove(&work)?;
    place_all(&build.root, &work, cancel)?;
    if cancel.is_cancelled() {
        return Err(SetupError::Cancelled);
    }
    if !work.join(executable).is_file() {
        return Err(SetupError::Incomplete {
            part: Part::Build,
            missing: executable.clone(),
        });
    }
    let beside = work.join(parent).join(SDL3);
    remove_file(&beside)?;
    place(sdl3, &beside)?;
    fs::write(work.join(PREPARED_MARK), mark.as_bytes())
        .map_err(|source| on_disk(&work.join(PREPARED_MARK), source))?;
    if cancel.is_cancelled() {
        return Err(SetupError::Cancelled);
    }
    match remove_tree(&ready) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            return Err(on_disk(&ready, source));
        }
        Ok(()) | Err(_) => {}
    }
    rename_in_use(&work, &ready).map_err(|source| on_disk(&ready, source))?;
    Ok(ready)
}

/// Moves the prepared folders of a build but the version `kept` aside, and gives where each came
/// from and went. One that another program keeps open stays where it is, and the error says why.
pub(crate) fn stash_prepared(
    folder: &Path,
    kept: Option<&str>,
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
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if text.starts_with('.') {
            let removed = if is_dir {
                remove_tree(&path)
            } else {
                remove_file_raw(&path)
            };
            if let Err(_leftover) = removed {}
            continue;
        }
        if !is_dir || kept == Some(text.as_ref()) {
            continue;
        }
        let aside = folder.join(format!(".keeping-{text}"));
        match remove_tree(&aside) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                restore_prepared(&moved);
                return Err(on_disk(&aside, source));
            }
            Ok(()) | Err(_) => {}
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

/// Deletes the folders [`stash_prepared`] moved; a leftover goes with the next call.
pub(crate) fn drop_prepared(moved: Vec<(PathBuf, PathBuf)>) {
    for (_, aside) in moved {
        if let Err(_leftover) = remove_tree(&aside) {}
    }
}

fn missing<'a>(data_folder: &'a Path, files: &'a Files) -> impl Iterator<Item = &'a Package> {
    downloads(files)
        .into_iter()
        .map(|(_, package)| package)
        .filter(|package| !fetch::is_complete(data_folder, package))
}

/// The packages to fetch, in the order of the work. A chosen build leaves larp's official release
/// out.
fn downloads(files: &Files) -> Vec<(Part, &Package)> {
    let larp = files.build.is_none().then_some((Part::Larp, &files.larp));
    larp.into_iter()
        .chain([(Part::ControllerSupport, &files.sdl3)])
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
    let larp = placed_entries(data_folder, &files.larp)?;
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
fn holds_only(larp: &Path, expected: &BTreeMap<PathBuf, Placed>) -> io::Result<bool> {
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
    if !adds_nothing(larp, Path::new(BIN), expected)? {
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

/// Whether everything in `folder` of `larp` is among `expected`, or a folder that leads there.
fn adds_nothing(
    larp: &Path,
    folder: &Path,
    expected: &BTreeMap<PathBuf, Placed>,
) -> io::Result<bool> {
    let whole = larp.join(folder);
    if !fs::symlink_metadata(&whole)?.is_dir() {
        return Ok(false);
    }
    for entry in fs::read_dir(&whole)? {
        let entry = entry?;
        let path = folder.join(entry.file_name());
        let known = if entry.file_type()?.is_dir() {
            expected.keys().any(|below| below.starts_with(&path))
                && adds_nothing(larp, &path, expected)?
        } else {
            expected.contains_key(&path)
        };
        if !known {
            return Ok(false);
        }
    }
    Ok(true)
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
        Err(_) => crate::engine::saves::while_in_use(source, || fs::copy(source, target))
            .map(|_| ())
            .map_err(|error| on_disk(target, error)),
    }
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
        let had = if fetch::is_complete(self.data_folder, package) {
            0
        } else {
            package.size
        };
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
    match remove_file_raw(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_file_raw(path: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(path, || fs::remove_file(path))
}

fn remove_tree(path: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(path, || fs::remove_dir_all(path))
}

fn rename_in_use(from: &Path, to: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(from, || fs::rename(from, to))
}

fn on_disk(path: &Path, source: io::Error) -> SetupError {
    let path = path.to_owned();
    if source.raw_os_error() == Some(32) {
        return SetupError::InUse { path };
    }
    match source.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => SetupError::DiskFull { path },
        _ => SetupError::File { path, source },
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/setup/windows.rs"]
mod tests;
