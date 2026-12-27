//! What the data folder takes, part by part, and the clearing of what a start does not need.
//!
//! The parts cover the whole data folder, and every entry belongs to exactly one. On Windows,
//! which has neither Proton nor a Windows folder, the folders behind those count as
//! [`Part::DownloadedUpdates`] and a clear frees them:
//!
//! - [`Part::GameData`]: `game/data/`, `save-store/`, `game/joined/`, mods, the versions of larp
//!   and of each installed build that a next start or its way back uses, their helpers, and
//!   everything no other part names.
//! - [`Part::Proton`]: the Proton builds SixStar downloaded, umu's runtime and `game/umu/`.
//! - [`Part::WindowsFolder`][]: `game/prefix/`.
//! - [`Part::ShaderCache`]: `game/cache/`, one per build, NVIDIA's own included.
//! - [`Part::DownloadedUpdates`]: versions no start and no way back uses, the prepared larp
//!   folders of those versions, the launcher versions SixStar downloaded, and parts of downloads
//!   that were cut.
//! - [`Part::Logs`][]: `logs/`.
//!
//! A size is what `du`'s byte count gives for the folders behind the part: files count their
//! bytes, folders none, a link counts its own entry and is not followed, and a file with two names
//! counts once.
//!
//! Only [`Clearable::ShaderCache`], [`Clearable::DownloadedUpdates`] and [`Clearable::Logs`] can
//! be cleared. A clear refuses while a game, setup, mod or save operation holds the data folder,
//! holds the game lock for its whole length, clearing downloads also holds the builds' claim, and
//! the caller's [`DataFolder`] claim keeps other launchers away. What counts as unused is asked of
//! the code that picks the files of a start; when that cannot be told, nothing is cleared. Links
//! are never followed, and what cannot be removed stays where it is and is named with its reason.
//!
//! Of the downloads only what SixStar made itself goes: a version by the record beside its files,
//! an unpacking without one only inside the work folder of a download, whose other files go by
//! their names, and in a prepared larp folder the links into the tools and the second names of
//! their files. Everything else there is [`Part::GameData`] and stays. A version and a prepared
//! folder get a name no start looks for before they lose their first file, so a clear that stops
//! anywhere leaves nothing half that a start takes for whole, and the next clear goes on with it.

mod below;
mod clear;
mod prepared;
mod scan;
mod usage;

#[cfg(windows)]
pub(super) use prepared::{Own, same_bytes};

use std::io;
use std::path::{Path, PathBuf};

use crate::engine::fetch::Cancel;
use crate::engine::hardware::Card;
use crate::engine::state::{DataFolder, Settings};
use crate::engine::update::Updates;

/// The folders of the data folder layout the parts name. `setup` states the same layout for the
/// files a start makes.
pub(super) const GAME: &str = "game";
pub(super) const TOOLS: &str = "tools";
pub(super) const LOGS: &str = "logs";
pub(super) const CACHE: &str = "cache";
pub(super) const PREFIX: &str = "prefix";
pub(super) const UMU: &str = "umu";

/// One of the parts of the data folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    GameData,
    Proton,
    WindowsFolder,
    ShaderCache,
    DownloadedUpdates,
    Logs,
}

impl Part {
    /// Every part this system has, in the order a measurement lists them. Windows has neither
    /// Proton nor a Windows folder: what an older start left of those counts as downloads there.
    #[cfg(target_os = "linux")]
    pub const ALL: &'static [Self] = &[
        Self::GameData,
        Self::Proton,
        Self::WindowsFolder,
        Self::ShaderCache,
        Self::DownloadedUpdates,
        Self::Logs,
    ];
    /// Every part this system has, in the order a measurement lists them.
    #[cfg(windows)]
    pub const ALL: &'static [Self] = &[
        Self::GameData,
        Self::ShaderCache,
        Self::DownloadedUpdates,
        Self::Logs,
    ];

    /// The clearable kind this part clears as, if it has a CLEAR control.
    #[must_use]
    pub fn clearable(self) -> Option<Clearable> {
        match self {
            Self::ShaderCache => Some(Clearable::ShaderCache),
            Self::DownloadedUpdates => Some(Clearable::DownloadedUpdates),
            Self::Logs => Some(Clearable::Logs),
            Self::GameData | Self::Proton | Self::WindowsFolder => None,
        }
    }
}

/// A part whose clearable files can be cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Clearable {
    ShaderCache,
    DownloadedUpdates,
    Logs,
}

impl Clearable {
    /// Every clearable part.
    pub const ALL: [Self; 3] = [Self::ShaderCache, Self::DownloadedUpdates, Self::Logs];

