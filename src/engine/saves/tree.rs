//! A record is evidence, never a list of paths to open. Every operation takes one name in a
//! held directory. Rechecking identity detects a stale selection; it does not confine a syscall.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::io::AsHandle;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
#[cfg(unix)]
use std::time::{Duration, UNIX_EPOCH};

use aws_lc_rs::digest;
#[cfg(target_os = "linux")]
use linux::{Folder, identity};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
#[cfg(windows)]
use windows::{Folder, identity};
#[cfg(windows)]
pub(crate) use windows::{is_in_use, is_sharing_violation, while_in_use};

#[cfg(test)]
use super::switch::tests::safety::{Step, at};
use super::{Error, Result, Set, xbox};
use crate::engine::fetch::Sha256;
use crate::engine::state::DataFolder;

const MAX_RECORD: u64 = 16 << 20;
const MAX_ENTRIES: usize = 65_536;
const MAX_DEPTH: usize = 64;
/// What a look reads at most. A restore's work folder holds the set that was in play, its safety
/// copy and the new one, each as large as a copy takes, with a few folders and records around them;
/// the deepest lies in `new/data/<title>`.
const WORK_ENTRIES: usize = 3 * MAX_ENTRIES + 16;
const WORK_DEPTH: usize = MAX_DEPTH + 3;
/// The files that say what the folder they lie in is.
const RECORDS: [&str; 2] = ["record.json", "job.json"];
/// The drive's number and the entry's on it, which tell two entries apart only until the computer
/// restarts.
pub(super) type Identity = (u64, u64);

#[derive(Clone, Copy)]
enum Access {
    Read,
    /// A file of another port's folder: the other program keeps writing, renaming and deleting
    /// around it while it is read.
    ReadForeign,
    /// A new file for the person alone.
    New,
    /// A new file with the rights that any program's gets.
    NewShared,
    Lock,
    Probe,
}

#[derive(Clone, Copy)]
enum Move {
    Directory,
    File,
    ReplaceFile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Entry {
    id: Identity,
    directory: bool,
    bytes: u64,
}

impl Entry {
    fn read(file: &File) -> io::Result<Self> {
        let entry = Self::lock(file)?;
        if !entry.directory {
            #[cfg(unix)]
            let links = file.metadata()?.nlink();
            #[cfg(windows)]
            let links = winapi_util::file::information(file)?.number_of_links();
            match links {
                1 => {}
                // Deleted or replaced since it was opened.
                0 => return Err(io::ErrorKind::NotFound.into()),
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
        Ok(entry)
    }

    /// A copy of the data folder made of hard links gives a lock a second name. It stays the same
    /// lock, and nothing is ever written into it.
    fn lock(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !is_plain(&metadata) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            id: identity(file)?,
            directory: metadata.is_dir(),
            bytes: metadata.len(),
        })
    }
}

impl Folder {
    fn entry(&self, name: &OsStr) -> io::Result<Entry> {
        Entry::read(&self.probe(name)?)
    }

    /// As [`Self::entry`], for a lock file alone.
    fn lock_entry(&self, name: &OsStr) -> io::Result<Entry> {
        Entry::lock(&self.probe(name)?)
    }
}

/// One file as it was at a look. Another one at its path differs, and so does the same one once
/// something was written to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSeen {
    id: Identity,
    bytes: u64,
    changed: SystemTime,
    /// Whether `changed` counts the file's arrival at its name too, by this computer's clock.
    tells_arrival: bool,
}

impl FileSeen {
    /// When the file last changed or came to its name, where its file system tells.
    pub(super) fn arrived(&self) -> Option<SystemTime> {
        self.tells_arrival.then_some(self.changed)
    }
}

/// The claim outlives a turn. Children may legitimately have changed between turns and while a game
/// ran, but never between two uses of a directory in one look, except at our own renames and
/// removals. [`Self::begin`] starts a look.
#[derive(Debug)]
pub(crate) struct Disk {
    path: PathBuf,
    root: Identity,
    claim: Option<DataFolder>,
    game: std::sync::OnceLock<Identity>,
    seen: Mutex<BTreeMap<PathBuf, Identity>>,
    shares_new_files: bool,
    /// Whether this is another port's folder, whose game may write, rename and delete in it.
    foreign: bool,
}

