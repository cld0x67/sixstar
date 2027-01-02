//! The portable save archive and the safe reading of archives and folders.
//!
//! An archive holds `<title>/saves/...`, `<title>/storage/...` and `sixstar-saves.json` at its top.
//! Export writes it beside the chosen file under a temporary name, reads it back against the set and
//! only then gives it the chosen name. Import reads a zip or a folder through one bounded,
//! link-free check: every refusal is a kind of its own and nothing is written outside the work
//! folder.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::named::{FILES, NAMED, NamedSet, NamedSource, Op, Published, STAGED, valid_name};
use super::store::sharing_violation;
use super::tree::{Disk, Stamp, Tree};
use super::xbox;
use super::{Error, FileSeen, Saves, SetError, SetResult, Source, SourceProblem};
use crate::engine::fetch::record::Hasher;
use crate::engine::fetch::unpack::{ZipName, device_name, folded, zip_parts};

const FORMAT: u32 = 1;
const RECORD_NAME: &str = "sixstar-saves.json";
pub(crate) const MAX_ENTRIES: usize = 4096;
pub(crate) const MAX_UNPACKED: u64 = 96 << 20;
const MAX_ARCHIVE: u64 = 64 << 20;
const MAX_RECORD: u64 = 16 << 20;
const MAX_MANIFEST: u64 = 64 << 10;
const SGH_SIZE: usize = 296;
pub(crate) const MAX_FOLDERS: usize = 10;
const MAX_COMPONENT: usize = 255;
const MAX_SECONDS: u64 = 253_402_300_799;

/// Why an archive or a folder was not read as a save set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArchiveError {
    #[error("an archive entry leads upwards")]
    Traversal,
    #[error("an archive entry is an absolute path")]
    Absolute,
    #[error("an archive entry is a link")]
    Link,
    #[error("an archive entry is a special file")]
    Special,
    #[error("two archive entries have the same name ignoring case: {first} and {second}")]
    Duplicate { first: String, second: String },
    #[error("the archive holds two entries of the very same name")]
    Repeated,
    #[error("an archive entry has a Windows device name")]
    DeviceName,
    #[error("an archive entry name ends in a dot or a space")]
    Trailing,
    #[error("an archive entry name has a character Windows does not allow")]
    BadName,
    #[error("an archive entry is encrypted")]
    Encrypted,
    #[error("an archive entry uses an unsupported compression")]
    Compression,
    #[error("the archive has too many entries")]
    TooManyEntries,
    #[error("the archive is larger than its limit")]
    ArchiveTooLarge,
    #[error("an archive file or its total unpacked size is larger than the limit")]
    TooLarge,
    #[error("an archive path is deeper than ten folders")]
    TooDeep,
    #[error("an archive entry is a folder where a file belongs")]
    FolderAsFile,
    #[error("an archive entry is a file where a folder belongs")]
    FileAsFolder,
    #[error("the archive is damaged or not a zip file")]
    Corrupt,
    #[error("the archive record is not one this launcher wrote")]
    BadRecord,
    #[error("the archive record lists a file the archive does not have")]
    MissingMember,
    #[error("the archive holds a file the record does not list")]
    ExtraMember,
    #[error("an archive file has another size than its record")]
    SizeMismatch,
    #[error("an archive file has another SHA-256 than its record")]
    HashMismatch,
    #[error("the archive belongs to another title: {archive}, not {ours}")]
    WrongTitle { archive: String, ours: String },
    #[error("the archive does not hold a save set for this title")]
    Shape,
    #[error("the archive holds no saves")]
    NoSaves,
    #[error("an archive entry is not allowed at the top of the save set")]
    Unexpected,
    #[error("the save is still in PS5 format")]
    Ps5,
    #[error("the story slot {slot} is damaged or incomplete")]
    DamagedSlot { slot: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveRecord {
    format: u32,
    title: String,
    name: String,
    seconds: u64,
    files: BTreeMap<String, Stamp>,
}

enum Origin {
    Zip(usize),
    /// A file under the chosen folder, by its path from that folder.
    Folder(String),
    /// Bytes made here, such as a slot folder's list of names.
    Bytes(Vec<u8>),
}

struct Planned {
    path: String,
    size: u64,
    origin: Origin,
}

struct Plan {
    dirs: Vec<String>,
    files: Vec<Planned>,
    record: Option<ArchiveRecord>,
    /// Whether the story slots of a larp-shaped set must pass the checks after they are read.
    validate_slots: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Node {
    File,
    DirExplicit,
    DirImplicit,
}

struct Seen {
    path: String,
    node: Node,
}

#[derive(Default)]
struct PlanShape {
    seen: BTreeMap<String, Seen>,
    dirs: BTreeSet<String>,
    files: Vec<Planned>,
    total: u64,
    entries: usize,
}

impl PlanShape {
    fn new() -> Self {
        Self::default()
    }

    fn add(
        &mut self,
        parts: &[String],
        is_dir: bool,
        size: u64,
        origin: Option<Origin>,
    ) -> Result<(), ArchiveError> {
        for part in parts {
            check_component(part)?;
        }
        let folders = if is_dir {
            parts.len()
        } else {
            parts.len().saturating_sub(1)
        };
        if folders > MAX_FOLDERS {
            return Err(ArchiveError::TooDeep);
        }
        if !is_dir
            && (size > MAX_UNPACKED
                || self
                    .total
                    .checked_add(size)
                    .is_none_or(|sum| sum > MAX_UNPACKED))
        {
            return Err(ArchiveError::TooLarge);
        }
        self.entries = self
            .entries
            .checked_add(1)
            .ok_or(ArchiveError::TooManyEntries)?;
        // A folder that only a longer path names is made like any other.
        if self.entries.max(self.seen.len()) > MAX_ENTRIES {
            return Err(ArchiveError::TooManyEntries);
        }
        let mut prefix = String::new();
        for (index, part) in parts.iter().enumerate() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let key = folded(&prefix);
            let last = index + 1 == parts.len();
            if last {
                match self.seen.get_mut(&key) {
                    Some(existing) => {
                        if existing.path != prefix {
                            return Err(ArchiveError::Duplicate {
                                first: existing.path.clone(),
                                second: prefix.clone(),
                            });
                        }
                        match existing.node {
                            Node::DirExplicit => {
                                return Err(if is_dir {
                                    ArchiveError::Duplicate {
                                        first: prefix.clone(),
                                        second: prefix,
                                    }
                                } else {
                                    ArchiveError::FolderAsFile
                                });
                            }
                            Node::File => {
                                return Err(if is_dir {
                                    ArchiveError::FileAsFolder
                                } else {
                                    ArchiveError::Duplicate {
                                        first: prefix.clone(),
                                        second: prefix,
                                    }
                                });
                            }
                            Node::DirImplicit => {
                                if is_dir {
                                    existing.node = Node::DirExplicit;
                                    self.dirs.insert(prefix.clone());
                                    return Ok(());
                                }
                                return Err(ArchiveError::FolderAsFile);
                            }
                        }
                    }
                    None => {
                        let node = if is_dir {
                            Node::DirExplicit
                        } else {
                            Node::File
                        };
                        self.seen.insert(
                            key,
                            Seen {
                                path: prefix.clone(),
                                node,
                            },
                        );
                        if is_dir {
                            self.dirs.insert(prefix.clone());
                        } else {
                            self.total = self.total.saturating_add(size);
                            let origin = origin.ok_or(ArchiveError::Shape)?;
                            self.files.push(Planned {
                                path: prefix.clone(),
                                size,
                                origin,
                            });
                        }
                        return Ok(());
                    }
                }
            } else {
                match self.seen.get_mut(&key) {
                    Some(existing) => {
                        if existing.path != prefix {
                            return Err(ArchiveError::Duplicate {
                                first: existing.path.clone(),
                                second: prefix.clone(),
                            });
                        }
                        if existing.node == Node::File {
                            return Err(ArchiveError::FileAsFolder);
                        }
                    }
                    None => {
                        self.seen.insert(
                            key,
                            Seen {
                                path: prefix.clone(),
                                node: Node::DirImplicit,
                            },
                        );
                        self.dirs.insert(prefix.clone());
                    }
                }
            }
        }
        Ok(())
    }

    fn finish(mut self, record: Option<ArchiveRecord>) -> Plan {
        self.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Plan {
            dirs: self.dirs.into_iter().collect(),
            files: self.files,
            record,
            validate_slots: false,
        }
    }
}

fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

pub(super) fn check_component(part: &str) -> Result<(), ArchiveError> {
    if part.is_empty() || part == "." || part == ".." {
        return Err(if part == ".." {
            ArchiveError::Traversal
        } else {
            ArchiveError::BadName
        });
    }
    let normalized = folded(part);
    if part.len() > MAX_COMPONENT
        || part.chars().any(hidden)
        || normalized.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
    {
        return Err(ArchiveError::BadName);
    }
    if normalized.ends_with(['.', ' ']) {
        return Err(ArchiveError::Trailing);
    }
    let stem = normalized.split('.').next().unwrap_or_default().trim_end();
    if device_name(stem) {
        return Err(ArchiveError::DeviceName);
    }
    Ok(())
}

fn is_metadata(name: &str) -> bool {
    name == "__MACOSX" || name.starts_with("._") || name == ".DS_Store"
}

/// Whether any part of the title-relative path `text` is Mac metadata: dropped wherever it lies,
/// in a folder, in a zip and in an export alike.
fn metadata_path(text: &str) -> bool {
    text.split('/').any(is_metadata)
}

/// The launcher's own files at the top of the title's folder: left out of an import as settings
/// the launcher writes there.
fn is_launcher_file(name: &str) -> bool {
    matches!(name, "settings.ini" | "menu_style.ini" | "controls.ini")
}

/// Whether `name` is `saves` or `storage` in other letter case, which Windows takes for the same
/// folder: left out, its files would be missing from the new set without a word.
fn is_misspelt_part(name: &str) -> bool {
    ["saves", "storage"]
        .iter()
        .any(|part| name != *part && name.eq_ignore_ascii_case(part))
}

fn is_title_name(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn title_name(name: &str) -> Option<String> {
    is_title_name(name).then(|| name.to_owned())
}

fn path_from_slash(text: &str) -> PathBuf {
    let mut path = PathBuf::new();
    for part in text.split('/') {
        if !part.is_empty() {
            path.push(part);
        }
    }
    path
}

fn slash_path(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        parts.push(part.to_str()?.to_owned());
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn zip_error(error: zip::result::ZipError) -> SetError {
    match error {
        zip::result::ZipError::Io(error) if error.raw_os_error().is_some() => {
            Error::File(error).into()
        }
        _ => ArchiveError::Corrupt.into(),
    }
}

fn zip_write(error: zip::result::ZipError) -> Error {
    match error {
        zip::result::ZipError::Io(error) => Error::File(error),
        other => Error::File(io::Error::other(other)),
    }
}

fn classify_refusal(path: &Path) -> SetError {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return ArchiveError::Link.into();
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return ArchiveError::Link.into();
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            use std::os::unix::fs::MetadataExt;
            let kind = meta.file_type();
            if kind.is_fifo() || kind.is_socket() || kind.is_char_device() || kind.is_block_device()
            {
                return ArchiveError::Special.into();
            }
            if meta.is_file() && meta.nlink() > 1 {
                return ArchiveError::Link.into();
            }
        }
    }
    Error::Unsafe.into()
}

fn validate_record(record: &ArchiveRecord, our_title: u32) -> Result<(), ArchiveError> {
    if record.format != FORMAT || !valid_name(&record.name) || record.seconds > MAX_SECONDS {
        return Err(ArchiveError::BadRecord);
    }
    let ours = format!("{our_title:08X}");
    if record.title.len() != 8 || !record.title.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ArchiveError::BadRecord);
    }
    let theirs = u32::from_str_radix(&record.title, 16).map_err(|_| ArchiveError::BadRecord)?;
    if theirs != our_title {
        return Err(ArchiveError::WrongTitle {
            archive: record.title.clone(),
            ours,
        });
    }
    let mut folded_keys = BTreeSet::new();
    let mut total = 0_u64;
    for (key, stamp) in &record.files {
        if key.is_empty() || key.contains('\\') {
            return Err(ArchiveError::BadRecord);
        }
        let parts: Vec<&str> = key.split('/').collect();
        if parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return Err(ArchiveError::BadRecord);
        }
        for part in &parts {
            check_component(part).map_err(|_| ArchiveError::BadRecord)?;
        }
        if parts[0] != "saves" && parts[0] != "storage" {
            return Err(ArchiveError::BadRecord);
        }
        if parts.len().saturating_sub(1) > MAX_FOLDERS
            || stamp.bytes > MAX_UNPACKED
            || total
                .checked_add(stamp.bytes)
                .is_none_or(|sum| sum > MAX_UNPACKED)
        {
            return Err(ArchiveError::BadRecord);
        }
        total = total.saturating_add(stamp.bytes);
        if !folded_keys.insert(folded(key)) {
            return Err(ArchiveError::BadRecord);
        }
    }
    Ok(())
}

