//! One set of path and work limits for local packages, archives and installed records.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

use rustix::fs::{CWD, Dir, Mode, OFlags, ResolveFlags, mkdirat, openat2};
use unicode_normalization::UnicodeNormalization;

use super::{Cancel, Error, Installed, Sha256, fetch};

pub(super) type Contents = BTreeMap<String, (u64, Sha256)>;
const FILE: u64 = 128 << 20;
const TOTAL: u64 = 512 << 20;
const DEPTH: usize = 16;
const ENTRIES: usize = 4096;

#[derive(Default)]
pub(in crate::engine) struct Budget {
    bytes: u64,
    entries: usize,
}

impl Budget {
    pub(in crate::engine) fn entry(&mut self, size: u64) -> Result<(), Error> {
        if self.entries == ENTRIES || size > FILE || size > TOTAL - self.bytes {
            return Err(Error::Limit);
        }
        self.entries += 1;
        self.bytes += size;
        Ok(())
    }
}

pub(super) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}'
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e0fff}')
}

pub(in crate::engine) fn folded(name: &str) -> String {
    name.nfkc()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .nfc()
        .collect()
}

pub(in crate::engine) fn component(name: &str) -> Result<(), Error> {
    let normalized = folded(name);
    let stem = normalized.split('.').next().unwrap_or_default().trim_end();
    if name.is_empty()
        || name.len() > 255
        || normalized.ends_with(['.', ' '])
        || normalized.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(hidden)
        || matches!(
            stem,
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        )
        || matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
        )
    {
        return Err(Error::Path);
    }
    Ok(())
}

pub(in crate::engine) fn path(name: &str) -> Result<(), Error> {
    if name.len() > 255 || name.split('/').count() > DEPTH {
        return Err(Error::Limit);
    }
    name.split('/').try_for_each(component)
}

/// A different spelling of a shared directory is ambiguous on the loader's filesystem.
#[derive(Default)]
pub(in crate::engine) struct Names<'a> {
    files: HashMap<String, &'a Installed>,
    folders: HashMap<String, (&'a str, Vec<&'a Installed>)>,
}

impl<'a> Names<'a> {
    pub(super) fn insert(&mut self, path: &'a str, owner: &'a Installed) {
        for (at, _) in path.match_indices('/') {
            let folder = &path[..at];
            let (_, owners) = self
                .folders
                .entry(folded(folder))
                .or_insert_with(|| (folder, Vec::new()));
            if owners.last().is_none_or(|last| last.slot != owner.slot) {
                owners.push(owner);
            }
        }
        self.files.insert(folded(path), owner);
    }

    pub(super) fn owners(&self, path: &str) -> Vec<&'a Installed> {
        for (at, _) in path.match_indices('/') {
            let folder = &path[..at];
            let key = folded(folder);
            if let Some(owner) = self.files.get(&key) {
                return vec![owner];
            }
            if let Some((original, owners)) = self.folders.get(&key)
                && *original != folder
            {
                return owners.clone();
            }
        }
        let key = folded(path);
        if let Some(owner) = self.files.get(&key) {
            return vec![owner];
        }
        self.folders
            .get(&key)
            .map_or_else(Vec::new, |(_, owners)| owners.clone())
    }
}

pub(super) fn validate(contents: &Contents) -> Result<(), Error> {
    let mut budget = Budget::default();
    let mut library = false;
    let mut seen = HashMap::new();
    for (name, (size, _)) in contents {
        budget.entry(*size)?;
        path(name)?;
        for (at, _) in name.match_indices('/') {
            let folder = &name[..at];
            if let Some(other) = seen.insert(folded(folder), Some(folder))
                && other != Some(folder)
            {
                return Err(Error::Path);
            }
        }
        if seen.insert(folded(name), None).is_some() {
            return Err(Error::Path);
        }
        library |= *size != 0
            && !name.contains('/')
            && Path::new(name).extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("asi")
            });
    }
    if !library {
        return Err(Error::NoLibrary);
    }
    Ok(())
}

fn open(path: &Path, flags: OFlags) -> io::Result<File> {
    let fd = openat2(
        CWD,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    Ok(File::from(fd))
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
    open_linked(path, 1)
}

/// A record gets its name as a second link, and a kill can come before the first one is gone.
pub(super) fn open_record(path: &Path) -> io::Result<File> {
    open_linked(path, 2)
}

fn open_linked(path: &Path, most: u64) -> io::Result<File> {
    let file = open(path, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY)?;
    let meta = file.metadata()?;
    if !meta.is_file() || !(1..=most).contains(&meta.nlink()) {
        return Err(io::Error::other("not a private regular file"));
    }
    Ok(file)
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
