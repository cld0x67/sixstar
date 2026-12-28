//! Installed packages live outside the loader's search path. The index and the links
//! that expose just the enabled files belong to the same generation.

mod files;
pub(super) mod publish;
mod tools;
mod transaction;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fetch::{self, Cancel, Conduct, Progress, Sha256};
use super::launch::GameLock;
use super::list;
use super::state::DataFolder;
use files::{Contents, validate};
pub use tools::Tools;
use transaction::Transaction;
pub(super) use transaction::{gone, recover};

pub(super) use crate::engine::fetch::unpack::folded;
pub(super) use files::{Names, component, create, directory, open_file, path, same_origin};

const ROOT: &str = "tools/.mods";
const CURRENT: &str = "current";
const ACTIVE: &str = "active";
const INDEX: &str = "installed.json";
const PACKAGES: usize = 256;
/// The bytes a mod's name may have, which are those of a file's name.
const NAME: usize = 255;
/// The index format this launcher writes. An index of a higher one is a newer launcher's.
const FORMAT: u32 = 1;

/// Why an operation could not complete. Only a game lock can authorize a change.
///
/// A person can reach every file here with a file manager, so what they changed is named: the
/// file, the folder or the mod.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the game or another change is using this data folder")]
    Busy,
    #[error("cannot check the game lock: {0}")]
    GameState(#[source] io::Error),
    #[error("the selected files or the installation changed")]
    Changed,
    #[error("this mod is already installed")]
    Installed,
    #[error("another enabled mod owns one or more files")]
    Conflict,
    #[error("the build already owns {0:?}")]
    BuildConflict(String),
    #[error("a mod needs a .dll or .asi file at the top level")]
    NoLibrary,
    #[error("a mod path is unsafe or ambiguous")]
    Path,
    #[error("a mod exceeds the size, depth or entry limit")]
    Limit,
    #[error("a mod package is missing a file or contains an unsafe member")]
    Package,
    #[error("the records in tools/.mods are incomplete or damaged")]
    Store,
    #[error("the records in tools/.mods come from a newer launcher")]
    Newer,
    /// Where the game loads mods from, or beside the files this launcher keeps for one.
    #[error("{} is not from this launcher: move it out", .0.display())]
    Stray(PathBuf),
    #[error("the files of the listed mod {0:?} were changed: remove it and install it again")]
    Edited(String),
    #[error("the mod {name:?} has lost its file {file:?}: remove it and add it again")]
    Missing { name: String, file: String },
    #[error("{} is a link that cannot be followed", .0.display())]
    Linked(PathBuf),
    #[error("the link {} leads to {}, which is no folder", link.display(), target.display())]
    LostTools { link: PathBuf, target: PathBuf },
    #[error("the link tools leads to {}, which overlaps the game or the launcher's own folders", .0.display())]
    TakenTools(PathBuf),
    #[error("the tools folder was replaced or its link was changed meanwhile")]
    MovedTools,
    /// A `mods` folder a person made where the enabled mods have to go.
    #[error("{} is in the way of the enabled mods and not from this launcher", .0.display())]
    OwnFolder(PathBuf),
    #[error("the start folder {} was changed", .0.display())]
    Prepared(PathBuf),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Download(#[from] fetch::FetchError),
    #[error("cannot read or write the mod files: {0}")]
    File(#[source] io::Error),
}

impl Error {
    /// Whether what refused a start is still so, as far as a look tells that writes nothing. What a
    /// look cannot tell counts as unchanged.
    pub(crate) fn still_holds(&self, data: &Path) -> bool {
        let Ok(tools) = Tools::find(data) else {
            return true;
        };
        let any_on = |wanted: &dyn Fn(&Installed) -> bool| {
            transaction::read(&tools).map_or(true, |store| {
                let mut on = store.installed.iter().filter(|item| item.enabled);
                on.any(wanted)
            })
        };
        match self {
            Self::Missing { name, .. } | Self::Edited(name) => {
                any_on(&|item| item.name == *name && !transaction::loads(&tools, item))
            }
            // A build that has an entry `mods` of another kind takes no mod at all.
            Self::BuildConflict(name) => any_on(&|item| {
                let mut paths = item.contents.keys();
                folded(name) == folded("mods")
                    || paths.any(|path| {
                        let top = path.split('/').next().unwrap_or_default();
                        folded(top) == folded(name)
                    })
            }),
            Self::OwnFolder(path) => path.symlink_metadata().is_ok() && any_on(&|_| true),
            // In a start folder a file is mixed with nothing once every mod is off.
            Self::Stray(path) => {
                path.symlink_metadata().is_ok()
                    && (path.starts_with(tools.store()) || any_on(&|_| true))
            }
            Self::Linked(path) => path.is_symlink(),
            Self::LostTools { .. } => false,
            Self::TakenTools(place) => tools.path() == place,
            Self::Store => matches!(transaction::active(&tools), Err(Self::Store)),
            Self::Newer => matches!(transaction::read(&tools), Err(Self::Newer)),
            _ => true,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.downcast::<files::LinkAt>() {
            Ok(link) => Self::Linked(link.0),
            Err(error) => Self::File(error),
        }
    }
}

/// The complete installation in one data folder, in installation order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    /// An index from before the number has the first format.
    #[serde(default)]
    format: Format,
    installed: Vec<Installed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Format(u32);

impl Default for Format {
    fn default() -> Self {
        Self(FORMAT)
    }
}

/// A local package and a listed one never share an identity, even with the same name and id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installed {
    name: String,
    origin: Origin,
    slot: String,
    enabled: bool,
    contents: Contents,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Origin {
    Local,
    Listed { id: String, package: Sha256 },
}

/// A file in the blocked package and the mod already using its destination.
#[derive(Debug)]
pub struct Conflict<'a> {
    pub path: &'a str,
    pub owner: &'a Installed,
}

impl Installed {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_local(&self) -> bool {
        self.origin == Origin::Local
    }

    /// The package's own files, also while disabled.
    pub fn folder(&self, data: &DataFolder) -> PathBuf {
        data.path().join(ROOT).join(&self.slot)
    }

    pub(crate) fn matches(&self, entry: &list::Mod) -> bool {
        self.origin.matches_entry(entry)
    }

    pub(crate) fn slot(&self) -> &str {
        &self.slot
    }
}

fn kind_name(kind: list::Kind) -> &'static str {
    match kind {
        list::Kind::Plain => "plain",
        list::Kind::Zip => "zip",
        list::Kind::Tar => "tar",
        list::Kind::TarGz => "tar.gz",
        list::Kind::TarXz => "tar.xz",
        list::Kind::TarZst => "tar.zst",
    }
}

impl Origin {
    /// The licence, the credits, the addresses and the order of the entries' lists may change
    /// while the files stay the same: the pin is the set of installed paths, each with where it
    /// comes from in its archive and the checksum of the file that holds it.
    fn package(entry: &list::Mod) -> Sha256 {
        let mut files = Vec::new();
        for part in &entry.files {
            for path in &part.installed {
                files.push((
                    path.as_str(),
                    part.within.as_deref().unwrap_or(""),
                    &part.file.sha256,
                    part.file.size,
                    kind_name(part.file.kind),
                ));
            }
        }
        files.sort_unstable();
        let mut hash = fetch::Hasher::new();
        for (path, within, sha256, size, kind) in files {
            hash.update(path.as_bytes());
            hash.update(&[0]);
            hash.update(within.as_bytes());
            hash.update(&[0]);
            hash.update(sha256);
            hash.update(&size.to_le_bytes());
            hash.update(kind.as_bytes());
            hash.update(&[0]);
        }
        hash.finish()
    }

    /// The pin as the launcher of `e13b12f` computed it: parts and paths in the order the list
    /// wrote them. Kept only to recognise records it installed.
    fn legacy_package(entry: &list::Mod) -> Sha256 {
        let mut hash = fetch::Hasher::new();
        for part in &entry.files {
            hash.update(&part.file.sha256);
            hash.update(&part.file.size.to_le_bytes());
            hash.update(kind_name(part.file.kind).as_bytes());
            hash.update(&[0]);
            for path in &part.installed {
                hash.update(path.as_bytes());
                hash.update(&[0]);
            }
            hash.update(&[0]);
        }
        hash.finish()
    }

    fn matches_entry(&self, entry: &list::Mod) -> bool {
        let Self::Listed { id, package } = self else {
            return false;
        };
        id == &entry.id
            && (*package == Self::package(entry)
                || !entry.files.iter().any(|part| part.within.is_some())
                    && *package == Self::legacy_package(entry))
    }

    fn of(entry: &list::Mod) -> Self {
        Self::Listed {
            id: entry.id.clone(),
            package: Self::package(entry),
        }
    }
}

/// One listed package by its id and the files it installs, independent of the list it came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ListedKey {
    id: String,
    package: Sha256,
}

