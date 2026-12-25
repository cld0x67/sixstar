//! Runs the game where it reaches its own folders, the graphics card and a window, and nothing
//! else of the person's computer.
//!
//! The game is untrusted and Wine is no security boundary: its drive `Z:` is every file it can see,
//! and a Windows program can make Linux system calls. [`Sandbox`] says what the game may reach,
//! [`Sandbox::start`] gives that to bubblewrap, and [`Running`] watches and stops the result.

mod arguments;
mod connection;
mod controllers;
mod environment;
mod error;
mod folders;
mod hid;
mod input_id;
mod pad_watch;
mod running;

use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::os::fd::{OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use connection::{NotRestricted, WindowConnection};
pub use controllers::{
    Devices, InputNode, RawNodes, SteamLists, Sysfs, VirtualPad, select as select_controllers,
};
pub use error::Error;
pub use folders::{check_extra, check_extra_colons};
pub use hid::RawEntry;
pub use pad_watch::{Breach, PadWatch, WatchError};
pub use running::Running;

use crate::engine::list::Overrides;

/// Where programs are found, on the computer and inside the sandbox: the distributions' own folders,
/// and those NixOS and Guix keep a system's programs in.
pub(crate) const PROGRAM_FOLDERS: [&str; 5] = [
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/run/current-system/sw/bin",
    "/run/current-system/profile/bin",
];

/// Where distributions install bubblewrap, including NixOS's and Guix's system folders. `PATH` is
/// not searched: the person may have made one of its folders writable for the game, which could
/// then leave a bubblewrap of its own there.
const BUBBLEWRAP: [&str; 4] = [
    "/usr/bin/bwrap",
    "/usr/local/bin/bwrap",
    "/run/current-system/sw/bin/bwrap",
    "/run/current-system/profile/bin/bwrap",
];

/// Namespaces of its own for every run. `--disable-userns` must stay away: Proton starts a container
/// inside this one.
const NAMESPACES: [&str; 7] = [
    "--unshare-user",
    "--unshare-ipc",
    "--unshare-pid",
    "--unshare-net",
    "--unshare-uts",
    "--unshare-cgroup-try",
    "--die-with-parent",
];

/// The active private set and all the data folders left behind by earlier choices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveMounts {
    pub private: Option<PathBuf>,
    pub other_data_folders: Vec<PathBuf>,
}

/// What runs, and everything it may reach. A path here is a full path on the host, and the game
/// finds it under the same name.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// The real home. The game never sees it, and no folder below may hold it.
    pub person_home: PathBuf,
    /// The launcher's settings. No folder below may hold it or lie in it.
    pub config: PathBuf,
    /// The game can write here, except for the shared data hidden during a private run.
    pub game: PathBuf,
    /// No user-supplied extra grants access to the private set or its store.
    pub saves: SaveMounts,
    /// Tools, the original game folder and the exe: never written. Links in `game` that point into
    /// them work.
    pub read_only: Vec<PathBuf>,
    /// The folders the person added.
    pub extra: Vec<ExtraFolder>,
    /// The gamepad nodes the Controllers switch gives the game, chosen by the [`PadWatch`] that
    /// [`Self::start_watched`] gets.
    pub controllers: Vec<InputNode>,
    /// The socket of the person's Wayland session. A program that opens no window, such as one
    /// that prepares the game's Windows folder, gets none.
    pub wayland: Option<PathBuf>,
    /// Variables for the game. One that is not on the sandbox's list is refused, unless the lists
    /// are off.
    pub environment: Vec<(OsString, OsString)>,
    /// Whether the lists are off for this start.
    pub overrides: Overrides,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraFolder {
    pub path: PathBuf,
    pub writable: bool,
}

impl Sandbox {
    /// Starts the program, with `game` as its working folder and nothing on its standard input.
    /// Blocks until the sandbox stands.
    ///
    /// The game's window gets a restricted connection to the desktop where that makes one, and the
    /// plain one elsewhere: [`Running::window`] tells which.
    ///
    /// What the program prints goes to `output`. The program can also read that file and empty it,
    /// so it is a pipe or a file that holds nothing else.
    ///
    /// # Errors
    ///
    /// The gamepad nodes, the folders, variables and `output` are judged first, then [`check`]
    /// runs. After any error nothing of the game has run and nothing on the disk has changed. A
    /// description with gamepad nodes starts only through [`Self::start_watched`]: here it is
    /// [`Error::Unwatched`].
    pub fn start(&self, output: impl Into<OwnedFd>) -> Result<Running, Error> {
        self.start_with(output, Vec::new())
    }

    /// [`Self::start`], and the program also gets `descriptors`, each under its number. The
    /// numbers 0 to 2 and from 10 up are the sandbox's own.
    ///
    /// # Errors
    ///
    /// As [`Self::start`].
    pub fn start_with(
        &self,
        output: impl Into<OwnedFd>,
        descriptors: Vec<(RawFd, OwnedFd)>,
    ) -> Result<Running, Error> {
        self.start_guarded(output, descriptors, None)
    }

