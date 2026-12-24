//! `staging` cannot have touched the destination. `switch` may have moved it aside or installed
//! the replacement. Only the rename to `verified` commits; everything after it is repeatable.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(test)]
pub(super) mod tests;

use super::named::NamedMove;
use super::tree::{self, Tree};
use super::{Backup, Build, Error, Interrupted, Kind, Recovery, Result, Saves, Set, Sha256};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    set: Set,
    /// Number of missing components up to and including the title; zero means replacement.
    absent: usize,
    original: Option<Tree>,
    replacement: Tree,
    /// A stray journal must never remove a different directory, even with identical contents.
    /// These four are what [`tree::Disk::id`] gives.
    installed: u64,
    parent: u64,
    work: u64,
    previous: Option<u64>,
    chosen: Option<String>,
    safety: Option<String>,
    /// The named set a move took its saves from: removed once the new set is read back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    named: Option<NamedMove>,
}

/// What a replacement takes its files from.
#[derive(Clone, Copy)]
pub(super) enum Origin<'a> {
    /// A backup restored: it stays in the list, and its build names the safety copy.
    Backup(&'a Backup),
    /// A named set moved into a set: the named set goes once the new set is read back.
    Named {
        number: u32,
        digest: Sha256,
        build: &'a Build,
    },
    /// The first private set copied from the shared one: nothing was there to protect.
    Fresh,
}

impl Switch {
    fn destination(&self, data: &Path) -> Result<PathBuf> {
        let title = self.set.path(data);
        let destination = title
            .ancestors()
            .nth(self.absent.saturating_sub(1))
            .ok_or(Error::Recovery)?;
        let boundary = if self.set.private {
            super::base(data, self.set.title).join("sets")
        } else {
            data.join("game")
        };
        if !destination.starts_with(boundary)
            || self.original.is_some() != (self.absent == 0)
            || self.safety.is_some() != self.original.is_some()
            || self.chosen.is_some() && self.named.is_some()
            || self
                .set
                .build
                .as_deref()
                .is_some_and(|id| !super::valid_id(id))
        {
            return Err(Error::Recovery);
        }
        Ok(destination.to_owned())
    }

    fn target(&self, store: &Saves) -> Result<PathBuf> {
        let destination = self.destination(store.data.path())?;
        if self.set.title != store.id()
            || store.disk.id(tree::parent(&destination)?)? != self.parent
            || self.previous.is_some() != self.original.is_some()
        {
            return Err(Error::Recovery);
        }
        if let Some(id) = &self.chosen {
            let chosen = store.lookup(id)?;
            if chosen.private != self.set.private || chosen.build.id != self.set.build {
                return Err(Error::Recovery);
            }
        } else if let Some(named) = &self.named {
            if named.number == 0 || !self.replacement.progress() {
                return Err(Error::Recovery);
            }
        } else if !self.set.private || self.original.is_some() || !self.replacement.progress() {
            return Err(Error::Recovery);
        }
        Ok(destination)
    }

    fn verify_replacement(&self, store: &Saves) -> Result<()> {
        if let Some(id) = &self.chosen
            && store.lookup(id)?.verify(&store.disk)? != self.replacement
        {
            return Err(Error::Recovery);
        }
        Ok(())
    }

    fn validate(&self, store: &Saves, work: &Path, verified: bool) -> Result<()> {
        let disk = &store.disk;
        let destination = self.target(store)?;
        let new = work.join("new");
        let staged = disk.directory(&new)?;
        if disk.id(work)? != self.work
            || (staged && verified)
            || disk.id(if staged { &new } else { &destination })? != self.installed
        {
            return Err(Error::Recovery);
        }
        if let Some(id) = &self.safety {
            let staged = work.join("safety");
            let staged_copy = disk.directory(&staged)?;
            let backup = if staged_copy {
                store.read_backup(&staged)?
            } else if verified {
                store.lookup(id)?
            } else {
                return Err(Error::Recovery);
            };
            if backup.identity() != *id
                || backup.kind != Kind::Safety
                || backup.private != self.set.private
                || backup.build.id != self.set.build
            {
                return Err(Error::Recovery);
            }
            if verified {
                let protected = if staged_copy {
                    backup.verify_at(disk, &staged)?
                } else {
                    backup.verify(disk)?
                };
                if Some(&protected) != self.original.as_ref() {
                    return Err(Error::Recovery);
                }
            }
        }
        if let Some(previous) = self.previous {
            let old = work.join("old");
            if disk.directory(&old)? {
                if disk.id(&old)? != previous {
                    return Err(Error::Recovery);
                }
            } else if !staged || disk.id(&destination)? != previous {
                return Err(Error::Recovery);
            }
        }
        if verified {
            self.verify_replacement(store)?;
        }
        Ok(())
    }

