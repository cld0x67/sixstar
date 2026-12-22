//! Only the game lock holder repairs a switch. An index reader can still find the old
//! generation between renames without writing to a data folder that has not been claimed.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, Mode, RenameFlags, linkat, mkdirat, renameat, renameat_with, unlinkat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use tempfile::{NamedTempFile, TempDir};

use super::files::open_own;
use super::{Error, GameLock, Tools, directory, same_origin};

#[cfg(test)]
pub(in crate::engine) mod fault;

/// An inode number. A drive can get another device number at the next start of the computer, so
/// a record that held one would refuse to undo what a power cut left.
pub(super) type Identity = u64;

pub(in crate::engine) fn identity(file: &File) -> io::Result<Identity> {
    Ok(file.metadata()?.ino())
}

/// The identity of the object at `path`, or `Changed` when nothing stands there.
pub(in crate::engine) fn path_identity(path: &Path) -> Result<Identity, Error> {
    occupant(path)?.ok_or(Error::Changed)
}

fn occupant(path: &Path) -> Result<Option<Identity>, Error> {
    let meta = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    // Inode numbers repeat on another drive mounted here.
    let parent = path.parent().ok_or(Error::Path)?;
    if meta.is_dir() && meta.dev() != fs::symlink_metadata(parent)?.dev() {
        return Err(Error::Changed);
    }
    Ok(Some(meta.ino()))
}

/// `mkdir` sets the sticky bit in the step that makes the folder, so no kill can leave a reserved
/// name without its mark. A folder a person makes there has none.
const RESERVED: Mode = Mode::RWXU.union(Mode::SVTX);

fn is_reserved(path: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.is_dir()
        && meta.mode() & Mode::SVTX.bits() != 0
        && fs::read_dir(path)?.next().transpose()?.is_none())
}

fn leaf(path: &Path) -> Result<&str, Error> {
    path.file_name().and_then(|s| s.to_str()).ok_or(Error::Path)
}

pub(super) fn sibling(root: &Path, name: &str, prefix: &str) -> Result<PathBuf, Error> {
    let suffix = name.strip_prefix(prefix).ok_or(Error::Store)?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(Error::Store);
    }
    Ok(root.join(name))
}

/// Publish the complete intent before the first destructive operation. The name belongs to
/// this operation only if the exclusive link succeeded.
pub(super) fn record(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let root = path.parent().ok_or(Error::Path)?;
    let parent = directory(root)?;
    let mut file = NamedTempFile::new_in(root)?;
    let record = (identity(file.as_file())?, value);
    file.write_all(&serde_json::to_vec(&record).map_err(io::Error::from)?)?;
    file.as_file().sync_all()?;
    same_origin(root, &parent)?;
    same_origin(file.path(), file.as_file())?;
    linkat(
        &parent,
        leaf(file.path())?,
        &parent,
        leaf(path)?,
        AtFlags::empty(),
    )
    .map_err(io::Error::from)?;
    #[cfg(test)]
    fault::point(fault::Point::Noted)?;
    file.close()?;
    parent.sync_all()?;
    Ok(())
}

pub(super) fn recorded<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    let file = match open_own(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mut bytes = Vec::new();
    (&file).take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(Error::Store);
    }
    let (id, record): (Identity, T) = serde_json::from_slice(&bytes).map_err(|_| Error::Store)?;
    if id != identity(&file)? || occupant(path)? != Some(id) {
        return Err(Error::Changed);
    }
    Ok(Some(record))
}

pub(super) fn forget<T>(path: &Path, value: &T) -> Result<(), Error>
where
    T: serde::de::DeserializeOwned + Eq,
{
    let parent = directory(path.parent().ok_or(Error::Path)?)?;
    if recorded::<T>(path)?.as_ref() != Some(value) {
        return Err(Error::Changed);
    }
    unlinkat(&parent, leaf(path)?, AtFlags::empty()).map_err(io::Error::from)?;
    parent.sync_all()?;
    Ok(())
}

