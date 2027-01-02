//! What a complete version holds, written beside its files before the version takes its place.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
#[cfg(any(target_os = "linux", windows))]
use std::time::SystemTime;

use aws_lc_rs::digest;
use serde::{Deserialize, Serialize};

use super::{Existing, FetchError, Job, Kind, Reporter, Step, on_disk, system};

/// The folder of a version that holds what its maker packed. The record lies beside it, where no
/// packed file can have its name.
pub(super) const FILES_FOLDER: &str = "files";
const RECORD_FILE: &str = "record.json";
const BLOCK: usize = 128 * 1024;

/// A SHA-256, read from and shown as 64 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Sha256([u8; 32]);

impl FromStr for Sha256 {
    type Err = ParseSha256Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
            return Err(ParseSha256Error);
        };
        let pairs: &[[u8; 2]; 32] = pairs.try_into().map_err(|_wrong_length| ParseSha256Error)?;
        let mut bytes = [0; 32];
        for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
            *byte = (digit(high)? << 4) | digit(low)?;
        }
        Ok(Self(bytes))
    }
}

fn digit(character: u8) -> Result<u8, ParseSha256Error> {
    match character {
        b'0'..=b'9' => Ok(character - b'0'),
        b'a'..=b'f' => Ok(character - b'a' + 10),
        b'A'..=b'F' => Ok(character - b'A' + 10),
        _ => Err(ParseSha256Error),
    }
}

