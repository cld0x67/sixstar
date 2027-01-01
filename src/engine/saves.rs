//! A title, its shared or private progress, and the backups of both. The data claim excludes other
//! launchers, a turn excludes jobs of this launcher, and the game lock excludes a surviving game.

mod archive;
#[cfg(test)]
mod harness;
#[cfg(any(target_os = "linux", windows))]
mod held;
mod named;
mod store;
mod switch;
mod tree;
pub(crate) mod xbox;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use super::builds;
use super::fetch::{Sha256, is_plain_name};
use super::find::{self, ConfigProblem};
use super::launch::lock::GameLock;
use super::setup::Files;
use super::state::{DataFolder, Settings};
use super::update::Updates;
pub use archive::ArchiveError;
pub(crate) use archive::{MAX_ENTRIES, MAX_FOLDERS, MAX_UNPACKED, save_file};
#[cfg(any(target_os = "linux", windows))]
pub(crate) use held::Held;
#[cfg(any(target_os = "linux", windows))]
pub(crate) use named::end_deleted_private_saves;
pub(crate) use named::has_visible_name;
pub use named::{NamedSet, NamedSource};
pub use store::{Backup, Kind};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use switch::tests::safety::fail_at;
#[cfg(test)]
pub(crate) use switch::tests::safety::{Step, during};
pub use tree::FileSeen;
use tree::Tree;
pub(crate) use tree::{
    Disk, file_or_missing, lock_file, lock_matches, prepare_folder, require_folder, root_id,
};
#[cfg(windows)]
pub(crate) use tree::{is_in_use, is_sharing_violation, while_in_use};

type Result<T> = std::result::Result<T, Error>;
pub(super) type SetResult<T> = std::result::Result<T, SetError>;

/// Which set an import, a copy or an export reads, or a move writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source<'a> {
    Shared,
    Own(&'a Build),
    Named(&'a NamedSet),
    Backup(&'a Backup),
}

/// Where a named set goes when it is moved into play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Shared,
    Own,
}

/// Why a chosen import source could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceProblem {
    Missing,
    Unreadable,
    Changed,
    Link,
    OtherDrive,
}

