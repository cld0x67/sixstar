//! Named save sets a build never plays, and the records of the work on them.
//!
//! A named set lies in `save-store/<title>/named/<number>/`, its `record.json` beside its `files/`
//! folder. The number is taken from `named/next.json` and never reused. A stop leaves either the
//! old sets or the new one, and the work folder's `job.json` tells the next opening what to clean
//! by its record alone. A build's own set goes by the same record, and `ended/<key>.json` stays
//! beside it until the next opening has ended that build's separate choice.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

use super::switch::Origin;
use super::tree::{Disk, Tree};
use super::{Build, Destination, Error, Saves, SetError, SetResult, Settings, Sha256, Source};

const FORMAT: u32 = 1;
const JOB_FORMAT: u32 = 1;
const ENDED_FORMAT: u32 = 1;
pub(super) const NAMED: &str = "named";
pub(super) const WORK: &str = "set-work";
pub(super) const ENDED: &str = "ended";
pub(super) const STAGED: &str = "staged";
pub(super) const FILES: &str = "files";
pub(super) const RECORD: &str = "record.json";
const JOB: &str = "job.json";
const NEXT: &str = "next.json";
const DELETING: &str = "deleting";
const MAX_NAME_CHARS: usize = 80;
const MAX_SECONDS: u64 = 253_402_300_799;

/// Where a named set came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamedSource {
    Copy,
    Import,
}

/// A named set as a listing and as a receipt. `identity` is the SHA-256 of its record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedSet {
    pub name: String,
    pub seconds: u64,
    pub bytes: u64,
    pub source: NamedSource,
    number: u32,
    directory: PathBuf,
    digest: Sha256,
}

impl NamedSet {
    #[must_use]
    pub fn number(&self) -> u32 {
        self.number
    }

    #[must_use]
    pub fn contents(&self) -> PathBuf {
        self.directory.join(FILES)
    }

    #[must_use]
    pub fn identity(&self) -> String {
        self.digest.to_string()
    }

    #[must_use]
    pub fn date(&self) -> String {
        super::store::date(self.seconds)
    }

    pub(super) fn verify(&self, disk: &Disk, title: u32) -> super::Result<Tree> {
        let (saved, digest) = disk.load::<NamedRecord>(&self.directory.join(RECORD))?;
        if digest != self.digest
            || !saved.valid(title, self.number)
            || saved.name != self.name
            || saved.seconds != self.seconds
            || saved.source != self.source
        {
            return Err(Error::Integrity);
        }
        saved.files.verify(disk, &self.directory.join(FILES))?;
        Ok(saved.files)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedRecord {
    format: u32,
    title: u32,
    number: u32,
    name: String,
    seconds: u64,
    source: NamedSource,
    files: Tree,
}

impl NamedRecord {
    fn valid(&self, title: u32, number: u32) -> bool {
        self.format == FORMAT
            && self.title == title
            && self.number == number
            && self.number > 0
            && valid_name(&self.name)
            && self.seconds <= MAX_SECONDS
            && self.files.progress()
    }
}

/// The named set a move took its saves from, kept in the switch record until it goes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NamedMove {
    pub(super) number: u32,
    pub(super) digest: Sha256,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Next {
    format: u32,
    next: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    format: u32,
    title: u32,
    op: Op,
}

/// A build whose own set a delete removed, kept until the next opening ends its separate choice in
/// the settings: a stop between the removal and the settings save leaves this record behind.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ended {
    format: u32,
    title: u32,
    build: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Op {
    Copy {
        number: u32,
    },
    Import {
        number: u32,
    },
    Rename {
        number: u32,
        old: Sha256,
        new: Sha256,
    },
    DeleteNamed {
        number: u32,
        tree: Tree,
    },
    DeleteOwn {
        build: Option<String>,
        tree: Tree,
    },
    Export {
        #[serde(with = "crate::engine::state::path_bytes")]
        temporary: PathBuf,
    },
}

/// The work folder of a new named set, after its job record and number are on the disk.
pub(super) struct Numbered {
    pub(super) work: PathBuf,
    pub(super) number: u32,
    pub(super) staged: PathBuf,
    pub(super) files: PathBuf,
}

pub(super) struct SourceData {
    pub(super) path: PathBuf,
    pub(super) tree: Tree,
    pub(super) label: String,
}

fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= MAX_NAME_CHARS && !name.chars().any(hidden)
}

fn folded(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

fn parse_number(name: &str) -> Option<u32> {
    if name.is_empty() || name.starts_with('0') || !name.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number: u32 = name.parse().ok()?;
    (number > 0).then_some(number)
}

fn hash_bytes(bytes: &[u8]) -> Sha256 {
    let mut hasher = crate::engine::fetch::record::Hasher::new();
    hasher.update(bytes);
    hasher.finish()
}

fn now_seconds() -> super::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|_| Error::Integrity)
}

