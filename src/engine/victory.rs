//! VIctory, an engine of its own beside larp: it makes the game's Windows program out of the
//! person's copy, in a folder beside its own first program, and starts that.
//!
//! Its release says its first program's SHA-256, which an install and each start hold that program
//! to. Everything else of it lies below `game/victory/<the entry's id>/`:
//!
//! - `program/` a copy of the installed release without its mods, which the engine writes into.
//! - `home/`, `cache/` and `data/` what it keeps.

#[cfg(any(target_os = "linux", windows))]
mod start;

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use serde::Deserialize;

use super::fetch::{self, ArchiveError, FetchError, Sha256};
use super::list::Build;
#[cfg(any(target_os = "linux", windows))]
pub(crate) use start::{Folders, paths, prepare, switches};

/// The file of a release that says which program its maker built.
const BUILD_INFO: &str = "build-info.json";
/// Far above the 285 bytes of v3.4.1's.
const MAX_INFO: u64 = 64 << 10;

/// Holds an unpacked release to the SHA-256 it names for its own program.
pub(crate) fn check_release(root: &Path, build: &Build, version: &str) -> Result<(), FetchError> {
    let expected = program_sha256(root).map_err(|reason| FetchError::Archive {
        name: build.id.clone(),
        version: version.to_owned(),
        reason,
    })?;
    let path = root.join(&build.executable);
    match fetch::file_sha256(&path) {
        Ok(found) if found == expected => Ok(()),
        Ok(found) => Err(FetchError::WrongSha256 {
            address: build.executable.clone(),
            expected,
            found,
        }),
        Err(source) => Err(FetchError::File { path, source }),
    }
}

/// Whether a person's start may run `files`. VIctory may not until a start leads its saves into the
/// save set and waits for the game itself, which outlives the program that is started.
///
/// # Errors
///
/// The sentence that says so.
#[cfg(any(target_os = "linux", windows))]
pub fn playable(files: &super::setup::Files) -> Result<(), &'static str> {
    if files
        .build
        .iter()
        .any(super::builds::Installed::is_victorys)
    {
        // PLACEHOLDER(copy)
        return Err("VIctory can't be played yet. Choose another build.");
    }
    Ok(())
}

/// The SHA-256 that the release in `root` names for its first program.
fn program_sha256(root: &Path) -> Result<Sha256, ArchiveError> {
    #[derive(Deserialize)]
    struct Info {
        sha256: Sha256,
    }
    let file = File::open(root.join(BUILD_INFO)).map_err(|error| match error.kind() {
        ErrorKind::NotFound => ArchiveError::NoMember {
            member: BUILD_INFO.to_owned(),
        },
        _ => ArchiveError::Unreadable {
            detail: format!("{BUILD_INFO}: {error}"),
        },
    })?;
    serde_json::from_reader(file.take(MAX_INFO))
        .map(|info: Info| info.sha256)
        .map_err(|error| ArchiveError::NoMember {
            member: format!("{BUILD_INFO}: {error}"),
        })
}
