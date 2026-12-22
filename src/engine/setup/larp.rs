//! larp's folder as the game starts it: a folder of links into larp's release, with `SDL3.dll`
//! beside `larp.exe` and without the release's `bin/D3D12`, whose `D3D12Core.dll` can shadow the
//! one of vkd3d-proton under Proton. The release itself stays as it was fetched. A build from its
//! maker's release gets the same folder around the executable its list entry names.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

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
    let exe = folders.join(name).join(BIN).join(EXE);
    if exe.is_file() {
        return Ok(exe);
    }
    let release = release_root(larp)?;
    place(folders, name, &release, &Path::new(BIN).join(EXE), sdl3)
}

/// Makes the folder below `folders` for a build's release, whose `root` holds `executable`, and
/// this `SDL3.dll`, when it is not there yet with this `SDL3.dll`, and gives the executable's path
/// in it.
pub(super) fn prepare_build(
    folders: &Path,
    name: &str,
    root: &Path,
    executable: &Path,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    let exe = folders.join(name).join(executable);
    let beside = exe.with_file_name(SDL3);
    if exe.is_file()
        && fs::read_link(&exe).is_ok_and(|target| target == root.join(executable))
        && fs::read_link(beside).is_ok_and(|target| target == sdl3.join(SDL3))
    {
        return Ok(exe);
    }
    place(folders, name, root, executable, sdl3)
}

/// Makes `folders/name` anew: each folder on the way to the executable holds links to what the
/// release holds there, but for the next folder on the way; beside the executable, `D3D12` is left
/// out and `SDL3.dll` is the one of `sdl3`.
fn place(
    folders: &Path,
    name: &str,
    release: &Path,
    executable: &Path,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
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
    let (mut from, mut into) = (release.to_owned(), work.clone());
    // The list's rules leave nothing but names on the way.
    let on_the_way = executable.parent().into_iter().flat_map(Path::components);
    for part in on_the_way.filter_map(|component| match component {
        Component::Normal(part) => Some(part),
        Component::CurDir | Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
            None
        }
    }) {
        link_all(&from, &into, &[part]).map_err(|source| on_disk(&into, source))?;
        from.push(part);
        into.push(part);
    }
    let left_out = [LEFT_OUT, SDL3].map(OsStr::new);
    link_all(&from, &into, &left_out).map_err(|source| on_disk(&into, source))?;
    let beside = into.join(SDL3);
    symlink(&sdl3, &beside).map_err(|source| on_disk(&beside, source))?;
    let ready = folders.join(name);
    remove(&ready)?;
    fs::rename(&work, &ready).map_err(|source| on_disk(&ready, source))?;
    if let Ok(folder) = fs::File::open(folders) {
        folder
            .sync_all()
            .map_err(|source| on_disk(folders, source))?;
    }
    Ok(ready.join(executable))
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

/// Puts a link in `into` for each entry of `from` but the ones named in `except`.
fn link_all(from: &Path, into: &Path, except: &[&OsStr]) -> io::Result<()> {
    fs::create_dir_all(into)?;
    for entry in fs::read_dir(from)? {
        let name = entry?.file_name();
        if !except.contains(&name.as_os_str()) {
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
