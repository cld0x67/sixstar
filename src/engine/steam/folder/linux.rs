use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use rustix::fs::{
    AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags, openat2, renameat,
    renameat_with, statat, unlinkat,
};
use rustix::io::Errno;

use super::{MAX_ENTRIES, Over};

const BELOW: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_XDEV);
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

/// A folder held open; every operation below it stays beneath it and follows no link.
#[derive(Debug)]
pub(crate) struct Folder(File);

/// A link or something that is not a folder where one was needed counts as unsafe data.
fn fail(error: Errno) -> io::Error {
    match error {
        Errno::LOOP | Errno::NOTDIR => io::ErrorKind::InvalidData.into(),
        other => io::Error::from(other),
    }
}

impl Folder {
    pub(crate) fn root(path: &Path) -> io::Result<Self> {
        let fd = openat2(
            CWD,
            path,
            DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(fail)?;
        Ok(Self(File::from(fd)))
    }

    pub(crate) fn below(&self, name: &OsStr) -> io::Result<Self> {
        let fd = openat2(&self.0, name, DIRECTORY, Mode::empty(), BELOW).map_err(fail)?;
        Ok(Self(File::from(fd)))
    }

    /// Whether `name` is a plain file in this folder: not a folder and not a link.
    pub(crate) fn is_plain_file(&self, name: &OsStr) -> bool {
        statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile)
    }

    pub(crate) fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                if names.len() == MAX_ENTRIES {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                names.push(OsString::from_vec(name.to_vec()));
            }
        }
        Ok(names)
    }

    /// The bytes of the regular file `name`, at most `limit + 1` of them; `None` when it is not
    /// there. A link, a folder or another kind of entry is [`io::ErrorKind::InvalidData`].
    pub(crate) fn read_file(&self, name: &OsStr, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let fd = match openat2(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
            BELOW,
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => return Err(fail(error)),
        };
        let file = File::from(fd);
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    /// Whether the regular file `name` is there and this user may write it. Nothing is changed.
    pub(crate) fn check_writable(&self, name: &OsStr) -> io::Result<()> {
        let file = File::from(
            openat2(
                &self.0,
                name,
                OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
                Mode::empty(),
                BELOW,
            )
            .map_err(fail)?,
        );
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    /// Creates `name` new, writes `bytes` into it and syncs it.
    pub(crate) fn write_new(&self, name: &OsStr, bytes: &[u8], mode: u32) -> io::Result<()> {
        let file = File::from(
            openat2(
                &self.0,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOCTTY,
                Mode::from_bits_truncate(mode),
                BELOW,
            )
            .map_err(fail)?,
        );
        let mut file = file;
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Renames `from` to `to` inside this folder, over nothing but what `over` allows there.
    pub(crate) fn rename(&self, from: &OsStr, to: &OsStr, over: Over<'_>) -> io::Result<()> {
        over.check(self, to)?;
        if !matches!(over, Over::Nothing) {
            return Ok(renameat(&self.0, from, &self.0, to)?);
        }
        match renameat_with(&self.0, from, &self.0, to, RenameFlags::NOREPLACE) {
            Ok(()) => Ok(()),
            // Not every file system takes the flag; the lookup and rename cover it there.
            Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
                match openat2(
                    &self.0,
                    to,
                    OFlags::PATH | OFlags::CLOEXEC,
                    Mode::empty(),
                    BELOW,
                ) {
                    Err(Errno::NOENT) => Ok(renameat(&self.0, from, &self.0, to)?),
                    Err(error) => Err(fail(error)),
                    Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                }
            }
            Err(error) => Err(fail(error)),
        }
    }

    pub(crate) fn unlink(&self, name: &OsStr) -> io::Result<()> {
        Ok(unlinkat(&self.0, name, AtFlags::empty())?)
    }

    pub(crate) fn sync(&self) -> io::Result<()> {
        self.0.sync_all()
    }
}