fn parse_record(bytes: &[u8], our_title: u32) -> SetResult<ArchiveRecord> {
    let record: ArchiveRecord =
        serde_json::from_slice(bytes).map_err(|_| ArchiveError::BadRecord)?;
    validate_record(&record, our_title)?;
    Ok(record)
}

fn check_record_plan(plan: &Plan, record: &ArchiveRecord) -> Result<(), ArchiveError> {
    let mut files: BTreeMap<&str, u64> = plan
        .files
        .iter()
        .map(|planned| (planned.path.as_str(), planned.size))
        .collect();
    for (key, stamp) in &record.files {
        match files.remove(key.as_str()) {
            None => return Err(ArchiveError::MissingMember),
            Some(size) if size != stamp.bytes => return Err(ArchiveError::SizeMismatch),
            Some(_) => {}
        }
    }
    if !files.is_empty() {
        return Err(ArchiveError::ExtraMember);
    }
    Ok(())
}

fn has_saves(plan: &Plan) -> bool {
    plan.files
        .iter()
        .any(|planned| planned.path.starts_with("saves/"))
}

/// The story slot folder `dir` is, when it lies where larp's tree keeps its slots:
/// `saves/<user>/<scid>/<slot folder>`.
fn story_slot_of(dir: &str) -> Option<xbox::SlotFolder<'_>> {
    let (parent, name) = dir.rsplit_once('/')?;
    let mut parts = parent.split('/');
    if parts.next() != Some("saves")
        || parts.next() != Some(xbox::USER_FOLDER)
        || !parts
            .next()
            .is_some_and(|title| title.eq_ignore_ascii_case(xbox::SCID))
        || parts.next().is_some()
    {
        return None;
    }
    xbox::slot_folder(name)
}

/// Whether a story slot folder is planned, even an empty one that the checks then name.
fn has_story_slot(plan: &Plan) -> bool {
    plan.dirs.iter().any(|dir| story_slot_of(dir).is_some())
}

fn has_any_save(plan: &Plan) -> bool {
    has_saves(plan) || has_story_slot(plan)
}

struct ZipItem {
    parts: Vec<String>,
    is_dir: bool,
    index: usize,
    size: u64,
}

#[derive(Clone)]
enum Blob {
    Zip { index: usize, size: u64 },
    Folder { rel: String, size: u64 },
}

impl Blob {
    fn size(&self) -> u64 {
        match self {
            Self::Zip { size, .. } | Self::Folder { size, .. } => *size,
        }
    }
}

enum SourceRef<'a> {
    Zip {
        archive: &'a mut ZipArchive<fs::File>,
        path: &'a Path,
    },
    Folder {
        disk: &'a Disk,
        root: &'a Path,
    },
}

impl SourceRef<'_> {
    fn with_reader<T>(
        &mut self,
        blob: &Blob,
        f: impl FnOnce(&mut dyn Read, u64) -> io::Result<T>,
    ) -> SetResult<T> {
        match self {
            Self::Zip { archive, path } => {
                let Blob::Zip { index, size } = blob else {
                    return Err(Error::Integrity.into());
                };
                let mut entry = archive
                    .by_index(*index)
                    .map_err(|error| zip_source_error(path, zip_error(error)))?;
                f(&mut entry, *size).map_err(|error| {
                    if error.raw_os_error().is_some() {
                        source_io_error(path, &error)
                    } else {
                        ArchiveError::Corrupt.into()
                    }
                })
            }
            Self::Folder { disk, root } => {
                let Blob::Folder { rel, size } = blob else {
                    return Err(Error::Integrity.into());
                };
                let full = root.join(path_from_slash(rel));
                let (mut file, found) = disk.open_read(&full).map_err(|error| match error {
                    Error::Unsafe => classify_refusal(&full),
                    Error::Changed | Error::Integrity => SetError::Source {
                        path: full.clone(),
                        problem: SourceProblem::Changed,
                    },
                    Error::File(error) => source_io_error(&full, &error),
                    other => other.into(),
                })?;
                if found != *size {
                    return Err(SetError::Source {
                        path: full,
                        problem: SourceProblem::Changed,
                    });
                }
                f(&mut file, *size).map_err(|error| source_io_error(&full, &error))
            }
        }
    }

    fn read_small(&mut self, blob: &Blob, limit: u64) -> SetResult<Option<Vec<u8>>> {
        let size = blob.size();
        if size > limit {
            return Ok(None);
        }
        let bytes = self.with_reader(blob, |reader, _size| {
            let mut bytes = Vec::new();
            reader.take(size).read_to_end(&mut bytes)?;
            Ok(bytes)
        })?;
        if bytes.len() as u64 != size {
            return Err(ArchiveError::Corrupt.into());
        }
        Ok(Some(bytes))
    }

    fn story(&mut self, blob: &Blob) -> SetResult<xbox::Story> {
        self.with_reader(blob, |reader, len| xbox::read_story(reader, len))
    }
}

struct SlotBlobs {
    label: String,
    data: Option<Blob>,
    header: Option<Blob>,
}

struct ValidSlot {
    slot: String,
    data: Blob,
    header: Blob,
}

fn damaged(label: &str) -> SetError {
    ArchiveError::DamagedSlot {
        slot: label.to_owned(),
    }
    .into()
}

fn validate_slot_folders(
    source: &mut SourceRef<'_>,
    slots: &[SlotBlobs],
) -> SetResult<Vec<ValidSlot>> {
    enum Checked {
        Damaged,
        Good { info: Box<xbox::StoryInfo> },
    }
    // The declared data sizes are held to the unpacked bound before any blob is read.
    let mut declared = 0_u64;
    for slot in slots {
        let Some(data) = &slot.data else {
            continue;
        };
        declared = declared
            .checked_add(data.size())
            .ok_or(ArchiveError::TooLarge)?;
        if data.size() > MAX_UNPACKED || declared > MAX_UNPACKED {
            return Err(ArchiveError::TooLarge.into());
        }
    }
    let mut outcomes = Vec::with_capacity(slots.len());
    for slot in slots {
        let Some(data) = &slot.data else {
            outcomes.push(Checked::Damaged);
            continue;
        };
        match source.story(data) {
            Ok(xbox::Story::Ps5) => return Err(ArchiveError::Ps5.into()),
            Ok(xbox::Story::Damaged) => outcomes.push(Checked::Damaged),
            Ok(xbox::Story::Valid(info)) => {
                if info.slot() == slot.label {
                    outcomes.push(Checked::Good { info });
                } else {
                    outcomes.push(Checked::Damaged);
                }
            }
            Err(error) => return Err(error),
        }
    }
    let mut valid = Vec::new();
    for (slot, outcome) in slots.iter().zip(outcomes) {
        let Checked::Good { info } = outcome else {
            return Err(damaged(&slot.label));
        };
        let Some(expected) = info.save_game_header() else {
            return Err(damaged(&slot.label));
        };
        let Some(header) = &slot.header else {
            return Err(damaged(&slot.label));
        };
        if header.size() != SGH_SIZE as u64 {
            return Err(damaged(&slot.label));
        }
        let Some(bytes) = source.read_small(header, SGH_SIZE as u64)? else {
            return Err(damaged(&slot.label));
        };
        if bytes.as_slice() != expected.as_slice() {
            return Err(damaged(&slot.label));
        }
        let Some(data) = &slot.data else {
            return Err(damaged(&slot.label));
        };
        valid.push(ValidSlot {
            slot: slot.label.clone(),
            data: data.clone(),
            header: header.clone(),
        });
    }
    Ok(valid)
}

enum ZipPayload {
    Larp {
        content: Vec<String>,
        strip: Vec<String>,
    },
    Slots {
        content: Vec<String>,
        slots_dir: Vec<String>,
    },
}

fn direct_children(items: &[ZipItem], prefix: &[String]) -> BTreeMap<String, bool> {
    let mut children: BTreeMap<String, bool> = BTreeMap::new();
    for item in items {
        if item.parts.len() <= prefix.len() || !item.parts.starts_with(prefix) {
            continue;
        }
        let name = &item.parts[prefix.len()];
        let is_dir = item.is_dir || item.parts.len() > prefix.len() + 1;
        let entry = children.entry(name.clone()).or_insert(false);
        *entry = *entry || is_dir;
    }
    children
}

fn zip_dirs(items: &[ZipItem]) -> BTreeSet<String> {
    let mut dirs = BTreeSet::new();
    for item in items {
        for len in 1..item.parts.len() {
            dirs.insert(item.parts[..len].join("/"));
        }
        if item.is_dir {
            dirs.insert(item.parts.join("/"));
        }
    }
    dirs
}

fn has_ps5_marker(parts: &[String]) -> bool {
    parts.windows(2).any(|pair| {
        pair[0].eq_ignore_ascii_case("sce_sys") && pair[1].eq_ignore_ascii_case("param.sfo")
    })
}

fn classify_zip(items: &[ZipItem], our_hex: &str) -> SetResult<ZipPayload> {
    let dirs = zip_dirs(items);
    let mut tops = BTreeSet::new();
    for item in items {
        let Some(first) = item.parts.first() else {
            continue;
        };
        if !is_title_name(first) {
            continue;
        }
        if !first.eq_ignore_ascii_case(our_hex) {
            return Err(ArchiveError::WrongTitle {
                archive: first.clone(),
                ours: our_hex.to_owned(),
            }
            .into());
        }
        if item.parts.len() == 1 && !item.is_dir {
            return Err(ArchiveError::FileAsFolder.into());
        }
        tops.insert(first.clone());
    }
    if tops.len() > 1 {
        let mut names = tops.into_iter();
        return Err(ArchiveError::Duplicate {
            first: names.next().unwrap_or_default(),
            second: names.next().unwrap_or_default(),
        }
        .into());
    }
    let mut titles = Vec::new();
    for dir in &dirs {
        let (_, name) = dir.rsplit_once('/').unwrap_or(("", dir.as_str()));
        if is_title_name(name) && dirs.contains(&format!("{dir}/saves")) {
            titles.push(name.to_owned());
        }
    }
    let mut ours = Vec::new();
    for name in titles {
        if name.eq_ignore_ascii_case(our_hex) {
            ours.push(name);
        } else {
            return Err(ArchiveError::WrongTitle {
                archive: name,
                ours: our_hex.to_owned(),
            }
            .into());
        }
    }
    if ours.len() > 1 {
        return Err(ArchiveError::Duplicate {
            first: ours[0].clone(),
            second: ours[1].clone(),
        }
        .into());
    }
    let find_marker = |prefix: &[String]| -> Option<ZipPayload> {
        let children = direct_children(items, prefix);
        if let Some((name, _)) = children
            .iter()
            .find(|(name, is_dir)| **is_dir && name.eq_ignore_ascii_case(our_hex))
        {
            let mut strip = prefix.to_vec();
            strip.push(name.clone());
            return Some(ZipPayload::Larp {
                content: prefix.to_vec(),
                strip,
            });
        }
        if children.get("saves").is_some_and(|is_dir| *is_dir) {
            return Some(ZipPayload::Larp {
                content: prefix.to_vec(),
                strip: prefix.to_vec(),
            });
        }
        if children
            .iter()
            .any(|(name, is_dir)| *is_dir && xbox::is_slot_name(name))
        {
            return Some(ZipPayload::Slots {
                content: prefix.to_vec(),
                slots_dir: prefix.to_vec(),
            });
        }
        if children.get("reconstructed").is_some_and(|is_dir| *is_dir) {
            let mut slots_dir = prefix.to_vec();
            slots_dir.push("reconstructed".to_owned());
            return Some(ZipPayload::Slots {
                content: prefix.to_vec(),
                slots_dir,
            });
        }
        None
    };
    if let Some(payload) = find_marker(&[]) {
        return Ok(payload);
    }
    let root = direct_children(items, &[]);
    let mut wrappers = Vec::new();
    for (name, is_dir) in root {
        if !is_dir {
            continue;
        }
        let prefix = vec![name.clone()];
        if find_marker(&prefix).is_some() {
            wrappers.push(name);
        }
    }
    if wrappers.len() == 1 {
        let prefix = vec![wrappers[0].clone()];
        if let Some(payload) = find_marker(&prefix) {
            return Ok(payload);
        }
    }
    Err(ArchiveError::Shape.into())
}

