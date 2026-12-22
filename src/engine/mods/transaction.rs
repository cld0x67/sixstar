//! The package is durable before any index can name it. Builds share a stable target for
//! the index and all the loader's links. Removal keeps a complete copy until cleanup commits.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rustix::fs::{Access, AtFlags, access, symlinkat, unlinkat};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use super::publish::{self, Identity, Slot, identity};
use super::{
    ACTIVE, CURRENT, Cancel, Contents, Error, GameLock, INDEX, Installed, Origin, ROOT, Store,
    directory, files, lock, open_file,
};
use crate::engine::state::DataFolder;

const INDEX_LIMIT: u64 = 8 << 20;
const UNDO: &str = ".removing";
const ESTABLISHED: &str = ".established";

pub(super) fn read(data: &Path) -> Result<Store, Error> {
    let root = data.join(ROOT);
    if let Some(removal) = publish::recorded::<Removal>(&root.join(UNDO))? {
        return removal.inspect(&root).map(|(store, _)| store);
    }
    let Some(current) = publish::selected(&root.join(CURRENT))? else {
        return if established(&root)? {
            Err(Error::Store)
        } else {
            Ok(Store::default())
        };
    };
    read_index(&current)
}

fn read_index(current: &Path) -> Result<Store, Error> {
    directory(current)?;
    let file = open_file(&current.join(INDEX))?;
    let mut bytes = Vec::new();
    file.take(INDEX_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INDEX_LIMIT {
        return Err(Error::Limit);
    }
    let store: Store = serde_json::from_slice(&bytes).map_err(|_| Error::Store)?;
    store.validate()?;
    Ok(store)
}

fn links(store: &Store) -> BTreeMap<&str, PathBuf> {
    let mut links = BTreeMap::new();
    for item in store.installed.iter().filter(|item| item.enabled) {
        for name in item.contents.keys() {
            let mut target = PathBuf::from("../..");
            for _ in name.match_indices('/') {
                target.push("..");
            }
            links.insert(name.as_str(), target.join(&item.slot).join(name));
        }
    }
    links
}

/// An unexpected file in the loading view must not become code, nor be swept up on removal.
fn check_view(view: &Path, store: &Store) -> Result<(), Error> {
    let mut expected = links(store);
    let mut directories = BTreeSet::new();
    for name in expected.keys() {
        for (at, _) in name.match_indices('/') {
            directories.insert(&name[..at]);
        }
    }
    let mut folders = vec![view.to_owned()];
    while let Some(folder) = folders.pop() {
        directory(&folder)?;
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let path = entry.path();
            let name = path
                .strip_prefix(view)
                .ok()
                .and_then(Path::to_str)
                .ok_or(Error::Store)?;
            if entry.file_type()?.is_dir() && directories.remove(name) {
                folders.push(path);
            } else if expected.remove(name) != Some(fs::read_link(&path)?) {
                return Err(Error::Store);
            }
        }
    }
    if !expected.is_empty() || !directories.is_empty() {
        return Err(Error::Store);
    }
    Ok(())
}

pub(super) fn active(data: &Path) -> Result<Option<PathBuf>, Error> {
    let root = data.join(ROOT);
    let store = read(data)?;
    if !root.join(CURRENT).try_exists()? {
        // An interrupted switch can hold the enabled files back: that is not a store without any.
        return if store == Store::default() && !established(&root)? {
            Ok(None)
        } else {
            Err(Error::Store)
        };
    }
    let view = super::active_path(data);
    check_view(&view, &store)?;
    for item in store.installed.iter().filter(|item| item.enabled) {
        check_package(&root, item)?;
    }
    Ok(Some(view))
}

fn check_package(root: &Path, item: &Installed) -> Result<(), Error> {
    let folder = root.join(&item.slot);
    directory(&folder)?;
    if files::local(&folder, None, &Cancel::default())? != item.contents {
        return Err(Error::Store);
    }
    Ok(())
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
}

