//! Reading and replacing larp's settings files without following a link: no file or folder
//! outside the data folder is read or written through a link the game left, and every file is
//! replaced whole by a new file beside it and one rename.

use std::path::Path;

use super::Failure;

/// Whether the folder is there as a real folder, or why it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DirState {
    Real,
    Missing,
}

/// What lies at a name inside a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Missing,
    Link,
    Folder,
    File(u64),
    Other,
}

pub(super) fn read_file(
    data_root: &Path,
    folder: &Path,
    name: &str,
    limit: u64,
) -> Result<Option<Vec<u8>>, Failure> {
    platform::read_file(data_root, folder, name, limit)
}

pub(super) fn folder_state(data_root: &Path, folder: &Path) -> Result<DirState, Failure> {
    platform::folder_state(data_root, folder)
}

pub(super) fn ensure_folder(data_root: &Path, folder: &Path) -> Result<(), Failure> {
    match folder_state(data_root, folder)? {
        DirState::Real => Ok(()),
        DirState::Missing => {
            crate::engine::saves::prepare_folder(data_root, folder)
                .map_err(|source| Failure::new(folder, format!("it cannot be made: {source}")))?;
            match folder_state(data_root, folder)? {
                DirState::Real => Ok(()),
                DirState::Missing => Err(Failure::new(folder, "it is not there")),
            }
        }
    }
}

/// Refuses a link or a folder where the file or its temporary name belongs. A plain file at the
/// temporary name is what a start cut short leaves and is replaced; the file itself may be absent.
pub(super) fn preflight(folder: &Path, name: &str, temp: &str) -> Result<(), Failure> {
    platform::preflight(folder, name, temp)
}

/// Replaces `folder/name` whole with `bytes`, through `folder/temp` and one rename.
pub(super) fn write_atomic(
    folder: &Path,
    name: &str,
    temp: &str,
    bytes: &[u8],
) -> Result<(), Failure> {
    platform::write_atomic(folder, name, temp, bytes)
}

#[cfg(target_os = "linux")]
mod platform {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::path::Path;