impl TryFrom<String> for Sha256 {
    type Error = ParseSha256Error;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<[u8; 32]> for Sha256 {
    fn from(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl From<Sha256> for String {
    fn from(sha256: Sha256) -> Self {
        sha256.to_string()
    }
}

impl fmt::Display for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a SHA-256 is 64 hexadecimal digits")]
pub struct ParseSha256Error;

/// The SHA-256 of bytes that come in pieces.
pub(in crate::engine) struct Hasher(digest::Context);

impl Hasher {
    pub(in crate::engine) fn new() -> Self {
        Self(digest::Context::new(&digest::SHA256))
    }

    pub(in crate::engine) fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub(in crate::engine) fn finish(self) -> Sha256 {
        let mut bytes = [0; 32];
        bytes.copy_from_slice(self.0.finish().as_ref());
        Sha256(bytes)
    }
}

/// Reads to the end and gives each piece to `take`, with a buffer of fixed size.
pub(in crate::engine) fn read_pieces<E>(
    source: &mut dyn Read,
    read_error: impl Fn(io::Error) -> E,
    mut take: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut buffer = vec![0; BLOCK];
    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(read_error(error)),
        };
        take(&buffer[..count])?;
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Record {
    /// The SHA-256 of the file that was downloaded, and what was made of it.
    pub(super) sha256: Sha256,
    kind: Kind,
    /// Every entry by its name below the files folder; the tests of the fetch part read it where
    /// the system's files carry no modes.
    pub(super) entries: Vec<(OsString, Entry)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Entry {
    Folder,
    File {
        size: u64,
        sha256: Sha256,
        executable: bool,
    },
    Link {
        target: OsString,
    },
}

/// What a version holds, by its place below the files folder, in the archive's order: the order a
/// later read asks for the programs of a release.
#[derive(Debug, Default)]
pub(super) struct Entries {
    order: Vec<(PathBuf, Entry)>,
    at: BTreeMap<PathBuf, usize>,
}

impl Entries {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub(super) fn get(&self, name: &Path) -> Option<&Entry> {
        self.at.get(name).map(|&index| &self.order[index].1)
    }

    /// Puts `entry` at `name`: a later entry of the same name takes the place of the earlier one.
    pub(super) fn insert(&mut self, name: PathBuf, entry: Entry) {
        match self.at.get(&name) {
            Some(&index) => self.order[index].1 = entry,
            None => {
                self.at.insert(name.clone(), self.order.len());
                self.order.push((name, entry));
            }
        }
    }
}

impl<'a> IntoIterator for &'a Entries {
    type Item = (&'a PathBuf, &'a Entry);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (PathBuf, Entry)>,
        fn(&'a (PathBuf, Entry)) -> (&'a PathBuf, &'a Entry),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.order.iter().map(|(name, entry)| (name, entry))
    }
}

pub(super) fn write(
    version: &Path,
    kind: &Kind,
    sha256: Sha256,
    entries: Entries,
) -> Result<(), FetchError> {
    let record = Record {
        sha256,
        kind: kind.clone(),
        entries: entries
            .order
            .into_iter()
            .map(|(path, entry)| (path.into_os_string(), entry))
            .collect(),
    };
    let path = version.join(RECORD_FILE);
    let write = || -> io::Result<()> {
        let mut file = BufWriter::new(File::create(&path)?);
        serde_json::to_writer(&mut file, &record)?;
        file.flush()
    };
    write().map_err(|source| on_disk(&path, source))
}

/// The files a complete version holds, in the archive's order, by their place below its files
/// folder.
pub(crate) fn files_of(version: &Path) -> Option<Vec<PathBuf>> {
    Some(
        read(version)?
            .entries
            .into_iter()
            .filter_map(|(name, entry)| {
                matches!(entry, Entry::File { .. }).then(|| PathBuf::from(name))
            })
            .collect(),
    )
}

/// Whether the version was made from this very package, and on a check also whether everything
/// the package put there is still there unchanged. Files that came later do not count.
///
/// A record that is missing or cannot be read is an answer too: such a version is not complete.
pub(super) fn holds(
    version: &Path,
    job: &Job<'_>,
    existing: Existing,
    reporter: &mut Reporter<'_>,
) -> Result<bool, FetchError> {
    let Some(record) = made_from(version, job) else {
        return Ok(false);
    };
    match existing {
        Existing::Trust => Ok(true),
        Existing::Check => unchanged(&version.join(FILES_FOLDER), &record.entries, reporter),
    }
}

/// Whether every entry the record names is below the files folder as the record names it: a
/// folder, a file, or a link to the recorded target. A file that is gone counts for every kind; a
/// file of another size counts only for a program file, since a person may edit a settings or
/// text file a build shipped. Reads names and sizes, never a file's bytes.
pub(super) fn fits_record(version: &Path) -> bool {
    let Some(record) = read(version) else {
        return false;
    };
    let files = version.join(FILES_FOLDER);
    record.entries.iter().all(|(name, entry)| {
        let path = files.join(name);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            return false;
        };
        match entry {
            Entry::Folder => metadata.is_dir(),
            Entry::Link { target } => {
                fs::read_link(&path).is_ok_and(|found| found.as_os_str() == target)
            }
            Entry::File { size, .. } => {
                metadata.is_file() && (!program_file(name) || metadata.len() == *size)
            }
        }
    })
}

/// Whether a record's name is a program file, by its ending whatever the case: one whose bytes a
/// person does not edit.
fn program_file(name: &OsStr) -> bool {
    Path::new(name).extension().is_some_and(|ending| {
        let ending = ending.as_encoded_bytes();
        [
            b"exe".as_slice(),
            b"dll".as_slice(),
            b"so".as_slice(),
            b"asi".as_slice(),
        ]
        .into_iter()
        .any(|program| ending.eq_ignore_ascii_case(program))
    })
}

/// The version's record, when the version was made from this very package: the same kind, and
/// the same SHA-256 where the job has one to prove.
pub(super) fn made_from(version: &Path, job: &Job<'_>) -> Option<Record> {
    let record = read(version)?;
    let same_file = job.sha256.is_none_or(|sha256| record.sha256 == sha256);
    (same_file && record.kind == job.kind).then_some(record)
}

/// The record of a complete version.
pub(crate) fn read(version: &Path) -> Option<Record> {
    let file = File::open(version.join(RECORD_FILE)).ok()?;
    serde_json::from_reader(BufReader::new(file)).ok()
}

/// The places of the files and links the version's package put below its files folder; `None`
/// without a readable record, when nothing says whose a file is.
fn packed(version: &Path) -> Option<HashSet<PathBuf>> {
    let entries = read(version)?.entries.into_iter();
    let files = entries.filter(|(_, entry)| *entry != Entry::Folder);
    Some(files.map(|(name, _)| PathBuf::from(name)).collect())
}

/// A file that a person put into one of `folders`, places below the version's files folder. `None`
/// too without a readable record, which every version that starts has.
#[cfg(any(target_os = "linux", windows))]
pub(super) fn added(version: &Path, mut folders: Vec<PathBuf>) -> io::Result<Option<PathBuf>> {
    // Windows takes two spellings of a name for one.
    let spelled = |place: PathBuf| {
        if cfg!(windows) {
            PathBuf::from(super::unpack::folded(&place.to_string_lossy()))
        } else {
            place
        }
    };
    let Some(packed) = packed(version) else {
        return Ok(None);
    };
    let packed: HashSet<PathBuf> = packed.into_iter().map(spelled).collect();
    let files = version.join(FILES_FOLDER);
    let mut added = Vec::new();
    while let Some(place) = folders.pop() {
        let folder = files.join(&place);
        if !is_folder(&folder)? {
            continue;
        }
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let place = place.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                folders.push(place);
            } else if !packed.contains(&spelled(place)) {
                added.push(entry.path());
            }
        }
    }
    Ok(added.into_iter().min())
}

/// Whether the folder is an unpacking that was cut off. A version that [`remove_version`] takes away
/// loses its files folder before its record, so without both it is what is left of such a one.
pub(crate) fn is_cut_off(folder: &Path) -> io::Result<bool> {
    Ok(read(folder).is_none() && is_folder(&folder.join(FILES_FOLDER))?)
}

/// Deletes a version entry by entry, each file and link only as its record names it: what a person
/// put there stays, inside the files folder and beside it, also when it comes meanwhile, and so does
/// every file without a readable record. The record goes once nothing else is left, so that what a
/// cut-off call leaves is told apart by the next one.
pub(in crate::engine) fn remove_version(version: &Path) -> io::Result<()> {
    remove(version, &packed(version).unwrap_or_default())
}

/// As [`remove_version`], but a file or link of the package that is no longer as it was packed
/// stays too: a person can have put their own in its place.
#[cfg(any(target_os = "linux", windows))]
pub(in crate::engine) fn remove_unchanged(version: &Path) -> io::Result<()> {
    let mut packed = HashSet::new();
    if let Some(record) = read(version) {
        let written = fs::symlink_metadata(version.join(RECORD_FILE))?.modified()?;
        let files = version.join(FILES_FOLDER);
        for (name, entry) in record.entries {
            if is_as_packed(&files.join(&name), &entry, written)? {
                packed.insert(PathBuf::from(name));
            }
        }
    }
    remove(version, &packed)
}

/// Whether the file or link is still the one the record names. The record is `written` after every
/// file of its version, so only a file with a later time is read.
#[cfg(any(target_os = "linux", windows))]
fn is_as_packed(path: &Path, entry: &Entry, written: SystemTime) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(false);
        }
        found => found?,
    };
    match entry {
        Entry::Folder => Ok(false),
        Entry::Link { target } => {
            Ok(fs::read_link(path).is_ok_and(|found| found.as_os_str() == target))
        }
        Entry::File { size, sha256, .. } => {
            if !metadata.is_file() || metadata.len() != *size {
                return Ok(false);
            }
            if metadata.modified()? <= written {
                return Ok(true);
            }
            let mut hasher = Hasher::new();
            read_pieces(
                &mut File::open(path)?,
                |error| error,
                |piece| {
                    hasher.update(piece);
                    Ok(())
                },
            )?;
            Ok(hasher.finish() == *sha256)
        }
    }
}

