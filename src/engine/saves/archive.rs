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
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::named::{FILES, NAMED, NamedSet, NamedSource, Op, STAGED, valid_name};
use super::store::sharing_violation;
use super::tree::{Disk, Stamp, Tree};
use super::{Error, FileSeen, Saves, SetError, SetResult, Source, SourceProblem};
use crate::engine::fetch::record::Hasher;
use crate::engine::fetch::unpack::{ZipName, device_name, folded, zip_parts};

const FORMAT: u32 = 1;
const RECORD_NAME: &str = "sixstar-saves.json";
const MAX_ENTRIES: usize = 4096;
const MAX_UNPACKED: u64 = 96 << 20;
const MAX_ARCHIVE: u64 = 64 << 20;
const MAX_RECORD: u64 = 16 << 20;
const MAX_FOLDERS: usize = 10;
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

struct Planned {
    path: String,
    size: u64,
    zip: Option<usize>,
}

struct Plan {
    dirs: Vec<String>,
    files: Vec<Planned>,
    record: Option<ArchiveRecord>,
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
        zip: Option<usize>,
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
                            self.files.push(Planned {
                                path: prefix.clone(),
                                size,
                                zip,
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

fn plan_zip(archive: &mut ZipArchive<fs::File>, our_title: u32) -> SetResult<Plan> {
    let our_hex = format!("{our_title:08X}");
    let count = archive.len();
    if count > MAX_ENTRIES {
        return Err(ArchiveError::TooManyEntries.into());
    }
    // The reader keeps the last of them and does not say which name it was.
    if archive.has_duplicate_names() {
        return Err(ArchiveError::Repeated.into());
    }
    let mut shape = PlanShape::new();
    let mut record_index = None;
    let mut saw_title = false;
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
        if parts.len() == 1 && parts[0] == RECORD_NAME {
            if is_dir {
                return Err(ArchiveError::BadRecord.into());
            }
            if record_index.is_some() {
                return Err(ArchiveError::Duplicate {
                    first: RECORD_NAME.to_owned(),
                    second: RECORD_NAME.to_owned(),
                }
                .into());
            }
            record_index = Some(index);
            continue;
        }
        let top = &parts[0];
        if !is_title_name(top) {
            return Err(ArchiveError::Shape.into());
        }
        if !top.eq_ignore_ascii_case(&our_hex) {
            return Err(ArchiveError::WrongTitle {
                archive: top.clone(),
                ours: our_hex,
            }
            .into());
        }
        saw_title = true;
        if parts.len() == 1 {
            if !is_dir {
                return Err(ArchiveError::FileAsFolder.into());
            }
            continue;
        }
        let relative = &parts[1..];
        let head = &relative[0];
        if relative.len() == 1 && !is_dir && is_launcher_file(head) {
            continue;
        }
        if head != "saves" && head != "storage" {
            return Err(ArchiveError::Unexpected.into());
        }
        if relative.len() == 1 && !is_dir {
            return Err(ArchiveError::FileAsFolder.into());
        }
        if is_dir {
            shape.add(relative, true, 0, None)?;
        } else {
            shape.add(relative, false, entry.size(), Some(index))?;
        }
    }
    if !saw_title {
        return Err(ArchiveError::Shape.into());
    }
    let record = match record_index {
        Some(index) => {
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
            Some(parse_record(&bytes, our_title)?)
        }
        None => None,
    };
    let mut plan = shape.finish(None);
    if let Some(record) = record {
        check_record_plan(&plan, &record)?;
        plan.record = Some(record);
    }
    if !has_saves(&plan) {
        return Err(ArchiveError::NoSaves.into());
    }
    Ok(plan)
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

/// The title's folder in the chosen one, whatever lies beside it, and the record beside both. Only
/// names are read there: a neighbour is never judged, opened or followed.
fn find_title(
    source: &Disk,
    chosen: &Path,
    our_title: u32,
) -> SetResult<Option<(PathBuf, Option<ArchiveRecord>)>> {
    let our_hex = format!("{our_title:08X}");
    let names = source
        .names(chosen)
        .map_err(|error| listing_error(chosen, error))?;
    let is_ours = |name: &str| name.eq_ignore_ascii_case(&our_hex);
    // The title's own folder was chosen: it is judged whole, whatever another copy in it holds.
    if chosen
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(is_ours)
        && names.iter().any(|name| {
            ["saves", "storage"]
                .iter()
                .any(|own| name.eq_ignore_ascii_case(own))
        })
    {
        return Ok(None);
    }
    let mut ours = names
        .iter()
        .filter_map(|name| name.to_str())
        .filter(|name| is_ours(name));
    let Some(name) = ours.next() else {
        return Ok(None);
    };
    if let Some(second) = ours.next() {
        return Err(ArchiveError::Duplicate {
            first: name.to_owned(),
            second: second.to_owned(),
        }
        .into());
    }
    let title_root = chosen.join(name);
    if !stat_source(source, &title_root)?.0 {
        return Ok(None);
    }
    if names.iter().all(|name| name != RECORD_NAME) {
        return Ok(Some((title_root, None)));
    }
    let alone = names
        .iter()
        .filter_map(|name| name.to_str())
        .filter(|name| is_ours(name) || *name == RECORD_NAME || is_metadata(name))
        .count()
        == names.len();
    let record = match read_record(source, &chosen.join(RECORD_NAME), our_title) {
        // Among other things it can be another title's, or no record at all.
        Err(SetError::Archive(
            ArchiveError::WrongTitle { .. }
            | ArchiveError::Link
            | ArchiveError::Special
            | ArchiveError::FolderAsFile,
        )) if !alone => None,
        Err(SetError::Archive(ArchiveError::FolderAsFile)) => {
            return Err(ArchiveError::BadRecord.into());
        }
        other => Some(other?),
    };
    Ok(Some((title_root, record)))
}

fn read_record(source: &Disk, path: &Path, our_title: u32) -> SetResult<ArchiveRecord> {
    if stat_source(source, path)?.0 {
        return Err(ArchiveError::FolderAsFile.into());
    }
    let bytes = source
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

fn locate_folder(
    source: &Disk,
    chosen: &Path,
    our_title: u32,
) -> SetResult<(PathBuf, Option<ArchiveRecord>)> {
    if let Some(found) = find_title(source, chosen, our_title)? {
        return Ok(found);
    }
    let our_hex = format!("{our_title:08X}");
    let entries = visible(list_dir(source, chosen)?);
    let has_saves = entries.iter().any(|entry| entry.name == "saves");
    let (title_root, record_path) = if has_saves {
        if let Some(leaf) = chosen.file_name().and_then(|name| name.to_str())
            && let Some(other) = title_name(leaf)
            && !other.eq_ignore_ascii_case(&our_hex)
        {
            return Err(ArchiveError::WrongTitle {
                archive: other,
                ours: our_hex,
            }
            .into());
        }
        let record = entries.iter().find(|entry| entry.name == RECORD_NAME);
        if record.is_some_and(|entry| entry.dir) {
            return Err(ArchiveError::BadRecord.into());
        }
        for entry in &entries {
            let allowed = match entry.name.as_str() {
                "saves" | "storage" => entry.dir,
                name if is_launcher_file(name) || name == RECORD_NAME => !entry.dir,
                _ => false,
            };
            if !allowed {
                return Err(if entry.name == "saves" || entry.name == "storage" {
                    ArchiveError::FileAsFolder.into()
                } else {
                    ArchiveError::Unexpected.into()
                });
            }
        }
        (chosen.to_owned(), record.map(|entry| entry.path.clone()))
    } else {
        let record = entries.iter().find(|entry| entry.name == RECORD_NAME);
        if record.is_some_and(|entry| entry.dir) {
            return Err(ArchiveError::BadRecord.into());
        }
        let others: Vec<&DirEntry> = entries
            .iter()
            .filter(|entry| entry.name != RECORD_NAME)
            .collect();
        let dirs: Vec<&DirEntry> = others.iter().copied().filter(|entry| entry.dir).collect();
        if dirs.len() != 1 || others.iter().any(|entry| !entry.dir) {
            return Err(if others.iter().any(|entry| !entry.dir) {
                ArchiveError::Unexpected.into()
            } else {
                ArchiveError::Shape.into()
            });
        }
        let child = dirs[0];
        if let Some(other) = title_name(&child.name)
            && !other.eq_ignore_ascii_case(&our_hex)
        {
            return Err(ArchiveError::WrongTitle {
                archive: other,
                ours: our_hex,
            }
            .into());
        }
        (child.path.clone(), record.map(|entry| entry.path.clone()))
    };
    let record = record_path
        .map(|path| read_record(source, &path, our_title))
        .transpose()?;
    Ok((title_root, record))
}

fn plan_folder(source: &Disk, title_root: &Path, record: Option<ArchiveRecord>) -> SetResult<Plan> {
    let mut shape = PlanShape::new();
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(title_root.to_owned(), Vec::new())];
    while let Some((dir, relative)) = stack.pop() {
        for entry in visible(list_dir(source, &dir)?) {
            if relative.is_empty() {
                if entry.name == RECORD_NAME {
                    if entry.dir {
                        return Err(ArchiveError::BadRecord.into());
                    }
                    continue;
                }
                if is_launcher_file(&entry.name) && !entry.dir {
                    continue;
                }
                if entry.name != "saves" && entry.name != "storage" {
                    return Err(ArchiveError::Unexpected.into());
                }
                if !entry.dir {
                    return Err(ArchiveError::FileAsFolder.into());
                }
            }
            let mut parts = relative.clone();
            parts.push(entry.name);
            if entry.dir {
                shape.add(&parts, true, 0, None)?;
                stack.push((entry.path, parts));
            } else {
                shape.add(&parts, false, entry.size, None)?;
            }
        }
    }
    let mut plan = shape.finish(None);
    if let Some(record) = record {
        check_record_plan(&plan, &record)?;
        plan.record = Some(record);
    }
    if !has_saves(&plan) {
        return Err(ArchiveError::NoSaves.into());
    }
    Ok(plan)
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
        let index = planned.zip.ok_or(Error::Integrity)?;
        let mut entry = archive
            .by_index(index)
            .map_err(|error| zip_source_error(source, zip_error(error)))?;
        let relative = path_from_slash(&planned.path);
        let target = files_root.join(&relative);
        if let Some(parent) = target.parent() {
            disk.ensure(parent)?;
        }
        let mut output = disk.new_file(&target)?;
        let stamp = copy_stream(
            &mut entry,
            &mut output,
            &mut total,
            Some(planned.size),
            |error| {
                if error.raw_os_error().is_some() {
                    source_io_error(source, &error)
                } else {
                    SetError::from(ArchiveError::Corrupt)
                }
            },
        )?;
        tree.0.insert(relative, Some(stamp.clone()));
        stamps.insert(planned.path.clone(), stamp);
    }
    verify_extracted(plan, &stamps)?;
    finish_tree(disk, files_root, &plan.dirs, tree)
}

fn extract_folder(
    source: &Disk,
    title_root: &Path,
    plan: &Plan,
    disk: &Disk,
    files_root: &Path,
) -> SetResult<Tree> {
    let mut tree = prepare_files(disk, files_root, &plan.dirs)?;
    let mut total = 0_u64;
    let mut stamps = BTreeMap::new();
    for planned in &plan.files {
        let input_path = title_root.join(path_from_slash(&planned.path));
        let (mut input, size) = source.open_read(&input_path).map_err(|error| match error {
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
        let relative = path_from_slash(&planned.path);
        let target = files_root.join(&relative);
        if let Some(parent) = target.parent() {
            disk.ensure(parent)?;
        }
        let mut output = disk.new_file(&target)?;
        let stamp = copy_stream(
            &mut input,
            &mut output,
            &mut total,
            Some(planned.size),
            |error| source_io_error(&input_path, &error),
        )?;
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
        let index = planned.zip.ok_or(Error::Integrity)?;
        let mut entry = archive.by_index(index).map_err(zip_error)?;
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
        let plan = plan_zip(&mut archive, title).map_err(read)?;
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
                    shape.add(&parts, false, stamp.bytes, None)?;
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
        let (plan, title_root, mut zip) = match &opened {
            SourceRead::Folder { disk, root, .. } => {
                let (title_root, record) = locate_folder(disk, root, our_title)?;
                let plan = plan_folder(disk, &title_root, record)?;
                (plan, Some(title_root), None)
            }
            SourceRead::File { disk, path, .. } => {
                let (file, size) = disk.open_read(path).map_err(|error| match error {
                    Error::Unsafe => chosen_source_refusal(path),
                    Error::Changed | Error::Integrity => SetError::Source {
                        path: path.clone(),
                        problem: SourceProblem::Changed,
                    },
                    Error::File(error) => source_io_error(path, &error),
                    other => other.into(),
                })?;
                if size > MAX_ARCHIVE {
                    return Err(ArchiveError::ArchiveTooLarge.into());
                }
                let mut archive = ZipArchive::new(file)
                    .map_err(|error| zip_source_error(path, zip_error(error)))?;
                let plan = plan_zip(&mut archive, our_title)
                    .map_err(|error| zip_source_error(path, error))?;
                (plan, None, Some(archive))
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
        self.disk.create(&staged)?;
        let extracted = match (&mut zip, &title_root, &opened) {
            (Some(archive), None, SourceRead::File { path, .. }) => {
                extract_zip(archive, &plan, &self.disk, &files, path)
            }
            (None, Some(root), SourceRead::Folder { disk, .. }) => {
                extract_folder(disk, root, &plan, &self.disk, &files)
            }
            _ => Err(Error::Integrity.into()),
        };
        let extracted = match extracted {
            Ok(tree) => tree,
            Err(error) => {
                if matches!(error, SetError::Archive(_)) {
                    drop(self.clear_work(&work));
                    self.cleanup_import_dirs(&base, &store, base_existed, store_existed);
                }
                return Err(error);
            }
        };
        let named = base.join(NAMED);
        self.disk.ensure(&named)?;
        let number = self.next_number(&named)?;
        self.set_op(&work, Op::Import { number })?;
        let next = number.checked_add(1).ok_or(Error::Integrity)?;
        self.bump_number(&work, &named, next)?;
        let published = self.publish_named(
            &staged,
            number,
            chosen,
            NamedSource::Import,
            None,
            extracted,
        )?;
        self.clear_work(&work)?;
        Ok(published)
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