    use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags, openat2, renameat, unlinkat};
    use rustix::io::Errno;

    use super::{DirState, Failure, Found};

    const BELOW: ResolveFlags = ResolveFlags::BENEATH
        .union(ResolveFlags::NO_SYMLINKS)
        .union(ResolveFlags::NO_XDEV);
    const DIRECTORY: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC);

    fn unreadable(path: &Path, what: &str, error: Errno) -> Failure {
        Failure::new(path, format!("{what}: {}", io::Error::from(error)))
    }

    fn open_folder(folder: &Path) -> Result<Option<File>, Failure> {
        match openat2(
            CWD,
            folder,
            DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        ) {
            Ok(descriptor) => Ok(Some(File::from(descriptor))),
            Err(Errno::NOENT) => Ok(None),
            Err(Errno::LOOP) => Err(Failure::new(folder, "a link is in the way")),
            Err(Errno::NOTDIR) => Err(Failure::new(folder, "a file is in the way")),
            Err(error) => Err(unreadable(folder, "it cannot be read", error)),
        }
    }

    fn probe(folder: &File, base: &Path, name: &str) -> Result<Found, Failure> {
        let path = base.join(name);
        match openat2(
            folder,
            name,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            BELOW,
        ) {
            Ok(descriptor) => {
                let file = File::from(descriptor);
                let metadata = file
                    .metadata()
                    .map_err(|error| Failure::new(&path, format!("it cannot be read: {error}")))?;
                let kind = metadata.file_type();
                if kind.is_symlink() {
                    Ok(Found::Link)
                } else if kind.is_dir() {
                    Ok(Found::Folder)
                } else if metadata.is_file() {
                    Ok(Found::File(metadata.len()))
                } else {
                    Ok(Found::Other)
                }
            }
            Err(Errno::NOENT) => Ok(Found::Missing),
            Err(Errno::LOOP) => Ok(Found::Link),
            Err(Errno::NOTDIR) => Ok(Found::Other),
            Err(error) => Err(unreadable(&path, "it cannot be read", error)),
        }
    }

    pub(super) fn folder_state(_data_root: &Path, folder: &Path) -> Result<DirState, Failure> {
        match open_folder(folder)? {
            Some(_) => Ok(DirState::Real),
            None => Ok(DirState::Missing),
        }
    }

    pub(super) fn read_file(
        _data_root: &Path,
        folder: &Path,
        name: &str,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, Failure> {
        let Some(directory) = open_folder(folder)? else {
            return Ok(None);
        };
        let path = folder.join(name);
        match probe(&directory, folder, name)? {
            Found::Missing => return Ok(None),
            Found::Link => return Err(Failure::new(path, "a link is in its place")),
            Found::Folder | Found::Other => {
                return Err(Failure::new(path, "a folder is in its place"));
            }
            Found::File(len) => {
                if len > limit {
                    return Err(Failure::new(path, "it is larger than 1 MiB"));
                }
            }
        }
        let file = openat2(
            &directory,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
            BELOW,
        )
        .map(File::from)
        .map_err(|error| unreadable(&path, "it cannot be read", error))?;
        let metadata = file
            .metadata()
            .map_err(|error| Failure::new(&path, format!("it cannot be read: {error}")))?;
        if !metadata.is_file() {
            return Err(Failure::new(path, "it is not a plain file"));
        }
        if metadata.len() > limit {
            return Err(Failure::new(path, "it is larger than 1 MiB"));
        }
        let mut bytes = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| Failure::new(&path, format!("it cannot be read: {error}")))?;
        if bytes.len() as u64 > limit {
            return Err(Failure::new(path, "it is larger than 1 MiB"));
        }
        Ok(Some(bytes))
    }

    fn check(folder: &File, base: &Path, name: &str, temporary: bool) -> Result<(), Failure> {
        let path = base.join(name);
        let what = if temporary {
            "the temporary file"
        } else {
            "the file"
        };
        match probe(folder, base, name)? {
            Found::Missing | Found::File(_) => Ok(()),
            Found::Link => Err(Failure::new(path, format!("{what} is a link"))),
            Found::Folder | Found::Other => Err(Failure::new(path, format!("{what} is a folder"))),
        }
    }

    pub(super) fn preflight(folder: &Path, name: &str, temp: &str) -> Result<(), Failure> {
        let Some(directory) = open_folder(folder)? else {
            return Err(Failure::new(folder, "it is not there"));
        };
        check(&directory, folder, name, false)?;
        check(&directory, folder, temp, true)
    }

    pub(super) fn write_atomic(
        folder: &Path,
        name: &str,
        temp: &str,
        bytes: &[u8],
    ) -> Result<(), Failure> {
        let Some(directory) = open_folder(folder)? else {
            return Err(Failure::new(folder, "it is not there"));
        };
        let target = folder.join(name);
        let temporary = folder.join(temp);
        match probe(&directory, folder, temp)? {
            Found::Missing => {}
            Found::File(_) => {
                unlinkat(&directory, OsStr::new(temp), AtFlags::empty())
                    .map_err(|error| unreadable(&temporary, "it cannot be removed", error))?;
            }
            Found::Link => return Err(Failure::new(temporary, "a link is in its place")),
            Found::Folder | Found::Other => {
                return Err(Failure::new(temporary, "a folder is in its place"));
            }
        }
        let mut file = match openat2(
            &directory,
            temp,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::from_bits_truncate(0o600),
            BELOW,
        ) {
            Ok(descriptor) => File::from(descriptor),
            Err(error) => return Err(unreadable(&temporary, "it cannot be made", error)),
        };
        if let Err(error) = file.write_all(bytes) {
            let _ = unlinkat(&directory, OsStr::new(temp), AtFlags::empty());
            return Err(Failure::new(
                &temporary,
                format!("it cannot be written: {error}"),
            ));
        }
        if let Err(error) = file.sync_all() {
            let _ = unlinkat(&directory, OsStr::new(temp), AtFlags::empty());
            return Err(Failure::new(
                &temporary,
                format!("it cannot be written: {error}"),
            ));
        }
        drop(file);
        match probe(&directory, folder, name)? {
            Found::Missing | Found::File(_) => {}
            Found::Link => {
                let _ = unlinkat(&directory, OsStr::new(temp), AtFlags::empty());
                return Err(Failure::new(target, "a link is in its place"));
            }
            Found::Folder | Found::Other => {
                let _ = unlinkat(&directory, OsStr::new(temp), AtFlags::empty());
                return Err(Failure::new(target, "a folder is in its place"));
            }
        }
        renameat(&directory, OsStr::new(temp), &directory, OsStr::new(name))
            .map_err(|error| unreadable(&target, "it cannot be replaced", error))?;
        directory
            .sync_all()
            .map_err(|error| Failure::new(folder, format!("it cannot be synced: {error}")))?;
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use std::fs::{self, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    use super::{DirState, Failure, Found};

    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

    fn is_link(metadata: &fs::Metadata) -> bool {
        metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    fn probe(path: &Path) -> Result<Found, Failure> {
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if is_link(&metadata) {
                    Ok(Found::Link)
                } else if metadata.is_dir() {
                    Ok(Found::Folder)
                } else if metadata.is_file() {
                    Ok(Found::File(metadata.len()))
                } else {
                    Ok(Found::Other)
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Found::Missing),
            Err(error) => Err(Failure::new(path, format!("it cannot be read: {error}"))),
        }
    }

    fn check_path(data_root: &Path, folder: &Path) -> Result<DirState, Failure> {
        let relative = folder
            .strip_prefix(data_root)
            .map_err(|_| Failure::new(folder, "it lies outside the data folder"))?;
        let mut current: PathBuf = data_root.to_owned();
        for part in relative.components() {
            current.push(part.as_os_str());
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if is_link(&metadata) {
                        return Err(Failure::new(&current, "a link is in the way"));
                    }
                    if !metadata.is_dir() {
                        return Err(Failure::new(&current, "a file is in the way"));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Ok(DirState::Missing);
                }
                Err(error) => {
                    return Err(Failure::new(
                        &current,
                        format!("it cannot be read: {error}"),
                    ));
                }
            }
        }
        Ok(DirState::Real)
    }

    pub(super) fn folder_state(data_root: &Path, folder: &Path) -> Result<DirState, Failure> {
        check_path(data_root, folder)
    }

    pub(super) fn read_file(
        data_root: &Path,
        folder: &Path,
        name: &str,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, Failure> {
        if check_path(data_root, folder)? == DirState::Missing {
            return Ok(None);
        }
        let path = folder.join(name);
        match probe(&path)? {
            Found::Missing => Ok(None),
            Found::Link => Err(Failure::new(path, "a link is in its place")),
            Found::Folder | Found::Other => Err(Failure::new(path, "a folder is in its place")),
            Found::File(len) => {
                if len > limit {
                    return Err(Failure::new(path, "it is larger than 1 MiB"));
                }
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(OPEN_REPARSE_POINT)
                    .open(&path)
                    .map_err(|error| Failure::new(&path, format!("it cannot be read: {error}")))?;
                let metadata = file
                    .metadata()
                    .map_err(|error| Failure::new(&path, format!("it cannot be read: {error}")))?;
                if !metadata.is_file() || metadata.len() > limit {
                    return Err(Failure::new(&path, "it cannot be read"));
                }
                let mut bytes = Vec::new();
                let mut limited = file.take(limit + 1);
                limited
                    .read_to_end(&mut bytes)
                    .map_err(|error| Failure::new(&path, format!("it cannot be read: {error}")))?;
                if bytes.len() as u64 > limit {
                    return Err(Failure::new(path, "it is larger than 1 MiB"));
                }
                Ok(Some(bytes))
            }
        }
    }

    fn check(folder: &Path, name: &str, temporary: bool) -> Result<(), Failure> {
        let path = folder.join(name);
        let what = if temporary {
            "the temporary file"
        } else {
            "the file"
        };
        match probe(&path)? {
            Found::Missing | Found::File(_) => Ok(()),
            Found::Link => Err(Failure::new(path, format!("{what} is a link"))),
            Found::Folder | Found::Other => Err(Failure::new(path, format!("{what} is a folder"))),
        }
    }

    pub(super) fn preflight(folder: &Path, name: &str, temp: &str) -> Result<(), Failure> {
        check(folder, name, false)?;
        check(folder, temp, true)
    }

    pub(super) fn write_atomic(
        folder: &Path,
        name: &str,
        temp: &str,
        bytes: &[u8],
    ) -> Result<(), Failure> {
        let target = folder.join(name);
        let temporary = folder.join(temp);
        match probe(&temporary)? {
            Found::Missing => {}
            Found::File(_) => fs::remove_file(&temporary).map_err(|error| {
                Failure::new(&temporary, format!("it cannot be removed: {error}"))
            })?,
            Found::Link => return Err(Failure::new(temporary, "a link is in its place")),
            Found::Folder | Found::Other => {
                return Err(Failure::new(temporary, "a folder is in its place"));
            }
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(&temporary)
            .map_err(|error| Failure::new(&temporary, format!("it cannot be made: {error}")))?;
        let written = file
            .write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| Failure::new(&temporary, format!("it cannot be written: {error}")));
        drop(file);
        if let Err(failure) = written {
            drop(fs::remove_file(&temporary));
            return Err(failure);
        }
        match probe(&target)? {
            Found::Missing | Found::File(_) => {}
            Found::Link => {
                drop(fs::remove_file(&temporary));
                return Err(Failure::new(target, "a link is in its place"));
            }
            Found::Folder | Found::Other => {
                drop(fs::remove_file(&temporary));
                return Err(Failure::new(target, "a folder is in its place"));
            }
        }
        fs::rename(&temporary, &target)
            .map_err(|error| Failure::new(&target, format!("it cannot be replaced: {error}")))?;
        Ok(())
    }
}
