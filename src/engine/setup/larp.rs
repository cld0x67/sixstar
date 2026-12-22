//! larp's folder as the game starts it: a folder of links into larp's release, with `SDL3.dll`
//! beside `larp.exe` and without the release's `bin/D3D12`, whose `D3D12Core.dll` can shadow the
//! one of vkd3d-proton under Proton. The release itself stays as it was fetched. A build from its
//! maker's release gets the same folder around the executable its list entry names.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use super::{Part, SetupError, TOOLS, on_disk};
use crate::engine::launch::GameLock;
use crate::engine::mods::{
    self,
    publish::{self, Slot},
};

const BIN: &str = "bin";
const EXE: &str = "larp.exe";
const LEFT_OUT: &str = "D3D12";
pub(super) const SDL3: &str = "SDL3.dll";

/// Makes the folder below `folders` for this larp and this `SDL3.dll`, when it is not there yet,
/// and gives the path of `larp.exe` in it.
pub(super) fn prepare(
    data: &Path,
    lock: &GameLock,
    folders: &Path,
    name: &str,
    larp: &Path,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    let release = release_root(larp)?;
    prepare_build(
        data,
        lock,
        folders,
        name,
        &release,
        &Path::new(BIN).join(EXE),
        sdl3,
    )
}

/// Makes the folder below `folders` for a build's release, whose `root` holds `executable`, and
/// this `SDL3.dll`, when it is not there yet with this `SDL3.dll`, and gives the executable's path
/// in it.
pub(super) fn prepare_build(
    data: &Path,
    lock: &GameLock,
    folders: &Path,
    name: &str,
    root: &Path,
    executable: &Path,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    if !executable
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(mods::Error::Path.into());
    }
    let parent = executable.parent().ok_or(mods::Error::Path)?;
    let tools = data.join(TOOLS);
    let inside = folders
        .strip_prefix(&tools)
        .map_err(|_| mods::Error::Path)?;
    let started = folders.join(name).join(executable);
    let active = if tools.is_symlink() && !has_store(&tools)? {
        None
    } else {
        mods::recover(data, lock)?;
        mods::active(data)?
    };
    let layout = ModLayout::for_release(root, parent, active)?;
    let controller = sdl3.join(SDL3);
    if !controller.is_file() {
        return Err(SetupError::Incomplete {
            part: Part::ControllerSupport,
            missing: PathBuf::from(SDL3),
        });
    }
    let tools = real_tools(data)?;
    let folders = &tools.join(inside);
    let ready = folders.join(name);
    let exe = ready.join(executable);
    let mut path = if tools.is_dir() { &tools } else { data }.to_owned();
    for part in folders.strip_prefix(&path).map_err(|_| mods::Error::Path)? {
        let parent = mods::directory(&path).map_err(|source| on_disk(&path, source))?;
        path.push(part);
        match rustix::fs::mkdirat(&parent, part, rustix::fs::Mode::from_bits_truncate(0o755)) {
            Ok(()) => parent.sync_all().map_err(|source| on_disk(&path, source))?,
            Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(on_disk(&path, error.into())),
        }
    }
    let slot = Slot::open(data, lock, &ready)?;
    let folder = ready.join(parent);
    if slot.exists() {
        mods::directory(&folder).map_err(|source| on_disk(&folder, source))?;
    }
    if slot.exists() && !is_from_before_a_move(&exe, data, &root.join(executable))? {
        if !exe.is_file() {
            return Err(mods::Error::Store.into());
        }
        // The loader checks the root before the directory beside the executable.
        if ready != folder && !ModLayout::as_released(root)?.matches(&ready.join("mods"))? {
            return Err(mods::Error::Store.into());
        }
        let beside = exe.with_file_name(SDL3);
        let old = fs::read_link(&beside).map_err(|source| on_disk(&beside, source))?;
        if old.file_name() != Some(OsStr::new(SDL3)) || !old.is_absolute() {
            return Err(mods::Error::Store.into());
        }
        let view = folder.join("mods");
        let target = Slot::open(data, lock, &view)?;
        let release = root.join(parent).join("mods");
        if old == controller {
            layout.refresh(&view, &release, data, &target)?;
            slot.check()?;
            return Ok(started);
        }
        ModLayout::check_previous(&view, &release, data)?;
        target.check()?;
    }
    place(
        &ready,
        folders,
        &slot,
        root,
        executable,
        &controller,
        &layout,
    )?;
    Ok(started)
}

/// A person can keep the downloads on another drive through a link. Mods refuse such a folder,
/// and a start without any has no reason to.
pub(super) fn real_tools(data: &Path) -> Result<PathBuf, SetupError> {
    let tools = data.join(TOOLS);
    match fs::canonicalize(&tools) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(tools),
        real => real.map_err(|source| on_disk(&tools, source)),
    }
}

fn has_store(tools: &Path) -> Result<bool, SetupError> {
    let store = tools.join(".mods");
    match fs::symlink_metadata(&store) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(on_disk(&store, source)),
    }
}

