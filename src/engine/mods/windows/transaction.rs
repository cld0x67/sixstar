//! The store on Windows, which has no exchange of two folders in one step: the records are one file,
//! and its rename over the old one is the change. A package is on the disk with the list of its files
//! before a record names it, and only that list lets a later change delete it.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::rules::Contents;
use super::{
    Cancel, Error, GameLock, INDEX, Installed, InstalledHelper, Names, Origin, Sha256, Store,
    Tools, fetch, files, folded, lock,
};
use crate::engine::state::DataFolder;

const INDEX_LIMIT: u64 = 8 << 20;
const NEXT_INDEX: &str = ".installed.json.new";
const PACKAGE: &str = "pkg-";
const LIST: &str = ".json";
const NEXT_LIST: &str = ".package.json.new";

/// The files of a package. A checksum is missing until every file is there.
type List = BTreeMap<String, Option<(u64, Sha256)>>;

pub(super) fn read(tools: &Tools) -> Result<Store, Error> {
    read_store(&tools.store()).map_err(damaged)
}

fn read_store(root: &Path) -> Result<Store, Error> {
    match files::directory(root) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Store::default()),
        folder => drop(folder?),
    }
    let Some(bytes) = read_file(root, INDEX)? else {
        // Without records, a package is one whose records are lost.
        return if has_package(root)? {
            Err(Error::Store)
        } else {
            Ok(Store::default())
        };
    };
    Store::parse(&bytes)
}