pub(super) fn read_named_at(
    disk: &Disk,
    directory: &Path,
    title: u32,
    number: u32,
) -> super::Result<NamedSet> {
    if !disk.directory(directory)? {
        return Err(Error::Integrity);
    }
    let (saved, digest) = disk.load::<NamedRecord>(&directory.join(RECORD))?;
    if !saved.valid(title, number) {
        return Err(Error::Integrity);
    }
    let bytes = saved.files.size()?;
    Ok(NamedSet {
        name: saved.name,
        seconds: saved.seconds,
        bytes,
        source: saved.source,
        number,
        directory: directory.to_owned(),
        digest,
    })
}

fn valid_external_path(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

/// The ended record at `path`, when it names `title` and its own build's key names the file.
fn read_ended(disk: &Disk, path: &Path, title: u32) -> Option<Ended> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".json")?;
    let (record, _) = disk.load::<Ended>(path).ok()?;
    if record.format != ENDED_FORMAT
        || record.title != title
        || record
            .build
            .as_deref()
            .is_some_and(|id| !super::valid_id(id))
        || super::key(record.build.as_deref()) != stem
    {
        return None;
    }
    Some(record)
}

/// Ends the separate choice of every build whose own set a delete removed, when a stop came after
/// the set went and before the settings were saved: the store's own ended record still names it.
/// Reads only; returns whether `settings` changed.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn end_deleted_private_saves(data: &Path, settings: &mut Settings) -> bool {
    let Ok(disk) = Disk::open(data) else {
        return false;
    };
    let store = data.join("save-store");
    if !matches!(disk.missing(&store), Ok(None)) {
        return false;
    }
    let Ok(titles) = disk.children(&store) else {
        return false;
    };
    let mut changed = false;
    for title_path in titles {
        let Some(name) = title_path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.len() != 8 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(title) = u32::from_str_radix(name, 16) else {
            continue;
        };
        let ended = title_path.join(ENDED);
        if !matches!(disk.stat(&ended), Ok(Some((true, _)))) {
            continue;
        }
        let Ok(entries) = disk.children(&ended) else {
            continue;
        };
        for path in entries {
            let Some(record) = read_ended(&disk, &path, title) else {
                continue;
            };
            let root = title_path
                .join("sets")
                .join(super::key(record.build.as_deref()));
            if !matches!(disk.stat(&root), Ok(None)) {
                continue;
            }
            if settings.uses_private_saves_for(data, title, record.build.as_deref()) {
                settings.end_private_saves(data, title, record.build.as_deref());
                changed = true;
            }
        }
    }
    changed
}

impl Saves {
    pub(super) fn named_sets(&self) -> super::Result<Vec<NamedSet>> {
        self.named_sets_in(&self.base().join(NAMED))
    }

