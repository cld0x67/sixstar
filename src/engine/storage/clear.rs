//! Clears the clearable files of one part, holding the lock and leaving what cannot go.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use crate::engine::builds;
use crate::engine::fetch;
use crate::engine::launch::lock::{self, GameLock};
use crate::engine::launch::{self, Holder};
use crate::engine::state::DataFolder;

use super::below::{Below, is_link, link_count, reach, reason_of, vanished};
use super::scan::{Identity, VersionKind, identity_of, version_kind};
use super::usage::{self, BuildFolder, Layout};
use super::{CACHE, GAME, LOGS, TOOLS};
use super::{Clearable, Cleared, Context, Error, Reason, Stayed};

#[cfg(target_os = "linux")]
const SETUP_LOG: &str = crate::engine::setup::LOG;
#[cfg(windows)]
const SETUP_LOG: &str = "sixstar-setup.log";
const RUN_PREFIX: &str = "sixstar-run-";
const RUN_SUFFIX: &str = ".log";
const FILES_FOLDER: &str = "files";

pub(super) fn clear(
    data: &DataFolder,
    part: Clearable,
    context: &Context<'_>,
) -> Result<Cleared, Error> {
    let root = data.path();
    match fs::symlink_metadata(root) {
        Err(error) if vanished(&error) => {
            return Ok(Cleared {
                freed: 0,
                stayed: Vec::new(),
            });
        }
        Err(source) => {
            return Err(Error::File {
                path: root.to_owned(),
                source,
            });
        }
        Ok(_) => {}
    }
    #[cfg(target_os = "linux")]
    data.check_location().map_err(|source| Error::File {
        path: root.to_owned(),
        source,
    })?;
    match launch::holder(root).map_err(|source| Error::File {
        path: root.to_owned(),
        source,
    })? {
        Some(Holder::Game | Holder::Setup) => return Err(Error::Busy),
        None => {}
    }
    let Some(lock) = GameLock::take(root).map_err(|source| Error::File {
        path: root.join(lock::FILE),
        source,
    })?
    else {
        return Err(Error::Busy);
    };
    #[cfg(target_os = "linux")]
    lock.check_location(root).map_err(|source| Error::File {
        path: root.join(lock::FILE),
        source,
    })?;
    #[cfg(windows)]
    let _lock = lock;

    let mut clearing = Clearing::new(root);
    match part {
        Clearable::ShaderCache => clearing.shader_cache(),
        Clearable::Logs => clearing.logs(),
        Clearable::DownloadedUpdates => {
            let _claim = clearing.downloaded_updates(context)?;
        }
    }
    Ok(clearing.finish())
}

struct Clearing {
    root: PathBuf,
    freed: u64,
    stayed: Vec<Stayed>,
}