impl ListedKey {
    pub(crate) fn of(entry: &list::Mod) -> Self {
        Self {
            id: entry.id.clone(),
            package: Origin::package(entry),
        }
    }
}

impl Store {
    /// Reads the index without writing, even between renames. Only a locked change or
    /// preparation can put a displaced generation back in place.
    ///
    /// # Errors
    /// Refuses damaged records and links in the store path, the one at `tools` aside.
    pub fn read(data: &Path) -> Result<Self, Error> {
        transaction::read(&Tools::find(data)?)
    }

    /// The format is looked at first: a newer index can hold what this launcher cannot read.
    fn parse(bytes: &[u8]) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Header {
            #[serde(default)]
            format: Format,
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::Store)?;
        match header.format {
            Format(FORMAT) => {}
            Format(newer) if newer > FORMAT => return Err(Error::Newer),
            Format(_) => return Err(Error::Store),
        }
        let store: Self = serde_json::from_slice(bytes).map_err(|_| Error::Store)?;
        // What an index of this launcher never holds is damage, not a fault of the mod.
        store.validate().map_err(|_| Error::Store)?;
        Ok(store)
    }

    pub fn installed(&self) -> &[Installed] {
        &self.installed
    }

    /// All destinations already in use, not just the first collision.
    pub fn conflicts<'a>(&'a self, item: &'a Installed) -> Vec<Conflict<'a>> {
        let mut paths = Names::default();
        for owner in &self.installed {
            if owner.enabled && owner.slot != item.slot {
                for name in owner.contents.keys() {
                    paths.insert(name, owner);
                }
            }
        }
        item.contents
            .keys()
            .flat_map(|path| {
                paths
                    .owners(path)
                    .into_iter()
                    .map(move |owner| Conflict { path, owner })
            })
            .collect()
    }

    /// The name a local mod gets: its own, or with a number behind it while another local one has
    /// it, so that every sentence tells the two apart. Two spellings of one file name count as one.
    fn free_name(&self, name: String) -> String {
        let local = self.installed.iter().filter(|item| item.is_local());
        let taken: HashSet<String> = local.map(|item| folded(&item.name)).collect();
        if !taken.contains(&folded(&name)) {
            return name;
        }
        let mut number = 2;
        loop {
            let end = format!(" ({number})");
            let start = &name[..name.floor_char_boundary(NAME - end.len())];
            let numbered = format!("{start}{end}");
            if !taken.contains(&folded(&numbered)) {
                return numbered;
            }
            number += 1;
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if self.installed.len() > PACKAGES {
            return Err(Error::Limit);
        }
        let mut slots = HashSet::new();
        let mut active = Names::default();
        for item in &self.installed {
            if !fetch::is_plain_name(&item.slot)
                || !item.slot.starts_with("pkg-")
                || !slots.insert(folded(&item.slot))
                || item.name.is_empty()
                || item.name.len() > NAME
                || item.name.chars().any(files::hidden)
            {
                return Err(Error::Store);
            }
            validate(&item.contents)?;
            if item.enabled {
                for path in item.contents.keys() {
                    if !active.owners(path).is_empty() {
                        return Err(Error::Conflict);
                    }
                    active.insert(path, item);
                }
            }
        }
        Ok(())
    }
}