impl Disk {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        Self::rooted(path, false)
    }

    /// Another port's folder, for [`Self::listing`] and [`Self::read_source`] alone.
    pub(crate) fn source(path: &Path) -> io::Result<Self> {
        Self::rooted(path, true)
    }

    fn rooted(path: &Path, foreign: bool) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let root = if foreign {
            Folder::root_shared(path)?
        } else {
            Folder::root(path)?
        };
        #[cfg(test)]
        if foreign {
            at(Step::Read, path)?;
        }
        Ok(Self {
            path: path.to_owned(),
            root: root.id()?,
            claim: None,
            game: std::sync::OnceLock::new(),
            seen: Mutex::default(),
            shares_new_files: false,
            foreign,
        })
    }

    /// New files get the rights that any program's get from now on, on Linux what the person's
    /// umask leaves. Without this they are the person's alone, as saves are.
    pub(super) fn share_new_files(&mut self) {
        self.shares_new_files = true;
    }

    pub(crate) fn claimed(data: &DataFolder) -> io::Result<Self> {
        let mut disk = Self::open(data.path())?;
        disk.claim = Some(data.clone());
        disk.check()?;
        Ok(disk)
    }

    pub(super) fn begin(&self) -> io::Result<()> {
        self.check()?;
        self.seen.lock().expect("save turn poisoned").clear();
        Ok(())
    }

    fn check(&self) -> io::Result<()> {
        self.checked_root(false).map(drop)
    }

    fn checked_root(&self, writable: bool) -> io::Result<Folder> {
        let root = if self.foreign {
            Folder::root_shared(&self.path)?
        } else if writable {
            Folder::root_writable(&self.path)?
        } else {
            Folder::root(&self.path)?
        };
        let id = root.id()?;
        if id != self.root {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Some(data) = &self.claim {
            data.verify_save_root(id)?;
        }
        if let Some(expected) = self.game.get()
            && root
                .lock_entry(OsStr::new(crate::engine::launch::lock::FILE))?
                .id
                != *expected
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(root)
    }

    pub(super) fn game_lock(&self) -> io::Result<File> {
        let root = self.checked_root(false)?;
        let path = Path::new(crate::engine::launch::lock::FILE);
        let file = open_lock(&root, path, true)?;
        let id = identity(&file)?;
        if *self.game.get_or_init(|| id) != id {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    fn remember(&self, path: &Path, id: Identity) -> Result<()> {
        let mut seen = self.seen.lock().expect("save turn poisoned");
        if *seen.entry(path.to_owned()).or_insert(id) != id {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn forget(&self, path: &Path) {
        self.seen
            .lock()
            .expect("save turn poisoned")
            .retain(|known, _| !known.starts_with(path));
    }

    fn folder(&self, path: &Path) -> Result<Folder> {
        self.folder_with(path, false)
    }

    /// A folder whose directory will be the destination of a rename. Its last handle grants
    /// write sharing to the kernel's own open of that directory during the rename, while the
    /// ancestors keep refusing foreign writers and every handle ends with this step.
    fn move_folder(&self, path: &Path) -> Result<Folder> {
        self.folder_with(path, true)
    }

    fn folder_with(&self, path: &Path, writable: bool) -> Result<Folder> {
        let relative = path.strip_prefix(&self.path).map_err(|_| Error::Unsafe)?;
        let mut current = self.path.clone();
        let mut folder = self.checked_root(writable && relative.as_os_str().is_empty())?;
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            let Component::Normal(name) = part else {
                return Err(Error::Unsafe);
            };
            current.push(name);
            folder = if self.foreign {
                folder.below_shared(Path::new(name))?
            } else if writable && parts.peek().is_none() {
                folder.below_writable(Path::new(name))?
            } else {
                folder.below(Path::new(name))?
            };
            self.remember(&current, folder.id()?)?;
        }
        Ok(folder)
    }

    /// The source parent of a rename. A component equal to the destination parent shares write
    /// too, since every handle on the directory the kernel opens for its relative rename open
    /// must grant write sharing.
    fn move_source(&self, path: &Path, dest_parent: &Path) -> Result<Folder> {
        let relative = path.strip_prefix(&self.path).map_err(|_| Error::Unsafe)?;
        let mut current = self.path.clone();
        let mut folder = self.checked_root(dest_parent == self.path)?;
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err(Error::Unsafe);
            };
            current.push(name);
            folder = if current.as_path() == dest_parent {
                folder.below_writable(Path::new(name))?
            } else {
                folder.below(Path::new(name))?
            };
            self.remember(&current, folder.id()?)?;
        }
        Ok(folder)
    }

    /// What a record on the disk may name a folder by: its inode number, or its file index on
    /// Windows. A drive can get another device number at the next start of the computer, and a
    /// record that held one would refuse to finish or undo what a power cut left.
    pub(super) fn id(&self, path: &Path) -> Result<u64> {
        let (_drive, number) = self.folder(path)?.id()?;
        Ok(number)
    }

    /// The folders at and below `roots`, for a comparison within one run. What cannot be read is
    /// left out.
    pub(super) fn folders(&self, roots: Vec<PathBuf>) -> BTreeSet<Identity> {
        let mut found = BTreeSet::new();
        let mut todo = roots;
        while let Some(path) = todo.pop() {
            if found.len() >= MAX_ENTRIES {
                break;
            }
            if let Ok(Some(entry)) = self.entry(&path)
                && entry.directory
            {
                found.insert(entry.id);
                todo.extend(self.children(&path).unwrap_or_default());
            }
        }
        found
    }

    fn entry(&self, path: &Path) -> Result<Option<Entry>> {
        let parent = self.folder(parent(path)?)?;
        match parent.entry(name(path)?) {
            Ok(entry) => {
                if entry.directory {
                    self.remember(path, entry.id)?;
                }
                Ok(Some(entry))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self
                    .seen
                    .lock()
                    .expect("save turn poisoned")
                    .contains_key(path)
                {
                    return Err(Error::Changed);
                }
                Ok(None)
            }
            // What `Entry::read` refuses: a link, a second name of a file, a special file.
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(Error::Unsafe),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn directory(&self, path: &Path) -> Result<bool> {
        match self.entry(path)? {
            Some(entry) if entry.directory => Ok(true),
            Some(_) => Err(Error::Unsafe),
            None => Ok(false),
        }
    }

    pub(super) fn file(&self, path: &Path) -> Result<bool> {
        match self.entry(path)? {
            Some(entry) if !entry.directory => Ok(true),
            Some(_) => Err(Error::Unsafe),
            None => Ok(false),
        }
    }

    /// Every name in the folder `path`, one that [`Self::children`] refuses included.
    pub(super) fn names(&self, path: &Path) -> Result<Vec<OsString>> {
        Ok(self.folder(path)?.names()?)
    }

    pub(super) fn children(&self, path: &Path) -> Result<Vec<PathBuf>> {
        self.names(path)?
            .iter()
            .map(|part| child(path, part))
            .collect()
    }

    /// What another port's folder holds, by name, and `None` for a link or a special file. It is
    /// told by the folder's own listing: on Windows that opens none of the entries.
    pub(crate) fn listing(&self, path: &Path) -> Result<BTreeMap<PathBuf, Option<Metadata>>> {
        self.folder(path).map(drop)?;
        let entries = path.read_dir()?;
        #[cfg(test)]
        at(Step::Read, path)?;
        let mut found = BTreeMap::new();
        for entry in entries {
            let entry = entry?;
            let metadata = match entry.metadata() {
                // It went while the folder was listed.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                other => other?,
            };
            if found.len() == MAX_ENTRIES {
                return Err(io::Error::from(io::ErrorKind::InvalidData).into());
            }
            let plain = is_plain(&metadata).then_some(metadata);
            found.insert(child(path, &entry.file_name())?, plain);
        }
        Ok(found)
    }

    /// The bytes of a file of another port, read in one go and at most one more than `most`.
    /// The file is open for this read alone, because Windows refuses a `MoveFileEx` over a file that
    /// anybody has open, however it is shared (measured 2027-01-02). One with several names is an
    /// ordinary file here: a port keeps hard links to saved space.
    pub(crate) fn read_source(&self, path: &Path, most: u64) -> Result<Vec<u8>> {
        let folder = self.folder(parent(path)?)?;
        let file = folder.open(name(path)?, Access::ReadForeign)?;
        let entry = Entry::lock(&file)?;
        if entry.directory {
            return Err(Error::Changed);
        }
        #[cfg(test)]
        at(Step::Read, path)?;
        let expected = entry.bytes.min(most.saturating_add(1));
        let mut bytes = Vec::with_capacity(usize::try_from(expected).unwrap_or(0));
        (&file).take(expected).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != expected || Entry::lock(&file)? != entry {
            return Err(Error::Changed);
        }
        Ok(bytes)
    }

    pub(super) fn missing(&self, path: &Path) -> Result<Option<PathBuf>> {
        let mut current = self.path.clone();
        let relative = path.strip_prefix(&self.path).map_err(|_| Error::Unsafe)?;
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err(Error::Unsafe);
            };
            current.push(name);
            if !self.directory(&current)? {
                return Ok(Some(current));
            }
        }
        Ok(None)
    }

    pub(crate) fn ensure(&self, path: &Path) -> Result<()> {
        while let Some(next) = self.missing(path)? {
            self.create(&next)?;
        }
        Ok(())
    }

    pub(crate) fn create(&self, path: &Path) -> Result<()> {
        let folder = self.folder(parent(path)?)?;
        #[cfg(test)]
        at(Step::Create, path)?;
        folder.create(name(path)?)?;
        folder.sync()?;
        self.remember(path, folder.below(Path::new(name(path)?))?.id()?)?;
        self.folder(path)?;
        Ok(())
    }

    pub(crate) fn new_file(&self, path: &Path) -> Result<File> {
        let folder = self.folder(parent(path)?)?;
        #[cfg(test)]
        at(Step::Create, path)?;
        let access = if self.shares_new_files {
            Access::NewShared
        } else {
            Access::New
        };
        let file = folder.open(name(path)?, access)?;
        if self.entry(path)? != Some(Entry::read(&file)?) {
            return Err(Error::Changed);
        }
        Ok(file)
    }

    fn read_file(&self, path: &Path, entry: Entry) -> Result<File> {
        if entry.directory {
            return Err(Error::Unsafe);
        }
        let folder = self.folder(parent(path)?)?;
        #[cfg(test)]
        at(Step::Read, path)?;
        let file = folder.open(name(path)?, Access::Read)?;
        if Entry::read(&file)? != entry || self.entry(path)? != Some(entry) {
            return Err(Error::Changed);
        }
        Ok(file)
    }

    pub(super) fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        self.move_entry(from, to, Move::Directory)
    }

    pub(super) fn rename_file(&self, from: &Path, to: &Path) -> Result<()> {
        self.move_entry(from, to, Move::File)
    }

    pub(super) fn replace_file(&self, from: &Path, to: &Path) -> Result<()> {
        self.file(to)?;
        self.move_entry(from, to, Move::ReplaceFile)
    }

    /// Gives the file `from` the free name `to` in its own folder, in one step that never replaces
    /// what another program put there meanwhile: that is an `AlreadyExists`. On a Linux file system
    /// without such a rename `from` keeps its name beside the new one, until [`Self::drop_name`].
    /// `false` says that no such step can be taken, and nothing changed.
    pub(super) fn publish(&self, from: &Path, to: &Path) -> Result<bool> {
        if !self.file(from)? {
            return Err(Error::Changed);
        }
        if parent(from)? != parent(to)? {
            return Err(Error::Unsafe);
        }
        let folder = self.move_folder(parent(to)?)?;
        #[cfg(test)]
        at(Step::BeforeRename, to)?;
        if !folder.publish(name(from)?, name(to)?)? {
            return Ok(false);
        }
        #[cfg(test)]
        at(Step::Renamed, to)?;
        // The file is whole and has its name by now. A folder that cannot be flushed, as on some
        // network drives, is no reason to call that a failure. Nor is another file number under
        // the new name: sshfs gives a second name one of its own.
        drop(folder.sync());
        Ok(true)
    }

    /// As [`Self::publish`], over the file that has the name `to`.
    pub(super) fn publish_over(&self, from: &Path, to: &Path) -> Result<()> {
        if !self.file(from)? || !self.file(to)? {
            return Err(Error::Changed);
        }
        let folder = self.move_folder(parent(to)?)?;
        #[cfg(test)]
        at(Step::BeforeRename, to)?;
        folder.rename(name(from)?, &folder, name(to)?, true)?;
        #[cfg(test)]
        at(Step::Renamed, to)?;
        drop(folder.sync());
        Ok(())
    }

    /// Copies the file `from` to the free name `to`. A name another program took is an
    /// `AlreadyExists`, and a failure takes the copy it began away again.
    pub(super) fn copy_new(&self, from: &Path, to: &Path) -> Result<()> {
        let copy = self.new_file(to)?;
        let ours = Entry::read(&copy)?.id;
        let filled = self.fill(copy, from, to);
        if filled.is_err() && matches!(self.entry(to), Ok(Some(now)) if now.id == ours) {
            drop(self.unlink(to, false));
        }
        filled
    }

    /// Writes the bytes of the file `from` into the new file `copy` at `to` and reads them back.
    fn fill(&self, mut copy: File, from: &Path, to: &Path) -> Result<()> {
        #[cfg(test)]
        at(Step::Copying, to)?;
        io::copy(&mut self.open_read(from)?.0, &mut copy)?;
        copy.sync_all()?;
        // Windows refuses to open for reading what is still open for writing.
        drop(copy);
        if self.stamp(to)? != self.stamp(from)? {
            return Err(Error::Integrity);
        }
        Ok(())
    }

    /// Takes the name `path` away from a file, which stays where it has a second one.
    pub(super) fn drop_name(&self, path: &Path) -> Result<()> {
        let folder = self.folder(parent(path)?)?;
        match folder.lock_entry(name(path)?) {
            Ok(entry) if entry.directory => return Err(Error::Unsafe),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => return Err(Error::Unsafe),
            Err(error) => return Err(error.into()),
        }
        #[cfg(test)]
        at(Step::Unlink, path)?;
        folder.unlink(name(path)?, false)?;
        #[cfg(test)]
        at(Step::Removed, path)?;
        folder.sync()?;
        Ok(())
    }

    /// Takes away the other names the file at `path` has in its folder, as far as `is_ours` knows
    /// them. `path` itself stays, and the file with it.
    pub(super) fn drop_other_names(
        &self,
        path: &Path,
        is_ours: impl Fn(&OsStr) -> bool,
    ) -> Result<()> {
        let folder = self.folder(parent(path)?)?;
        let kept = name(path)?;
        let file = folder.lock_entry(kept)?;
        for other in folder.names()? {
            // Windows finds a file by its name in any case.
            if is_ours(&other)
                && !other.eq_ignore_ascii_case(kept)
                && folder.lock_entry(&other).is_ok_and(|entry| entry == file)
            {
                self.drop_name(&path.with_file_name(other))?;
            }
        }
        Ok(())
    }

    /// The file at `path` as it is now, or `None` where there is nothing.
    pub(super) fn file_seen(&self, path: &Path) -> Result<Option<FileSeen>> {
        if !self.file(path)? {
            return Ok(None);
        }
        let folder = self.folder(parent(path)?)?;
        let file = folder.probe(name(path)?)?;
        let entry = Entry::read(&file)?;
        let metadata = file.metadata()?;
        // A rename keeps the time of the last write: only this one tells when a file came here.
        #[cfg(unix)]
        let changed = u64::try_from(metadata.ctime())
            .ok()
            .zip(u32::try_from(metadata.ctime_nsec()).ok())
            .and_then(|(seconds, nanos)| UNIX_EPOCH.checked_add(Duration::new(seconds, nanos)))
            .ok_or(Error::Integrity)?;
        #[cfg(unix)]
        let tells_arrival = folder.tells_arrivals();
        #[cfg(windows)]
        let (changed, tells_arrival) = match crate::windows::change_time(file.as_handle())? {
            Some(changed) => (changed, true),
            None => (metadata.modified()?.max(metadata.created()?), false),
        };
        Ok(Some(FileSeen {
            id: entry.id,
            bytes: entry.bytes,
            changed,
            tells_arrival,
        }))
    }

    fn move_entry(&self, from: &Path, to: &Path, kind: Move) -> Result<()> {
        let entry = self.entry(from)?.ok_or(Error::Changed)?;
        if entry.directory != matches!(kind, Move::Directory) {
            return Err(Error::Unsafe);
        }
        let replace = matches!(kind, Move::ReplaceFile);
        let target_parent = parent(to)?;
        let target = self.move_folder(target_parent)?;
        let source = self.move_source(parent(from)?, target_parent)?;
        #[cfg(test)]
        at(Step::BeforeRename, to)?;
        source.rename(name(from)?, &target, name(to)?, replace)?;
        self.forget(from);
        if entry.directory {
            self.remember(to, entry.id)?;
        }
        #[cfg(test)]
        at(Step::Renamed, to)?;
        target.sync()?;
        source.sync()?;
        if self.entry(to)?.is_none_or(|now| now.id != entry.id) {
            return Err(Error::Changed);
        }
        Ok(())
    }

    pub(super) fn remove_file(&self, path: &Path) -> Result<()> {
        if self.file(path)? {
            self.unlink(path, false)?;
        }
        Ok(())
    }

    /// Flushes the names in a folder this disk holds.
    pub(super) fn sync_folder(&self, path: &Path) -> Result<()> {
        self.folder(path)?.sync().map_err(Error::File)
    }

    fn unlink(&self, path: &Path, directory: bool) -> Result<()> {
        let folder = self.folder(parent(path)?)?;
        if self
            .entry(path)?
            .is_none_or(|entry| entry.directory != directory)
        {
            return Err(Error::Changed);
        }
        #[cfg(test)]
        at(Step::Unlink, path)?;
        folder.unlink(name(path)?, directory)?;
        if directory {
            self.forget(path);
        }
        #[cfg(test)]
        at(Step::Removed, path)?;
        folder.sync()?;
        self.folder(parent(path)?)?;
        Ok(())
    }

    pub(super) fn remove_empty(&self, path: &Path) -> Result<()> {
        self.unlink(path, true)
    }

    pub(crate) fn remove(&self, path: &Path) -> Result<()> {
        if self.directory(path)? {
            let tree = Tree::read(self, path)?;
            for (relative, stamp) in tree.0.into_iter().rev() {
                self.unlink(&path.join(relative), stamp.is_none())?;
            }
            self.remove_empty(path)?;
        }
        Ok(())
    }

    /// Whether everything in `tree` below `path` can be removed: each folder's own rights on
    /// Linux, and on Windows an open of each entry that asks for deletion. The caller's move of
    /// the folder itself is checked by its rename, which refuses while another program holds it.
    pub(super) fn removable(&self, path: &Path, tree: &Tree) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.folder(path)?.takes_removal()?;
            for (relative, stamp) in &tree.0 {
                if stamp.is_none() {
                    self.folder(&path.join(relative))?.takes_removal()?;
                }
            }
        }
        #[cfg(windows)]
        {
            self.can_delete(path)?;
            for relative in tree.0.keys() {
                self.can_delete(&path.join(relative))?;
            }
        }
        Ok(())
    }

    /// On Windows an entry can be removed when an open that asks for deletion succeeds and it is
    /// not read-only: it answers while another program holds it or its rights refuse.
    #[cfg(windows)]
    fn can_delete(&self, at: &Path) -> Result<()> {
        let expected = self.entry(at)?.ok_or(Error::Changed)?;
        let file = windows::delete_handle(at)?;
        let seen = Entry::read(&file)?;
        if seen.id != expected.id || seen.directory != expected.directory {
            return Err(Error::Changed);
        }
        Ok(())
    }

    /// The one way a folder with files in it goes: `tree` records what the folder `path` held, and
    /// a file goes only while its bytes are still the recorded ones and `spare` lets it go. What a
    /// stop left of the folder goes on by the same record. `false` says that something stayed: a
    /// file that came in or changed, which stops the removal before its first file when it is
    /// there by then. The folder's own record goes last, so a stop leaves one that can still be
    /// told by it.
    pub(super) fn remove_tree(
        &self,
        path: &Path,
        tree: &Tree,
        spare: impl Fn(&Path, &Stamp) -> bool,
    ) -> Result<bool> {
        if !self.directory(path)? {
            return Ok(true);
        }
        let Some(left) = tree.left_at(self, path)? else {
            return Ok(false);
        };
        let (records, entries): (Vec<_>, Vec<_>) =
            left.0.iter().rev().partition(|(relative, _)| {
                RECORDS
                    .iter()
                    .any(|record| relative.as_path() == Path::new(record))
            });
        for (relative, stamp) in entries.into_iter().chain(records) {
            let target = path.join(relative);
            if let Some(stamp) = stamp {
                if self.stamp(&target)? != *stamp || !spare(relative, stamp) {
                    return Ok(false);
                }
                self.unlink(&target, false)?;
            } else {
                match self.unlink(&target, true) {
                    Err(Error::File(error)) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                        return Ok(false);
                    }
                    other => other?,
                }
            }
        }
        match self.remove_empty(path) {
            Err(Error::File(error)) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                Ok(false)
            }
            other => other.map(|()| true),
        }
    }

    pub(super) fn record<T: Serialize>(&self, path: &Path, value: &T) -> Result<Sha256> {
        let bytes = serde_json::to_vec(value).map_err(|_| Error::Integrity)?;
        if bytes.len() as u64 > MAX_RECORD {
            return Err(Error::Integrity);
        }
        let mut file = self.new_file(path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        if self.read(path)? != bytes {
            return Err(Error::Integrity);
        }
        self.folder(parent(path)?)?.sync()?;
        Ok(hash(&bytes))
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        self.read_bytes(path, MAX_RECORD)
    }

    /// Opens a regular file for reading and gives its size, refusing a link or another name.
    pub(super) fn open_read(&self, path: &Path) -> Result<(File, u64)> {
        let entry = self.entry(path)?.ok_or(Error::Integrity)?;
        if entry.directory {
            return Err(Error::Unsafe);
        }
        let file = self.read_file(path, entry)?;
        Ok((file, entry.bytes))
    }

    /// The size and hash of the file at `path` as it is now.
    pub(super) fn stamp(&self, path: &Path) -> Result<Stamp> {
        let entry = self.entry(path)?.ok_or(Error::Changed)?;
        stamp_of(&mut self.read_file(path, entry)?, path, entry, None)
    }

    /// `error` as a read of the tree at `root` failed with it. In saves that a game plays, files that
    /// went, no longer match or are held come from another program that is changing them.
    fn judged(&self, root: &Path, error: Error) -> Error {
        let changing = match &error {
            // Windows answers 32 for a file that is not shared, and 33 for a locked part of one.
            Error::File(error) => {
                error.kind() == io::ErrorKind::NotFound
                    || cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
            }
            error => matches!(error, Error::Integrity),
        };
        if changing && Set::is_played(&self.path, root) {
            Error::Changed
        } else {
            error
        }
    }

    /// Why the tree at `root` is refused when it is not the one it has to be.
    pub(super) fn mismatch(&self, root: &Path) -> Error {
        self.judged(root, Error::Integrity)
    }

    /// Whether `path` is a folder or a file, and its size; a link or special entry is unsafe.
    pub(super) fn stat(&self, path: &Path) -> Result<Option<(bool, u64)>> {
        Ok(self
            .entry(path)?
            .map(|entry| (entry.directory, entry.bytes)))
    }

    /// Reads a whole record-like file up to `limit` bytes.
    pub(super) fn read_bytes(&self, path: &Path, limit: u64) -> Result<Vec<u8>> {
        let entry = self.entry(path)?.ok_or(Error::Integrity)?;
        let mut bytes = Vec::new();
        self.read_file(path, entry)?
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit || bytes.len() as u64 != entry.bytes {
            return Err(Error::Integrity);
        }
        Ok(bytes)
    }

    pub(super) fn load<T: DeserializeOwned>(&self, path: &Path) -> Result<(T, Sha256)> {
        let (value, hash, _length) = self.load_stamped(path)?;
        Ok((value, hash))
    }

    /// As [`Self::load`], with the record's length beside its hash.
    pub(super) fn load_stamped<T: DeserializeOwned>(
        &self,
        path: &Path,
    ) -> Result<(T, Sha256, u64)> {
        let bytes = self.read(path)?;
        let length = bytes.len() as u64;
        let value = serde_json::from_slice(&bytes).map_err(|_| Error::Integrity)?;
        Ok((value, hash(&bytes), length))
    }
}

