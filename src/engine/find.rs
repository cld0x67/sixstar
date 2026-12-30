//! Finding the game exe from a picked game folder, and the game folder from a
//! picked exe.
//!
//! A folder is a game folder when it holds [`CONFIG_FILE`]. From a picked game
//! folder the exe is looked for in the folder itself, its subfolders two levels
//! down, the folders beside it and the files lying loose beside it. From a
//! picked exe the same places are walked backwards, so both picks give the same
//! pairs.
//!
//! A game folder that was unpacked into a folder of its own is one place with
//! that outer folder: everything above is searched around both. The outer
//! folder is recognised by its name, which is the game folder's, or by holding
//! nothing else. A picked folder without a config finds such a game folder two
//! levels down too, inside a folder of its own one level down, so a picked
//! `Downloads` finds `Downloads/Game/Game`, and every game folder inside that
//! outer folder.
//!
//! Only the picked path's own links are resolved: a link met during a search is
//! never followed, so no link can lead a search out of the folders it searches.
//! A file whose bytes a cloud drive keeps elsewhere is named and never read, and
//! a search from a drive's root in macOS's `/Volumes` stays on that drive.
//!
//! Several matches are never decided between. Every match carries where it was
//! found, an answer names the names it looked for and the folders it searched
//! when nothing fits. A search reads at most [`ENTRY_LIMIT`] directory entries
//! and then answers with what it has and a [`StoppedEarly`]; it stops without
//! an answer when its [`Cancel`] is stopped.

mod config;
pub mod join;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::state::Settings;
use config::Config;
pub use config::{CONFIG_FILE, CONFIG_LIMIT, ConfigProblem, title_id};

/// The most directory entries one search reads before it stops.
pub const ENTRY_LIMIT: usize = 20_000;

const MZ: [u8; 2] = *b"MZ";

// PLACEHOLDER(copy): the folder's sentence and the exe's
/// Which of the two paths a game starts from is not there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Gone {
    #[error("the game folder isn't there: {}. Connect its drive or choose it again.", .0.display())]
    Folder(PathBuf),
    #[error("the game exe isn't there: {}. Connect its drive or choose it again.", .0.display())]
    Exe(PathBuf),
}

/// Looks for the game's folder and its exe.
pub type Look = dyn Fn(&Path, &Path) -> Option<Gone> + Send + Sync;

impl Gone {
    /// The folder where both are gone.
    pub fn look(folder: &Path, exe: &Path) -> Option<Self> {
        // std tells Windows' unknown drive (15) and unreached network place (53, 67) as `NotFound`
        // too, but not a drive that is not ready (21).
        let is_gone = |path: &Path| {
            fs::metadata(path).is_err_and(|error| {
                error.kind() == io::ErrorKind::NotFound
                    || cfg!(windows) && error.raw_os_error() == Some(21)
            })
        };
        if is_gone(folder) {
            Some(Self::Folder(folder.to_owned()))
        } else {
            is_gone(exe).then(|| Self::Exe(exe.to_owned()))
        }
    }

    /// [`Self::look`] at the game that `settings` name.
    pub fn of(settings: &Settings) -> Option<Self> {
        Self::look(
            settings.game_folder.as_deref()?,
            settings.game_exe.as_deref()?,
        )
    }
}

/// A handle that stops a running search and counts the folders it has opened.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<Progress>);

#[derive(Debug, Default)]
struct Progress {
    stopped: AtomicBool,
    /// How many folders the search has opened so far.
    opened: AtomicUsize,
    /// How many folders it opened after [`Cancel::stop`] was called.
    opened_after_stop: AtomicUsize,
}

impl Cancel {
    /// Makes a handle for a search about to start.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the search holding this handle to stop.
    ///
    /// The search looks at the handle before every folder, entry and file it
    /// reads. One read that waits on a sleeping drive cannot be interrupted, so
    /// run a search on a thread of its own and stop waiting for that thread once
    /// this was called: the search ends when the drive answers, and whatever it
    /// had found by then, it answers [`Stop::Cancelled`].
    pub fn stop(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
    }

    /// Whether [`Self::stop`] was called.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.0.stopped.load(Ordering::SeqCst)
    }

    /// How many times the search holding this handle has opened a folder: to list
    /// its entries or to read its game config.
    #[must_use]
    pub fn folders_opened(&self) -> usize {
        self.0.opened.load(Ordering::SeqCst)
    }

    /// How many folders the search holding this handle opened, as [`Self::folders_opened`]
    /// counts them, after [`Self::stop`] was called. A stopped search opens at most one
    /// more: the one it had already passed the check for.
    #[must_use]
    pub fn folders_opened_after_stop(&self) -> usize {
        self.0.opened_after_stop.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<(), Stop> {
        if self.is_stopped() {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Counts a folder the search is about to open.
    fn opening(&self) {
        // Read the flag itself, not [`Self::is_stopped`], so the count says how many
        // folders opened after Stop whatever the search's own checks do.
        if self.0.stopped.load(Ordering::SeqCst) {
            self.0.opened_after_stop.fetch_add(1, Ordering::SeqCst);
        }
        self.0.opened.fetch_add(1, Ordering::SeqCst);
    }
}

/// Why a search produced no answer at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Stop {
    /// The picked path holds a character larp's start cannot pass on.
    #[error(transparent)]
    Refused(#[from] Refused),
    /// The picked path does not exist or cannot be reached.
    #[error("the path {} cannot be reached", .0.display())]
    Missing(PathBuf),
    /// The picked folder or exe is there and may not be read.
    #[error("{} cannot be read: {kind}", path.display())]
    Unreadable {
        /// The path as the person picked it.
        path: PathBuf,
        /// What reading it answered.
        kind: io::ErrorKind,
    },
    /// A file was picked as the game folder.
    #[error("{} is a file, not a folder", .0.display())]
    NotAFolder(PathBuf),
    /// A folder was picked as the exe.
    #[error("{} is a folder, not an exe", .0.display())]
    ExeIsFolder(PathBuf),
    /// The file picked as the exe is empty.
    #[error("{} is an empty file, not an exe", .0.display())]
    ExeIsEmpty(PathBuf),
    /// The file picked as the exe does not start the way a Windows program does.
    #[error("{} is not a Windows program", .0.display())]
    NotAProgram(PathBuf),
    /// The file picked as the exe is SixStar's own program, itself, a link to it or a copy of it.
    #[error("{} is SixStar itself", .0.display())]
    IsSixStar(PathBuf),
    /// The caller stopped the search.
    #[error("the search was cancelled")]
    Cancelled,
}

/// Where a search read its last allowed directory entry.
///
/// What was found until then stands, but more may be there: a single match is
/// not known to be the only one, and no match does not mean there is none.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "too many files here: the search stopped after {ENTRY_LIMIT} entries, at {}",
    folder.display()
)]
pub struct StoppedEarly {
    /// The folder whose entries were not read to the end.
    pub folder: PathBuf,
}