impl Clearing {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            freed: 0,
            stayed: Vec::new(),
        }
    }

    fn finish(mut self) -> Cleared {
        self.stayed.sort_by(|one, other| one.path.cmp(&other.path));
        self.stayed
            .dedup_by(|one, other| one.path == other.path && one.why == other.why);
        Cleared {
            freed: self.freed,
            stayed: self.stayed,
        }
    }

    fn stay(&mut self, path: &Path, why: Reason) {
        let path = match path.strip_prefix(&self.root) {
            Ok(relative) => relative.to_owned(),
            Err(_outside) => path.to_owned(),
        };
        self.stayed.push(Stayed { path, why });
    }

    /// Opens `relative` below the data folder the one way that refuses a link or a file on the
    /// way; a refused folder stays in place and is named.
    fn folder_below(&mut self, relative: &Path) -> Option<PathBuf> {
        match reach(&self.root, relative) {
            Below::Folder(path) => Some(path),
            Below::Missing => None,
            Below::Refused { path, why } => {
                self.stay(&path, why);
                None
            }
            Below::Unreadable { path, source } => {
                self.stay(&path, reason_of(&source));
                None
            }
        }
    }

    fn shader_cache(&mut self) {
        let relative = Path::new(GAME).join(CACHE);
        if let Some(cache) = self.folder_below(&relative) {
            self.clear_contents(&cache);
        }
    }

    fn logs(&mut self) {
        let Some(logs) = self.folder_below(Path::new(LOGS)) else {
            return;
        };
        let names = match self.sorted_entries(&logs) {
            Ok(names) => names,
            Err(why) => {
                self.stay(&logs, why);
                return;
            }
        };
        for name in names {
            if name == OsStr::new(SETUP_LOG) || is_run_log(&name) {
                self.remove_log(&logs.join(&name));
            }
        }
    }

    fn remove_log(&mut self, path: &Path) {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if vanished(&error) => return,
            Err(error) => {
                self.stay(path, reason_of(&error));
                return;
            }
        };
        if is_link(&meta) {
            self.stay(path, Reason::Link);
            return;
        }
        if !meta.is_file() {
            self.stay(path, Reason::NotAFile);
            return;
        }
        match delete_file(path) {
            Ok(()) => self.count_removed(path, &meta),
            Err(error) if vanished(&error) => {}
            Err(error) => self.stay(path, reason_of(&error)),
        }
    }

    fn downloaded_updates(
        &mut self,
        context: &Context<'_>,
    ) -> Result<Option<builds::Claim>, Error> {
        let tools = match reach(&self.root, Path::new(TOOLS)) {
            Below::Folder(path) => path,
            Below::Missing => return Ok(None),
            Below::Refused { path, why } => {
                self.stay(&path, why);
                return Ok(None);
            }
            Below::Unreadable { path, source } => {
                return Err(Error::File { path, source });
            }
        };
        let claim = match builds::Claim::acquire(&tools) {
            Ok(claim) => claim,
            Err(builds::InstallError::Busy) => return Err(Error::Busy),
            Err(builds::InstallError::File { path, source }) => {
                return Err(Error::File { path, source });
            }
            Err(other) => {
                return Err(Error::File {
                    path: tools,
                    source: io::Error::other(other),
                });
            }
        };
        let layout = usage::layout(context, &self.root).map_err(usage::Failure::into_error)?;
        // The prepared folders go before their versions: they hold the release's files under
        // other names, and the version's names free a byte only once those names are gone.
        self.clear_prepared_larp(&layout);
        self.clear_tools(&layout);
        Ok(Some(claim))
    }

    fn clear_tools(&mut self, layout: &Layout) {
        let relative = Path::new(TOOLS);
        let Some(tools) = self.folder_below(relative) else {
            return;
        };
        let names = match self.sorted_entries(&tools) {
            Ok(names) => names,
            Err(why) => {
                self.stay(&tools, why);
                return;
            }
        };
        for name in names {
            let Some(text) = name.to_str() else {
                continue;
            };
            if let Some(build) = layout.build(text) {
                self.clear_build_folder(&name, build);
            } else if let Some(package) = usage::package(text) {
                self.clear_package_folder(&name, package, layout);
            }
        }
    }

    /// Takes the launcher's own links and copies out of the prepared larp folders no start and no
    /// way back uses, leaving anything else a person or larp put there in place.
    fn clear_prepared_larp(&mut self, layout: &Layout) {
        if !layout.known {
            return;
        }
        let relative = Path::new(TOOLS).join(".setup").join("larp");
        let Some(folders) = self.folder_below(&relative) else {
            return;
        };
        let names = match self.sorted_entries(&folders) {
            Ok(names) => names,
            Err(why) => {
                self.stay(&folders, why);
                return;
            }
        };
        for name in names {
            if layout.uses_prepared(&name) {
                continue;
            }
            let path = folders.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) if vanished(&error) => continue,
                Err(error) => {
                    self.stay(&path, reason_of(&error));
                    continue;
                }
            };
            if is_link(&meta) || !meta.is_dir() {
                continue;
            }
            let (sources, roots) = prepared_sources(&self.root, &name);
            if self.strip_prepared(&path, &sources, &roots) {
                match delete_dir(&path) {
                    Ok(()) => {}
                    Err(error) if vanished(&error) => {}
                    Err(error) => self.stay(&path, reason_of(&error)),
                }
            }
        }
    }

    /// Removes the launcher's own links and copies below `folder`, and gives whether nothing is
    /// left there.
    fn strip_prepared(
        &mut self,
        folder: &Path,
        sources: &HashSet<Identity>,
        roots: &[PathBuf],
    ) -> bool {
        let names = match self.sorted_entries(folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(folder, why);
                return false;
            }
        };
        let mut empty = true;
        for name in names {
            let path = folder.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) if vanished(&error) => continue,
                Err(error) => {
                    self.stay(&path, reason_of(&error));
                    empty = false;
                    continue;
                }
            };
            if is_link(&meta) {
                let own = fs::read_link(&path)
                    .is_ok_and(|target| roots.iter().any(|root| target.starts_with(root)));
                if own {
                    match delete_file(&path) {
                        Ok(()) => self.count_removed(&path, &meta),
                        Err(error) if vanished(&error) => {}
                        Err(error) => {
                            self.stay(&path, reason_of(&error));
                            empty = false;
                        }
                    }
                } else {
                    empty = false;
                }
            } else if meta.is_dir() {
                if self.strip_prepared(&path, sources, roots) {
                    match delete_dir(&path) {
                        Ok(()) => {}
                        Err(error) if vanished(&error) => {}
                        Err(error) => {
                            self.stay(&path, reason_of(&error));
                            empty = false;
                        }
                    }
                } else {
                    empty = false;
                }
            } else if meta.is_file() {
                let own = identity_of(&path, &meta).is_some_and(|id| sources.contains(&id));
                if own {
                    match delete_file(&path) {
                        Ok(()) => self.count_removed(&path, &meta),
                        Err(error) if vanished(&error) => {}
                        Err(error) => {
                            self.stay(&path, reason_of(&error));
                            empty = false;
                        }
                    }
                } else {
                    empty = false;
                }
            } else {
                empty = false;
            }
        }
        empty
    }

    fn clear_package_folder(&mut self, name: &OsStr, package: &str, layout: &Layout) {
        let relative = Path::new(TOOLS).join(name);
        let Some(folder) = self.folder_below(&relative) else {
            return;
        };
        let names = match self.sorted_entries(&folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(&folder, why);
                return;
            }
        };
        for name in names {
            let path = folder.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) if vanished(&error) => continue,
                Err(error) => {
                    self.stay(&path, reason_of(&error));
                    continue;
                }
            };
            if is_link(&meta) || !meta.is_dir() {
                continue;
            }
            if name
                .to_str()
                .is_some_and(|version| layout.is_used(package, version))
            {
                continue;
            }
            if fetch::is_work(&name) {
                self.clear_whole(&path);
                continue;
            }
            match version_kind(&path) {
                VersionKind::Complete => self.clear_version(&path, false),
                VersionKind::CutOff => self.clear_version(&path, true),
                VersionKind::Unknown => self.stay(&path, Reason::UnreadableRecord),
                VersionKind::NotAVersion => {}
            }
        }
    }

    fn clear_build_folder(&mut self, name: &OsStr, build: &BuildFolder) {
        let relative = Path::new(TOOLS).join(name);
        let Some(folder) = self.folder_below(&relative) else {
            return;
        };
        if build.installed && build.slot.is_none() {
            return;
        }
        let names = match self.sorted_entries(&folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(&folder, why);
                return;
            }
        };
        for name in names {
            let path = folder.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) if vanished(&error) => continue,
                Err(error) => {
                    self.stay(&path, reason_of(&error));
                    continue;
                }
            };
            if is_link(&meta) || !meta.is_dir() {
                continue;
            }
            if name
                .to_str()
                .is_some_and(|version| build.slot.as_deref() == Some(version))
            {
                continue;
            }
            if fetch::is_work(&name) {
                self.clear_whole(&path);
                continue;
            }
            match version_kind(&path) {
                VersionKind::Complete => self.clear_version(&path, false),
                VersionKind::CutOff => self.clear_version(&path, true),
                VersionKind::Unknown => self.stay(&path, Reason::UnreadableRecord),
                VersionKind::NotAVersion => {}
            }
        }
    }

    fn clear_contents(&mut self, folder: &Path) {
        let names = match self.sorted_entries(folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(folder, why);
                return;
            }
        };
        for name in names {
            let child = folder.join(name);
            if let Err(why) = self.remove_entry(&child) {
                self.stay(&child, why);
            }
        }
    }

    fn clear_whole(&mut self, path: &Path) {
        let before = snapshot(path);
        match delete_tree(path) {
            Ok(()) => {}
            Err(error) if vanished(&error) => {}
            Err(error) => self.stay(path, reason_of(&error)),
        }
        let after = snapshot(path);
        self.freed = self.freed.saturating_add(released(&before, &after));
    }

    fn clear_version(&mut self, path: &Path, cut_off: bool) {
        if !cut_off {
            let files = path.join(FILES_FOLDER);
            match fs::symlink_metadata(&files) {
                Ok(meta) if is_link(&meta) => {
                    self.stay(&files, Reason::Link);
                    return;
                }
                Ok(meta) if !meta.is_dir() => {
                    self.stay(&files, Reason::NotAFolder);
                    return;
                }
                Ok(_) => {}
                Err(error) if vanished(&error) => {}
                Err(error) => {
                    self.stay(&files, reason_of(&error));
                    return;
                }
            }
        }
        let before = snapshot(path);
        let removed = if cut_off {
            delete_tree(path)
        } else {
            fetch::remove_version(path)
        };
        match removed {
            Ok(()) => {}
            Err(error) if vanished(&error) => {}
            Err(error) => self.stay(path, reason_of(&error)),
        }
        let after = snapshot(path);
        self.freed = self.freed.saturating_add(released(&before, &after));
    }

    fn remove_entry(&mut self, path: &Path) -> Result<(), Reason> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if vanished(&error) => return Ok(()),
            Err(error) => return Err(reason_of(&error)),
        };
        if is_link(&meta) {
            return Err(Reason::Link);
        }
        if meta.is_dir() {
            let names = self.sorted_entries(path)?;
            let mut first = None;
            for name in names {
                if let Err(why) = self.remove_entry(&path.join(name))
                    && first.is_none()
                {
                    first = Some(why);
                }
            }
            if let Some(why) = first {
                return Err(why);
            }
            return match delete_dir(path) {
                Ok(()) => Ok(()),
                Err(error) if vanished(&error) => Ok(()),
                Err(error) => Err(reason_of(&error)),
            };
        }
        match delete_file(path) {
            Ok(()) => {
                self.count_removed(path, &meta);
                Ok(())
            }
            Err(error) if vanished(&error) => Ok(()),
            Err(error) => Err(reason_of(&error)),
        }
    }

    fn sorted_entries(&self, folder: &Path) -> Result<Vec<OsString>, Reason> {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if vanished(&error) => return Ok(Vec::new()),
            Err(error) => return Err(reason_of(&error)),
        };
        let mut names = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => names.push(entry.file_name()),
                Err(error) if vanished(&error) => {}
                Err(error) => return Err(reason_of(&error)),
            }
        }
        names.sort();
        Ok(names)
    }

    /// Adds the bytes the removed name frees: a link's own bytes, or a file's when no other name
    /// still holds them.
    fn count_removed(&mut self, path: &Path, meta: &Metadata) {
        let bytes = if is_link(meta) || !meta.is_file() {
            meta.len()
        } else {
            match link_count(path, meta) {
                Some(1) => meta.len(),
                _ => 0,
            }
        };
        self.freed = self.freed.saturating_add(bytes);
    }
}

