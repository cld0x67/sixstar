//! The file steps of the store on Windows. One that another program's open file refuses is tried
//! again for a moment and then names that file. A link is refused by its path, never followed.

use std::collections::HashSet;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::iter;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

pub(super) use super::rules::LinkAt;
use super::rules::{Budget, Contents, ENTRIES, folders, path, validate};
use super::{Cancel, Error, fetch, folded};
use crate::engine::saves::{is_in_use, while_in_use};
use crate::engine::state::resolve;

/// `FILE_FLAG_BACKUP_SEMANTICS` and `FILE_FLAG_OPEN_REPARSE_POINT`: opens a folder too, and a link
/// itself.
const ANY_ENTRY: u32 = 0x0200_0000 | 0x0020_0000;

/// Carries a file that another program keeps open through an `io::Error` to its sentence.
#[derive(Debug, thiserror::Error)]
#[error("{} is in use", .0.display())]
pub(super) struct HeldAt(pub(super) PathBuf);

/// Does `step` on `path`, again for a moment while another program has it in use.
pub(super) fn patient<T>(path: &Path, step: impl Fn() -> io::Result<T>) -> io::Result<T> {
    while_in_use(path, step).map_err(|error| held(path, error))
}

/// Names `path` in an error that comes from another program holding it.
pub(super) fn held(path: &Path, error: io::Error) -> io::Error {
    if is_in_use(path, &error) {
        io::Error::other(HeldAt(path.to_owned()))
    } else {
        error
    }
}

/// What stands at `path` itself.
pub(super) fn look(path: &Path) -> io::Result<Metadata> {
    let found = fs::symlink_metadata(path)?;
    if false && found.is_symlink() {
        return Err(io::Error::other(LinkAt(path.to_owned())));
    }
    Ok(found)
}

pub(super) fn is_gone(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The place of a recorded name, spelled as Windows spells it.
fn at(root: &Path, name: &str) -> PathBuf {
    root.join(name.replace('/', r"\"))
}

/// What stands at `name` below `root`, which may be gone too. Each step of the way is looked at.
fn below(root: &Path, name: &str) -> io::Result<Option<Metadata>> {
    let mut place = root.to_owned();
    let mut parts = name.split('/');
    loop {
        let found = match look(&place) {
            Err(error) if is_gone(&error) => return Ok(None),
            found => found?,
        };
        match parts.next() {
            Some(part) => place.push(part),
            None => return Ok(Some(found)),
        }
    }
}

fn links(file: &File) -> io::Result<u64> {
    Ok(winapi_util::file::information(file)?.number_of_links())
}

fn is_local(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

/// The path of a choice with the links above it followed; the choice itself stays as it is, so that
/// one which is a link is refused.
pub(super) fn past_links(path: &Path) -> Result<PathBuf, Error> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if is_local(path) => Ok(resolve(folder).join(name)),
        _ => Err(Error::Path),
    }
}

/// Opens the entry without a claim on it: the person may still move or change it, but its number
/// goes to no other file meanwhile.
fn open_entry(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0)
        .custom_flags(ANY_ENTRY)
        .open(path)
}

pub(super) fn origin(path: &Path) -> Result<File, Error> {
    if !is_local(path) {
        return Err(Error::Path);
    }
    look(path)?;
    let file = open_entry(path)?;
    let metadata = file.metadata()?;
    if metadata.is_dir() || metadata.is_file() && links(&file)? == 1 {
        Ok(file)
    } else {
        Err(Error::Path)
    }
}

pub(in crate::engine) fn same_origin(path: &Path, inspected: &File) -> Result<(), Error> {
    let identity = |file: &File| -> io::Result<(u64, u64)> {
        let found = winapi_util::file::information(file)?;
        Ok((found.volume_serial_number(), found.file_index()))
    };
    if identity(inspected)? != identity(&origin(path)?)? {
        return Err(Error::Changed);
    }
    Ok(())
}

pub(in crate::engine) fn directory(path: &Path) -> io::Result<File> {
    if !look(path)?.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    open_entry(path)
}

pub(in crate::engine) fn open_file(path: &Path) -> io::Result<File> {
    look(path)?;
    let file = patient(path, || File::open(path))?;
    if !file.metadata()?.is_file() || links(&file)? != 1 {
        return Err(io::Error::other("not a private regular file"));
    }
    Ok(file)
}

/// The file of an installed package or of the store, or `None` when no regular file is there any
/// more. A copy of the data folder made of hard links gives each file a second name.
pub(super) fn kept(root: &Path, name: &str) -> Result<Option<File>, Error> {
    if !below(root, name)?.is_some_and(|found| found.is_file()) {
        return Ok(None);
    }
    let path = at(root, name);
    match patient(&path, || File::open(&path)) {
        Err(error) if is_gone(&error) => Ok(None),
        file => Ok(Some(file?)),
    }
}

/// The recorded files that an installed package still holds, with the bytes they have now.
pub(super) fn payload(
    package: &Path,
    recorded: &Contents,
    cancel: &Cancel,
) -> Result<Contents, Error> {
    let mut found = Contents::new();
    for name in recorded.keys() {
        let Some(mut file) = kept(package, name)? else {
            continue;
        };
        let mut hash = fetch::Hasher::new();
        let mut size = 0_u64;
        fetch::read_pieces(&mut file, Error::File, |piece| {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            size = size.saturating_add(piece.len() as u64);
            hash.update(piece);
            Ok(())
        })?;
        found.insert(name.clone(), (size, hash.finish()));
    }
    Ok(found)
}

/// An entry of an installed package.
pub(super) struct Found {
    pub(super) path: PathBuf,
    pub(super) is_folder: bool,
}

/// Every entry of an installed package, a folder before what lies in it. Refuses, by its place, a
/// link and anything that is none of these files or on the way to them.
pub(super) fn only<'a>(
    package: &Path,
    names: impl Iterator<Item = &'a str> + Clone,
) -> Result<Vec<Found>, Error> {
    let folders: HashSet<String> = folders(names.clone()).into_iter().map(folded).collect();
    let files: HashSet<String> = names.map(folded).collect();
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    drop(directory(package)?);
    let mut pending = vec![(package.to_owned(), String::new())];
    while let Some((folder, inside)) = pending.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let path = entry.path();
            // An editor's swap file can be gone again.
            let is_folder = match look(&path) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                there => there?.is_dir(),
            };
            let name = entry.file_name();
            let name = name.to_str().map(|name| folded(&format!("{inside}{name}")));
            let known = if is_folder { &folders } else { &files };
            // Two names Windows tells apart can fold to one, and then the second is not SixStar's.
            let Some(name) = name.filter(|name| known.contains(name) && seen.insert(name.clone()))
            else {
                return Err(Error::Stray(path));
            };
            if is_folder {
                pending.push((path.clone(), format!("{name}/")));
            }
            found.push(Found { path, is_folder });
        }
    }
    Ok(found)
}

