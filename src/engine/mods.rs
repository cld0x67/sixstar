//! Installed packages live outside the loader's search path. The index and the links
//! that expose just the enabled files belong to the same generation.

mod files;
pub(super) mod publish;
mod transaction;

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fetch::{self, Cancel, Conduct, Progress, Sha256};
use super::launch::GameLock;
use super::list;
use super::state::DataFolder;
use files::{Contents, validate};
use transaction::Transaction;
pub(super) use transaction::recover;

pub(super) use files::{
    Budget, Names, component, create, directory, folded, open_file, path, same_origin,
};

const ROOT: &str = "tools/.mods";
const CURRENT: &str = "current";
const ACTIVE: &str = "active";
const INDEX: &str = "installed.json";
const PACKAGES: usize = 256;

/// Why an operation could not complete. Only a game lock can authorize a change.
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
    #[error("the mod store is incomplete or damaged")]
    Store,
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Download(#[from] fetch::FetchError),
    #[error("cannot read or write the mod files: {0}")]
    File(#[from] io::Error),
}

/// The complete installation in one data folder, in installation order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    installed: Vec<Installed>,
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
        matches!(&self.origin, Origin::Listed { id, .. } if *id == entry.id)
            && self.origin == Origin::of(entry)
    }

    pub(crate) fn slot(&self) -> &str {
        &self.slot
    }
}

impl Origin {
    /// The licence, the credits and the addresses may change while the files stay the same.
    fn package(entry: &list::Mod) -> Sha256 {
        let mut hash = fetch::Hasher::new();
        for part in &entry.files {
            hash.update(&part.file.sha256);
            hash.update(&part.file.size.to_le_bytes());
            hash.update(match part.file.kind {
                list::Kind::Plain => b"plain",
                list::Kind::Zip => b"zip",
                list::Kind::Tar => b"tar",
                list::Kind::TarGz => b"tar.gz",
                list::Kind::TarXz => b"tar.xz",
                list::Kind::TarZst => b"tar.zst",
            });
            hash.update(&[0]);
            for path in &part.installed {
                hash.update(path.as_bytes());
                hash.update(&[0]);
            }
            hash.update(&[0]);
        }
        hash.finish()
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
    /// Refuses damaged records and links in the store path.
    pub fn read(data: &Path) -> Result<Self, Error> {
        transaction::read(data)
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

    fn validate(&self) -> Result<(), Error> {
        if self.installed.len() > PACKAGES {
            return Err(Error::Limit);
        }
        let mut slots = std::collections::HashSet::new();
        let mut active = Names::default();
        for item in &self.installed {
            if !fetch::is_plain_name(&item.slot)
                || !item.slot.starts_with("pkg-")
                || !slots.insert(folded(&item.slot))
                || item.name.is_empty()
                || item.name.len() > 255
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
        let store = data.path().join(ROOT);
        if self.path.starts_with(&store) || store.starts_with(&self.path) {
            return Err(Error::Path);
        }
        files::same_origin(&self.path, &self.origin)?;
        let change = Transaction::new(data)?;
        let dest = change.package()?;
        let contents = files::local(&self.path, Some(dest.path()), cancel)?;
        files::same_origin(&self.path, &self.origin)?;
        if contents != self.contents {
            return Err(Error::Changed);
        }
        change.install(dest, self.name, Origin::Local, contents, cancel)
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
    let change = Transaction::new(data)?;
    let origin = Origin::of(entry);
    if change
        .store
        .installed
        .iter()
        .any(|item| item.origin == origin)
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
/// Refuses a stale selection, a conflict, a busy folder or a failed publication.
pub fn set_enabled(data: &DataFolder, item: &Installed, enabled: bool) -> Result<Store, Error> {
    Transaction::new(data)?.toggle(item, enabled)
}

/// Removes just this installation, whether enabled or disabled.
///
/// # Errors
/// Refuses a stale selection, a busy folder or a failed publication.
pub fn remove(data: &DataFolder, item: &Installed) -> Result<Store, Error> {
    Transaction::new(data)?.remove(item)
}

pub(crate) fn lock(data: &Path) -> Result<GameLock, Error> {
    files::directory(data)?;
    GameLock::take(data)
        .map_err(Error::GameState)?
        .ok_or(Error::Busy)
}

pub(super) fn active_path(data: &Path) -> PathBuf {
    data.join(ROOT).join(CURRENT).join(ACTIVE)
}

pub(crate) fn active(data: &Path) -> Result<Option<PathBuf>, Error> {
    transaction::active(data)
}
