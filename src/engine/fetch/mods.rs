//! A mod download has the ordinary resume and pin checks, but is never published as a tool.
//! Only named regular files stream into the installation transaction.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::bufread::MultiGzDecoder;
use lzma_rust2::XzReader;

use super::unpack::ZstdReader;
use super::{Cancel, Conduct, Job, Kind, Places, Progress, Reporter, Sha256, Step, download};
use crate::engine::list::{self, Mod, ModFile};
use crate::engine::mods::{self, Budget, Error};

pub(crate) fn mod_files(
    conduct: &Conduct,
    root: &Path,
    dest: &Path,
    entry: &Mod,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Error> {
    let mut downloads = Budget::default();
    let mut names = HashSet::new();
    for part in &entry.files {
        downloads.entry(part.file.size)?;
        if part.file.size == 0 || part.installed.is_empty() || part.file.addresses.is_empty() {
            return Err(Error::Package);
        }
        for name in &part.installed {
            mods::path(name)?;
            if !names.insert(mods::folded(name)) {
                return Err(Error::Path);
            }
        }
    }
    let mut budget = Budget::default();
    let destination = mods::directory(dest)?;
    let mut reporter = Reporter::new(cancel, progress, conduct.report_every);
    for part in &entry.files {
        let hash = Sha256::from(part.file.sha256);
        let version = hash.to_string();
        let addresses = &part.file.addresses;
        #[cfg(test)]
        let addresses = &addresses
            .iter()
            .map(|address| match conduct.door {
                Some(door) => address.replace("https://mods.example/", &format!("http://{door}/")),
                None => address.clone(),
            })
            .collect::<Vec<_>>();
        let job = Job {
            name: "mod",
            version: &version,
            addresses,
            split: None,
            sums: None,
            size: part.file.size,
            sha256: Some(hash),
            own_source: false,
            kind: Kind::File {
                name: "download".to_owned(),
            },
            unpacked_size: if part.file.kind == list::Kind::Plain {
                0
            } else {
                part.file.size
            },
        };
        let places = Places::in_folder(root.to_owned(), &version);
        match fs::DirBuilder::new().create(&places.work) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                mods::directory(&places.work)?;
                for entry in fs::read_dir(&places.work)? {
                    let path = entry?.path();
                    let maximum = if path == places.download {
                        job.size
                    } else if path == places.source || path == places.source.with_extension("new") {
                        16 << 10
                    } else {
                        return Err(Error::Path);
                    };
                    if mods::open_file(&path)?.metadata()?.len() > maximum {
                        return Err(Error::Limit);
                    }
                }
            }
            Err(error) => return Err(error.into()),
        }
        let work = mods::directory(&places.work)?;
        download::download(conduct, &job, &places, &mut reporter)?;
        if part.file.kind != list::Kind::Plain {
            reporter.begin(Step::Unpacking, 0, job.size)?;
        }
        mods::same_origin(dest, &destination)?;
        mods::same_origin(&places.work, &work)?;
        // The download reports completion before returning. Check the handle we actually use,
        // not a previous occupant of its name.
        let mut source = mods::open_file(&places.download)?;
        let mut digest = super::Hasher::new();
        let mut left = job.size;
        super::read_pieces(&mut (&source).take(job.size + 1), Error::File, |piece| {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            left = left.checked_sub(piece.len() as u64).ok_or(Error::Changed)?;
            digest.update(piece);
            Ok(())
        })?;
        if left != 0 || digest.finish() != hash {
            return Err(Error::Changed);
        }
        if part.file.kind == list::Kind::Plain {
            let [name] = &part.installed[..] else {
                return Err(Error::Package);
            };
            if name.contains('/') {
                return Err(Error::Path);
            }
            budget.entry(job.size)?;
            source.sync_all()?;
            mods::publish::plain(&work, &places.download, &destination, name)?;
            mods::same_origin(&dest.join(name), &source)?;
        } else {
            source.seek(SeekFrom::Start(0))?;
            unpack(part, source, dest, &mut budget, cancel)?;
        }
        mods::same_origin(&places.work, &work)?;
        places.clear_work();
    }
    Ok(())
}

