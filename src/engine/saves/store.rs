//! Backup identity covers both the file inventory and the set it belongs to. Ordering comes from
//! the store, not from the wall clock, the folder enumeration order or a row number in the window.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::named::Op;
use super::tree::{Disk, Tree};
use super::{Build, Error, Result, Saves, Set, Sha256};
use crate::engine::list::Date;

const KEEP: usize = 5;
/// Where a backup is written before it joins the others.
pub(super) const WRITING: &str = "writing";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Manual,
    BeforeVersion,
    AfterGame,
    Safety,
}

/// A listing is a receipt, not permission to restore from an arbitrary path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub kind: Kind,
    pub build: Build,
    pub private: bool,
    pub seconds: u64,
    pub bytes: u64,
    order: u64,
    directory: PathBuf,
    digest: Sha256,
}

impl Backup {
    pub fn contents(&self) -> PathBuf {
        self.directory.join("files")
    }

    pub fn identity(&self) -> String {
        self.digest.to_string()
    }

    pub fn date(&self) -> String {
        date(self.seconds)
    }

    fn folder_name(&self) -> Result<&str> {
        self.directory
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(Error::Unsafe)
    }

    pub(super) fn verify(&self, disk: &Disk) -> Result<Tree> {
        self.verify_at(disk, &self.directory)
    }

    /// The files the record at `directory` names, checked there. What a person put beside them
    /// harms no backup.
    pub(super) fn verify_at(&self, disk: &Disk, directory: &Path) -> Result<Tree> {
        let (files, _length) = self.recorded_at(disk, directory)?;
        files.verify(disk, &directory.join("files"))?;
        Ok(files)
    }

    /// The tree a removal of the backup folder at `directory` goes by: its record at the root and
    /// the files the record names below `files`, whether they are there or not.
    fn folder_tree_at(&self, disk: &Disk, directory: &Path) -> Result<Tree> {
        let (files, length) = self.recorded_at(disk, directory)?;
        Ok(files.in_folder("files", "record.json", length, self.digest))
    }

    /// The files the record at `directory` names, and the record's length.
    fn recorded_at(&self, disk: &Disk, directory: &Path) -> Result<(Tree, u64)> {
        if !disk.directory(directory)? {
            return Err(Error::Integrity);
        }
        let (saved, hash, bytes) = disk.load_stamped::<Record>(&directory.join("record.json"))?;
        if hash != self.digest {
            return Err(Error::Integrity);
        }
        Ok((saved.files, bytes))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    set: Set,
    build: Build,
    seconds: u64,
    order: u64,
    kind: Kind,
    files: Tree,
}

impl Record {
    fn receipt(self, folder: &Path, digest: Sha256) -> Result<Backup> {
        self.build.validate()?;
        if self.set.build != self.build.id
            || self.order == 0
            || self.seconds > 253_402_300_799
            || self.kind != Kind::Safety && !self.files.progress()
        {
            return Err(Error::Integrity);
        }
        let label = self.build.id.as_deref().unwrap_or("larp");
        let tag = if self.kind == Kind::BeforeVersion {
            self.build.version.as_str()
        } else {
            label
        };
        let when = date(self.seconds).replace([' ', ':'], "-");
        let name = format!("{:020}-{when}-{tag}-{digest}", self.order);
        Ok(Backup {
            kind: self.kind,
            build: self.build,
            private: self.set.private,
            seconds: self.seconds,
            bytes: self.files.size()?,
            order: self.order,
            directory: folder.join(name),
            digest,
        })
    }
}

impl Saves {
    pub(super) fn backups(&self) -> Result<Vec<Backup>> {
        let folder = self.backups_folder();
        let mut list = Vec::new();
        if self.disk.missing(&folder)?.is_some() {
            return Ok(list);
        }
        for path in self.disk.children(&folder)? {
            match self.read_backup(&path) {
                Ok(backup) if backup.directory == path => list.push(backup),
                // Renamed, copied, damaged, unreadable or put here by hand: no backup to offer, and
                // nothing the launcher may remove or wait for.
                Ok(_) | Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {}
                Err(error) => return Err(error),
            }
        }
        // A backup put back by hand can share its number with one made meanwhile.
        list.sort_unstable_by(|a, b| (b.order, &b.directory).cmp(&(a.order, &a.directory)));
        Ok(list)
    }

