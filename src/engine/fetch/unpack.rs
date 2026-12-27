//! Turns a proven download into the files of a version.
//!
//! The archive is its maker's, but a maker can pack badly: nothing in it is written outside the
//! new folder, nothing is written through a link, and no link may lead out of the folder.

use std::cell::Cell;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use flate2::bufread::MultiGzDecoder;
use lzma_rust2::XzReader;
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};

use super::record::{Entries, Entry, FILES_FOLDER, Hasher, Sha256, read_pieces};
use super::{
    ArchiveError, FetchError, Job, Kind, Places, Reporter, Step, make_folder, on_disk, system,
};

/// As many links as Linux follows before it gives up on a path.
const MOST_LINKS: usize = 40;
const LONGEST_LINK: u64 = 4096;

/// Folds a name as Windows compares file names: compatibility-composed, lowercased then
/// uppercased, and composed again.
#[cfg(any(target_os = "linux", windows))]
pub(in crate::engine) fn folded(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;

    name.nfkc()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .nfc()
        .collect()
}

/// Whether `stem`, a folded name's part before its first dot, is a Windows device name.
#[cfg(any(target_os = "linux", windows))]
pub(in crate::engine) fn device_name(stem: &str) -> bool {
    matches!(
        stem,
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || matches!(
        stem.as_bytes(),
        [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
    )
}

/// Unpacks the download, whose SHA-256 is `sha256`, into the new folder and gives what it put
/// there.
pub(super) fn unpack(
    job: &Job<'_>,
    sha256: Sha256,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<Entries, FetchError> {
    places.clear_unpacked()?;
    make_folder(&places.new)?;
    let root = places.new.join(FILES_FOLDER);
    make_folder(&root)?;
    let path = &places.download;
    let mut unpacking = Unpacking {
        job,
        download: path,
        root,
        entries: Entries::new(),
        reporter,
    };
    if let Kind::File { name } = &job.kind {
        unpacking.take_file(name, sha256)?;
        return Ok(unpacking.entries);
    }
    let file = File::open(path).map_err(|source| on_disk(path, source))?;
    unpacking.reporter.begin(Step::Unpacking, 0, job.size)?;
    let read = Cell::new(0);
    let archive = BufReader::with_capacity(64 * 1024, Counted { file, read: &read });
    match &job.kind {
        Kind::File { .. } => {}
        Kind::Zip => unpacking.zip(archive)?,
        Kind::Tar => unpacking.tar(archive, &read)?,
        Kind::TarGz => unpacking.tar(MultiGzDecoder::new(archive), &read)?,
        Kind::TarXz => unpacking.tar(XzReader::new(archive, true), &read)?,
        Kind::TarZst => unpacking.tar(ZstdReader::new(archive), &read)?,
        Kind::CabinetMember {
            member,
            name,
            size,
            sha256,
        } => unpacking.cabinet_member(archive, member, name, (*size, *sha256))?,
    }
    unpacking.check_links()?;
    if unpacking.entries.is_empty() {
        return Err(unpacking.refuse(ArchiveError::Empty));
    }
    unpacking.reporter.finish()?;
    Ok(unpacking.entries)
}

/// Counts what a decoder has read of the archive, which is how far the unpacking is.
struct Counted<'a> {
    file: File,
    read: &'a Cell<u64>,
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buf)?;
        self.read.set(self.read.get().saturating_add(count as u64));
        Ok(count)
    }
}

impl Seek for Counted<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

struct Unpacking<'a, 'r> {
    job: &'a Job<'a>,
    download: &'a Path,
    root: PathBuf,
    entries: Entries,
    reporter: &'a mut Reporter<'r>,
}

