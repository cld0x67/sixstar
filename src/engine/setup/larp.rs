//! larp's folder as the game starts it: a folder of links into larp's release, with `SDL3.dll`
//! beside `larp.exe` and without the release's `bin/D3D12`, whose `D3D12Core.dll` can shadow the
//! one of vkd3d-proton under Proton. The release itself stays as it was fetched. A build from its
//! maker's release gets the same folder around the executable its list entry names.

use std::collections::{BTreeMap, BTreeSet, HashSet};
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
#[cfg(test)]
pub(super) static LATE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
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
    if !has_store && mods::game_record_present(tools) {
        return Err(mods::Error::Store.into());
    }
    let any_on = match &active {
        Some(active) => !entries(active)?.is_empty(),
        None => false,
    };
    let game_mods = tools.data().join("game").join("mods");
    let layout = ModLayout::for_release(root, parent, active, &game_mods);
    // [`owner`] takes a file that a person put into the release itself for one of the release.
    let look = || -> Result<(), SetupError> {
        if any_on
            && let Some(file) =
                fetch::added(root, mod_folders(parent)).map_err(|source| on_disk(root, source))?
        {
            return Err(mods::Error::Stray(file).into());
        }
        Ok(())
    };
    look()?;
    let layout = layout?;
    #[cfg(test)]
    {
        let late = LATE.lock().unwrap().take();
        if let Some(late) = late {
            fs::write(late, b"late").unwrap();
        }
    }
    mods::sync_game(tools, root, executable, any_on)?;
    // Again after the links were chosen, so that none of them leads to a file the first look missed.
    look()?;
    let top_layout = if any_on {
        ModLayout::Empty
    } else {
        ModLayout::as_released(root)?
    };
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
    let current = mods::active_path(tools);
    let view = folder.join("mods");
    let mut superseded = slot.exists() && is_superseded(&ready, name, executable, tools, root)?;
    let others =
        || Prepared::read(&ready, executable).map(|found| found.filter(|found| found.has_others));
    if slot.exists() && others()?.is_some() {
        // What a cut-off switch of the mods left is none of the person's.
        for place in mod_folders(parent) {
            named(Slot::open(tools, lock, &ready.join(place)), &ready)?;
        }
        if let Some(old) = others()? {
            // Another folder in this one's place would take the person's files along.
            slot.check()?;
            relink(
                &ready,
                &old,
                root,
                executable,
                &controller,
                &current,
                &game_mods,
            )?;
            superseded = false;
        }
    }
    if slot.exists() && !superseded {
        let changed = || mods::Error::Prepared(ready.clone());
        if !exe.is_file() {
            return Err(changed().into());
        }
        let old = fs::read_link(exe.with_file_name(SDL3)).map_err(|_| changed())?;
        if old.file_name() != Some(OsStr::new(SDL3)) || !old.is_absolute() {
            return Err(changed().into());
        }
        let release = root.join(parent).join("mods");
        if !has_store {
            let left = named(Slot::open(tools, lock, &view), &ready)?;
            unlink_store(&view, &current, tools, &left)?;
        }
        let target = named(Slot::open(tools, lock, &view), &ready)?;
        let beside = judged(&view, &release, Some(&current), any_on, &target, &game_mods)?;
        // The loader checks the root before the directory beside the executable.
        let (at_root, released) = (ready.join("mods"), root.join("mods"));
        let top = named(Slot::open(tools, lock, &at_root), &ready)?;
        let above = if ready == folder {
            Owner::Launcher
        } else {
            judged(&at_root, &released, None, any_on, &top, &game_mods)?
        };
        if any_on {
            for (owner, folder) in [(above, &at_root), (beside, &view)] {
                if owner == Owner::Person {
                    return Err(mods::Error::OwnFolder(folder.clone()).into());
                }
            }
        }
        if old == controller {
            if above == Owner::Launcher && ready != folder {
                top_layout.refresh(&at_root, &released, &current, &top, &game_mods)?;
            }
            if beside == Owner::Launcher {
                layout.refresh(&view, &release, &current, &target, &game_mods)?;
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
        &game_mods,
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
/// folders of that version, and its maker can have packed it anew; the same folder can also hold
/// another file of that version, whose entries differ from the ones the links name. Any other
/// target is none this launcher made.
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
        return Ok(!links_fit(ready, root, executable)?);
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

/// Whether the links in `ready` lead to the entries `root` holds now: the links [`lay`] makes
/// for this release, without `mods`, `SDL3.dll` and the left-out `D3D12`. A release packed anew
/// under the same version can add or drop entries while the paths into the version stay the same.
fn links_fit(ready: &Path, root: &Path, executable: &Path) -> Result<bool, SetupError> {
    let expected = release_links(root, executable)?;
    let parent = executable.parent().unwrap_or_else(|| Path::new(""));
    let mut found = BTreeSet::new();
    let (mut folder, mut relative) = (ready.to_owned(), PathBuf::new());
    for (index, part) in parent.components().enumerate() {
        let Component::Normal(part) = part else {
            return Ok(false);
        };
        let mut except: Vec<&OsStr> = vec![part];
        if index == 0 {
            except.push(OsStr::new("mods"));
        }
        let Some(names) = listed_links(&folder, &relative, &except)? else {
            return Ok(false);
        };
        found.extend(names);
        folder.push(part);
        relative.push(part);
    }
    let except = [LEFT_OUT, SDL3, "mods"].map(OsStr::new);
    let Some(names) = listed_links(&folder, &relative, &except)? else {
        return Ok(false);
    };
    found.extend(names);
    Ok(found == expected)
}

/// The entries of `release` that [`lay`] links into a start folder for `executable`, as paths
/// below the folder.
fn release_links(release: &Path, executable: &Path) -> Result<BTreeSet<PathBuf>, SetupError> {
    let parent = executable.parent().unwrap_or_else(|| Path::new(""));
    let mut names = BTreeSet::new();
    let (mut from, mut into) = (release.to_owned(), PathBuf::new());
    for (index, part) in parent.components().enumerate() {
        let Component::Normal(part) = part else {
            return Err(mods::Error::Path.into());
        };
        let mut except: Vec<&OsStr> = vec![part];
        if index == 0 {
            except.push(OsStr::new("mods"));
        }
        entry_names(&from, &into, &except, &mut names)?;
        from.push(part);
        into.push(part);
    }
    let except = [LEFT_OUT, SDL3, "mods"].map(OsStr::new);
    entry_names(&from, &into, &except, &mut names)?;
    Ok(names)
}

/// Adds the names in `folder` but the ones `except` holds, below `relative`, to `names`.
fn entry_names(
    folder: &Path,
    relative: &Path,
    except: &[&OsStr],
    names: &mut BTreeSet<PathBuf>,
) -> Result<(), SetupError> {
    let entries = fs::read_dir(folder).map_err(|source| on_disk(folder, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| on_disk(folder, source))?;
        let name = entry.file_name();
        if !except.contains(&name.as_os_str()) {
            names.insert(relative.join(name));
        }
    }
    Ok(())
}

/// The links in the real folder `folder` that are none of `except`, as paths below it. `None`
/// when the folder is missing or is not a real folder.
fn listed_links(
    folder: &Path,
    relative: &Path,
    except: &[&OsStr],
) -> Result<Option<BTreeSet<PathBuf>>, SetupError> {
    match fs::symlink_metadata(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(on_disk(folder, source)),
        Ok(meta) if !meta.is_dir() => return Ok(None),
        Ok(_) => {}
    }
    let entries = fs::read_dir(folder).map_err(|source| on_disk(folder, source))?;
    let mut names = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|source| on_disk(folder, source))?;
        let name = entry.file_name();
        if except.contains(&name.as_os_str()) {
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|source| on_disk(&entry.path(), source))?;
        if kind.is_symlink() {
            names.insert(relative.join(name));
        }
    }
    Ok(Some(names))
}

/// Whose a `mods` in the prepared folder is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Not there, or nothing but links this launcher made.
    Launcher,
    /// Made by hand, the way to use a mod before there was a page for them.
    Person,
}

