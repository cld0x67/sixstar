//! larp's folder as the game starts it: a folder of links into larp's release, with `SDL3.dll`
//! beside `larp.exe` and without the release's `bin/D3D12`, whose `D3D12Core.dll` can shadow the
//! one of vkd3d-proton under Proton. The release itself stays as it was fetched.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{Part, SetupError, on_disk};

const BIN: &str = "bin";
const EXE: &str = "larp.exe";
const LEFT_OUT: &str = "D3D12";
pub(super) const SDL3: &str = "SDL3.dll";

/// Makes the folder below `folders` for this larp and this `SDL3.dll`, when it is not there yet,
/// and gives the path of `larp.exe` in it.
pub(super) fn prepare(
    folders: &Path,
    name: &str,
    larp: &Path,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    let ready = folders.join(name);
    let exe = ready.join(BIN).join(EXE);
    if exe.is_file() {
        return Ok(exe);
    }
    let release = release_root(larp)?;
    let sdl3 = sdl3.join(SDL3);
    if !sdl3.is_file() {
        return Err(SetupError::Incomplete {
            part: Part::ControllerSupport,
            missing: PathBuf::from(SDL3),
        });
    }
    fs::create_dir_all(folders).map_err(|source| on_disk(folders, source))?;
    let work = folders.join(format!(".{name}.work"));
    remove(&work)?;
    link_all(&release, &work, BIN).map_err(|source| on_disk(&work, source))?;
    let bin = work.join(BIN);
    link_all(&release.join(BIN), &bin, LEFT_OUT).map_err(|source| on_disk(&bin, source))?;
    let beside = bin.join(SDL3);
    remove_file(&beside)?;
    symlink(&sdl3, &beside).map_err(|source| on_disk(&beside, source))?;
    remove(&ready)?;
    fs::rename(&work, &ready).map_err(|source| on_disk(&ready, source))?;
    if let Ok(folder) = fs::File::open(folders) {
        folder
            .sync_all()
            .map_err(|source| on_disk(folders, source))?;
    }
    Ok(exe)
}

/// The folder of the release that holds `bin/larp.exe`: the files themselves, or the one folder
/// in them.
fn release_root(files: &Path) -> Result<PathBuf, SetupError> {
    let inside = |folder: &Path| folder.join(BIN).join(EXE).is_file();
    if inside(files) {
        return Ok(files.to_owned());
    }
    let mut found = fs::read_dir(files)
        .map_err(|source| on_disk(files, source))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| inside(path));
    match (found.next(), found.next()) {
        (Some(root), None) => Ok(root),
        _ => Err(SetupError::Incomplete {
            part: Part::Larp,
            missing: Path::new(BIN).join(EXE),
        }),
    }
}

/// Puts a link in `into` for each entry of `from` but one.
fn link_all(from: &Path, into: &Path, except: &str) -> io::Result<()> {
    fs::create_dir_all(into)?;
    for entry in fs::read_dir(from)? {
        let name = entry?.file_name();
        if name != except {
            symlink(from.join(&name), into.join(&name))?;
        }
    }
    Ok(())
}

fn remove(folder: &Path) -> Result<(), SetupError> {
    match fs::remove_dir_all(folder) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => Err(on_disk(folder, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result<(), SetupError> {
    match fs::remove_file(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}