fn read_file(root: &Path, name: &str) -> Result<Option<Vec<u8>>, Error> {
    let Some(file) = files::kept(root, name)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(INDEX_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INDEX_LIMIT {
        return Err(Error::Store);
    }
    Ok(Some(bytes))
}

fn has_package(root: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let is_named = entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(PACKAGE.as_bytes());
        let kind = entry.file_type()?;
        if is_named && (kind.is_dir() || kind.is_symlink()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Something of the store that is gone or of another kind was changed from outside. A drive or a
/// permission that refuses to read it says nothing of the kind.
fn damaged(error: Error) -> Error {
    match error {
        Error::File(source) if files::is_gone(&source) => Error::Store,
        other => other,
    }
}

/// Whether a mod is on, once the game would get every one that is, and each helper it needs, whole.
pub(super) fn active(tools: &Tools) -> Result<bool, Error> {
    let store = read(tools)?;
    check_enabled(&tools.store(), &store, &Cancel::default())?;
    Ok(store.installed.iter().any(|item| item.enabled))
}

/// The package that brings each file the game loads: the enabled mods' files, and each helper's
/// files for a path no enabled mod brings itself.
pub(in crate::engine) fn loaded(store: &Store) -> BTreeMap<&str, &str> {
    let mut loaded = BTreeMap::new();
    let mut mods = Names::default();
    let mut taken = HashSet::new();
    for item in store.installed.iter().filter(|item| item.enabled) {
        for name in item.contents.keys() {
            mods.insert(name, item);
            taken.insert(folded(name));
            loaded.insert(name.as_str(), item.slot.as_str());
        }
    }
    for helper in needed(store) {
        for name in helper.contents.keys() {
            if mods.owners(name).is_empty() && taken.insert(folded(name)) {
                loaded.insert(name.as_str(), helper.slot.as_str());
            }
        }
    }
    loaded
}

/// The helpers that an enabled mod needs.
fn needed(store: &Store) -> impl Iterator<Item = &InstalledHelper> {
    store.helpers.iter().filter(|helper| {
        store
            .installed
            .iter()
            .any(|item| item.enabled && item.needs.contains(&helper.id))
    })
}

fn check_enabled(root: &Path, store: &Store, cancel: &Cancel) -> Result<(), Error> {
    let mut enabled = store.installed.iter().filter(|item| item.enabled);
    enabled.try_for_each(|item| loadable(root, item, cancel))?;
    needed(store).try_for_each(|helper| helper_loadable(root, helper, cancel))
}

/// Whether the game would get this mod whole.
pub(super) fn loads(tools: &Tools, item: &Installed) -> bool {
    loadable(&tools.store(), item, &Cancel::default()).is_ok()
}

/// Whether a helper's installed files are whole still.
pub(super) fn helper_whole(root: &Path, helper: &InstalledHelper) -> bool {
    helper_loadable(root, helper, &Cancel::default()).is_ok()
}

/// Whether the helper named in a refusal is still needed by an enabled mod and damaged.
pub(super) fn helper_damaged(tools: &Tools, name: &str) -> bool {
    let Ok(store) = read(tools) else {
        return true;
    };
    let root = tools.store();
    needed(&store).any(|helper| helper.name == name && !helper_whole(&root, helper))
}

/// Refuses an enabled mod the game would not get whole. The person may edit a mod they added; a
/// listed one is what its list pinned or nothing.
fn loadable(root: &Path, item: &Installed, cancel: &Cancel) -> Result<(), Error> {
    let package = root.join(&item.slot);
    let missing = |file: &String| Error::Missing {
        name: item.name.clone(),
        file: file.clone(),
    };
    if item.is_local() {
        for file in item.contents.keys() {
            if files::kept(&package, file)?.is_none() {
                return Err(missing(file));
            }
        }
        return Ok(());
    }
    let now = files::payload(&package, &item.contents, cancel)?;
    if let Some(file) = item.contents.keys().find(|file| !now.contains_key(*file)) {
        return Err(missing(file));
    }
    if now != item.contents {
        return Err(Error::Edited(item.name.clone()));
    }
    files::only(&package, item.contents.keys().map(String::as_str)).map(drop)
}

/// Refuses a helper needed by an enabled mod whose files were changed, deleted or added to.
fn helper_loadable(root: &Path, helper: &InstalledHelper, cancel: &Cancel) -> Result<(), Error> {
    let package = root.join(&helper.slot);
    let names = helper.contents.keys().map(String::as_str);
    let is_whole = files::payload(&package, &helper.contents, cancel).and_then(|now| {
        files::only(&package, names)?;
        Ok(now == helper.contents)
    });
    match is_whole {
        Ok(true) => Ok(()),
        Err(Error::File(source)) if !files::is_gone(&source) => Err(Error::File(source)),
        Err(error @ (Error::InUse(_) | Error::Cancelled)) => Err(error),
        Ok(false) | Err(_) => Err(Error::Helper {
            name: helper.name.clone(),
        }),
    }
}

/// Writes the file beside the one it replaces and puts it in its place with one rename.
fn replace(root: &Path, next: &str, name: &str, bytes: &[u8]) -> io::Result<()> {
    write_beside(root, next, bytes)?;
    put_in_place(root, next, name)
}

fn write_beside(root: &Path, next: &str, bytes: &[u8]) -> io::Result<()> {
    let next = root.join(next);
    remove_file(&next)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&next)?;
    file.write_all(bytes)?;
    fetch::flush_file(&file, &next)
}

fn put_in_place(root: &Path, next: &str, name: &str) -> io::Result<()> {
    let place = root.join(name);
    files::patient(&place, || fs::rename(root.join(next), &place))
}

/// Deletes the file, or the link itself, when there is one.
fn remove_file(path: &Path) -> io::Result<()> {
    match files::patient(path, || fs::remove_file(path)) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// The list beside a package. Its names are compared with what lies there and never opened.
fn list_of(root: &Path, slot: &str) -> Result<Option<List>, Error> {
    let bytes = read_file(root, &format!("{slot}{LIST}"))?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// Deletes a package that no record names, file by file from its list, then the empty folders. One
/// that has no list or holds anything else stays whole.
fn discard(root: &Path, slot: &str) -> Result<(), Error> {
    let Some(list) = list_of(root, slot)? else {
        return Ok(());
    };
    let package = root.join(slot);
    match files::only(&package, list.keys().map(String::as_str)) {
        Err(Error::File(error)) if error.kind() == ErrorKind::NotFound => {}
        found => {
            for entry in found?.iter().rev() {
                files::patient(&entry.path, || {
                    if entry.is_folder {
                        fs::remove_dir(&entry.path)
                    } else {
                        fs::remove_file(&entry.path)
                    }
                })?;
                #[cfg(test)]
                fault::stop("cleanup");
            }
            files::patient(&package, || fs::remove_dir(&package))?;
            #[cfg(test)]
            fault::stop("removed");
        }
    }
    Ok(remove_file(&root.join(format!("{slot}{LIST}")))?)
}

/// Deletes what is left of a download that was cut off.
fn discard_download(work: &Path) -> io::Result<()> {
    files::look(work)?;
    for name in fetch::WORK_FILES {
        remove_file(&work.join(name))?;
    }
    fs::remove_dir(work)
}

pub(super) struct Transaction {
    tools: Tools,
    pub(super) root: PathBuf,
    pub(super) store: Store,
    _lock: GameLock,
}

/// A package that no record names yet. Dropped before one does, it is deleted.
pub(super) struct Staged {
    root: PathBuf,
    slot: String,
    path: PathBuf,
    keep: bool,
}

impl Staged {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "Linux reads the name back from the path"
    )]
    pub(super) fn name(&self) -> Result<&str, Error> {
        Ok(&self.slot)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.keep
            && let Err(_until_the_next_change) = discard(&self.root, &self.slot)
        {}
    }
}

impl Transaction {
    pub(super) fn new(data: &DataFolder, tools: Tools) -> Result<Self, Error> {
        let lock = lock(data.path())?;
        let tools = tools.made()?;
        let root = tools.store();
        files::make_folder(&root)?;
        #[cfg(test)]
        fault::stop("founded");
        let store = read(&tools)?;
        let change = Self {
            tools,
            root,
            store,
            _lock: lock,
        };
        // Before anything else goes into the store: a package without records is damage.
        if files::kept(&change.root, INDEX)?.is_none() {
            replace(&change.root, NEXT_INDEX, INDEX, &change.records()?)?;
            #[cfg(test)]
            fault::stop("empty");
        }
        change.discard_unnamed();
        Ok(change)
    }

    fn records(&self) -> Result<Vec<u8>, Error> {
        let bytes = serde_json::to_vec(&self.store).map_err(io::Error::from)?;
        if bytes.len() as u64 > INDEX_LIMIT {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }

    fn index(&self, item: &Installed) -> Result<usize, Error> {
        self.store
            .installed
            .iter()
            .position(|other| other == item)
            .ok_or(Error::Changed)
    }

    /// Makes an empty package for these files. Its list is there first, so that no kill leaves a
    /// folder that nothing says whose it is.
    pub(super) fn package<'a>(
        &self,
        names: impl Iterator<Item = &'a str>,
    ) -> Result<Staged, Error> {
        let list = names.map(|name| (name.to_owned(), None)).collect();
        // The time, so that no package gets the name of one that is gone.
        let mut number = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        let is_free = |name: &str| match fs::symlink_metadata(self.root.join(name)) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
            there => there.map(|_| false),
        };
        let slot = loop {
            let slot = format!("{PACKAGE}{number:x}");
            if is_free(&slot)? && is_free(&format!("{slot}{LIST}"))? {
                break slot;
            }
            number = number.wrapping_add(1);
        };
        self.write_list(&slot, &list)?;
        let staged = Staged {
            root: self.root.clone(),
            path: self.root.join(&slot),
            slot,
            keep: false,
        };
        #[cfg(test)]
        fault::point("listed")?;
        fs::DirBuilder::new().create(&staged.path)?;
        #[cfg(test)]
        fault::point("made")?;
        Ok(staged)
    }

    fn write_list(&self, slot: &str, list: &List) -> Result<(), Error> {
        let bytes = serde_json::to_vec(list).map_err(io::Error::from)?;
        Ok(replace(
            &self.root,
            NEXT_LIST,
            &format!("{slot}{LIST}"),
            &bytes,
        )?)
    }

    /// Puts a package on the disk with its list, checksums included.
    fn complete(&self, package: &Staged, contents: &Contents) -> Result<(), Error> {
        let list = contents
            .iter()
            .map(|(name, sum)| (name.clone(), Some(*sum)))
            .collect();
        self.write_list(&package.slot, &list)?;
        // It waits for a file in use itself.
        fetch::flush_tree(&package.path).map_err(|error| files::held(&package.path, error))?;
        Ok(())
    }

    /// Puts one new store in place with every package it names on the disk first.
    pub(super) fn apply(
        mut self,
        store: Store,
        mut packages: Vec<Staged>,
        cancel: &Cancel,
    ) -> Result<Store, Error> {
        let edited = edited_packages(&self.store, &store, &self.root)?;
        self.store = store;
        self.store.validate()?;
        check_enabled(&self.root, &self.store, cancel)?;
        for package in &packages {
            let contents = contents_of(&self.store, &package.slot).ok_or(Error::Changed)?;
            self.complete(package, contents)?;
            #[cfg(test)]
            fault::point("packed")?;
        }
        // Only the list beside a package lets a later change delete it: an edited package this
        // update replaces keeps its folder whole by losing its list before the new records.
        for slot in &edited {
            remove_file(&self.root.join(format!("{slot}{LIST}")))?;
        }
        self.publish(cancel)?;
        for package in &mut packages {
            package.keep = true;
        }
        Ok(self.store)
    }

    pub(super) fn install(
        self,
        folder: Staged,
        name: String,
        origin: Origin,
        contents: Contents,
        cancel: &Cancel,
        on: bool,
    ) -> Result<Store, Error> {
        let mut item = Installed {
            slot: folder.slot.clone(),
            name,
            origin,
            contents,
            enabled: false,
            needs: Vec::new(),
        };
        item.enabled = on && self.store.conflicts(&item).is_empty();
        if files::local(folder.path(), None, cancel)? != item.contents {
            return Err(Error::Changed);
        }
        let mut store = self.store.clone();
        store.installed.push(item);
        self.apply(store, vec![folder], cancel)
    }

    pub(super) fn toggle(mut self, item: &Installed, enabled: bool) -> Result<Store, Error> {
        let index = self.index(item)?;
        self.store.installed[index].enabled = enabled;
        let cancel = Cancel::default();
        if enabled {
            // Two mods with one file are refused for that before the files are looked at.
            self.store.validate()?;
            check_enabled(&self.root, &self.store, &cancel)?;
        }
        self.publish(&cancel)?;
        Ok(self.store)
    }

    /// Removes the files the record names, as they are by now. Whatever else a person put beside
    /// them is refused by its place.
    pub(super) fn remove(mut self, item: &Installed) -> Result<Store, Error> {
        let index = self.index(item)?;
        let package = self.root.join(&item.slot);
        match files::only(&package, item.contents.keys().map(String::as_str)) {
            // The person deleted the package themselves: only its record is left to remove.
            Err(Error::File(error)) if error.kind() == ErrorKind::NotFound => {}
            Err(Error::File(error)) if error.kind() == ErrorKind::NotADirectory => {
                return Err(Error::Stray(package));
            }
            found => drop(found?),
        }
        self.store.installed.remove(index);
        self.publish(&Cancel::default())?;
        Ok(self.store)
    }

    /// Writes the new records and puts them in the place of the old ones. That rename is the change:
    /// whatever cannot be deleted after it stays for the next one.
    fn publish(&self, cancel: &Cancel) -> Result<(), Error> {
        self.store.validate()?;
        let records = self.records()?;
        let place = || -> Result<(), Error> {
            write_beside(&self.root, NEXT_INDEX, &records)?;
            #[cfg(test)]
            fault::point("written")?;
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            self.tools.check()?;
            drop(files::directory(&self.root)?);
            Ok(put_in_place(&self.root, NEXT_INDEX, INDEX)?)
        };
        if let Err(error) = place() {
            if let Err(_leftover) = remove_file(&self.root.join(NEXT_INDEX)) {}
            return Err(error);
        }
        #[cfg(test)]
        fault::stop("renamed");
        self.discard_unnamed();
        self.discard_downloads();
        Ok(())
    }

    fn entries(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect()
    }

    /// Deletes every package that the records do not name.
    fn discard_unnamed(&self) {
        let mods = self.store.installed.iter().map(|item| &item.slot);
        let helpers = self.store.helpers.iter().map(|helper| &helper.slot);
        let named: HashSet<String> = mods.chain(helpers).map(|slot| folded(slot)).collect();
        for entry in self.entries() {
            let slot = entry.strip_suffix(LIST).unwrap_or(&entry);
            if slot.starts_with(PACKAGE)
                && !named.contains(&folded(slot))
                && let Err(_until_the_next_change) = discard(&self.root, slot)
            {}
        }
    }

    /// Only once a change is through: until then the next try goes on from what was downloaded.
    fn discard_downloads(&self) {
        for entry in self.entries() {
            if fetch::is_work(entry.as_ref())
                && let Err(_until_the_next_change) = discard_download(&self.root.join(entry))
            {
            }
        }
    }
}

fn contents_of<'a>(store: &'a Store, slot: &str) -> Option<&'a Contents> {
    let mods = store
        .installed
        .iter()
        .map(|item| (&item.slot, &item.contents));
    let helpers = store
        .helpers
        .iter()
        .map(|helper| (&helper.slot, &helper.contents));
    mods.chain(helpers)
        .find(|(known, _)| *known == slot)
        .map(|(_, contents)| contents)
}

