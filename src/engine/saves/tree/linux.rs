use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{
    Access as Rights, AtFlags, CWD, Dir, Mode, OFlags, RenameFlags, ResolveFlags, accessat,
    mkdirat, openat2, renameat, renameat_with, unlinkat,
};
use rustix::io::Errno;

use super::{Access, Identity, MAX_ENTRIES};

const BELOW: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_XDEV);
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

#[derive(Debug)]
pub(super) struct Folder(File);

pub(super) fn identity(file: &File) -> io::Result<Identity> {
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

impl Folder {
    pub(super) fn root(path: &Path) -> io::Result<Self> {
        Ok(Self(File::from(openat2(
            CWD,
            path,
            DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )?)))
    }

    pub(super) fn root_writable(path: &Path) -> io::Result<Self> {
        Self::root(path)
    }

    pub(super) fn id(&self) -> io::Result<Identity> {
        identity(&self.0)
    }

    pub(super) fn below(&self, relative: &Path) -> io::Result<Self> {
        if relative.as_os_str().is_empty() {
            return Ok(Self(self.0.try_clone()?));
        }
        Ok(Self(File::from(openat2(
            &self.0,
            relative,
            DIRECTORY,
            Mode::empty(),
            BELOW,
        )?)))
    }

    pub(super) fn below_writable(&self, relative: &Path) -> io::Result<Self> {
        self.below(relative)
    }

    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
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

    pub(super) fn probe(&self, name: &OsStr) -> io::Result<File> {
        openat2(
            &self.0,
            name,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            BELOW,
        )
        .map(File::from)
        .map_err(|error| match error {
            Errno::LOOP => io::ErrorKind::InvalidData.into(),
            other => io::Error::from(other),
        })
    }

    pub(super) fn open(&self, name: &OsStr, access: Access) -> io::Result<File> {
        let (flags, mode) = match access {
            Access::Read | Access::Probe => (OFlags::RDONLY, Mode::empty()),
            Access::New => (
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
                Mode::from_bits_truncate(0o600),
            ),
            Access::Lock => (
                OFlags::RDWR | OFlags::CREATE,
                Mode::from_bits_truncate(0o600),
            ),
        };
        Ok(File::from(openat2(
            &self.0,
            name,
            flags | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            mode,
            BELOW,
        )?))
    }

    pub(super) fn create(&self, name: &OsStr) -> io::Result<()> {
        Ok(mkdirat(&self.0, name, Mode::from_bits_truncate(0o700))?)
    }

    /// Whether this folder's own rights let its entries be removed.
    pub(super) fn takes_removal(&self) -> io::Result<()> {
        accessat(
            &self.0,
            ".",
            Rights::WRITE_OK | Rights::EXEC_OK,
            AtFlags::EACCESS,
        )
        .map_err(io::Error::from)
    }

    pub(super) fn rename(
        &self,
        name: &OsStr,
        parent: &Self,
        to: &OsStr,
        replace: bool,
    ) -> io::Result<()> {
        if replace {
            return Ok(renameat(&self.0, name, &parent.0, to)?);
        }
        match renameat_with(&self.0, name, &parent.0, to, RenameFlags::NOREPLACE) {
            // Not every file system takes the flag. The lock on the data folder keeps the game
            // and other launchers away between the look and the rename.
            Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => match parent.entry(to) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Ok(renameat(&self.0, name, &parent.0, to)?)
                }
                Err(error) => Err(error),
                Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            },
            other => Ok(other?),
        }
    }

    pub(super) fn unlink(&self, name: &OsStr, directory: bool) -> io::Result<()> {
        let flags = if directory {
            AtFlags::REMOVEDIR
        } else {
            AtFlags::empty()
        };
        Ok(unlinkat(&self.0, name, flags)?)
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        self.0.sync_all()
    }
}
