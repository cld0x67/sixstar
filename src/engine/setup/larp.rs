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

use super::{Part, SetupError, on_disk};
use crate::engine::fetch;
use crate::engine::launch::GameLock;
use crate::engine::mods::{
    self, Tools,
    publish::{self, Slot},
};

const BIN: &str = "bin";
const EXE: &str = "larp.exe";
const LEFT_OUT: &str = "D3D12";
pub(super) const SDL3: &str = "SDL3.dll";

/// Makes the folder below `folders` for this larp and this `SDL3.dll`, when it is not there yet,
/// and gives the path of `larp.exe` in it.
pub(super) fn prepare(
    tools: &Tools,
    lock: &GameLock,
    folders: &Path,
    name: &str,
    larp: &Path,
    sdl3: &Path,
) -> Result<PathBuf, SetupError> {
    let release = release_root(larp)?;
    prepare_build(
        tools,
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
/// in it. Every link in it leads to the place of `tools` itself and never through a link at that
/// name, so a start reads what was checked wherever that link leads by then.
pub(super) fn prepare_build(
    tools: &Tools,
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
    mods::recover(tools, lock)?;
    let active = mods::active(tools)?;
    let has_store = active.is_some();
    let any_on = match &active {
        Some(active) => !entries(active)?.is_empty(),
        None => false,
    };
    let layout = ModLayout::for_release(root, parent, active)?;
    let controller = sdl3.join(SDL3);
    if !controller.is_file() {
        return Err(SetupError::Incomplete {
            part: Part::ControllerSupport,
            missing: PathBuf::from(SDL3),
        });
    }
    let ready = folders.join(name);
    let exe = ready.join(executable);
    tools.check()?;
    let mut path = tools.path().to_owned();
    for part in folders.strip_prefix(&path).map_err(|_| mods::Error::Path)? {
        let parent = mods::directory(&path).map_err(|source| on_disk(&path, source))?;
        path.push(part);
        match rustix::fs::mkdirat(&parent, part, rustix::fs::Mode::from_bits_truncate(0o755)) {
            Ok(()) => parent.sync_all().map_err(|source| on_disk(&path, source))?,
            Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(on_disk(&path, error.into())),
        }
    }
    // What a cut-off switch of the folder left lies beside it.
    let slot = named(Slot::open(tools, lock, &ready), folders)?;
    let folder = ready.join(parent);
    if slot.exists() && !is_superseded(&ready, name, executable, tools, root)? {
        let changed = || mods::Error::Prepared(ready.clone());
        if !exe.is_file() {
            return Err(changed().into());
        }
        let old = fs::read_link(exe.with_file_name(SDL3)).map_err(|_| changed())?;
        if old.file_name() != Some(OsStr::new(SDL3)) || !old.is_absolute() {
            return Err(changed().into());
        }
        let view = folder.join("mods");
        let release = root.join(parent).join("mods");
        let current = mods::active_path(tools);
        if !has_store {
            let left = named(Slot::open(tools, lock, &view), &ready)?;
            unlink_store(&view, &current, tools, &left)?;
        }
        let target = named(Slot::open(tools, lock, &view), &ready)?;
        let beside = match owner(&view, &release, Some(&current)) {
            // The links to a deleted store shared this folder with a file of the person's.
            Err(SetupError::Mods(mods::Error::Stray(_))) if !has_store => Owner::Person,
            owner => owner?,
        };
        // The loader checks the root before the directory beside the executable.
        let at_root = ready.join("mods");
        let above = if ready == folder {
            Owner::Launcher
        } else {
            owner(&at_root, &root.join("mods"), None)?
        };
        if above == Owner::Launcher
            && ready != folder
            && !ModLayout::as_released(root)?.matches(&at_root)?
        {
            return Err(changed().into());
        }
        if any_on {
            for (owner, folder) in [(above, &at_root), (beside, &view)] {
                if owner == Owner::Person {
                    return Err(mods::Error::OwnFolder(folder.clone()).into());
                }
            }
        }
        if old == controller {
            if beside == Owner::Launcher {
                layout.refresh(&view, &release, &current, &target)?;
            }
            slot.check()?;
            return Ok(exe);
        }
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
    Ok(exe)
}

/// A record of a cut-off switch that no longer fits what lies in the folder names the folder whose
/// removal ends it.
fn named<'a>(slot: Result<Slot<'a>, mods::Error>, folder: &Path) -> Result<Slot<'a>, mods::Error> {
    slot.map_err(|error| match error {
        mods::Error::Changed => mods::Error::Prepared(folder.to_owned()),
        error => error,
    })
}

/// The links are absolute, so a data folder or a `tools` folder moved by hand leaves each of them
/// on its old place. A build installed again under its version `name` lies in the other of the two
/// folders of that version, and its maker can have packed it anew. Any other target is none this
/// launcher made.
fn is_superseded(
    ready: &Path,
    name: &str,
    executable: &Path,
    tools: &Tools,
    root: &Path,
) -> Result<bool, SetupError> {
    let changed = || mods::Error::Prepared(ready.to_owned());
    let original = root.join(executable);
    let target = fs::read_link(ready.join(executable)).map_err(|_| changed())?;
    if target == original {
        return Ok(false);
    }
    let Ok(inside) = original.strip_prefix(tools.path()) else {
        return Err(changed().into());
    };
    let program = inside.components().next();
    let versions = [false, true].map(|alternate| fetch::build_slot(name, alternate));
    let parts: Vec<Component<'_>> = target.components().collect();
    let installed_again = || {
        target.ends_with(executable)
            && parts.windows(2).any(|pair| {
                let [folder, version] = pair else {
                    return false;
                };
                let version = version.as_os_str();
                Some(*folder) == program && versions.iter().any(|v| version.eq_ignore_ascii_case(v))
            })
    };
    if target.is_absolute() && (target.ends_with(inside) || installed_again()) {
        Ok(true)
    } else {
        Err(changed().into())
    }
}

/// Whose a `mods` in the prepared folder is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Not there, or nothing but links this launcher made.
    Launcher,
    /// Made by hand, the way to use a mod before there was a page for them.
    Person,
}

