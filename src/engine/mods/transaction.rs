//! The package is durable before any index can name it. Builds share a stable target for
//! the index and all the loader's links. Removal keeps a complete copy until cleanup commits.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use rustix::fs::{Access, AtFlags, access, symlinkat, unlinkat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use super::publish::{self, Identity, Slot, identity};
use super::{
    ACTIVE, CURRENT, Cancel, Contents, Error, GameLock, INDEX, Installed, InstalledHelper, Names,
    Origin, Sha256, Store, Tools, directory, fetch, files, folded, lock,
};
use crate::engine::state::DataFolder;

const INDEX_LIMIT: u64 = 8 << 20;
const UNDO: &str = ".removing";
const ESTABLISHED: &str = ".established";
const PACKAGE: &str = "pkg-";

pub(super) fn read(tools: &Tools) -> Result<Store, Error> {
    read_store(&tools.store()).map_err(damaged)
}

fn read_store(root: &Path) -> Result<Store, Error> {
    if let Some(removal) = publish::recorded::<Removal>(&root.join(UNDO))? {
        return removal.inspect(root).map(|(store, _)| store);
    }
    let Some(current) = publish::selected(&root.join(CURRENT))? else {
        return if established(root)? {
            Err(Error::Store)
        } else {
            Ok(Store::default())
        };
    };
    read_index(&current)
}

fn read_index(current: &Path) -> Result<Store, Error> {
    let file = files::open_own(&current.join(INDEX))?;
    let mut bytes = Vec::new();
    file.take(INDEX_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INDEX_LIMIT {
        return Err(Error::Store);
    }
    Store::parse(&bytes)
}

/// Something of the store that is gone, of another kind or not where its records say was changed
/// from outside. A drive or a permission that refuses to read it says nothing of the kind.
fn damaged(error: Error) -> Error {
    match error {
        Error::Changed => Error::Store,
        Error::File(source)
            if matches!(
                source.kind(),
                ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidData
            ) =>
        {
            Error::Store
        }
        other => other,
    }
}

/// Whether a store without records holds no package either: a person deleted or emptied it, or
/// none was ever made. A package without its record is damage.
pub(in crate::engine) fn gone(tools: &Tools) -> Result<bool, Error> {
    let root = tools.store();
    match directory(&root) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(true),
        folder => drop(folder?),
    }
    for entry in fs::read_dir(&root)? {
        if entry?
            .file_name()
            .as_encoded_bytes()
            .starts_with(PACKAGE.as_bytes())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn target(slot: &str, name: &str) -> PathBuf {
    let mut target = PathBuf::from("../..");
    for _ in name.match_indices('/') {
        target.push("..");
    }
    target.join(slot).join(name)
}

/// The links of the loading view: the enabled mods' files, and each helper's files for a path no
/// enabled mod brings itself.
pub(super) fn links(store: &Store) -> BTreeMap<&str, PathBuf> {
    let mut links = BTreeMap::new();
    let mut mods = Names::default();
    let mut taken = HashSet::new();
    for item in store.installed.iter().filter(|item| item.enabled) {
        for name in item.contents.keys() {
            mods.insert(name, item);
            taken.insert(folded(name));
            links.insert(name.as_str(), target(&item.slot, name));
        }
    }
    let needed: HashSet<&str> = store
        .installed
        .iter()
        .filter(|item| item.enabled)
        .flat_map(|item| item.needs.iter().map(String::as_str))
        .collect();
    for helper in &store.helpers {
        if !needed.contains(helper.id.as_str()) {
            continue;
        }
        for name in helper.contents.keys() {
            if !mods.owners(name).is_empty() || !taken.insert(folded(name)) {
                continue;
            }
            links.insert(name.as_str(), target(&helper.slot, name));
        }
    }
    links
}

/// The links the loading view lacks. Whatever else lies in it is refused by its name: it must not
/// become code, nor be swept up with a view that is switched out.
fn lacking<'a>(view: &Path, store: &'a Store) -> Result<BTreeMap<&'a str, PathBuf>, Error> {
    let mut expected = links(store);
    let folders = files::folders(expected.keys().copied());
    let mut pending = vec![view.to_owned()];
    while let Some(folder) = pending.pop() {
        directory(&folder)?;
        for entry in fs::read_dir(&folder)? {
            let path = entry?.path();
            // An editor's swap file can be gone again.
            let kind = match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                meta => meta?.file_type(),
            };
            let name = path.strip_prefix(view).ok().and_then(Path::to_str);
            let known = name.unwrap_or_default();
            if kind.is_dir() && folders.contains(known) {
                pending.push(path);
            } else if kind.is_symlink() && expected.get(known) == Some(&fs::read_link(&path)?) {
                expected.remove(known);
            } else {
                return Err(Error::Stray(path));
            }
        }
    }
    Ok(expected)
}

