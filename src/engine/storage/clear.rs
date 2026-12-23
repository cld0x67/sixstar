//! Clears the clearable files of one part, holding the lock and leaving what cannot go.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::engine::builds;
use crate::engine::fetch;
use crate::engine::launch::lock::{self, GameLock};
use crate::engine::launch::{self, Holder};
use crate::engine::state::{self, DataFolder};

use super::scan::{
    Identity, VersionKind, bytes_below, identity_of, is_link, vanished, version_kind,
};
use super::usage::{self, BuildFolder, Layout};
use super::{CACHE, GAME, LOGS, TOOLS};
use super::{Clearable, Cleared, Context, Error, Reason, Stayed};

#[cfg(target_os = "linux")]
const SETUP_LOG: &str = crate::engine::setup::LOG;
#[cfg(windows)]
const SETUP_LOG: &str = "sixstar-setup.log";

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
    seen: HashSet<Identity>,
    stayed: Vec<Stayed>,
}

impl Clearing {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            freed: 0,
            seen: HashSet::new(),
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

    fn shader_cache(&mut self) {
        let cache = self.root.join(GAME).join(CACHE);
        if !self.folder_at(&cache) {
            return;
        }
        self.clear_contents(&cache);
    }

    /// Whether `folder` is a real folder to clear: a link or a file stays and is recorded.
    fn folder_at(&mut self, folder: &Path) -> bool {
        match fs::symlink_metadata(folder) {
            Err(error) if vanished(&error) => false,
            Err(error) => {
                self.stay(folder, reason_of(&error));
                false
            }
            Ok(meta) if is_link(&meta) => {
                self.stay(folder, Reason::Link);
                false
            }
            Ok(meta) if !meta.is_dir() => {
                self.stay(folder, Reason::NotAFolder);
                false
            }
            Ok(_) => true,
        }
    }

    fn logs(&mut self) {
        let logs = self.root.join(LOGS);
        if !self.folder_at(&logs) {
            return;
        }
        match state::past_runs(&self.root) {
            Ok(runs) => {
                for run in runs {
                    self.remove_log(&run.path);
                }
            }
            Err(error) => {
                let (path, source) = log_error_parts(error);
                self.stay(&path, reason_of(&source));
            }
        }
        self.remove_log(&logs.join(SETUP_LOG));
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
        let id = identity_of(path, &meta);
        match delete_file(path) {
            Ok(()) => self.count_removed(id, &meta),
            Err(error) if vanished(&error) => {}
            Err(error) => self.stay(path, reason_of(&error)),
        }
    }

    fn downloaded_updates(
        &mut self,
        context: &Context<'_>,
    ) -> Result<Option<builds::Claim>, Error> {
        let tools = self.root.join(TOOLS);
        match fs::symlink_metadata(&tools) {
            Err(error) if vanished(&error) => return Ok(None),
            Err(source) => {
                return Err(Error::File {
                    path: tools,
                    source,
                });
            }
            Ok(meta) if is_link(&meta) => {
                self.stay(&tools, Reason::Link);
                return Ok(None);
            }
            Ok(meta) if !meta.is_dir() => {
                self.stay(&tools, Reason::NotAFolder);
                return Ok(None);
            }
            Ok(_) => {}
        }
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
        self.clear_tools(&layout);
        Ok(Some(claim))
    }

    fn clear_tools(&mut self, layout: &Layout) {
        let tools = self.root.join(TOOLS);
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
            let folder = tools.join(&name);
            if let Some(build) = layout.build(text) {
                self.clear_build_folder(&folder, build);
            } else if let Some(package) = usage::package(text) {
                self.clear_package_folder(&folder, package, layout);
            }
        }
    }

    fn clear_package_folder(&mut self, folder: &Path, package: &str, layout: &Layout) {
        if !self.folder_at(folder) {
            return;
        }
        let names = match self.sorted_entries(folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(folder, why);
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

    fn clear_build_folder(&mut self, folder: &Path, build: &BuildFolder) {
        if !self.folder_at(folder) {
            return;
        }
        if build.installed && build.slot.is_none() {
            return;
        }
        let names = match self.sorted_entries(folder) {
            Ok(names) => names,
            Err(why) => {
                self.stay(folder, why);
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
        let before = bytes_below(path, None).unwrap_or(0);
        match delete_tree(path) {
            Ok(()) => {}
            Err(error) if vanished(&error) => {}
            Err(error) => self.stay(path, reason_of(&error)),
        }
        let after = bytes_below(path, None).unwrap_or(0);
        self.freed = self.freed.saturating_add(before.saturating_sub(after));
    }

    fn clear_version(&mut self, path: &Path, cut_off: bool) {
        let before = bytes_below(path, None).unwrap_or(0);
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
        let after = bytes_below(path, None).unwrap_or(0);
        self.freed = self.freed.saturating_add(before.saturating_sub(after));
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
        let id = if meta.is_file() {
            identity_of(path, &meta)
        } else {
            None
        };
        match delete_file(path) {
            Ok(()) => {
                self.count_removed(id, &meta);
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

    fn count_removed(&mut self, id: Option<Identity>, meta: &Metadata) {
        let bytes = match id {
            Some(id) if !self.seen.insert(id) => 0,
            _ => meta.len(),
        };
        self.freed = self.freed.saturating_add(bytes);
    }
}

fn log_error_parts(error: state::LogError) -> (PathBuf, io::Error) {
    match error {
        state::LogError::Folder { path, source }
        | state::LogError::File { path, source }
        | state::LogError::Remove { path, source } => (path, source),
    }
}

fn reason_of(error: &io::Error) -> Reason {
    if error.kind() == ErrorKind::PermissionDenied {
        return Reason::PermissionDenied;
    }
    #[cfg(windows)]
    if error.raw_os_error() == Some(32) {
        return Reason::InUse;
    }
    #[cfg(unix)]
    if matches!(error.raw_os_error(), Some(16 | 26)) {
        return Reason::InUse;
    }
    Reason::Other(error.kind())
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