fn read_zip_record(
    archive: &mut ZipArchive<fs::File>,
    index: usize,
    our_title: u32,
) -> SetResult<ArchiveRecord> {
    let mut entry = archive.by_index(index).map_err(zip_error)?;
    if entry.size() > MAX_RECORD {
        return Err(ArchiveError::BadRecord.into());
    }
    let mut bytes = Vec::new();
    entry
        .by_ref()
        .take(MAX_RECORD + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| zip_error(zip::result::ZipError::Io(error)))?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(ArchiveError::BadRecord.into());
    }
    parse_record(&bytes, our_title)
}

fn take_zip_record(
    archive: &mut ZipArchive<fs::File>,
    items: &[ZipItem],
    prefixes: &[&[String]],
    our_title: u32,
) -> SetResult<Option<ArchiveRecord>> {
    let mut wanted = vec![RECORD_NAME.to_owned()];
    for prefix in prefixes {
        if prefix.is_empty() {
            continue;
        }
        let mut parts = prefix.to_vec();
        parts.push(RECORD_NAME.to_owned());
        let path = parts.join("/");
        if !wanted.contains(&path) {
            wanted.push(path);
        }
    }
    for item in items {
        if item.is_dir && wanted.contains(&item.parts.join("/")) {
            return Err(ArchiveError::BadRecord.into());
        }
    }
    let mut record = None;
    for item in items {
        if item.is_dir || !wanted.contains(&item.parts.join("/")) {
            continue;
        }
        let read = read_zip_record(archive, item.index, our_title)?;
        if record.is_some() {
            return Err(ArchiveError::Duplicate {
                first: RECORD_NAME.to_owned(),
                second: RECORD_NAME.to_owned(),
            }
            .into());
        }
        record = Some(read);
    }
    Ok(record)
}

fn check_save_title(plan: &Plan) -> Result<(), ArchiveError> {
    let prefix = format!("saves/{}/", xbox::USER_FOLDER);
    for dir in &plan.dirs {
        let Some(rest) = dir.strip_prefix(&prefix) else {
            continue;
        };
        let name = rest.split('/').next().unwrap_or_default();
        if !name.is_empty() && !name.eq_ignore_ascii_case(xbox::SCID) {
            return Err(ArchiveError::WrongTitle {
                archive: name.to_owned(),
                ours: xbox::SCID.to_owned(),
            });
        }
    }
    Ok(())
}

fn plan_larp_zip(
    archive: &mut ZipArchive<fs::File>,
    items: &[ZipItem],
    content: &[String],
    strip: &[String],
    our_title: u32,
) -> SetResult<Plan> {
    let mut shape = PlanShape::new();
    for item in items {
        if !item.parts.starts_with(strip) {
            continue;
        }
        let relative = &item.parts[strip.len()..];
        if relative.is_empty() {
            continue;
        }
        let head = &relative[0];
        if head != "saves" && head != "storage" {
            if is_misspelt_part(head) {
                return Err(ArchiveError::Unexpected.into());
            }
            continue;
        }
        if relative.len() == 1 && !item.is_dir {
            return Err(ArchiveError::FileAsFolder.into());
        }
        if item.is_dir {
            shape.add(relative, true, 0, None)?;
        } else {
            shape.add(relative, false, item.size, Some(Origin::Zip(item.index)))?;
        }
    }
    let mut plan = shape.finish(None);
    let record = take_zip_record(archive, items, &[content, strip], our_title)?;
    if let Some(record) = record {
        check_record_plan(&plan, &record)?;
        plan.record = Some(record);
    }
    if !has_any_save(&plan) {
        return Err(ArchiveError::NoSaves.into());
    }
    check_save_title(&plan)?;
    plan.validate_slots = plan.record.is_none();
    Ok(plan)
}

fn blob_origin(blob: Blob) -> Origin {
    match blob {
        Blob::Zip { index, .. } => Origin::Zip(index),
        Blob::Folder { rel, .. } => Origin::Folder(rel),
    }
}

fn build_slot_plan(valid: Vec<ValidSlot>, record: Option<ArchiveRecord>) -> SetResult<Plan> {
    let mut shape = PlanShape::new();
    for slot in valid {
        let container = xbox::container_folder(&slot.slot);
        let base = vec![
            "saves".to_owned(),
            xbox::USER_FOLDER.to_owned(),
            xbox::SCID.to_owned(),
            container,
            "v1".to_owned(),
        ];
        let manifest = xbox::manifest(&slot.slot);
        let manifest_size = manifest.len() as u64;
        let data_size = slot.data.size();
        let data_origin = blob_origin(slot.data);
        let header_size = slot.header.size();
        let header_origin = blob_origin(slot.header);
        for (name, size, origin) in [
            ("0", data_size, data_origin),
            ("1", header_size, header_origin),
            ("manifest", manifest_size, Origin::Bytes(manifest)),
        ] {
            let mut parts = base.clone();
            parts.push(name.to_owned());
            shape.add(&parts, false, size, Some(origin))?;
        }
    }
    let mut plan = shape.finish(None);
    if let Some(record) = record {
        check_record_plan(&plan, &record)?;
        plan.record = Some(record);
    }
    // The source can change after the look at it: the copy is judged too.
    plan.validate_slots = plan.record.is_none();
    Ok(plan)
}

fn plan_zip_slots(
    archive: &mut ZipArchive<fs::File>,
    source: &Path,
    items: &[ZipItem],
    content: &[String],
    slots_dir: &[String],
    our_title: u32,
) -> SetResult<Plan> {
    let files: BTreeMap<String, &ZipItem> = items
        .iter()
        .filter(|item| !item.is_dir)
        .map(|item| (item.parts.join("/"), item))
        .collect();
    let children = direct_children(items, slots_dir);
    let names: Vec<String> = children
        .into_iter()
        .filter(|(name, is_dir)| *is_dir && xbox::is_slot_name(name))
        .map(|(name, _)| name)
        .collect();
    if names.is_empty() {
        return Err(ArchiveError::NoSaves.into());
    }
    let mut blobs = Vec::new();
    for name in names {
        let mut dir = slots_dir.to_vec();
        dir.push(name.clone());
        let base = dir.join("/");
        let data = files
            .get(&format!("{base}/{}", xbox::DATA_BLOB))
            .map(|item| Blob::Zip {
                index: item.index,
                size: item.size,
            });
        let header = files
            .get(&format!("{base}/{}", xbox::HEADER_BLOB))
            .map(|item| Blob::Zip {
                index: item.index,
                size: item.size,
            });
        blobs.push(SlotBlobs {
            label: name,
            data,
            header,
        });
    }
    let record = take_zip_record(archive, items, &[content, slots_dir], our_title)?;
    let valid = if record.is_none() {
        let mut reference = SourceRef::Zip {
            archive,
            path: source,
        };
        validate_slot_folders(&mut reference, &blobs)?
    } else {
        let mut valid = Vec::new();
        for slot in &blobs {
            let (Some(data), Some(header)) = (&slot.data, &slot.header) else {
                return Err(damaged(&slot.label));
            };
            valid.push(ValidSlot {
                slot: slot.label.clone(),
                data: data.clone(),
                header: header.clone(),
            });
        }
        valid
    };
    build_slot_plan(valid, record)
}

fn plan_zip(archive: &mut ZipArchive<fs::File>, source: &Path, our_title: u32) -> SetResult<Plan> {
    let our_hex = format!("{our_title:08X}");
    let count = archive.len();
    if count > MAX_ENTRIES {
        return Err(ArchiveError::TooManyEntries.into());
    }
    // The reader keeps the last of them and does not say which name it was.
    if archive.has_duplicate_names() {
        return Err(ArchiveError::Repeated.into());
    }
    let mut items = Vec::new();
    for index in 0..count {
        let entry = archive.by_index_data(index).map_err(zip_error)?;
        let raw = entry.name().map_err(|_| ArchiveError::Corrupt)?;
        let parts = match zip_parts(raw.as_ref()) {
            Ok(parts) => parts,
            Err(ZipName::Absolute) => return Err(ArchiveError::Absolute.into()),
            Err(ZipName::Upwards) => return Err(ArchiveError::Traversal.into()),
        };
        if parts.is_empty() {
            return Err(ArchiveError::BadName.into());
        }
        for part in &parts {
            check_component(part)?;
        }
        let mode_type = entry.unix_mode().map_or(0, |mode| mode & 0o170_000);
        if entry.is_symlink() || mode_type == 0o120_000 {
            return Err(ArchiveError::Link.into());
        }
        if mode_type != 0 && mode_type != 0o100_000 && mode_type != 0o040_000 {
            return Err(ArchiveError::Special.into());
        }
        if entry.encrypted() {
            return Err(ArchiveError::Encrypted.into());
        }
        if !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(ArchiveError::Compression.into());
        }
        let is_dir = entry.is_dir() || mode_type == 0o040_000;
        if parts.iter().any(|part| is_metadata(part)) {
            continue;
        }
        items.push(ZipItem {
            parts,
            is_dir,
            index,
            size: entry.size(),
        });
    }
    if items.iter().any(|item| has_ps5_marker(&item.parts)) {
        return Err(ArchiveError::Ps5.into());
    }
    match classify_zip(&items, &our_hex)? {
        ZipPayload::Larp { content, strip } => {
            plan_larp_zip(archive, &items, &content, &strip, our_title)
        }
        ZipPayload::Slots { content, slots_dir } => {
            plan_zip_slots(archive, source, &items, &content, &slots_dir, our_title)
        }
    }
}

struct DirEntry {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
}

fn list_dir(disk: &Disk, dir: &Path) -> SetResult<Vec<DirEntry>> {
    let paths = disk
        .children(dir)
        .map_err(|error| listing_error(dir, error))?;
    let mut list = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(ArchiveError::BadName)?
            .to_owned();
        check_component(&name)?;
        let (dir, size) = stat_source(disk, &path)?;
        list.push(DirEntry {
            path,
            name,
            dir,
            size,
        });
    }
    list.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

fn listing_error(dir: &Path, error: Error) -> SetError {
    match error {
        Error::Unsafe => ArchiveError::BadName.into(),
        Error::File(error) => source_io_error(dir, &error),
        other => other.into(),
    }
}

