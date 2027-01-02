//! Named save sets a build never plays, and the records of the work on them.
//!
//! A named set lies in `save-store/<title>/named/<number>/`, its `record.json` beside its `files/`
//! folder. The number is taken from `named/next.json` and never reused. A stop leaves either the
//! old sets or the new one, and the work folder's `job.json` tells the next opening what to clean
//! by its record alone. A build's own set goes by the same record, and `ended/<key>.json` stays
//! beside it until the next opening has ended that build's separate choice.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

use super::store::{held, moved};
use super::switch::Origin;
use super::tree::{Disk, Tree};
use super::{Build, Destination, Error, Saves, Set, SetError, SetResult, Settings, Sha256, Source};
use crate::engine::fetch::unpack::folded;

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
pub(super) const DELETING: &str = "deleting";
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
    /// For a copy, the name of the set or backup it was copied from; `None` for an import and for
    /// a record written before the field existed.
    pub origin: Option<String>,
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
            || saved.origin != self.origin
        {
            return Err(Error::Integrity);
        }
        saved.files.verify(disk, &self.directory.join(FILES))?;
        Ok(saved.files)
    }

    /// The tree a removal of this set's folder goes by: its record and the files it names, whether
    /// they are there or not.
    fn folder_tree(&self, disk: &Disk) -> super::Result<Tree> {
        let (saved, digest, length) =
            disk.load_stamped::<NamedRecord>(&self.directory.join(RECORD))?;
        if digest != self.digest {
            return Err(Error::Changed);
        }
        Ok(saved.files.in_folder(FILES, RECORD, length, digest))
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
    /// The name of the set or backup a copy came from; empty for an import and for records written
    /// before the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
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
            && self.origin.as_deref().is_none_or(valid_name)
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Op {
    Copy {
        number: u32,
    },
    Import {
        number: u32,
    },
    Rename,
    DeleteNamed {
        number: u32,
        tree: Tree,
        /// The set a move put its files into: they go only while that one holds them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moved: Option<Set>,
    },
    DeleteOwn {
        build: Option<String>,
        tree: Tree,
    },
    DeleteBackup {
        name: String,
        tree: Tree,
    },
    Export {
        #[serde(with = "crate::engine::state::path_bytes")]
        temporary: PathBuf,
    },
    /// An export whose finished temporary is copied to the chosen name, where no file was.
    ExportCopy {
        #[serde(with = "crate::engine::state::path_bytes")]
        temporary: PathBuf,
        #[serde(with = "crate::engine::state::path_bytes")]
        copy: PathBuf,
    },
}

/// A named set given its place by [`Saves::publish_named`].
pub(super) enum Published {
    /// Read back whole from its place.
    Whole(NamedSet),
    /// In its place, but another program held what the last look needed, with that refusal: the job
    /// stays for the next look to judge it.
    Held(NamedSet, io::Error),
}

/// What a new set's place holds after its job.
enum Created {
    /// The whole set is there.
    Whole(NamedSet),
    /// No set is there: it never came, or it was not whole and went to `set-aside/`.
    None,
    /// Another program holds it; the next look tries again.
    Held,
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

/// A folder a delete takes out of the store.
struct Doomed<'a> {
    place: PathBuf,
    /// Its name in `set-aside/`, should it go there.
    aside: String,
    tree: &'a Tree,
    /// The live saves that must still hold a file of it before that file goes.
    moved_to: Option<PathBuf>,
}

fn known_build(build: Option<&str>) -> bool {
    build.is_none_or(super::valid_id)
}

fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Whether `ch` is a character no reader can see: whitespace, a control, or a zero-width or
/// formatting character with no glyph of its own.
fn invisible(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

/// Whether a set name has at least one character a person can see.
pub(crate) fn has_visible_name(name: &str) -> bool {
    name.chars().any(|ch| !invisible(ch))
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(hidden)
        && has_visible_name(name)
}

fn parse_number(name: &str) -> Option<u32> {
    if name.is_empty() || name.starts_with('0') || !name.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number: u32 = name.parse().ok()?;
    (number > 0).then_some(number)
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
        origin: saved.origin,
        number,
        directory: directory.to_owned(),
        digest,
    })
}

