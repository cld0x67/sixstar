//! The record of a replacement, kept in the config folder beside the settings.
//!
//! The record is written before the temporary file and the backup exist, so that a kill at any
//! step leaves what the next window start cleans by this record alone, never by a pattern.

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
use super::flush_file;
use super::flush_folder;
use crate::engine::fetch::Sha256;
use crate::engine::list;
use crate::engine::state::path_bytes;
#[cfg(target_os = "linux")]
use crate::engine::update::install::open_plain;

/// The record's file in the config folder, and the temporary name its write uses beside it.
pub(crate) const FILE: &str = "self-update.json";
pub(crate) const TEMP_FILE: &str = "self-update.json.tmp";
/// The format this launcher writes; a record of another format is never acted on.
pub(crate) const FORMAT: u32 = 1;
const MAX_RECORD: usize = 64 << 10;

/// A file name beside the launcher, kept as its own bytes: a person's folder may hold any name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Name(pub(crate) OsString);

impl Serialize for Name {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&path_bytes::encode(Path::new(&self.0)))
    }
}

impl<'de> Deserialize<'de> for Name {
    #[cfg(unix)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        Ok(Self(path_bytes::decode(&bytes).into_os_string()))
    }

    #[cfg(windows)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        path_bytes::decode(&bytes)
            .map(|path| Self(path.into_os_string()))
            .map_err(D::Error::custom)
    }
}

/// What a replacement wrote before its swap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    /// [`FORMAT`]: a record of any other format is not one this launcher wrote.
    pub(crate) format: u32,
    #[serde(with = "path_bytes")]
    pub(crate) path: PathBuf,
    pub(crate) old_version: String,
    pub(crate) old_sha256: Sha256,
    pub(crate) backup: Name,
    pub(crate) temporary: Name,
    /// The name a copy of the backup is made under before it takes `backup`'s name, where the
    /// drive makes no hard links. A kill leaves the partial copy under this name, never under the
    /// backup's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) staging: Option<Name>,
    pub(crate) new_version: String,
    pub(crate) new_sha256: Sha256,
    /// Windows: the name the swap moves the running file to while an older backup is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) aside: Option<Name>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) aside_sha256: Option<Sha256>,
}

impl Record {
    /// Whether the record is one this launcher wrote and safe to act on.
    fn valid(&self) -> bool {
        self.format == FORMAT
            && self.path.is_absolute()
            && self.path.file_name().is_some()
            && plain(&self.backup.0)
            && plain(&self.temporary.0)
            && self.staging.as_ref().is_none_or(|name| plain(&name.0))
            && match (&self.aside, self.aside_sha256) {
                (None, None) => true,
                (Some(name), Some(_)) => plain(&name.0),
                _ => false,
            }
    }

    /// The backup the record names beside its path.
    pub(crate) fn backup_path(&self, folder: &Path) -> PathBuf {
        folder.join(&self.backup.0)
    }

    /// The temporary file the record names beside its path.
    pub(crate) fn temporary_path(&self, folder: &Path) -> PathBuf {
        folder.join(&self.temporary.0)
    }

    /// The name a copy of the backup is made under beside its path, when the record names one.
    pub(crate) fn staging_path(&self, folder: &Path) -> Option<PathBuf> {
        self.staging.as_ref().map(|name| folder.join(&name.0))
    }

    /// The aside file the record names beside its path, when it names one.
    pub(crate) fn aside_path(&self, folder: &Path) -> Option<PathBuf> {
        self.aside.as_ref().map(|name| folder.join(&name.0))
    }
}

/// Whether `name` is one file name in the launcher's folder and nothing like a path elsewhere.
fn plain(name: &OsString) -> bool {
    if name.is_empty() {
        return false;
    }
    let path = Path::new(name);
    let mut parts = path.components();
    let single = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    #[cfg(windows)]
    let fine = {
        use std::os::windows::ffi::OsStrExt as _;
        let wide: Vec<u16> = name.encode_wide().collect();
        let colon = u16::from(b':');
        let space = u16::from(b' ');
        let dot = u16::from(b'.');
        !wide.contains(&colon)
            && !matches!(wide.last(), Some(&last) if last == space || last == dot)
    };
    #[cfg(not(windows))]
    let fine = true;
    single && fine
}

/// The one field a record of every format has.
#[derive(Deserialize)]
struct Stamp {
    format: u32,
}

/// What the config folder holds.
pub(crate) enum Read {
    None,
    Unreadable {
        /// A newer launcher wrote it, in a format this one does not know: it is not damaged.
        newer: bool,
        source: io::Error,
    },
    Some(Box<Record>),
}

/// Reads the record in `folder`.
pub(crate) fn read(folder: &Path) -> Read {
    let bytes = match list::read_whole(&path_in(folder), MAX_RECORD) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Read::None,
        Err(source) => {
            return Read::Unreadable {
                newer: false,
                source,
            };
        }
    };
    let why = match serde_json::from_slice::<Record>(&bytes) {
        Ok(record) if record.valid() => return Read::Some(Box::new(record)),
        Ok(_) => io::Error::new(
            ErrorKind::InvalidData,
            "the update record is of another format",
        ),
        Err(error) => io::Error::new(ErrorKind::InvalidData, error),
    };
    let newer =
        serde_json::from_slice::<Stamp>(&bytes).is_ok_and(|stamp: Stamp| stamp.format > FORMAT);
    Read::Unreadable { newer, source: why }
}

/// Writes `record` whole, beside the old record and in its place with one rename, flushed first.
pub(crate) fn write(folder: &Path, record: &Record) -> io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
    if bytes.len() > MAX_RECORD {
        return Err(ErrorKind::FileTooLarge.into());
    }
    list::write_whole(folder, FILE, TEMP_FILE, &bytes)?;
    // FAT writes a renamed file's entry with the file, not with its folder: the record file's
    // own flush puts its name in the config folder on the disk before the swap.
    #[cfg(target_os = "linux")]
    if let Some(file) = open_plain(&path_in(folder))? {
        flush_file(&file, &path_in(folder))?;
    }
    Ok(())
}

/// Removes the record, and nothing of the person's beside it.
pub(crate) fn remove(folder: &Path) -> io::Result<()> {
    let path = path_in(folder);
    match fs::remove_file(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        other => other?,
    }
    flush_folder(folder)
}

/// The record's path in `folder`.
pub(crate) fn path_in(folder: &Path) -> PathBuf {
    folder.join(FILE)
}

/// The temporary name a record write uses in `folder`.
pub(crate) fn temp_path_in(folder: &Path) -> PathBuf {
    folder.join(TEMP_FILE)
}

/// Whether the record's path holds the new file it names.
pub(crate) fn holds_new(record: &Record) -> io::Result<bool> {
    Ok(super::plain_sha(&record.path)?.is_some_and(|(_, sha256)| sha256 == record.new_sha256))
}