/// Whether the listed `path` is a folder, and its size.
fn stat_source(disk: &Disk, path: &Path) -> SetResult<(bool, u64)> {
    match disk.stat(path) {
        Ok(Some(found)) => Ok(found),
        Ok(None) => Err(SetError::Source {
            path: path.to_owned(),
            problem: SourceProblem::Changed,
        }),
        Err(Error::Unsafe) => Err(classify_refusal(path)),
        Err(Error::File(error)) => Err(source_io_error(path, &error)),
        Err(error) => Err(error.into()),
    }
}

fn visible(entries: Vec<DirEntry>) -> Vec<DirEntry> {
    entries
        .into_iter()
        .filter(|entry| !is_metadata(&entry.name))
        .collect()
}

fn child_names(disk: &Disk, dir: &Path) -> SetResult<Vec<String>> {
    let names = disk.names(dir).map_err(|error| listing_error(dir, error))?;
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let Some(text) = name.to_str() else {
            return Err(ArchiveError::BadName.into());
        };
        out.push(text.to_owned());
    }
    out.sort_unstable();
    Ok(out)
}

fn visible_names(disk: &Disk, dir: &Path) -> SetResult<Vec<String>> {
    Ok(child_names(disk, dir)?
        .into_iter()
        .filter(|name| !is_metadata(name))
        .collect())
}

fn is_folder(disk: &Disk, path: &Path) -> SetResult<bool> {
    match disk.stat(path) {
        Ok(Some((dir, _))) => Ok(dir),
        Ok(None) => Ok(false),
        Err(Error::Unsafe) => Err(classify_refusal(path)),
        Err(Error::File(error)) => Err(source_io_error(path, &error)),
        Err(other) => Err(other.into()),
    }
}

fn holds_saves_dir(disk: &Disk, dir: &Path) -> SetResult<bool> {
    if child_names(disk, dir)?.iter().any(|name| name == "saves") {
        is_folder(disk, &dir.join("saves"))
    } else {
        Ok(false)
    }
}

fn folder_source_size(disk: &Disk, path: &Path) -> SetResult<Option<u64>> {
    match disk.stat(path) {
        Ok(Some((false, size))) => Ok(Some(size)),
        Ok(Some((true, _)) | None) => Ok(None),
        Err(Error::Unsafe) => Err(classify_refusal(path)),
        Err(Error::File(error)) => Err(source_io_error(path, &error)),
        Err(other) => Err(other.into()),
    }
}

fn folder_has_ps5(disk: &Disk, root: &Path) -> bool {
    let mut todo = vec![(root.to_owned(), 0_usize)];
    let mut budget = 2048_usize;
    while let Some((dir, depth)) = todo.pop() {
        if budget == 0 {
            break;
        }
        let Ok(names) = disk.names(&dir) else {
            continue;
        };
        budget -= 1;
        for name in names {
            if budget == 0 {
                break;
            }
            let Some(text) = name.to_str() else {
                continue;
            };
            if is_metadata(text) {
                continue;
            }
            let child = dir.join(&name);
            budget -= 1;
            let Ok(inner) = disk.names(&child) else {
                continue;
            };
            if text.eq_ignore_ascii_case("sce_sys")
                && inner
                    .iter()
                    .filter_map(|part| part.to_str())
                    .any(|part| part.eq_ignore_ascii_case("param.sfo"))
            {
                return true;
            }
            if depth < 6 {
                todo.push((child, depth + 1));
            }
        }
    }
    false
}

fn second_title(name: &str, our_hex: &str) -> SetError {
    if name.eq_ignore_ascii_case(our_hex) {
        ArchiveError::Duplicate {
            first: name.to_owned(),
            second: name.to_owned(),
        }
        .into()
    } else {
        ArchiveError::WrongTitle {
            archive: name.to_owned(),
            ours: our_hex.to_owned(),
        }
        .into()
    }
}

fn prefix_of(base: &Path, root: &Path) -> SetResult<Vec<String>> {
    let relative = root.strip_prefix(base).map_err(|_| Error::Unsafe)?;
    let mut prefix = Vec::new();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(Error::Unsafe.into());
        };
        let Some(text) = part.to_str() else {
            return Err(Error::Unsafe.into());
        };
        prefix.push(text.to_owned());
    }
    Ok(prefix)
}

enum FolderKind {
    Larp {
        root: PathBuf,
        source_prefix: Vec<String>,
    },
    Slots {
        slots_dir: PathBuf,
    },
    /// The chosen folder is a slot folder itself, such as `SARC0003`.
    BareSlot {
        folder: String,
        dir: PathBuf,
    },
}

struct FolderLayout {
    kind: FolderKind,
    record_dirs: Vec<PathBuf>,
}