/// Deletes what `packed` names below the files folder, then the record and the folder once nothing
/// else is left.
fn remove(version: &Path, packed: &HashSet<PathBuf>) -> io::Result<()> {
    let none_packed = HashSet::new();
    let mut is_clear = true;
    for entry in fs::read_dir(version)? {
        let entry = entry?;
        let name = entry.file_name();
        if entry.file_type()?.is_dir() {
            let packed = if name == FILES_FOLDER {
                packed
            } else {
                &none_packed
            };
            is_clear &= clear(&entry.path(), Path::new(""), packed)?;
        } else {
            is_clear &= name == RECORD_FILE;
        }
    }
    if !is_clear {
        return Ok(());
    }
    #[cfg(test)]
    fault::point()?;
    match super::remove_file_raw(&version.join(RECORD_FILE)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        Ok(()) | Err(_) => {}
    }
    remove_empty(version).map(drop)
}

/// Whether nothing is left of the folder `place` below `files`.
fn clear(files: &Path, place: &Path, packed: &HashSet<PathBuf>) -> io::Result<bool> {
    let folder = files.join(place);
    let mut is_empty = true;
    for entry in fs::read_dir(&folder)? {
        let entry = entry?;
        let place = place.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            is_empty &= clear(files, &place, packed)?;
        } else if packed.contains(&place) {
            #[cfg(test)]
            fault::point()?;
            super::remove_file_raw(&entry.path())?;
        } else {
            is_empty = false;
        }
    }
    Ok(is_empty && remove_empty(&folder)?)
}

