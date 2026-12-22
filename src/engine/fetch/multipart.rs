//! The maker's files stay in the claimed version's work folder until the joined archive passes.

use std::fs::{self, File};
use std::io::{self, Read, Write};

use super::record::{read_pieces, sha256_of};
use super::{
    ArchiveError, Asset, Conduct, FetchError, Job, MAX_TEXT, Places, Progress, Reporter, Sha256,
    Split, Step, download, on_disk,
};

pub(super) fn join(
    conduct: &Conduct,
    job: &Job<'_>,
    split: &Split,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<Sha256, FetchError> {
    let mut piece = places.clone();
    piece.download = places.work.join("piece");
    piece.source = places.work.join("piece.json");
    // `before` is what the earlier parts brought; the list of sums is no part.
    let fetch = |asset: &Asset, before: Option<u64>, reporter: &mut Reporter<'_>| {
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
            kind: job.kind.clone(),
            ..*job
        };
        let mut shown = Reporter::new(cancel, &mut whole, every);
        download::download(conduct, &part, &piece, &mut shown)?;
        File::open(&piece.download).map_err(|source| on_disk(&piece.download, source))
    };
    let expected = if let Some(sums) = &split.sums {
        let mut bytes = Vec::new();
        fetch(sums, None, reporter)?
            .take(MAX_TEXT + 1)
            .read_to_end(&mut bytes)
            .map_err(|source| on_disk(&piece.download, source))?;
        if bytes.len() as u64 != sums.size || sums.size > MAX_TEXT {
            return Err(invalid_sums(job));
        }
        let text = str::from_utf8(&bytes).map_err(|_| invalid_sums(job))?;
        checksum(text, &split.name).map_err(|_| invalid_sums(job))?
    } else {
        None
    };
    let path = &places.download;
    remove(path)?;
    let mut joined = File::create_new(path).map_err(|source| on_disk(path, source))?;
    let mut size = 0_u64;
    for part in &split.parts {
        let mut file = fetch(part, Some(size), reporter)?;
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
    if let Some(expected) = expected
        && found != expected
    {
        return Err(FetchError::WrongSha256 {
            address: split.name.clone(),
            expected,
            found,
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
