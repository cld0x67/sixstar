//! The portable save archive and the safe reading of archives and folders.
//!
//! An archive holds `<title>/saves/...`, `<title>/storage/...` and `sixstar-saves.json` at its top.
//! Export writes it beside the chosen file under a temporary name, reads it back against the set and
//! only then renames it over the chosen path. Import reads a zip or a folder through one bounded,
//! link-free check: every refusal is a kind of its own and nothing is written outside the work
//! folder.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::named::{FILES, NAMED, NamedSet, NamedSource, Op, STAGED, valid_name};
use super::tree::{Disk, Stamp, Tree};
use super::{Error, Saves, SetError, SetResult, Source, SourceProblem};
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
    let paths = disk.children(dir).map_err(|error| match error {
        Error::Unsafe => SetError::Archive(ArchiveError::BadName),
        Error::File(error) => source_io_error(dir, &error),
        other => other.into(),
    })?;
    let mut list = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(ArchiveError::BadName)?;
        check_component(name)?;
        let (dir_entry, size) = match disk.stat(&path) {
            Ok(Some(found)) => found,
            Ok(None) => {
                return Err(SetError::Source {
                    path,
                    problem: SourceProblem::Changed,
                });
            }
            Err(Error::Unsafe) => return Err(classify_refusal(&path)),
            Err(Error::File(error)) => return Err(source_io_error(&path, &error)),
            Err(error) => return Err(error.into()),
        };
        let name = name.to_owned();
        list.push(DirEntry {
            path,
            name,
            dir: dir_entry,
            size,
        });
    }
    list.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

fn visible(entries: Vec<DirEntry>) -> Vec<DirEntry> {
    entries
        .into_iter()
        .filter(|entry| !is_metadata(&entry.name))
        .collect()
}