#[derive(Debug, thiserror::Error)]
pub enum SetError {
    #[error(transparent)]
    Saves(#[from] Error),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error("a named set already has that name")]
    NameTaken,
    #[error("a set name is 1 to 80 characters with no control characters")]
    BadName,
    #[error("the path must be a full path")]
    Path,
    #[error("the export destination is a folder: {}", path.display())]
    DestinationFolder { path: PathBuf },
    #[error("the export destination is a link or special file: {}", path.display())]
    DestinationLink { path: PathBuf },
    #[error("the folder to export into was not found: {}", path.display())]
    DestinationMissing { path: PathBuf },
    #[error("the folder to export into cannot be written: {}", path.display())]
    DestinationUnwritable { path: PathBuf },
    /// `file` is what lies there: an export that is told of it may replace it.
    #[error("a file already exists at {}", path.display())]
    DestinationExists { path: PathBuf, file: FileSeen },
    #[error("the import source cannot be read: {}", path.display())]
    Source {
        path: PathBuf,
        problem: SourceProblem,
    },
    /// A refusal at a save-store folder the page names, such as the set a move goes into or the
    /// store itself.
    #[error("{error}")]
    InSet { folder: PathBuf, error: Error },
}

impl SetError {
    /// The save error this refusal is about, when it has one.
    #[must_use]
    pub fn save_error(&self) -> Option<&Error> {
        match self {
            Self::Saves(error) | Self::InSet { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// Tags an error at the save store `base` so a page names that folder instead of a set's.
pub(super) fn at_store(base: &Path, error: Error) -> SetError {
    if error.interrupted().is_none()
        && matches!(error, Error::File(_) | Error::Unsafe | Error::Recovery)
    {
        SetError::InSet {
            folder: base.to_owned(),
            error,
        }
    } else {
        SetError::Saves(error)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("another game or save operation is using this folder")]
    Busy,
    #[error("choose the game folder and exe first")]
    NotChosen,
    #[error(
        "the saves selected for this build are missing; restore a backup or choose shared saves in Saves"
    )]
    Missing,
    #[error("there is no progress to copy yet")]
    Empty,
    #[error("the selected saves changed; open Saves again")]
    Changed,
    #[error("a save folder contains a link or an unsafe entry")]
    Unsafe,
    #[error("the files do not match the backup")]
    Integrity,
    #[error("an interrupted restore needs attention in Saves")]
    Recovery,
    #[error("a file in the save set cannot be removed: {0}")]
    Removal(#[source] io::Error),
    #[error("some files could not be removed and are left in place: {0}")]
    Left(#[source] io::Error),
    #[error("the game config cannot identify the saves: {0}")]
    Config(#[from] ConfigProblem),
    #[error("cannot access the save files: {0}")]
    File(#[from] io::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Interrupted {
    /// The restored saves count, although what the restore left behind could not be removed.
    #[error("restore verified; cleanup is pending")]
    Cleanup,
    #[error("restore failed; the previous saves are back")]
    RolledBack,
}

#[derive(Debug, thiserror::Error)]
#[error("{decision}: {source}")]
struct Failure {
    decision: Interrupted,
    source: Error,
}

/// A safety backup that failed, with the backups folder it was to be written into.
#[derive(Debug)]
struct BackupFailed {
    folder: PathBuf,
    error: io::Error,
}

impl std::fmt::Display for BackupFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "cannot write the backup in {}: {}",
            self.folder.display(),
            self.error
        )
    }
}

impl std::error::Error for BackupFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

impl Error {
    fn after(self, decision: Interrupted) -> Self {
        Self::File(io::Error::other(Failure {
            decision,
            source: self,
        }))
    }

    /// Marks a file error of the safety backup before a different version starts with the backups
    /// folder it was to be written into. Any other error, and an interrupted operation's, stays
    /// as it is.
    fn during_backup(self, folder: &Path) -> Self {
        match self {
            Self::File(error)
                if error
                    .get_ref()
                    .is_none_or(|inner| inner.downcast_ref::<Failure>().is_none()) =>
            {
                let kind = error.kind();
                Self::File(io::Error::new(
                    kind,
                    BackupFailed {
                        folder: folder.to_owned(),
                        error,
                    },
                ))
            }
            other => other,
        }
    }

    pub(crate) fn interrupted(&self) -> Option<Interrupted> {
        let Self::File(error) = self else {
            return None;
        };
        Some(error.get_ref()?.downcast_ref::<Failure>()?.decision)
    }

    /// What stopped an interrupted operation, such as the change a cleanup has pending.
    pub(crate) fn blocked_by(&self) -> Option<&Self> {
        let Self::File(error) = self else {
            return None;
        };
        Some(&error.get_ref()?.downcast_ref::<Failure>()?.source)
    }

    /// The backups folder a failed safety backup was to be written into.
    pub(crate) fn backup_folder(&self) -> Option<&Path> {
        let Self::File(error) = self else {
            return None;
        };
        Some(&error.get_ref()?.downcast_ref::<BackupFailed>()?.folder)
    }

    #[cfg(test)]
    pub(crate) fn interrupted_after(source: Self, decision: Interrupted) -> Self {
        source.after(decision)
    }
}

/// The name and version travel with a backup even after removal from the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub id: Option<String>,
    pub name: String,
    pub version: String,
    /// The repository the larp comes from, when it is the larp of a person's own repository: so
    /// a backup names its host, owner and repository and is never taken for the official larp's.
    /// A backup made before the field existed has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

impl Build {
    /// The version of a build that is no longer installed when its saves are backed up.
    pub(crate) const UNKNOWN: &'static str = "unknown";

    /// The build as one line: `<name> (<host>/<owner>)` for the larp of a person's own
    /// repository, the name alone for a build of the list or the official larp.
    pub(crate) fn one_line(&self) -> String {
        match &self.repository {
            Some(repository) => builds::own_label(repository),
            None => self.name.clone(),
        }
    }

    /// The build as a person reads it: its one-line name, with its version where that is known.
    pub(crate) fn label(&self) -> String {
        let name = self.one_line();
        if self.version == Self::UNKNOWN {
            name
        } else {
            format!("{name} {}", self.version)
        }
    }

    /// Whether `other` names the same build and version, whatever repository was recorded: a
    /// backup made before a build carried its repository still protects the saves.
    fn same_as(&self, other: &Self) -> bool {
        self.id == other.id && self.name == other.name && self.version == other.version
    }

    pub fn official(version: &str) -> Self {
        Self {
            id: None,
            name: "larp".into(),
            version: version.to_owned(),
            repository: None,
        }
    }

    pub fn chosen(files: &Files, updates: &Updates) -> Self {
        if let Some(installed) = &files.build {
            let name = if builds::is_repository_larp(installed) {
                builds::LARP.to_owned()
            } else {
                let listed = updates.with_lists(|lists| {
                    let mut builds = lists.current().builds.iter();
                    let build = builds.find(|build| build.id == installed.id)?;
                    Some(build.name.clone())
                });
                listed
                    .or_else(|| builds::installed_name(installed))
                    .unwrap_or_else(|| installed.id.clone())
            };
            return Self {
                id: Some(builds::installed_saves_id(installed)),
                name,
                version: installed.version.clone(),
                repository: None,
            };
        }
        #[cfg(target_os = "linux")]
        let version = files.larp.version.as_str();
        #[cfg(windows)]
        let version = files
            .larp
            .as_ref()
            .expect("an official start has larp's package")
            .version
            .as_str();
        Self::official(version)
    }

    fn validate(&self) -> Result<()> {
        if self.id.as_deref().is_some_and(|id| !valid_id(id))
            || !is_plain_name(&self.version)
            || self.name.is_empty()
            || self.name.chars().count() > 64
            || self.name.chars().any(char::is_control)
            || self
                .repository
                .as_deref()
                .is_some_and(|repository| !super::list::is_repository_link(repository))
        {
            return Err(Error::Unsafe);
        }
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    is_plain_name(id)
        && id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
}

/// Distinct even on a case-insensitive drive, and never a device name.
pub(crate) fn key(build: Option<&str>) -> String {
    use std::fmt::Write as _;
    let Some(id) = build else {
        return "larp".to_owned();
    };
    let mut name = String::from("build-");
    for byte in id.bytes() {
        write!(name, "{byte:02x}").expect("writing to a string");
    }
    name
}

fn stored_id(root: &Path) -> Result<String> {
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Error::Unsafe)?;
    if name == "larp" {
        return Ok(String::new());
    }
    let hex = name.strip_prefix("build-").ok_or(Error::Unsafe)?;
    let (pairs, []) = hex.as_bytes().as_chunks::<2>() else {
        return Err(Error::Unsafe);
    };
    let bytes = pairs
        .iter()
        .map(|pair| {
            let pair = std::str::from_utf8(pair).map_err(|_| Error::Unsafe)?;
            u8::from_str_radix(pair, 16).map_err(|_| Error::Unsafe)
        })
        .collect::<Result<Vec<_>>>()?;
    let id = String::from_utf8(bytes).map_err(|_| Error::Unsafe)?;
    if !valid_id(&id) || key(Some(&id)) != name {
        return Err(Error::Unsafe);
    }
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    title: u32,
    private: bool,
    build: Option<String>,
}

impl Set {
    fn root(&self, data: &Path) -> PathBuf {
        if self.private {
            base(data, self.title)
                .join("sets")
                .join(key(self.build.as_deref()))
        } else {
            data.join("game/data")
        }
    }

    fn path(&self, data: &Path) -> PathBuf {
        self.root(data).join(format!("{:08X}", self.title))
    }

    /// Whether [`Self::path`] gives `path` for some title and build, which is where a game plays.
    /// Backups, named sets and unfinished work lie elsewhere in the store.
    fn is_played(data: &Path, path: &Path) -> bool {
        let parts = path
            .strip_prefix(data)
            .ok()
            .and_then(|below| below.iter().map(OsStr::to_str).collect::<Option<Vec<_>>>());
        matches!(
            parts.as_deref(),
            Some(["game", "data", _] | ["save-store", _, "sets", _, _])
        )
    }

    /// Every build plays the shared set, and a private one belongs to its build alone.
    fn owns(&self, backup: &Backup) -> bool {
        backup.private == self.private && (!self.private || backup.build.id == self.build)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn private_mount(store: &Path, path: &Path) -> bool {
    let Some(sets) = path.parent() else {
        return false;
    };
    let Some(title) = sets.parent() else {
        return false;
    };
    title.parent() == Some(store)
        && title
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.len() == 8
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
            })
        && sets.ends_with("sets")
        && stored_id(path).is_ok()
        && require_folder(store, path).is_ok()
}

fn base(data: &Path, title: u32) -> PathBuf {
    data.join("save-store").join(format!("{title:08X}"))
}

/// The date of `seconds` as the backup list and archive records write it.
pub(crate) fn date(seconds: u64) -> String {
    store::date(seconds)
}

/// The saves id of the own build `settings` names and its repository, when that own build is
/// the build `build` names.
fn linked_repository(settings: &Settings, build: Option<&str>) -> Option<(String, String)> {
    let id = build.filter(|id| builds::is_own_id(id))?;
    let entry = settings.own_builds.find_id(id)?;
    Some((id.to_owned(), entry.repository.clone()))
}

/// The same immutable selection feeds the worker, the game start and its completion.
#[derive(Clone, Debug)]
pub struct Saves {
    disk: Arc<Disk>,
    data: DataFolder,
    game: PathBuf,
    exe: PathBuf,
    chosen: Option<PathBuf>,
    set: Set,
    /// The saves id of the larp from the person's link and its repository, when it is the build
    /// these saves belong to: backups made through this Saves record the repository.
    linked: Option<(String, String)>,
    /// The titles and builds the settings chose private saves for in this data folder when this
    /// Saves opened; an ended record waits while its build is still one of them.
    private_choices: Vec<(u32, Option<String>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recovery {
    Interrupted,
    RolledBack,
    Restored,
}

/// One build's own save set as [`Saves::inspect`] found it: its size, whether it holds saves and
/// the SHA-256 of its tree, which a delete takes as its receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnSet {
    /// The build's saves id: empty for larp's official release.
    pub build: String,
    pub bytes: u64,
    pub progress: bool,
    pub identity: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own that the page shows"
)]
pub struct Inventory {
    pub backups: Vec<Backup>,
    pub named: Vec<NamedSet>,
    pub stored: Vec<String>,
    pub recovered: bool,
    pub(crate) recovery: Option<Recovery>,
    pub missing: bool,
    pub progress: bool,
    /// The shared set's size and whether it holds saves, whichever set is chosen now.
    pub shared_bytes: u64,
    pub shared_progress: bool,
    /// Each build's own set that holds saves, in the order of `stored`.
    pub own: Vec<OwnSet>,
}

impl Saves {
    /// # Errors
    ///
    /// Refuses a missing selection or unreadable config instead of guessing a title.
    pub fn open(data: DataFolder, settings: &Settings) -> Result<Self> {
        let game = settings.game_folder.as_ref().ok_or(Error::NotChosen)?;
        let exe = settings.game_exe.as_ref().ok_or(Error::NotChosen)?;
        let title = find::title_id(game)?;
        let build = builds::saves_build_id(settings, data.path());
        let linked = linked_repository(settings, build.as_deref());
        let private = settings.uses_private_saves_for(data.path(), title, build.as_deref());
        if settings
            .data_folder
            .as_deref()
            .is_some_and(|path| !data.is_at(path))
        {
            return Err(Error::Changed);
        }
        if build.as_deref().is_some_and(|id| !valid_id(id)) {
            return Err(Error::Unsafe);
        }
        let private_choices = settings.private_saves_in(data.path());
        Ok(Self {
            disk: Arc::new(Disk::claimed(&data)?),
            data,
            game: game.clone(),
            exe: exe.clone(),
            chosen: settings.data_folder.clone(),
            set: Set {
                title,
                private,
                build,
            },
            linked,
            private_choices,
        })
    }

    /// `build` with the repository of the link the person named, when it is that link's larp:
    /// every backup and the version played record it, so it is never taken for the official
    /// larp's.
    fn with_repository(&self, build: &Build) -> Build {
        let mut named = build.clone();
        if named.repository.is_none()
            && let Some((id, repository)) = &self.linked
            && named.id.as_deref() == Some(id.as_str())
        {
            named.repository = Some(repository.clone());
        }
        named
    }

    pub fn id(&self) -> u32 {
        self.set.title
    }

    pub fn is_private(&self) -> bool {
        self.set.private
    }

    pub fn root(&self) -> PathBuf {
        self.set.root(self.data.path())
    }

    pub fn title(&self) -> PathBuf {
        self.set.path(self.data.path())
    }

    /// The folder the backups of this title are kept in.
    pub fn backups_folder(&self) -> PathBuf {
        self.base().join("backups")
    }

    fn base(&self) -> PathBuf {
        base(self.data.path(), self.id())
    }

    fn active(&self) -> Result<Option<Tree>> {
        let path = self.title();
        if self.disk.missing(&path)?.is_some() {
            return Ok(None);
        }
        Tree::read(&self.disk, &path).map(Some)
    }

    fn enter(&self) -> Result<(Turn, GameLock)> {
        let turn = Turn::take(&self.data)?;
        self.disk.begin()?;
        let lock = GameLock::acquire(self.disk.game_lock()?)?.ok_or(Error::Busy)?;
        if find::title_id(&self.game)? != self.id() {
            return Err(Error::Changed);
        }
        Ok((turn, lock))
    }

    /// # Errors
    ///
    /// Refuses a missing private set or unsafe tree. An unplayed shared title is fine.
    pub fn check(&self) -> Result<()> {
        let _held = self.enter()?;
        self.recover()?;
        self.require_progress()
    }

    fn require_progress(&self) -> Result<()> {
        let active = self.active()?;
        if self.is_private() && !active.is_some_and(|tree| tree.progress()) {
            return Err(Error::Missing);
        }
        Ok(())
    }

    /// Whether the set in play holds a story slot. The game's own `Player~…` and
    /// `SettingsProfileSettings~…` containers alone are no progress.
    ///
    /// # Errors
    ///
    /// Refuses while a game runs or the set cannot be read without links.
    pub fn has_story_slot(&self) -> Result<bool> {
        let _held = self.enter()?;
        self.recover()?;
        Ok(self.active()?.is_some_and(|tree| tree.has_story_slot()))
    }

    /// Writes `bytes` as `name` in the set in play's title folder when nothing of that name lies
    /// there; answers whether it wrote it. What is there is never replaced.
    ///
    /// # Errors
    ///
    /// Refuses while a game runs, a link or another entry at the name, or a folder that cannot be
    /// written.
    pub fn keep_file(&self, name: &str, bytes: &[u8]) -> Result<bool> {
        use std::io::Write as _;
        if !is_plain_name(name) {
            return Err(Error::Unsafe);
        }
        let _held = self.enter()?;
        self.recover()?;
        let folder = self.title();
        let path = folder.join(name);
        if self.disk.stat(&path)?.is_some() {
            return Ok(false);
        }
        self.disk.ensure(&folder)?;
        let mut file = self.disk.new_file(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        self.disk.sync_folder(&folder)?;
        Ok(true)
    }

    /// # Errors
    ///
    /// Refuses to open the list while a writer is active or recovery cannot finish safely.
    pub fn inspect(&self) -> Result<Inventory> {
        let _held = self.enter()?;
        let recovery = self.recover()?;
        let active = self.active()?;
        let progress = active.as_ref().is_some_and(Tree::progress);
        let (shared_progress, shared_bytes) = if self.is_private() {
            match self.measure_set(&self.shared().title()) {
                Ok(Some((bytes, _))) => (true, bytes),
                Ok(None) | Err(_) => (false, 0),
            }
        } else {
            match &active {
                Some(tree) if tree.progress() => (true, tree.size()?),
                _ => (false, 0),
            }
        };
        let backups = self.backups()?;
        let named = self.named_sets()?;
        let mut stored = Vec::new();
        let mut own = Vec::new();
        let sets = self.base().join("sets");
        if self.disk.missing(&sets)?.is_none() {
            for root in self.disk.children(&sets)? {
                // Whatever has no build's name is a person's own.
                let Ok(id) = stored_id(&root) else {
                    continue;
                };
                let title = root.join(format!("{:08X}", self.id()));
                match self.measure_own(&root, &title) {
                    Ok(None) => {}
                    Ok(Some((bytes, identity))) => {
                        stored.push(id.clone());
                        own.push(OwnSet {
                            build: id,
                            bytes,
                            progress: true,
                            identity,
                        });
                    }
                    // A damaged or unreadable set is there too; only a start on that very set
                    // refuses it.
                    Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {
                        stored.push(id.clone());
                        own.push(OwnSet {
                            build: id,
                            bytes: 0,
                            progress: true,
                            identity: String::new(),
                        });
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        stored.sort();
        own.sort_by(|one, other| one.build.cmp(&other.build));
        Ok(Inventory {
            backups,
            named,
            stored,
            recovered: recovery.is_some(),
            recovery,
            missing: self.is_private() && !progress,
            progress,
            shared_bytes,
            shared_progress,
            own,
        })
    }

    /// Whether the set at `title` holds saves and, if it does, its size and the SHA-256 of its
    /// tree.
    fn measure_set(&self, title: &Path) -> Result<Option<(u64, String)>> {
        if self.disk.missing(title)?.is_some() {
            return Ok(None);
        }
        let tree = Tree::read(&self.disk, title)?;
        if !tree.progress() {
            return Ok(None);
        }
        Ok(Some((tree.size()?, tree.digest()?.to_string())))
    }

    /// A build's own set under its build folder `root`, with the title folder `title` inside it:
    /// its size, whether it holds saves and the SHA-256 of the folder a delete removes whole.
    fn measure_own(&self, root: &Path, title: &Path) -> Result<Option<(u64, String)>> {
        if self.disk.missing(root)?.is_some() {
            return Ok(None);
        }
        let tree = Tree::read(&self.disk, root)?;
        let Some(inside) = title.strip_prefix(root).ok().and_then(Path::to_str) else {
            return Err(Error::Unsafe);
        };
        let inside = Path::new(inside);
        let mut progress = false;
        let mut bytes = 0_u64;
        for (path, stamp) in &tree.0 {
            let Ok(relative) = path.strip_prefix(inside) else {
                continue;
            };
            if let Some(stamp) = stamp {
                bytes = bytes.checked_add(stamp.bytes).ok_or(Error::Integrity)?;
                if relative.starts_with("saves") && relative != Path::new("saves") {
                    progress = true;
                }
            }
        }
        if !progress {
            return Ok(None);
        }
        Ok(Some((bytes, tree.digest()?.to_string())))
    }

    /// The folder of `build`'s own set in this data folder, as a sentence that names it says.
    ///
    /// # Errors
    ///
    /// Refuses a build whose id or name is not valid.
    pub fn own_title(&self, build: &Build) -> Result<PathBuf> {
        build.validate()?;
        Ok(self
            .base()
            .join("sets")
            .join(key(build.id.as_deref()))
            .join(format!("{:08X}", self.id())))
    }

    #[must_use]
    pub fn shared(&self) -> Self {
        let mut shared = self.clone();
        shared.set.private = false;
        shared
    }

    /// # Errors
    ///
    /// Never replaces an existing private title. The settings change only after verification.
    pub fn separate(&self) -> Result<Self> {
        let _held = self.enter()?;
        self.recover()?;
        let mut private = self.clone();
        private.set.private = true;
        if let Some(existing) = private.active()? {
            if !existing.progress() {
                return Err(Error::Missing);
            }
        } else {
            let shared = self.shared();
            let tree = shared
                .active()?
                .filter(Tree::progress)
                .ok_or(Error::Empty)?;
            // A copy that is in place and whole is the person's set by now: the next look at the
            // saves finishes what the cleanup left. An uncertain one may still be rolled back.
            if let Err(error) = private.replace(&shared.title(), &tree, switch::Origin::Fresh)
                && (matches!(error, Error::Recovery)
                    || tree.verify(&self.disk, &private.title()).is_err())
            {
                return Err(error);
            }
        }
        Ok(private)
    }

    /// # Errors
    ///
    /// A late worker cannot select a set for a different build, game, or drive.
    pub fn select(&self, settings: &mut Settings) -> Result<()> {
        let same_folder = match (settings.data_folder.as_deref(), self.chosen.as_deref()) {
            (None, None) => true,
            (Some(now), Some(opened)) => self.data.is_at(now) && self.data.is_at(opened),
            _ => false,
        };
        if builds::saves_build_id(settings, self.data.path()) != self.set.build
            || settings.game_folder.as_ref() != Some(&self.game)
            || settings.game_exe.as_ref() != Some(&self.exe)
            || !same_folder
        {
            return Err(Error::Changed);
        }
        self.check()?;
        settings.choose_saves(
            self.data.path(),
            self.id(),
            self.set.build.as_deref(),
            self.is_private(),
        );
        Ok(())
    }

    /// # Errors
    ///
    /// Refuses while a game runs or recovery cannot finish. A damaged backup is left out.
    pub fn list(&self) -> Result<Vec<Backup>> {
        let _held = self.enter()?;
        self.recover()?;
        self.backups()
    }

    /// # Errors
    ///
    /// Refuses a stale build or a failed copy. An unplayed title needs no backup.
    pub fn backup(&self, build: &Build, kind: Kind) -> Result<Option<Backup>> {
        let _held = self.enter()?;
        self.recover()?;
        self.save(&self.with_repository(build), kind)
    }

    /// # Errors
    ///
    /// A new version cannot run until any existing saves are protected. The version is recorded
    /// separately, after the child starts, never after a mere plan or failed spawn.
    pub fn before(&self, build: &Build, automatic: bool) -> Result<Session> {
        let (turn, lock) = self.enter()?;
        self.recover()?;
        self.require_progress()?;
        let build = &self.with_repository(build);
        self.validate(build)?;
        let path = self.played();
        let previous =
            if self.disk.missing(tree::parent(&path)?)?.is_none() && self.disk.file(&path)? {
                match self.disk.load::<Build>(&path) {
                    Ok((played, _)) => Some(played),
                    // A record nobody can read protects nothing: copy the saves again.
                    Err(Error::Integrity | Error::File(_)) => None,
                    Err(error) => return Err(error),
                }
            } else {
                None
            };
        if previous
            .as_ref()
            .is_none_or(|old| old.id != build.id || old.version != build.version)
            && !self
                .protected_for(build)
                .map_err(|error| error.during_backup(&self.backups_folder()))?
        {
            self.save(build, Kind::BeforeVersion)
                .map_err(|error| error.during_backup(&self.backups_folder()))?;
        }
        // The title can change while the backup is being made. Only a game that has already
        // started may finish on the original selection after a config change.
        if find::title_id(&self.game)? != self.id() {
            return Err(Error::Changed);
        }
        Ok(Session {
            saves: self.clone(),
            build: build.clone(),
            automatic,
            others: if automatic {
                self.other_titles()
            } else {
                BTreeSet::new()
            },
            lock: lock.release()?,
            _turn: turn,
        })
    }

    /// The folders of every title beside this one. One that cannot be read is left out: it is no
    /// reason to refuse a start.
    fn other_titles(&self) -> BTreeSet<tree::Identity> {
        let title = self.title();
        let beside = self.disk.children(&self.root()).unwrap_or_default();
        let mut others = self.disk.folders(beside);
        // Not by its name: a drive that ignores case can spell it another way.
        for own in self.disk.folders(vec![title]) {
            others.remove(&own);
        }
        others
    }

    fn validate(&self, build: &Build) -> Result<()> {
        build.validate()?;
        if self.set.build != build.id {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn played(&self) -> PathBuf {
        let folder = if self.is_private() {
            "private"
        } else {
            "shared"
        };
        self.base()
            .join("played")
            .join(folder)
            .join(key(self.set.build.as_deref()))
    }
}

#[derive(Debug)]
struct Turn(Arc<AtomicBool>);

impl Turn {
    fn take(data: &DataFolder) -> Result<Self> {
        let busy = data.save_turn()?;
        if busy.swap(true, Ordering::AcqRel) {
            return Err(Error::Busy);
        }
        Ok(Self(busy))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Held across the handoff to the game and from its exit through the last backup.
#[derive(Debug)]
pub struct Session {
    saves: Saves,
    build: Build,
    automatic: bool,
    /// The folders of the other titles beside this one when the game started.
    others: BTreeSet<tree::Identity>,
    lock: std::fs::File,
    _turn: Turn,
}

impl Session {
    /// The build this start protects and records, with its repository when it is an own build.
    pub fn build(&self) -> &Build {
        &self.build
    }

    /// # Errors
    ///
    /// A failed record leaves the next start subject to the same protection.
    pub fn started(&self) -> Result<()> {
        let path = self.saves.played();
        let disk = &self.saves.disk;
        disk.ensure(tree::parent(&path)?)?;
        let temp = path.with_extension("new");
        disk.remove_file(&temp)?;
        disk.record(&temp, &self.build)?;
        disk.replace_file(&temp, &path)
    }

    /// The backup after the game, or `None` where none is due: automatic ones are off, there is no
    /// progress, or the newest backup of this save set holds the very same files.
    ///
    /// # Errors
    ///
    /// Only a confirmed exit permits a backup. Never re-resolve the person's current selection.
    pub fn ended(self) -> Result<Option<Backup>> {
        if !self.automatic {
            return Ok(None);
        }
        let _lock = GameLock::acquire(self.lock)?.ok_or(Error::Busy)?;
        // A game may delete its folders and make them anew, so what they were before it says
        // nothing now. Only another title's in their place is no progress of this one.
        self.saves.disk.begin()?;
        let now = self.saves.disk.folders(vec![self.saves.title()]);
        if !now.is_disjoint(&self.others) {
            return Err(Error::Changed);
        }
        self.saves.recover()?;
        if self.saves.is_backed_up()? {
            return Ok(None);
        }
        self.saves.save(&self.build, Kind::AfterGame)
    }
}