/// A picked path larp's start cannot pass on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "the picked path {} holds {}, and larp's start cannot pass that on",
    path.display(),
    character
)]
pub struct Refused {
    /// The path as the person picked it.
    pub path: PathBuf,
    /// The character it holds.
    pub character: Character,
}

/// A character that refuses a picked path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Character {
    /// A double quote.
    Quote,
    /// A percent sign.
    Percent,
    /// A line break.
    LineBreak,
    /// A colon.
    Colon,
}

impl fmt::Display for Character {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Quote => "a double quote (\")",
            Self::Percent => "a percent sign (%)",
            Self::LineBreak => "a line break",
            Self::Colon => "a colon (:)",
        })
    }
}

/// Something a search had to skip, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The folder, game folder or exe the search could not use.
    pub path: PathBuf,
    /// What it could not do.
    pub kind: ProblemKind,
}

/// What a search could not do with a [`Problem::path`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// The folder's entries could not be read.
    Folder(io::ErrorKind),
    /// The folder's game config could not be used.
    Config(ConfigProblem),
    /// The file has the exe's name and could not be read.
    Exe(io::ErrorKind),
}

/// Where an exe lies, relative to the game folder, nearest first.
///
/// The outer folder is the one the game folder was unpacked into, or the picked
/// folder when the game folder was found below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExePlace {
    /// In the game folder itself.
    InFolder,
    /// In a subfolder one level down.
    InSubfolder,
    /// In a subfolder two levels down.
    InSubfolderTwoLevels,
    /// In a folder beside the game folder.
    BesideFolder,
    /// Loose beside the game folder.
    LooseBesideFolder,
    /// In a subfolder of a folder beside the game folder, two levels down in the
    /// outer folder.
    InOuterFolderTwoLevels,
    /// In a folder beside the outer folder.
    BesideOuterFolder,
    /// Loose beside the outer folder.
    LooseBesideOuterFolder,
}

impl ExePlace {
    fn is_below_game_folder(self) -> bool {
        match self {
            Self::InFolder | Self::InSubfolder | Self::InSubfolderTwoLevels => true,
            Self::BesideFolder
            | Self::LooseBesideFolder
            | Self::InOuterFolderTwoLevels
            | Self::BesideOuterFolder
            | Self::LooseBesideOuterFolder => false,
        }
    }
}

/// Where the game folder lies, relative to the picked exe, nearest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FolderPlace {
    /// The exe's own folder.
    ExeFolder,
    /// A subfolder one level down of the exe's folder.
    InSubfolder,
    /// The folder above the exe's folder.
    Above,
    /// A folder beside the exe's folder.
    Beside,
    /// The folder two levels above the exe's folder.
    AboveTwoLevels,
    /// In a subfolder of the exe's folder that it was unpacked into.
    UnpackedInSubfolder,
    /// In a folder beside the exe's folder that it was unpacked into.
    UnpackedBeside,
    /// Beside the folder above the exe's, in the folder it was unpacked into.
    BesideAbove,
}

impl FolderPlace {
    /// The place of a game folder that was unpacked into the folder lying here.
    fn unpacked(self) -> Option<Self> {
        match self {
            Self::InSubfolder => Some(Self::UnpackedInSubfolder),
            Self::Beside => Some(Self::UnpackedBeside),
            Self::AboveTwoLevels => Some(Self::BesideAbove),
            Self::ExeFolder
            | Self::Above
            | Self::UnpackedInSubfolder
            | Self::UnpackedBeside
            | Self::BesideAbove => None,
        }
    }

    fn holds_exe(self) -> bool {
        match self {
            Self::ExeFolder | Self::Above | Self::AboveTwoLevels => true,
            Self::InSubfolder
            | Self::Beside
            | Self::UnpackedInSubfolder
            | Self::UnpackedBeside
            | Self::BesideAbove => false,
        }
    }
}

/// Where the game folder came from on a folder pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameFolderHow {
    /// The picked folder itself.
    Picked,
    /// The only game folder below the picked one, one level down or inside
    /// an outer folder there, unless [`FolderAnswer::stopped`] is set: the
    /// search then ended before it knew that there is no other. One whose
    /// config cannot be used is named in [`FolderAnswer::problems`].
    Below,
}

/// An exe a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundExe {
    /// The exe's path.
    pub path: PathBuf,
    /// Where it lies.
    pub place: ExePlace,
}

/// A game folder a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFolder {
    /// The game folder's path.
    pub path: PathBuf,
    /// Where it lies.
    pub place: FolderPlace,
}

/// The exe search from one game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeLook {
    /// Each exe found, nearest first.
    pub found: Vec<FoundExe>,
    /// Each name the game config asked for.
    pub wanted: Vec<String>,
    /// Each folder whose entries were all read, in the order searched.
    pub looked_in: Vec<PathBuf>,
    /// Folders and exes skipped on the way, with the reason.
    pub problems: Vec<Problem>,
}