    fn rollback(&self, store: &Saves, work: &Path, digest: Sha256) -> Result<()> {
        let data = store.data.path();
        let disk = &store.disk;
        let destination = self.destination(data)?;
        let old = work.join("old");
        let installed = disk.missing(&destination)?.is_none();
        let moved = disk.directory(&old)?;
        if self.original.is_some() {
            if !moved {
                if !installed || !disk.directory(&work.join("new"))? {
                    return Err(Error::Recovery);
                }
                return Ok(());
            }
        } else if moved {
            return Err(Error::Recovery);
        }
        let foreign = installed && disk.directory(&work.join("new"))?;
        if foreign {
            // Another program made this folder while none was in place. With no saves before the
            // restore it is all the person has there and stays.
            if self.original.is_none() {
                return Ok(());
            }
            store.set_aside_at(&destination, &format!("live-{digest}"))?;
        } else if installed {
            if disk.id(&destination)? != self.installed {
                return Err(Error::Recovery);
            }
            // A failed read-back can leave corrupt bytes. Only the installed suffix may move
            // back out; never discard unrelated entries in a formerly absent parent.
            let title = self.set.path(data);
            let mut parent = destination.clone();
            for part in title
                .strip_prefix(&destination)
                .map_err(|_| Error::Recovery)?
            {
                let children = disk.children(&parent)?;
                parent.push(part);
                if children.as_slice() != [parent.as_path()] || !disk.directory(&parent)? {
                    return Err(Error::Recovery);
                }
            }
            disk.rename(&destination, &work.join("new"))?;
        }
        if self.original.is_some() {
            disk.rename(&old, &destination)?;
        } else if disk.directory(&destination)? {
            return Err(Error::Recovery);
        }
        Ok(())
    }

    fn finish(&self, store: &Saves, work: &Path, digest: Sha256, verified: bool) -> Result<()> {
        let disk = &store.disk;
        let record = work.join("switch.json");
        store.read_switch(&record, digest)?;
        self.validate(store, work, verified)
            .map_err(|_| Error::Recovery)?;
        if verified {
            store.clear_retired()?;
            if let Some(safety) = &self.safety {
                store.publish_safety(&work.join("safety"), safety)?;
                store.read_switch(&record, digest)?;
                self.validate_decision(store, true)
                    .map_err(|_| Error::Recovery)?;
                store.rotate(&self.set, self.chosen.as_deref())?;
            }
        } else {
            self.rollback(store, work, digest)
                .map_err(|_| Error::Recovery)?;
        }
        // Move the original record, not a new copy: even a full drive must keep the decision
        // and its digest until the last directory is gone.
        let prefix = if verified { "restored" } else { "rolled-back" };
        let journal = work.with_file_name(format!("{prefix}-{digest}.json"));
        disk.rename_file(&record, &journal)?;
        self.clean(store, &journal, digest, verified)
    }

    fn validate_decision(&self, store: &Saves, verified: bool) -> Result<()> {
        let disk = &store.disk;
        let destination = self.target(store)?;
        if verified {
            if disk.id(&destination)? != self.installed {
                return Err(Error::Recovery);
            }
            self.verify_replacement(store)?;
            if let Some(id) = &self.safety {
                let safety = store.lookup(id)?;
                if safety.kind != Kind::Safety
                    || safety.private != self.set.private
                    || safety.build.id != self.set.build
                    || Some(&safety.verify(disk)?) != self.original.as_ref()
                {
                    return Err(Error::Recovery);
                }
            }
        } else if self.original.is_some() {
            if Some(disk.id(&destination)?) != self.previous {
                return Err(Error::Recovery);
            }
        } else if disk.directory(&destination)? && disk.id(&destination)? == self.installed {
            return Err(Error::Recovery);
        }
        Ok(())
    }

