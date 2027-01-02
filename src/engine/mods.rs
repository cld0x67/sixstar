//! Installed packages live outside the loader's search path. On Linux the index and the links that
//! expose just the enabled files belong to the same generation; on Windows the index alone says
//! what is on.

#[cfg(target_os = "linux")]
mod files;
#[cfg(windows)]
#[path = "mods/windows/files.rs"]
mod files;
#[cfg(target_os = "linux")]
mod game;
#[cfg(windows)]
#[path = "mods/windows/game.rs"]
mod game;
#[cfg(target_os = "linux")]
pub(super) mod publish;
mod rules;
#[cfg(target_os = "linux")]
mod tools;
#[cfg(windows)]
#[path = "mods/windows/tools.rs"]
mod tools;
#[cfg(target_os = "linux")]
mod transaction;
#[cfg(windows)]
#[path = "mods/windows/transaction.rs"]
mod transaction;

#[cfg(windows)]
#[cfg(test)]
#[path = "mods/windows/tests.rs"]
mod tests;

#[cfg(target_os = "linux")]
pub(crate) use game::has_record as game_record_present;
pub(crate) use game::sync as sync_game;
#[cfg(windows)]
pub(crate) use game::{check as check_game, set_aside};

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fetch::{self, Cancel, Conduct, Progress, Sha256};
use super::launch::lock::GameLock;
use super::list::{self, Dropped, List, Reason};
use super::state::{DataFolder, resolve};
use super::update::Updates;
use rules::{Contents, validate};
pub use tools::Tools;
use transaction::{Staged, Transaction};
#[cfg(all(test, windows))]
pub(super) use transaction::{fault, loaded};
#[cfg(target_os = "linux")]
pub(super) use transaction::{gone, recover};

pub(super) use crate::engine::fetch::unpack::folded;
#[cfg(windows)]
pub(super) use files::place_new;
pub(super) use files::{create, directory, open_file, same_origin};
pub(super) use rules::{Names, component, path};

/// The store in the data folder. A data folder that both systems use keeps one for each.
const ROOT: &str = if cfg!(windows) {
    r"tools\.mods-windows"
} else {
    "tools/.mods"
};
#[cfg(target_os = "linux")]
const CURRENT: &str = "current";
#[cfg(target_os = "linux")]
const ACTIVE: &str = "active";
const INDEX: &str = "installed.json";
const PACKAGES: usize = 256;
/// The bytes a mod's name may have, which are those of a file's name.
const NAME: usize = 255;
/// The index format this launcher writes. An index of a higher one is a newer launcher's.
const FORMAT: u32 = 2;
/// Follows a sentence about a file that is gone.
const ANTIVIRUS: &str = if cfg!(windows) {
    ". Your antivirus may have removed it."
} else {
    ""
};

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
    #[error("the records in {} are incomplete or damaged", ROOT)]
    Store,
    #[error("the records in {} come from a newer launcher", ROOT)]
    Newer,
    /// Where the game loads mods from, or beside the files this launcher keeps for one.
    #[error("{} is not from this launcher: move it out", .0.display())]
    Stray(PathBuf),
    #[error("the files of the listed mod {0:?} were changed: remove it and install it again")]
    Edited(String),
    #[error(
        "the mod {name:?} has lost its file {file:?}: remove it and add it again{}",
        ANTIVIRUS
    )]
    Missing { name: String, file: String },
    #[error(
        "the helper {name:?} was changed or is missing: remove one of its mods and install it again{}",
        ANTIVIRUS
    )]
    Helper { name: String },
    /// Another program keeps a file open past the wait.
    #[cfg(windows)]
    #[error("{}", in_use(.0))]
    InUse(PathBuf),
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
    #[error("the disk is full at {}", .0.display())]
    Space(PathBuf),
    #[error("cannot read or write {}: {source}", .path.display())]
    GameFile { path: PathBuf, source: io::Error },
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
            Self::Helper { name } => transaction::helper_damaged(&tools, name),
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
        #[cfg(windows)]
        let error = match error.downcast::<files::HeldAt>() {
            Ok(held) => return Self::InUse(held.0),
            Err(error) => error,
        };
        match error.downcast::<files::LinkAt>() {
            Ok(link) => Self::Linked(link.0),
            Err(error) => Self::File(error),
        }
    }
}