/// The answer to a folder pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderAnswer {
    /// What the pick settled on.
    pub outcome: FolderOutcome,
    /// Folders and configs skipped on the way, with the reason.
    pub problems: Vec<Problem>,
    /// Where the search stopped, when it did not get through every place.
    pub stopped: Option<StoppedEarly>,
}

/// What a folder pick settled on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderOutcome {
    /// The game folder, and the exe search from it.
    Game {
        /// The game folder.
        folder: PathBuf,
        /// Whether it is the picked folder or the only one below it.
        how: GameFolderHow,
        /// The exe search from it.
        exe: ExeLook,
    },
    /// Several folders below the pick are game folders; none is chosen.
    Several(Vec<PathBuf>),
    /// The pick is no game folder and nothing below it is.
    NotAGameFolder,
    /// The picked folder's own game config cannot be used.
    Config(ConfigProblem),
}

/// The answer to an exe pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeAnswer {
    /// The game folders that name the picked exe, nearest first.
    pub found: Vec<FoundFolder>,
    /// The picked exe's resolved path.
    pub exe: PathBuf,
    /// Each folder whose entries were all read, in the order searched.
    pub looked_in: Vec<PathBuf>,
    /// Folders and configs skipped on the way, with the reason.
    pub problems: Vec<Problem>,
    /// Where the search stopped, when it did not get through every place.
    pub stopped: Option<StoppedEarly>,
}

/// Finds the exe from a picked game folder.
///
/// The picked folder is the game folder when it holds a config; when it holds
/// none, its subfolders one level down are searched for the game folder, and
/// so is a game folder unpacked into a folder of its own there. The exe is then
/// looked for in every [`ExePlace`]. The places around an outer
/// folder are searched when the game folder was unpacked into one, and around
/// the picked folder when the game folder lies below it.
///
/// # Errors
///
/// A [`Stop`] when the path holds a character larp's start cannot pass on, is
/// missing, unreadable or no folder, or when the search is cancelled.
pub fn exe_from_folder(picked: &Path, cancel: &Cancel) -> Result<FolderAnswer, Stop> {
    characters(picked)?;
    let folder = resolve(picked)?;
    characters(&folder)?;
    if file_kind(&folder).map_err(|error| unreadable(picked, &error))? != FileKind::Folder {
        return Err(Stop::NotAFolder(picked.to_path_buf()));
    }
    let mut search = Search::new(cancel);
    let mut problems = Vec::new();
    let mut config = search.exact_config(&folder)?;
    if config.is_none() {
        if let Some(kind) = search.list(&folder)?.refused {
            return Err(Stop::Unreadable {
                path: picked.to_path_buf(),
                kind,
            });
        }
        config = search.listed_config(&folder)?;
    }
    let outcome = match config {
        Some(Ok(wanted)) => {
            let how = GameFolderHow::Picked;
            let exe = search_exe(&mut search, &folder, &folder, how, wanted)?;
            FolderOutcome::Game { folder, how, exe }
        }
        Some(Err(problem)) => FolderOutcome::Config(problem),
        None => search_below(&mut search, &folder, &mut problems)?,
    };
    problems.append(&mut search.problems);
    cancel.check()?;
    Ok(FolderAnswer {
        outcome,
        problems,
        stopped: search.stopped,
    })
}

/// Finds the game folder from a picked exe.
///
/// A folder counts only when its config names the picked exe. Every
/// [`FolderPlace`] is searched, so a game folder is found exactly when picking
/// it finds this exe.
///
/// # Errors
///
/// A [`Stop`] when the path holds a character larp's start cannot pass on, is
/// missing, unreadable or no exe, when the file is SixStar's own program, or when
/// the search is cancelled.
pub fn folder_from_exe(picked: &Path, cancel: &Cancel) -> Result<ExeAnswer, Stop> {
    characters(picked)?;
    let exe = resolve(picked)?;
    characters(&exe)?;
    let kind = file_kind(&exe).map_err(|error| unreadable(picked, &error))?;
    if is_sixstar(&exe) {
        return Err(Stop::IsSixStar(picked.to_path_buf()));
    }
    match kind {
        FileKind::Program => {}
        FileKind::Folder => return Err(Stop::ExeIsFolder(picked.to_path_buf())),
        FileKind::Empty => return Err(Stop::ExeIsEmpty(picked.to_path_buf())),
        FileKind::Other => return Err(Stop::NotAProgram(picked.to_path_buf())),
    }
    let (Some(own_folder), Some(exe_name)) = (exe.parent(), exe.file_name()) else {
        return Err(Stop::Missing(picked.to_path_buf()));
    };
    let mut search = Search::new(cancel);
    let mut hunt = FolderHunt::new(&mut search, exe_name);

    let mut near = vec![(own_folder.to_path_buf(), FolderPlace::ExeFolder)];
    near.extend(hunt.folders_in(own_folder, FolderPlace::InSubfolder)?);
    if let Some(above) = folder_above(own_folder) {
        near.push((above.to_path_buf(), FolderPlace::Above));
        let mut beside = hunt.folders_in(above, FolderPlace::Beside)?;
        beside.retain(|(folder, _)| folder != own_folder);
        near.append(&mut beside);
        if let Some(higher) = folder_above(above) {
            near.push((higher.to_path_buf(), FolderPlace::AboveTwoLevels));
        }
    }

    // The configs that can be opened without reading a folder's entries come
    // first: a crowded neighbour must not use up the entries of a later one.
    for (folder, place) in &near {
        hunt.look_at_exact(folder, *place)?;
        if let (Some(place), Some(name)) = (place.unpacked(), folder.file_name()) {
            let inner = folder.join(name);
            if is_real_folder(&inner) {
                hunt.look_at_exact(&inner, place)?;
            }
        }
    }
    let mut unpacked = Vec::new();
    for (folder, place) in &near {
        let listing = hunt.look_through(folder, *place)?;
        let Some(place) = place.unpacked() else {
            continue;
        };
        for inner in listing.folders() {
            if was_unpacked_into(folder, &listing, inner) {
                hunt.look_at_exact(inner, place)?;
                unpacked.push((inner.to_path_buf(), place));
            }
        }
    }
    for (folder, place) in &unpacked {
        hunt.look_through(folder, *place)?;
    }

    let FolderHunt {
        mut found,
        looked_in,
        ..
    } = hunt;
    for folder in &mut found {
        folder.path = search.as_listed(&folder.path);
    }
    found.sort_by(|left, right| (left.place, &left.path).cmp(&(right.place, &right.path)));
    let found = search.distinct(found, |folder| &folder.path)?;
    let looked_in = search.distinct(looked_in, PathBuf::as_path)?;
    cancel.check()?;
    Ok(ExeAnswer {
        found,
        exe,
        looked_in,
        problems: search.problems,
        stopped: search.stopped,
    })
}