    fn clean(&self, store: &Saves, journal: &Path, digest: Sha256, verified: bool) -> Result<()> {
        let disk = &store.disk;
        let work = journal.with_file_name(if verified {
            format!("verified-{digest}")
        } else {
            format!("switch-{digest}")
        });
        let finished = journal.with_file_name("finished");
        let check = || {
            if disk.load::<Self>(journal)?.1 != digest {
                return Err(Error::Recovery);
            }
            self.validate_decision(store, verified)
        };
        check().map_err(|_| Error::Recovery)?;
        if verified && let Some(named) = &self.named {
            store.finish_move_named(named, &self.replacement)?;
        }
        if disk.directory(&work)? {
            if disk.id(&work)? != self.work || disk.directory(&finished)? {
                return Err(Error::Recovery);
            }
            disk.rename(&work, &finished)?;
        }
        if disk.directory(&finished)? {
            if disk.id(&finished)? != self.work {
                return Err(Error::Recovery);
            }
            let (child, expected) = if verified {
                (finished.join("old"), self.previous)
            } else {
                (finished.join("new"), Some(self.installed))
            };
            let safety = finished.join("safety");
            for path in disk.children(&finished)? {
                if path == child {
                    if Some(disk.id(&path)?) != expected {
                        return Err(Error::Recovery);
                    }
                } else if verified || path != safety || self.safety.is_none() {
                    return Err(Error::Recovery);
                }
            }
            check().map_err(|_| Error::Recovery)?;
            if verified {
                if let Some(original) = &self.original
                    && disk.directory(&child)?
                {
                    match original.verify(disk, &child) {
                        Ok(()) => match disk.remove_tree(&child, original) {
                            Ok(true) => {}
                            Ok(false) | Err(Error::Changed | Error::Integrity | Error::Unsafe) => {
                                store.set_aside_at(&child, &format!("old-{digest}"))?;
                            }
                            Err(error) => return Err(error),
                        },
                        Err(Error::Changed | Error::Integrity | Error::Unsafe | Error::File(_)) => {
                            store.set_aside_at(&child, &format!("old-{digest}"))?;
                        }
                        Err(error) => return Err(error),
                    }
                }
            } else {
                let title = self.set.path(store.data.path());
                let destination = self.destination(store.data.path())?;
                let leaf = title
                    .strip_prefix(&destination)
                    .map_err(|_| Error::Recovery)?
                    .iter()
                    .fold(child.clone(), |path, part| path.join(part));
                if disk.missing(&leaf)?.is_none() && self.replacement.verify(disk, &leaf).is_ok() {
                    match disk.remove_tree(&leaf, &self.replacement) {
                        Ok(_) | Err(Error::Changed | Error::Integrity | Error::Unsafe) => {}
                        Err(error) => return Err(error),
                    }
                }
                for folder in leaf.ancestors().take_while(|path| path.starts_with(&child)) {
                    if disk.missing(folder)?.is_none() && disk.children(folder)?.is_empty() {
                        disk.remove_empty(folder)?;
                    }
                }
                if disk.directory(&child)? {
                    store.set_aside_at(&child, &format!("new-{digest}"))?;
                }
                if let Some(original) = &self.original
                    && disk.directory(&safety)?
                    && original.verify(disk, &title).is_err()
                {
                    store.set_aside_at(&safety, &format!("safety-{digest}"))?;
                }
                disk.remove(&safety)?;
            }
            disk.remove_empty(&finished)?;
        }
        check().map_err(|_| Error::Recovery)?;
        disk.remove_file(journal)
    }

    fn cleanup_error(&self, error: Error, verified: bool) -> Error {
        if self.chosen.is_none() && self.named.is_none() || matches!(error, Error::Recovery) {
            return error;
        }
        error.after(if verified {
            Interrupted::Cleanup
        } else {
            Interrupted::RolledBack
        })
    }