/// Whether a link leads to the `game/mods` of the data folder `release` lies in, or to one that is
/// gone: with `tools` on another drive only the data folder was moved.
fn is_game_mods(target: &Path, release: &Path) -> bool {
    if !target.is_absolute() || !target.ends_with(Path::new("game").join("mods")) {
        return false;
    }
    let gone =
        || fs::symlink_metadata(target).is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
    target.ancestors().nth(2).is_some_and(|data| {
        let tools = data.join("tools");
        release.starts_with(&tools)
            || fs::canonicalize(tools).is_ok_and(|place| release.starts_with(place))
    }) || gone()
}

/// A file among the links is refused by its name: the game would load it with them.
fn owner(
    view: &Path,
    release: &Path,
    current: Option<&Path>,
    game_mods: &Path,
) -> Result<Owner, SetupError> {
    let meta = match fs::symlink_metadata(view) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Owner::Launcher),
        meta => meta.map_err(|source| on_disk(view, source))?,
    };
    if meta.is_symlink() {
        let target = fs::read_link(view).map_err(|source| on_disk(view, source))?;
        return Ok(
            if target == release
                || Some(target.as_path()) == current
                || target == game_mods
                || is_game_mods(&target, release)
            {
                Owner::Launcher
            } else {
                Owner::Person
            },
        );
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

/// As [`owner`] for this start. With no mod on, a file of the person's is mixed with nothing: it
/// starts beside the release's own links, and only what is left of a mod turned off leaves it.
fn judged(
    view: &Path,
    release: &Path,
    current: Option<&Path>,
    any_on: bool,
    slot: &Slot<'_>,
    game_mods: &Path,
) -> Result<Owner, SetupError> {
    match owner(view, release, current, game_mods) {
        Err(SetupError::Mods(mods::Error::Stray(_))) if !any_on => {
            if let Some(current) = current {
                unlink(&links_into(view, current)?, slot)?;
            }
            Ok(Owner::Person)
        }
        owner => owner,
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
    let left = links_into(view, current)?;
    if !left.is_empty() && !mods::gone(tools)? {
        return Err(mods::Error::Store.into());
    }
    unlink(&left, slot)
}

/// The links at `view`, or it itself, that lead to `mods`: the enabled ones or a release's own.
fn links_into(view: &Path, mods: &Path) -> Result<Vec<PathBuf>, SetupError> {
    let meta = match fs::symlink_metadata(view) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        meta => meta.map_err(|source| on_disk(view, source))?,
    };
    Ok(if meta.is_symlink() {
        let target = fs::read_link(view).map_err(|source| on_disk(view, source))?;
        (target == mods)
            .then(|| view.to_owned())
            .into_iter()
            .collect()
    } else if meta.is_dir() {
        entries(view)?
            .into_iter()
            .filter(|entry| leads_into(entry, [mods]))
            .map(|entry| entry.path())
            .collect()
    } else {
        Vec::new()
    })
}

fn unlink(links: &[PathBuf], slot: &Slot<'_>) -> Result<(), SetupError> {
    if links.is_empty() {
        return Ok(());
    }
    slot.check()?;
    for link in links {
        fs::remove_file(link).map_err(|source| on_disk(link, source))?;
    }
    Ok(())
}

/// Where the loader looks for mods below the top of a release or of a start folder: right there and
/// in `beside`, the executable's folder, which can be the same one.
fn mod_folders(beside: &Path) -> BTreeSet<PathBuf> {
    [Path::new(""), beside]
        .map(|folder| folder.join("mods"))
        .into()
}

/// A release may itself supply mods. Merge links in the prepared folder only, never in
/// the release or the shared view. A name in the release root wins even over a nested exe.
enum ModLayout {
    Empty,
    Link(PathBuf),
    Together(BTreeMap<OsString, PathBuf>),
}

impl ModLayout {
    /// What a start without any enabled mod gets of the `mods` in this folder of the release. A
    /// folder comes entry by entry: a file the person puts beside the links then lies in the start
    /// folder, never in the release, which goes with the next update. Anything else comes as it is.
    fn as_released(folder: &Path) -> Result<Self, SetupError> {
        let own = folder.join("mods");
        match fs::symlink_metadata(&own) {
            Ok(meta) if meta.is_dir() => Ok(Self::Together(
                entries(&own)?
                    .into_iter()
                    .map(|entry| (entry.file_name(), entry.path()))
                    .collect(),
            )),
            Ok(_) => Ok(Self::Link(own)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::Empty),
            Err(source) => Err(on_disk(&own, source)),
        }
    }

    fn for_release(
        root: &Path,
        parent: &Path,
        active: Option<PathBuf>,
        game_mods: &Path,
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
        for entry in &enabled {
            let name = entry.file_name();
            if reserved.contains(&mods::folded(&name.to_string_lossy())) {
                return Err(mods::Error::BuildConflict(name.to_string_lossy().into_owned()).into());
            }
        }
        if !enabled.is_empty() {
            return Ok(Self::Link(game_mods.to_owned()));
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
        game_mods: &Path,
    ) -> Result<(), SetupError> {
        if self.matches(view)? {
            slot.check()?;
            return Ok(());
        }
        let parent = view.parent().ok_or(mods::Error::Path)?;
        let (next, expected) = match self {
            Self::Empty => {
                // The links to a deleted store are gone by now, so these lead to a release that
                // no longer brings what they name, and load nothing.
                unlink(&links_into(view, release)?, slot)?;
                unlink(&links_into(view, game_mods)?, slot)?;
                return if self.matches(view)? {
                    Ok(())
                } else {
                    Err(mods::Error::Prepared(view.to_owned()).into())
                };
            }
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
                    if leads_into(&entry, [release, current, game_mods]) {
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

#[expect(
    clippy::too_many_arguments,
    reason = "one call site in the preparation"
)]
fn place(
    ready: &Path,
    folders: &Path,
    slot: &Slot<'_>,
    release: &Path,
    executable: &Path,
    sdl3: &Path,
    mods: &ModLayout,
    game_mods: &Path,
) -> Result<(), SetupError> {
    slot.check()?;
    let work = tempfile::TempDir::with_prefix_in(".layout-", folders)
        .map_err(|source| on_disk(folders, source))?
        .keep();
    let stage = mods::directory(&work).map_err(|source| on_disk(&work, source))?;
    let top = if matches!(mods, ModLayout::Link(path) if path == game_mods) {
        ModLayout::Empty
    } else {
        ModLayout::as_released(release)?
    };
    lay(&work, release, executable, sdl3, Some(mods), &top)?;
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

/// Puts the links of a release into the empty folder `work`, with `mods` beside the executable and
/// what the release holds of its own at its top; `None` leaves out both.
fn lay(
    work: &Path,
    release: &Path,
    executable: &Path,
    sdl3: &Path,
    mods: Option<&ModLayout>,
    top: &ModLayout,
) -> Result<(), SetupError> {
    let (mut from, mut into) = (release.to_owned(), work.to_owned());
    // The list's rules leave nothing but names on the way.
    let on_the_way = executable.parent().into_iter().flat_map(Path::components);
    for part in on_the_way.filter_map(|component| match component {
        Component::Normal(part) => Some(part),
        Component::CurDir | Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
            None
        }
    }) {
        let at_top = from == release;
        let left_out = [Some(part), at_top.then_some(OsStr::new("mods"))];
        let left_out: Vec<&OsStr> = left_out.into_iter().flatten().collect();
        link_all(&from, &into, &left_out).map_err(|source| on_disk(&into, source))?;
        if at_top && mods.is_some() {
            top.place(&into.join("mods"))
                .map_err(|source| on_disk(&into, source))?;
        }
        from.push(part);
        into.push(part);
    }
    let left_out = [LEFT_OUT, SDL3, "mods"].map(OsStr::new);
    link_all(&from, &into, &left_out).map_err(|source| on_disk(&into, source))?;
    if let Some(mods) = mods {
        mods.place(&into.join("mods"))
            .map_err(|source| on_disk(&into, source))?;
    }
    let beside = into.join(SDL3);
    symlink(sdl3, &beside).map_err(|source| on_disk(&beside, source))?;
    sync(into.ancestors().take_while(|p| p.starts_with(work)))
}

fn sync<'a>(folders: impl IntoIterator<Item = &'a Path>) -> Result<(), SetupError> {
    for folder in folders {
        mods::directory(folder)
            .and_then(|dir| dir.sync_all())
            .map_err(|source| on_disk(folder, source))?;
    }
    Ok(())
}

/// What a prepared folder holds.
struct Prepared {
    /// The links this launcher put there. The release they lead to, which the executable's link
    /// names, can lie below a data folder of before a move, or be gone by now.
    links: Vec<PathBuf>,
    /// larp's `options.ini` of the release's `options.example.ini` bytes, not the person's.
    written: Vec<PathBuf>,
    /// The folders the links lie in, each after the one that holds it.
    folders: Vec<PathBuf>,
    /// Whether a file, a folder or a link of the person's lies there too.
    has_others: bool,
}

impl Prepared {
    /// `None` when no link names a release, so nothing proves whose the rest is.
    fn read(ready: &Path, executable: &Path) -> Result<Option<Self>, SetupError> {
        let parent = executable.parent().ok_or(mods::Error::Path)?;
        let Ok(started) = fs::read_link(ready.join(executable)) else {
            return Ok(None);
        };
        let Some(release) = started.ancestors().nth(executable.components().count()) else {
            return Ok(None);
        };
        let own_mods = parent.join("mods");
        let other_files = fetch::other_files(release);
        // A call that was cut off leaves links to the other folder of the version, where the maker
        // can have packed the same file with a folder around everything or without.
        let in_other = |target: &Path, inside: &Path| {
            let other = other_files.as_deref();
            other.is_some_and(|files| {
                target.strip_prefix(files).is_ok_and(|rest| {
                    let mut wrapped = rest.components();
                    rest == inside || wrapped.next().is_some() && wrapped.as_path() == inside
                })
            })
        };
        let is_own = |link: &Path| {
            let (Ok(target), Ok(inside)) = (fs::read_link(link), link.strip_prefix(ready)) else {
                return false;
            };
            target == release.join(inside)
                || in_other(&target, inside)
                || inside == parent.join(SDL3)
                || inside == own_mods && is_game_mods(&target, release)
                || inside
                    .strip_prefix(&own_mods)
                    .is_ok_and(|name| target.ends_with(Path::new(mods::VIEW).join(name)))
        };
        let mut found = Self {
            links: Vec::new(),
            written: Vec::new(),
            folders: Vec::new(),
            has_others: false,
        };
        let beside = ready.join(parent);
        let options_file = ready.join("options.ini");
        let example = fs::read(release.join("options.example.ini")).ok();
        let mod_folders = mod_folders(parent);
        let holds_mods = |path: &Path| mod_folders.iter().any(|place| path == ready.join(place));
        let mut pending = vec![ready.to_owned()];
        while let Some(folder) = pending.pop() {
            mods::directory(&folder).map_err(|e| on_disk(&folder, e))?;
            for entry in entries(&folder)? {
                let path = entry.path();
                let kind = entry.file_type().map_err(|e| on_disk(&path, e))?;
                if kind.is_symlink() && is_own(&path) {
                    found.links.push(path);
                } else if path == options_file
                    && fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
                    && example.as_deref().is_some_and(|example| {
                        fs::read(&path).is_ok_and(|bytes| bytes.as_slice() == example)
                    })
                {
                    found.written.push(path);
                } else if kind.is_dir() && (beside.starts_with(&path) || holds_mods(&path)) {
                    pending.push(path);
                } else {
                    found.has_others = true;
                }
            }
            found.folders.push(folder);
        }
        Ok(Some(found))
    }
}

/// Deletes a superseded folder when it holds nothing of the person's; anything of theirs keeps it.
fn retire(old: &Path, executable: &Path) -> Result<(), SetupError> {
    let Some(found) = Prepared::read(old, executable)?.filter(|found| !found.has_others) else {
        return Ok(());
    };
    for link in found.links.into_iter().chain(found.written) {
        fs::remove_file(&link).map_err(|e| on_disk(&link, e))?;
    }
    for dir in found.folders.iter().rev() {
        remove_empty(dir)?;
    }
    Ok(())
}

/// Leads the links of a folder that also holds something of the person's to `release`, in place:
/// what the person put there stays where it is, and stands before a file of the release with its
/// name. `current` is where the enabled mods lie.
///
/// The executable's link says which release the others lead to, so it goes after them, and a call
/// that was cut off is made good by the next one.
fn relink(
    ready: &Path,
    old: &Prepared,
    release: &Path,
    executable: &Path,
    sdl3: &Path,
    current: &Path,
    game_mods: &Path,
) -> Result<(), SetupError> {
    let changed = || mods::Error::Prepared(ready.to_owned());
    let folders = ready.parent().ok_or(mods::Error::Path)?;
    let parent = executable.parent().ok_or(mods::Error::Path)?;
    let (own_mods, mod_folders) = (parent.join("mods"), mod_folders(parent));
    let work = tempfile::TempDir::with_prefix_in(".layout-", folders)
        .map_err(|source| on_disk(folders, source))?;
    lay(
        work.path(),
        release,
        executable,
        sdl3,
        None,
        &ModLayout::Empty,
    )?;
    let next = Prepared::read(work.path(), executable)?.ok_or_else(changed)?;
    let inside = |link: &Path, folder: &Path| {
        link.strip_prefix(folder)
            .map(Path::to_owned)
            .map_err(|_| changed())
    };
    let mut names = Vec::new();
    for link in &next.links {
        names.push(inside(link, work.path())?);
    }
    names.sort_by_key(|name| name == executable);

    // Before any link goes: a `mods` folder without one is the person's own and gets none.
    for place in &mod_folders {
        let view = ready.join(place);
        if !old.links.iter().any(|link| link.parent() == Some(&*view)) {
            continue;
        }
        let holder = place.parent().ok_or(mods::Error::Path)?;
        if let ModLayout::Together(links) = ModLayout::as_released(&release.join(holder))? {
            for (name, target) in links {
                let link = view.join(name);
                match symlink(target, &link) {
                    Err(source) if source.kind() != io::ErrorKind::AlreadyExists => {
                        return Err(on_disk(&link, source));
                    }
                    Ok(()) | Err(_) => {}
                }
            }
        }
    }

    let spare = work.path().join(".mods-link");
    for link in &old.links {
        let name = inside(link, ready)?;
        if names.contains(&name) {
            continue;
        }
        if mod_folders.iter().any(|place| name.starts_with(place)) {
            let target = fs::read_link(link).map_err(|source| on_disk(link, source))?;
            let entry = name.strip_prefix(&own_mods);
            if entry.is_ok_and(|entry| target == current.join(entry)) || target == game_mods {
                continue;
            }
            let wanted = release.join(&name);
            if fs::symlink_metadata(&wanted).is_ok() {
                if target != wanted {
                    symlink(&wanted, &spare).map_err(|source| on_disk(&spare, source))?;
                    fs::rename(&spare, link).map_err(|source| on_disk(link, source))?;
                }
                continue;
            }
        }
        fs::remove_file(link).map_err(|source| on_disk(link, source))?;
    }
    for name in &names {
        let (from, link) = (work.path().join(name), ready.join(name));
        let is_free = old.links.contains(&link) || fs::symlink_metadata(&link).is_err();
        let leads_there = fs::read_link(&link)
            .is_ok_and(|now| fs::read_link(&from).is_ok_and(|next| next == now));
        if is_free && !leads_there {
            fs::rename(&from, &link).map_err(|source| on_disk(&link, source))?;
        }
    }
    sync(old.folders.iter().map(PathBuf::as_path))
}

/// Clears `folder`, which holds the prepared folders of one build, of all but the one named
/// `kept`. What a person put into one of them stays there, and the folder with it.
pub(crate) fn clear_prepared(
    folder: &Path,
    executable: &Path,
    kept: Option<&str>,
) -> Result<(), SetupError> {
    match mods::directory(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        opened => opened.map_err(|source| on_disk(folder, source))?,
    };
    let mut notes = Vec::new();
    for entry in entries(folder)? {
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| on_disk(&path, e))?;
        if !kind.is_dir() {
            notes.push(path);
            continue;
        }
        if kept.is_none_or(|kept| entry.file_name() != kept) {
            retire(&path, executable)?;
        }
        // The place a cut-off switch reserved holds nothing.
        remove_empty(&path)?;
    }
    for note in notes {
        publish::forget_if_gone(&note)?;
    }
    remove_empty(folder)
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

/// Removes a folder, unless something lies in it or it is gone already.
fn remove_empty(folder: &Path) -> Result<(), SetupError> {
    match fs::remove_dir(folder) {
        Ok(()) => Ok(()),
        Err(source) => match source.kind() {
            io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::NotFound => Ok(()),
            _ => Err(on_disk(folder, source)),
        },
    }
}