    pub(super) fn read_backup(&self, path: &Path) -> Result<Backup> {
        if !self.disk.directory(path)? {
            return Err(Error::Integrity);
        }
        let (saved, digest) = self.disk.load::<Record>(&path.join("record.json"))?;
        if saved.set.title != self.id() {
            return Err(Error::Integrity);
        }
        saved.receipt(&self.backups_folder(), digest)
    }

    pub(super) fn stage_backup(&self, build: &Build, kind: Kind, path: &Path) -> Result<Backup> {
        self.validate(build)?;
        let backups = self.backups_folder();
        self.disk.ensure(&backups)?;
        let order = self
            .backups()?
            .first()
            .map_or(0, |backup| backup.order)
            .checked_add(1)
            .ok_or(Error::Integrity)?;
        self.disk.create(path)?;
        let saved = Record {
            set: self.set.clone(),
            build: build.clone(),
            seconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| Error::Integrity)?
                .as_secs(),
            order,
            kind,
            files: Tree::copy(&self.disk, &self.title(), &path.join("files"))?,
        };
        let hash = self.disk.record(&path.join("record.json"), &saved)?;
        saved.receipt(&backups, hash)
    }

    pub(super) fn save(&self, build: &Build, kind: Kind) -> Result<Option<Backup>> {
        self.validate(build)?;
        if !self.active()?.is_some_and(|tree| tree.progress()) {
            return Ok(None);
        }
        self.disk.ensure(&self.base())?;
        let stage = self.free(&self.base(), WRITING)?;
        let backup = self.stage_backup(build, kind, &stage)?;
        self.disk.rename(&stage, &backup.directory)?;
        let published = backup.verify(&self.disk)?;
        if self.active()?.as_ref() != Some(&published) {
            return Err(Error::Changed);
        }
        self.rotate(&self.set, None)?;
        Ok(Some(backup))
    }

    pub(super) fn publish_safety(&self, path: &Path, expected: &str) -> Result<()> {
        if self.disk.directory(path)? {
            let backup = self.read_backup(path)?;
            if backup.identity() != expected || backup.kind != Kind::Safety {
                return Err(Error::Recovery);
            }
            backup.verify_at(&self.disk, path)?;
            self.disk.rename(path, &backup.directory)?;
        }
        self.lookup(expected)
            .and_then(|backup| backup.verify(&self.disk))
            .map_err(|_| Error::Recovery)?;
        Ok(())
    }

    pub(super) fn lookup(&self, id: &str) -> Result<Backup> {
        self.backups()?
            .into_iter()
            .find(|backup| backup.identity() == id)
            .ok_or(Error::Changed)
    }

    fn backups_of(&self, set: &Set) -> Result<Vec<Backup>> {
        let mut list = self.backups()?;
        list.retain(|backup| set.owns(backup));
        Ok(list)
    }

    /// Only a new backup, already read back, may push an old one out, and only one of its own set.
    /// Only sound ones count: a damaged one never takes the place of one that can be restored. One
    /// that cannot be read or moved stays where it is: a restore already made waits for this, and
    /// so does every start.
    pub(super) fn rotate(&self, set: &Set, keep: Option<&str>) -> Result<()> {
        let list = self.backups_of(set)?;
        if list.len() <= KEEP {
            return Ok(());
        }
        let mut sound = Vec::new();
        for backup in list {
            match backup.verify(&self.disk) {
                Ok(_) => sound.push(backup),
                Err(Error::Integrity | Error::Unsafe) => {
                    moved(self.set_aside(&backup))?;
                }
                Err(Error::File(_)) => {}
                Err(error) => return Err(error),
            }
        }
        let trash = self.base().join("retired");
        self.clear_retired()?;
        while sound.len() > KEEP {
            let old = oldest(&sound, keep)?.clone();
            // The record and the files are the launcher's; a third entry is a person's.
            if self.disk.children(&old.directory)?.len() > 2 {
                moved(self.set_aside(&old))?;
            } else if self.disk.directory(&trash)? {
                // A clearing that was refused left its backup in `retired`: the oldest stays in
                // the list for the next look.
            } else if moved(self.disk.rename(&old.directory, &trash))? {
                self.discard_retired(&trash, &old)?;
            }
            sound.retain(|backup| *backup != old);
        }
        Ok(())
    }