    fn decision(&self, verified: bool) -> Recovery {
        if self.chosen.is_none() && self.named.is_none() {
            Recovery::Interrupted
        } else if verified {
            Recovery::Restored
        } else {
            Recovery::RolledBack
        }
    }
}

impl Saves {
    /// # Errors
    ///
    /// An altered or expired receipt never authorizes a replacement. The backup selects its own
    /// destination, independent of the set currently used for Play.
    pub fn restore(&self, backup: &Backup) -> Result<()> {
        let _held = self.enter()?;
        self.recover()?;
        if self.lookup(&backup.identity())? != *backup {
            return Err(Error::Changed);
        }
        let replacement = backup.verify(&self.disk)?;
        let mut target = self.clone();
        target.set.build.clone_from(&backup.build.id);
        target.set.private = backup.private;
        target.replace(&backup.contents(), &replacement, Origin::Backup(backup))
    }

    pub(super) fn replace(&self, source: &Path, expected: &Tree, origin: Origin<'_>) -> Result<()> {
        let disk = &self.disk;
        let data = self.data.path();
        let base = self.base();
        disk.ensure(&base)?;
        let stage = base.join("staging");
        let title = self.title();
        let first = disk.missing(&title)?;
        let destination = first.as_deref().unwrap_or(&title);
        let suffix = title.strip_prefix(destination).map_err(|_| Error::Unsafe)?;
        let absent = if first.is_some() {
            suffix.components().count().saturating_add(1)
        } else {
            0
        };
        let original = self.active()?;
        disk.create(&stage)?;
        let (chosen, safety_build) = match &origin {
            Origin::Backup(backup) => (Some(backup.identity()), Some(&backup.build)),
            Origin::Named { build, .. } => (None, Some(*build)),
            Origin::Fresh => (None, None),
        };
        let safety = if let Some(previous) = &original {
            let build = safety_build.ok_or(Error::Changed)?;
            let copy = stage.join("safety");
            let receipt = self.stage_backup(build, Kind::Safety, &copy)?;
            if receipt.verify_at(disk, &copy)? != *previous {
                return Err(Error::Changed);
            }
            Some(receipt.identity())
        } else {
            None
        };
        let new = stage.join("new");
        let leaf = if suffix.as_os_str().is_empty() {
            new.clone()
        } else {
            new.join(suffix)
        };
        disk.ensure(tree::parent(&leaf)?)?;
        if Tree::copy(disk, source, &leaf)? != *expected {
            return Err(Error::Integrity);
        }
        let named = match &origin {
            Origin::Named { number, digest, .. } => Some(NamedMove {
                number: *number,
                digest: *digest,
            }),
            Origin::Backup(_) | Origin::Fresh => None,
        };
        let switch = Switch {
            set: self.set.clone(),
            absent,
            previous: original.as_ref().map(|_| disk.id(&title)).transpose()?,
            original,
            replacement: expected.clone(),
            installed: disk.id(&new)?,
            parent: disk.id(tree::parent(destination)?)?,
            work: disk.id(&stage)?,
            chosen,
            safety,
            named,
        };
        let destination = switch.destination(data)?;
        let digest = disk.record(&stage.join("switch.json"), &switch)?;
        let work = base.join(format!("switch-{digest}"));
        let verified = base.join(format!("verified-{digest}"));
        let install = || -> Result<()> {
            disk.rename(&stage, &work)?;
            if let Some(original) = &switch.original {
                original.verify(disk, &title)?;
                disk.rename(&title, &work.join("old"))?;
            }
            disk.rename(&work.join("new"), &destination)?;
            self.read_switch(&work.join("switch.json"), digest)?;
            switch.validate(self, &work, true)?;
            switch.replacement.verify(disk, &title)?;
            disk.rename(&work, &verified)
        };
        if let Err(error) = install() {
            // Rename may have succeeded before the directory sync failed. Never infer the
            // decision from the error or let an immediate cleanup erase the evidence.
            if disk.directory(&verified).map_err(|_| Error::Recovery)? {
                self.read_switch(&verified.join("switch.json"), digest)?;
                switch
                    .validate(self, &verified, true)
                    .map_err(|_| Error::Recovery)?;
                return Err(switch.cleanup_error(error, true));
            }
            if let Err(recovery) = self.recover() {
                return Err(if recovery.interrupted() == Some(Interrupted::RolledBack) {
                    recovery
                } else {
                    Error::Recovery
                });
            }
            return Err(if !matches!(origin, Origin::Fresh) {
                error.after(Interrupted::RolledBack)
            } else {
                error
            });
        }
        switch
            .finish(self, &verified, digest, true)
            .map_err(|error| switch.cleanup_error(error, true))
    }