impl Removal {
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
        check_view(&previous.join(ACTIVE), &store)?;
        let item = store
            .installed
            .iter()
            .find(|item| item.slot == self.slot)
            .ok_or(Error::Store)?;
        if current != self.previous {
            let removed = read_index(&selected)?;
            check_view(&selected.join(ACTIVE), &removed)?;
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
        if identity(&directory(&payload)?)? != self.copy
            || files::local(&payload, None, &Cancel::default())? != item.contents
        {
            return Err(Error::Store);
        }
        for other in &store.installed {
            if other.slot != self.slot {
                check_package(root, other)?;
            }
        }
        Ok((store, previous))
    }

    fn restore(&self, data: &Path, lock: &GameLock) -> Result<(), Error> {
        let root = data.join(ROOT);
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
        let slot = Slot::open(data, lock, &package)?;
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
        check_package(&root, item)?;
        #[cfg(test)]
        publish::fault::point(publish::fault::Point::Payload)?;
        let current = root.join(CURRENT);
        let view = Slot::open(data, lock, &current)?;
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
        check_view(&current.join(ACTIVE), &store)?;
        lock.check_location(data).map_err(Error::GameState)?;
        publish::forget(&root.join(UNDO), self)
    }
}

pub(in crate::engine) fn recover(data: &Path, lock: &GameLock) -> Result<(), Error> {
    let root = data.join(ROOT);
    match directory(&root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let current = root.join(CURRENT);
    let slot = Slot::open(data, lock, &current)?;
    if let Some(removal) = publish::recorded::<Removal>(&root.join(UNDO))? {
        removal.restore(data, lock)?;
    } else {
        slot.check()?;
    }
    // A kill can land between the first publication and recording that this store
    // is no longer fresh. Do not establish an unrelated occupant as an installation.
    if slot.exists() && !established(&root)? {
        let store = read_index(&current)?;
        check_view(&current.join(ACTIVE), &store)?;
        lock.check_location(data).map_err(Error::GameState)?;
        File::create_new(root.join(ESTABLISHED))?.sync_all()?;
        directory(&root)?.sync_all()?;
    }
    Ok(())
}

fn established(root: &Path) -> Result<bool, Error> {
    match open_file(&root.join(ESTABLISHED)) {
        Ok(file) if file.metadata()?.len() == 0 => Ok(true),
        Ok(_) => Err(Error::Store),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(super) struct Transaction {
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

    fn name(&self) -> Result<&str, Error> {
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
    pub(super) fn new(data: &DataFolder) -> Result<Self, Error> {
        data.check_location().map_err(Error::GameState)?;
        let guard = lock(data.path())?;
        let root = data.path().join(ROOT);
        for folder in [data.path().join("tools"), root.clone()] {
            match fs::DirBuilder::new().create(&folder) {
                Ok(()) => directory(folder.parent().ok_or(Error::Path)?)?.sync_all()?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
            directory(&folder)?;
        }
        let folder = directory(&root)?;
        let path = root.join(CURRENT);
        recover(data.path(), &guard)?;
        let current = match directory(&path) {
            Ok(current) => Some(current),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let store = read(data.path())?;
        if current.is_some() {
            for entry in fs::read_dir(&path)? {
                let name = entry?.file_name();
                if name != INDEX && name != ACTIVE {
                    return Err(Error::Store);
                }
            }
            check_view(&path.join(ACTIVE), &store)?;
        }
        Ok(Self {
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

    pub(super) fn package(&self) -> Result<Staged, Error> {
        Staged::new(&self.root, "pkg-")
    }

    fn data(&self) -> Result<&Path, Error> {
        self.root.parent().and_then(Path::parent).ok_or(Error::Path)
    }

    fn check(&self) -> Result<(), Error> {
        files::same_origin(&self.root, &self.folder)?;
        self.lock
            .check_location(self.data()?)
            .map_err(Error::GameState)?;
        if let Some(current) = &self.current {
            files::same_origin(&self.root.join(CURRENT), current)?;
        }
        Ok(())
    }

    pub(super) fn install(
        mut self,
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
        };
        item.enabled = self.store.conflicts(&item).is_empty();
        self.store.installed.push(item);
        sync_tree(folder.path())?;
        directory(&self.root)?.sync_all()?;
        self.publish(Some(folder), cancel)
    }

    pub(super) fn toggle(mut self, item: &Installed, enabled: bool) -> Result<Store, Error> {
        let index = self.index(item)?;
        self.store.installed[index].enabled = enabled;
        self.publish(None, &Cancel::default())
    }

    pub(super) fn remove(mut self, item: &Installed) -> Result<Store, Error> {
        let index = self.index(item)?;
        let package = self.root.join(&item.slot);
        check_package(&self.root, item)?;
        let mut folders = BTreeSet::new();
        for name in item.contents.keys() {
            for ancestor in Path::new(name).ancestors().skip(1) {
                folders.insert(package.join(ancestor));
            }
        }
        let original = directory(&package)?;
        for folder in &folders {
            access(folder, Access::WRITE_OK).map_err(io::Error::from)?;
            for entry in fs::read_dir(folder)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() && !folders.contains(&entry.path()) {
                    return Err(Error::Store);
                }
            }
        }
        // A later unlink can fail after the first succeeded. The source of a local import
        // need no longer exist, and the old index alone cannot restore its bytes.
        let mut backup = Staged::new(&self.root, "removed-")?;
        let cancel = Cancel::default();
        if files::local(&package, Some(backup.path()), &cancel)? != item.contents {
            return Err(Error::Changed);
        }
        sync_tree(backup.path())?;
        self.folder.sync_all()?;
        self.store.installed.remove(index);
        let previous = self.switch(None, &cancel)?.ok_or(Error::Store)?;
        let data = self.data()?;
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
        };
        let marker = self.root.join(UNDO);
        backup.keep = true;
        let check = || -> Result<(), Error> {
            self.lock.check_location(data).map_err(Error::GameState)?;
            files::same_origin(&self.root, &self.folder)?;
            previous.check()?;
            backup.check()?;
            if identity(&directory(&current)?)? != removal.current {
                return Err(Error::Changed);
            }
            Ok(())
        };
        check()?;
        files::same_origin(&package, &original)?;
        check_package(&self.root, item)?;
        publish::record(&marker, &removal)?;
        let cleanup = || -> Result<(), Error> {
            for name in item.contents.keys() {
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
            recover(data, &self.lock)?;
            undo?;
            return Err(error);
        }
        check()?;
        publish::forget(&marker, &removal)?;
        previous.clear()?;
        backup.clear()?;
        Ok(self.store)
    }

    fn publish(self, package: Option<Staged>, cancel: &Cancel) -> Result<Store, Error> {
        if let Some(previous) = self.switch(package, cancel)? {
            previous.clear()?;
        }
        Ok(self.store)
    }

    fn switch(&self, package: Option<Staged>, cancel: &Cancel) -> Result<Option<Staged>, Error> {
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
        for item in &self.store.installed {
            let path = self.root.join(&item.slot);
            if files::local(&path, None, cancel)? != item.contents {
                return Err(Error::Store);
            }
        }
        check_view(&active, &self.store)?;
        work.check()?;
        if let Some(package) = &package {
            package.check()?;
        }
        self.check()?;
        let slot = Slot::open(self.data()?, &self.lock, &self.root.join(CURRENT))?;
        if !slot.matches(self.current.as_ref())? {
            return Err(Error::Changed);
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        #[cfg(test)]
        fault::check(fault::Step::Rename)?;
        // Even a failed parent sync can leave the new generation visible.
        if let Some(mut package) = package {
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

fn unlink(path: &Path, flags: AtFlags) -> Result<(), Error> {
    let folder = directory(path.parent().ok_or(Error::Path)?)?;
    let name = path.file_name().ok_or(Error::Path)?;
    unlinkat(&folder, name, flags).map_err(io::Error::from)?;
    Ok(())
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

    thread_local! {
        pub(in crate::engine::mods) static FAIL: Cell<Option<Step>> = const { Cell::new(None) };
    }

    pub(super) fn check(step: Step) -> io::Result<()> {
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

    fn prepared(data: &DataFolder, enabled: bool) {
        let tools = data.path().join("tools");
        fs::write(tools.join("SDL3.dll"), b"controller").unwrap();
        for (id, exe) in [("wide", "lamp.exe"), ("tall", "bin/beam.exe")] {
            let root = tools.join(id);
            let path = root.join(exe);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, id).unwrap();
            let build = builds::Installed {
                id: id.into(),
                version: "v1".into(),
                root,
                executable: exe.into(),
                published: 1,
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