    fn named_sets_in(&self, named: &Path) -> super::Result<Vec<NamedSet>> {
        let mut list = Vec::new();
        if self.disk.missing(named)?.is_some() {
            return Ok(list);
        }
        if !self.disk.directory(named)? {
            return Ok(list);
        }
        for path in self.disk.children(named)? {
            let Some(folder) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let Some(number) = parse_number(folder) else {
                continue;
            };
            match read_named_at(&self.disk, &path, self.id(), number) {
                Ok(set) => list.push(set),
                Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {}
                Err(error) => return Err(error),
            }
        }
        list.sort_unstable_by_key(|set| std::cmp::Reverse(set.number));
        Ok(list)
    }

    fn lookup_named(&self, receipt: &NamedSet) -> super::Result<NamedSet> {
        let path = self.base().join(NAMED).join(receipt.number.to_string());
        match read_named_at(&self.disk, &path, self.id(), receipt.number) {
            Ok(found) if found == *receipt => Ok(found),
            Ok(_) | Err(Error::Integrity | Error::Unsafe | Error::File(_)) => Err(Error::Changed),
            Err(error) => Err(error),
        }
    }

    pub(super) fn check_name(&self, name: &str, except: Option<u32>) -> SetResult<()> {
        if !valid_name(name) {
            return Err(SetError::BadName);
        }
        let wanted = folded(name);
        for set in self.named_sets()? {
            if Some(set.number) != except && folded(&set.name) == wanted {
                return Err(SetError::NameTaken);
            }
        }
        Ok(())
    }

    pub(super) fn auto_name(&self, base: &str, except: Option<u32>) -> SetResult<String> {
        let taken: Vec<String> = self
            .named_sets()?
            .into_iter()
            .filter(|set| Some(set.number) != except)
            .map(|set| folded(&set.name))
            .collect();
        let candidate = |suffix: Option<u32>| {
            let suffix = suffix.map_or_else(String::new, |number| format!(" {number}"));
            let room = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
            let mut prefix: String = base.chars().take(room).collect();
            prefix.truncate(prefix.trim_end().len());
            if prefix.is_empty() {
                "Saves".clone_into(&mut prefix);
            }
            format!("{prefix}{suffix}")
        };
        let first = candidate(None);
        if valid_name(&first) && !taken.contains(&folded(&first)) {
            return Ok(first);
        }
        let mut number = 2_u32;
        loop {
            let next = candidate(Some(number));
            if valid_name(&next) && !taken.contains(&folded(&next)) {
                return Ok(next);
            }
            number = number.checked_add(1).ok_or(Error::Integrity)?;
        }
    }

    pub(super) fn next_number(&self, named: &Path) -> super::Result<u32> {
        let mut highest = 0_u32;
        if self.disk.missing(named)?.is_none() && self.disk.directory(named)? {
            if self.disk.file(&named.join(NEXT))? {
                let (saved, _) = self.disk.load::<Next>(&named.join(NEXT))?;
                if saved.format != FORMAT || saved.next == 0 {
                    return Err(Error::Integrity);
                }
                highest = saved.next.saturating_sub(1);
            }
            for path in self.disk.children(named)? {
                if let Some(number) = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(parse_number)
                {
                    highest = highest.max(number);
                }
            }
        }
        highest.checked_add(1).ok_or(Error::Integrity)
    }

    pub(super) fn bump_number(&self, work: &Path, named: &Path, next: u32) -> super::Result<()> {
        self.disk.ensure(named)?;
        let saved = Next {
            format: FORMAT,
            next,
        };
        self.disk.record(&work.join(NEXT), &saved)?;
        let target = named.join(NEXT);
        self.disk.replace_file(&work.join(NEXT), &target)?;
        let (read, _) = self.disk.load::<Next>(&target)?;
        if read.format != FORMAT || read.next != next {
            return Err(Error::Integrity);
        }
        Ok(())
    }