/// A file among the links is refused by its name: the game would load it with them.
fn owner(view: &Path, release: &Path, current: Option<&Path>) -> Result<Owner, SetupError> {
    let meta = match fs::symlink_metadata(view) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Owner::Launcher),
        meta => meta.map_err(|source| on_disk(view, source))?,
    };
    if meta.is_symlink() {
        let target = fs::read_link(view).map_err(|source| on_disk(view, source))?;
        return Ok(if target == release || Some(target.as_path()) == current {
            Owner::Launcher
        } else {
            Owner::Person
        });
    }
    if !meta.is_dir() {
        return Ok(Owner::Person);
    }
    let mut any_link = false;
    let mut other = None;
    for entry in entries(view)? {
        let from = [Some(release), current].into_iter().flatten();
        if leads_into(&entry, from) {
            any_link = true;
        } else {
            other = Some(entry.path());
        }
    }
    match other {
        Some(path) if any_link => Err(mods::Error::Stray(path).into()),
        Some(_) => Ok(Owner::Person),
        None => Ok(Owner::Launcher),
    }
}

/// Whether the entry is a link to the file of its own name in one of `folders`.
fn leads_into<'a>(entry: &fs::DirEntry, folders: impl IntoIterator<Item = &'a Path>) -> bool {
    fs::read_link(entry.path()).is_ok_and(|target| {
        folders
            .into_iter()
            .any(|folder| target == folder.join(entry.file_name()))
    })
}