fn check_view(view: &Path, store: &Store) -> Result<(), Error> {
    if lacking(view, store)?.is_empty() {
        Ok(())
    } else {
        Err(Error::Store)
    }
}

/// Puts back the links that are gone. An editor that saves by renaming leaves a file in the place
/// of one, and moving that file out leaves nothing there.
fn complete(view: &Path, store: &Store) -> Result<(), Error> {
    for (name, target) in lacking(view, store)? {
        let parent = files::parent(view, name)?;
        let leaf = Path::new(name).file_name().ok_or(Error::Path)?;
        match symlinkat(target, &parent, leaf) {
            Ok(()) => parent.sync_all()?,
            Err(Errno::EXIST) => return Err(Error::Stray(view.join(name))),
            Err(error) => return Err(io::Error::from(error).into()),
        }
    }
    Ok(())
}

pub(super) fn active(tools: &Tools) -> Result<Option<PathBuf>, Error> {
    let root = tools.store();
    let store = read(tools)?;
    if !root.join(CURRENT).try_exists()? {
        // An interrupted switch can hold the enabled files back: that is not a store without any.
        return if store == Store::default() && !established(&root)? {
            Ok(None)
        } else {
            Err(Error::Store)
        };
    }
    let view = super::active_path(tools);
    check_view(&view, &store).map_err(damaged)?;
    let cancel = Cancel::default();
    for item in store.installed.iter().filter(|item| item.enabled) {
        loadable(&root, item, &cancel)?;
        for id in &item.needs {
            let helper = store
                .helpers
                .iter()
                .find(|helper| helper.id == *id)
                .ok_or(Error::Store)?;
            helper_loadable(&root, helper, &cancel)?;
        }
    }
    Ok(Some(view))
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
    store
        .helpers
        .iter()
        .filter(|helper| helper.name == name)
        .any(|helper| {
            let needed = store
                .installed
                .iter()
                .any(|item| item.enabled && item.needs.contains(&helper.id));
            needed && helper_loadable(&root, helper, &Cancel::default()).is_err()
        })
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
            if files::kept(&package.join(file))?.is_none() {
                return Err(missing(file));
            }
        }
        return Ok(());
    }
    let now = files::payload(&package, &item.contents, None, cancel)?;
    if let Some(file) = item.contents.keys().find(|file| !now.contains_key(*file)) {
        return Err(missing(file));
    }
    if now != item.contents {
        return Err(Error::Edited(item.name.clone()));
    }
    files::refuse_unrecorded(&package, &item.contents)
}

/// Refuses a helper needed by an enabled mod whose files were changed, deleted or added to.
fn helper_loadable(root: &Path, helper: &InstalledHelper, cancel: &Cancel) -> Result<(), Error> {
    let package = root.join(&helper.slot);
    let damaged = || Error::Helper {
        name: helper.name.clone(),
    };
    let now = match files::payload(&package, &helper.contents, None, cancel) {
        Ok(now) => now,
        Err(Error::File(source)) => return Err(Error::File(source)),
        Err(_) => return Err(damaged()),
    };
    if now != helper.contents {
        return Err(damaged());
    }
    match files::refuse_unrecorded(&package, &helper.contents) {
        Ok(()) => Ok(()),
        Err(Error::File(source)) => Err(Error::File(source)),
        Err(_) => Err(damaged()),
    }
}