/// Refuses a picked path larp's start cannot pass on.
#[cfg_attr(
    windows,
    expect(
        clippy::unnecessary_wraps,
        reason = "the Unix body refuses paths, and the callers keep this one shape"
    )
)]
pub(crate) fn characters(path: &Path) -> Result<(), Refused> {
    #[cfg(unix)]
    {
        let character = path
            .as_os_str()
            .as_bytes()
            .iter()
            .find_map(|&byte| match byte {
                b'"' => Some(Character::Quote),
                b'%' => Some(Character::Percent),
                b'\n' | b'\r' => Some(Character::LineBreak),
                b':' => Some(Character::Colon),
                _ => None,
            });
        match character {
            Some(character) => Err(Refused {
                path: path.to_path_buf(),
                character,
            }),
            None => Ok(()),
        }
    }
    // The Windows start hands larp the path as wide argv, never through `cmd`, so no letter is
    // special; a double quote and a line break cannot be part of a Windows file name.
    #[cfg(windows)]
    {
        let _ = path;
        Ok(())
    }
}

/// Refuses a path that holds a colon, or a link that leads to one: Proton's container takes its
/// folders as one list split at `:`, so the game's start cannot pass it on. The path named is
/// the one that holds the colon, a link's target when that is where it lies.
#[cfg_attr(
    windows,
    expect(
        clippy::unnecessary_wraps,
        reason = "the Windows start hands larp wide argv, and a path holds a colon after its drive letter; the callers keep one shape"
    )
)]
pub(crate) fn colon(path: &Path) -> Result<(), Refused> {
    #[cfg(unix)]
    {
        if let Some(refused) = colon_in(path) {
            return Err(refused);
        }
        if path.is_absolute()
            && let Ok(real) = fs::canonicalize(path)
            && let Some(refused) = colon_in(&real)
        {
            return Err(refused);
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The refusal of a path whose own spelling holds a colon.
#[cfg(unix)]
fn colon_in(path: &Path) -> Option<Refused> {
    path.as_os_str()
        .as_bytes()
        .contains(&b':')
        .then(|| Refused {
            path: path.to_path_buf(),
            character: Character::Colon,
        })
}

/// Resolves the picked path, following links in the pick itself. On Windows the path is spelled as
/// the person sees it, without the `\\?\` that `canonicalize` puts in front.
fn resolve(picked: &Path) -> Result<PathBuf, Stop> {
    let resolved = fs::canonicalize(picked).map_err(|_| Stop::Missing(picked.to_path_buf()))?;
    #[cfg(windows)]
    let resolved = super::state::without_verbatim(resolved);
    Ok(resolved)
}

/// Whether `exe` is this running program itself: the same file through a link, or another name
/// with the very same bytes. A file of another size is not read.
fn is_sixstar(exe: &Path) -> bool {
    let Ok(own) = std::env::current_exe() else {
        return false;
    };
    let (Ok(one), Ok(other)) = (fs::metadata(exe), fs::metadata(&own)) else {
        return false;
    };
    if !one.is_file() || !other.is_file() {
        return false;
    }
    let same = file_identity(exe).is_ok_and(|l| file_identity(&own).is_ok_and(|r| l == r));
    same || (one.len() == other.len() && one.len() > 0 && same_bytes(exe, &own))
}

/// The file's identity on its drive, its links followed as the search resolves them.
fn file_identity(path: &Path) -> io::Result<(u64, u64)> {
    identity(&fs::canonicalize(path)?)
}

/// Whether two files hold the very same bytes.
fn same_bytes(one: &Path, other: &Path) -> bool {
    let (Ok(left), Ok(right)) = (File::open(one), File::open(other)) else {
        return false;
    };
    let mut pairs = BufReader::new(left)
        .bytes()
        .zip(BufReader::new(right).bytes());
    pairs.all(|(a, b)| matches!((a, b), (Ok(x), Ok(y)) if x == y))
}

fn unreadable(picked: &Path, error: &io::Error) -> Stop {
    Stop::Unreadable {
        path: picked.to_path_buf(),
        kind: error.kind(),
    }
}

/// One entry of a folder. The open folder is not held on to, because a search
/// keeps the entries of thousands of them.
struct Entry {
    path: PathBuf,
    is_folder: bool,
}

/// The entries of one folder, sorted by name.
#[derive(Default)]
struct Listing {
    entries: Vec<Entry>,
    /// Whether every entry was read.
    is_whole: bool,
    /// Why the folder could not be opened.
    refused: Option<io::ErrorKind>,
}

impl Listing {
    fn folders(&self) -> impl Iterator<Item = &Path> {
        self.entries
            .iter()
            .filter(|entry| entry.is_folder)
            .map(|entry| entry.path.as_path())
    }
}

/// Files a file manager writes beside what a person unpacked, which do not
/// count as content of the folder they lie in.
const UNPACK_NOISE: [&str; 3] = [".directory", ".DS_Store", "desktop.ini"];

/// Whether a game folder was unpacked into the folder it lies in, which makes
/// the two one place.
fn was_unpacked_into(outer: &Path, listing: &Listing, game_folder: &Path) -> bool {
    let noise = |path: &Path| {
        path.file_name().is_some_and(|name| {
            UNPACK_NOISE
                .iter()
                .any(|known| same_name(name, OsStr::new(known)))
        })
    };
    let holds_nothing_else = listing.is_whole
        && listing
            .entries
            .iter()
            .filter(|entry| !noise(&entry.path))
            .count()
            == 1;
    let has_its_name = outer
        .file_name()
        .zip(game_folder.file_name())
        .is_some_and(|(outer, inner)| same_name(outer, inner));
    holds_nothing_else || has_its_name
}

/// The state one search carries between the folders it reads.
struct Search<'a> {
    cancel: &'a Cancel,
    entries: usize,
    listings: HashMap<PathBuf, Rc<Listing>>,
    problems: Vec<Problem>,
    stopped: Option<StoppedEarly>,
}

impl<'a> Search<'a> {
    fn new(cancel: &'a Cancel) -> Self {
        Self {
            cancel,
            entries: 0,
            listings: HashMap::new(),
            problems: Vec::new(),
            stopped: None,
        }
    }

    /// Reads one folder's entries, once, charging the entry limit. Past the
    /// limit every other folder looks empty.
    fn list(&mut self, folder: &Path) -> Result<Rc<Listing>, Stop> {
        self.cancel.check()?;
        if let Some(listing) = self.listings.get(folder) {
            return Ok(Rc::clone(listing));
        }
        if self.stopped.is_some() {
            return Ok(Rc::default());
        }
        self.cancel.opening();
        let mut listing = Listing {
            is_whole: true,
            ..Listing::default()
        };
        match fs::read_dir(folder) {
            Ok(read) => {
                for entry in read {
                    self.cancel.check()?;
                    if self.entries == ENTRY_LIMIT {
                        self.stopped = Some(StoppedEarly {
                            folder: folder.to_path_buf(),
                        });
                        listing.is_whole = false;
                        break;
                    }
                    self.entries += 1;
                    let entry = entry.and_then(|entry| {
                        Ok(Entry {
                            is_folder: entry.file_type()?.is_dir(),
                            path: entry.path(),
                        })
                    });
                    match entry {
                        Ok(entry) => listing.entries.push(entry),
                        Err(error) => {
                            listing.is_whole = false;
                            self.skip(folder, ProblemKind::Folder(error.kind()));
                        }
                    }
                }
            }
            Err(error) => {
                listing.is_whole = false;
                listing.refused = Some(error.kind());
                self.skip(folder, ProblemKind::Folder(error.kind()));
            }
        }
        listing
            .entries
            .sort_unstable_by(|left, right| left.path.cmp(&right.path));
        let listing = Rc::new(listing);
        self.listings
            .insert(folder.to_path_buf(), Rc::clone(&listing));
        Ok(listing)
    }

    fn skip(&mut self, path: &Path, kind: ProblemKind) {
        self.problems.push(Problem {
            path: path.to_path_buf(),
            kind,
        });
    }

    /// Reads a folder's config under its usual name, without reading the
    /// folder's entries. A folder that cannot be entered is named when its
    /// entries are read.
    fn exact_config(&self, folder: &Path) -> Result<Option<Config>, Stop> {
        self.cancel.check()?;
        self.cancel.opening();
        let path = folder.join(CONFIG_FILE);
        if fs::symlink_metadata(&path).is_err() {
            return Ok(None);
        }
        config::read(&path, self.cancel)
    }

    /// Reads a folder's config under its name in any upper and lower case.
    fn listed_config(&mut self, folder: &Path) -> Result<Option<Config>, Stop> {
        let listing = self.list(folder)?;
        for entry in &listing.entries {
            if !entry.is_folder
                && entry
                    .path
                    .file_name()
                    .is_some_and(|name| same_name(name, OsStr::new(CONFIG_FILE)))
                && let Some(config) = config::read(&entry.path, self.cancel)?
            {
                return Ok(Some(config));
            }
        }
        Ok(None)
    }

    /// Drops each item whose path is another name for an earlier item's file or
    /// folder.
    fn distinct<T>(&self, items: Vec<T>, path: impl Fn(&T) -> &Path) -> Result<Vec<T>, Stop> {
        let mut seen = HashSet::new();
        let mut kept = Vec::with_capacity(items.len());
        for item in items {
            self.cancel.check()?;
            let is_new = identity(path(&item)).map_or(true, |identity| seen.insert(identity));
            if is_new {
                kept.push(item);
            }
        }
        Ok(kept)
    }

    /// The path spelled as its folder's entries spell it. On a drive that ignores case, or on
    /// macOS also the composed and decomposed forms of a letter, a look at a name as the config
    /// spells it finds the file under the config's spelling.
    fn as_listed(&self, path: &Path) -> PathBuf {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return path.to_path_buf();
        };
        let Some(listing) = self.listings.get(folder) else {
            return path.to_path_buf();
        };
        let entries = listing.entries.iter().map(|entry| entry.path.as_path());
        if entries.clone().any(|entry| entry.file_name() == Some(name)) {
            return path.to_path_buf();
        }
        // Two names alike are two files on a drive that tells case apart.
        let Ok(own) = identity(path) else {
            return path.to_path_buf();
        };
        entries
            .filter(|entry| {
                entry
                    .file_name()
                    .is_some_and(|entry| same_name(entry, name))
            })
            .find(|entry| identity(entry).is_ok_and(|identity| identity == own))
            .unwrap_or(path)
            .to_path_buf()
    }
}

/// The folder above, unless that is where the system keeps its drives: macOS mounts every drive in
/// `/Volumes`, and a search from the root of one never looks at the others.
fn folder_above(folder: &Path) -> Option<&Path> {
    folder
        .parent()
        .filter(|parent| !(cfg!(target_os = "macos") && *parent == Path::new("/Volumes")))
}

/// What the file is, so that two names of one file count once: of the link itself, on Unix the
/// device and inode, on Windows the volume serial number and the file index.
#[cfg(unix)]
pub(crate) fn identity(path: &Path) -> io::Result<(u64, u64)> {
    fs::symlink_metadata(path).map(|metadata| (metadata.dev(), metadata.ino()))
}

/// The file is opened for no access, as `symlink_metadata` opens it: a cloud drive is not asked
/// for its bytes, and a file this user may not read has an identity too.
#[cfg(windows)]
pub(crate) fn identity(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;

    /// Lets a folder be opened.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)?;
    let information = winapi_util::file::information(&file)?;
    Ok((information.volume_serial_number(), information.file_index()))
}

/// Looks for the game folder one level below a picked folder without a config,
/// and for game folders inside an outer folder there.
fn search_below(
    search: &mut Search<'_>,
    picked: &Path,
    problems: &mut Vec<Problem>,
) -> Result<FolderOutcome, Stop> {
    let listing = search.list(picked)?;
    let mut games = Vec::new();
    let mut without = Vec::new();
    for folder in listing.folders() {
        match search.exact_config(folder)? {
            Some(Ok(wanted)) => {
                colon(folder)?;
                games.push((folder.to_path_buf(), wanted));
            }
            Some(Err(problem)) => search.skip(folder, ProblemKind::Config(problem)),
            None => without.push(folder),
        }
    }
    let mut games = search.distinct(games, |(folder, _)| folder)?;
    problems.append(&mut search.problems);

    // The exe comes before the folders whose config may have its name in other
    // letters: reading all their entries must not use up the ones it needs.
    let how = GameFolderHow::Below;
    let mut exe = if let [(folder, wanted)] = games.as_slice() {
        Some(search_exe(search, folder, picked, how, wanted.clone())?)
    } else {
        None
    };
    let mut deferred = Vec::new();
    for folder in without {
        match search.listed_config(folder)? {
            Some(Ok(wanted)) => {
                colon(folder)?;
                games.push((folder.to_path_buf(), wanted));
            }
            Some(Err(problem)) => search.skip(folder, ProblemKind::Config(problem)),
            None => {
                // A game folder unpacked into a folder of its own one level
                // down is one with that outer folder: the picked folder holds
                // both, so every game folder inside the outer folder counts,
                // not only the one whose name matched.
                let outer = search.list(folder)?;
                let inside: Vec<PathBuf> = if outer
                    .folders()
                    .any(|inner| was_unpacked_into(folder, &outer, inner))
                {
                    outer.folders().map(Path::to_path_buf).collect()
                } else {
                    Vec::new()
                };
                drop(outer);
                for inner in inside {
                    match search.exact_config(&inner)? {
                        Some(Ok(wanted)) => {
                            colon(&inner)?;
                            games.push((inner, wanted));
                        }
                        Some(Err(problem)) => search.skip(&inner, ProblemKind::Config(problem)),
                        None => deferred.push(inner),
                    }
                }
            }
        }
    }
    // One game found by its config's own spelling: its exe comes before the
    // deferred folders whose entries could use up the ones it needs.
    if exe.is_none() && games.len() == 1 {
        problems.append(&mut search.problems);
        let (folder, wanted) = &games[0];
        exe = Some(search_exe(search, folder, picked, how, wanted.clone())?);
    }
    for inner in deferred {
        match search.listed_config(&inner)? {
            Some(Ok(wanted)) => {
                colon(&inner)?;
                games.push((inner, wanted));
            }
            Some(Err(problem)) => search.skip(&inner, ProblemKind::Config(problem)),
            None => {}
        }
    }
    let mut games = search.distinct(games, |(folder, _)| folder)?;

    if games.len() > 1 {
        problems.extend(exe.into_iter().flat_map(|exe| exe.problems));
        let mut folders: Vec<PathBuf> = games.into_iter().map(|(folder, _)| folder).collect();
        folders.sort_unstable();
        return Ok(FolderOutcome::Several(folders));
    }
    let Some((folder, wanted)) = games.pop() else {
        return Ok(FolderOutcome::NotAGameFolder);
    };
    let exe = match exe {
        Some(exe) => exe,
        None => {
            problems.append(&mut search.problems);
            search_exe(search, &folder, picked, how, wanted)?
        }
    };
    Ok(FolderOutcome::Game { folder, how, exe })
}

/// The exe search from a game folder, nearest places first. `picked` is the folder the
/// person picked, which may lie above the game folder's outer folder.
fn search_exe(
    search: &mut Search<'_>,
    game_folder: &Path,
    picked: &Path,
    how: GameFolderHow,
    wanted: Vec<String>,
) -> Result<ExeLook, Stop> {
    let mut hunt = ExeHunt::new(search, &wanted);
    hunt.look_at_exact(game_folder, ExePlace::InFolder)?;
    if let Some(outer) = folder_above(game_folder) {
        hunt.look_at_exact(outer, ExePlace::LooseBesideFolder)?;
    }
    // Of folders lying side by side, the exes spelled the way the config spells
    // them come before any entries: a crowded folder must not use up the entries
    // of a later one.
    let inside = hunt.look_through(&[game_folder.to_path_buf()], ExePlace::InFolder)?;
    hunt.look_at_exact_in(&inside, ExePlace::InSubfolder)?;
    let inside = hunt.look_through(&inside, ExePlace::InSubfolder)?;
    hunt.look_through(&inside, ExePlace::InSubfolderTwoLevels)?;

    if let Some(outer) = folder_above(game_folder) {
        let beside = hunt.look_through(&[outer.to_path_buf()], ExePlace::LooseBesideFolder)?;
        let listing = hunt.search.list(outer)?;
        let is_one_place =
            how == GameFolderHow::Below || was_unpacked_into(outer, &listing, game_folder);
        let above = if is_one_place {
            folder_above(outer)
        } else {
            None
        };
        // A game two levels below the picked folder: the picked folder is the outer
        // folder's parent, so the picked folder's own places are searched too.
        let picked_above = folder_above(outer) == Some(picked);
        if let Some(above) = above {
            hunt.look_at_exact(above, ExePlace::LooseBesideOuterFolder)?;
        }
        hunt.look_at_exact_in(&beside, ExePlace::BesideFolder)?;
        let inside = hunt.look_through(&beside, ExePlace::BesideFolder)?;
        if is_one_place {
            hunt.look_through(&inside, ExePlace::InOuterFolderTwoLevels)?;
        }
        if let Some(above) = above {
            let beside =
                hunt.look_through(&[above.to_path_buf()], ExePlace::LooseBesideOuterFolder)?;
            hunt.look_at_exact_in(&beside, ExePlace::BesideOuterFolder)?;
            let inside = hunt.look_through(&beside, ExePlace::BesideOuterFolder)?;
            if picked_above {
                hunt.look_through(&inside, ExePlace::InOuterFolderTwoLevels)?;
            }
        }
        if picked_above && let Some(above) = folder_above(picked) {
            hunt.look_at_exact(above, ExePlace::LooseBesideOuterFolder)?;
            let beside =
                hunt.look_through(&[above.to_path_buf()], ExePlace::LooseBesideOuterFolder)?;
            let beside: Vec<PathBuf> = beside
                .into_iter()
                .filter(|folder| folder != picked)
                .collect();
            hunt.look_at_exact_in(&beside, ExePlace::BesideOuterFolder)?;
            hunt.look_through(&beside, ExePlace::BesideOuterFolder)?;
        }
    }

    let ExeHunt {
        mut found,
        looked_in,
        ..
    } = hunt;
    for exe in &mut found {
        exe.path = search.as_listed(&exe.path);
    }
    found.sort_by(|left, right| (left.place, &left.path).cmp(&(right.place, &right.path)));
    Ok(ExeLook {
        found: search.distinct(found, |exe| &exe.path)?,
        looked_in: search.distinct(looked_in, PathBuf::as_path)?,
        wanted,
        problems: std::mem::take(&mut search.problems),
    })
}

/// A search for the exes one config names.
struct ExeHunt<'h, 'c> {
    search: &'h mut Search<'c>,
    /// The names that count anywhere, [`folded`].
    anywhere: HashSet<String>,
    /// The names that came with a path and count only below the game folder,
    /// [`folded`]: that path must never widen the search.
    below_only: HashSet<String>,
    wanted: &'h [String],
    visited: HashSet<PathBuf>,
    found: Vec<FoundExe>,
    looked_in: Vec<PathBuf>,
}

impl<'h, 'c> ExeHunt<'h, 'c> {
    fn new(search: &'h mut Search<'c>, wanted: &'h [String]) -> Self {
        let (below_only, anywhere): (Vec<_>, Vec<_>) =
            wanted.iter().partition(|name| holds_path(name));
        let fold = |names: Vec<&String>| {
            names
                .into_iter()
                .map(|name| folded(base_name(name)))
                .collect()
        };
        Self {
            search,
            anywhere: fold(anywhere),
            below_only: fold(below_only),
            wanted,
            visited: HashSet::new(),
            found: Vec::new(),
            looked_in: Vec::new(),
        }
    }

    fn is_wanted(&self, path: &Path, place: ExePlace) -> bool {
        let Some(name) = path.file_name().and_then(OsStr::to_str) else {
            return false;
        };
        let name = folded(name);
        self.anywhere.contains(&name)
            || (place.is_below_game_folder() && self.below_only.contains(&name))
    }

    /// Looks for the exes spelled the way the config spells them, without
    /// reading the folder's entries: no crowded folder can hide these.
    fn look_at_exact(&mut self, folder: &Path, place: ExePlace) -> Result<(), Stop> {
        for name in self.wanted {
            self.search.cancel.check()?;
            let path = folder.join(base_name(name));
            if self.is_wanted(&path, place) && fs::symlink_metadata(&path).is_ok() {
                self.weigh(&path, place)?;
            }
        }
        Ok(())
    }

    fn look_at_exact_in(&mut self, folders: &[PathBuf], place: ExePlace) -> Result<(), Stop> {
        for folder in folders {
            self.look_at_exact(folder, place)?;
        }
        Ok(())
    }

    /// Looks at every file of folders not seen before, and gives the folders in
    /// them.
    fn look_through(&mut self, folders: &[PathBuf], place: ExePlace) -> Result<Vec<PathBuf>, Stop> {
        let mut inside = Vec::new();
        for folder in folders {
            if !self.visited.insert(folder.clone()) {
                continue;
            }
            let listing = self.search.list(folder)?;
            if listing.is_whole {
                self.looked_in.push(folder.clone());
            }
            for entry in &listing.entries {
                if entry.is_folder {
                    inside.push(entry.path.clone());
                } else if self.is_wanted(&entry.path, place) {
                    self.weigh(&entry.path, place)?;
                }
            }
        }
        Ok(inside)
    }

    /// Keeps a file with a wanted name when it is a program, and names one that
    /// cannot be read, once.
    fn weigh(&mut self, path: &Path, place: ExePlace) -> Result<(), Stop> {
        self.search.cancel.check()?;
        match file_kind(path) {
            Ok(FileKind::Program) => {
                colon(path)?;
                self.found.push(FoundExe {
                    path: path.to_path_buf(),
                    place,
                });
            }
            Ok(FileKind::Folder | FileKind::Empty | FileKind::Other) => {}
            Err(error) => {
                if !self.search.problems.iter().any(|known| known.path == path) {
                    self.search.skip(path, ProblemKind::Exe(error.kind()));
                }
            }
        }
        Ok(())
    }
}

/// A search for the game folders that name one exe.
struct FolderHunt<'h, 'c> {
    search: &'h mut Search<'c>,
    exe_name: &'h OsStr,
    /// The folders whose config was read.
    settled: HashSet<PathBuf>,
    found: Vec<FoundFolder>,
    looked_in: Vec<PathBuf>,
}

impl<'h, 'c> FolderHunt<'h, 'c> {
    fn new(search: &'h mut Search<'c>, exe_name: &'h OsStr) -> Self {
        Self {
            search,
            exe_name,
            settled: HashSet::new(),
            found: Vec::new(),
            looked_in: Vec::new(),
        }
    }

    /// The folders in a folder, each with its place.
    fn folders_in(
        &mut self,
        folder: &Path,
        place: FolderPlace,
    ) -> Result<Vec<(PathBuf, FolderPlace)>, Stop> {
        Ok(self
            .search
            .list(folder)?
            .folders()
            .map(|folder| (folder.to_path_buf(), place))
            .collect())
    }

    /// Looks at a folder's config under its usual name.
    fn look_at_exact(&mut self, folder: &Path, place: FolderPlace) -> Result<(), Stop> {
        if !self.settled.contains(folder)
            && let Some(config) = self.search.exact_config(folder)?
        {
            self.settle(folder, place, config)?;
        }
        Ok(())
    }

    /// Reads a folder's entries, and its config under a name in other letters.
    fn look_through(&mut self, folder: &Path, place: FolderPlace) -> Result<Rc<Listing>, Stop> {
        let listing = self.search.list(folder)?;
        if listing.is_whole {
            self.looked_in.push(folder.to_path_buf());
        }
        if !self.settled.contains(folder)
            && let Some(config) = self.search.listed_config(folder)?
        {
            self.settle(folder, place, config)?;
        }
        Ok(listing)
    }

    /// Keeps a folder whose config names the exe. A name that came with a path
    /// counts only for an exe below the folder.
    fn settle(&mut self, folder: &Path, place: FolderPlace, config: Config) -> Result<(), Stop> {
        self.settled.insert(folder.to_path_buf());
        match config {
            Ok(names) => {
                if names.iter().any(|name| {
                    (place.holds_exe() || !holds_path(name))
                        && same_name(OsStr::new(base_name(name)), self.exe_name)
                }) {
                    colon(folder)?;
                    self.found.push(FoundFolder {
                        path: folder.to_path_buf(),
                        place,
                    });
                }
            }
            Err(problem) => self.search.skip(folder, ProblemKind::Config(problem)),
        }
        Ok(())
    }
}

/// Whether two names are the same, ignoring upper and lower case.
pub(super) fn same_name(left: &OsStr, right: &OsStr) -> bool {
    left == right
        || left
            .to_str()
            .zip(right.to_str())
            .is_some_and(|(left, right)| folded(left) == folded(right))
}

/// A name as Unix compares names: in the case the drive ignores, with the final sigma folded into
/// the middle one, and on macOS composed, because a macOS drive finds a letter stored decomposed
/// under its composed form.
#[cfg(not(windows))]
fn folded(name: &str) -> String {
    let lower: String = name
        .chars()
        .flat_map(char::to_lowercase)
        .map(|letter| {
            if letter == '\u{3c2}' {
                '\u{3c3}'
            } else {
                letter
            }
        })
        .collect();
    #[cfg(target_os = "macos")]
    {
        use unicode_normalization::UnicodeNormalization as _;
        lower.nfc().collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        lower
    }
}

/// A name as Windows compares names: by each letter's simple single-letter upper case, which maps
/// a capital, a middle and a final sigma together and keeps a letter whose upper case is several
/// letters apart distinct.
#[cfg(windows)]
fn folded(name: &str) -> String {
    name.chars()
        .map(|letter| {
            let mut upper = letter.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => letter,
            }
        })
        .collect()
}

