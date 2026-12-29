//! The file steps of the store on Linux, none of which follows a link.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{CWD, Dir, Mode, OFlags, ResolveFlags, mkdirat, openat2};
use rustix::io::Errno;

use super::rules::{Budget, Contents, ENTRIES, validate};
pub(super) use super::rules::{LinkAt, folders, path};
use super::{Cancel, Error, fetch};

fn open(path: &Path, flags: OFlags) -> io::Result<File> {
    match openat2(
        CWD,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    ) {
        Ok(fd) => Ok(File::from(fd)),
        Err(Errno::LOOP) => Err(io::Error::other(LinkAt(first_link(path)))),
        Err(error) => Err(error.into()),
    }
}

fn first_link(path: &Path) -> PathBuf {
    let mut way = PathBuf::new();
    path.components()
        .find_map(|part| {
            way.push(part);
            way.is_symlink().then(|| way.clone())
        })
        .unwrap_or_else(|| path.to_owned())
}

/// Keep the descriptor across the warning: a new file at the same path is a new choice,
/// even when it happens to contain the same bytes.
pub(super) fn origin(path: &Path) -> Result<File, Error> {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(Error::Path);
    }
    let file = open(path, OFlags::PATH)?;
    let metadata = file.metadata()?;
    if metadata.is_dir() || metadata.is_file() && metadata.nlink() == 1 {
        Ok(file)
    } else {
        Err(Error::Path)
    }
}

pub(in crate::engine) fn same_origin(path: &Path, inspected: &File) -> Result<(), Error> {
    let before = inspected.metadata()?;
    let now = origin(path)?.metadata()?;
    if (before.dev(), before.ino()) != (now.dev(), now.ino()) {
        return Err(Error::Changed);
    }
    Ok(())
}

pub(in crate::engine) fn directory(path: &Path) -> io::Result<File> {
    open(path, OFlags::RDONLY | OFlags::DIRECTORY)
}

pub(in crate::engine) fn open_file(path: &Path) -> io::Result<File> {
    let file = open_own(path)?;
    if file.metadata()?.nlink() != 1 {
        return Err(io::Error::other("not a private regular file"));
    }
    Ok(file)
}

/// A file of this launcher's own, which can have several names: a backup made of hard links gives
/// each file a second one, and so does the step that names a recovery record.
pub(super) fn open_own(path: &Path) -> io::Result<File> {
    let file = open(path, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(ErrorKind::InvalidData, "not a regular file"));
    }
    Ok(file)
}

/// The file of an installed package, or `None` when no regular file is there any more.
pub(super) fn kept(path: &Path) -> Result<Option<File>, Error> {
    let there = match open(path, OFlags::PATH) {
        Err(error) if is_gone(&error) => return Ok(None),
        there => there?,
    };
    if !there.metadata()?.is_file() {
        return Ok(None);
    }
    match open_own(path) {
        Err(error) if is_gone(&error) => Ok(None),
        file => Ok(Some(file?)),
    }
}

fn is_gone(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The recorded files that an installed package still holds, with the bytes they have now, copied
/// into `copy` when one is given. A person may have edited them, so no limit of an import counts.
pub(super) fn payload(
    package: &Path,
    recorded: &Contents,
    copy: Option<&Path>,
    cancel: &Cancel,
) -> Result<Contents, Error> {
    let mut found = Contents::new();
    for name in recorded.keys() {
        let Some(mut file) = kept(&package.join(name))? else {
            continue;
        };
        let mut output = copy.map(|root| create(root, name)).transpose()?;
        let mut hash = fetch::Hasher::new();
        let mut size = 0_u64;
        fetch::read_pieces(&mut file, Error::File, |piece| {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            size = size.saturating_add(piece.len() as u64);
            if let Some(output) = &mut output {
                output.write_all(piece)?;
            }
            hash.update(piece);
            Ok(())
        })?;
        if let Some(output) = output {
            output.sync_all()?;
        }
        found.insert(name.clone(), (size, hash.finish()));
    }
    Ok(found)
}

/// Refuses, by its place, anything in an installed package that its record does not hold.
pub(super) fn refuse_unrecorded(package: &Path, recorded: &Contents) -> Result<(), Error> {
    let folders = folders(recorded.keys().map(String::as_str));
    let mut pending = vec![package.to_owned()];
    while let Some(folder) = pending.pop() {
        directory(&folder)?;
        for entry in fs::read_dir(&folder)? {
            let path = entry?.path();
            // An editor's swap file can be gone again.
            let meta = match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                meta => meta?,
            };
            if meta.is_symlink() {
                return Err(Error::Linked(path));
            }
            let name = path.strip_prefix(package).ok().and_then(Path::to_str);
            if meta.is_dir() && name.is_some_and(|name| folders.contains(name)) {
                pending.push(path);
            } else if !(meta.is_file() && name.is_some_and(|name| recorded.contains_key(name))) {
                return Err(Error::Stray(path));
            }
        }
    }
    Ok(())
}