pub(super) fn parent(path: &Path) -> Result<&Path> {
    path.parent().ok_or(Error::Unsafe)
}

fn name(path: &Path) -> Result<&OsStr> {
    path.file_name().ok_or(Error::Unsafe)
}

/// The path of the entry `part` of the folder `path`, for a name that reads back as it is.
fn child(path: &Path, part: &OsStr) -> Result<PathBuf> {
    if Path::new(part).file_name() != Some(part) {
        return Err(Error::Unsafe);
    }
    #[cfg(windows)]
    if part
        .to_str()
        .is_none_or(|name| name.ends_with([' ', '.']) || name.contains(':'))
    {
        return Err(Error::Unsafe);
    }
    Ok(path.join(part))
}

/// Whether this is a folder or a file, and no link or special file.
fn is_plain(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    if metadata.file_attributes() & 0x400 != 0 {
        return false;
    }
    metadata.is_dir() || metadata.is_file()
}

pub(crate) fn root_id(data: &Path) -> io::Result<Identity> {
    Folder::root(data)?.id()
}

pub(crate) fn lock_file(path: &Path, create: bool) -> io::Result<File> {
    let folder = Folder::root(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    open_lock(&folder, path, create)
}

fn open_lock(folder: &Folder, path: &Path, create: bool) -> io::Result<File> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let previous = match folder.lock_entry(name) {
        Ok(entry) if entry.directory => return Err(io::ErrorKind::InvalidData.into()),
        Ok(entry) => Some(entry.id),
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let file = folder.open(name, if create { Access::Lock } else { Access::Probe })?;
    let entry = Entry::lock(&file)?;
    if entry.directory
        || previous.is_some_and(|before| before != entry.id)
        || folder.lock_entry(name)?.id != entry.id
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

pub(crate) fn lock_matches(path: &Path, file: &File) -> io::Result<bool> {
    let folder = Folder::root(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    Ok(folder.lock_entry(name)?.id == identity(file)?)
}

/// Whether the lock file at `path` is there.
pub(crate) fn file_or_missing(path: &Path) -> io::Result<bool> {
    let folder = Folder::root(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    match folder.lock_entry(name) {
        Ok(entry) if entry.directory => Err(io::ErrorKind::InvalidData.into()),
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) fn prepare_folder(data: &Path, path: &Path) -> io::Result<()> {
    Disk::open(data)?.ensure(path).map_err(|error| match error {
        Error::File(source) => source,
        other => io::Error::other(other),
    })
}

pub(crate) fn require_folder(data: &Path, path: &Path) -> io::Result<()> {
    Disk::open(data)?
        .folder(path)
        .map(drop)
        .map_err(io::Error::other)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Tree(pub(super) BTreeMap<PathBuf, Option<Stamp>>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stamp {
    pub(super) bytes: u64,
    pub(super) sha256: Sha256,
}

impl Tree {
    pub(super) fn read(disk: &Disk, root: &Path) -> Result<Self> {
        Self::walk(disk, root, None)
    }

    pub(super) fn copy(disk: &Disk, source: &Path, target: &Path) -> Result<Self> {
        disk.create(target)?;
        let original = Self::walk(disk, source, Some(target))?;
        original.verify(disk, target)?;
        original.verify(disk, source)?;
        Ok(original)
    }

    pub(super) fn verify(&self, disk: &Disk, path: &Path) -> Result<()> {
        if Self::read(disk, path)? != *self {
            return Err(disk.mismatch(path));
        }
        Ok(())
    }

    /// What is left of this tree at `path`, or `None` when an entry there is not one of its own.
    pub(super) fn left_at(&self, disk: &Disk, path: &Path) -> Result<Option<Self>> {
        let left = Self::read(disk, path)?;
        Ok(left.within(self).then_some(left))
    }

    /// Whether `other` holds every entry of this tree, each file with these very bytes.
    pub(super) fn within(&self, other: &Self) -> bool {
        self.0
            .iter()
            .all(|(name, stamp)| other.0.get(name) == Some(stamp))
    }

    pub(super) fn size(&self) -> Result<u64> {
        self.0.values().flatten().try_fold(0_u64, |sum, stamp| {
            sum.checked_add(stamp.bytes).ok_or(Error::Integrity)
        })
    }

    /// The SHA-256 of this tree as a record writes it: the receipt a delete of a set that has no
    /// record of its own takes.
    pub(super) fn digest(&self) -> Result<Sha256> {
        let bytes = serde_json::to_vec(self).map_err(|_| Error::Integrity)?;
        Ok(hash(&bytes))
    }

    /// The tree of a folder that holds this tree below `folder` and the file `name` of `bytes` and
    /// `sha256` at its root, as a backup folder holds `files/` and `record.json`: what a removal
    /// of that folder goes by.
    pub(super) fn in_folder(&self, folder: &str, name: &str, bytes: u64, sha256: Sha256) -> Self {
        let mut tree = Self::default();
        tree.0.insert(PathBuf::from(folder), None);
        for (relative, stamp) in &self.0 {
            tree.0
                .insert(Path::new(folder).join(relative), stamp.clone());
        }
        tree.0
            .insert(PathBuf::from(name), Some(Stamp { bytes, sha256 }));
        tree
    }

    pub(super) fn progress(&self) -> bool {
        self.0.iter().any(|(name, file)| {
            name.starts_with("saves") && name != Path::new("saves") && file.is_some()
        })
    }

    /// Whether a story slot is kept in `saves`: a slot folder `SARCnnnn~…` with a `v<N>` folder
    /// below the player and title folders. The game's own `Player~…` and
    /// `SettingsProfileSettings~…` containers alone are no progress.
    pub(super) fn has_story_slot(&self) -> bool {
        self.0.keys().any(|path| {
            let parts: Vec<&str> = path.iter().filter_map(|part| part.to_str()).collect();
            parts.len() >= 5
                && parts[0] == "saves"
                && parts[1] == xbox::USER_FOLDER
                && parts[2].eq_ignore_ascii_case(xbox::SCID)
                && xbox::slot_folder(parts[3]).is_some()
                && xbox::version_number(parts[4]).is_some()
        })
    }

    fn walk(disk: &Disk, root: &Path, copy: Option<&Path>) -> Result<Self> {
        // What the copy's own files refuse is told as it is.
        let judged = |error| disk.judged(root, error);
        if !disk.directory(root).map_err(judged)? {
            return Err(disk.mismatch(root));
        }
        let (most, deepest) = if copy.is_some() {
            (MAX_ENTRIES, MAX_DEPTH)
        } else {
            (WORK_ENTRIES, WORK_DEPTH)
        };
        let mut entries = BTreeMap::new();
        let mut todo = vec![root.to_owned()];
        while let Some(folder) = todo.pop() {
            for source in disk.children(&folder).map_err(judged)? {
                let relative = source.strip_prefix(root).map_err(|_| Error::Unsafe)?;
                if entries.len() >= most
                    || relative.components().count() > deepest
                    || relative.to_str().is_none()
                {
                    return Err(Error::Unsafe);
                }
                let entry = disk.entry(&source).map_err(judged)?.ok_or(Error::Changed)?;
                let target = copy.map(|path| path.join(relative));
                let stamp = if entry.directory {
                    if let Some(path) = target {
                        disk.create(&path)?;
                    }
                    todo.push(source.clone());
                    None
                } else {
                    let mut file = disk.read_file(&source, entry).map_err(judged)?;
                    let mut output = target
                        .as_deref()
                        .map(|path| disk.new_file(path))
                        .transpose()?;
                    let stamp =
                        stamp_of(&mut file, &source, entry, output.as_mut()).map_err(judged)?;
                    if let Some(out) = output {
                        out.sync_all()?;
                    }
                    Some(stamp)
                };
                if entries.insert(relative.to_owned(), stamp).is_some() {
                    return Err(Error::Integrity);
                }
            }
            if let Some(target) = copy {
                let relative = folder.strip_prefix(root).map_err(|_| Error::Unsafe)?;
                disk.folder(&target.join(relative))?.sync()?;
            }
        }
        Ok(Self(entries))
    }
}

#[cfg(windows)]
fn read_piece(file: &mut File, path: &Path, at: u64, buffer: &mut [u8]) -> io::Result<usize> {
    while_in_use(path, || {
        io::Seek::seek(file, io::SeekFrom::Start(at))?;
        file.read(buffer)
    })
}

#[cfg(not(windows))]
fn read_piece(file: &mut File, _path: &Path, _at: u64, buffer: &mut [u8]) -> io::Result<usize> {
    file.read(buffer)
}

/// Reads `file` to its end, into `output` where there is one, and refuses one that is no longer
/// what `entry` says.
fn stamp_of(
    file: &mut File,
    path: &Path,
    entry: Entry,
    mut output: Option<&mut File>,
) -> Result<Stamp> {
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut buffer = [0; 16 * 1024];
    let mut bytes = 0_u64;
    loop {
        let count = read_piece(file, path, bytes, &mut buffer)?;
        if count == 0 {
            break;
        }
        let piece = &buffer[..count];
        bytes = bytes.checked_add(count as u64).ok_or(Error::Integrity)?;
        hash.update(piece);
        if let Some(out) = &mut output {
            out.write_all(piece)?;
        }
    }
    if bytes != entry.bytes || Entry::read(file)? != entry {
        return Err(Error::Integrity);
    }
    Ok(Stamp {
        bytes,
        sha256: sha(hash.finish()),
    })
}

fn sha(value: digest::Digest) -> Sha256 {
    let mut bytes = [0; 32];
    bytes.copy_from_slice(value.as_ref());
    bytes.into()
}

fn hash(bytes: &[u8]) -> Sha256 {
    sha(digest::digest(&digest::SHA256, bytes))
}