/// The packages of listed mods that a new store replaces and a person changed by hand (a file's
/// bytes differ from the record or it is gone), or another program holds open: their lists go
/// before the rename, so no cut and no later change deletes the folder.
fn edited_packages(old: &Store, new: &Store, root: &Path) -> Result<Vec<String>, Error> {
    let mut edited = Vec::new();
    for item in &old.installed {
        let kept = new.installed.iter().any(|other| other.slot == item.slot)
            || new.helpers.iter().any(|helper| helper.slot == item.slot);
        if item.is_local() || kept {
            continue;
        }
        let now = match files::payload(&root.join(&item.slot), &item.contents, &Cancel::default()) {
            Ok(now) => Some(now),
            // A package another program holds cannot be compared: it keeps its folder for good,
            // as one changed by hand does.
            Err(Error::InUse(_)) => None,
            Err(error) => return Err(error),
        };
        if now.is_none_or(|now| now != item.contents) {
            edited.push(item.slot.clone());
        }
    }
    Ok(edited)
}

/// Lets a test end its process at a step as a kill does, where no destructor runs, or fill the disk
/// there.
#[cfg(test)]
pub(in crate::engine) mod fault {
    use std::cell::{Cell, RefCell};
    use std::io;

    thread_local! {
        static STOP: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
        static FULL: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    /// Ends the process when it reaches the step called `name` for the `time`th time.
    pub(in crate::engine) fn stop_at(name: String, time: usize) {
        STOP.set(Some((name, time)));
    }

    /// Fails the step called `name` once, as a full disk does.
    pub(in crate::engine::mods) fn fail_at(name: &'static str) {
        FULL.set(Some(name));
    }

    /// A step that a full disk can fail.
    pub(super) fn point(name: &str) -> io::Result<()> {
        stop(name);
        if FULL.get() == Some(name) {
            FULL.set(None);
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    pub(super) fn stop(name: &str) {
        let is_now = STOP.with_borrow_mut(|stop| match stop {
            Some((step, left)) if step.as_str() == name => {
                *left -= 1;
                *left == 0
            }
            _ => false,
        });
        if is_now {
            #[expect(clippy::exit, reason = "the child must not run cleanup destructors")]
            std::process::exit(73);
        }
    }
}
