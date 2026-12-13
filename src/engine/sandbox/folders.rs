//! Decides which folders of the host the game gets.

use std::fs;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::path::{Component, Path, PathBuf};

use super::{Error, Sandbox};

/// Neither these nor anything in them may be given to the game: the kernel's and the system's own
/// files, and the sockets of the person's session.
const CLOSED: [&str; 7] = [
    "/dev",
    "/etc",
    "/proc",
    "/run",
    "/sys",
    "/tmp/.ICE-unix",
    "/tmp/.X11-unix",
];

/// Where desktops mount a person's drives, although it lies in `/run`.
const DRIVES: &str = "/run/media";

/// May not be given whole; a folder in them may.
const NOT_WHOLE: [&str; 2] = ["/usr", "/var"];

/// One file or folder that the game gets.
#[derive(Debug)]
pub(super) struct Mount {
    /// As the description spells it.
    pub(super) given: PathBuf,
    /// The same place without links.
    pub(super) real: PathBuf,
    pub(super) writable: bool,
}

impl Mount {
    fn new(path: &Path, writable: bool) -> Result<Self, Error> {
        refuse_unclear(path)?;
        let given = path.to_path_buf();
        match fs::canonicalize(path) {
            Ok(real) => Ok(Self {
                given,
                real,
                writable,
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Error::Missing(given)),
            Err(source) => Err(Error::Unreadable {
                path: given,
                source,
            }),
        }
    }

    /// Whether the way to this mount leads through `folder`. When the game may write there, it can
    /// put a link in the way, and the next start would follow that link to anywhere.
    fn leads_through(&self, folder: &Path) -> bool {
        self.given
            .ancestors()
            .filter_map(|step| fs::canonicalize(step).ok())
            .any(|step| step.starts_with(folder))
    }
}

/// The session's socket without links.
pub(super) fn wayland_socket(wayland: &Path) -> Result<PathBuf, Error> {
    refuse_unclear(wayland)?;
    let is_socket =
        |path: &PathBuf| fs::metadata(path).is_ok_and(|found| found.file_type().is_socket());
    fs::canonicalize(wayland)
        .ok()
        .filter(is_socket)
        .ok_or_else(|| Error::NoWaylandSocket(wayland.to_path_buf()))
}

/// Every mount of the description, a folder before what lies in it. `wayland` is the socket
/// without links.
pub(super) fn resolve(sandbox: &Sandbox, wayland: Option<&Path>) -> Result<Vec<Mount>, Error> {
    refuse_unclear(&sandbox.program)?;
    let mut mounts = vec![Mount::new(&sandbox.game, true)?];
    for path in &sandbox.read_only {
        mounts.push(Mount::new(path, false)?);
    }
    let fixed = 1..mounts.len();
    for folder in &sandbox.extra {
        mounts.push(Mount::new(&folder.path, folder.writable)?);
    }

    refuse_protected(sandbox, wayland, &mounts)?;
    for (index, writable) in mounts
        .iter()
        .enumerate()
        .filter(|(_, mount)| mount.writable)
    {
        let overlaps = |&(other_index, other): &(usize, &Mount)| {
            other_index != index
                && (other.leads_through(&writable.real)
                    || fixed.contains(&other_index) && writable.real.starts_with(&other.real))
        };
        if let Some((_, other)) = mounts.iter().enumerate().find(overlaps) {
            return Err(Error::Overlap {
                folder: writable.given.clone(),
                other: other.given.clone(),
            });
        }
    }
    mounts.sort_by_key(|mount| mount.real.components().count());
    Ok(mounts)
}

fn refuse_protected(
    sandbox: &Sandbox,
    wayland: Option<&Path>,
    mounts: &[Mount],
) -> Result<(), Error> {
    // The person's own come first: they say more about a folder that shows several of these.
    let not_whole = [sandbox.person_home.as_path()]
        .into_iter()
        .chain(wayland.and_then(Path::parent))
        .chain(NOT_WHOLE.map(Path::new))
        .map(|path| (path, false));
    let closed = [sandbox.config.as_path()]
        .into_iter()
        .chain(CLOSED.map(Path::new))
        .map(|path| (path, true));
    for (protected, closed) in not_whole.chain(closed) {
        // A relative path protects nothing: it would match no folder.
        refuse_unclear(protected)?;
        let real = without_links(protected);
        let shows =
            |mount: &&Mount| real.starts_with(&mount.real) || closed && lies_in(&mount.real, &real);
        if let Some(mount) = mounts.iter().find(shows) {
            return Err(Error::Protected {
                folder: mount.given.clone(),
                protected: protected.to_path_buf(),
            });
        }
    }
    Ok(())
}

fn refuse_unclear(path: &Path) -> Result<(), Error> {
    if path.is_absolute() && !path.components().any(|part| part == Component::ParentDir) {
        Ok(())
    } else {
        Err(Error::NotAFullPath(path.to_path_buf()))
    }
}

/// Whether `path` lies in the closed folder; a person's drive does not count as a part of `/run`.
fn lies_in(path: &Path, closed: &Path) -> bool {
    let on_a_drive = path.starts_with(DRIVES) && path != Path::new(DRIVES);
    path.starts_with(closed) && !(on_a_drive && Path::new(DRIVES).starts_with(closed))
}

/// Like [`fs::canonicalize`], for a path whose end may not exist yet.
fn without_links(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|start| {
            let rest = path.strip_prefix(start).ok()?;
            Some(fs::canonicalize(start).ok()?.join(rest))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_on_a_drive_escapes_the_closed_run_folder() {
        let verdicts = [
            ("/run/user/1000", "/run"),
            ("/run/media", "/run"),
            ("/run/mediator/disk", "/run"),
            ("/run/media/person/disk/title", "/run"),
            ("/run/media/person/config/state", "/run/media/person/config"),
            ("/mnt/title", "/run"),
        ]
        .map(|(path, closed)| lies_in(Path::new(path), Path::new(closed)));
        assert_eq!(verdicts, [true, true, true, false, true, false]);
    }
}
