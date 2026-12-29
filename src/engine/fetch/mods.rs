//! A mod download has the ordinary resume and pin checks, but is never published as a tool.
//! Only named regular files stream into the installation transaction.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use super::{Cancel, Conduct, Job, Kind, Places, Progress, Reporter, Sha256, Step, download};
use crate::engine::list::{self, ArchiveBudget, ArchiveFault, ModFile, archive_members};
use crate::engine::mods::{self, Error};

impl From<ArchiveFault> for Error {
    fn from(fault: ArchiveFault) -> Self {
        match fault {
            ArchiveFault::Limit | ArchiveFault::Deep(_) => Self::Limit,
            ArchiveFault::Path(_) | ArchiveFault::Duplicate(_) => Self::Path,
            ArchiveFault::Unreadable
            | ArchiveFault::Special(_)
            | ArchiveFault::FolderSize(_)
            | ArchiveFault::Package => Self::Package,
        }
    }
}

/// Downloads the files of several packages into their destinations as one run. The progress
/// counts every byte of every package as one total and never goes back.
pub(crate) fn mod_files_many(
    conduct: &Conduct,
    root: &Path,
    packages: &[(&[ModFile], &Path)],
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), Error> {
    let mut total: u64 = 0;
    for (files, _) in packages {
        validate(files)?;
        for part in *files {
            total = total.checked_add(part.file.size).ok_or(Error::Limit)?;
        }
    }
    let mut base = 0_u64;
    for (files, dest) in packages {
        let destination = mods::directory(dest)?;
        let mut budget = ArchiveBudget::default();
        for part in *files {
            let size = part.file.size;
            let offset = base;
            let mut report = |p: Progress| {
                let done = match p.step {
                    Step::Unpacking => offset.saturating_add(size),
                    Step::Downloading | Step::Waiting | Step::Checking => {
                        offset.saturating_add(p.done)
                    }
                };
                (progress)(Progress {
                    step: p.step,
                    done: done.min(total),
                    total,
                });
            };
            let mut reporter = Reporter::new(cancel, &mut report, conduct.report_every);
            let hash = Sha256::from(part.file.sha256);
            let version = hash.to_string();
            let addresses = &part.file.addresses;
            #[cfg(test)]
            let addresses = &addresses
                .iter()
                .map(|address| match conduct.door {
                    Some(door) => {
                        address.replace("https://mods.example/", &format!("http://{door}/"))
                    }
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
                        } else if path == places.source
                            || path == places.source.with_extension("new")
                        {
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
                #[cfg(target_os = "linux")]
                {
                    source.sync_all()?;
                    mods::publish::plain(&work, &places.download, &destination, name)?;
                }
                // Windows flushes no file that is open to read: the change flushes the package.
                #[cfg(windows)]
                mods::place_new(&places.download, &dest.join(name))?;
                mods::same_origin(&dest.join(name), &source)?;
            } else {
                source.seek(SeekFrom::Start(0))?;
                let unpacked = unpack(part, source, dest, &mut budget, cancel);
                if unpacked.is_err() {
                    places.clear_work();
                }
                unpacked?;
            }
            mods::same_origin(&places.work, &work)?;
            places.clear_work();
            base = base.saturating_add(size);
        }
    }
    Ok(())
}

/// The files a package names can be fetched and installed.
fn validate(files: &[ModFile]) -> Result<(), Error> {
    let mut downloads = ArchiveBudget::default();
    let mut names = HashSet::new();
    for part in files {
        downloads.entry(part.file.size)?;
        if part.file.size == 0 || part.installed.is_empty() || part.file.addresses.is_empty() {
            return Err(Error::Package);
        }
        if let Some(within) = &part.within
            && (part.file.kind == list::Kind::Plain || !list::is_within(within))
        {
            return Err(Error::Package);
        }
        for name in &part.installed {
            mods::path(name)?;
            if !names.insert(mods::folded(name)) {
                return Err(Error::Path);
            }
        }
    }
    Ok(())
}

fn unpack(
    part: &ModFile,
    file: File,
    dest: &Path,
    budget: &mut ArchiveBudget,
    cancel: &Cancel,
) -> Result<(), Error> {
    let mut wanted: HashMap<String, String> = part
        .installed
        .iter()
        .map(|name| (part.source(name), name.clone()))
        .collect();
    archive_members(part.file.kind, file, budget, |name, size, reader| {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let Some(target) = wanted.remove(name) else {
            return Ok(());
        };
        let mut output = mods::create(dest, &target)?;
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
        Ok(())
    })?;
    if !wanted.is_empty() {
        return Err(Error::Package);
    }
    Ok(())
}