fn folder_has_payload_marker(disk: &Disk, dir: &Path, our_hex: &str) -> SetResult<bool> {
    let names = visible_names(disk, dir)?;
    if names.iter().any(|name| name == "saves") && is_folder(disk, &dir.join("saves"))? {
        return Ok(true);
    }
    if names.iter().any(|name| name == "reconstructed")
        && is_folder(disk, &dir.join("reconstructed"))?
    {
        return Ok(true);
    }
    for name in names {
        let path = dir.join(&name);
        if xbox::is_slot_name(&name) && is_folder(disk, &path)? {
            return Ok(true);
        }
        if is_title_name(&name)
            && is_folder(disk, &path)?
            && (name.eq_ignore_ascii_case(our_hex) || holds_saves_dir(disk, &path)?)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn read_record(disk: &Disk, path: &Path, our_title: u32) -> SetResult<ArchiveRecord> {
    if stat_source(disk, path)?.0 {
        return Err(ArchiveError::FolderAsFile.into());
    }
    let bytes = disk
        .read_bytes(path, MAX_RECORD)
        .map_err(|error| match error {
            Error::Integrity => ArchiveError::BadRecord.into(),
            Error::Unsafe => classify_refusal(path),
            Error::Changed => SetError::Source {
                path: path.to_owned(),
                problem: SourceProblem::Changed,
            },
            Error::File(error) => source_io_error(path, &error),
            other => other.into(),
        })?;
    parse_record(&bytes, our_title)
}

fn read_folder_record(
    disk: &Disk,
    dirs: &[PathBuf],
    our_title: u32,
) -> SetResult<Option<ArchiveRecord>> {
    let mut paths = Vec::new();
    for dir in dirs {
        let path = dir.join(RECORD_NAME);
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let mut record = None;
    for path in paths {
        match disk.stat(&path) {
            Ok(None) => continue,
            Ok(Some((true, _))) => return Err(ArchiveError::BadRecord.into()),
            Ok(Some((false, _))) => {
                let read = read_record(disk, &path, our_title)?;
                if record.is_some() {
                    return Err(ArchiveError::Duplicate {
                        first: RECORD_NAME.to_owned(),
                        second: RECORD_NAME.to_owned(),
                    }
                    .into());
                }
                record = Some(read);
            }
            Err(Error::Unsafe) => return Err(classify_refusal(&path)),
            Err(Error::File(error)) => return Err(source_io_error(&path, &error)),
            Err(other) => return Err(other.into()),
        }
    }
    Ok(record)
}

fn classify_folder(
    disk: &Disk,
    dir: &Path,
    base: &Path,
    our_title: u32,
    allow_wrapper: bool,
) -> SetResult<FolderLayout> {
    let our_hex = format!("{our_title:08X}");
    let names = visible_names(disk, dir)?;
    let leaf = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if xbox::is_slot_name(leaf) {
        return Ok(FolderLayout {
            record_dirs: vec![base.to_owned(), dir.to_owned()],
            kind: FolderKind::BareSlot {
                folder: leaf.to_owned(),
                dir: dir.to_owned(),
            },
        });
    }
    let root_has_saves = holds_saves_dir(disk, dir)?;
    if root_has_saves && is_title_name(leaf) && !leaf.eq_ignore_ascii_case(&our_hex) {
        return Err(ArchiveError::WrongTitle {
            archive: leaf.to_owned(),
            ours: our_hex,
        }
        .into());
    }
    let mut ours = Vec::new();
    for name in &names {
        if !is_title_name(name) {
            continue;
        }
        let path = dir.join(name);
        if !is_folder(disk, &path)? {
            continue;
        }
        let holds = holds_saves_dir(disk, &path)?;
        if name.eq_ignore_ascii_case(&our_hex) {
            ours.push(name.clone());
        } else if holds {
            return Err(ArchiveError::WrongTitle {
                archive: name.clone(),
                ours: our_hex,
            }
            .into());
        }
    }
    if ours.len() > 1 {
        return Err(ArchiveError::Duplicate {
            first: ours[0].clone(),
            second: ours[1].clone(),
        }
        .into());
    }
    let root_is_title = is_title_name(leaf)
        && leaf.eq_ignore_ascii_case(&our_hex)
        && (root_has_saves
            || names.iter().any(|name| {
                name.eq_ignore_ascii_case("saves") || name.eq_ignore_ascii_case("storage")
            }));
    if root_is_title {
        if let Some(extra) = ours.first() {
            return Err(second_title(extra, &our_hex));
        }
        let payload_root = dir.to_owned();
        return Ok(FolderLayout {
            record_dirs: vec![base.to_owned(), dir.to_owned(), payload_root.clone()],
            kind: FolderKind::Larp {
                root: payload_root.clone(),
                source_prefix: prefix_of(base, &payload_root)?,
            },
        });
    }
    if let Some(child) = ours.first() {
        let payload_root = dir.join(child);
        return Ok(FolderLayout {
            record_dirs: vec![base.to_owned(), dir.to_owned(), payload_root.clone()],
            kind: FolderKind::Larp {
                source_prefix: prefix_of(base, &payload_root)?,
                root: payload_root,
            },
        });
    }
    if root_has_saves {
        return Ok(FolderLayout {
            record_dirs: vec![base.to_owned(), dir.to_owned()],
            kind: FolderKind::Larp {
                root: dir.to_owned(),
                source_prefix: prefix_of(base, dir)?,
            },
        });
    }
    if names.iter().any(|name| name == "saves") {
        return Err(ArchiveError::FileAsFolder.into());
    }
    let mut direct = false;
    let mut reconstructed = false;
    for name in &names {
        if xbox::is_slot_name(name) {
            if is_folder(disk, &dir.join(name))? {
                direct = true;
            }
        } else if name == "reconstructed" && is_folder(disk, &dir.join(name))? {
            reconstructed = true;
        }
    }
    if direct {
        return Ok(FolderLayout {
            record_dirs: vec![base.to_owned(), dir.to_owned()],
            kind: FolderKind::Slots {
                slots_dir: dir.to_owned(),
            },
        });
    }
    if reconstructed {
        let slots_dir = dir.join("reconstructed");
        return Ok(FolderLayout {
            record_dirs: vec![base.to_owned(), dir.to_owned(), slots_dir.clone()],
            kind: FolderKind::Slots { slots_dir },
        });
    }
    if allow_wrapper {
        let mut wrappers = Vec::new();
        for name in &names {
            let path = dir.join(name);
            if !is_folder(disk, &path)? {
                continue;
            }
            if folder_has_payload_marker(disk, &path, &our_hex)? {
                wrappers.push(name.clone());
            }
        }
        if wrappers.len() == 1 {
            let wrapper = dir.join(&wrappers[0]);
            let mut inner = classify_folder(disk, &wrapper, base, our_title, false)?;
            inner.record_dirs.push(dir.to_owned());
            inner.record_dirs.push(base.to_owned());
            return Ok(inner);
        }
    }
    if names.iter().any(|name| name == RECORD_NAME) && is_folder(disk, &dir.join(RECORD_NAME))? {
        return Err(ArchiveError::BadRecord.into());
    }
    let entries = visible(list_dir(disk, dir)?);
    if entries.iter().any(|entry| !entry.dir) {
        return Err(ArchiveError::Unexpected.into());
    }
    if entries.len() != 1 {
        return Err(ArchiveError::Shape.into());
    }
    if let Some(other) = title_name(&entries[0].name)
        && !other.eq_ignore_ascii_case(&our_hex)
    {
        return Err(ArchiveError::WrongTitle {
            archive: other,
            ours: our_hex,
        }
        .into());
    }
    Err(ArchiveError::Shape.into())
}

fn walk_larp_folder(
    disk: &Disk,
    dir: &Path,
    parts: &[String],
    shape: &mut PlanShape,
    source_prefix: &[String],
    our_hex: &str,
) -> SetResult<()> {
    for entry in visible(list_dir(disk, dir)?) {
        let mut child = parts.to_vec();
        child.push(entry.name.clone());
        if entry.dir {
            if is_title_name(&entry.name) && holds_saves_dir(disk, &entry.path)? {
                return Err(second_title(&entry.name, our_hex));
            }
            shape.add(&child, true, 0, None)?;
            walk_larp_folder(disk, &entry.path, &child, shape, source_prefix, our_hex)?;
        } else {
            let mut rel = source_prefix.to_vec();
            rel.extend(child.iter().cloned());
            shape.add(
                &child,
                false,
                entry.size,
                Some(Origin::Folder(rel.join("/"))),
            )?;
        }
    }
    Ok(())
}

fn plan_larp_folder(
    disk: &Disk,
    payload_root: &Path,
    source_prefix: &[String],
    record_dirs: &[PathBuf],
    our_title: u32,
) -> SetResult<Plan> {
    let our_hex = format!("{our_title:08X}");
    let mut shape = PlanShape::new();
    for entry in visible(list_dir(disk, payload_root)?) {
        if is_misspelt_part(&entry.name) {
            return Err(ArchiveError::Unexpected.into());
        }
        if !entry.dir {
            if entry.name == RECORD_NAME || is_launcher_file(&entry.name) {
                continue;
            }
            if entry.name == "saves" || entry.name == "storage" {
                return Err(ArchiveError::FileAsFolder.into());
            }
            continue;
        }
        if entry.name == "saves" || entry.name == "storage" {
            let parts = vec![entry.name.clone()];
            shape.add(&parts, true, 0, None)?;
            walk_larp_folder(
                disk,
                &entry.path,
                &parts,
                &mut shape,
                source_prefix,
                &our_hex,
            )?;
        } else if is_title_name(&entry.name) && holds_saves_dir(disk, &entry.path)? {
            return Err(second_title(&entry.name, &our_hex));
        }
    }
    let mut plan = shape.finish(None);
    let record = read_folder_record(disk, record_dirs, our_title)?;
    if let Some(record) = record {
        check_record_plan(&plan, &record)?;
        plan.record = Some(record);
    }
    if !has_any_save(&plan) {
        return Err(ArchiveError::NoSaves.into());
    }
    check_save_title(&plan)?;
    plan.validate_slots = plan.record.is_none();
    Ok(plan)
}

fn option_blob(base: &Path, path: &Path, size: Option<u64>) -> SetResult<Option<Blob>> {
    let Some(size) = size else {
        return Ok(None);
    };
    let relative = path.strip_prefix(base).map_err(|_| Error::Unsafe)?;
    let rel = slash_path(relative).ok_or(Error::Unsafe)?;
    Ok(Some(Blob::Folder { rel, size }))
}

fn plan_slots_folder(
    disk: &Disk,
    slots: Vec<(String, PathBuf)>,
    base: &Path,
    record_dirs: &[PathBuf],
    our_title: u32,
) -> SetResult<Plan> {
    if slots.is_empty() {
        return Err(ArchiveError::NoSaves.into());
    }
    let mut blobs = Vec::new();
    for (name, folder) in slots {
        let data_path = folder.join(xbox::DATA_BLOB);
        let header_path = folder.join(xbox::HEADER_BLOB);
        let data_size = folder_source_size(disk, &data_path)?;
        let header_size = folder_source_size(disk, &header_path)?;
        let data = option_blob(base, &data_path, data_size)?;
        let header = option_blob(base, &header_path, header_size)?;
        blobs.push(SlotBlobs {
            label: name,
            data,
            header,
        });
    }
    let record = read_folder_record(disk, record_dirs, our_title)?;
    let valid = if record.is_none() {
        let mut source = SourceRef::Folder { disk, root: base };
        validate_slot_folders(&mut source, &blobs)?
    } else {
        let mut valid = Vec::new();
        for slot in &blobs {
            let (Some(data), Some(header)) = (&slot.data, &slot.header) else {
                return Err(damaged(&slot.label));
            };
            valid.push(ValidSlot {
                slot: slot.label.clone(),
                data: data.clone(),
                header: header.clone(),
            });
        }
        valid
    };
    build_slot_plan(valid, record)
}

fn prepare_files(disk: &Disk, files_root: &Path, dirs: &[String]) -> SetResult<Tree> {
    disk.ensure(files_root)?;
    let mut tree = Tree::default();
    for dir in dirs {
        let relative = path_from_slash(dir);
        disk.ensure(&files_root.join(&relative))?;
        tree.0.insert(relative, None);
    }
    Ok(tree)
}

fn finish_tree(disk: &Disk, files_root: &Path, dirs: &[String], tree: Tree) -> SetResult<Tree> {
    disk.sync_folder(files_root)?;
    for dir in dirs {
        disk.sync_folder(&files_root.join(path_from_slash(dir)))?;
    }
    Ok(tree)
}

fn copy_stream(
    source: &mut dyn Read,
    output: &mut fs::File,
    total: &mut u64,
    declared: Option<u64>,
    map: impl Fn(io::Error) -> SetError,
) -> SetResult<Stamp> {
    let mut hasher = Hasher::new();
    let mut bytes = 0_u64;
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(map(error)),
        };
        bytes = bytes
            .checked_add(count as u64)
            .ok_or(ArchiveError::TooLarge)?;
        *total = total
            .checked_add(count as u64)
            .ok_or(ArchiveError::TooLarge)?;
        if *total > MAX_UNPACKED {
            return Err(ArchiveError::TooLarge.into());
        }
        if declared.is_some_and(|size| bytes > size) {
            return Err(ArchiveError::Corrupt.into());
        }
        output
            .write_all(&buffer[..count])
            .map_err(|error| SetError::from(Error::File(error)))?;
        hasher.update(&buffer[..count]);
    }
    output
        .sync_all()
        .map_err(|error| SetError::from(Error::File(error)))?;
    if declared.is_some_and(|size| bytes != size) {
        return Err(ArchiveError::Corrupt.into());
    }
    Ok(Stamp {
        bytes,
        sha256: hasher.finish(),
    })
}

fn verify_extracted(plan: &Plan, stamps: &BTreeMap<String, Stamp>) -> SetResult<()> {
    if let Some(record) = &plan.record {
        if stamps.len() != record.files.len() {
            return Err(ArchiveError::ExtraMember.into());
        }
        for (key, expected) in &record.files {
            let actual = stamps.get(key).ok_or(ArchiveError::MissingMember)?;
            if actual.bytes != expected.bytes {
                return Err(ArchiveError::SizeMismatch.into());
            }
            if actual.sha256 != expected.sha256 {
                return Err(ArchiveError::HashMismatch.into());
            }
        }
    }
    Ok(())
}

fn extract_zip(
    archive: &mut ZipArchive<fs::File>,
    plan: &Plan,
    disk: &Disk,
    files_root: &Path,
    source: &Path,
) -> SetResult<Tree> {
    let mut tree = prepare_files(disk, files_root, &plan.dirs)?;
    let mut total = 0_u64;
    let mut stamps = BTreeMap::new();
    for planned in &plan.files {
        let relative = path_from_slash(&planned.path);
        let target = files_root.join(&relative);
        if let Some(parent) = target.parent() {
            disk.ensure(parent)?;
        }
        let mut output = disk.new_file(&target)?;
        let stamp = match &planned.origin {
            Origin::Zip(index) => {
                let mut entry = archive
                    .by_index(*index)
                    .map_err(|error| zip_source_error(source, zip_error(error)))?;
                copy_stream(
                    &mut entry,
                    &mut output,
                    &mut total,
                    Some(planned.size),
                    |error| {
                        if error.raw_os_error().is_some() {
                            source_io_error(source, &error)
                        } else {
                            ArchiveError::Corrupt.into()
                        }
                    },
                )?
            }
            Origin::Bytes(bytes) => {
                let mut reader = bytes.as_slice();
                copy_stream(
                    &mut reader,
                    &mut output,
                    &mut total,
                    Some(planned.size),
                    |error| Error::File(error).into(),
                )?
            }
            Origin::Folder(_) => return Err(Error::Integrity.into()),
        };
        tree.0.insert(relative, Some(stamp.clone()));
        stamps.insert(planned.path.clone(), stamp);
    }
    verify_extracted(plan, &stamps)?;
    finish_tree(disk, files_root, &plan.dirs, tree)
}

fn extract_folder(
    source: &Disk,
    root: &Path,
    plan: &Plan,
    disk: &Disk,
    files_root: &Path,
) -> SetResult<Tree> {
    let mut tree = prepare_files(disk, files_root, &plan.dirs)?;
    let mut total = 0_u64;
    let mut stamps = BTreeMap::new();
    for planned in &plan.files {
        let relative = path_from_slash(&planned.path);
        let target = files_root.join(&relative);
        let stamp = match &planned.origin {
            Origin::Folder(rel) => {
                let input_path = root.join(path_from_slash(rel));
                let (mut input, size) =
                    source.open_read(&input_path).map_err(|error| match error {
                        Error::Unsafe => classify_refusal(&input_path),
                        Error::Changed | Error::Integrity => SetError::Source {
                            path: input_path.clone(),
                            problem: SourceProblem::Changed,
                        },
                        Error::File(error) => source_io_error(&input_path, &error),
                        other => other.into(),
                    })?;
                if size != planned.size {
                    return Err(SetError::Source {
                        path: input_path,
                        problem: SourceProblem::Changed,
                    });
                }
                if let Some(parent) = target.parent() {
                    disk.ensure(parent)?;
                }
                let mut output = disk.new_file(&target)?;
                copy_stream(
                    &mut input,
                    &mut output,
                    &mut total,
                    Some(planned.size),
                    |error| source_io_error(&input_path, &error),
                )?
            }
            Origin::Bytes(bytes) => {
                if let Some(parent) = target.parent() {
                    disk.ensure(parent)?;
                }
                let mut output = disk.new_file(&target)?;
                let mut reader = bytes.as_slice();
                copy_stream(
                    &mut reader,
                    &mut output,
                    &mut total,
                    Some(planned.size),
                    |error| Error::File(error).into(),
                )?
            }
            Origin::Zip(_) => return Err(Error::Integrity.into()),
        };
        tree.0.insert(relative, Some(stamp.clone()));
        stamps.insert(planned.path.clone(), stamp);
    }
    verify_extracted(plan, &stamps)?;
    finish_tree(disk, files_root, &plan.dirs, tree)
}

fn hash_zip(archive: &mut ZipArchive<fs::File>, plan: &Plan) -> SetResult<BTreeMap<String, Stamp>> {
    let mut stamps = BTreeMap::new();
    let mut total = 0_u64;
    for planned in &plan.files {
        let Origin::Zip(index) = &planned.origin else {
            return Err(Error::Integrity.into());
        };
        let mut entry = archive.by_index(*index).map_err(zip_error)?;
        let mut hasher = Hasher::new();
        let mut bytes = 0_u64;
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            let count = match entry.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(zip_error(zip::result::ZipError::Io(error))),
            };
            bytes = bytes
                .checked_add(count as u64)
                .ok_or(ArchiveError::TooLarge)?;
            total = total
                .checked_add(count as u64)
                .ok_or(ArchiveError::TooLarge)?;
            if total > MAX_UNPACKED {
                return Err(ArchiveError::TooLarge.into());
            }
            if bytes > planned.size {
                return Err(ArchiveError::Corrupt.into());
            }
            hasher.update(&buffer[..count]);
        }
        if bytes != planned.size {
            return Err(ArchiveError::Corrupt.into());
        }
        stamps.insert(
            planned.path.clone(),
            Stamp {
                bytes,
                sha256: hasher.finish(),
            },
        );
    }
    Ok(stamps)
}

