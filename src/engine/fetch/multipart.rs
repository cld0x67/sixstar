//! The files a maker publishes beside or instead of one archive: its numbered parts, and the list
//! of sums that a single archive can have too. They stay in the claimed version's work folder
//! until the whole archive passes.

use std::fs::{self, File};
use std::io::{self, Read, Write};

use super::record::{read_pieces, sha256_of};
use super::{
    ArchiveError, Asset, Conduct, FetchError, Job, MAX_TEXT, Places, Progress, Reporter, Sha256,
    Split, Step, Sums, download, on_disk,
};

pub(super) const PIECE: &str = "piece";
pub(super) const PIECE_SOURCE: &str = "piece.json";

/// The digest the maker's list names for the archive; nothing where it has no line for it.
pub(super) fn listed(
    conduct: &Conduct,
    job: &Job<'_>,
    sums: &Sums,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<Option<Sha256>, FetchError> {
    let piece = piece_of(places);
    let mut bytes = Vec::new();
    // The list is no part of the download a person waits for.
    load(conduct, job, &sums.list, None, &piece, reporter)?
        .take(MAX_TEXT + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| on_disk(&piece.download, source))?;
    if bytes.len() as u64 != sums.list.size || sums.list.size > MAX_TEXT {
        return Err(invalid_sums(job));
    }
    let text = str::from_utf8(&bytes).map_err(|_| invalid_sums(job))?;
    checksum(text, &sums.archive).map_err(|_| invalid_sums(job))
}

/// Where a file beside the archive is loaded, apart from an archive that a later try goes on with.
fn piece_of(places: &Places) -> Places {
    Places {
        download: places.work.join(PIECE),
        source: places.work.join(PIECE_SOURCE),
        ..places.clone()
    }
}

/// Loads `asset` as the piece. `before` is what the earlier parts brought, nothing for a file that
/// is no part.
fn load(
    conduct: &Conduct,
    job: &Job<'_>,
    asset: &Asset,
    before: Option<u64>,
    piece: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<File, FetchError> {
    // Only a retry within this download may resume: the next asset can be the same size.
    remove(&piece.download)?;
    let (cancel, every) = (reporter.cancel, reporter.every);
    // A person sees one download, whose parts add up and are checked once joined.
    let mut whole = |part: Progress| {
        if part.step != Step::Checking {
            (reporter.progress)(Progress {
                step: part.step,
                done: before.map_or(0, |before| before.saturating_add(part.done)),
                total: job.size,
            });
        }
    };
    let part = Job {
        addresses: std::slice::from_ref(&asset.address),
        size: asset.size,
        split: None,
        sums: None,
        kind: job.kind.clone(),
        // A missing amount of space is told for the archive, never for the list before it.
        unpacked_size: before.map_or(0, |_| job.unpacked_size),
        ..*job
    };
    let mut shown = Reporter::new(cancel, &mut whole, every);
    download::download(conduct, &part, piece, &mut shown)?;
    File::open(&piece.download).map_err(|source| on_disk(&piece.download, source))
}

pub(super) fn join(
    conduct: &Conduct,
    job: &Job<'_>,
    split: &Split,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<Sha256, FetchError> {
    let piece = piece_of(places);
    let path = &places.download;
    remove(path)?;
    let mut joined = File::create_new(path).map_err(|source| on_disk(path, source))?;
    let mut size = 0_u64;
    for part in &split.parts {
        let mut file = load(conduct, job, part, Some(size), &piece, reporter)?;
        let mut copied = 0_u64;
        read_pieces(
            &mut file,
            |error| on_disk(&piece.download, error),
            |bytes| {
                reporter.check_cancel()?;
                copied = copied.saturating_add(bytes.len() as u64);
                if copied > part.size {
                    return Err(wrong_size(part, copied));
                }
                joined
                    .write_all(bytes)
                    .map_err(|error| on_disk(path, error))
            },
        )?;
        if copied != part.size {
            return Err(wrong_size(part, copied));
        }
        size = size.saturating_add(copied);
    }
    remove(&piece.download)?;
    joined.flush().map_err(|error| on_disk(path, error))?;
    drop(joined);
    reporter.begin(Step::Checking, 0, job.size)?;
    let mut read = 0;
    let found = sha256_of(path, &mut read, reporter)?
        .ok_or_else(|| on_disk(path, io::Error::other("cannot read the joined archive")))?;
    if size != job.size || read != job.size {
        return Err(FetchError::WrongSize {
            address: split.name.clone(),
            expected: job.size,
            found: Some(read),
        });
    }
    reporter.finish()?;
    Ok(found)
}

fn remove(path: &std::path::Path) -> Result<(), FetchError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(on_disk(path, error)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn wrong_size(part: &Asset, found: u64) -> FetchError {
    FetchError::WrongSize {
        address: part.address.clone(),
        expected: part.size,
        found: Some(found),
    }
}

fn invalid_sums(job: &Job<'_>) -> FetchError {
    FetchError::Archive {
        name: job.name.to_owned(),
        version: job.version.to_owned(),
        reason: ArchiveError::Unreadable {
            detail: "invalid SHA256SUMS.txt".to_owned(),
        },
    }
}

fn checksum(text: &str, name: &str) -> Result<Option<Sha256>, super::ParseSha256Error> {
    let mut found = None;
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
    {
        let Some((digest, file)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let file = file.trim_start();
        if file.strip_prefix('*').unwrap_or(file) == name {
            if found.is_some() {
                return Err(super::ParseSha256Error);
            }
            found = Some(digest.parse()?);
        }
    }
    Ok(found)
}