/// A file of the mods or of a prepared start as the person finds it from their data folder, on
/// Windows, with single backslashes, quoted because a name somebody else chose can change the line.
#[cfg(windows)]
pub(crate) fn place(path: &Path) -> String {
    let own = |part: &std::path::Component<'_>| {
        matches!(part.as_os_str().to_str(), Some(".mods-windows" | ".setup"))
    };
    let inside: PathBuf = path.components().skip_while(|part| !own(part)).collect();
    let shown = if inside.as_os_str().is_empty() {
        path.to_owned()
    } else {
        Path::new("tools").join(inside)
    };
    format!("\"{}\"", shown.to_string_lossy().replace('/', "\\"))
}

/// Another program keeps a file open past the wait: the one sentence the window and `--play` say.
#[cfg(windows)]
pub(crate) fn in_use(path: &Path) -> String {
    format!(
        "Another program is using {}. Close it and try again.",
        place(path)
    )
}

/// The complete installation in one data folder, in installation order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    /// An index from before the number has the first format.
    #[serde(default)]
    format: Format,
    installed: Vec<Installed>,
    /// The helpers' packages, without a switch: the links of a helper follow the mods that
    /// are on and need it.
    helpers: Vec<InstalledHelper>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Format(u32);

impl Default for Format {
    fn default() -> Self {
        Self(FORMAT)
    }
}

/// Records from before the number was written, or of the first format: no helper part and no
/// `needs` on a mod.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldStore {
    #[serde(default, rename = "format")]
    _format: Option<Format>,
    installed: Vec<OldInstalled>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldInstalled {
    name: String,
    origin: Origin,
    slot: String,
    enabled: bool,
    contents: Contents,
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
    /// The ids of the helpers a listed mod needs; empty for a local one.
    needs: Vec<String>,
}

/// A helper's installed files, shared by the mods that need it. It has no switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstalledHelper {
    id: String,
    name: String,
    package: Sha256,
    slot: String,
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

    /// The list id of a listed mod, none for a local one.
    pub fn id(&self) -> Option<&str> {
        match &self.origin {
            Origin::Listed { id, .. } => Some(id),
            Origin::Local => None,
        }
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

    /// Whose this mod's files in the game's own mods folder are, the same after an update. The code
    /// of a local mod is the names of its top-level `.asi` files, or of its `.dll` files when it
    /// has none: a next version has them too when its folder has another name. The mod itself is
    /// known by its name and its files, because a name is free again once its mod is removed.
    fn owner(&self) -> Owner {
        if let Some(id) = self.id() {
            return Owner::new("listed", id);
        }
        let top = |ending: &str| {
            let mut names: Vec<String> = self
                .contents
                .keys()
                .filter(|name| {
                    let extension = Path::new(name).extension();
                    !name.contains('/')
                        && extension.is_some_and(|found| found.eq_ignore_ascii_case(ending))
                })
                .map(|name| folded(name))
                .collect();
            names.sort_unstable();
            names
        };
        let mut names = top("asi");
        if names.is_empty() {
            names = top("dll");
        }
        let files = self.contents.iter();
        let own: Vec<String> = std::iter::once(folded(&self.name))
            .chain(files.map(|(name, (_, sha256))| format!("{}/{sha256}", folded(name))))
            .collect();
        Owner {
            code: Some(hash_name("code", &names.join("\n"))),
            ..Owner::new("local", &own.join("\n"))
        }
    }
}

/// Whose a file in the game's own mods folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    id: Sha256,
    /// The same for every version of a local mod, and for another mod whose code files have the
    /// same names. None for what is not a local mod.
    code: Option<Sha256>,
}

impl Owner {
    fn new(kind: &str, name: &str) -> Self {
        Self {
            id: hash_name(kind, name),
            code: None,
        }
    }