/// The links are absolute, so a data folder moved by hand leaves each of them on its old place.
/// A target that is not the same file below another data folder is none this launcher made.
fn is_from_before_a_move(exe: &Path, data: &Path, original: &Path) -> Result<bool, SetupError> {
    let target = fs::read_link(exe).map_err(|source| on_disk(exe, source))?;
    if target == original {
        return Ok(false);
    }
    match original.strip_prefix(data) {
        Ok(inside) if target.is_absolute() && target.ends_with(inside) => Ok(true),
        Ok(_) | Err(_) => Err(mods::Error::Store.into()),
    }
}

/// A release may itself supply mods. Merge links in the prepared folder only, never in
/// the release or the shared view. A name in the release root wins even over a nested exe.
enum ModLayout {
    Empty,
    Link(PathBuf),
    Together(BTreeMap<OsString, PathBuf>),
}

impl ModLayout {
    /// What a start without any enabled mod gets: the release's own entry, whatever it is.
    fn as_released(folder: &Path) -> Result<Self, SetupError> {
        let own = folder.join("mods");
        match fs::symlink_metadata(&own) {
            Ok(_) => Ok(Self::Link(own)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::Empty),
            Err(source) => Err(on_disk(&own, source)),
        }
    }

    fn for_release(
        root: &Path,
        parent: &Path,
        active: Option<PathBuf>,
    ) -> Result<Self, SetupError> {
        use crate::engine::mods;

        let bin = root.join(parent);
        let Some(active) = active else {
            return Self::as_released(&bin);
        };
        let enabled = entries(&active)?;
        let mut beside = false;
        let mut reserved = HashSet::new();
        let mut links = BTreeMap::new();
        for folder in std::iter::once(root).chain((root != bin).then_some(bin.as_path())) {
            mods::directory(folder).map_err(|source| on_disk(folder, source))?;
            for entry in entries(folder)? {
                let name = entry.file_name();
                if !name.eq_ignore_ascii_case("mods") {
                    continue;
                }
                let path = entry.path();
                let kind = entry.file_type().map_err(|source| on_disk(&path, source))?;
                if name != "mods" || !kind.is_dir() {
                    // Turning the last mod off has to clear this conflict.
                    if enabled.is_empty() {
                        return Self::as_released(&bin);
                    }
                    let name = name.to_string_lossy().into_owned();
                    return Err(mods::Error::BuildConflict(name).into());
                }
                beside |= folder == bin;
                for file in entries(&path)? {
                    let name = file.file_name();
                    reserved.insert(mods::folded(&name.to_string_lossy()));
                    if folder == bin {
                        links.insert(name, file.path());
                    }
                }
            }
        }
        for entry in enabled {
            let name = entry.file_name();
            if reserved.contains(&mods::folded(&name.to_string_lossy())) {
                return Err(mods::Error::BuildConflict(name.to_string_lossy().into_owned()).into());
            }
            links.insert(name, entry.path());
        }
        Ok(if beside {
            Self::Together(links)
        } else {
            Self::Link(active)
        })
    }

