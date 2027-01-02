use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use super::{Access, Entry, Identity, MAX_ENTRIES};
#[cfg(test)]
use super::{Step, at};

const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const LIST_DIRECTORY: u32 = 1;
const SHARE_READ: u32 = 1;
const SHARE_WRITE: u32 = 2;
const SHARE_DELETE: u32 = 4;
const SHARE_ALL: u32 = SHARE_READ | SHARE_WRITE | SHARE_DELETE;
const DELETE: u32 = 0x0001_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x0080;
/// Another program has the entry open in a way this open does not share.
const SHARING_VIOLATION: i32 = 32;
/// Another program holds a byte range of the entry locked.
const LOCK_VIOLATION: i32 = 33;
/// Windows also refuses a folder's rename or removal with `ERROR_ACCESS_DENIED` while a file below
/// it is open, and a real denial of rights comes as the same code.
const ACCESS_DENIED: i32 = 5;
/// Far longer than another program's rename or a scanner's look at a new file takes, and short
/// enough for the launcher's thread, on which Stop and Quit wait.
const PATIENCE: Duration = Duration::from_secs(1);
const BETWEEN_TRIES: Duration = Duration::from_millis(10);

/// What stayed in use for the whole of [`PATIENCE`]. One operation opens the same folders again and
/// again, and goes on past some refusals: only the first of them waits. An open that is no longer
/// refused takes its path out.
static GIVEN_UP: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn given_up() -> MutexGuard<'static, BTreeSet<PathBuf>> {
    GIVEN_UP.lock().expect("given-up paths poisoned")
}

pub(crate) fn is_sharing_violation(error: &io::Error) -> bool {
    error.raw_os_error() == Some(SHARING_VIOLATION)
}

/// Whether `error` on `path` comes from another program holding a file open: a sharing violation,
/// a locked range, or an access refusal when this user may still delete it. Windows refuses a
/// folder's rename or removal with `ERROR_ACCESS_DENIED` while a file below it is open, and a real
/// denial of rights comes as the same code; a refused open for delete is the denial, and one that
/// opens or meets a sharing violation is a held file.
pub(crate) fn is_in_use(path: &Path, error: &io::Error) -> bool {
    is_sharing_violation(error)
        || error.raw_os_error() == Some(LOCK_VIOLATION)
        || (error.raw_os_error() == Some(ACCESS_DENIED) && can_delete(path))
}

/// Whether this user may still open `path` for deletion, as far as that open answers: an entry
/// another program holds, or refuses in a way only open does not share, is in use rather than
/// refused for its rights.
fn can_delete(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    if metadata.file_type().is_symlink() || metadata.permissions().readonly() {
        return false;
    }
    let opened = OpenOptions::new()
        .access_mode(DELETE)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .share_mode(SHARE_READ | SHARE_WRITE | SHARE_DELETE)
        .open(path);
    match opened {
        Ok(_) => true,
        Err(error) => is_sharing_violation(&error),
    }
}

/// Does `step` on `path`, again for up to [`PATIENCE`] while another program has it in use. Any
/// other answer, a missing entry included, comes back at once.
pub(crate) fn while_in_use<T>(path: &Path, step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut step = step;
    let held = |result: &io::Result<T>| result.as_ref().is_err_and(|error| is_in_use(path, error));
    let mut result = step();
    let refused = Instant::now();
    while held(&result) && refused.elapsed() < PATIENCE && !given_up().contains(path) {
        #[cfg(test)]
        at(Step::InUse, path)?;
        thread::sleep(BETWEEN_TRIES);
        result = step();
    }
    if held(&result) {
        given_up().insert(path.to_owned());
    } else {
        given_up().remove(path);
    }
    result
}