/// Drops the note of a cut-off switch once neither of the folders it names is left, as the next one
/// made there would be refused for it. Any other file stays.
pub(in crate::engine) fn forget_if_gone(marker: &Path) -> Result<(), Error> {
    let Ok(Some(pending)) = recorded::<Pending>(marker) else {
        return Ok(());
    };
    let root = marker.parent().ok_or(Error::Path)?;
    let path = root.join(&pending.name);
    if note(&path)? == marker
        && occupant(&path)?.is_none()
        && occupant(&sibling(root, &pending.saved, ".prior-")?)?.is_none()
    {
        forget(marker, &pending)?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Pending {
    parent: Identity,
    lock: Identity,
    name: String,
    before: Option<Identity>,
    after: Identity,
    saved: String,
}

fn note(path: &Path) -> Result<PathBuf, Error> {
    Ok(path.with_file_name(format!(".{}.pending", leaf(path)?)))
}

impl Pending {
    fn selected(&self, path: &Path) -> Result<Option<PathBuf>, Error> {
        let root = path.parent().ok_or(Error::Path)?;
        if self.name != leaf(path)? || self.parent != identity(&directory(root)?)? {
            return Err(Error::Changed);
        }
        let saved = sibling(root, &self.saved, ".prior-")?;
        let now = occupant(path)?;
        if now == Some(self.after) || now == self.before && now.is_some() {
            return Ok(Some(path.to_owned()));
        }
        if now.is_some() && !is_reserved(path)? {
            return Err(Error::Changed);
        }
        if self.before.is_some() && occupant(&saved)? != self.before {
            return Err(Error::Changed);
        }
        Ok(self.before.map(|_| saved))
    }
}

pub(super) fn selected(path: &Path) -> Result<Option<PathBuf>, Error> {
    if let Some(pending) = recorded::<Pending>(&note(path)?)? {
        return pending.selected(path);
    }
    match directory(path) {
        Ok(_) => Ok(Some(path.to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The comparison is against the occupant seen *before* preparing the replacement, not
/// whatever happens to be at that address when the transfer finishes.
pub(in crate::engine) struct Slot<'a> {
    tools: &'a Tools,
    lock: &'a GameLock,
    parent: File,
    path: PathBuf,
    before: Option<Identity>,
}

impl<'a> Slot<'a> {
    pub(in crate::engine) fn open(
        tools: &'a Tools,
        lock: &'a GameLock,
        path: &Path,
    ) -> Result<Self, Error> {
        let parent = directory(path.parent().ok_or(Error::Path)?)?;
        let mut slot = Self {
            tools,
            lock,
            parent,
            path: path.to_owned(),
            before: occupant(path)?,
        };
        slot.check()?;
        let marker = note(path)?;
        if let Some(pending) = recorded::<Pending>(&marker)? {
            if pending.lock != lock.identity()?.1 {
                return Err(Error::Changed);
            }
            let selected = pending.selected(path)?;
            if selected.as_deref() != Some(path) {
                slot.check()?;
                if slot.exists() {
                    // The reserved folder. This call takes no folder that holds anything.
                    unlinkat(&slot.parent, leaf(path)?, AtFlags::REMOVEDIR)
                        .map_err(io::Error::from)?;
                    slot.before = None;
                    slot.parent.sync_all()?;
                }
                if let Some(saved) = selected {
                    slot.insert(&saved, pending.before.ok_or(Error::Store)?)?;
                    slot.before = pending.before;
                    slot.parent.sync_all()?;
                    #[cfg(test)]
                    fault::point(fault::Point::Recovered)?;
                }
            }
            slot.check()?;
            slot.parent.sync_all()?;
            forget(&marker, &pending)?;
        }
        Ok(slot)
    }

    pub(in crate::engine) fn exists(&self) -> bool {
        self.before.is_some()
    }

    pub(super) fn has(&self, id: Identity) -> bool {
        self.before == Some(id)
    }

    pub(super) fn matches(&self, file: Option<&File>) -> Result<bool, Error> {
        Ok(self.before == file.map(identity).transpose()?)
    }

    pub(in crate::engine) fn check(&self) -> Result<(), Error> {
        self.guard()?;
        if occupant(&self.path)? != self.before {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn guard(&self) -> Result<(), Error> {
        self.lock
            .check_location(self.tools.data())
            .map_err(Error::GameState)?;
        self.tools.check()?;
        same_origin(self.path.parent().ok_or(Error::Path)?, &self.parent)
    }

    /// Switches in the folder at `next`, which must still have the identity `expected` its caller
    /// checked, and returns the displaced object at its new name. No caller can discard it before
    /// both the switch and the parent directory are durable.
    pub(in crate::engine) fn switch(
        &self,
        next: &Path,
        expected: Identity,
    ) -> Result<Option<PathBuf>, Error> {
        if next.parent() != self.path.parent() || next == self.path {
            return Err(Error::Path);
        }
        #[cfg(test)]
        fault::replace(fault::Replace::BeforeCheck, next);
        if occupant(next)? != Some(expected) {
            return Err(Error::Changed);
        }
        let after = expected;
        let flags = if self.exists() {
            RenameFlags::EXCHANGE
        } else {
            RenameFlags::NOREPLACE
        };
        self.parent.sync_all()?;
        #[cfg(test)]
        fault::before(&self.path);
        self.check()?;
        #[cfg(test)]
        fault::replace(fault::Replace::BeforeRename, next);
        let previous = if flagged(
            &self.parent,
            leaf(next)?,
            &self.parent,
            leaf(&self.path)?,
            flags,
        )? {
            self.before.map(|_| next.to_owned())
        } else {
            return self.fallback(next, after);
        };
        if let Err(error) = self.confirm(after, previous.as_deref()) {
            if self.before.is_some() {
                let moved = occupant(&self.path).ok().flatten() != Some(after)
                    && occupant(next).ok().flatten() == self.before;
                if moved {
                    let _ = renameat_with(
                        &self.parent,
                        leaf(next)?,
                        &self.parent,
                        leaf(&self.path)?,
                        RenameFlags::EXCHANGE,
                    );
                    drop(self.parent.sync_all());
                }
            } else if occupant(&self.path).ok().flatten() != Some(after) {
                let _ = renameat_with(
                    &self.parent,
                    leaf(&self.path)?,
                    &self.parent,
                    leaf(next)?,
                    RenameFlags::NOREPLACE,
                );
                drop(self.parent.sync_all());
            }
            return Err(error);
        }
        Ok(previous)
    }

    fn confirm(&self, after: Identity, previous: Option<&Path>) -> Result<(), Error> {
        self.guard()?;
        if occupant(&self.path)? != Some(after)
            || previous.map(occupant).transpose()?.flatten() != self.before
        {
            return Err(Error::Changed);
        }
        self.parent.sync_all()?;
        Ok(())
    }

    fn fallback(&self, next: &Path, after: Identity) -> Result<Option<PathBuf>, Error> {
        let root = self.path.parent().ok_or(Error::Path)?;
        let marker = note(&self.path)?;
        self.check()?;
        let link = self.exists() && fs::symlink_metadata(&self.path)?.is_symlink();
        let (reservation, saved) = if link {
            tempfile::Builder::new()
                .prefix(".prior-")
                .tempfile_in(root)?
                .keep()
                .map_err(|error| error.error)?
        } else {
            let saved = TempDir::with_prefix_in(".prior-", root)?.keep();
            (directory(&saved)?, saved)
        };
        let pending = Pending {
            parent: identity(&self.parent)?,
            lock: self.lock.identity()?.1,
            name: leaf(&self.path)?.to_owned(),
            before: self.before,
            after,
            saved: leaf(&saved)?.to_owned(),
        };
        record(&marker, &pending)?;
        #[cfg(test)]
        fault::point(fault::Point::Pending)?;
        self.check()?;
        same_origin(&saved, &reservation)?;
        if self.exists() {
            renameat(&self.parent, leaf(&self.path)?, &self.parent, leaf(&saved)?)
                .map_err(io::Error::from)?;
            self.parent.sync_all()?;
            #[cfg(test)]
            fault::point(fault::Point::Detached)?;
            if occupant(&saved)? != self.before {
                return Err(Error::Changed);
            }
        } else {
            unlinkat(&self.parent, leaf(&saved)?, AtFlags::REMOVEDIR).map_err(io::Error::from)?;
        }
        self.guard()?;
        self.insert(next, after)?;
        #[cfg(test)]
        fault::point(fault::Point::Linked)?;
        let previous = self.before.map(|_| saved);
        self.confirm(after, previous.as_deref())?;
        #[cfg(test)]
        fault::point(fault::Point::Committed)?;
        forget(&marker, &pending)?;
        Ok(previous)
    }

    /// Takes the vacant name, and fails when anything has it by then.
    fn insert(&self, next: &Path, expected: Identity) -> Result<(), Error> {
        let name = leaf(&self.path)?;
        let source = leaf(next)?;
        if occupant(next)? != Some(expected) {
            return Err(Error::Changed);
        }
        // A drive can lack the exchange alone, and this one step then leaves nothing to undo.
        let flags = RenameFlags::NOREPLACE;
        if !flagged(&self.parent, source, &self.parent, name, flags)? {
            self.insert_plainly(next, expected)?;
        }
        if occupant(&self.path)? != Some(expected) {
            if self.before.is_none() {
                let _ = renameat_with(
                    &self.parent,
                    name,
                    &self.parent,
                    source,
                    RenameFlags::NOREPLACE,
                );
                drop(self.parent.sync_all());
            }
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn insert_plainly(&self, next: &Path, expected: Identity) -> Result<(), Error> {
        let name = leaf(&self.path)?;
        let source = leaf(next)?;
        if fs::symlink_metadata(next)?.is_symlink() {
            linkat(&self.parent, source, &self.parent, name, AtFlags::empty())
                .map_err(io::Error::from)?;
            unlinkat(&self.parent, source, AtFlags::empty()).map_err(io::Error::from)?;
            return Ok(());
        }
        // A plain rename can replace an unrelated empty directory. Reserve the name
        // exclusively and rename only over our own empty directory, never over a link.
        mkdirat(&self.parent, name, RESERVED).map_err(io::Error::from)?;
        let reserved = directory(&self.path)?;
        #[cfg(test)]
        fault::point(fault::Point::Reserved)?;
        self.guard()?;
        same_origin(&self.path, &reserved)?;
        if occupant(next)? != Some(expected) {
            return Err(Error::Changed);
        }
        renameat(&self.parent, source, &self.parent, name).map_err(io::Error::from)?;
        Ok(())
    }
}

fn flagged(
    source: &File,
    from: &str,
    destination: &File,
    to: &str,
    flags: RenameFlags,
) -> io::Result<bool> {
    let rename = || renameat_with(source, from, destination, to, flags);
    #[cfg(test)]
    let rename = || {
        fault::attempt(flags)?;
        rename()
    };
    match rename() {
        Ok(()) => Ok(true),
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(in crate::engine) fn plain(
    work: &File,
    download: &Path,
    destination: &File,
    name: &str,
) -> Result<(), Error> {
    let from = leaf(download)?;
    if !flagged(work, from, destination, name, RenameFlags::NOREPLACE)? {
        #[cfg(test)]
        fault::plain();
        linkat(work, from, destination, name, AtFlags::empty()).map_err(io::Error::from)?;
        unlinkat(work, from, AtFlags::empty()).map_err(io::Error::from)?;
    }
    Ok(())
}
