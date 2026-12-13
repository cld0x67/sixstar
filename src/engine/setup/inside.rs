//! Reads and writes in the game's folder, which the game itself may change between two starts. No
//! step follows a link there, so a link that the game left cannot send a write anywhere else.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, mkdirat, openat2, readlinkat, renameat,
    symlinkat, unlinkat,
};
use rustix::io::Errno;

/// No link, no `..` and no absolute path on the way.
const RESOLVE: ResolveFlags = ResolveFlags::BENEATH.union(ResolveFlags::NO_SYMLINKS);

/// A folder below which nothing is reached through a link.
#[derive(Debug)]
pub(super) struct Folder {
    fd: OwnedFd,
    path: PathBuf,
}

impl Folder {
    /// Opens a folder that the game cannot change, the game's own folder for example.
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let fd = rustix::fs::open(
            path,
            OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        Ok(Self {
            fd,
            path: path.to_owned(),
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// The folder below, with the folders on the way made where they are missing. A link or a file
    /// where one of them belongs is replaced by the folder.
    pub(super) fn folder(&self, name: &Path) -> io::Result<Self> {
        let mut folder = self.try_clone()?;
        for part in parts(name)? {
            let make = || match mkdirat(&folder.fd, part, Mode::from_bits_truncate(0o755)) {
                Ok(()) | Err(Errno::EXIST) => Ok(()),
                Err(error) => Err(error),
            };
            make()?;
            folder = match folder.open_at(Path::new(part)) {
                Err(error)
                    if matches!(
                        Errno::from_io_error(&error),
                        Some(Errno::LOOP | Errno::NOTDIR)
                    ) =>
                {
                    unlinkat(&folder.fd, part, AtFlags::empty())?;
                    make()?;
                    folder.open_at(Path::new(part))?
                }
                opened => opened?,
            };
        }
        Ok(folder)
    }

    /// Every name in the folder with what it is.
    pub(super) fn names(&self) -> io::Result<Vec<(OsString, FileType)>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.fd)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push((OsString::from_vec(name.to_vec()), entry.file_type()));
            }
        }
        Ok(names)
    }

    /// This folder once more.
    pub(super) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            fd: self.fd.try_clone()?,
            path: self.path.clone(),
        })
    }

    /// The folder below when it is there.
    pub(super) fn existing(&self, name: &Path) -> io::Result<Option<Self>> {
        parts(name)?;
        missing_is_none(self.open_at(name))
    }

    fn open_at(&self, name: &Path) -> io::Result<Self> {
        let fd = openat2(
            &self.fd,
            name,
            OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
            RESOLVE,
        )?;
        Ok(Self {
            fd,
            path: self.path.join(name),
        })
    }

    /// What a plain file holds, when one is there and not larger than `limit`. Anything else with
    /// the name counts as missing, and a pipe there does not hold up the read.
    pub(super) fn read(&self, name: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let fd = match openat2(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
            RESOLVE,
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR | Errno::XDEV) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let stat = rustix::fs::fstat(&fd)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Ok(None);
        }
        let mut content = Vec::new();
        File::from(fd).take(limit).read_to_end(&mut content)?;
        Ok(Some(content))
    }

    /// Where a link leads, when the name is a link.
    pub(super) fn read_link(&self, name: &str) -> io::Result<Option<PathBuf>> {
        match readlinkat(&self.fd, name, Vec::new()) {
            Ok(target) => Ok(Some(PathBuf::from(OsString::from_vec(target.into_bytes())))),
            Err(Errno::NOENT | Errno::INVAL) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Puts a file with what `content` gives under `name`, in the place of whatever had the name.
    /// A link there is replaced itself, never written through.
    pub(super) fn replace_file(&self, name: &str, content: &mut dyn Read) -> io::Result<()> {
        let work = format!(".{name}.sixstar");
        self.remove_file(&work)?;
        let fd = openat2(
            &self.fd,
            work.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o644),
            RESOLVE,
        )?;
        let mut file = File::from(fd);
        io::copy(content, &mut file)?;
        file.flush()?;
        file.sync_all()?;
        renameat(&self.fd, work.as_str(), &self.fd, name)?;
        Ok(())
    }

    /// Puts a link to `target` under `name`, in the place of whatever had the name.
    pub(super) fn replace_link(&self, name: &str, target: &Path) -> io::Result<()> {
        let work = format!(".{name}.sixstar");
        self.remove_file(&work)?;
        symlinkat(target, &self.fd, work.as_str())?;
        renameat(&self.fd, work.as_str(), &self.fd, name)?;
        Ok(())
    }

    /// Copies the file at `source`, which lies outside the game's reach, here with its mode. Never a
    /// second name of it: the game may write the copy, and through a second name it would write the
    /// file at `source` too.
    pub(super) fn copy_file(&self, source: &Path, name: &OsStr) -> io::Result<()> {
        let mut from = File::open(source)?;
        let mode = rustix::fs::fstat(&from)?.st_mode & 0o777;
        let fd = openat2(
            &self.fd,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_bits_truncate(mode),
            RESOLVE,
        )?;
        io::copy(&mut from, &mut File::from(fd))?;
        Ok(())
    }

    /// Gives a name in this folder another name in it.
    pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        Ok(renameat(&self.fd, from, &self.fd, to)?)
    }

    /// Deletes whatever has the name, a folder with everything in it; a link is deleted itself.
    pub(super) fn remove_all(&self, name: &str) -> io::Result<()> {
        let folder = match self.open_at(Path::new(name)) {
            Ok(folder) => folder,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error)
                if matches!(
                    Errno::from_io_error(&error),
                    Some(Errno::LOOP | Errno::NOTDIR)
                ) =>
            {
                return self.remove_file(name);
            }
            Err(error) => return Err(error),
        };
        for (inner, file_type) in folder.names()? {
            let inner = inner.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "a name that is not Unicode")
            })?;
            if file_type == FileType::Directory {
                folder.remove_all(inner)?;
            } else {
                folder.remove_file(inner)?;
            }
        }
        match unlinkat(&self.fd, name, AtFlags::REMOVEDIR) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Deletes a file or a link; a name that is not there is no error.
    pub(super) fn remove_file(&self, name: &str) -> io::Result<()> {
        match unlinkat(&self.fd, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes the folder's list of names to the disk, a rename in it included.
    pub(super) fn sync(&self) -> io::Result<()> {
        Ok(rustix::fs::fsync(&self.fd)?)
    }
}

/// The plain parts of a relative path; anything else is refused.
fn parts(name: &Path) -> io::Result<Vec<&OsStr>> {
    name.components()
        .map(|part| match part {
            Component::Normal(part) => Ok(part),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a plain relative path", name.display()),
            )),
        })
        .collect()
}

fn missing_is_none<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