fn locate_folder(
    source: &Disk,
    chosen: &Path,
    our_title: u32,
) -> SetResult<(PathBuf, Option<ArchiveRecord>)> {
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
    let record = match record_path {
        Some(path) => {
            let bytes = source
                .read_bytes(&path, MAX_RECORD)
                .map_err(|error| match error {
                    Error::Integrity => SetError::Archive(ArchiveError::BadRecord),
                    Error::Unsafe => classify_refusal(&path),
                    Error::Changed => SetError::Source {
                        path: path.clone(),
                        problem: SourceProblem::Changed,
                    },
                    Error::File(error) => source_io_error(&path, &error),
                    other => SetError::from(other),
                })?;
            Some(parse_record(&bytes, our_title)?)
        }
        None => None,
    };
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
    if !source.is_absolute()
        || source
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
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
    match disk.stat(&leaf_path) {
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
        // PLACEHOLDER(copy): the default name of a set imported from a source with no usable name.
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
        // PLACEHOLDER(copy): the default name of a set imported from a source with no usable name.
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

/// Removes the temporary archive an export recorded, and only that plain file. A path this
/// system cannot use, or a folder or file it cannot reach or remove, leaves everything as it is:
/// the temporary never fails an opening or another operation.
pub(super) fn clean_temporary(path: &Path) {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return;
    }
    let Some(parent) = path.parent() else {
        return;
    };
    let Some(leaf) = path.file_name() else {
        return;
    };
    let Ok(disk) = Disk::open(parent) else {
        return;
    };
    let target = parent.join(leaf);
    if matches!(disk.file(&target), Ok(true)) {
        drop(disk.remove_file(&target));
    }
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

/// What a chosen export destination is now: `Some(true)` a folder, `Some(false)` a plain file,
/// `None` missing. A link, a special file or a hard-linked file is refused as a link.
fn destination_entry(disk: &Disk, path: &Path, folder: &Path) -> SetResult<Option<bool>> {
    match disk.stat(path) {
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

impl Saves {
    /// Reads `from` into a zip at `destination`: written under a temporary name beside it, read
    /// back against the set, then renamed over the chosen path. `replace` says the person was
    /// asked before an existing file there was replaced.
    ///
    /// # Errors
    ///
    /// Refuses a source that is empty, damaged or has a link, a destination that is not a full path
    /// or holds a folder or link, an existing file when `replace` is false, and any failure of
    /// writing or reading back the archive.
    pub fn export(&self, from: Source<'_>, destination: &Path, replace: bool) -> SetResult<()> {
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
        let mut shape = PlanShape::new();
        let mut files: BTreeMap<String, Stamp> = BTreeMap::new();
        for (relative, stamp) in &source.tree.0 {
            let Some(text) = slash_path(relative) else {
                return Err(Error::Unsafe.into());
            };
            if metadata_path(&text) {
                continue;
            }
            let head = text.split('/').next().unwrap_or_default();
            if head != "saves" && head != "storage" {
                continue;
            }
            let parts: Vec<String> = text.split('/').map(str::to_owned).collect();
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
        if files.is_empty() || !files.keys().any(|path| path.starts_with("saves/")) {
            return Err(Error::Empty.into());
        }
        if !destination.is_absolute()
            || destination
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(SetError::Path);
        }
        let Some(leaf) = destination.file_name() else {
            return Err(SetError::DestinationFolder {
                path: destination.to_owned(),
            });
        };
        let parent_raw = destination.parent().ok_or(SetError::Path)?;
        let parent = crate::engine::state::resolve(parent_raw);
        let dest_path = parent.join(leaf);
        let disk = Disk::open(&parent).map_err(|error| destination_open_error(&parent, &error))?;
        match destination_entry(&disk, &dest_path, &parent)? {
            Some(true) => {
                return Err(SetError::DestinationFolder { path: dest_path });
            }
            Some(false) if !replace => {
                return Err(SetError::DestinationExists { path: dest_path });
            }
            Some(false) | None => {}
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let pid = std::process::id();
        let mut chosen_temp = None;
        for attempt in 0..64_u32 {
            let candidate = format!(".sixstar-export-{pid}-{nonce}-{attempt}.tmp");
            let path = parent.join(&candidate);
            match disk.stat(&path) {
                Ok(None) => {
                    chosen_temp = Some(candidate);
                    break;
                }
                Ok(Some(_)) | Err(Error::Unsafe) => {}
                Err(error) => return Err(destination_error(&parent, error)),
            }
        }
        let temp_name = chosen_temp.ok_or_else(|| {
            SetError::from(Error::File(io::Error::from(io::ErrorKind::AlreadyExists)))
        })?;
        let temp_path = parent.join(&temp_name);
        let title = format!("{:08X}", self.id());
        let record = ArchiveRecord {
            format: FORMAT,
            title: title.clone(),
            name: source.label.clone(),
            seconds: now_seconds()?,
            files: files.clone(),
        };
        let work = self
            .begin_job(Op::Export {
                temporary: temp_path.clone(),
            })
            .map_err(|error| super::at_store(&base, error))?;
        let file = match disk.new_file(&temp_path) {
            Ok(file) => file,
            Err(error) => {
                // No temporary came into being, so nothing is left to clean up at the next look.
                drop(self.clear_work(&work));
                return Err(destination_error(&parent, error));
            }
        };
        let mut zip = ZipWriter::new(file);
        let dir_options = SimpleFileOptions::default();
        for dir in &dirs {
            zip.add_directory(format!("{title}/{dir}/"), dir_options)
                .map_err(|error| destination_error(&parent, zip_write(error)))?;
        }
        let file_options =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (relative, expected) in &files {
            zip.start_file(format!("{title}/{relative}"), file_options)
                .map_err(|error| destination_error(&parent, zip_write(error)))?;
            let source_path = source.path.join(path_from_slash(relative));
            let (mut input, size) = self.disk.open_read(&source_path)?;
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
                    .map_err(|error| destination_error(&parent, Error::File(error)))?;
            }
            if bytes != expected.bytes || hasher.finish() != expected.sha256 {
                return Err(Error::Integrity.into());
            }
        }
        let record_bytes = serde_json::to_vec(&record).map_err(|_| Error::Integrity)?;
        if record_bytes.len() as u64 > MAX_RECORD {
            return Err(ArchiveError::BadRecord.into());
        }
        zip.start_file(RECORD_NAME, file_options)
            .map_err(|error| destination_error(&parent, zip_write(error)))?;
        zip.write_all(&record_bytes)
            .map_err(|error| destination_error(&parent, Error::File(error)))?;
        let file = zip
            .finish()
            .map_err(|error| destination_error(&parent, zip_write(error)))?;
        file.sync_all()
            .map_err(|error| destination_error(&parent, Error::File(error)))?;
        drop(file);
        let (file, size) = disk
            .open_read(&temp_path)
            .map_err(|error| destination_error(&parent, error))?;
        if size > MAX_ARCHIVE {
            return Err(ArchiveError::ArchiveTooLarge.into());
        }
        let mut archive =
            ZipArchive::new(file).map_err(|error| readback_error(&parent, zip_error(error)))?;
        let plan =
            plan_zip(&mut archive, self.id()).map_err(|error| readback_error(&parent, error))?;
        let parsed = plan.record.as_ref().ok_or(ArchiveError::BadRecord)?;
        if parsed != &record {
            return Err(ArchiveError::BadRecord.into());
        }
        let hashed =
            hash_zip(&mut archive, &plan).map_err(|error| readback_error(&parent, error))?;
        if hashed.len() != record.files.len() {
            return Err(ArchiveError::ExtraMember.into());
        }
        for (key, expected) in &record.files {
            let actual = hashed.get(key).ok_or(ArchiveError::MissingMember)?;
            if actual.bytes != expected.bytes {
                return Err(ArchiveError::SizeMismatch.into());
            }
            if actual.sha256 != expected.sha256 {
                return Err(ArchiveError::HashMismatch.into());
            }
        }
        // Windows cannot rename a file this handle is still open on.
        drop(archive);
        match destination_entry(&disk, &dest_path, &parent)? {
            Some(true) => {
                return Err(SetError::DestinationFolder { path: dest_path });
            }
            Some(false) if !replace => {
                let removed = disk.remove_file(&temp_path).is_ok();
                if removed {
                    drop(self.clear_work(&work));
                }
                return Err(SetError::DestinationExists { path: dest_path });
            }
            Some(false) | None => {}
        }
        let moved = if replace {
            disk.replace_file(&temp_path, &dest_path)
        } else {
            // A rename that refuses an existing file closes the gap between the look above and
            // the rename itself.
            disk.rename_file(&temp_path, &dest_path)
        };
        if let Err(error) = moved {
            match destination_entry(&disk, &dest_path, &parent) {
                Ok(Some(true)) => return Err(SetError::DestinationFolder { path: dest_path }),
                Err(link @ SetError::DestinationLink { .. }) => return Err(link),
                Ok(Some(false) | None) | Err(_) => {}
            }
            if !replace
                && matches!(&error, Error::File(error) if error.kind() == io::ErrorKind::AlreadyExists)
            {
                let removed = disk.remove_file(&temp_path).is_ok();
                if removed {
                    drop(self.clear_work(&work));
                }
                return Err(SetError::DestinationExists { path: dest_path });
            }
            return Err(destination_error(&parent, error));
        }
        self.clear_work(&work)
            .map_err(|error| super::at_store(&base, error))?;
        Ok(())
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
        self.set_import_number(&work, number)?;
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