/// Takes away this launcher's own links to a store the person deleted, and nothing else.
fn unlink_store(
    view: &Path,
    current: &Path,
    tools: &Tools,
    slot: &Slot<'_>,
) -> Result<(), SetupError> {
    let meta = match fs::symlink_metadata(view) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        meta => meta.map_err(|source| on_disk(view, source))?,
    };
    let left: Vec<PathBuf> = if meta.is_symlink() {
        let target = fs::read_link(view).map_err(|source| on_disk(view, source))?;
        (target == current)
            .then(|| view.to_owned())
            .into_iter()
            .collect()
    } else if meta.is_dir() {
        entries(view)?
            .into_iter()
            .filter(|entry| leads_into(entry, [current]))
            .map(|entry| entry.path())
            .collect()
    } else {
        Vec::new()
    };
    if left.is_empty() {
        return Ok(());
    }
    if !mods::gone(tools)? {
        return Err(mods::Error::Store.into());
    }
    slot.check()?;
    for link in &left {
        fs::remove_file(link).map_err(|source| on_disk(link, source))?;
    }
    Ok(())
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
        Ok(match self {
            // An empty folder holds nothing the game could load.
            Self::Empty => found.is_empty(),
            Self::Link(_) => false,
            Self::Together(expected) => expected == &found,
        })
    }

    /// Switches in the links this layout asks for. `view` holds none but this launcher's own.
    fn refresh(
        &self,
        view: &Path,
        release: &Path,
        current: &Path,
        slot: &Slot<'_>,
    ) -> Result<(), SetupError> {
        if self.matches(view)? {
            slot.check()?;
            return Ok(());
        }
        let parent = view.parent().ok_or(mods::Error::Path)?;
        let (next, expected) = match self {
            // The links to a deleted store are gone by now, so these lead to a release that no
            // longer brings what they name.
            Self::Empty => return Err(mods::Error::Prepared(view.to_owned()).into()),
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
            if fs::symlink_metadata(&old)
                .map_err(|e| on_disk(&old, e))?
                .is_symlink()
            {
                fs::remove_file(&old).map_err(|e| on_disk(&old, e))?;
            } else {
                // Link by link: a file can have been dropped there until the switch.
                for entry in entries(&old)? {
                    if leads_into(&entry, [release, current]) {
                        let link = entry.path();
                        fs::remove_file(&link).map_err(|e| on_disk(&link, e))?;
                    }
                }
                remove_empty(&old)?;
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
        retire(&old, executable)?;
    }
    Ok(())
}

/// Deletes a superseded folder when it holds nothing but the links this launcher put there; a
/// file, a folder or a link of the person's keeps all of it.
fn retire(old: &Path, executable: &Path) -> Result<(), SetupError> {
    let parent = executable.parent().ok_or(mods::Error::Path)?;
    // The release it was made of can lie below a data folder of before a move.
    let Ok(started) = fs::read_link(old.join(executable)) else {
        return Ok(());
    };
    let Some(release) = started.ancestors().nth(executable.components().count()) else {
        return Ok(());
    };
    let own_mods = parent.join("mods");
    let is_own = |link: &Path| {
        let (Ok(target), Ok(inside)) = (fs::read_link(link), link.strip_prefix(old)) else {
            return false;
        };
        target == release.join(inside)
            || inside == parent.join(SDL3)
            || inside
                .strip_prefix(&own_mods)
                .is_ok_and(|name| target.ends_with(Path::new(mods::VIEW).join(name)))
    };
    let mut directories = Vec::new();
    let mut links = Vec::new();
    let beside = old.join(parent);
    let mut pending = vec![old.to_owned()];
    while let Some(folder) = pending.pop() {
        mods::directory(&folder).map_err(|e| on_disk(&folder, e))?;
        for entry in entries(&folder)? {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| on_disk(&path, e))?;
            if kind.is_symlink() && is_own(&path) {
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
        remove_empty(dir)?;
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

/// Removes a folder, unless something lies in it.
fn remove_empty(folder: &Path) -> Result<(), SetupError> {
    match fs::remove_dir(folder) {
        Err(source) if source.kind() != io::ErrorKind::DirectoryNotEmpty => {
            Err(on_disk(folder, source))
        }
        Ok(()) | Err(_) => Ok(()),
    }
}