/// Whether `name` is one of the launcher's run logs: `sixstar-run-<digits>.log`.
fn is_run_log(name: &OsStr) -> bool {
    let Some(text) = name.to_str() else {
        return false;
    };
    let Some(digits) = text
        .strip_prefix(RUN_PREFIX)
        .and_then(|rest| rest.strip_suffix(RUN_SUFFIX))
    else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// The file identities of the versions a prepared larp folder of `name` was made from, and the
/// folders its links may name.
fn prepared_sources(root: &Path, name: &OsStr) -> (HashSet<Identity>, Vec<PathBuf>) {
    let tools = root.join(TOOLS);
    let mut roots = vec![
        tools.join("larp"),
        tools.join("sdl3"),
        tools.join(".mods").join("current").join("active"),
    ];
    let mut sources = HashSet::new();
    let Some(text) = name.to_str() else {
        return (sources, roots);
    };
    let text = text
        .strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".work"))
        .unwrap_or(text);
    let mut parts = text.split('+');
    for (package, version) in [("larp", parts.next()), ("sdl3", parts.next())] {
        let Some(version) = version.filter(|version| !version.is_empty()) else {
            continue;
        };
        let files = tools.join(package).join(version).join(FILES_FOLDER);
        roots.push(files.clone());
        collect_identities(&files, &mut sources);
    }
    (sources, roots)
}

