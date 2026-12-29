//! Clears the clearable files of one part, holding the lock and leaving what cannot go.

use std::collections::BTreeMap;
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
use super::prepared::{Own, is_switching};
use super::scan::{FILES_FOLDER, Identity, RECORD_FILE, VersionKind, identity_of, version_kind};
use super::usage::{self, Layout};
use super::{CACHE, GAME, LOGS, TOOLS};
use super::{Clearable, Cleared, Context, Error, Reason, Stayed};
#[cfg(windows)]
use super::{PREFIX, UMU};

#[cfg(target_os = "linux")]
const SETUP_LOG: &str = crate::engine::setup::LOG;
#[cfg(windows)]
const SETUP_LOG: &str = "sixstar-setup.log";
const RUN_PREFIX: &str = "sixstar-run-";
const RUN_SUFFIX: &str = ".log";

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
                self.remove_file(&logs.join(&name));
            }
        }
    }

    /// Removes the file at `path`; anything else there stays and is named.
    fn remove_file(&mut self, path: &Path) {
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
        let removed = self.remove_name(path, &meta);
        self.is_gone(path, removed);
    }

    /// Whether the entry at `path` is gone after a removal ended with `removed`; one that is not is
    /// named with its reason.
    fn is_gone(&mut self, path: &Path, removed: io::Result<()>) -> bool {
        match removed {
            Ok(()) => true,
            Err(error) if vanished(&error) => true,
            Err(error) => {
                self.stay(path, reason_of(&error));
                false
            }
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
        #[cfg(windows)]
        self.clear_old_parts();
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
                // Its old versions tell which files in their prepared folders are SixStar's.
                #[cfg(windows)]
                if let Some(key) = text.strip_prefix("maker-")
                    && builds::is_folder_key(key)
                    && !builds::settle_prepared(&tools, key)
                {
                    self.stay(&tools.join(text), Reason::InUse);
                    continue;
                }
                // Which of its versions is installed cannot be told: all of them stay.
                if !build.installed || !build.slots.is_empty() {
                    self.clear_versions(&name, |version| {
                        build.slots.iter().any(|slot| slot == version)
                    });
                }
            } else if let Some(package) = usage::package(text) {
                self.clear_versions(&name, |version| layout.is_used(package, version));
            }
        }
    }

    /// Removes what an older start left of Proton and the Windows folder on Windows, where no
    /// start uses them; links stay and are named, as everywhere in a clear.
    #[cfg(windows)]
    fn clear_old_parts(&mut self) {
        for relative in [
            Path::new(GAME).join(PREFIX),
            Path::new(GAME).join(UMU),
            Path::new(TOOLS).join("proton"),
            Path::new(TOOLS).join("runtime"),
        ] {
            if let Some(folder) = self.folder_below(&relative) {
                self.clear_contents(&folder);
            }
        }
    }

    /// The names of the real folders in `folder`, sorted; what cannot be looked at is named.
    fn folders_in(&mut self, folder: &Path) -> Vec<OsString> {
        let mut names = match self.sorted_entries(folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(folder, why);
                return Vec::new();
            }
        };
        names.retain(|name| {
            let path = folder.join(name);
            match fs::symlink_metadata(&path) {
                Ok(meta) => !is_link(&meta) && meta.is_dir(),
                Err(error) => {
                    if !vanished(&error) {
                        self.stay(&path, reason_of(&error));
                    }
                    false
                }
            }
        });
        names
    }

    /// Gives the folder at `path` a name beside its own that no start and no download looks for,
    /// before it loses its first file: wherever a clear stops, what has the old name is whole. The
    /// next clear goes on under the new name. `None` when the folder keeps its name, and then all
    /// of it stays.
    fn set_aside(&mut self, path: &Path) -> Option<PathBuf> {
        if path
            .file_name()
            .is_some_and(|name| fetch::name_before(name).is_some())
        {
            return Some(path.to_owned());
        }
        match rename_aside(path, path) {
            Ok(aside) => Some(aside),
            Err(error) => {
                self.is_gone(path, Err(error));
                None
            }
        }
    }

    /// Takes the launcher's own links and copies out of the prepared larp folders no start and no
    /// way back uses, leaving anything else a person or larp put there. A start takes a folder of
    /// the right name for its own and refuses one that lacks links, so each is set aside first.
    fn clear_prepared_larp(&mut self, layout: &Layout) {
        if !layout.known {
            return;
        }
        let relative = Path::new(TOOLS).join(".setup").join("larp");
        let Some(folders) = self.folder_below(&relative) else {
            return;
        };
        for name in self.folders_in(&folders) {
            if layout.uses_prepared(&name) || is_switching(&folders, &name) {
                continue;
            }
            let path = folders.join(&name);
            // SixStar's junction goes first, by itself: the folder then goes as it does today.
            #[cfg(windows)]
            if let Err(error) = crate::engine::setup::remove_mods_junctions(&path) {
                self.stay(&path, reason_of(&error));
                continue;
            }
            let own = Own::of(&self.root, &name);
            // No start looks for a name with a dot in front.
            let aside = if name.as_encoded_bytes().starts_with(b".") {
                Some(path)
            } else if own.made_any(&path) {
                self.set_aside(&path)
            } else {
                None
            };
            if let Some(aside) = aside
                && self.strip_prepared(&aside, &own)
            {
                self.is_gone(&aside, delete_dir(&aside));
            }
        }
    }

    /// Removes the launcher's own links and copies below `folder`, and gives whether nothing is
    /// left there.
    fn strip_prepared(&mut self, folder: &Path, own: &Own) -> bool {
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
            empty &= if !is_link(&meta) && meta.is_dir() {
                self.strip_prepared(&path, own) && self.is_gone(&path, delete_dir(&path))
            } else if own.made(&path, &meta) {
                let removed = self.remove_name(&path, &meta);
                self.is_gone(&path, removed)
            } else {
                false
            };
        }
        empty
    }

    /// Clears one package's or one maker's folder of the versions no start and no way back uses,
    /// and of what is left of cut-off downloads. Only what a record or the place in a download's
    /// work proves SixStar's own goes.
    fn clear_versions(&mut self, name: &OsStr, is_used: impl Fn(&str) -> bool) {
        let relative = Path::new(TOOLS).join(name);
        let Some(folder) = self.folder_below(&relative) else {
            return;
        };
        // The work goes first: a version it still holds comes out of it, and is judged below.
        for name in self.folders_in(&folder) {
            if let Some(version) = fetch::worked_on(&name) {
                self.clear_work(&folder.join(&name), &folder.join(version));
            }
        }
        for name in self.folders_in(&folder) {
            if fetch::is_work(&name) || name.to_str().is_some_and(&is_used) {
                continue;
            }
            let path = folder.join(&name);
            match version_kind(&path) {
                VersionKind::Recorded => self.clear_version(&path),
                VersionKind::Unknown => self.stay(&path, Reason::UnreadableRecord),
                VersionKind::Unrecorded | VersionKind::NotAVersion => {}
            }
        }
    }

    /// Deletes what is left of the download of `version` in its `work` folder. An unpacking has no
    /// record until it is whole. A version the download replaced comes there with its record and can
    /// hold a person's files, so it is set aside, or gets its place back where nothing took it.
    fn clear_work(&mut self, work: &Path, version: &Path) {
        for part in [fetch::NEW, fetch::OLD] {
            let path = work.join(part);
            match fs::symlink_metadata(&path) {
                Ok(meta) if is_link(&meta) || !meta.is_dir() => continue,
                Ok(_) => {}
                Err(error) => {
                    self.is_gone(&path, Err(error));
                    continue;
                }
            }
            match version_kind(&path) {
                VersionKind::Unrecorded if part == fetch::NEW => self.clear_whole(&path),
                VersionKind::Recorded => {
                    let is_only_one = part == fetch::OLD
                        && fs::symlink_metadata(version).is_err_and(|error| vanished(&error));
                    let moved = if is_only_one {
                        rename(&path, version)
                    } else {
                        rename_aside(&path, version).map(drop)
                    };
                    self.is_gone(&path, moved);
                }
                VersionKind::NotAVersion => self.remove_empty(&path),
                VersionKind::Unrecorded | VersionKind::Unknown => {
                    self.stay(&path, Reason::UnreadableRecord);
                }
            }
        }
        for name in fetch::WORK_FILES {
            self.remove_file(&work.join(name));
        }
        self.remove_empty(work);
    }

    /// Removes the folder at `path`, unless something is in it.
    fn remove_empty(&mut self, path: &Path) {
        match delete_dir(path) {
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {}
            removed => {
                self.is_gone(path, removed);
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
        self.is_gone(path, delete_tree(path));
        let after = snapshot(path);
        self.freed = self.freed.saturating_add(released(&before, &after));
    }

    /// Clears a version by its record. A start takes one for whole by that record alone, so the
    /// version is set aside first. What a person put into it stays in the folder it was set aside
    /// as, without the record: nothing in it is SixStar's by then, and no later clear offers it.
    fn clear_version(&mut self, path: &Path) {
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
        let Some(aside) = self.set_aside(path) else {
            return;
        };
        let before = snapshot(&aside);
        let removed =
            fetch::remove_unchanged(&aside).and_then(|()| delete_file(&aside.join(RECORD_FILE)));
        self.is_gone(&aside, removed);
        let after = snapshot(&aside);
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
        match self.remove_name(path, &meta) {
            Ok(()) => Ok(()),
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

    /// Deletes the file or link at `path` and adds the bytes that frees: a link's own bytes, or a
    /// file's when no other name still holds them. Windows counts a file's names through its path,
    /// so they are counted while the file is still there.
    fn remove_name(&mut self, path: &Path, meta: &Metadata) -> io::Result<()> {
        let frees = is_link(meta) || !meta.is_file() || link_count(path, meta) == Some(1);
        delete_file(path)?;
        if frees {
            self.freed = self.freed.saturating_add(meta.len());
        }
        Ok(())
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

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(from, || fs::rename(from, to))
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
}

fn rename_aside(folder: &Path, version: &Path) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(folder, || fetch::set_aside(folder, version))
    }
    #[cfg(not(windows))]
    {
        fetch::set_aside(folder, version)
    }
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