    fn read_switch(&self, path: &Path, digest: Sha256) -> Result<Switch> {
        let (switch, actual) = self
            .disk
            .load::<Switch>(path)
            .map_err(|_| Error::Recovery)?;
        if actual != digest {
            return Err(Error::Recovery);
        }
        Ok(switch)
    }

    pub(super) fn recover(&self) -> Result<Option<Recovery>> {
        let disk = &self.disk;
        let base = self.base();
        if disk.missing(&base)?.is_some() {
            return Ok(None);
        }
        let named_recovered = self.recover_named()?;
        let mut pending = None;
        let mut cleanup = None;
        for path in disk.children(&base)? {
            // The launcher's own names are ASCII.
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let (slot, verified, hash) = if let Some(hash) = name.strip_prefix("verified-") {
                (&mut pending, true, hash)
            } else if let Some(hash) = name.strip_prefix("switch-") {
                (&mut pending, false, hash)
            } else if let Some(hash) = name.strip_prefix("restored-") {
                let digest = hash.strip_suffix(".json").ok_or(Error::Recovery)?;
                (&mut cleanup, true, digest)
            } else if let Some(hash) = name.strip_prefix("rolled-back-") {
                let digest = hash.strip_suffix(".json").ok_or(Error::Recovery)?;
                (&mut cleanup, false, digest)
            } else {
                // The store's other folders, and what a person or a file manager left here.
                continue;
            };
            let digest: Sha256 = hash.parse().map_err(|_| Error::Recovery)?;
            if slot.is_some() || digest.to_string() != hash {
                return Err(Error::Recovery);
            }
            *slot = Some((path, verified, digest));
        }
        let finished = base.join("finished");
        let staging = base.join("staging");
        let writing = base.join("writing");
        let interrupted = disk.directory(&staging)? || disk.directory(&writing)?;
        if let Some((journal, verified, digest)) = cleanup {
            if interrupted
                || pending
                    .is_some_and(|(_, committed, hash)| (committed, hash) != (verified, digest))
            {
                return Err(Error::Recovery);
            }
            self.clear_retired()?;
            let switch = self.read_switch(&journal, digest)?;
            switch
                .clean(self, &journal, digest, verified)
                .map_err(|error| switch.cleanup_error(error, verified))?;
            return Ok(Some(switch.decision(verified)));
        }
        let empty = disk.directory(&finished)?;
        if let Some((work, verified, digest)) = pending {
            if interrupted || empty {
                return Err(Error::Recovery);
            }
            Tree::read(disk, &work).map_err(|_| Error::Recovery)?;
            let switch = self.read_switch(&work.join("switch.json"), digest)?;
            switch
                .finish(self, &work, digest, verified)
                .map_err(|error| switch.cleanup_error(error, verified))?;
            return Ok(Some(switch.decision(verified)));
        }
        if empty {
            disk.remove_empty(&finished).map_err(|_| Error::Recovery)?;
        }
        self.clear_retired()?;
        let mut leftover = false;
        for path in [&writing, &staging] {
            if disk.directory(path)? {
                match Tree::read(disk, path) {
                    Ok(_) => match disk.remove(path) {
                        Ok(()) => {}
                        // Another program holds a file of the work: the next look tries again.
                        Err(Error::File(error)) if super::store::held(&error) => leftover = true,
                        Err(error) => return Err(error),
                    },
                    Err(Error::File(error)) if super::store::held(&error) => leftover = true,
                    Err(error) => return Err(error),
                }
            }
        }
        // More than five are left alone: a crash can leave the sixth, and so can a person who puts
        // one back to restore it. The next backup of that set retires the oldest.
        Ok((interrupted || empty || named_recovered || leftover).then_some(Recovery::Interrupted))
    }
}