    pub(super) fn begin_job(&self, op: Op) -> SetResult<PathBuf> {
        let work = self.base().join(WORK);
        self.disk.ensure(&self.base())?;
        self.disk.create(&work)?;
        let job = Job {
            format: JOB_FORMAT,
            title: self.id(),
            op,
        };
        self.disk.record(&work.join(JOB), &job)?;
        Ok(work)
    }

    /// Records the number an import's staged set takes once its files are verified.
    pub(super) fn set_import_number(&self, work: &Path, number: u32) -> super::Result<()> {
        let job = Job {
            format: JOB_FORMAT,
            title: self.id(),
            op: Op::Import { number },
        };
        let next = work.join("job.next");
        self.disk.record(&next, &job)?;
        self.disk.replace_file(&next, &work.join(JOB))?;
        Ok(())
    }

    pub(super) fn begin_numbered_job(&self) -> SetResult<Numbered> {
        let named = self.base().join(NAMED);
        self.disk.ensure(&self.base())?;
        self.disk.ensure(&named)?;
        let number = self.next_number(&named)?;
        let work = self.begin_job(Op::Copy { number })?;
        let next = number.checked_add(1).ok_or(Error::Integrity)?;
        self.bump_number(&work, &named, next)?;
        let staged = work.join(STAGED);
        self.disk.create(&staged)?;
        let files = staged.join(FILES);
        Ok(Numbered {
            work,
            number,
            staged,
            files,
        })
    }

    pub(super) fn publish_named(
        &self,
        staged: &Path,
        number: u32,
        name: String,
        source: NamedSource,
        files: Tree,
    ) -> SetResult<NamedSet> {
        let record = NamedRecord {
            format: FORMAT,
            title: self.id(),
            number,
            name,
            seconds: now_seconds()?,
            source,
            files,
        };
        let digest = self.disk.record(&staged.join(RECORD), &record)?;
        let staged_set = read_named_at(&self.disk, staged, self.id(), number)?;
        if staged_set.digest != digest {
            return Err(Error::Integrity.into());
        }
        staged_set.verify(&self.disk, self.id())?;
        let target = self.base().join(NAMED).join(number.to_string());
        self.disk.rename(staged, &target)?;
        let published = read_named_at(&self.disk, &target, self.id(), number)?;
        if published.digest != digest {
            return Err(Error::Integrity.into());
        }
        published.verify(&self.disk, self.id())?;
        Ok(published)
    }

    pub(super) fn clear_work(&self, work: &Path) -> super::Result<()> {
        let disk = &self.disk;
        if !disk.directory(work)? {
            return Ok(());
        }
        let all = Tree::read(disk, work)?;
        let had_job = all.0.contains_key(Path::new(JOB));
        let mut rest = all;
        rest.0.remove(Path::new(JOB));
        if !rest.0.is_empty() {
            disk.remove_tree(work, &rest)?;
        }
        if had_job {
            disk.remove_file(&work.join(JOB))?;
        }
        if disk.directory(work)? {
            if disk.children(work)?.is_empty() {
                disk.remove_empty(work)?;
            } else {
                return Err(Error::Recovery);
            }
        }
        Ok(())
    }

    pub(super) fn source_data(&self, from: &Source<'_>) -> SetResult<SourceData> {
        match from {
            Source::Shared => {
                let path = self
                    .data
                    .path()
                    .join("game/data")
                    .join(format!("{:08X}", self.id()));
                let tree = self.set_tree(&path)?;
                Ok(SourceData {
                    path,
                    tree,
                    label: "Shared saves".into(),
                })
            }
            Source::Own(build) => {
                build.validate()?;
                let path = self
                    .base()
                    .join("sets")
                    .join(super::key(build.id.as_deref()))
                    .join(format!("{:08X}", self.id()));
                let tree = self.set_tree(&path)?;
                Ok(SourceData {
                    path,
                    tree,
                    label: format!("{} saves", build.name),
                })
            }
            Source::Named(named) => {
                let fresh = self.lookup_named(named)?;
                let tree = fresh.verify(&self.disk, self.id())?;
                if !tree.progress() {
                    return Err(Error::Empty.into());
                }
                Ok(SourceData {
                    path: fresh.contents(),
                    tree,
                    label: fresh.name,
                })
            }
            Source::Backup(backup) => {
                let fresh = self.lookup(&backup.identity())?;
                if fresh != **backup {
                    return Err(Error::Changed.into());
                }
                let tree = fresh.verify(&self.disk)?;
                if !tree.progress() {
                    return Err(Error::Empty.into());
                }
                let label = if fresh.private {
                    format!("{} saves", fresh.build.name)
                } else {
                    "Shared saves".into()
                };
                Ok(SourceData {
                    path: fresh.contents(),
                    tree,
                    label,
                })
            }
        }
    }