    fn matches(&self, folder: &Path) -> Result<bool, SetupError> {
        let meta = match fs::symlink_metadata(folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(matches!(self, Self::Empty));
            }
            other => other.map_err(|source| on_disk(folder, source))?,
        };
        if meta.is_symlink() {
            let target = fs::read_link(folder).map_err(|source| on_disk(folder, source))?;
            return Ok(matches!(self, Self::Link(path) if path == &target));
        }
        let mut found = BTreeMap::new();
        for entry in entries(folder)? {
            let path = entry.path();
            let target = fs::read_link(&path).map_err(|source| on_disk(&path, source))?;
            found.insert(entry.file_name(), target);
        }
        Ok(matches!(self, Self::Together(expected) if expected == &found))
    }

    fn check_previous(view: &Path, release: &Path, data: &Path) -> Result<(), SetupError> {
        let current = mods::active_path(data);
        match fs::symlink_metadata(view) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(on_disk(view, source)),
            Ok(meta) if meta.is_symlink() => {
                let target = fs::read_link(view).map_err(|source| on_disk(view, source))?;
                if target != current && target != release {
                    return Err(mods::Error::Store.into());
                }
            }
            Ok(_) => {
                mods::directory(view).map_err(|source| on_disk(view, source))?;
                for entry in entries(view)? {
                    let path = entry.path();
                    let target = fs::read_link(&path).map_err(|source| on_disk(&path, source))?;
                    if target != current.join(entry.file_name())
                        && target != release.join(entry.file_name())
                    {
                        return Err(mods::Error::Store.into());
                    }
                }
            }
        }
        Ok(())
    }

    fn refresh(
        &self,
        view: &Path,
        release: &Path,
        data: &Path,
        slot: &Slot<'_>,
    ) -> Result<(), SetupError> {
        if self.matches(view)? {
            slot.check()?;
            return Ok(());
        }
        Self::check_previous(view, release, data)?;
        let parent = view.parent().ok_or(mods::Error::Path)?;
        let (next, expected) = match self {
            // Even after the last removal the store publishes an empty active directory.
            // Losing that whole directory is not a request to remove a prepared view.
            Self::Empty => return Err(mods::Error::Store.into()),
            Self::Link(target) => {
                let next = tempfile::Builder::new()
                    .prefix(".view-")
                    .make_in(parent, |path| symlink(target, path))
                    .map_err(|source| on_disk(view, source))?
                    .keep()
                    .map_err(|error| on_disk(view, error.error))?
                    .1;
                let id = publish::path_identity(&next)?;
                (next, id)
            }
            Self::Together(links) => {
                let dir = tempfile::TempDir::with_prefix_in(".view-", parent)
                    .map_err(|source| on_disk(parent, source))?;
                Self::populate(dir.path(), links).map_err(|source| on_disk(view, source))?;
                let folder = mods::directory(dir.path()).map_err(|source| on_disk(view, source))?;
                let id = publish::identity(&folder).map_err(|source| on_disk(view, source))?;
                (dir.keep(), id)
            }
        };
        if !self.matches(&next)? {
            return Err(mods::Error::Changed.into());
        }
        let old = slot.switch(&next, expected)?;
        if publish::path_identity(view)? != expected {
            return Err(mods::Error::Changed.into());
        }
        if let Some(old) = old {
            Self::check_previous(&old, release, data)?;
            if fs::symlink_metadata(&old)
                .map_err(|e| on_disk(&old, e))?
                .is_symlink()
            {
                fs::remove_file(&old).map_err(|e| on_disk(&old, e))?;
            } else {
                remove(&old)?;
            }
        }
        if !self.matches(view)? {
            return Err(mods::Error::Changed.into());
        }
        Ok(())
    }

    fn populate(folder: &Path, links: &BTreeMap<OsString, PathBuf>) -> io::Result<()> {
        let dir = mods::directory(folder)?;
        for (name, target) in links {
            rustix::fs::symlinkat(target, &dir, name)?;
        }
        dir.sync_all()
    }

    fn place(&self, folder: &Path) -> io::Result<()> {
        match self {
            Self::Empty => Ok(()),
            Self::Link(target) => symlink(target, folder),
            Self::Together(links) => {
                fs::DirBuilder::new().create(folder)?;
                Self::populate(folder, links)
            }
        }
    }
}

fn entries(folder: &Path) -> Result<Vec<fs::DirEntry>, SetupError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder).map_err(|source| on_disk(folder, source))? {
        if entries.len() == 65_536 {
            return Err(crate::engine::mods::Error::Limit.into());
        }
        entries.push(entry.map_err(|source| on_disk(folder, source))?);
    }
    Ok(entries)
}

fn place(
    ready: &Path,
    folders: &Path,
    slot: &Slot<'_>,
    release: &Path,
    executable: &Path,
    sdl3: &Path,
    mods: &ModLayout,
) -> Result<(), SetupError> {
    slot.check()?;
    let work = tempfile::TempDir::with_prefix_in(".layout-", folders)
        .map_err(|source| on_disk(folders, source))?
        .keep();
    let stage = mods::directory(&work).map_err(|source| on_disk(&work, source))?;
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
    let left_out = [LEFT_OUT, SDL3, "mods"].map(OsStr::new);
    link_all(&from, &into, &left_out).map_err(|source| on_disk(&into, source))?;
    mods.place(&into.join("mods"))
        .map_err(|source| on_disk(&into, source))?;
    let beside = into.join(SDL3);
    symlink(sdl3, &beside).map_err(|source| on_disk(&beside, source))?;
    for folder in into.ancestors().take_while(|p| p.starts_with(&work)) {
        mods::directory(folder)
            .and_then(|dir| dir.sync_all())
            .map_err(|source| on_disk(folder, source))?;
    }
    mods::same_origin(&work, &stage)?;
    let staged = publish::identity(&stage).map_err(|source| on_disk(&work, source))?;
    let old = slot.switch(&work, staged)?;
    mods::same_origin(ready, &stage)?;
    if let Some(old) = old {
        // A prepared folder can contain a person's own files. A release change must not
        // turn an extra file into permission to delete it with the superseded links.
        retire(&old, executable.parent().ok_or(mods::Error::Path)?)?;
    }
    Ok(())
}

fn retire(old: &Path, parent: &Path) -> Result<(), SetupError> {
    let mut directories = Vec::new();
    let mut links = Vec::new();
    let beside = old.join(parent);
    let mut pending = vec![old.to_owned()];
    while let Some(folder) = pending.pop() {
        mods::directory(&folder).map_err(|e| on_disk(&folder, e))?;
        for entry in entries(&folder)? {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| on_disk(&path, e))?;
            if kind.is_symlink() {
                links.push(path);
            } else if kind.is_dir() && (beside.starts_with(&path) || path == beside.join("mods")) {
                pending.push(path);
            } else {
                return Ok(());
            }
        }
        directories.push(folder);
    }
    for link in links {
        fs::remove_file(&link).map_err(|e| on_disk(&link, e))?;
    }
    for dir in directories.iter().rev() {
        fs::remove_dir(dir).map_err(|e| on_disk(dir, e))?;
    }
    Ok(())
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