/// Whether the folder is gone: something can have come into it since it was looked through.
fn remove_empty(folder: &Path) -> io::Result<bool> {
    #[cfg(test)]
    fault::point()?;
    match super::retry_in_use(folder, || fs::remove_dir(folder)) {
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
        removed => removed.map(|()| true),
    }
}

fn is_folder(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        found => Ok(found?.is_dir()),
    }
}

/// Looks at every name first, because a missing file is found at once that way, then reads the
/// files. A file that cannot be read counts as changed.
pub(super) fn unchanged(
    files: &Path,
    entries: &[(OsString, Entry)],
    reporter: &mut Reporter<'_>,
) -> Result<bool, FetchError> {
    let mut to_read = Vec::new();
    let mut total = 0_u64;
    for (name, entry) in entries {
        reporter.check_cancel()?;
        let path = files.join(name);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            return Ok(false);
        };
        let same = match entry {
            Entry::Folder => metadata.is_dir(),
            Entry::Link { target } => {
                fs::read_link(&path).is_ok_and(|found| found.as_os_str() == target)
            }
            Entry::File {
                size,
                sha256,
                executable,
            } => {
                total = total.saturating_add(*size);
                to_read.push((path, sha256));
                // A drive without Unix modes shows every file as executable, so a mark too many
                // is no change.
                metadata.is_file()
                    && metadata.len() == *size
                    && (!executable || system::is_executable(&metadata))
            }
        };
        if !same {
            return Ok(false);
        }
    }
    reporter.begin(Step::Checking, 0, total)?;
    let mut done = 0;
    for (path, expected) in to_read {
        let Some(found) = sha256_of(&path, &mut done, reporter)? else {
            return Ok(false);
        };
        if found != *expected {
            return Ok(false);
        }
    }
    reporter.finish()?;
    Ok(true)
}

/// The SHA-256 of the file at `path`, for a caller with no progress to show.
pub(in crate::engine) fn file_sha256(path: &Path) -> io::Result<Sha256> {
    let mut hasher = Hasher::new();
    read_pieces(
        &mut File::open(path)?,
        |error| error,
        |piece| {
            hasher.update(piece);
            Ok(())
        },
    )?;
    Ok(hasher.finish())
}

/// The SHA-256 of a file, or nothing when it cannot be read. `done` goes on from file to file.
pub(super) fn sha256_of(
    path: &Path,
    done: &mut u64,
    reporter: &mut Reporter<'_>,
) -> Result<Option<Sha256>, FetchError> {
    let Ok(mut file) = File::open(path) else {
        return Ok(None);
    };
    let mut hasher = Hasher::new();
    let read = read_pieces(
        &mut file,
        |_unreadable| None,
        |piece| {
            hasher.update(piece);
            *done = done.saturating_add(piece.len() as u64);
            reporter.advance(*done).map_err(Some)
        },
    );
    match read {
        Ok(()) => Ok(Some(hasher.finish())),
        Err(None) => Ok(None),
        Err(Some(error)) => Err(error),
    }
}

/// Lets a test act before each step that takes a version away: drop a file there, or end the call.
#[cfg(test)]
pub(in crate::engine) mod fault {
    use std::cell::RefCell;
    use std::io;

    type Act = Box<dyn FnMut() -> io::Result<()>>;

    thread_local! {
        pub(in crate::engine) static BEFORE: RefCell<Option<Act>> = const { RefCell::new(None) };
    }

    pub(in crate::engine) fn point() -> io::Result<()> {
        BEFORE.with_borrow_mut(|act| act.as_mut().map_or(Ok(()), |act| act()))
    }
}