fn read_staged_bytes(disk: &Disk, path: &Path, size: u64) -> SetResult<Vec<u8>> {
    let (mut file, found) = disk.open_read(path)?;
    if found != size {
        return Err(Error::Integrity.into());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    file.read_to_end(&mut bytes).map_err(Error::File)?;
    if bytes.len() as u64 != size {
        return Err(Error::Integrity.into());
    }
    Ok(bytes)
}

struct StagedSlot {
    folder: String,
    label: String,
    larp: bool,
    chosen: Option<(String, Vec<String>)>,
}

enum StagedOutcome {
    Damaged,
    Good {
        info: Box<xbox::StoryInfo>,
        names: Vec<String>,
        vdir: String,
    },
}

fn validate_larp_slots(disk: &Disk, plan: &Plan, staged: &Path) -> SetResult<()> {
    let sizes: BTreeMap<&str, u64> = plan
        .files
        .iter()
        .map(|planned| (planned.path.as_str(), planned.size))
        .collect();
    let mut dirs: Vec<&str> = plan.dirs.iter().map(String::as_str).collect();
    dirs.sort_unstable();
    dirs.dedup();
    let mut slots: Vec<StagedSlot> = Vec::new();
    for dir in &dirs {
        let name = dir.rsplit('/').next().unwrap_or(dir);
        let Some(parsed) = story_slot_of(dir) else {
            continue;
        };
        let mut versions = Vec::new();
        let prefix = format!("{dir}/");
        for candidate in &dirs {
            let Some(rest) = candidate.strip_prefix(&prefix) else {
                continue;
            };
            if rest.contains('/') {
                continue;
            }
            if let Some(number) = xbox::version_number(rest) {
                versions.push((number, (*candidate).to_owned()));
            }
        }
        versions
            .sort_unstable_by(|one, other| other.0.cmp(&one.0).then_with(|| one.1.cmp(&other.1)));
        let mut chosen = None;
        for (_, vdir) in &versions {
            let manifest_path = format!("{vdir}/manifest");
            let Some(&manifest_size) = sizes.get(manifest_path.as_str()) else {
                continue;
            };
            if manifest_size > MAX_MANIFEST {
                continue;
            }
            let bytes = read_staged_bytes(
                disk,
                &staged.join(path_from_slash(&manifest_path)),
                manifest_size,
            )?;
            let Some(names) = xbox::parse_manifest(&bytes) else {
                continue;
            };
            let blobs = &names[2..];
            let count_path = format!("{vdir}/blobs");
            if let Some(&count_size) = sizes.get(count_path.as_str()) {
                if count_size != 4 {
                    continue;
                }
                let bytes = read_staged_bytes(
                    disk,
                    &staged.join(path_from_slash(&count_path)),
                    count_size,
                )?;
                let mut word = [0_u8; 4];
                word.copy_from_slice(&bytes);
                let Ok(count) = u32::try_from(blobs.len()) else {
                    continue;
                };
                if u32::from_le_bytes(word) != count {
                    continue;
                }
            }
            let mut all_there = true;
            for index in 0..blobs.len() {
                let path = format!("{vdir}/{index}");
                if !sizes.contains_key(path.as_str()) {
                    all_there = false;
                    break;
                }
            }
            if all_there {
                chosen = Some(((*vdir).clone(), names));
                break;
            }
        }
        slots.push(StagedSlot {
            folder: name.to_owned(),
            label: parsed.slot.to_owned(),
            larp: parsed.larp,
            chosen,
        });
    }
    let mut outcomes = Vec::with_capacity(slots.len());
    for slot in &slots {
        let Some((vdir, names)) = &slot.chosen else {
            outcomes.push(StagedOutcome::Damaged);
            continue;
        };
        let Some(data_index) = names[2..].iter().position(|name| name == xbox::DATA_BLOB) else {
            outcomes.push(StagedOutcome::Damaged);
            continue;
        };
        let data_path = format!("{vdir}/{data_index}");
        let Some(&size) = sizes.get(data_path.as_str()) else {
            outcomes.push(StagedOutcome::Damaged);
            continue;
        };
        let (mut file, found) = disk.open_read(&staged.join(path_from_slash(&data_path)))?;
        if found != size {
            return Err(Error::Integrity.into());
        }
        match xbox::read_story(&mut file, found).map_err(Error::File)? {
            xbox::Story::Ps5 => return Err(ArchiveError::Ps5.into()),
            xbox::Story::Damaged => outcomes.push(StagedOutcome::Damaged),
            xbox::Story::Valid(info) => outcomes.push(StagedOutcome::Good {
                info,
                names: names.clone(),
                vdir: vdir.clone(),
            }),
        }
    }
    for (slot, outcome) in slots.iter().zip(outcomes) {
        let StagedOutcome::Good { info, names, vdir } = outcome else {
            return Err(damaged(&slot.label));
        };
        if !slot.larp
            || slot.folder != xbox::container_folder(info.slot())
            || names.first().map(String::as_str) != Some(info.slot())
        {
            return Err(damaged(&slot.label));
        }
        let Some(expected) = info.save_game_header() else {
            return Err(damaged(&slot.label));
        };
        let Some(header_index) = names[2..].iter().position(|name| name == xbox::HEADER_BLOB)
        else {
            return Err(damaged(&slot.label));
        };
        let header_path = format!("{vdir}/{header_index}");
        let Some(&header_size) = sizes.get(header_path.as_str()) else {
            return Err(damaged(&slot.label));
        };
        if header_size != SGH_SIZE as u64 {
            return Err(damaged(&slot.label));
        }
        let bytes = read_staged_bytes(
            disk,
            &staged.join(path_from_slash(&header_path)),
            header_size,
        )?;
        if bytes.as_slice() != expected.as_slice() {
            return Err(damaged(&slot.label));
        }
    }
    Ok(())
}

enum SourceRead {
    /// A folder to read, with the disk rooted at it: a mount point or drive root is the root
    /// itself, and links or other mounts below it stay refused.
    Folder {
        disk: Disk,
        root: PathBuf,
        leaf: Option<OsString>,
    },
    /// A zip file to read, on a disk rooted at the folder that holds it.
    File {
        disk: Disk,
        path: PathBuf,
        leaf: OsString,
    },
}

#[cfg(unix)]
fn crosses_mount(error: &io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error())
}

#[cfg(not(unix))]
fn crosses_mount(_error: &io::Error) -> bool {
    false
}

fn source_open_error(path: &Path, error: &io::Error) -> SetError {
    let problem = if error.kind() == io::ErrorKind::NotFound {
        SourceProblem::Missing
    } else {
        SourceProblem::Unreadable
    };
    SetError::Source {
        path: path.to_owned(),
        problem,
    }
}

fn source_io_error(path: &Path, error: &io::Error) -> SetError {
    let problem = if crosses_mount(error) {
        SourceProblem::OtherDrive
    } else if error.kind() == io::ErrorKind::NotFound {
        SourceProblem::Missing
    } else {
        SourceProblem::Unreadable
    };
    SetError::Source {
        path: path.to_owned(),
        problem,
    }
}

/// A chosen source that is itself a link or a special file is named as the source, not as an
/// entry an archive holds.
fn chosen_source_refusal(path: &Path) -> SetError {
    match classify_refusal(path) {
        SetError::Archive(ArchiveError::Link | ArchiveError::Special)
        | SetError::Saves(Error::Unsafe) => SetError::Source {
            path: path.to_owned(),
            problem: SourceProblem::Link,
        },
        other => other,
    }
}

fn zip_source_error(path: &Path, error: SetError) -> SetError {
    match error {
        SetError::Saves(Error::File(error)) => source_io_error(path, &error),
        other => other,
    }
}

fn begins_ps5_file(file: &mut fs::File) -> io::Result<bool> {
    let mut head = [0_u8; 8];
    let mut len = 0;
    while len < head.len() {
        let count = file.read(&mut head[len..])?;
        if count == 0 {
            break;
        }
        len += count;
    }
    let head = &head[..len];
    if head.len() >= 8 && &head[..4] == b"ASAV" {
        let mut word = [0_u8; 4];
        word.copy_from_slice(&head[4..8]);
        if u32::from_le_bytes(word) == 1 {
            return Ok(true);
        }
    }
    Ok(head.starts_with(b"JSAV") || head.starts_with(b"SLAYER1"))
}

fn open_source(source: &Path) -> SetResult<SourceRead> {
    if !is_full_path(source) {
        return Err(SetError::Path);
    }
    let (Some(parent_raw), Some(leaf)) = (source.parent(), source.file_name()) else {
        // A Unix root, a Windows drive root or a share root: the folder itself holds the set.
        let root = crate::engine::state::resolve(source);
        let disk = Disk::open(&root).map_err(|error| source_open_error(source, &error))?;
        return Ok(SourceRead::Folder {
            disk,
            root,
            leaf: None,
        });
    };
    let parent = crate::engine::state::resolve(parent_raw);
    let disk = Disk::open(&parent).map_err(|error| source_open_error(source, &error))?;
    let leaf_path = parent.join(leaf);
    match stat_saved(&disk, &leaf_path) {
        Ok(Some((true, _))) => {
            let disk =
                Disk::open(&leaf_path).map_err(|error| source_open_error(&leaf_path, &error))?;
            Ok(SourceRead::Folder {
                disk,
                root: leaf_path,
                leaf: Some(leaf.to_os_string()),
            })
        }
        Ok(Some((false, _))) => Ok(SourceRead::File {
            disk,
            path: leaf_path,
            leaf: leaf.to_os_string(),
        }),
        Ok(None) => Err(SetError::Source {
            path: leaf_path,
            problem: SourceProblem::Missing,
        }),
        Err(Error::Unsafe) => Err(chosen_source_refusal(&leaf_path)),
        Err(Error::File(error)) if crosses_mount(&error) => {
            // The chosen folder is itself the root of a drive or mount: read it from its own root.
            match Disk::open(&leaf_path) {
                Ok(disk) => Ok(SourceRead::Folder {
                    disk,
                    root: leaf_path,
                    leaf: Some(leaf.to_os_string()),
                }),
                Err(error) => Err(source_open_error(source, &error)),
            }
        }
        Err(Error::File(error)) => Err(source_io_error(&leaf_path, &error)),
        Err(error) => Err(error.into()),
    }
}

fn import_base(plan: &Plan, leaf: Option<&OsStr>, is_dir: bool) -> String {
    if let Some(record) = &plan.record {
        return format!("{} copy", record.name);
    }
    let Some(text) = leaf.and_then(OsStr::to_str) else {
        return "Imported saves".to_owned();
    };
    let raw = if is_dir {
        text.to_owned()
    } else {
        Path::new(text)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(text)
            .to_owned()
    };
    if raw.is_empty() || raw.chars().any(hidden) || !super::has_visible_name(&raw) {
        return "Imported saves".to_owned();
    }
    format!("{raw} copy")
}

fn now_seconds() -> super::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|_| Error::Integrity)
}