impl Unpacking<'_, '_> {
    fn tar(&mut self, packed: impl Read, read: &Cell<u64>) -> Result<(), FetchError> {
        let mut archive = tar::Archive::new(packed);
        let entries = archive.entries().map_err(|error| self.unreadable(error))?;
        for entry in entries {
            let mut entry = entry.map_err(|error| self.unreadable(error))?;
            let name = entry
                .path()
                .map_err(|error| self.unreadable(error))?
                .into_owned();
            let kind = entry.header().entry_type();
            // Archives from before `ustar` mark a folder by the slash at the end alone.
            let is_folder = kind.is_dir()
                || kind.is_file()
                    && entry.header().as_ustar().is_none()
                    && entry.path_bytes().ends_with(b"/");
            if kind.is_pax_global_extensions() {
                continue;
            } else if is_folder {
                self.folder(&name)?;
            } else if kind.is_symlink() || kind.is_hard_link() {
                let target = entry
                    .link_name()
                    .map_err(|error| self.unreadable(error))?
                    .unwrap_or_default()
                    .into_owned();
                if kind.is_symlink() {
                    self.link(&name, target.into_os_string())?;
                } else {
                    self.hard_link(&name, &target)?;
                }
            } else if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
                let mode = entry
                    .header()
                    .mode()
                    .map_err(|error| self.unreadable(error))?;
                self.file(&name, mode & 0o111 != 0, &mut entry, |_written| read.get())?;
            } else {
                return Err(self.refuse(ArchiveError::Special { entry: name }));
            }
            self.reporter.advance(read.get())?;
        }
        Ok(())
    }

    /// The decoder jumps about in a zip file, so the progress counts packed bytes of whole entries.
    fn zip(&mut self, archive: impl Read + Seek) -> Result<(), FetchError> {
        let mut archive = zip::ZipArchive::new(archive).map_err(|error| self.bad_zip(error))?;
        let mut done = 0_u64;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| self.bad_zip(error))?;
            let name = entry
                .name()
                .map_err(|error| self.bad_zip(error))?
                .into_owned();
            let Some(place) = zip_place(&name) else {
                return Err(self.refuse(ArchiveError::Outside { entry: name.into() }));
            };
            let (packed, size) = (entry.compressed_size(), entry.size());
            if entry.is_dir() {
                self.folder(&place)?;
            } else if entry.is_symlink() {
                let mut target = String::new();
                entry
                    .by_ref()
                    .take(LONGEST_LINK)
                    .read_to_string(&mut target)
                    .map_err(|error| self.unreadable(error))?;
                self.link(&place, target.into())?;
            } else {
                let executable = entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
                self.file(&place, executable, &mut entry, |written| {
                    done.saturating_add(share(packed, written, size))
                })?;
            }
            done = done.saturating_add(packed);
            self.reporter.advance(done)?;
        }
        Ok(())
    }

    fn cabinet_member(
        &mut self,
        archive: impl Read + Seek,
        member: &str,
        name: &str,
        (size, sha256): (u64, Sha256),
    ) -> Result<(), FetchError> {
        let mut cabinet = cab::Cabinet::new(archive).map_err(|error| self.unreadable(error))?;
        let wrong = || ArchiveError::WrongMember {
            member: member.to_owned(),
        };
        let Some(packed) = cabinet.get_file_entry(member) else {
            return Err(self.refuse(ArchiveError::NoMember {
                member: member.to_owned(),
            }));
        };
        if u64::from(packed.uncompressed_size()) != size {
            return Err(self.refuse(wrong()));
        }
        let mut packed = cabinet
            .read_file(member)
            .map_err(|error| self.unreadable(error))?;
        let total = self.job.size;
        self.file(Path::new(name), false, &mut packed, |written| {
            share(total, written, size)
        })?;
        let expected = Entry::File {
            size,
            sha256,
            executable: false,
        };
        if self.entries.get(Path::new(name)) != Some(&expected) {
            return Err(self.refuse(wrong()));
        }
        Ok(())
    }

    /// Gives the download its place without a copy. A second name leaves the first one in place
    /// for the next call, if this one is killed before the switch.
    fn take_file(&mut self, name: &str, sha256: Sha256) -> Result<(), FetchError> {
        let path = self.root.join(name);
        if fs::hard_link(self.download, &path).is_err() {
            fs::rename(self.download, &path).map_err(|source| on_disk(&path, source))?;
        }
        let entry = Entry::File {
            size: self.job.size,
            sha256,
            executable: false,
        };
        self.entries.insert(name.into(), entry);
        Ok(())
    }

    fn folder(&mut self, name: &Path) -> Result<(), FetchError> {
        let name = self.place_of(name)?;
        self.make_folders(&name)
    }

    fn file(
        &mut self,
        name: &Path,
        executable: bool,
        packed: &mut dyn Read,
        progress: impl Fn(u64) -> u64,
    ) -> Result<(), FetchError> {
        let name = self.free_place_of(name)?;
        let path = self.root.join(&name);
        let mut file =
            system::create_file(&path, executable).map_err(|source| on_disk(&path, source))?;
        let mut hasher = Hasher::new();
        let mut size = 0_u64;
        let (job, download) = (self.job, self.download);
        let reporter = &mut *self.reporter;
        read_pieces(
            packed,
            |error| unreadable(job, download, error),
            |piece| {
                file.write_all(piece)
                    .map_err(|source| on_disk(&path, source))?;
                hasher.update(piece);
                size = size.saturating_add(piece.len() as u64);
                reporter.advance(progress(size))
            },
        )?;
        let entry = Entry::File {
            size,
            sha256: hasher.finish(),
            executable,
        };
        self.entries.insert(name, entry);
        Ok(())
    }

    /// Where the link leads is judged at the end: it may name what is packed after it.
    fn link(&mut self, name: &Path, target: OsString) -> Result<(), FetchError> {
        let name = self.free_place_of(name)?;
        let path = self.root.join(&name);
        system::create_link(&target, &path).map_err(|source| on_disk(&path, source))?;
        self.entries.insert(name, Entry::Link { target });
        Ok(())
    }

    /// A second name of a file that was packed before it.
    fn hard_link(&mut self, name: &Path, first: &Path) -> Result<(), FetchError> {
        let outside = || ArchiveError::Outside {
            entry: name.to_owned(),
        };
        let Ok(first) = self.place_of(first) else {
            return Err(self.refuse(outside()));
        };
        let entry = match self.entries.get(&first) {
            Some(entry @ (Entry::File { .. } | Entry::Link { .. })) => entry.clone(),
            Some(Entry::Folder) | None => return Err(self.refuse(outside())),
        };
        let name = self.place_of(name)?;
        if name == first {
            return Ok(());
        }
        let name = self.free_place_of(&name)?;
        let path = self.root.join(&name);
        fs::hard_link(self.root.join(first), &path).map_err(|source| on_disk(&path, source))?;
        self.entries.insert(name, entry);
        Ok(())
    }

    /// The entry's name as a place below the folder.
    fn place_of(&self, name: &Path) -> Result<PathBuf, FetchError> {
        inside(name).ok_or_else(|| {
            self.refuse(ArchiveError::Outside {
                entry: name.to_owned(),
            })
        })
    }

    /// The place of an entry that is no folder, with its folders made and nothing there: of two
    /// entries with one name the later one counts.
    fn free_place_of(&mut self, name: &Path) -> Result<PathBuf, FetchError> {
        let place = self.place_of(name)?;
        let Some(parent) = place.parent() else {
            return Err(self.refuse(ArchiveError::Outside {
                entry: name.to_owned(),
            }));
        };
        self.make_folders(parent)?;
        match self.entries.get(&place) {
            None => {}
            Some(Entry::File { .. } | Entry::Link { .. }) => {
                let path = self.root.join(&place);
                super::retry_in_use(&path, || fs::remove_file(&path))
                    .map_err(|source| on_disk(&path, source))?;
            }
            Some(Entry::Folder) => return Err(self.refuse(ArchiveError::Clash { entry: place })),
        }
        Ok(place)
    }

    /// Makes the folder and those above it. Every part has to be a folder this archive made, so
    /// nothing is ever written through a link, also not through one that a file system without
    /// upper and lower case takes for the same name.
    #[expect(clippy::create_dir, reason = "a name that is taken has to be an error")]
    fn make_folders(&mut self, name: &Path) -> Result<(), FetchError> {
        let mut place = PathBuf::new();
        for part in name {
            place.push(part);
            match self.entries.get(&place) {
                Some(Entry::Folder) => {}
                Some(Entry::File { .. } | Entry::Link { .. }) => {
                    return Err(self.refuse(ArchiveError::Clash { entry: place }));
                }
                None => {
                    let path = self.root.join(&place);
                    fs::create_dir(&path).map_err(|source| on_disk(&path, source))?;
                    self.entries.insert(place.clone(), Entry::Folder);
                }
            }
        }
        Ok(())
    }

    /// Refuses the archive when a link of it leads out of the folder, also by way of another link.
    fn check_links(&self) -> Result<(), FetchError> {
        for (name, entry) in &self.entries {
            if let Entry::Link { target } = entry
                && !self.stays_inside(name, target)
            {
                return Err(self.refuse(ArchiveError::Outside {
                    entry: name.clone(),
                }));
            }
        }
        Ok(())
    }

    fn stays_inside(&self, link: &Path, target: &OsStr) -> bool {
        let mut place = link.parent().map_or_default(Path::to_owned);
        // The parts still to go, the next one last.
        let mut ahead = parts_backwards(target);
        let mut links = 1;
        while let Some(part) = ahead.pop() {
            match Path::new(&part).components().next() {
                Some(Component::Normal(_)) => place.push(&part),
                Some(Component::CurDir) | None => continue,
                Some(Component::ParentDir) => {
                    if !place.pop() {
                        return false;
                    }
                    continue;
                }
                Some(Component::RootDir | Component::Prefix(_)) => return false,
            }
            if let Some(Entry::Link { target }) = self.entries.get(&place) {
                links += 1;
                if links > MOST_LINKS {
                    // No program can follow it to anywhere.
                    return true;
                }
                place.pop();
                ahead.extend(parts_backwards(target));
            }
        }
        true
    }

    fn refuse(&self, reason: ArchiveError) -> FetchError {
        refuse(self.job, reason)
    }

    fn unreadable(&self, error: io::Error) -> FetchError {
        unreadable(self.job, self.download, error)
    }

    fn bad_zip(&self, error: zip::result::ZipError) -> FetchError {
        match error {
            zip::result::ZipError::Io(error) => self.unreadable(error),
            error => self.refuse(ArchiveError::Unreadable {
                detail: error.to_string(),
            }),
        }
    }
}