/// Adds the identities of every regular file below `folder`; links are not followed.
fn collect_identities(folder: &Path, sources: &mut HashSet<Identity>) {
    let mut stack = vec![folder.to_owned()];
    while let Some(folder) = stack.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file()
                && let Some(id) = identity_of(&path, &meta)
            {
                sources.insert(id);
            }
        }
    }
}

/// One non-folder entry below a version folder, as it stood before the clear.
#[derive(Debug, Clone, Copy)]
struct EntryInfo {
    len: u64,
    links: Option<u64>,
    id: Option<Identity>,
    regular: bool,
    symlink: bool,
}

/// The non-folder entries below `root`, without following a link.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, EntryInfo> {
    let mut found = BTreeMap::new();
    let mut stack = vec![root.to_owned()];
    while let Some(folder) = stack.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !is_link(&meta) && meta.is_dir() {
                stack.push(path);
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .map_or_else(|_| path.clone(), Path::to_owned);
            let symlink = is_link(&meta);
            let regular = meta.is_file() && !symlink;
            let id = if regular {
                identity_of(&path, &meta)
            } else {
                None
            };
            let links = if regular {
                link_count(&path, &meta)
            } else {
                None
            };
            found.insert(
                relative,
                EntryInfo {
                    len: meta.len(),
                    links,
                    id,
                    regular,
                    symlink,
                },
            );
        }
    }
    found
}

/// The bytes the entries that went between `before` and `after` freed: only a file no other name
/// still holds counts its bytes, once.
fn released(before: &BTreeMap<PathBuf, EntryInfo>, after: &BTreeMap<PathBuf, EntryInfo>) -> u64 {
    let mut groups: BTreeMap<Identity, (u64, u64, u64)> = BTreeMap::new();
    let mut freed = 0_u64;
    for (path, info) in before {
        if after.contains_key(path) {
            continue;
        }
        if !info.regular {
            if info.symlink {
                freed = freed.saturating_add(info.len);
            }
            continue;
        }
        match (info.id, info.links) {
            (Some(id), Some(links)) => {
                let group = groups.entry(id).or_insert((info.len, links, 0));
                group.2 = group.2.saturating_add(1);
            }
            (_, Some(1)) => {
                freed = freed.saturating_add(info.len);
            }
            _ => {}
        }
    }
    for (len, links, removed) in groups.values() {
        if removed >= links {
            freed = freed.saturating_add(*len);
        }
    }
    freed
}

fn delete_file(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || fs::remove_file(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

fn delete_dir(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || fs::remove_dir(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_dir(path)
    }
}

fn delete_tree(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || fs::remove_dir_all(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_dir_all(path)
    }
}