/// Opens `path` asking for deletion, sharing everything: another program that holds it without
/// sharing deletion, or rights that refuse deletion, answer here, and a read-only attribute does.
pub(super) fn delete_handle(path: &Path) -> io::Result<File> {
    let file = while_in_use(path, || {
        OpenOptions::new()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .share_mode(SHARE_READ | SHARE_WRITE | SHARE_DELETE)
            .open(path)
    })?;
    if file.metadata()?.permissions().readonly() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

// A path-based call needs every ancestor held against rename and reparse-point changes,
// not just the last directory. A conflicting open must fail rather than relax sharing.
// A handle on a rename's destination directory must share write too: the kernel opens that
// directory for write while renaming into it, and refuses that open against a read-only share.
#[derive(Debug)]
pub(super) struct Folder {
    path: PathBuf,
    handles: Vec<Arc<File>>,
    /// The last folder of a path of another port, where no handle stays open: one would refuse
    /// that port a rename or a removal.
    foreign: Option<Identity>,
}

pub(super) fn identity(file: &File) -> io::Result<Identity> {
    let info = winapi_util::file::information(file)?;
    Ok((info.volume_serial_number(), info.file_index()))
}

/// Opens the entry at `path` for its attributes alone, which refuses no other program's open.
fn look_at(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
}

impl Folder {
    pub(super) fn root(path: &Path) -> io::Result<Self> {
        Self::root_with(path, SHARE_READ)
    }

    pub(super) fn root_writable(path: &Path) -> io::Result<Self> {
        Self::root_with(path, SHARE_READ | SHARE_WRITE)
    }

    /// A root of another port's folder: each folder of the path is checked and let go.
    pub(super) fn root_shared(path: &Path) -> io::Result<Self> {
        Self::root_with(path, SHARE_ALL)
    }

    fn root_with(path: &Path, last_share: u32) -> io::Result<Self> {
        let mut folder = Self {
            path: PathBuf::new(),
            handles: Vec::new(),
            foreign: None,
        };
        let parts: Vec<Component<'_>> = path.components().collect();
        let count = parts.len();
        for (index, part) in parts.into_iter().enumerate() {
            folder.path.push(part);
            match part {
                Component::Prefix(_) => continue,
                Component::RootDir | Component::Normal(_) => {
                    let share = if index + 1 == count || last_share == SHARE_ALL {
                        last_share
                    } else {
                        SHARE_READ
                    };
                    folder.pin(share)?;
                }
                _ => return Err(io::ErrorKind::InvalidInput.into()),
            }
        }
        Ok(folder)
    }

    fn pin(&mut self, share: u32) -> io::Result<()> {
        let foreign = share == SHARE_ALL;
        let file = if foreign {
            look_at(&self.path)?
        } else {
            while_in_use(&self.path, || {
                OpenOptions::new()
                    .access_mode(LIST_DIRECTORY)
                    .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
                    .share_mode(share)
                    .open(&self.path)
            })?
        };
        let entry = Entry::read(&file)?;
        if !entry.directory {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if foreign {
            self.foreign = Some(entry.id);
        } else {
            self.handles.push(Arc::new(file));
        }
        Ok(())
    }

    pub(super) fn id(&self) -> io::Result<Identity> {
        match self.foreign {
            Some(id) => Ok(id),
            None => identity(self.handles.last().ok_or(io::ErrorKind::InvalidInput)?),
        }
    }

    pub(super) fn below(&self, relative: &Path) -> io::Result<Self> {
        self.below_with(relative, SHARE_READ)
    }

    pub(super) fn below_writable(&self, relative: &Path) -> io::Result<Self> {
        self.below_with(relative, SHARE_READ | SHARE_WRITE)
    }

    pub(super) fn below_shared(&self, relative: &Path) -> io::Result<Self> {
        self.below_with(relative, SHARE_ALL)
    }

    fn below_with(&self, relative: &Path, last_share: u32) -> io::Result<Self> {
        let mut folder = Self {
            path: self.path.clone(),
            handles: self.handles.clone(),
            foreign: self.foreign,
        };
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            let Component::Normal(name) = part else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            folder.path.push(name);
            let share = if parts.peek().is_none() || last_share == SHARE_ALL {
                last_share
            } else {
                SHARE_READ
            };
            folder.pin(share)?;
        }
        Ok(folder)
    }

    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in self.path.read_dir()? {
            if names.len() == MAX_ENTRIES {
                return Err(io::ErrorKind::InvalidData.into());
            }
            names.push(entry?.file_name());
        }
        Ok(names)
    }

    pub(super) fn probe(&self, name: &OsStr) -> io::Result<File> {
        look_at(&self.path.join(name))
    }

    pub(super) fn open(&self, name: &OsStr, access: Access) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.custom_flags(OPEN_REPARSE_POINT);
        match access {
            Access::Read => options.read(true).share_mode(SHARE_READ),
            Access::ReadForeign => options.read(true).share_mode(SHARE_ALL),
            // A new file gets its rights from its folder either way.
            Access::New | Access::NewShared => {
                options.write(true).create_new(true).share_mode(SHARE_READ)
            }
            Access::Lock | Access::Probe => options
                .read(true)
                .write(matches!(access, Access::Lock))
                .create(matches!(access, Access::Lock))
                .share_mode(SHARE_READ | SHARE_WRITE),
        };
        let path = self.path.join(name);
        match access {
            // `while_in_use` may open a refused file for deletion, which the other port's own next
            // open need not share.
            Access::New | Access::NewShared | Access::ReadForeign => options.open(path),
            Access::Read | Access::Lock | Access::Probe => {
                while_in_use(&path, || options.open(&path))
            }
        }
    }

    pub(super) fn create(&self, name: &OsStr) -> io::Result<()> {
        fs::DirBuilder::new().create(self.path.join(name))
    }

    pub(super) fn rename(
        &self,
        name: &OsStr,
        parent: &Self,
        to: &OsStr,
        replace: bool,
    ) -> io::Result<()> {
        let source = self.path.join(name);
        let target = parent.path.join(to);
        if replace {
            // A virus scanner opens a file just made, and Windows moves none that it holds.
            return while_in_use(&target, || fs::rename(&source, &target));
        }
        while_in_use(&source, || match parent.probe(to) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                crate::windows::move_new(&source, &target)
            }
            Err(error) => Err(error),
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        })
    }

    /// Gives the file `name` the free name `to` in this folder, in one move that refuses a name
    /// another program took, as std's own rename does not. `false` says that Windows moved nothing,
    /// as while a virus scanner holds the file for longer than [`PATIENCE`].
    pub(super) fn publish(&self, name: &OsStr, to: &OsStr) -> io::Result<bool> {
        #[cfg(test)]
        if at(Step::RenameNew, Path::new(to)).is_err() {
            return Ok(false);
        }
        let source = self.path.join(name);
        let target = self.path.join(to);
        match while_in_use(&source, || crate::windows::move_new(&source, &target)) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
            // Whatever else is wrong stops the copy as well.
            Err(_) => Ok(false),
        }
    }

    pub(super) fn unlink(&self, name: &OsStr, directory: bool) -> io::Result<()> {
        let path = self.path.join(name);
        if directory {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        }
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        self.id().map(drop)
    }
}