    /// The backup `rotate` moved to `retired`: checked again at that place, since a file can come
    /// into it between the check before the move and its removal. What its record names goes; one
    /// that holds anything else is moved whole into `set-aside/`. A refusal leaves it in `retired`
    /// for the next look, and [`Self::rotate`] then leaves the next oldest in the list until a look
    /// clears it.
    fn discard_retired(&self, trash: &Path, backup: &Backup) -> Result<()> {
        let removed = backup
            .folder_tree_at(&self.disk, trash)
            .and_then(|tree| self.disk.remove_tree(trash, &tree, |_, _| true));
        match removed {
            Ok(true) => Ok(()),
            Ok(false) | Err(Error::Changed | Error::Integrity | Error::Unsafe) => {
                moved(self.set_aside_at(trash, backup.folder_name()?))?;
                Ok(())
            }
            Err(Error::File(error)) if held(&error) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// A backup that a stop left in `retired`: checked at that place as [`Self::discard_retired`]
    /// does. One whose record cannot be read is kept whole in `set-aside/` as `retired`, unless
    /// nothing is left in it.
    pub(super) fn clear_retired(&self) -> Result<()> {
        let trash = self.base().join("retired");
        if !self.disk.directory(&trash)? {
            return Ok(());
        }
        match self.read_backup(&trash) {
            Ok(backup) => self.discard_retired(&trash, &backup),
            Err(Error::Changed | Error::Integrity | Error::Unsafe | Error::File(_)) => {
                match self.disk.children(&trash) {
                    Ok(children) if children.is_empty() => match self.disk.remove_empty(&trash) {
                        Err(Error::File(error)) if held(&error) => {}
                        result => result?,
                    },
                    Ok(_) => {
                        moved(self.set_aside_at(&trash, "retired"))?;
                    }
                    Err(Error::File(error)) if held(&error) => {}
                    Err(error) => return Err(error),
                }
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// Moves a backup out of the list without removing a byte of it.
    fn set_aside(&self, backup: &Backup) -> Result<()> {
        self.set_aside_at(&backup.directory, backup.folder_name()?)
    }

    /// Moves the folder `folder` whole into `set-aside/` under `name`, numbered when that name is
    /// taken. Nothing moved there is removed.
    pub(super) fn set_aside_at(&self, folder: &Path, name: &str) -> Result<()> {
        let aside = self.base().join("set-aside");
        self.disk.ensure(&aside)?;
        self.disk.rename(folder, &self.free(&aside, name)?)
    }

    /// The first place in `folder` for `name` that nothing takes, with a number before the name
    /// when it is taken. Work goes to such a place too: another program can still hold what a stop
    /// left of the last one, and that holds up nothing.
    pub(super) fn free(&self, folder: &Path, name: &str) -> Result<PathBuf> {
        let mut place = folder.join(name);
        let mut number = 1_u32;
        while self.disk.stat(&place)?.is_some() {
            number = number.checked_add(1).ok_or(Error::Integrity)?;
            place = folder.join(format!("{number}-{name}"));
        }
        Ok(place)
    }

    /// The work folders called `name` that a stop left, numbered ones included.
    pub(super) fn left_work(&self, name: &str) -> Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        for path in self.disk.children(&self.base())? {
            let Some(leaf) = path.file_name().and_then(|leaf| leaf.to_str()) else {
                continue;
            };
            let numbered = leaf
                .split_once('-')
                .is_some_and(|(number, rest)| rest == name && number.parse::<u32>().is_ok());
            if (leaf == name || numbered) && self.disk.directory(&path)? {
                found.push(path);
            }
        }
        Ok(found)
    }

    /// Clears a work folder the launcher alone writes. One that changes meanwhile goes whole to
    /// `set-aside/`, and a refusal leaves it for the next look.
    ///
    /// # Errors
    ///
    /// The launcher puts no link and no special file there. One says that another program changes
    /// the store: the folder stays, and the look is refused until the person has taken it out.
    /// A `set-work` whose job record is missing or damaged does not get here when anything else lies
    /// in it: it goes to `set-aside/`.
    pub(super) fn clear_work(&self, work: &Path) -> Result<()> {
        if !self.disk.directory(work)? {
            return Ok(());
        }
        let cleared = Tree::read(&self.disk, work)
            .and_then(|tree| self.disk.remove_tree(work, &tree, |_, _| true));
        match cleared {
            Ok(_) => Ok(()),
            Err(Error::Changed | Error::Integrity) => {
                let name = work.file_name().and_then(|name| name.to_str());
                moved(self.set_aside_at(work, name.ok_or(Error::Unsafe)?))?;
                Ok(())
            }
            Err(Error::File(error)) if held(&error) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Whether the newest backup is the copy an earlier try at this version made of these very
    /// saves. Another one like it would only push an older backup out.
    pub(super) fn protected_for(&self, build: &Build) -> Result<bool> {
        let list = self.backups()?;
        let Some(newest) = list.first().filter(|newest| {
            newest.kind == Kind::BeforeVersion
                && newest.private == self.is_private()
                && newest.build.same_as(build)
        }) else {
            return Ok(false);
        };
        self.holds_active(newest)
    }

    /// Whether the newest backup of this set, whatever made it, holds the saves as they are now.
    pub(super) fn is_backed_up(&self) -> Result<bool> {
        match self.backups_of(&self.set)?.first() {
            Some(newest) => self.holds_active(newest),
            None => Ok(false),
        }
    }

    /// A damaged backup holds nothing.
    fn holds_active(&self, backup: &Backup) -> Result<bool> {
        let Ok(copy) = backup.verify(&self.disk) else {
            return Ok(false);
        };
        Ok(self.active()? == Some(copy))
    }

    /// Removes the chosen backup from the list. A file that came into it or changed after its
    /// record keeps the backup whole in `set-aside/`; a refusal to remove one leaves it listed and
    /// says why, with what was left back where the person finds it.
    ///
    /// # Errors
    ///
    /// Refuses a backup the list no longer holds, a folder that cannot be read without links, or
    /// one whose files cannot be removed now.
    pub fn delete_backup(&self, backup: &Backup) -> super::SetResult<()> {
        let _held = self.enter()?;
        self.recover()?;
        if self.lookup(&backup.identity())? != *backup {
            return Err(Error::Changed.into());
        }
        let left = backup
            .folder_tree_at(&self.disk, &backup.directory)
            .and_then(|tree| tree.left_at(&self.disk, &backup.directory));
        let tree = match left {
            Ok(Some(tree)) => tree,
            Err(Error::File(error)) => return Err(Error::Removal(error).into()),
            // A third entry of a person's, or a file changed after the record: never delete it,
            // keep the backup whole beside the store.
            Ok(None) | Err(Error::Integrity | Error::Unsafe | Error::Changed) => {
                if !self.disk.directory(&backup.directory)? {
                    return Err(Error::Changed.into());
                }
                self.set_aside(backup)?;
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let name = backup.folder_name()?.to_owned();
        Ok(self.delete(&Op::DeleteBackup { name, tree })?)
    }
}

/// Whether another program holds the entry, so the next look tries again: a refused permission, or
/// on Windows a sharing violation.
pub(super) fn held(error: &io::Error) -> bool {
    error.kind() == ErrorKind::PermissionDenied || sharing_violation(error)
}

#[cfg(windows)]
pub(super) fn sharing_violation(error: &io::Error) -> bool {
    super::tree::is_sharing_violation(error)
}

#[cfg(not(windows))]
pub(super) fn sharing_violation(_error: &io::Error) -> bool {
    false
}

/// Whether a backup left the list. A refusal that the next try would meet again is no error.
pub(super) fn moved(result: Result<()>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(Error::Unsafe) => Ok(false),
        Err(Error::File(error)) if held(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

fn oldest<'a>(list: &'a [Backup], keep: Option<&str>) -> Result<&'a Backup> {
    let game = list.iter().find(|row| row.kind == Kind::AfterGame);
    list.iter()
        .rev()
        .find(|row| Some(*row) != game && keep != Some(row.identity().as_str()))
        .ok_or(Error::Integrity)
}

/// Invert the calendar the signed list already uses. No locale or time-zone state enters a receipt.
pub(super) fn date(seconds: u64) -> String {
    let days = seconds / 86_400;
    let mut year = 1970_u16;
    let mut end = 10_000_u16;
    while end - year > 1 {
        let mid = year.midpoint(end);
        let january = Date {
            year: mid,
            month: 1,
            day: 1,
        };
        if january.days() <= days {
            year = mid;
        } else {
            end = mid;
        }
    }
    let mut date = Date {
        year,
        month: 12,
        day: 1,
    };
    while date.month > 1 && date.days() > days {
        date.month -= 1;
    }
    let day = days - date.days() + 1;
    let hour = seconds / 3600 % 24;
    let minute = seconds / 60 % 60;
    let second = seconds % 60;
    format!(
        "{year:04}-{:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC",
        date.month
    )
}

#[cfg(test)]
mod tests {
    use super::date;

    #[test]
    fn utc_dates_include_leap_day_and_midnight() {
        assert_eq!(date(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(date(951_827_696), "2000-02-29 12:34:56 UTC");
        assert_eq!(date(1_704_067_200), "2024-01-01 00:00:00 UTC");
    }
}
