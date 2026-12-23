use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::{MAX_ENTRIES, Over};
use crate::engine::saves::while_in_use;

const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const LIST_DIRECTORY: u32 = 1;
const SHARE_READ: u32 = 1;
const SHARE_WRITE: u32 = 2;
const REPARSE_POINT: u32 = 0x400;

/// A folder held open through every ancestor; no link or reparse point is followed below it.
#[derive(Debug)]
pub(crate) struct Folder {
    path: PathBuf,
    handles: Vec<Arc<File>>,
}

fn refuse_reparse(meta: &fs::Metadata) -> io::Result<()> {
    if meta.file_attributes() & REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

impl Folder {
    pub(crate) fn root(path: &Path) -> io::Result<Self> {
        let mut folder = Self {
            path: PathBuf::new(),
            handles: Vec::new(),
        };
        for part in path.components() {
            folder.path.push(part);
            match part {
                Component::Prefix(_) => {}
                Component::RootDir | Component::Normal(_) => folder.pin()?,
                _ => return Err(io::ErrorKind::InvalidInput.into()),
            }
        }
        if folder.handles.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(folder)
    }

    fn pin(&mut self) -> io::Result<()> {
        let path = self.path.clone();
        let file = while_in_use(&path, || {
            OpenOptions::new()
                .access_mode(LIST_DIRECTORY)
                .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
                .share_mode(SHARE_READ | SHARE_WRITE)
                .open(&path)
        })?;
        let meta = file.metadata()?;
        refuse_reparse(&meta)?;
        if !meta.is_dir() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.handles.push(Arc::new(file));
        Ok(())
    }

    pub(crate) fn below(&self, name: &OsStr) -> io::Result<Self> {
        let mut folder = Self {
            path: self.path.clone(),
            handles: self.handles.clone(),
        };
        let mut parts = Path::new(name).components().peekable();
        if parts.peek().is_none() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        for part in parts {
            let Component::Normal(_) = part else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            folder.path.push(part);
            folder.pin()?;
        }
        Ok(folder)
    }

    /// Whether `name` is a plain file in this folder: not a folder and not a link.
    pub(crate) fn is_plain_file(&self, name: &OsStr) -> bool {
        fs::symlink_metadata(self.path.join(name))
            .is_ok_and(|meta| meta.file_attributes() & REPARSE_POINT == 0 && meta.is_file())
    }

    pub(crate) fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in self.path.read_dir()? {
            if names.len() == MAX_ENTRIES {
                return Err(io::ErrorKind::InvalidData.into());
            }
            names.push(entry?.file_name());
        }
        Ok(names)
    }

    /// The bytes of the regular file `name`, at most `limit + 1` of them; `None` when it is not
    /// there. A link, a folder or another kind of entry is [`io::ErrorKind::InvalidData`].
    pub(crate) fn read_file(&self, name: &OsStr, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let path = self.path.join(name);
        let file = match while_in_use(&path, || {
            OpenOptions::new()
                .read(true)
                .custom_flags(OPEN_REPARSE_POINT)
                .share_mode(SHARE_READ | SHARE_WRITE)
                .open(&path)
        }) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let meta = file.metadata()?;
        refuse_reparse(&meta)?;
        if !meta.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    /// Whether the regular file `name` is there and this user may write it. Nothing is changed.
    pub(crate) fn check_writable(&self, name: &OsStr) -> io::Result<()> {
        let path = self.path.join(name);
        let file = while_in_use(&path, || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(OPEN_REPARSE_POINT)
                .share_mode(SHARE_READ | SHARE_WRITE)
                .open(&path)
        })?;
        let meta = file.metadata()?;
        refuse_reparse(&meta)?;
        if !meta.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    /// Creates `name` new, writes `bytes` into it and syncs it.
    pub(crate) fn write_new(&self, name: &OsStr, bytes: &[u8], _mode: u32) -> io::Result<()> {
        let path = self.path.join(name);
        let file = while_in_use(&path, || {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(OPEN_REPARSE_POINT)
                .share_mode(SHARE_READ)
                .open(&path)
        })?;
        let mut file = file;
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Renames `from` to `to` inside this folder, over nothing but what `over` allows there. A
    /// program that holds `to` open can be saving it, so each new try looks again.
    pub(crate) fn rename(&self, from: &OsStr, to: &OsStr, over: Over<'_>) -> io::Result<()> {
        let source = self.path.join(from);
        let target = self.path.join(to);
        while_in_use(&target, || {
            over.check(self, to)?;
            if matches!(over, Over::Nothing) {
                match fs::symlink_metadata(&target) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                    Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                }
            }
            fs::rename(&source, &target)
        })
    }

    pub(crate) fn unlink(&self, name: &OsStr) -> io::Result<()> {
        let path = self.path.join(name);
        while_in_use(&path, || fs::remove_file(&path))
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "Windows has no folder sync; the shared helper expects the same Result as Linux"
    )]
    pub(crate) fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}