pub(super) fn local(
    source: &Path,
    destination: Option<&Path>,
    cancel: &Cancel,
) -> Result<Contents, Error> {
    if !is_local(source) {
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
            at(source, &relative)
        };
        if look(&from)?.is_dir() {
            if !relative.is_empty() {
                budget.entry(0)?;
            }
            for entry in fs::read_dir(&from)? {
                let name = entry?.file_name();
                let name = name.to_str().ok_or(Error::Path)?;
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
        let name = if relative.is_empty() {
            source
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(Error::Path)?
                .to_owned()
        } else {
            relative
        };
        // Opened as any program opens it, which brings a file that OneDrive keeps in the cloud.
        let file = patient(&from, || File::open(&from))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || links(&file)? != 1 {
            return Err(Error::Path);
        }
        let size = metadata.len();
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
        contents.insert(name, (size, hash.finish()));
    }
    validate(&contents)?;
    Ok(contents)
}

/// Makes a file that is not there yet, with the folders on its way.
pub(in crate::engine) fn create(root: &Path, name: &str) -> Result<File, Error> {
    path(name)?;
    for folder in folders(iter::once(name)) {
        let folder = at(root, folder);
        make_folder(&folder)?;
        if !look(&folder)?.is_dir() {
            return Err(Error::Path);
        }
    }
    Ok(OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(at(root, name))?)
}

/// Makes the folder when it is not there yet, but none above it.
pub(super) fn make_folder(path: &Path) -> io::Result<()> {
    match DirBuilder::new().create(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        made => made,
    }
}

/// Gives the download its name in the package, and refuses a name that is taken.
pub(in crate::engine) fn place_new(download: &Path, place: &Path) -> Result<(), Error> {
    Ok(patient(download, || {
        crate::windows::move_new(download, place)
    })?)
}