/// Whether `path` is a full one without a step upwards.
fn is_full_path(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

/// The disk of the folder that `path`, from an export's record, lies in.
fn recorded_folder(path: &Path) -> Option<Disk> {
    if !is_full_path(path) || path.file_name().is_none() {
        return None;
    }
    Disk::open(path.parent()?).ok()
}

/// Removes the temporary archive an export recorded, and only that plain file; a finished export
/// can still be its second name. A path this system cannot use, or a folder or file it cannot
/// reach or remove, leaves everything as it is: the temporary never fails an opening or another
/// operation. `false` says that another program has it open now, as a scanner on Windows does with
/// a new file, and that the next look tries again.
pub(super) fn clean_temporary(path: &Path) -> bool {
    let Some(disk) = recorded_folder(path) else {
        return true;
    };
    !matches!(disk.drop_name(path), Err(Error::File(error)) if sharing_violation(&error))
}

/// As [`clean_temporary`], after a stop in the copy of the finished `temporary` to `copy`: one that
/// was cut short is the beginning of the temporary, and goes. Any other file there stays, an empty
/// one too: nothing in it says that an export made it.
pub(super) fn clean_cut_copy(temporary: &Path, copy: &Path) -> bool {
    if temporary.parent() == copy.parent()
        && let Some(disk) = recorded_folder(copy)
        && let Ok(cut) = disk.read_bytes(copy, MAX_ARCHIVE)
        && let Ok(whole) = disk.read_bytes(temporary, MAX_ARCHIVE)
        && !cut.is_empty()
        && cut.len() < whole.len()
        && whole.starts_with(&cut)
        && matches!(disk.remove_file(copy), Err(Error::File(error)) if sharing_violation(&error))
    {
        // Only the temporary can tell the cut copy at the next look.
        return false;
    }
    clean_temporary(temporary)
}

/// Longer than any step a file system tells the time of a change in: ext3 keeps whole seconds.
const COARSEST_TIME: Duration = Duration::from_secs(2);

impl FileSeen {
    /// The file at `destination` that has lain there unchanged since before `moment`. A window
    /// that opened then to choose where to save has seen it, and asked before it took its name.
    /// It is `None` as well where the drive's file system cannot tell a file that came there since.
    #[must_use]
    pub fn since_before(destination: &Path, moment: SystemTime) -> Option<Self> {
        let file = Place::open(destination).ok()?.file().ok()??;
        let age = moment.duration_since(file.arrived()?).ok()?;
        (age > COARSEST_TIME).then_some(file)
    }
}

/// Writes `bytes` whole to `destination`, through a file beside it that gets the name once it is
/// finished, so that a full drive or a kill takes nothing from what lay there. `agreed` is the one
/// file there the person agreed to lose, as it was when they were asked. `Some` is another one that
/// has the name, which stays, and nothing was saved.
///
/// # Errors
///
/// Refuses a destination that is a folder or a link, and any failure of writing.
pub(crate) fn save_file(
    destination: &Path,
    bytes: &[u8],
    agreed: Option<&FileSeen>,
) -> io::Result<Option<FileSeen>> {
    let mut full = std::path::absolute(destination)?;
    if !is_full_path(&full) {
        full = crate::engine::state::resolve(&full);
    }
    match write_file(&full, bytes, agreed) {
        Ok(()) => Ok(None),
        Err(SetError::DestinationExists { file, .. }) => Ok(Some(file)),
        Err(SetError::Saves(Error::File(error))) => Err(error),
        Err(error @ (SetError::DestinationFolder { .. } | SetError::DestinationLink { .. })) => {
            Err(io::Error::new(io::ErrorKind::InvalidInput, error))
        }
        Err(error) => Err(io::Error::other(error)),
    }
}

fn write_file(destination: &Path, bytes: &[u8], agreed: Option<&FileSeen>) -> SetResult<()> {
    let mut place = Place::open(destination)?;
    place.disk.share_new_files();
    // Before the work too, so that a question costs none.
    place.holds_agreed(agreed)?;
    let temporary = place.temporary()?;
    let on_disk = |error| destination_error(&place.folder, error);
    let mut file = place.disk.new_file(&temporary).map_err(on_disk)?;
    let filled = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let written = filled
        .map_err(|error| on_disk(error.into()))
        .and_then(|()| place.publish(&temporary, agreed, || Ok(())));
    let drop_temporary = || match place.disk.drop_name(&temporary) {
        Err(Error::File(error)) => Err(error),
        Ok(()) | Err(_) => Ok(()),
    };
    // A virus scanner opens a file just made, and Windows takes no name from one that it holds.
    #[cfg(windows)]
    let drop_temporary = || super::while_in_use(&temporary, drop_temporary);
    drop(drop_temporary());
    written
}

fn destination_open_error(folder: &Path, error: &io::Error) -> SetError {
    if error.kind() == io::ErrorKind::NotFound {
        SetError::DestinationMissing {
            path: folder.to_owned(),
        }
    } else {
        SetError::DestinationUnwritable {
            path: folder.to_owned(),
        }
    }
}

fn destination_error(folder: &Path, error: Error) -> SetError {
    match error {
        Error::File(error)
            if matches!(
                error.kind(),
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
            ) =>
        {
            SetError::Saves(Error::File(error))
        }
        Error::File(error) if error.kind() == io::ErrorKind::NotFound && !crosses_mount(&error) => {
            SetError::DestinationMissing {
                path: folder.to_owned(),
            }
        }
        Error::File(_) | Error::Unsafe | Error::Changed => SetError::DestinationUnwritable {
            path: folder.to_owned(),
        },
        other => SetError::Saves(other),
    }
}

/// What the name of a file begins and ends with while it is written.
const TEMPORARY: (&str, &str) = (".sixstar-export-", ".tmp");

/// Whether [`Place::temporary`] gives names such as `name`.
fn is_temporary(name: &OsStr) -> bool {
    let numbers = name
        .to_str()
        .and_then(|name| name.strip_prefix(TEMPORARY.0)?.strip_suffix(TEMPORARY.1));
    numbers.is_some_and(|text| text.bytes().all(|b| b == b'-' || b.is_ascii_digit()))
}

/// As [`Disk::stat`], for a file SixStar may have saved: where a kill or a refusal left it the name
/// it was written under as a second one, that name goes first.
fn stat_saved(disk: &Disk, path: &Path) -> super::Result<Option<(bool, u64)>> {
    match disk.stat(path) {
        Err(Error::Unsafe) => {
            // The next look tells whether it helped.
            drop(disk.drop_other_names(path, is_temporary));
            disk.stat(path)
        }
        found => found,
    }
}

/// What a chosen export destination is now: `Some(true)` a folder, `Some(false)` a plain file,
/// `None` missing. A link, a special file or a file that somebody gave a second name is refused as
/// a link.
fn destination_entry(disk: &Disk, path: &Path, folder: &Path) -> SetResult<Option<bool>> {
    match stat_saved(disk, path) {
        Ok(Some((directory, _))) => Ok(Some(directory)),
        Ok(None) => Ok(None),
        Err(Error::Unsafe) => Err(SetError::DestinationLink {
            path: path.to_owned(),
        }),
        Err(Error::File(error)) if crosses_mount(&error) => {
            // A mount point or drive root named as the destination is a folder.
            if Disk::open(path).is_ok() {
                Ok(Some(true))
            } else {
                Err(SetError::DestinationUnwritable {
                    path: folder.to_owned(),
                })
            }
        }
        Err(Error::File(error)) => Err(destination_open_error(folder, &error)),
        Err(error) => Err(error.into()),
    }
}

fn readback_error(folder: &Path, error: SetError) -> SetError {
    match error {
        SetError::Saves(Error::File(error)) => destination_error(folder, Error::File(error)),
        other => other,
    }
}

/// Where a file goes: the chosen path in its real folder, on a disk of that folder's own.
struct Place {
    disk: Disk,
    folder: PathBuf,
    path: PathBuf,
}

impl Place {
    fn open(destination: &Path) -> SetResult<Self> {
        if !is_full_path(destination) {
            return Err(SetError::Path);
        }
        let (Some(parent), Some(leaf)) = (destination.parent(), destination.file_name()) else {
            return Err(SetError::DestinationFolder {
                path: destination.to_owned(),
            });
        };
        let folder = crate::engine::state::resolve(parent);
        Ok(Self {
            disk: Disk::open(&folder).map_err(|error| destination_open_error(&folder, &error))?,
            path: folder.join(leaf),
            folder,
        })
    }

    /// The file that has the chosen name now. A folder or a link there is refused.
    fn file(&self) -> SetResult<Option<FileSeen>> {
        match destination_entry(&self.disk, &self.path, &self.folder)? {
            Some(true) => Err(SetError::DestinationFolder {
                path: self.path.clone(),
            }),
            Some(false) => self
                .disk
                .file_seen(&self.path)
                .map_err(|error| destination_error(&self.folder, error)),
            None => Ok(None),
        }
    }

    /// Whether the file in `agreed`, which the person agreed to lose, has the chosen name now. Any
    /// other file there is refused.
    fn holds_agreed(&self, agreed: Option<&FileSeen>) -> SetResult<bool> {
        match self.file()? {
            Some(file) if Some(&file) != agreed => Err(SetError::DestinationExists {
                path: self.path.clone(),
                file,
            }),
            found => Ok(found.is_some()),
        }
    }

    /// Gives the finished file at `temporary` the chosen name: over the file the person agreed to
    /// lose, and over nothing else. `before_a_copy` runs where the drive, or a program that holds
    /// the file on Windows, leaves no other way than to write the file a second time.
    fn publish(
        &self,
        temporary: &Path,
        agreed: Option<&FileSeen>,
        before_a_copy: impl FnOnce() -> SetResult<()>,
    ) -> SetResult<()> {
        let published = if self.holds_agreed(agreed)? {
            self.disk.publish_over(temporary, &self.path)
        } else {
            match self.disk.publish(temporary, &self.path) {
                Ok(true) => Ok(()),
                Ok(false) => {
                    before_a_copy()?;
                    self.disk.copy_new(temporary, &self.path)
                }
                Err(error) => Err(error),
            }
        };
        let Err(error) = published else {
            return Ok(());
        };
        let taken =
            matches!(&error, Error::File(error) if error.kind() == io::ErrorKind::AlreadyExists);
        // What has the name now says more than the step that was refused.
        Err(match self.file() {
            Err(
                refusal @ (SetError::DestinationFolder { .. } | SetError::DestinationLink { .. }),
            ) => refusal,
            Ok(Some(file)) if taken => SetError::DestinationExists {
                path: self.path.clone(),
                file,
            },
            Ok(_) | Err(_) => destination_error(&self.folder, error),
        })
    }

    /// A free name beside the chosen one for the file while it is written.
    fn temporary(&self) -> SetResult<PathBuf> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let pid = std::process::id();
        let (begin, end) = TEMPORARY;
        for attempt in 0..64_u32 {
            let path = self
                .folder
                .join(format!("{begin}{pid}-{nonce}-{attempt}{end}"));
            match self.disk.stat(&path) {
                Ok(None) => return Ok(path),
                Ok(Some(_)) | Err(Error::Unsafe) => {}
                Err(error) => return Err(destination_error(&self.folder, error)),
            }
        }
        Err(Error::File(io::ErrorKind::AlreadyExists.into()).into())
    }

    /// Reads the finished archive at `temporary` back against its `record`.
    fn read_back(&self, temporary: &Path, record: &ArchiveRecord, title: u32) -> SetResult<()> {
        let (file, size) = self
            .disk
            .open_read(temporary)
            .map_err(|error| destination_error(&self.folder, error))?;
        if size > MAX_ARCHIVE {
            return Err(ArchiveError::ArchiveTooLarge.into());
        }
        let read = |error| readback_error(&self.folder, error);
        let mut archive = ZipArchive::new(file).map_err(|error| read(zip_error(error)))?;
        let plan = plan_zip(&mut archive, temporary, title).map_err(read)?;
        if plan.record.as_ref().ok_or(ArchiveError::BadRecord)? != record {
            return Err(ArchiveError::BadRecord.into());
        }
        let hashed = hash_zip(&mut archive, &plan).map_err(read)?;
        verify_extracted(&plan, &hashed)
    }
}