    /// Where its changed files wait, below the folder for all of them. The local mods of one code
    /// lie side by side.
    fn folder(&self) -> PathBuf {
        let code = self.code.map(|code| code.to_string());
        code.into_iter().chain([self.id.to_string()]).collect()
    }
}

fn hash_name(kind: &str, name: &str) -> Sha256 {
    let mut hash = fetch::Hasher::new();
    hash.update(kind.as_bytes());
    hash.update(&[0]);
    hash.update(name.as_bytes());
    hash.finish()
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

/// The licence, the credits, the addresses and the order of the entries' lists may change
/// while the files stay the same: the pin is the set of installed paths, each with where it
/// comes from in its archive and the checksum of the file that holds it.
fn pin(files: &[list::ModFile]) -> Sha256 {
    let mut parts = Vec::new();
    for part in files {
        for path in &part.installed {
            parts.push((
                path.as_str(),
                part.within.as_deref().unwrap_or(""),
                &part.file.sha256,
                part.file.size,
                kind_name(part.file.kind),
            ));
        }
    }
    parts.sort_unstable();
    let mut hash = fetch::Hasher::new();
    for (path, within, sha256, size, kind) in parts {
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
fn legacy_pin(files: &[list::ModFile]) -> Sha256 {
    let mut hash = fetch::Hasher::new();
    for part in files {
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

impl Origin {
    fn package(entry: &list::Mod) -> Sha256 {
        pin(&entry.files)
    }

    fn legacy_package(entry: &list::Mod) -> Sha256 {
        legacy_pin(&entry.files)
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
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::Store)?;
        let Some(value) = raw.get("format") else {
            return Self::parse_old(bytes);
        };
        let Format(found) = serde_json::from_value(value.clone()).map_err(|_| Error::Store)?;
        if found == FORMAT {
            let store: Self = serde_json::from_slice(bytes).map_err(|_| Error::Store)?;
            // What an index of this launcher never holds is damage, not a fault of the mod.
            store.validate().map_err(|_| Error::Store)?;
            Ok(store)
        } else if found > FORMAT {
            Err(Error::Newer)
        } else if found == 1 {
            Self::parse_old(bytes)
        } else {
            Err(Error::Store)
        }
    }

    /// Reads the records of `e13b12f`, with or without their `format` key.
    fn parse_old(bytes: &[u8]) -> Result<Self, Error> {
        let old: OldStore = serde_json::from_slice(bytes).map_err(|_| Error::Store)?;
        let store = Self {
            format: Format(FORMAT),
            installed: old
                .installed
                .into_iter()
                .map(|item| Installed {
                    name: item.name,
                    origin: item.origin,
                    slot: item.slot,
                    enabled: item.enabled,
                    contents: item.contents,
                    needs: Vec::new(),
                })
                .collect(),
            helpers: Vec::new(),
        };
        store.validate().map_err(|_| Error::Store)?;
        Ok(store)
    }

    pub fn installed(&self) -> &[Installed] {
        &self.installed
    }

    /// Whether a mod SixStar holds has these very files with these bytes: each path with its size
    /// and SHA-256.
    pub fn contains(&self, contents: &BTreeMap<String, (u64, Sha256)>) -> bool {
        self.installed.iter().any(|item| item.contents == *contents)
    }

    /// Whether SixStar holds a mod with a file of this name at this size; only then can a mod
    /// with these be the same one.
    pub(crate) fn may_hold(&self, name: &str, size: u64) -> bool {
        self.installed.iter().any(|item| {
            item.contents
                .get(name)
                .is_some_and(|(bytes, _)| *bytes == size)
        })
    }

    /// The places below the mods folder of the files of each helper the mod `item` needs.
    #[cfg(windows)]
    pub(crate) fn helper_files(&self, item: &Installed) -> Vec<&str> {
        self.helpers
            .iter()
            .filter(|helper| item.needs.contains(&helper.id))
            .flat_map(|helper| helper.contents.keys().map(String::as_str))
            .collect()
    }

    fn listed_at(&self, id: &str) -> Option<usize> {
        self.installed
            .iter()
            .rposition(|item| item.id() == Some(id) && item.enabled)
            .or_else(|| {
                self.installed
                    .iter()
                    .rposition(|item| item.id() == Some(id))
            })
    }

    /// The one card of a listed mod: the enabled record of that id, else the later one.
    pub fn listed(&self, id: &str) -> Option<&Installed> {
        self.listed_at(id).map(|at| &self.installed[at])
    }

    /// Whether pressing UPDATE on this entry would bring anything: the installed mod of that id
    /// is not at the list's version, names other needs, or a helper it needs is not at the list's
    /// version. False when none of that id is installed.
    pub fn waits(&self, entry: &list::Mod, helpers: &[list::Helper]) -> bool {
        let Some(item) = self.listed(&entry.id) else {
            return false;
        };
        if !item.matches(entry) || !same_needs(&item.needs, &entry.needs) {
            return true;
        }
        entry.needs.iter().any(|id| {
            let Some(helper) = helpers.iter().find(|helper| helper.id == *id) else {
                return true;
            };
            let Some(record) = self.helpers.iter().find(|record| record.id == *id) else {
                return true;
            };
            record.package != pin(&helper.files)
        })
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
        if self.installed.len() + self.helpers.len() > PACKAGES {
            return Err(Error::Limit);
        }
        let mut slots = HashSet::new();
        let mut helper_ids = HashSet::new();
        for helper in &self.helpers {
            if !fetch::is_plain_name(&helper.slot)
                || !helper.slot.starts_with("pkg-")
                || !slots.insert(folded(&helper.slot))
                || !list::is_word(&helper.id)
                || helper.id.len() > NAME
                || !helper_ids.insert(helper.id.as_str())
                || helper.name.is_empty()
                || helper.name.len() > NAME
                || helper.name.chars().any(rules::hidden)
            {
                return Err(Error::Store);
            }
            validate(&helper.contents)?;
        }
        let mut active = Names::default();
        for item in &self.installed {
            if !fetch::is_plain_name(&item.slot)
                || !item.slot.starts_with("pkg-")
                || !slots.insert(folded(&item.slot))
                || item.name.is_empty()
                || item.name.len() > NAME
                || item.name.chars().any(rules::hidden)
            {
                return Err(Error::Store);
            }
            let mut needs = HashSet::new();
            for id in &item.needs {
                if !needs.insert(id.as_str()) || !helper_ids.contains(id.as_str()) {
                    return Err(Error::Store);
                }
            }
            if item.is_local() && !item.needs.is_empty() {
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

/// Whether two lists name the same helper ids, whatever their order.
fn same_needs(left: &[String], right: &[String]) -> bool {
    left.len() == right.len() && left.iter().all(|id| right.contains(id))
}

/// What was inspected for one warning. No file is copied before confirmation.
#[derive(Debug)]
pub struct Selection {
    path: PathBuf,
    origin: std::fs::File,
    name: String,
    contents: Contents,
}

/// Inspects a file or a directory without following links. On Windows a link above it is followed.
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
    // A refusal names the path as a person writes it.
    #[cfg(windows)]
    let path = &super::state::without_verbatim(path.to_owned());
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

    /// The places below the mods folder of the files the selection would copy.
    #[cfg(windows)]
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.contents.keys().map(String::as_str)
    }

    /// Copies the selected package after the person has confirmed this warning.
    ///
    /// # Errors
    /// Refuses changed bytes or paths, a busy data folder and an incomplete copy.
    pub fn import(self, data: &DataFolder, cancel: &Cancel) -> Result<Store, Error> {
        self.import_state(data, cancel, true)
    }

    /// As [`Selection::import`], with the switch of a mod that was off in another port: `on`
    /// false brings the package in switched off. A conflict still leaves it off.
    ///
    /// # Errors
    /// As [`Selection::import`].
    pub fn import_state(
        self,
        data: &DataFolder,
        cancel: &Cancel,
        on: bool,
    ) -> Result<Store, Error> {
        let tools = Tools::judged(data)?;
        // Both in the file system's own spelling, whatever way the person chose.
        let [picked, store] = [&self.path, &tools.store()].map(|path| resolve(path));
        if picked.starts_with(&store) || store.starts_with(&picked) {
            return Err(Error::Path);
        }
        files::same_origin(&self.path, &self.origin)?;
        let change = Transaction::new(data, tools)?;
        let dest = change.package(self.contents.keys().map(String::as_str))?;
        let contents = files::local(&self.path, Some(dest.path()), cancel)?;
        files::same_origin(&self.path, &self.origin)?;
        if contents != self.contents {
            return Err(Error::Changed);
        }
        let name = change.store.free_name(self.name);
        change.install(dest, name, Origin::Local, contents, cancel, on)
    }

    /// Whether `store` holds a mod with these very files and bytes.
    pub fn held_by(&self, store: &Store) -> bool {
        store.contains(&self.contents)
    }
}

/// The path of each file these downloads bring.
fn installed_paths(files: &[list::ModFile]) -> impl Iterator<Item = &str> {
    files
        .iter()
        .flat_map(|part| part.installed.iter().map(String::as_str))
}

/// Installs exactly the files named by the selected signed entry, and each helper it needs that
/// is not installed whole at the list's version. An installed mod of the same id is replaced by a
/// single switch.
///
/// # Errors
/// A missing file, wrong download or unsafe archive refuses the entire installation.
pub fn install(
    data: &DataFolder,
    entry: &list::Mod,
    helpers: &[list::Helper],
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Store, Error> {
    install_with(&Conduct::RELEASED, data, entry, helpers, cancel, progress)
}

pub(crate) fn install_with(
    conduct: &Conduct,
    data: &DataFolder,
    entry: &list::Mod,
    helpers: &[list::Helper],
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Store, Error> {
    let change = Transaction::new(data, Tools::judged(data)?)?;
    let mut chosen: Vec<&list::Helper> = Vec::new();
    let mut needed: Vec<String> = Vec::new();
    for id in &entry.needs {
        if needed.contains(id) {
            return Err(Error::Package);
        }
        let helper = helpers
            .iter()
            .find(|helper| helper.id == *id)
            .ok_or(Error::Package)?;
        needed.push(id.clone());
        chosen.push(helper);
    }
    let at = change.store.listed_at(&entry.id);
    let installed = at.map(|at| &change.store.installed[at]);
    let keeps_files = installed.is_some_and(|item| item.matches(entry));
    let keeps_needs = installed.is_some_and(|item| same_needs(&item.needs, &entry.needs));
    let mut helper_packages: Vec<(usize, Staged)> = Vec::new();
    let mut helpers_ready = true;
    for (index, helper) in chosen.iter().enumerate() {
        let ready = change
            .store
            .helpers
            .iter()
            .find(|record| record.id == helper.id)
            .is_some_and(|record| {
                record.package == pin(&helper.files)
                    && transaction::helper_whole(&change.root, record)
            });
        if ready {
            continue;
        }
        helpers_ready = false;
        let package = change.package(installed_paths(&helper.files))?;
        helper_packages.push((index, package));
    }
    if keeps_files && keeps_needs && helpers_ready {
        return Err(Error::Installed);
    }
    let mod_package = if keeps_files {
        None
    } else {
        Some(change.package(installed_paths(&entry.files))?)
    };
    {
        let mut units: Vec<(&[list::ModFile], &Path)> = Vec::new();
        if let Some(package) = &mod_package {
            units.push((&entry.files, package.path()));
        }
        for (index, package) in &helper_packages {
            units.push((&chosen[*index].files, package.path()));
        }
        if !units.is_empty() {
            fetch::mod_files_many(conduct, &change.root, &units, cancel, progress)?;
        }
    }
    let was_enabled = installed.is_some_and(|item| item.enabled);
    let mut store = change.store.clone();
    let mut item = match (installed, &mod_package) {
        (Some(old), None) => {
            let mut item = old.clone();
            item.name.clone_from(&entry.name);
            item.needs = needed;
            item
        }
        (_, Some(package)) => Installed {
            name: entry.name.clone(),
            origin: Origin::of(entry),
            slot: package.name()?.to_owned(),
            enabled: false,
            contents: files::local(package.path(), None, cancel)?,
            needs: needed,
        },
        (None, None) => return Err(Error::Changed),
    };
    let index = match at {
        Some(index) => {
            item.enabled = was_enabled;
            store.installed[index] = item;
            index
        }
        None => {
            item.enabled = true;
            store.installed.push(item);
            store.installed.len() - 1
        }
    };
    let blocked = !store.conflicts(&store.installed[index]).is_empty();
    store.installed[index].enabled &= !blocked;
    for (helper_index, package) in &helper_packages {
        let helper = chosen[*helper_index];
        let record = InstalledHelper {
            id: helper.id.clone(),
            name: helper.name.clone(),
            package: pin(&helper.files),
            slot: package.name()?.to_owned(),
            contents: files::local(package.path(), None, cancel)?,
        };
        match store.helpers.iter_mut().find(|known| known.id == helper.id) {
            Some(known) => *known = record,
            None => store.helpers.push(record),
        }
    }
    let mut packages = Vec::new();
    if let Some(package) = mod_package {
        packages.push(package);
    }
    for (_, package) in helper_packages {
        packages.push(package);
    }
    change.apply(store, packages, cancel)
}

/// Changes only the loading view, without a download.
///
/// # Errors
/// Refuses a stale selection, a conflict, a busy folder or a failed publication, and turning on
/// while a file of an enabled mod is gone or a listed one was changed.
pub fn set_enabled(data: &DataFolder, item: &Installed, enabled: bool) -> Result<Store, Error> {
    Transaction::new(data, Tools::judged(data)?)?.toggle(item, enabled)
}

/// What `list` says against `item`: its strictest entry about the mod. The package the list names
/// for that mod now is never meant, and neither is a mod the person added.
pub fn dropped<'a>(list: &'a List, item: &Installed) -> Option<&'a Dropped> {
    let id = item.id()?;
    let named = list.mods.iter().any(|entry| item.matches(entry));
    if named { None } else { list.dropped_mod(id) }
}

/// The first mod that is on and that `list` calls malware.
pub(crate) fn blocked<'a>(list: &List, store: &'a Store) -> Option<&'a Installed> {
    let mut on = store.installed.iter().filter(|item| item.enabled);
    on.find(|item| dropped(list, item).is_some_and(|entry| entry.reason == Reason::Malware))
}

/// Turns off every mod that the list in use calls malware, as the person's own switch does: its
/// files are not looked at, so one that is damaged or gone goes off too. Every start asks this
/// before its setup looks at the mods.
///
/// # Errors
/// Refuses damaged records, a busy folder or a failed publication.
pub fn switch_off_blocked(data: &DataFolder, updates: &Updates) -> Result<(), Error> {
    if Store::read(data.path()).is_err() {
        // A change that was cut off is undone or finished before its records can be read.
        drop(Transaction::new(data, Tools::judged(data)?)?);
    }
    loop {
        let store = Store::read(data.path())?;
        let Some(item) = updates.with_lists(|lists| blocked(lists.current(), &store)) else {
            return Ok(());
        };
        set_enabled(data, item, false)?;
    }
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
#[cfg(target_os = "linux")]
pub(super) const VIEW: &str = ".mods/current/active";

#[cfg(target_os = "linux")]
pub(super) fn active_path(tools: &Tools) -> PathBuf {
    tools.path().join(VIEW)
}

/// Whether a mod is on.
///
/// # Errors
/// Refuses damaged records, and an enabled mod or a helper it needs that the game would not get
/// whole.
#[cfg(windows)]
pub(crate) fn active(tools: &Tools) -> Result<bool, Error> {
    transaction::active(tools)
}

/// The folder of links to every enabled file, or `None` when no mod was ever installed.
#[cfg(target_os = "linux")]
pub(crate) fn active(tools: &Tools) -> Result<Option<PathBuf>, Error> {
    transaction::active(tools)
}