/// What was inspected for one warning. No file is copied before confirmation.
#[derive(Debug)]
pub struct Selection {
    path: PathBuf,
    origin: std::fs::File,
    name: String,
    contents: Contents,
}

/// Inspects a file or a directory without following links.
///
/// # Errors
/// Rejects unsafe paths, unreadable files, excessive work and packages with no loadable file.
pub fn inspect(path: &Path) -> Result<Selection, Error> {
    inspect_kind(path, None, &Cancel::default())
}

pub(crate) fn inspect_kind(
    path: &Path,
    folder: Option<bool>,
    cancel: &Cancel,
) -> Result<Selection, Error> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Error::Path)?;
    component(name)?;
    let origin = files::origin(path)?;
    if let Some(folder) = folder
        && origin.metadata()?.is_dir() != folder
    {
        return Err(Error::Changed);
    }
    let contents = files::local(path, None, cancel)?;
    files::same_origin(path, &origin)?;
    Ok(Selection {
        path: path.to_owned(),
        origin,
        name: name.to_owned(),
        contents,
    })
}

impl Selection {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn count(&self) -> usize {
        self.contents.len()
    }

    /// Copies the selected package after the person has confirmed this warning.
    ///
    /// # Errors
    /// Refuses changed bytes or paths, a busy data folder and an incomplete copy.
    pub fn import(self, data: &DataFolder, cancel: &Cancel) -> Result<Store, Error> {
        let tools = Tools::judged(data)?;
        let store = tools.store();
        if self.path.starts_with(&store) || store.starts_with(&self.path) {
            return Err(Error::Path);
        }
        files::same_origin(&self.path, &self.origin)?;
        let change = Transaction::new(data, tools)?;
        let dest = change.package()?;
        let contents = files::local(&self.path, Some(dest.path()), cancel)?;
        files::same_origin(&self.path, &self.origin)?;
        if contents != self.contents {
            return Err(Error::Changed);
        }
        let name = change.store.free_name(self.name);
        change.install(dest, name, Origin::Local, contents, cancel)
    }
}