pub(super) fn local(
    source: &Path,
    destination: Option<&Path>,
    cancel: &Cancel,
) -> Result<Contents, Error> {
    if !source.is_absolute() || source.components().any(|part| part == Component::ParentDir) {
        return Err(Error::Path);
    }
    let mut contents = Contents::new();
    let mut budget = Budget::default();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let from = if relative.is_empty() {
            source.to_owned()
        } else {
            source.join(&relative)
        };
        let metadata = open(&from, OFlags::PATH)?.metadata()?;
        if metadata.is_dir() {
            if !relative.is_empty() {
                budget.entry(0)?;
            }
            let folder = directory(&from)?;
            for entry in Dir::read_from(&folder).map_err(io::Error::from)? {
                let entry = entry.map_err(io::Error::from)?;
                let name = entry.file_name().to_str().map_err(|_| Error::Path)?;
                if matches!(name, "." | "..") {
                    continue;
                }
                if pending.len().saturating_add(budget.entries) >= ENTRIES {
                    return Err(Error::Limit);
                }
                let next = if relative.is_empty() {
                    name.to_owned()
                } else {
                    format!("{relative}/{name}")
                };
                path(&next)?;
                pending.push(next);
            }
            continue;
        }
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(Error::Path);
        }
        let name = if relative.is_empty() {
            source
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(Error::Path)?
                .to_owned()
        } else {
            relative
        };
        let file = open_file(&from)?;
        let size = file.metadata()?.len();
        budget.entry(size)?;
        let mut output = destination.map(|root| create(root, &name)).transpose()?;
        let mut hash = fetch::Hasher::new();
        let mut left = size;
        fetch::read_pieces(&mut file.take(size + 1), Error::File, |piece| {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            left = left.checked_sub(piece.len() as u64).ok_or(Error::Changed)?;
            if let Some(output) = &mut output {
                output.write_all(piece)?;
            }
            hash.update(piece);
            Ok(())
        })?;
        if left != 0 {
            return Err(Error::Changed);
        }
        if let Some(output) = output {
            output.sync_all()?;
        }
        contents.insert(name, (size, hash.finish()));
    }
    validate(&contents)?;
    Ok(contents)
}

pub(super) fn parent(root: &Path, name: &str) -> Result<File, Error> {
    path(name)?;
    let mut folder = directory(root)?;
    let mut parts = name.split('/');
    parts.next_back();
    for part in parts {
        match mkdirat(&folder, part, Mode::from_bits_truncate(0o755)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(io::Error::from(error).into()),
        }
        folder = File::from(
            openat2(
                &folder,
                part,
                OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
            )
            .map_err(io::Error::from)?,
        );
    }
    Ok(folder)
}

pub(in crate::engine) fn create(root: &Path, name: &str) -> Result<File, Error> {
    let parent = parent(root, name)?;
    let leaf = Path::new(name).file_name().ok_or(Error::Path)?;
    let fd = openat2(
        &parent,
        leaf,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::from_bits_truncate(0o644),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )
    .map_err(io::Error::from)?;
    Ok(File::from(fd))
}