/// The ended record at `path`, when it names `title` and its own build's key names the file. An
/// error says that another program holds it, which tells nothing about what it holds.
fn read_ended(disk: &Disk, path: &Path, title: u32) -> io::Result<Option<Ended>> {
    let Some(stem) = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".json"))
    else {
        return Ok(None);
    };
    let record = match disk.load::<Ended>(path) {
        Ok((record, _)) => record,
        Err(Error::File(error)) if held(&error) => return Err(error),
        Err(_) => return Ok(None),
    };
    let own = record.format == ENDED_FORMAT
        && record.title == title
        && known_build(record.build.as_deref())
        && super::key(record.build.as_deref()) == stem;
    Ok(own.then_some(record))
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
            let Ok(Some(record)) = read_ended(&disk, &path, title) else {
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
            if !has_visible_name(&prefix) {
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

    pub(super) fn begin_job(&self, op: Op) -> super::Result<PathBuf> {
        self.disk.ensure(&self.base())?;
        let work = self.free(&self.base(), WORK)?;
        self.disk.create(&work)?;
        let job = Job {
            format: JOB_FORMAT,
            title: self.id(),
            op,
        };
        self.disk.record(&work.join(JOB), &job)?;
        Ok(work)
    }

    /// Records in the job under way what it does from here on: the number an import's staged set
    /// takes once its files are verified, or the place an export copies its archive to.
    pub(super) fn set_op(&self, work: &Path, op: Op) -> super::Result<()> {
        let job = Job {
            format: JOB_FORMAT,
            title: self.id(),
            op,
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
        origin: Option<String>,
        files: Tree,
    ) -> SetResult<Published> {
        let record = NamedRecord {
            format: FORMAT,
            title: self.id(),
            number,
            name,
            seconds: now_seconds()?,
            source,
            origin,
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
        let checked = read_named_at(&self.disk, &target, self.id(), number).and_then(|set| {
            if set.digest != digest {
                return Err(Error::Integrity);
            }
            set.verify(&self.disk, self.id())?;
            Ok(set)
        });
        match checked {
            Ok(set) => Ok(Published::Whole(set)),
            // The set is in its place and was judged whole before the move: another program
            // holding a file leaves the last look to the next one, not a failed import.
            Err(Error::File(error)) if held(&error) => {
                let mut set = staged_set;
                set.directory = target;
                Ok(Published::Held(set, error))
            }
            Err(error) => Err(error.into()),
        }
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

    /// The one road of every delete, a moved named set's included: what can be refused is asked,
    /// the job is recorded, the folder leaves its place whole, and [`Self::end_delete`] removes it
    /// there by its record, in this call or at the next look.
    pub(super) fn delete(&self, op: &Op) -> super::Result<()> {
        let doomed = self.doomed(op)?;
        self.disk
            .removable(&doomed.place, doomed.tree)
            .map_err(removal_error)?;
        let work = self.begin_job(op.clone())?;
        if let Op::DeleteOwn { build, .. } = op {
            self.write_ended(build.as_deref())?;
        }
        self.disk
            .rename(&doomed.place, &work.join(DELETING))
            .map_err(removal_error)?;
        match self.end_delete(&work, &doomed)? {
            None => Ok(()),
            Some(Error::File(error)) => Err(Error::Left(error)),
            Some(error) => Err(error),
        }
    }

    /// The folder a delete's job names. A record that names none is refused.
    fn doomed<'a>(&self, op: &'a Op) -> super::Result<Doomed<'a>> {
        let base = self.base();
        let (place, aside, tree, moved) = match op {
            Op::DeleteNamed {
                number,
                tree,
                moved,
            } if *number > 0
                && moved.as_ref().is_none_or(|set| {
                    set.title == self.id() && known_build(set.build.as_deref())
                }) =>
            {
                (
                    base.join(NAMED).join(number.to_string()),
                    format!("named-{number}"),
                    tree,
                    moved.as_ref(),
                )
            }
            Op::DeleteOwn { build, tree } if known_build(build.as_deref()) => {
                let key = super::key(build.as_deref());
                (
                    base.join("sets").join(&key),
                    format!("own-{key}"),
                    tree,
                    None,
                )
            }
            // A backup's name is longer than a version's may be, so it is judged as any one name.
            Op::DeleteBackup { name, tree } if super::archive::check_component(name).is_ok() => {
                (base.join("backups").join(name), name.clone(), tree, None)
            }
            Op::DeleteNamed { .. }
            | Op::DeleteOwn { .. }
            | Op::DeleteBackup { .. }
            | Op::Copy { .. }
            | Op::Import { .. }
            | Op::Rename
            | Op::Export { .. }
            | Op::ExportCopy { .. } => return Err(Error::Recovery),
        };
        Ok(Doomed {
            place,
            aside,
            tree,
            moved_to: moved.map(|set| set.path(self.data.path())),
        })
    }

    /// Removes what a delete's job took to its work folder and ends the job. What is not the
    /// recorded set any more goes whole to `set-aside/`. A refusal is handed back: what is left of
    /// a set then lies in its old place again, or waits in the work folder for the next look when
    /// it was moved into play or cannot go back.
    fn end_delete(&self, work: &Path, doomed: &Doomed<'_>) -> super::Result<Option<Error>> {
        let deleting = work.join(DELETING);
        let removed = self
            .disk
            .remove_tree(&deleting, doomed.tree, |relative, stamp| {
                let Some(live) = &doomed.moved_to else {
                    return true;
                };
                // The set's own record has no other place.
                relative.strip_prefix(FILES).map_or(true, |file| {
                    self.disk
                        .stamp(&live.join(file))
                        .is_ok_and(|now| now == *stamp)
                })
            });
        let refusal = match removed {
            Ok(true) => None,
            Ok(false) | Err(Error::Changed | Error::Integrity | Error::Unsafe) => {
                // Nothing of it went, and the live saves are not these any more: it stays a set.
                let stays = doomed.moved_to.is_some()
                    && doomed.tree.verify(&self.disk, &deleting).is_ok()
                    && self.disk.rename(&deleting, &doomed.place).is_ok();
                if stays {
                    None
                } else {
                    self.set_aside_at(&deleting, &doomed.aside).err()
                }
            }
            Err(Error::File(error)) => Some(Error::File(error)),
            Err(error) => return Err(error),
        };
        if refusal.is_some()
            && (doomed.moved_to.is_some()
                || self.disk.rename(&deleting, &doomed.place).is_err()
                    && self.set_aside_at(&deleting, &doomed.aside).is_err())
        {
            return Ok(refusal);
        }
        self.clear_work(work)?;
        Ok(refusal)
    }

    /// What a new set's place holds after its job: the whole set, none, or one another program
    /// holds for the next look. A set that is there and not whole goes to `set-aside/`.
    fn recover_created(&self, number: u32) -> super::Result<Created> {
        let target = self.base().join(NAMED).join(number.to_string());
        if number == 0 || self.disk.missing(&target)?.is_some() {
            return Ok(Created::None);
        }
        let set = match read_named_at(&self.disk, &target, self.id(), number) {
            Ok(set) => set,
            Err(Error::File(error)) if held(&error) => return Ok(Created::Held),
            Err(Error::Changed | Error::Integrity | Error::Unsafe | Error::File(_)) => {
                return self.set_aside_created(number, &target);
            }
            Err(error) => return Err(error),
        };
        match set.verify(&self.disk, self.id()) {
            Ok(_) => Ok(Created::Whole(set)),
            Err(Error::File(error)) if held(&error) => Ok(Created::Held),
            Err(Error::Changed | Error::Integrity | Error::Unsafe | Error::File(_)) => {
                self.set_aside_created(number, &target)
            }
            Err(error) => Err(error),
        }
    }

    /// Puts a new set that is there and not whole in `set-aside/`. `Held` says the move was
    /// refused by a held or unsafe entry, so the next look tries again.
    fn set_aside_created(&self, number: u32, target: &Path) -> super::Result<Created> {
        let aside = moved(self.set_aside_at(target, &format!("named-{number}")))?;
        Ok(if aside { Created::None } else { Created::Held })
    }

    /// Ends a move: the named set goes while the live saves in `to` hold every one of its `files`.
    /// Otherwise it is the only place that still has them and stays in the list, as it does when
    /// its removal is refused.
    pub(super) fn drop_moved(
        &self,
        named: &NamedMove,
        files: &Tree,
        to: &Set,
    ) -> super::Result<()> {
        let path = self.base().join(NAMED).join(named.number.to_string());
        if self.disk.missing(&path)?.is_some() {
            return Ok(());
        }
        let set = match read_named_at(&self.disk, &path, self.id(), named.number) {
            Ok(set) if set.digest == named.digest => set,
            // Another program made it something else: no longer the set that was moved.
            Ok(_) | Err(Error::Integrity | Error::Unsafe) => return Ok(()),
            Err(error) => return Err(error),
        };
        let live = Tree::read(&self.disk, &to.path(self.data.path()));
        if !live.is_ok_and(|live| files.within(&live)) {
            return Ok(());
        }
        self.delete(&Op::DeleteNamed {
            number: named.number,
            tree: set.folder_tree(&self.disk)?,
            moved: Some(to.clone()),
        })
    }

    /// The record that a build's own set was deleted, kept until the next opening ends its
    /// separate choice when the settings were not saved before the stop. Written new beside it
    /// and renamed into place, so a stop leaves no record or a whole one.
    fn write_ended(&self, build: Option<&str>) -> super::Result<()> {
        let ended = self.base().join(ENDED);
        self.disk.ensure(&ended)?;
        let record = Ended {
            format: ENDED_FORMAT,
            title: self.id(),
            build: build.map(str::to_owned),
        };
        let path = ended.join(format!("{}.json", super::key(build)));
        let temp = path.with_extension("new");
        self.disk.remove_file(&temp)?;
        self.disk.record(&temp, &record)?;
        self.disk.replace_file(&temp, &path)?;
        Ok(())
    }

    /// Removes ended records that have nothing left to do at the next opening: one that cannot be
    /// read, one whose build's set is back in place, or one the settings no longer choose. A
    /// record whose choice the settings may still hold waits for the next opening to end it, and
    /// so does one that cannot be read or removed now: none of them ever fails an opening.
    fn clean_ended(&self) {
        let ended = self.base().join(ENDED);
        for path in self.disk.children(&ended).unwrap_or_default() {
            let keep = match read_ended(&self.disk, &path, self.id()) {
                Ok(Some(record)) => {
                    let root = self
                        .base()
                        .join("sets")
                        .join(super::key(record.build.as_deref()));
                    let root_present = !matches!(self.disk.stat(&root), Ok(None));
                    let choice_private = self.private_choices.iter().any(|(title, build)| {
                        *title == self.id() && build.as_deref() == record.build.as_deref()
                    });
                    !root_present && choice_private
                }
                Ok(None) => false,
                Err(_unreadable) => true,
            };
            if !keep {
                drop(self.disk.remove_file(&path));
            }
        }
        if self.disk.children(&ended).is_ok_and(|left| left.is_empty()) {
            drop(self.disk.remove_empty(&ended));
        }
    }

    /// Ends the jobs a stop left, each by its own record. Returns whether there was one.
    pub(super) fn recover_named(&self) -> super::Result<bool> {
        self.clean_ended();
        let left = self.left_work(WORK)?;
        for work in &left {
            self.recover_job(work)?;
        }
        Ok(!left.is_empty())
    }

    /// The job record a work folder holds, or `None` when it is another program's to keep or was
    /// already dealt with. A record cut short with nothing else in the folder clears it; one that
    /// cannot be read beside other files puts the whole work folder in `set-aside/`.
    fn load_job(&self, work: &Path) -> super::Result<Option<Job>> {
        let job = match self.disk.load::<Job>(&work.join(JOB)) {
            Ok((job, _)) if job.format == JOB_FORMAT && job.title == self.id() => job,
            Ok(_) => return Err(Error::Recovery),
            // Another program holds the record: the next look tries again.
            Err(Error::File(error)) if held(&error) => return Ok(None),
            Err(Error::Changed | Error::Integrity | Error::Unsafe) => {
                // A stop before the record was whole left nothing beside it. Anything else here
                // has lost the record that says what it is.
                let names = self.disk.children(work)?;
                if names.iter().all(|path| path.ends_with(JOB)) {
                    self.clear_work(work)?;
                } else {
                    moved(self.set_aside_at(work, WORK))?;
                }
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        Ok(Some(job))
    }

    fn recover_job(&self, work: &Path) -> super::Result<()> {
        let Some(job) = self.load_job(work)? else {
            return Ok(());
        };
        match &job.op {
            Op::Copy { number } | Op::Import { number } => {
                if matches!(self.recover_created(*number)?, Created::Held) {
                    return Ok(());
                }
            }
            Op::Export { temporary } => {
                if !super::archive::clean_temporary(temporary) {
                    return Ok(());
                }
            }
            Op::ExportCopy { temporary, copy } => {
                if !super::archive::clean_cut_copy(temporary, copy) {
                    return Ok(());
                }
            }
            // The set holds its old record or its new one, whole.
            Op::Rename => {}
            op @ (Op::DeleteNamed { .. } | Op::DeleteOwn { .. } | Op::DeleteBackup { .. }) => {
                return self.end_delete(work, &self.doomed(op)?).map(drop);
            }
        }
        self.clear_work(work)
    }

    /// Ends an import's job after it failed at some step: a set that already has its place is
    /// returned when whole or put in `set-aside/` when not, and `None` says no set is in the list.
    /// A set another program holds stays with its job for the next look to judge.
    pub(super) fn recover_import(&self, work: &Path) -> super::Result<Option<NamedSet>> {
        let Some(job) = self.load_job(work)? else {
            return Ok(None);
        };
        let Op::Import { number } = job.op else {
            return Err(Error::Recovery);
        };
        match self.recover_created(number)? {
            Created::Whole(set) => {
                // The set is in its place and whole: the import made it, whatever stopped it
                // after the move. A work folder that would not clear stays under its job.
                drop(self.clear_work(work));
                Ok(Some(set))
            }
            Created::None => {
                drop(self.clear_work(work));
                Ok(None)
            }
            Created::Held => Ok(None),
        }
    }

    /// # Errors
    ///
    /// Refuses an empty, damaged or linked source, a taken name or a folder another operation uses.
    pub fn copy(&self, from: Source<'_>, name: Option<&str>) -> SetResult<NamedSet> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        let source = self.source_data(&from)?;
        let chosen = match name {
            Some(name) => {
                self.check_name(name, None)?;
                name.to_owned()
            }
            None => self.auto_name(&format!("{} copy", source.label), None)?,
        };
        let new = self.begin_numbered_job().map_err(|error| match error {
            SetError::Saves(error) => super::at_store(&base, error),
            other => other,
        })?;
        let copied = Tree::copy(&self.disk, &source.path, &new.files)?;
        if copied != source.tree {
            return Err(self.disk.mismatch(&source.path).into());
        }
        let published = self
            .publish_named(
                &new.staged,
                new.number,
                chosen,
                NamedSource::Copy,
                Some(source.label),
                copied,
            )
            .map_err(|error| match error {
                SetError::Saves(error) => super::at_store(&base, error),
                other => other,
            })?;
        match published {
            Published::Whole(set) => {
                self.clear_work(&new.work)
                    .map_err(|error| super::at_store(&base, error))?;
                Ok(set)
            }
            // Nobody knows yet that the copy is whole, and a person may delete the original after a
            // success. The job stays for the next look to judge it.
            Published::Held(_, error) => Err(super::at_store(&base, Error::File(error))),
        }
    }

    /// # Errors
    ///
    /// Refuses an invalid or taken name and a set that changed or cannot be read.
    pub fn rename(&self, named: &NamedSet, name: &str) -> SetResult<NamedSet> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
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
        let work = self
            .begin_job(Op::Rename)
            .map_err(|error| super::at_store(&base, error))?;
        let temp = work.join(RECORD);
        let new_digest = self.disk.record(&temp, &record)?;
        self.disk.replace_file(&temp, &path)?;
        let (final_record, final_digest) = self.disk.load::<NamedRecord>(&path)?;
        if final_digest != new_digest || final_record.name != name {
            return Err(Error::Integrity.into());
        }
        self.clear_work(&work)
            .map_err(|error| super::at_store(&base, error))?;
        let mut updated = fresh;
        name.clone_into(&mut updated.name);
        updated.digest = final_digest;
        Ok(updated)
    }

    /// # Errors
    ///
    /// Refuses a set that changed, a destination that cannot hold it or a failed replacement.
    pub fn move_named(&self, named: &NamedSet, to: Destination, build: &Build) -> SetResult<()> {
        self.move_named_when(named, to, build, true)?;
        Ok(())
    }

    /// Moves `named` into `to`, under the same turn that asks whether the destination holds
    /// progress: with `overwrite` false it answers `false` and changes nothing when the
    /// destination has progress, so a question and the move cannot be parted by another writer.
    ///
    /// # Errors
    ///
    /// Refuses a set that changed, a destination that cannot hold it or a failed replacement.
    pub fn move_named_when(
        &self,
        named: &NamedSet,
        to: Destination,
        build: &Build,
        overwrite: bool,
    ) -> SetResult<bool> {
        let guard = (!overwrite).then_some(Tree::progress as fn(&Tree) -> bool);
        self.move_named_guarded(named, to, build, guard)
    }

    /// As [`move_named_when`], answering `false` and changing nothing when the destination
    /// holds a story slot at the moment of the replacement.
    pub(crate) fn move_named_without_story_slot(
        &self,
        named: &NamedSet,
        to: Destination,
        build: &Build,
    ) -> SetResult<bool> {
        self.move_named_guarded(named, to, build, Some(Tree::has_story_slot))
    }

    fn move_named_guarded(
        &self,
        named: &NamedSet,
        to: Destination,
        build: &Build,
        guard: Option<fn(&Tree) -> bool>,
    ) -> SetResult<bool> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        let build = &self.with_repository(build);
        build.validate()?;
        let fresh = self.lookup_named(named)?;
        let tree = fresh.verify(&self.disk, self.id())?;
        if !tree.progress() {
            return Err(Error::Empty.into());
        }
        self.disk
            .removable(&fresh.directory, &Tree::read(&self.disk, &fresh.directory)?)
            .map_err(removal_error)?;
        let mut target = self.clone();
        target.set.private = matches!(to, Destination::Own);
        target.set.build.clone_from(&build.id);
        target.validate(build)?;
        let folder = target.title();
        let existing = match target.active() {
            Ok(tree) => tree,
            Err(error) if destination_block(&error) => {
                return Err(SetError::InSet { folder, error });
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(holds) = guard
            && existing.as_ref().is_some_and(holds)
        {
            return Ok(false);
        }
        match target.replace(
            &fresh.contents(),
            &tree,
            Origin::Named {
                number: fresh.number,
                digest: fresh.digest,
                build,
            },
        ) {
            Ok(()) => Ok(true),
            Err(error) if destination_block(&error) => Err(SetError::InSet { folder, error }),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether the destination a move goes to holds progress now.
    ///
    /// # Errors
    ///
    /// Refuses while a game runs or the destination cannot be read.
    pub fn destination_has_progress(&self, to: Destination, build: &Build) -> SetResult<bool> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        build.validate()?;
        let mut target = self.clone();
        target.set.private = matches!(to, Destination::Own);
        target.set.build.clone_from(&build.id);
        target.validate(build)?;
        Ok(target.active()?.is_some_and(|tree| tree.progress()))
    }

    /// Removes the chosen set from the list. A file that came into it or changed after its record
    /// keeps the set whole in `set-aside/`.
    ///
    /// # Errors
    ///
    /// Refuses a set the list no longer holds, a folder that cannot be read without links, or
    /// one whose files cannot be removed now.
    pub fn delete_named(&self, named: &NamedSet) -> SetResult<()> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        let fresh = self.lookup_named(named)?;
        let recorded = fresh.folder_tree(&self.disk)?;
        let Some(tree) = recorded.left_at(&self.disk, &fresh.directory)? else {
            return Ok(self.set_aside_at(&fresh.directory, &format!("named-{}", fresh.number))?);
        };
        Ok(self.delete(&Op::DeleteNamed {
            number: fresh.number,
            tree,
            moved: None,
        })?)
    }

    /// Deletes a build's own set and ends that build's separate choice in this data folder. A
    /// stop before the caller saves the settings leaves the record the next opening ends the
    /// choice from; that record stays until settings without the choice are saved.
    ///
    /// # Errors
    ///
    /// Refuses a stale settings selection, a missing set, a folder that cannot be read without
    /// links, or one whose files cannot be removed now.
    pub fn delete_own_set(&self, build: &Build, settings: &mut Settings) -> SetResult<()> {
        self.delete_own_set_checked(build, None, settings)
    }

    /// As [`Self::delete_own_set`], refusing a set whose tree is no longer the one the receipt
    /// names.
    ///
    /// # Errors
    ///
    /// As [`Self::delete_own_set`], and [`Error::Changed`] when the set's tree changed.
    pub fn delete_own_set_at(
        &self,
        build: &Build,
        identity: &str,
        settings: &mut Settings,
    ) -> SetResult<()> {
        self.delete_own_set_checked(build, Some(identity), settings)
    }

    fn delete_own_set_checked(
        &self,
        build: &Build,
        identity: Option<&str>,
        settings: &mut Settings,
    ) -> SetResult<()> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        if !known_build(build.id.as_deref()) {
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
        let root = self
            .base()
            .join("sets")
            .join(super::key(build.id.as_deref()));
        if self.disk.missing(&root)?.is_some() || !self.disk.directory(&root)? {
            return Err(Error::Changed.into());
        }
        let tree = Tree::read(&self.disk, &root)?;
        if let Some(identity) = identity
            && tree.digest()?.to_string() != identity
        {
            return Err(Error::Changed.into());
        }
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
        let deleted = self.delete(&Op::DeleteOwn {
            build: build.id.clone(),
            tree,
        });
        if let Err(error) = deleted {
            // A refusal after the set left its place ends the choice too, so the build plays the
            // shared saves again; one that put the set back leaves the choice as it was.
            if !matches!(self.disk.missing(&root), Ok(Some(_))) {
                return Err(error.into());
            }
            settings.end_private_saves(self.data.path(), self.id(), build.id.as_deref());
            return Err(error.into());
        }
        settings.end_private_saves(self.data.path(), self.id(), build.id.as_deref());
        Ok(())
    }
}

/// Whether `error` is the destination set refusing a move into it rather than the named set it
/// comes from. A failed rollback or cleanup keeps its own sentence.
fn destination_block(error: &Error) -> bool {
    error.interrupted().is_none()
        && matches!(error, Error::Unsafe | Error::Removal(_) | Error::File(_))
}

/// A refusal to remove: says which file could not be removed and why.
pub(super) fn removal_error(error: Error) -> Error {
    match error {
        Error::File(source) => Error::Removal(source),
        other => other,
    }
}