    fn set_tree(&self, path: &Path) -> super::Result<Tree> {
        if self.disk.missing(path)?.is_some() || !self.disk.directory(path)? {
            return Err(Error::Empty);
        }
        let tree = Tree::read(&self.disk, path)?;
        if !tree.progress() {
            return Err(Error::Empty);
        }
        Ok(tree)
    }

    fn remove_deleted(&self, deleting: &Path, tree: &Tree, aside: &str) -> super::Result<()> {
        match self.disk.remove_tree(deleting, tree) {
            Ok(true) => Ok(()),
            Ok(false) | Err(Error::Changed | Error::Integrity | Error::Unsafe) => {
                self.set_aside_at(deleting, aside)?;
                Ok(())
            }
            Err(Error::File(error)) if error.kind() == io::ErrorKind::PermissionDenied => {
                self.set_aside_at(deleting, aside)?;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn recover_created(&self, number: u32) -> super::Result<()> {
        if number == 0 {
            return Err(Error::Recovery);
        }
        let target = self.base().join(NAMED).join(number.to_string());
        if !self.disk.directory(&target)? {
            return Ok(());
        }
        let complete = match read_named_at(&self.disk, &target, self.id(), number) {
            Ok(set) => set.verify(&self.disk, self.id()).is_ok(),
            Err(Error::Integrity | Error::Unsafe | Error::File(_)) => false,
            Err(error) => return Err(error),
        };
        if !complete {
            self.set_aside_at(&target, &format!("named-{number}"))?;
        }
        Ok(())
    }

    fn recover_rename(&self, number: u32, old: Sha256, new: Sha256) -> super::Result<()> {
        if number == 0 {
            return Err(Error::Recovery);
        }
        let record = self
            .base()
            .join(NAMED)
            .join(number.to_string())
            .join(RECORD);
        let digest = match self.disk.load::<NamedRecord>(&record) {
            Ok((_, digest)) => digest,
            Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {
                return Err(Error::Recovery);
            }
            Err(error) => return Err(error),
        };
        if digest != new && digest != old {
            return Err(Error::Recovery);
        }
        Ok(())
    }

    /// Removes a named set once the destination holds its saves, by the record that named it.
    pub(super) fn finish_move_named(
        &self,
        named: &NamedMove,
        expected: &Tree,
    ) -> super::Result<()> {
        if named.number == 0 {
            return Err(Error::Recovery);
        }
        let path = self.base().join(NAMED).join(named.number.to_string());
        let aside = format!("named-{}", named.number);
        if self.disk.missing(&path)?.is_some() {
            return Ok(());
        }
        if !self.disk.directory(&path)? {
            self.set_aside_at(&path, &aside)?;
            return Ok(());
        }
        let record = match self.disk.load_stamped::<NamedRecord>(&path.join(RECORD)) {
            Ok((record, digest, bytes))
                if record.valid(self.id(), named.number) && digest == named.digest =>
            {
                (record, digest, bytes)
            }
            Ok(_) | Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {
                self.set_aside_at(&path, &aside)?;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let (record, digest, bytes) = record;
        if record.files != *expected || record.files.verify(&self.disk, &path.join(FILES)).is_err()
        {
            self.set_aside_at(&path, &aside)?;
            return Ok(());
        }
        let full = record.files.in_folder(FILES, RECORD, bytes, digest);
        self.remove_deleted(&path, &full, &aside)
    }

    /// The record that a build's own set was deleted, kept until the next opening ends its
    /// separate choice when the settings were not saved before the stop.
    fn write_ended(&self, build: Option<&str>) -> super::Result<()> {
        let ended = self.base().join(ENDED);
        self.disk.ensure(&ended)?;
        let record = Ended {
            format: ENDED_FORMAT,
            title: self.id(),
            build: build.map(str::to_owned),
        };
        let path = ended.join(format!("{}.json", super::key(build)));
        self.disk.record(&path, &record)?;
        Ok(())
    }

    /// Removes ended records that have nothing left to do at the next opening: the build's set is
    /// back in place, or the settings no longer choose it. A record whose choice the settings
    /// still hold waits for the next opening to end it.
    fn clean_ended(&self) -> super::Result<()> {
        let ended = self.base().join(ENDED);
        if !matches!(self.disk.stat(&ended), Ok(Some((true, _)))) {
            return Ok(());
        }
        for path in self.disk.children(&ended)? {
            let Some(record) = read_ended(&self.disk, &path, self.id()) else {
                continue;
            };
            let root = self
                .base()
                .join("sets")
                .join(super::key(record.build.as_deref()));
            let root_present = !matches!(self.disk.stat(&root), Ok(None));
            let choice_private = self.private_choices.iter().any(|(title, build)| {
                *title == self.id() && build.as_deref() == record.build.as_deref()
            });
            if !root_present && choice_private {
                continue;
            }
            self.disk.remove_file(&path)?;
        }
        if self.disk.children(&ended)?.is_empty() {
            self.disk.remove_empty(&ended)?;
        }
        Ok(())
    }

    pub(super) fn recover_named(&self) -> super::Result<bool> {
        self.clean_ended()?;
        let work = self.base().join(WORK);
        if self.disk.missing(&work)?.is_some() {
            return Ok(false);
        }
        if !self.disk.directory(&work)? {
            return Ok(false);
        }
        let job_path = work.join(JOB);
        let job = if self.disk.file(&job_path)? {
            match self.disk.load::<Job>(&job_path) {
                Ok((job, _)) => job,
                Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {
                    let names = self.disk.children(&work)?;
                    let only_job = names
                        .iter()
                        .all(|path| path.file_name() == Some(std::ffi::OsStr::new(JOB)));
                    if only_job {
                        self.clear_work(&work)?;
                        return Ok(true);
                    }
                    return Err(Error::Recovery);
                }
                Err(error) => return Err(error),
            }
        } else {
            let names = self.disk.children(&work)?;
            if names.is_empty() {
                self.disk.remove_empty(&work)?;
                return Ok(true);
            }
            return Err(Error::Recovery);
        };
        if job.format != JOB_FORMAT || job.title != self.id() {
            return Err(Error::Recovery);
        }
        match &job.op {
            Op::Import { number: 0 } => {}
            Op::Copy { number } | Op::Import { number } => {
                self.recover_created(*number)?;
            }
            Op::Rename { number, old, new } => self.recover_rename(*number, *old, *new)?,
            Op::DeleteNamed { number, tree } => {
                self.recover_delete(&work.join(DELETING), tree, &format!("named-{number}"))?;
            }
            Op::DeleteOwn { build, tree } => {
                if build.as_deref().is_some_and(|id| !super::valid_id(id)) {
                    return Err(Error::Recovery);
                }
                let key = super::key(build.as_deref());
                self.recover_delete(&work.join(DELETING), tree, &format!("own-{key}"))?;
            }
            Op::Export { temporary } => {
                if !valid_external_path(temporary) {
                    return Err(Error::Recovery);
                }
                super::archive::clean_temporary(temporary)?;
            }
        }
        self.clear_work(&work)?;
        Ok(true)
    }

    fn recover_delete(&self, deleting: &Path, tree: &Tree, aside: &str) -> super::Result<()> {
        if !self.disk.directory(deleting)? {
            return Ok(());
        }
        let actual = match Tree::read(&self.disk, deleting) {
            Ok(actual) => actual,
            Err(Error::Integrity | Error::Unsafe | Error::File(_)) => {
                self.set_aside_at(deleting, aside)?;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let subset = actual.0.iter().all(|(path, stamp)| {
            tree.0
                .get(path)
                .is_some_and(|expected| expected.is_none() == stamp.is_none())
        });
        if subset {
            self.remove_deleted(deleting, &actual, aside)
        } else {
            self.set_aside_at(deleting, aside)?;
            Ok(())
        }
    }

    /// # Errors
    ///
    /// Refuses an empty, damaged or linked source, a taken name or a folder another operation uses.
    pub fn copy(&self, from: Source<'_>, name: Option<&str>) -> SetResult<NamedSet> {
        let _held = self.enter()?;
        self.recover()?;
        let source = self.source_data(&from)?;
        let chosen = match name {
            Some(name) => {
                self.check_name(name, None)?;
                name.to_owned()
            }
            None => self.auto_name(&format!("{} copy", source.label), None)?,
        };
        let new = self.begin_numbered_job()?;
        let copied = Tree::copy(&self.disk, &source.path, &new.files)?;
        if copied != source.tree {
            return Err(Error::Integrity.into());
        }
        let published =
            self.publish_named(&new.staged, new.number, chosen, NamedSource::Copy, copied)?;
        self.clear_work(&new.work)?;
        Ok(published)
    }

    /// # Errors
    ///
    /// Refuses an invalid or taken name and a set that changed or cannot be read.
    pub fn rename(&self, named: &NamedSet, name: &str) -> SetResult<NamedSet> {
        let _held = self.enter()?;
        self.recover()?;
        let fresh = self.lookup_named(named)?;
        self.check_name(name, Some(fresh.number))?;
        let path = fresh.directory.join(RECORD);
        let (saved, old_digest) = self.disk.load::<NamedRecord>(&path)?;
        if old_digest != fresh.digest || !saved.valid(self.id(), fresh.number) {
            return Err(Error::Integrity.into());
        }
        if saved.name == name {
            return Ok(fresh);
        }
        let mut record = saved;
        name.clone_into(&mut record.name);
        let bytes = serde_json::to_vec(&record).map_err(|_| Error::Integrity)?;
        let new_digest = hash_bytes(&bytes);
        let work = self.begin_job(Op::Rename {
            number: fresh.number,
            old: old_digest,
            new: new_digest,
        })?;
        let temp = work.join(RECORD);
        let written = self.disk.record(&temp, &record)?;
        if written != new_digest {
            return Err(Error::Integrity.into());
        }
        self.disk.replace_file(&temp, &path)?;
        let (final_record, final_digest) = self.disk.load::<NamedRecord>(&path)?;
        if final_digest != new_digest || final_record.name != name {
            return Err(Error::Integrity.into());
        }
        self.clear_work(&work)?;
        let mut updated = fresh;
        name.clone_into(&mut updated.name);
        updated.digest = final_digest;
        Ok(updated)
    }

    /// # Errors
    ///
    /// Refuses a set that changed, a destination that cannot hold it or a failed replacement.
    pub fn move_named(&self, named: &NamedSet, to: Destination, build: &Build) -> SetResult<()> {
        let _held = self.enter()?;
        self.recover()?;
        build.validate()?;
        let fresh = self.lookup_named(named)?;
        let tree = fresh.verify(&self.disk, self.id())?;
        if !tree.progress() {
            return Err(Error::Empty.into());
        }
        let mut target = self.clone();
        target.set.private = matches!(to, Destination::Own);
        target.set.build.clone_from(&build.id);
        target.validate(build)?;
        target.replace(
            &fresh.contents(),
            &tree,
            Origin::Named {
                number: fresh.number,
                digest: fresh.digest,
                build,
            },
        )?;
        Ok(())
    }

    /// Whether the destination a move goes to holds progress now.
    ///
    /// # Errors
    ///
    /// Refuses while a game runs or the destination cannot be read.
    pub fn destination_has_progress(&self, to: Destination, build: &Build) -> SetResult<bool> {
        let _held = self.enter()?;
        self.recover()?;
        build.validate()?;
        let mut target = self.clone();
        target.set.private = matches!(to, Destination::Own);
        target.set.build.clone_from(&build.id);
        target.validate(build)?;
        Ok(target.active()?.is_some_and(|tree| tree.progress()))
    }

    /// # Errors
    ///
    /// Refuses a set the list no longer holds or a folder that cannot be read without links.
    pub fn delete_named(&self, named: &NamedSet) -> SetResult<()> {
        let _held = self.enter()?;
        self.recover()?;
        let fresh = self.lookup_named(named)?;
        let path = fresh.directory;
        let tree = Tree::read(&self.disk, &path)?;
        let work = self.begin_job(Op::DeleteNamed {
            number: fresh.number,
            tree: tree.clone(),
        })?;
        let deleting = work.join(DELETING);
        self.disk.rename(&path, &deleting)?;
        self.remove_deleted(&deleting, &tree, &format!("named-{}", fresh.number))?;
        self.clear_work(&work)?;
        Ok(())
    }

    /// Deletes a build's own set and ends that build's separate choice in this data folder. A
    /// stop before the caller saves the settings leaves the record the next opening ends the
    /// choice from.
    ///
    /// # Errors
    ///
    /// Refuses a stale settings selection, a missing set or a folder that cannot be read without
    /// links.
    pub fn delete_own_set(&self, build: &Build, settings: &mut Settings) -> SetResult<()> {
        let _held = self.enter()?;
        self.recover()?;
        if build.id.as_deref().is_some_and(|id| !super::valid_id(id)) {
            return Err(Error::Unsafe.into());
        }
        let same_folder = match (settings.data_folder.as_deref(), self.chosen.as_deref()) {
            (None, None) => true,
            (Some(now), Some(opened)) => self.data.is_at(now) && self.data.is_at(opened),
            _ => false,
        };
        if !same_folder
            || settings.game_folder.as_ref() != Some(&self.game)
            || settings.game_exe.as_ref() != Some(&self.exe)
        {
            return Err(Error::Changed.into());
        }
        let key = super::key(build.id.as_deref());
        let root = self.base().join("sets").join(&key);
        if self.disk.missing(&root)?.is_some() || !self.disk.directory(&root)? {
            return Err(Error::Changed.into());
        }
        let tree = Tree::read(&self.disk, &root)?;
        let title = format!("{:08X}", self.id());
        let title_path = Path::new(&title);
        let has_progress = tree.0.iter().any(|(path, stamp)| {
            stamp.is_some()
                && path.strip_prefix(title_path).is_ok_and(|relative| {
                    relative.starts_with("saves") && relative != Path::new("saves")
                })
        });
        if !has_progress {
            return Err(Error::Changed.into());
        }
        let work = self.begin_job(Op::DeleteOwn {
            build: build.id.clone(),
            tree: tree.clone(),
        })?;
        self.write_ended(build.id.as_deref())?;
        let deleting = work.join(DELETING);
        self.disk.rename(&root, &deleting)?;
        self.remove_deleted(&deleting, &tree, &format!("own-{key}"))?;
        self.clear_work(&work)?;
        settings.end_private_saves(self.data.path(), self.id(), build.id.as_deref());
        Ok(())
    }
}