/// Installs exactly the files named by the selected signed entry.
///
/// # Errors
/// A missing file, wrong download or unsafe archive refuses the entire installation.
pub fn install(
    data: &DataFolder,
    entry: &list::Mod,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Store, Error> {
    install_with(&Conduct::RELEASED, data, entry, cancel, progress)
}

pub(crate) fn install_with(
    conduct: &Conduct,
    data: &DataFolder,
    entry: &list::Mod,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Store, Error> {
    let change = Transaction::new(data, Tools::judged(data)?)?;
    let origin = Origin::of(entry);
    if change
        .store
        .installed
        .iter()
        .any(|item| item.origin.matches_entry(entry))
    {
        return Err(Error::Installed);
    }
    let dest = change.package()?;
    fetch::mod_files(conduct, &change.root, dest.path(), entry, cancel, progress)?;
    let contents = files::local(dest.path(), None, cancel)?;
    change.install(dest, entry.name.clone(), origin, contents, cancel)
}

/// Changes only the loading view, without a download.
///
/// # Errors
/// Refuses a stale selection, a conflict, a busy folder or a failed publication, and turning on
/// while a file of an enabled mod is gone or a listed one was changed.
pub fn set_enabled(data: &DataFolder, item: &Installed, enabled: bool) -> Result<Store, Error> {
    Transaction::new(data, Tools::judged(data)?)?.toggle(item, enabled)
}

/// Removes just this installation, whether enabled or disabled, with the edits a person made to it.
///
/// # Errors
/// Refuses a stale selection, a busy folder, a file that is not the mod's or a failed publication.
pub fn remove(data: &DataFolder, item: &Installed) -> Result<Store, Error> {
    Transaction::new(data, Tools::judged(data)?)?.remove(item)
}

pub(crate) fn lock(data: &Path) -> Result<GameLock, Error> {
    files::directory(data)?;
    GameLock::take(data)
        .map_err(Error::GameState)?
        .ok_or(Error::Busy)
}

/// Where the loading view lies below any `tools` folder.
pub(super) const VIEW: &str = ".mods/current/active";

pub(super) fn active_path(tools: &Tools) -> PathBuf {
    tools.path().join(VIEW)
}

/// The folder of links to every enabled file, or `None` when no mod was ever installed.
pub(crate) fn active(tools: &Tools) -> Result<Option<PathBuf>, Error> {
    transaction::active(tools)
}
