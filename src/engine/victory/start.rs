//! What a start of VIctory makes ready under the game's lock, and what it gives the engine.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::program_sha256;
use crate::engine::builds::Installed;
use crate::engine::fetch;
use crate::engine::saves;

/// In the copied program folder, written last: the version and the archive's SHA-256 it holds.
const MARK: &str = ".sixstar-copy";
/// The release's own mods, which no start loads.
const MODS: &str = "mods";
/// NVIDIA's files, in the NVIDIA edition's release alone.
const DLSS: &str = "dlss";

/// A step on the disk that failed, and where.
type Failed = (PathBuf, io::Error);

fn at(path: &Path) -> impl Fn(io::Error) -> Failed + use<> {
    let path = path.to_owned();
    move |source| (path.clone(), source)
}

/// The folders of one edition, whether they are there yet or not.
#[derive(Debug)]
pub(crate) struct Folders {
    pub(crate) program: PathBuf,
    pub(crate) home: PathBuf,
    pub(crate) cache: PathBuf,
    pub(crate) data: PathBuf,
}

impl Folders {
    /// Those of the list's entry `id` in `data_folder`.
    pub(crate) fn of(data_folder: &Path, id: &str) -> Self {
        let edition = data_folder.join("game").join("victory").join(id);
        Self {
            program: edition.join("program"),
            home: edition.join("home"),
            cache: edition.join("cache"),
            data: edition.join("data"),
        }
    }
}

/// The variables that name a folder to the engine.
pub(crate) fn paths(
    folders: &Folders,
    build: &Installed,
    game_exe: &Path,
) -> Vec<(&'static str, PathBuf)> {
    let game = game_exe.parent().unwrap_or(game_exe);
    let mut paths = vec![
        ("BOGDY_HOME", folders.home.clone()),
        ("BOGDY_CACHE_DIR", folders.cache.clone()),
        ("BOGDY_DATA_DIR", folders.data.clone()),
        ("BOGDY_GAME_DIR", game.to_owned()),
        ("BOGDY_FSR_PATH", folders.program.join("fsr")),
        ("BOGDY_XESS_PATH", folders.program.join("xess")),
    ];
    if is_nvidias(build) {
        paths.push(("BOGDY_DLSS_PATH", folders.program.join(DLSS)));
    }
    paths
}

/// The engine's other variables.
pub(crate) fn switches(hdr: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    let hdr = hdr.then_some(("BOGDY_HDR", "1"));
    [("BOGDY_NO_MODS", "1"), ("BOGDY_UPDATE_CHECK", "0")]
        .into_iter()
        .chain(hdr)
}

/// Whether `build` is the edition for NVIDIA's cards.
fn is_nvidias(build: &Installed) -> bool {
    build.root.join(DLSS).is_dir()
}

/// Makes the folders of `build` in `data_folder` ready for its program: the copied program is the
/// installed one. The caller holds the game's lock.
pub(crate) fn prepare(data_folder: &Path, build: &Installed) -> Result<(), Failed> {
    let folders = Folders::of(data_folder, &build.id);
    for folder in [&folders.home, &folders.cache, &folders.data] {
        saves::prepare_folder(data_folder, folder).map_err(at(folder))?;
    }
    place_program(data_folder, build, &folders.program)
}

/// Copies the installed release anew where `program` is not a whole copy of this version whose
/// first program still has the SHA-256 the release names: the engine can write all of it.
fn place_program(data_folder: &Path, build: &Installed, program: &Path) -> Result<(), Failed> {
    let expected =
        program_sha256(&build.root).map_err(|error| at(&build.root)(io::Error::other(error)))?;
    let mark_path = program.join(MARK);
    let mark = format!("{}\n{}\n", build.version, build.sha256);
    let first_program = program.join(&build.executable);
    let is_real = |found: io::Result<fs::Metadata>| found.is_ok_and(|found| found.is_dir());
    if is_real(fs::symlink_metadata(program)) {
        let is_whole = is_file_of(&mark_path, mark.len())
            && fs::read(&mark_path).is_ok_and(|found| found == mark.as_bytes())
            && fs::symlink_metadata(&first_program).is_ok_and(|found| found.is_file())
            && fetch::file_sha256(&first_program).is_ok_and(|found| found == expected);
        if is_whole {
            return Ok(());
        }
        // First, so that a kill during the rest leaves no folder that looks whole.
        remove(&mark_path).map_err(at(&mark_path))?;
    }
    remove(program).map_err(at(program))?;
    saves::prepare_folder(data_folder, program).map_err(at(program))?;
    copy_release(&build.root, program, Some(OsStr::new(MODS)))?;
    fs::write(&mark_path, mark).map_err(at(&mark_path))
}

fn is_file_of(path: &Path, length: usize) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|found| found.is_file() && usize::try_from(found.len()) == Ok(length))
}

/// Removes what lies at `path`; of a link, the link alone.
fn remove(path: &Path) -> io::Result<()> {
    let found = match fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    fetch::retry_in_use(path, || {
        if found.is_dir() {
            fs::remove_dir_all(path)
        } else {
            // Windows removes a link by what it leads to.
            fs::remove_file(path).or_else(|error| fs::remove_dir(path).map_err(|_| error))
        }
    })
}

/// Copies everything in `from` but the entry `left_out` into the folder `into`, never as links: a
/// file the engine changes must not be the installed one. `fs::copy` shares the blocks where the
/// disk can.
fn copy_release(from: &Path, into: &Path, left_out: Option<&OsStr>) -> Result<(), Failed> {
    for entry in fs::read_dir(from).map_err(at(from))? {
        let entry = entry.map_err(at(from))?;
        let name = entry.file_name();
        if left_out.is_some_and(|left_out| name.eq_ignore_ascii_case(left_out)) {
            continue;
        }
        let (source, target) = (entry.path(), into.join(&name));
        let kind = fs::symlink_metadata(&source).map_err(at(&source))?;
        if kind.is_dir() {
            fs::create_dir_all(&target).map_err(at(&target))?;
            copy_release(&source, &target, None)?;
        } else if kind.is_file() {
            fs::copy(&source, &target).map_err(at(&target))?;
        } else {
            return Err(at(&source)(ErrorKind::InvalidData.into()));
        }
    }
    Ok(())
}