    /// The part this clears.
    #[must_use]
    pub fn part(self) -> Part {
        match self {
            Self::ShaderCache => Part::ShaderCache,
            Self::DownloadedUpdates => Part::DownloadedUpdates,
            Self::Logs => Part::Logs,
        }
    }
}

/// What tells a measurement or a clear what a next start or its way back uses.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The signed list in use; `None` when no list is loaded, and then the next start's files
    /// cannot be told.
    pub updates: Option<&'a Updates>,
    pub card: Option<&'a Card>,
    pub settings: &'a Settings,
}

/// What one part takes in the data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartSize {
    pub part: Part,
    pub bytes: u64,
    /// The installed managed builds under [`Part::GameData`], each with the bytes of its own
    /// version's folder; empty for every other part.
    pub builds: Vec<BuildSize>,
}

/// One installed managed build under [`Part::GameData`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildSize {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The repository of the link a larp comes from, when it is one from a person's repository:
    /// its host, owner and repository keep it apart from the official larp and from another
    /// link's larp of the same version.
    pub repository: Option<String>,
    /// The bytes of the installed version's own folder, as `du` counts them.
    pub bytes: u64,
}

/// The sizes of the parts of one data folder, as this system has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measured {
    /// The data folder measured.
    pub folder: PathBuf,
    /// One entry per [`Part::ALL`], in that order.
    pub parts: Vec<PartSize>,
    /// The total across the six, equal to `du` of the whole data folder.
    pub total: u64,
}

impl Measured {
    /// The bytes counted for `part`.
    #[must_use]
    pub fn bytes(&self, part: Part) -> u64 {
        self.parts
            .iter()
            .find(|size| size.part == part)
            .map_or(0, |size| size.bytes)
    }
}

/// How far a measurement is: one part's bytes so far and those of all parts. At most ten come a
/// second, and at the end one more for each part whose last figure was not told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// The part `bytes` is of.
    pub part: Part,
    /// The bytes counted so far for `part`.
    pub bytes: u64,
    /// The bytes counted so far across every part.
    pub total: u64,
}

/// What a clear did and what it left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleared {
    /// The bytes removed, as the measurement counts them.
    pub freed: u64,
    /// What could not be removed and why, each path below the data folder.
    pub stayed: Vec<Stayed>,
}

/// An entry the clear left in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stayed {
    /// The entry's path below the data folder.
    pub path: PathBuf,
    pub why: Reason,
}

/// Why an entry stayed in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// A link where files or a folder belong was not followed or removed.
    Link,
    /// A file or other entry lies where a folder belongs.
    NotAFolder,
    /// A folder or other entry lies where a file belongs.
    NotAFile,
    /// A version's record file is there but cannot be read: damaged, or written by a newer
    /// SixStar, so the folder cannot be told from one a start uses.
    UnreadableRecord,
    /// The system refused access to it.
    PermissionDenied,
    /// Another program holds it open.
    InUse,
    /// The system gave another reason.
    Other(io::ErrorKind),
}

/// Why a measurement or a clear did not happen.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cancelled")]
    Cancelled,
    #[error("another game or operation is using this data folder")]
    Busy,
    #[error("cannot tell which files the next start uses: there is no signed list")]
    NoList,
    #[error("cannot tell which files the next start uses: {0}")]
    Usage(#[source] crate::engine::builds::StartError),
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

/// Counts the parts of `data_folder`.
///
/// Blocks until it ended, so it belongs on a thread of its own; `report` is called on that thread
/// as it goes. A cancel ends it within a checked entry. A file that vanishes meanwhile is no
/// error. Reads, and changes nothing.
///
/// # Errors
///
/// [`Error::Cancelled`] when `cancel` ends it, and [`Error::File`] when a folder or entry cannot
/// be read.
pub fn measure(
    data_folder: &Path,
    context: &Context<'_>,
    cancel: &Cancel,
    report: &mut dyn FnMut(Progress),
) -> Result<Measured, Error> {
    scan::measure(data_folder, context, cancel, report)
}

/// Clears the clearable files of `part`, holding the game lock for its whole length.
///
/// What cannot be removed stays in place and is named in [`Cleared::stayed`], while the rest goes.
/// A link is never followed. A version whose record file is there and cannot be read is not
/// cleared and stays with [`Reason::UnreadableRecord`]. A missing folder clears nothing and frees
/// zero bytes.
///
/// # Errors
///
/// [`Error::Busy`] while a game or another operation holds the data folder, a clear of downloads
/// also while a build install or removal holds the tools folder, and [`Error::NoList`] or
/// [`Error::Usage`] when [`Clearable::DownloadedUpdates`] cannot tell which files a start or its
/// way back uses.
pub fn clear(data: &DataFolder, part: Clearable, context: &Context<'_>) -> Result<Cleared, Error> {
    clear::clear(data, part, context)
}