/// What an export puts into its archive.
struct Contents {
    dirs: Vec<String>,
    files: BTreeMap<String, Stamp>,
}

impl Contents {
    fn of(tree: &Tree) -> SetResult<Self> {
        let mut shape = PlanShape::new();
        let mut files: BTreeMap<String, Stamp> = BTreeMap::new();
        for (relative, stamp) in &tree.0 {
            let Some(text) = slash_path(relative) else {
                return Err(Error::Unsafe.into());
            };
            if metadata_path(&text) {
                continue;
            }
            let parts: Vec<String> = text.split('/').map(str::to_owned).collect();
            if !matches!(parts.first().map(String::as_str), Some("saves" | "storage")) {
                continue;
            }
            match stamp {
                None => shape.add(&parts, true, 0, None)?,
                Some(stamp) => {
                    shape.add(&parts, false, stamp.bytes, Some(Origin::Bytes(Vec::new())))?;
                    files.insert(text, stamp.clone());
                }
            }
        }
        let dirs = shape.finish(None).dirs;
        if 1 + files.len() + dirs.len() > MAX_ENTRIES {
            return Err(ArchiveError::TooManyEntries.into());
        }
        if !files.keys().any(|path| path.starts_with("saves/")) {
            return Err(Error::Empty.into());
        }
        Ok(Self { dirs, files })
    }
}

impl Saves {
    /// Reads `from` into a zip at `destination`: written under a temporary name beside it, read
    /// back against the set, then given the chosen name. `agreed` is the one file there the person
    /// agreed to lose, as it was when they were asked.
    ///
    /// # Errors
    ///
    /// Refuses a source that is empty, damaged or has a link, a destination that is not a full path
    /// or holds a folder or link, any other file there than `agreed`, and any failure of writing or
    /// reading back the archive.
    pub fn export(
        &self,
        from: Source<'_>,
        destination: &Path,
        agreed: Option<&FileSeen>,
    ) -> SetResult<()> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        let source = self.source_data(&from)?;
        if !valid_name(&source.label) {
            return Err(SetError::BadName);
        }
        let contents = Contents::of(&source.tree)?;
        let place = Place::open(destination)?;
        place.holds_agreed(agreed)?;
        let temporary = place.temporary()?;
        let record = ArchiveRecord {
            format: FORMAT,
            title: format!("{:08X}", self.id()),
            name: source.label.clone(),
            seconds: now_seconds()?,
            files: contents.files,
        };
        let work = self
            .begin_job(Op::Export {
                temporary: temporary.clone(),
            })
            .map_err(|error| super::at_store(&base, error))?;
        let file = match place.disk.new_file(&temporary) {
            Ok(file) => file,
            Err(error) => {
                // No temporary came into being, so nothing is left to clean up at the next look.
                drop(self.clear_work(&work));
                return Err(destination_error(&place.folder, error));
            }
        };
        self.write_archive(file, &source.path, &contents.dirs, &record, &place.folder)?;
        place.read_back(&temporary, &record, self.id())?;
        let published = place.publish(&temporary, agreed, || {
            let copying = Op::ExportCopy {
                temporary: temporary.clone(),
                copy: place.path.clone(),
            };
            self.set_op(&work, copying)
                .map_err(|error| super::at_store(&base, error))
        });
        // What another end leaves is cleaned up by its record at the next look.
        let over =
            published.is_ok() || matches!(published, Err(SetError::DestinationExists { .. }));
        if over && place.disk.drop_name(&temporary).is_ok() {
            let cleared = self.clear_work(&work);
            published?;
            cleared.map_err(|error| super::at_store(&base, error))?;
            return Ok(());
        }
        published
    }

    /// Writes the set at `source` into the new `file` of the folder `parent`: its `dirs`, the
    /// files of `record`, each checked against its stamp, and the record itself.
    fn write_archive(
        &self,
        file: fs::File,
        source: &Path,
        dirs: &[String],
        record: &ArchiveRecord,
        parent: &Path,
    ) -> SetResult<()> {
        let title = &record.title;
        let mut zip = ZipWriter::new(file);
        let dir_options = SimpleFileOptions::default();
        for dir in dirs {
            zip.add_directory(format!("{title}/{dir}/"), dir_options)
                .map_err(|error| destination_error(parent, zip_write(error)))?;
        }
        let file_options =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (relative, expected) in &record.files {
            zip.start_file(format!("{title}/{relative}"), file_options)
                .map_err(|error| destination_error(parent, zip_write(error)))?;
            let (mut input, size) = self
                .disk
                .open_read(&source.join(path_from_slash(relative)))?;
            if size != expected.bytes {
                return Err(Error::Integrity.into());
            }
            let mut hasher = Hasher::new();
            let mut bytes = 0_u64;
            let mut buffer = [0_u8; 16 * 1024];
            loop {
                let count = match input.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(Error::File(error).into()),
                };
                bytes = bytes.checked_add(count as u64).ok_or(Error::Integrity)?;
                if bytes > expected.bytes {
                    return Err(Error::Integrity.into());
                }
                hasher.update(&buffer[..count]);
                zip.write_all(&buffer[..count])
                    .map_err(|error| destination_error(parent, Error::File(error)))?;
            }
            if bytes != expected.bytes || hasher.finish() != expected.sha256 {
                return Err(Error::Integrity.into());
            }
        }
        let record_bytes = serde_json::to_vec(record).map_err(|_| Error::Integrity)?;
        if record_bytes.len() as u64 > MAX_RECORD {
            return Err(ArchiveError::BadRecord.into());
        }
        zip.start_file(RECORD_NAME, file_options)
            .map_err(|error| destination_error(parent, zip_write(error)))?;
        zip.write_all(&record_bytes)
            .map_err(|error| destination_error(parent, Error::File(error)))?;
        zip.finish()
            .map_err(|error| destination_error(parent, zip_write(error)))?
            .sync_all()
            .map_err(|error| destination_error(parent, Error::File(error)))
    }

    /// Reads a zip or a folder holding a save set for this title as a new named set.
    ///
    /// # Errors
    ///
    /// Refuses a source that is not a full path, any hostile or damaged archive or folder, a taken
    /// name and a store that cannot be read without links.
    pub fn import(&self, source: &Path, name: Option<&str>) -> SetResult<NamedSet> {
        let base = self.base();
        let _held = self
            .enter()
            .map_err(|error| super::at_store(&base, error))?;
        self.recover()
            .map_err(|error| super::at_store(&base, error))?;
        let opened = open_source(source)?;
        let our_title = self.id();
        let (is_dir, leaf) = match &opened {
            SourceRead::Folder { leaf, .. } => (true, leaf.clone()),
            SourceRead::File { leaf, .. } => (false, Some(leaf.clone())),
        };
        let (plan, mut zip) = match &opened {
            SourceRead::Folder { disk, root, .. } => {
                if folder_has_ps5(disk, root) {
                    return Err(ArchiveError::Ps5.into());
                }
                let layout = classify_folder(disk, root, root, our_title, true)?;
                let FolderLayout { kind, record_dirs } = layout;
                let plan = match kind {
                    FolderKind::Larp {
                        root: payload_root,
                        source_prefix,
                    } => plan_larp_folder(
                        disk,
                        &payload_root,
                        &source_prefix,
                        &record_dirs,
                        our_title,
                    )?,
                    FolderKind::Slots { slots_dir } => {
                        let names = visible_names(disk, &slots_dir)?;
                        let mut slots = Vec::new();
                        for name in names {
                            let folder = slots_dir.join(&name);
                            if xbox::is_slot_name(&name) && is_folder(disk, &folder)? {
                                slots.push((name, folder));
                            }
                        }
                        plan_slots_folder(disk, slots, root, &record_dirs, our_title)?
                    }
                    FolderKind::BareSlot { folder, dir } => {
                        plan_slots_folder(disk, vec![(folder, dir)], root, &record_dirs, our_title)?
                    }
                };
                (plan, None)
            }
            SourceRead::File { disk, path, .. } => {
                let (mut file, size) = disk.open_read(path).map_err(|error| match error {
                    Error::Unsafe => chosen_source_refusal(path),
                    Error::Changed | Error::Integrity => SetError::Source {
                        path: path.clone(),
                        problem: SourceProblem::Changed,
                    },
                    Error::File(error) => source_io_error(path, &error),
                    other => other.into(),
                })?;
                if begins_ps5_file(&mut file).map_err(|error| source_io_error(path, &error))? {
                    return Err(ArchiveError::Ps5.into());
                }
                file.seek(SeekFrom::Start(0))
                    .map_err(|error| source_io_error(path, &error))?;
                if size > MAX_ARCHIVE {
                    return Err(ArchiveError::ArchiveTooLarge.into());
                }
                let mut archive = ZipArchive::new(file)
                    .map_err(|error| zip_source_error(path, zip_error(error)))?;
                let plan = plan_zip(&mut archive, path, our_title)
                    .map_err(|error| zip_source_error(path, error))?;
                (plan, Some(archive))
            }
        };
        let chosen = match name {
            Some(name) => {
                self.check_name(name, None)?;
                name.to_owned()
            }
            None => {
                let base_name = import_base(&plan, leaf.as_deref(), is_dir);
                self.auto_name(&base_name, None)?
            }
        };
        let store = self.data.path().join("save-store");
        let base_existed = self.disk.missing(&base)?.is_none();
        let store_existed = self.disk.missing(&store)?.is_none();
        let work = self
            .begin_job(Op::Import { number: 0 })
            .map_err(|error| super::at_store(&base, error))?;
        let staged = work.join(STAGED);
        let files = staged.join(FILES);
        let result: SetResult<Published> = (|| {
            self.disk.create(&staged)?;
            let extracted = match (&mut zip, &opened) {
                (Some(archive), SourceRead::File { path, .. }) => {
                    extract_zip(archive, &plan, &self.disk, &files, path)?
                }
                (None, SourceRead::Folder { disk, root, .. }) => {
                    extract_folder(disk, root, &plan, &self.disk, &files)?
                }
                _ => return Err(Error::Integrity.into()),
            };
            if plan.validate_slots {
                validate_larp_slots(&self.disk, &plan, &files)?;
            }
            let named = base.join(NAMED);
            self.disk.ensure(&named)?;
            let number = self.next_number(&named)?;
            self.set_op(&work, Op::Import { number })?;
            let next = number.checked_add(1).ok_or(Error::Integrity)?;
            self.bump_number(&work, &named, next)?;
            self.publish_named(
                &staged,
                number,
                chosen,
                NamedSource::Import,
                None,
                extracted,
            )
        })();
        match result {
            Ok(Published::Whole(published)) => {
                // The set is in its place and whole; a work folder that will not clear waits for
                // the next look under the job's record instead of turning the success into an
                // error.
                drop(self.clear_work(&work));
                Ok(published)
            }
            // The file it came from is still there and the job stays for the next look, so a
            // person loses nothing.
            Ok(Published::Held(published, _)) => Ok(published),
            Err(error) => match self.recover_import(&work) {
                // The set got its place and is whole: that set is the import's result.
                Ok(Some(published)) => Ok(published),
                _ => {
                    self.cleanup_import_dirs(&base, &store, base_existed, store_existed);
                    Err(error)
                }
            },
        }
    }

    fn cleanup_import_dirs(
        &self,
        base: &Path,
        store: &Path,
        base_existed: bool,
        store_existed: bool,
    ) {
        if base_existed {
            return;
        }
        let empty = |path: &Path| self.disk.children(path).is_ok_and(|names| names.is_empty());
        if empty(base) {
            drop(self.disk.remove_empty(base));
        }
        if !store_existed && empty(store) {
            drop(self.disk.remove_empty(store));
        }
    }
}