    /// [`Self::start_with`] for a description whose gamepad nodes `watch` chose: from before the
    /// program enters until the sandbox ends, a device that takes the number of one of them and is
    /// no gamepad stops the sandbox, and [`Running::breach`] says why. Without gamepad nodes the
    /// watch ends at once.
    ///
    /// # Errors
    ///
    /// As [`Self::start`]; [`Error::Node`] for a gamepad node whose paths lead elsewhere than to
    /// one, and [`Error::Unwatched`] for one that is not of `watch`'s choice.
    pub fn start_watched(
        &self,
        output: impl Into<OwnedFd>,
        descriptors: Vec<(RawFd, OwnedFd)>,
        mut watch: PadWatch,
    ) -> Result<Running, Error> {
        if self.controllers.is_empty() {
            return self.start_guarded(output, descriptors, None);
        }
        controllers::check(&self.controllers)?;
        watch.keep(&self.controllers)?;
        self.start_guarded(output, descriptors, Some(watch))
    }

    fn start_guarded(
        &self,
        output: impl Into<OwnedFd>,
        descriptors: Vec<(RawFd, OwnedFd)>,
        watch: Option<PadWatch>,
    ) -> Result<Running, Error> {
        if watch.is_none() && !self.controllers.is_empty() {
            return Err(Error::Unwatched);
        }
        let output = output.into();
        if output.is_terminal() {
            return Err(Error::OutputIsATerminal);
        }
        let wayland = self
            .wayland
            .as_deref()
            .map(folders::wayland_socket)
            .transpose()?;
        let mounts = folders::resolve(self, wayland.as_deref())?;
        let environment = environment::build(self)?;
        let bubblewrap = usable_bubblewrap()?;
        let restricted = wayland.as_deref().map(connection::restrict);
        let socket = match (&restricted, &wayland) {
            (Some(Ok(restricted)), _) => Some(restricted.socket.as_ref()),
            (_, wayland) => wayland.as_deref(),
        };
        let mut command = helper(bubblewrap);
        arguments::add(
            &mut command,
            self,
            socket,
            &mounts,
            &environment,
            descriptors,
        )
        .map_err(Error::Start)?;
        command.stdout(output);
        Running::start(command, restricted, watch)
    }
}

/// Whether this system can hold the sandbox, found out by making an empty one.
///
/// # Errors
///
/// [`Error::BubblewrapMissing`] or [`Error::NamespacesForbidden`], whichever of the two it is.
pub fn check() -> Result<(), Error> {
    usable_bubblewrap().map(drop)
}

fn usable_bubblewrap() -> Result<&'static Path, Error> {
    let bubblewrap = bubblewrap_path(Path::new("/")).ok_or(Error::BubblewrapMissing)?;
    // One inside the other, as Proton's container will be: Ubuntu's AppArmor rule can allow the
    // first and still refuse the second. Bubblewrap itself is the innermost program: a system
    // such as NixOS or Guix has no `/usr/bin/true`, and its own path is always there.
    let trial = helper(bubblewrap)
        .args(["--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev"])
        .arg(bubblewrap)
        .args(["--unshare-user", "--unshare-pid"])
        .args(["--ro-bind", "/", "/", "--proc", "/proc"])
        .arg(bubblewrap)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(Error::Start)?;
    if trial.status.success() {
        return Ok(bubblewrap);
    }
    let words = String::from_utf8_lossy(&trial.stderr);
    Err(Error::NamespacesForbidden {
        message: match words.trim() {
            "" => trial.status.to_string(),
            words => words.to_owned(),
        },
    })
}

/// The bubblewrap first found under `root`, in [`BUBBLEWRAP`]'s order.
fn bubblewrap_path(root: &Path) -> Option<&'static Path> {
    BUBBLEWRAP.iter().map(Path::new).find(|path| {
        path.strip_prefix("/")
            .is_ok_and(|relative| root.join(relative).is_file())
    })
}

/// Bubblewrap with an empty environment of its own: the game can read that of the process that
/// stays with it as its process 1.
fn helper(bubblewrap: &Path) -> Command {
    let mut command = Command::new(bubblewrap);
    command.env_clear().current_dir("/").args(NAMESPACES);
    command
}

/// Reads a folder's names in a fixed order; a folder that is not there has none.
fn names(folder: &Path) -> io::Result<Vec<OsString>> {
    let entries = match folder.read_dir() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut names = entries
        .map(|entry| Ok(entry?.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::bubblewrap_path;

    #[test]
    fn bubblewrap_is_found_in_each_systems_own_folders() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        assert_eq!(bubblewrap_path(&root), None);
        for (folder, expected) in [
            (
                "run/current-system/profile/bin",
                "/run/current-system/profile/bin/bwrap",
            ),
            (
                "run/current-system/sw/bin",
                "/run/current-system/sw/bin/bwrap",
            ),
            ("usr/local/bin", "/usr/local/bin/bwrap"),
            ("usr/bin", "/usr/bin/bwrap"),
        ] {
            let path = root.join(folder);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("bwrap"), b"").unwrap();
            assert_eq!(
                bubblewrap_path(&root),
                Some(std::path::Path::new(expected)),
                "{folder}"
            );
        }
    }
}