/// The file name part of a config name, which may be a Windows or POSIX path.
fn base_name(wanted: &str) -> &str {
    wanted.rsplit(['\\', '/']).next().unwrap_or(wanted)
}

/// Whether a config name carries a path.
fn holds_path(wanted: &str) -> bool {
    wanted.contains(['\\', '/'])
}

fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// What a path is, as far as a pick needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Folder,
    Empty,
    /// A file that starts with `MZ`.
    Program,
    /// Any other file, a link, a pipe or a device.
    Other,
}

/// Looks at a path, reading no more than its first two bytes. Only a regular
/// file whose bytes are on this computer is opened: opening a pipe would wait
/// for its other end, and reading a cloud file would download it.
fn file_kind(path: &Path) -> io::Result<FileKind> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_file() && metadata.len() > 0 && is_offline(&metadata) {
        return Err(offline());
    }
    kind_of(path, &metadata)
}

/// [`file_kind`] of a path the person chose to play, whose first two bytes are read also where a
/// cloud drive keeps them: the game's start asks the drive for them anyway.
fn fetched_kind(path: &Path) -> io::Result<FileKind> {
    kind_of(path, &fs::symlink_metadata(path)?)
}

/// What a path is by its metadata, opening only a regular file that is not empty.
fn kind_of(path: &Path, metadata: &fs::Metadata) -> io::Result<FileKind> {
    if metadata.is_dir() {
        return Ok(FileKind::Folder);
    }
    if !metadata.is_file() {
        return Ok(FileKind::Other);
    }
    if metadata.len() == 0 {
        return Ok(FileKind::Empty);
    }
    let mut head = [0_u8; 2];
    match File::open(path)?.read_exact(&mut head) {
        Ok(()) if head == MZ => Ok(FileKind::Program),
        Ok(()) => Ok(FileKind::Other),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(FileKind::Other),
        Err(error) => Err(error),
    }
}

/// Whether the system keeps the file's bytes elsewhere, so that reading them asks a cloud drive
/// or an archive for them first.
#[cfg(windows)]
fn is_offline(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    metadata.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(unix)]
fn is_offline(_metadata: &fs::Metadata) -> bool {
    false
}

/// What a file whose bytes lie elsewhere answers in place of being read: reading would wait for
/// them to come.
fn offline() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "the file's bytes are not on this computer",
    )
}