/// What a removal copied, in the few bytes a recovery record has room for.
fn digest(contents: &Contents) -> Result<Sha256, Error> {
    let mut hash = fetch::Hasher::new();
    hash.update(&serde_json::to_vec(contents).map_err(io::Error::from)?);
    Ok(hash.finish())
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Removal {
    root: Identity,
    lock: Identity,
    current: Identity,
    previous: Identity,
    view: String,
    original: Identity,
    slot: String,
    copy: Identity,
    backup: String,
    /// The [`digest`] of the copy, which holds the person's edits and not the recorded bytes.
    payload: Sha256,
}

impl Removal {
    fn is_whole(&self, package: &Path, item: &Installed) -> Result<bool, Error> {
        let there = files::payload(package, &item.contents, None, &Cancel::default())?;
        Ok(digest(&there)? == self.payload)
    }

    fn inspect(&self, root: &Path) -> Result<(Store, PathBuf), Error> {
        if identity(&directory(root)?)? != self.root {
            return Err(Error::Changed);
        }
        let selected = publish::selected(&root.join(CURRENT))?.ok_or(Error::Store)?;
        let current = identity(&directory(&selected)?)?;
        let previous = if current == self.previous {
            selected.clone()
        } else if current == self.current {
            let prefix = if self.view.starts_with("view-") {
                "view-"
            } else {
                ".prior-"
            };
            publish::sibling(root, &self.view, prefix)?
        } else {
            return Err(Error::Changed);
        };
        if identity(&directory(&previous)?)? != self.previous {
            return Err(Error::Changed);
        }
        let store = read_index(&previous)?;
        lacking(&previous.join(ACTIVE), &store)?;
        let item = store
            .installed
            .iter()
            .find(|item| item.slot == self.slot)
            .ok_or(Error::Store)?;
        if current != self.previous {
            let removed = read_index(&selected)?;
            lacking(&selected.join(ACTIVE), &removed)?;
            if removed
                .installed
                .iter()
                .ne(store.installed.iter().filter(|i| i.slot != self.slot))
            {
                return Err(Error::Store);
            }
        }
        let package = root.join(&self.slot);
        let payload = match publish::selected(&package)? {
            Some(path) if identity(&directory(&path)?)? == self.copy => path,
            Some(path) if identity(&directory(&path)?)? != self.original => {
                return Err(Error::Changed);
            }
            _ => publish::sibling(root, &self.backup, "removed-")?,
        };
        if identity(&directory(&payload)?)? != self.copy || !self.is_whole(&payload, item)? {
            return Err(Error::Store);
        }
        Ok((store, previous))
    }

    fn restore(&self, tools: &Tools, lock: &GameLock) -> Result<(), Error> {
        let root = tools.store();
        if self.lock != lock.identity()?.1 || identity(&directory(&root)?)? != self.root {
            return Err(Error::Changed);
        }
        let (store, previous) = self.inspect(&root)?;
        let item = store
            .installed
            .iter()
            .find(|i| i.slot == self.slot)
            .ok_or(Error::Store)?;
        let package = root.join(&item.slot);
        let slot = Slot::open(tools, lock, &package)?;
        if !slot.has(self.copy) {
            if slot.exists() && !slot.has(self.original) {
                return Err(Error::Changed);
            }
            let backup = publish::sibling(&root, &self.backup, "removed-")?;
            let copy = directory(&backup)?;
            let copy_id = identity(&copy)?;
            if copy_id != self.copy {
                return Err(Error::Changed);
            }
            // The displaced directory can be only partly cleared. Do not recursively
            // remove it: it may also contain a file that interrupted the cleanup.
            drop(slot.switch(&backup, copy_id)?);
            files::same_origin(&package, &copy)?;
        }
        if !self.is_whole(&package, item)? {
            return Err(Error::Store);
        }
        #[cfg(test)]
        publish::fault::point(publish::fault::Point::Payload)?;
        let current = root.join(CURRENT);
        let view = Slot::open(tools, lock, &current)?;
        if !view.has(self.previous) {
            let previous_dir = directory(&previous)?;
            if !view.has(self.current) || identity(&previous_dir)? != self.previous {
                return Err(Error::Changed);
            }
            drop(view.switch(&previous, self.previous)?);
            files::same_origin(&current, &previous_dir)?;
        }
        #[cfg(test)]
        publish::fault::point(publish::fault::Point::Restored)?;
        if identity(&directory(&current)?)? != self.previous || read_index(&current)? != store {
            return Err(Error::Changed);
        }
        lacking(&current.join(ACTIVE), &store)?;
        lock.check_location(tools.data())
            .map_err(Error::GameState)?;
        tools.check()?;
        publish::forget(&root.join(UNDO), self)
    }
}

/// Undoes or finishes what a kill cut off, and puts back the links of the loading view that a
/// person or their editor took away.
pub(in crate::engine) fn recover(tools: &Tools, lock: &GameLock) -> Result<(), Error> {
    recover_store(tools, lock).map_err(damaged)
}

fn recover_store(tools: &Tools, lock: &GameLock) -> Result<(), Error> {
    let root = tools.store();
    match directory(&root) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let current = root.join(CURRENT);
    let slot = Slot::open(tools, lock, &current)?;
    if let Some(removal) = publish::recorded::<Removal>(&root.join(UNDO))? {
        removal.restore(tools, lock)?;
    } else {
        slot.check()?;
    }
    if !slot.exists() {
        return Ok(());
    }
    let store = read_index(&current)?;
    lock.check_location(tools.data())
        .map_err(Error::GameState)?;
    tools.check()?;
    complete(&current.join(ACTIVE), &store)?;
    // A kill can land between the first publication and recording that this store
    // is no longer fresh. Do not establish an unrelated occupant as an installation.
    if !established(&root)? {
        File::create_new(root.join(ESTABLISHED))?.sync_all()?;
        directory(&root)?.sync_all()?;
    }
    Ok(())
}

fn established(root: &Path) -> Result<bool, Error> {
    match files::open_own(&root.join(ESTABLISHED)) {
        Ok(file) if file.metadata()?.len() == 0 => Ok(true),
        Ok(_) => Err(Error::Store),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(super) struct Transaction {
    tools: Tools,
    pub(super) root: PathBuf,
    pub(super) store: Store,
    folder: File,
    current: Option<File>,
    lock: GameLock,
}

/// A temporary directory must not delete a replacement at its former name.
pub(super) struct Staged {
    path: PathBuf,
    folder: File,
    keep: bool,
}

impl Staged {
    fn new(root: &Path, prefix: &str) -> Result<Self, Error> {
        let path = TempDir::with_prefix_in(prefix, root)?.keep();
        Ok(Self {
            folder: directory(&path)?,
            path,
            keep: false,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn name(&self) -> Result<&str, Error> {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(Error::Path)
    }

    pub(super) fn check(&self) -> Result<(), Error> {
        files::same_origin(&self.path, &self.folder)
    }

    fn clear(mut self) -> Result<(), Error> {
        self.keep = true;
        self.check()?;
        fs::remove_dir_all(&self.path)?;
        Ok(())
    }

    /// Clears a generation that was switched out, link by link: a person can drop a file into the
    /// view until the moment of the switch, and what they dropped stays where it is.
    fn retire(mut self) -> Result<(), Error> {
        self.keep = true;
        self.check()?;
        let store = read_index(&self.path)?;
        let view = self.path.join(ACTIVE);
        let links = links(&store);
        for (name, target) in &links {
            let link = view.join(name);
            if fs::read_link(&link).is_ok_and(|found| found == *target) {
                unlink(&link, AtFlags::empty())?;
            }
        }
        for folder in files::folders(links.keys().copied()).iter().rev() {
            remove_empty(&view.join(folder))?;
        }
        remove_empty(&view)?;
        unlink(&self.path.join(INDEX), AtFlags::empty())?;
        remove_empty(&self.path)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.keep
            && self.check().is_ok()
            && let Err(_leftover) = fs::remove_dir_all(&self.path)
        {}
    }
}

impl Transaction {
    pub(super) fn new(data: &DataFolder, tools: Tools) -> Result<Self, Error> {
        data.check_location().map_err(Error::GameState)?;
        let guard = lock(data.path())?;
        let tools = tools.made()?;
        tools.check()?;
        let root = tools.store();
        match fs::DirBuilder::new().create(&root) {
            Ok(()) => directory(tools.path())?.sync_all()?,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let folder = directory(&root).map_err(|error| damaged(error.into()))?;
        let path = root.join(CURRENT);
        recover(&tools, &guard)?;
        let current = match directory(&path) {
            Ok(current) => Some(current),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let store = read(&tools)?;
        if current.is_some() {
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                let name = entry.file_name();
                if name != INDEX && name != ACTIVE {
                    return Err(Error::Stray(entry.path()));
                }
            }
            check_view(&path.join(ACTIVE), &store)?;
        }
        Ok(Self {
            tools,
            root,
            store,
            folder,
            current,
            lock: guard,
        })
    }

    fn index(&self, item: &Installed) -> Result<usize, Error> {
        self.store
            .installed
            .iter()
            .position(|other| other == item)
            .ok_or(Error::Changed)
    }

    /// Makes an empty package. Only Windows needs to know the files that go into it.
    pub(super) fn package<'a>(
        &self,
        _names: impl Iterator<Item = &'a str>,
    ) -> Result<Staged, Error> {
        Staged::new(&self.root, PACKAGE)
    }

    /// Whether the store is still the one this change was authorized for.
    fn guard(&self) -> Result<(), Error> {
        self.lock
            .check_location(self.tools.data())
            .map_err(Error::GameState)?;
        self.tools.check()?;
        files::same_origin(&self.root, &self.folder)
    }

    fn check(&self) -> Result<(), Error> {
        self.guard()?;
        if let Some(current) = &self.current {
            files::same_origin(&self.root.join(CURRENT), current)?;
        }
        Ok(())
    }

    /// For a change that puts files into the loading view. Turning a mod off and removing one ask
    /// for nothing of the kind: they are the way out when a mod cannot load, and two such mods must
    /// not hold each other on.
    fn check_enabled(&self, cancel: &Cancel) -> Result<(), Error> {
        let mut enabled = self.store.installed.iter().filter(|item| item.enabled);
        enabled.try_for_each(|item| loadable(&self.root, item, cancel))?;
        let needed: HashSet<&str> = self
            .store
            .installed
            .iter()
            .filter(|item| item.enabled)
            .flat_map(|item| item.needs.iter().map(String::as_str))
            .collect();
        self.store
            .helpers
            .iter()
            .filter(|helper| needed.contains(helper.id.as_str()))
            .try_for_each(|helper| helper_loadable(&self.root, helper, cancel))
    }

    /// Publishes one new store with every package it names made durable first, then deletes the
    /// packages its records replaced.
    pub(super) fn apply(
        mut self,
        store: Store,
        packages: Vec<Staged>,
        cancel: &Cancel,
    ) -> Result<Store, Error> {
        let displaced = displaced(&self.store, &store);
        self.store = store;
        self.store.validate()?;
        self.check_enabled(cancel)?;
        for package in &packages {
            sync_tree(package.path())?;
        }
        directory(&self.root)?.sync_all()?;
        self.publish(packages, cancel)?;
        for (slot, contents, keeps_edits) in displaced {
            // The new files are in place: a folder that cannot go is a leftover, no failure.
            if let Err(_leftover) = self.discard(&slot, &contents, keeps_edits) {}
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
    ) -> Result<Store, Error> {
        let slot = folder.name()?.to_owned();
        let mut item = Installed {
            slot,
            name,
            origin,
            contents,
            enabled: false,
            needs: Vec::new(),
        };
        item.enabled = self.store.conflicts(&item).is_empty();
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
            self.check_enabled(&cancel)?;
        }
        self.publish(Vec::new(), &cancel)?;
        Ok(self.store)
    }

    /// Removes the files the record names, as they are by now. Whatever else a person put beside
    /// them is refused by its place.
    pub(super) fn remove(mut self, item: &Installed) -> Result<Store, Error> {
        let index = self.index(item)?;
        let cancel = Cancel::default();
        let package = self.root.join(&item.slot);
        let original = match directory(&package) {
            Ok(folder) => folder,
            // The person deleted the package themselves: only its record is left to remove.
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.store.installed.remove(index);
                self.publish(Vec::new(), &cancel)?;
                return Ok(self.store);
            }
            Err(error) if error.kind() == ErrorKind::NotADirectory => {
                return Err(Error::Stray(package));
            }
            Err(error) => return Err(error.into()),
        };
        files::refuse_unrecorded(&package, &item.contents)?;
        let mut folders = vec![package.clone()];
        for folder in files::folders(item.contents.keys().map(String::as_str)) {
            let folder = package.join(folder);
            if folder.try_exists()? {
                folders.push(folder);
            }
        }
        for folder in &folders {
            access(folder, Access::WRITE_OK).map_err(io::Error::from)?;
        }
        // A later unlink can fail after the first succeeded. The source of a local import
        // need no longer exist, and the old index alone cannot restore its bytes.
        let mut backup = Staged::new(&self.root, "removed-")?;
        let copied = files::payload(&package, &item.contents, Some(backup.path()), &cancel)?;
        sync_tree(backup.path())?;
        self.folder.sync_all()?;
        let is_unchanged = || -> Result<(), Error> {
            files::same_origin(&package, &original)?;
            if files::payload(&package, &item.contents, None, &cancel)? != copied {
                return Err(Error::Changed);
            }
            Ok(())
        };
        is_unchanged()?;
        self.store.installed.remove(index);
        let previous = self.switch(Vec::new(), &cancel)?.ok_or(Error::Store)?;
        let current = self.root.join(CURRENT);
        let removal = Removal {
            root: identity(&self.folder)?,
            lock: self.lock.identity()?.1,
            current: identity(&directory(&current)?)?,
            previous: identity(&previous.folder)?,
            view: previous.name()?.to_owned(),
            original: identity(&original)?,
            slot: item.slot.clone(),
            copy: identity(&backup.folder)?,
            backup: backup.name()?.to_owned(),
            payload: digest(&copied)?,
        };
        let marker = self.root.join(UNDO);
        backup.keep = true;
        let check = || -> Result<(), Error> {
            self.guard()?;
            previous.check()?;
            backup.check()?;
            if identity(&directory(&current)?)? != removal.current {
                return Err(Error::Changed);
            }
            Ok(())
        };
        check()?;
        is_unchanged()?;
        publish::record(&marker, &removal)?;
        let cleanup = || -> Result<(), Error> {
            for name in copied.keys() {
                check()?;
                files::same_origin(&package, &original)?;
                unlink(&package.join(name), AtFlags::empty())?;
                #[cfg(test)]
                fault::check(fault::Step::Cleanup)?;
            }
            for folder in folders.iter().rev() {
                check()?;
                files::same_origin(&package, &original)?;
                unlink(folder, AtFlags::REMOVEDIR)?;
            }
            #[cfg(test)]
            fault::check(fault::Step::Removed)?;
            self.folder.sync_all()?;
            Ok(())
        };
        if let Err(error) = cleanup() {
            // An error at the undo step still restores the package the store names.
            #[cfg(test)]
            let undo = publish::fault::point(publish::fault::Point::Undo);
            #[cfg(not(test))]
            let undo: io::Result<()> = Ok(());
            recover(&self.tools, &self.lock)?;
            undo?;
            return Err(match error {
                // A file that arrived in the package since it was looked through.
                Error::File(source) if source.kind() == ErrorKind::DirectoryNotEmpty => {
                    Error::Changed
                }
                error => error,
            });
        }
        check()?;
        publish::forget(&marker, &removal)?;
        previous.retire()?;
        backup.clear()?;
        Ok(self.store)
    }

    fn publish(&self, packages: Vec<Staged>, cancel: &Cancel) -> Result<(), Error> {
        if let Some(previous) = self.switch(packages, cancel)? {
            previous.retire()?;
        }
        Ok(())
    }

    /// Deletes a package that no record names any more, when it holds only the files its record
    /// did. Anything else in it keeps the whole folder.
    fn discard(&self, slot: &str, contents: &Contents, keeps_edits: bool) -> Result<(), Error> {
        let package = self.root.join(slot);
        let Ok(original) = directory(&package) else {
            return Ok(());
        };
        if keeps_edits && files::payload(&package, contents, None, &Cancel::default())? != *contents
        {
            return Ok(());
        }
        if files::refuse_unrecorded(&package, contents).is_err() {
            return Ok(());
        }
        let mut present = Vec::new();
        for name in contents.keys() {
            match fs::symlink_metadata(package.join(name)) {
                Ok(meta) if meta.is_file() => present.push(name.clone()),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Ok(_) | Err(_) => return Ok(()),
            }
        }
        let mut folders = vec![package.clone()];
        for folder in files::folders(contents.keys().map(String::as_str)) {
            let path = package.join(folder);
            if path.try_exists().unwrap_or(false) {
                folders.push(path);
            }
        }
        let check = || -> Result<(), Error> {
            self.guard()?;
            files::same_origin(&package, &original)?;
            Ok(())
        };
        for name in &present {
            check()?;
            unlink(&package.join(name), AtFlags::empty())?;
            #[cfg(test)]
            fault::check(fault::Step::Cleanup)?;
        }
        for folder in folders.iter().rev() {
            check()?;
            unlink(folder, AtFlags::REMOVEDIR)?;
        }
        #[cfg(test)]
        fault::check(fault::Step::Removed)?;
        self.folder.sync_all()?;
        Ok(())
    }

    fn switch(&self, mut packages: Vec<Staged>, cancel: &Cancel) -> Result<Option<Staged>, Error> {
        self.store.validate()?;
        self.check()?;
        let mut work = Staged::new(&self.root, "view-")?;
        let next = work.path();
        let active = next.join(ACTIVE);
        fs::DirBuilder::new().create(&active)?;
        for (name, target) in links(&self.store) {
            let parent = files::parent(&active, name)?;
            let leaf = Path::new(name).file_name().ok_or(Error::Path)?;
            symlinkat(target, &parent, leaf).map_err(io::Error::from)?;
        }
        let bytes = serde_json::to_vec(&self.store).map_err(io::Error::from)?;
        if bytes.len() as u64 > INDEX_LIMIT {
            return Err(Error::Limit);
        }
        let mut index = File::create_new(next.join(INDEX))?;
        #[cfg(test)]
        fault::check(fault::Step::Write)?;
        index.write_all(&bytes)?;
        index.sync_all()?;
        sync_tree(next)?;
        check_view(&active, &self.store)?;
        work.check()?;
        for package in &packages {
            package.check()?;
        }
        self.check()?;
        let slot = Slot::open(&self.tools, &self.lock, &self.root.join(CURRENT))?;
        if !slot.matches(self.current.as_ref())? {
            return Err(Error::Changed);
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        #[cfg(test)]
        fault::check(fault::Step::Rename)?;
        // Even a failed parent sync can leave the new generation visible.
        for package in &mut packages {
            package.keep = true;
        }
        work.keep = true;
        let staged = identity(&work.folder)?;
        let displaced = slot.switch(work.path(), staged)?;
        files::same_origin(&self.root.join(CURRENT), &work.folder)?;
        if self.current.is_none() {
            File::create_new(self.root.join(ESTABLISHED))?.sync_all()?;
        }
        #[cfg(test)]
        fault::check(fault::Step::Published)?;
        self.folder.sync_all()?;
        let Some(previous) = &self.current else {
            return Ok(None);
        };
        work.path = displaced.ok_or(Error::Store)?;
        files::same_origin(work.path(), previous)?;
        work.folder = previous.try_clone()?;
        Ok(Some(work))
    }
}

/// The packages an old store names that a new one does not, with the files of their records, and
/// whether a person's edits in one keep it: a mod's does, a helper's not.
fn displaced(old: &Store, new: &Store) -> Vec<(String, Contents, bool)> {
    let kept: HashSet<&str> = new
        .installed
        .iter()
        .map(|item| item.slot.as_str())
        .chain(new.helpers.iter().map(|helper| helper.slot.as_str()))
        .collect();
    old.installed
        .iter()
        .map(|item| (&item.slot, &item.contents, true))
        .chain(
            old.helpers
                .iter()
                .map(|helper| (&helper.slot, &helper.contents, false)),
        )
        .filter(|(slot, ..)| !kept.contains(slot.as_str()))
        .map(|(slot, contents, keeps_edits)| (slot.clone(), contents.clone(), keeps_edits))
        .collect()
}

fn unlink(path: &Path, flags: AtFlags) -> Result<(), Error> {
    let folder = directory(path.parent().ok_or(Error::Path)?)?;
    let name = path.file_name().ok_or(Error::Path)?;
    unlinkat(&folder, name, flags).map_err(io::Error::from)?;
    Ok(())
}

/// Removes a folder, unless something lies in it.
fn remove_empty(folder: &Path) -> Result<(), Error> {
    match unlink(folder, AtFlags::REMOVEDIR) {
        Err(Error::File(error))
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        removed => removed,
    }
}

fn sync_tree(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sync_tree(&entry.path())?;
        }
    }
    #[cfg(test)]
    fault::check(fault::Step::Sync)?;
    directory(folder)?.sync_all()
}

#[cfg(test)]
pub(super) mod fault {
    use std::cell::Cell;
    use std::io;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in crate::engine::mods) enum Step {
        Write,
        Sync,
        Rename,
        Published,
        Cleanup,
        Removed,
    }

    impl Step {
        pub(in crate::engine::mods) fn name(self) -> &'static str {
            match self {
                Self::Write => "write",
                Self::Sync => "sync",
                Self::Rename => "rename",
                Self::Published => "published",
                Self::Cleanup => "cleanup",
                Self::Removed => "removed",
            }
        }
    }

    thread_local! {
        pub(in crate::engine::mods) static FAIL: Cell<Option<Step>> = const { Cell::new(None) };
    }

    pub(super) fn check(step: Step) -> io::Result<()> {
        super::super::publish::fault::stop(step.name());
        if FAIL.get() == Some(step) {
            FAIL.set(None);
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::fault::{FAIL, Step};
    use super::*;
    use crate::engine::builds;
    use crate::engine::mods::{inspect, remove, set_enabled};
    use crate::engine::setup;
    use crate::engine::state::{Folders, State};

    fn active(data: &Path) -> Result<Option<PathBuf>, Error> {
        super::active(&Tools::find(data)?)
    }

    fn read(data: &Path) -> Result<Store, Error> {
        Store::read(data)
    }

    fn prepared(data: &DataFolder, enabled: bool) {
        let tools = data.path().join("tools");
        fs::write(tools.join("SDL3.dll"), b"controller").unwrap();
        for (source, id, exe) in [(1, "wide", "lamp.exe"), (2, "tall", "bin/beam.exe")] {
            let root = tools.join(id);
            let path = root.join(exe);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, id).unwrap();
            let build = builds::Installed {
                source: [source; 32].into(),
                sha256: [0; 32].into(),
                id: id.into(),
                version: "v1".into(),
                root,
                executable: exe.into(),
                published: 1,
                fraction: String::new(),
                damaged: false,
                rules: crate::engine::list::Rules::default(),
                direct3d: None,
                engine: crate::engine::list::Engine::Larp,
            };
            let start = setup::prepare_build(data, &build, &tools).unwrap();
            assert_eq!(fs::read_to_string(&start).unwrap(), id);
            let view = start.with_file_name("mods");
            let files: Vec<_> = fs::read_dir(view)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    (entry.file_name(), fs::read(entry.path()).unwrap())
                })
                .collect();
            if enabled {
                assert_eq!(files, [("blue.dll".into(), b"blue".to_vec())]);
            } else {
                assert_eq!(files, []);
            }
        }
    }

    #[test]
    fn a_failed_cleanup_keeps_the_whole_package_and_both_prepared_views() {
        for step in [Step::Cleanup, Step::Removed] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let mut state = State::open(Folders {
                config: root.join("config"),
                data: root.join("data"),
            })
            .unwrap();
            state.settings_mut().game_folder = Some(root.join("original"));
            state.settings_mut().game_exe = Some(root.join("original/file.exe"));
            let data = state.judge().unwrap();
            let source = root.join("blue.dll");
            fs::write(&source, b"blue").unwrap();
            let first = inspect(&source)
                .unwrap()
                .import(&data, &Cancel::default())
                .unwrap();
            prepared(&data, true);
            let bundle = root.join("bundle");
            fs::create_dir_all(bundle.join("prefs")).unwrap();
            fs::write(bundle.join("blue.dll"), b"other").unwrap();
            fs::write(bundle.join("prefs/size.ini"), b"small").unwrap();
            let before = inspect(&bundle)
                .unwrap()
                .import(&data, &Cancel::default())
                .unwrap();
            fs::remove_dir_all(bundle).unwrap();
            let blocked = &before.installed()[1];
            let package = blocked.folder(&data);
            let first_package = first.installed()[0].folder(&data);
            FAIL.set(Some(step));
            assert!(matches!(
                remove(&data, blocked),
                Err(Error::File(error)) if error.kind() == io::ErrorKind::StorageFull
            ));
            assert_eq!(FAIL.get(), None);
            assert_eq!(Store::read(data.path()).unwrap(), before);
            assert_eq!(fs::read(package.join("blue.dll")).unwrap(), b"other");
            assert_eq!(fs::read(package.join("prefs/size.ini")).unwrap(), b"small");
            assert_eq!(fs::read(first_package.join("blue.dll")).unwrap(), b"blue");
            let view = active(data.path()).unwrap().unwrap();
            assert_eq!(fs::read(view.join("blue.dll")).unwrap(), b"blue");
            assert!(!view.join("prefs").try_exists().unwrap());
            prepared(&data, true);
            assert_eq!(remove(&data, blocked).unwrap(), first);
            assert!(!package.try_exists().unwrap());
            assert_eq!(fs::read(view.join("blue.dll")).unwrap(), b"blue");
            FAIL.set(Some(step));
            assert!(matches!(
                remove(&data, &first.installed()[0]),
                Err(Error::File(error)) if error.kind() == io::ErrorKind::StorageFull
            ));
            assert_eq!(FAIL.get(), None);
            assert_eq!(Store::read(data.path()).unwrap(), first);
            assert_eq!(fs::read(first_package.join("blue.dll")).unwrap(), b"blue");
            let view = active(data.path()).unwrap().unwrap();
            assert_eq!(fs::read(view.join("blue.dll")).unwrap(), b"blue");
            assert_eq!(fs::read_dir(&view).unwrap().count(), 1);
            prepared(&data, true);
            assert_eq!(
                remove(&data, &first.installed()[0]).unwrap(),
                Store::default()
            );
            let view = active(data.path()).unwrap().unwrap();
            assert_eq!(fs::read_dir(&view).unwrap().count(), 0);
            prepared(&data, false);
        }
    }

    #[test]
    fn a_failed_publication_reopens_as_one_generation() {
        for step in [Step::Write, Step::Sync, Step::Rename, Step::Published] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let mut state = State::open(Folders {
                config: root.join("config"),
                data: root.join("data"),
            })
            .unwrap();
            state.settings_mut().game_folder = Some(root.join("original"));
            state.settings_mut().game_exe = Some(root.join("original/file.exe"));
            let data = state.judge().unwrap();
            let source = root.join("blue.dll");
            fs::write(&source, b"blue").unwrap();
            let install = || inspect(&source).unwrap().import(&data, &Cancel::default());
            FAIL.set(Some(step));
            assert!(
                matches!(install(), Err(Error::File(error)) if error.kind() == io::ErrorKind::StorageFull)
            );
            let reopened = read(data.path()).unwrap();
            let store = if step == Step::Published {
                reopened
            } else {
                assert_eq!(reopened, Store::default());
                assert_eq!(active(data.path()).unwrap(), None);
                install().unwrap()
            };
            let [item] = store.installed() else {
                panic!("one durable package")
            };
            let bytes = item.folder(&data).join("blue.dll");
            let view = active(data.path()).unwrap().unwrap();
            assert_eq!(fs::read(view.join("blue.dll")).unwrap(), b"blue");
            prepared(&data, true);
            FAIL.set(Some(step));
            assert!(
                matches!(set_enabled(&data, item, false), Err(Error::File(error)) if error.kind() == io::ErrorKind::StorageFull)
            );
            assert_eq!(FAIL.get(), None);
            prepared(&data, step != Step::Published);
            let after = read(data.path()).unwrap();
            assert_eq!(after.installed()[0].enabled(), step != Step::Published);
            assert_eq!(fs::read(&bytes).unwrap(), b"blue");
            let view = active(data.path()).unwrap().unwrap();
            assert_eq!(
                view.join("blue.dll").try_exists().unwrap(),
                step != Step::Published
            );
            assert_eq!(
                fs::read_dir(&view).unwrap().count(),
                usize::from(step != Step::Published)
            );
            if step != Step::Published {
                assert_eq!(fs::read(view.join("blue.dll")).unwrap(), b"blue");
            }
            FAIL.set(Some(step));
            assert!(
                matches!(remove(&data, &after.installed()[0]), Err(Error::File(error)) if error.kind() == io::ErrorKind::StorageFull)
            );
            assert_eq!(FAIL.get(), None);
            prepared(&data, step != Step::Published);
            let last = read(data.path()).unwrap();
            assert_eq!(
                last,
                if step == Step::Published {
                    Store::default()
                } else {
                    after
                }
            );
            assert_eq!(fs::read(&bytes).unwrap(), b"blue");
            assert_eq!(active(data.path()).unwrap().unwrap(), view);
            let entries = fs::read_dir(&view).unwrap().count();
            assert_eq!(
                entries,
                usize::from(last.installed().first().is_some_and(Installed::enabled))
            );
            if entries == 1 {
                assert_eq!(fs::read(view.join("blue.dll")).unwrap(), b"blue");
            }
        }
    }
}