fn unpack(
    part: &ModFile,
    file: File,
    dest: &Path,
    budget: &mut Budget,
    cancel: &Cancel,
) -> Result<(), Error> {
    let mut wanted: HashSet<_> = part.installed.iter().map(String::as_str).collect();
    let mut seen = HashSet::new();
    let mut member = |name: &str, folder: bool, size: u64, reader: &mut dyn Read| {
        let name = if folder {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        mods::path(name)?;
        if !seen.insert(mods::folded(name)) {
            return Err(Error::Path);
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if folder {
            if size != 0 {
                return Err(Error::Package);
            }
            return Ok(());
        }
        if wanted.remove(name) {
            let mut output = mods::create(dest, name)?;
            let mut left = size;
            super::read_pieces(&mut reader.take(size + 1), Error::File, |piece| {
                if cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                left = left.checked_sub(piece.len() as u64).ok_or(Error::Package)?;
                output.write_all(piece)?;
                Ok(())
            })?;
            if left != 0 {
                return Err(Error::Package);
            }
            output.sync_all()?;
        }
        Ok(())
    };
    let reader = BufReader::new(file);
    if part.file.kind == list::Kind::Zip {
        let mut zip = zip::ZipArchive::new(reader).map_err(|_| Error::Package)?;
        if zip.len() > 4096 || zip.has_duplicate_names() {
            return Err(Error::Package);
        }
        zip.validate_header_consistency()
            .map_err(|_| Error::Package)?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|_| Error::Package)?;
            let mode = entry.unix_mode().unwrap_or_default() & 0o170_000;
            if entry.is_symlink() || !matches!(mode, 0 | 0o100_000 | 0o040_000) {
                return Err(Error::Package);
            }
            let name = entry.name().map_err(|_| Error::Package)?.replace('\\', "/");
            budget.entry(entry.size())?;
            member(&name, entry.is_dir(), entry.size(), &mut entry)?;
        }
    } else {
        let decoded: Box<dyn Read> = match part.file.kind {
            list::Kind::Tar => Box::new(reader),
            list::Kind::TarGz => Box::new(MultiGzDecoder::new(reader)),
            list::Kind::TarXz => Box::new(XzReader::new_mem_limit(reader, true, 64 << 10)),
            list::Kind::TarZst => Box::new(ZstdReader::new(reader)),
            list::Kind::Plain | list::Kind::Zip => return Err(Error::Package),
        };
        let mut archive = tar::Archive::new(decoded);
        let mut extension = Extension::default();
        // The cooked iterator consumes and allocates the extension bodies before yielding
        // an entry. Charge even metadata and unlisted entries before reading their bodies.
        for entry in archive.entries()?.raw(true) {
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            let size = entry.size();
            budget.entry(size)?;
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if kind.is_pax_global_extensions()
                || kind.is_pax_local_extensions()
                || kind.is_gnu_longname()
                || kind.is_gnu_longlink()
            {
                extension.read(kind, size, &mut entry)?;
                continue;
            }
            let raw = entry.path_bytes();
            let name = extension.path.as_deref().unwrap_or(&raw);
            let is_folder = kind.is_dir()
                || kind.is_file() && entry.header().as_ustar().is_none() && name.ends_with(b"/");
            if !is_folder && !kind.is_file() || extension.size.is_some_and(|value| value != size) {
                return Err(Error::Package);
            }
            let name = str::from_utf8(name).map_err(|_| Error::Path)?.to_owned();
            member(&name, is_folder, size, &mut entry)?;
            extension = Extension::default();
        }
        if extension.local || extension.path.is_some() {
            return Err(Error::Package);
        }
    }
    if !wanted.is_empty() {
        return Err(Error::Package);
    }
    Ok(())
}

#[derive(Default)]
struct Extension {
    local: bool,
    path: Option<Vec<u8>>,
    size: Option<u64>,
}

impl Extension {
    fn read(
        &mut self,
        kind: tar::EntryType,
        size: u64,
        reader: &mut dyn Read,
    ) -> Result<(), Error> {
        if size > 64 << 10 {
            return Err(Error::Limit);
        }
        if kind.is_gnu_longlink() {
            return Err(Error::Package);
        }
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| Error::Limit)?];
        reader.read_exact(&mut bytes)?;
        if kind.is_gnu_longname() {
            if self.path.is_some() {
                return Err(Error::Package);
            }
            if bytes.last() == Some(&0) {
                bytes.pop();
            }
            self.path = Some(bytes);
            return Ok(());
        }
        let global = kind.is_pax_global_extensions();
        if self.local
            || !bytes.is_empty()
                && (!bytes.ends_with(b"\n")
                    || bytes.starts_with(b"\n")
                    || bytes.windows(2).any(|pair| pair == b"\n\n"))
        {
            return Err(Error::Package);
        }
        self.local = !global;
        for field in tar::PaxExtensions::new(&bytes) {
            let field = field.map_err(|_| Error::Package)?;
            match field.key_bytes() {
                b"path" if !global && self.path.is_none() => {
                    self.path = Some(field.value_bytes().to_vec());
                }
                b"size" if !global && self.size.is_none() => {
                    let size = field.value().map_err(|_| Error::Package)?;
                    self.size = Some(size.parse().map_err(|_| Error::Package)?);
                }
                b"path" | b"size" | b"linkpath" | b"" => return Err(Error::Package),
                key if key.starts_with(b"GNU.sparse.") => return Err(Error::Package),
                _ => {}
            }
        }
        Ok(())
    }
}