/// `name` as a place below the folder, or nothing when it leads up or starts at a root.
fn inside(name: &Path) -> Option<PathBuf> {
    let mut place = PathBuf::new();
    for component in name.components() {
        match component {
            Component::Normal(part) => place.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(place)
}

/// Why a zip entry's name is no place below the folder the archive is unpacked into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZipName {
    Absolute,
    Upwards,
}

/// The parts of a zip entry's name below the folder, or why it leads outside. The format knows `/`
/// alone, but some makers pack with `\`, which Windows reads as a separator too: either one parts
/// the name, and the parts are judged one by one, on every system as Windows would read them, so
/// that neither a way up, a root nor a drive becomes a name.
pub(crate) fn zip_parts(name: &str) -> Result<Vec<String>, ZipName> {
    if name.starts_with(['/', '\\']) {
        return Err(ZipName::Absolute);
    }
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        let drive = matches!(part.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
        match part {
            "" | "." => {}
            ".." => return Err(ZipName::Upwards),
            _ if drive && parts.is_empty() => return Err(ZipName::Absolute),
            _ => parts.push(part.to_owned()),
        }
    }
    Ok(parts)
}

/// A zip entry's name as a place below the folder.
fn zip_place(name: &str) -> Option<PathBuf> {
    let parts = zip_parts(name).ok()?;
    let mut place = PathBuf::new();
    for part in parts {
        place.push(part);
    }
    inside(&place)
}

fn parts_backwards(path: &OsStr) -> Vec<OsString> {
    let parts = Path::new(path).components().rev();
    parts.map(|part| part.as_os_str().to_owned()).collect()
}

/// The part of `whole` that stands for `done` of `total`.
fn share(whole: u64, done: u64, total: u64) -> u64 {
    let part = u128::from(whole) * u128::from(done) / u128::from(total.max(1));
    u64::try_from(part).map_or(whole, |part| part.min(whole))
}

fn refuse(job: &Job<'_>, reason: ArchiveError) -> FetchError {
    FetchError::Archive {
        name: job.name.to_owned(),
        version: job.version.to_owned(),
        reason,
    }
}

/// A decoder reports a broken archive with an error of its own; one with a system's error code
/// comes from the drive the archive lies on.
fn unreadable(job: &Job<'_>, download: &Path, error: io::Error) -> FetchError {
    if error.raw_os_error().is_some() {
        return on_disk(download, error);
    }
    let mut detail = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        detail.push_str(": ");
        detail.push_str(&inner.to_string());
        cause = inner.source();
    }
    refuse(job, ArchiveError::Unreadable { detail })
}

/// Reads all frames of a zstd file, where [`FrameDecoder`] knows one at a time: a file that was
/// packed by several threads has many, and some hold no data.
pub(super) struct ZstdReader<R> {
    source: R,
    frame: FrameDecoder,
}

impl<R: BufRead> ZstdReader<R> {
    pub(super) fn new(source: R) -> Self {
        Self {
            source,
            frame: FrameDecoder::new(),
        }
    }

    fn skip(&mut self, length: u32) -> io::Result<()> {
        let length = u64::from(length);
        let skipped = io::copy(&mut self.source.by_ref().take(length), &mut io::sink())?;
        if skipped < length {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}

impl<R: BufRead> Read for ZstdReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.frame.can_collect() > 0 {
                return self.frame.read(buf);
            }
            if !self.frame.is_finished() {
                self.frame
                    .decode_blocks(&mut self.source, BlockDecodingStrategy::UptoBlocks(1))
                    .map_err(io::Error::other)?;
                continue;
            }
            if self.source.fill_buf()?.is_empty() {
                return Ok(0);
            }
            match self.frame.init(&mut self.source) {
                Ok(()) => {}
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => self.skip(length)?,
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }
}
