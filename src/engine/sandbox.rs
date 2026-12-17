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
mod input_id;
mod pad_watch;
mod running;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal};
use std::os::fd::{OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use connection::{NotRestricted, WindowConnection};
pub use controllers::{Devices, InputNode, SteamLists, VirtualPad, select as select_controllers};
pub use error::Error;
pub use folders::check_extra;
pub use pad_watch::{Breach, PadWatch, WatchError};
pub use running::Running;

/// Where distributions install bubblewrap. `PATH` is not searched: the person may have made one of
/// its folders writable for the game, which could then leave a bubblewrap of its own there.
const BUBBLEWRAP: [&str; 2] = ["/usr/bin/bwrap", "/usr/local/bin/bwrap"];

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

/// What runs, and everything it may reach. A path here is a full path on the host, and the game
/// finds it under the same name.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// The real home. The game never sees it, and no folder below may hold it.
    pub person_home: PathBuf,
    /// The launcher's settings. No folder below may hold it or lie in it.
    pub config: PathBuf,
    /// The one folder the game always may write; its `HOME` is the folder `home` in there.
    pub game: PathBuf,
    /// Tools, the original game folder and the exe: never written. Links in `game` that point into
    /// them work.
    pub read_only: Vec<PathBuf>,
    /// The folders the person added.
    pub extra: Vec<ExtraFolder>,
    /// The gamepad input nodes the Controllers switch gives the game, chosen by the
    /// [`PadWatch`] that [`Self::start_watched`] gets.
    pub controllers: Vec<InputNode>,
    /// The socket of the person's Wayland session. A program that opens no window, such as one
    /// that prepares the game's Windows folder, gets none.
    pub wayland: Option<PathBuf>,
    /// The desktop's own sound server, for a program that reaches it in place of a sound system
    /// the sandbox runs itself; `None` shows none of it.
    pub sound_server: Option<SoundServer>,
    /// Variables for the game. One that is not on the sandbox's list is refused.
    pub environment: Vec<(OsString, OsString)>,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraFolder {
    pub path: PathBuf,
    pub writable: bool,
}

/// The sockets of the desktop's own sound server: each one shown alone, where the desktop's
/// programs look for it inside, and nothing else of the folder it lies in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SoundServer {
    /// PipeWire's socket.
    pub pipewire: Option<PathBuf>,
    /// The PulseAudio socket, which PipeWire also provides.
    pub pulse: Option<PathBuf>,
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
    /// The gamepad nodes, the folders, variables, the sound server's sockets and `output` are
    /// judged first, then [`check`] runs. After any error nothing of the game has run and nothing
    /// on the disk has changed. A description with gamepad nodes starts only through
    /// [`Self::start_watched`]: here it is [`Error::Unwatched`].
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
    /// program enters until the sandbox ends, a node that takes the device number of one of them
    /// and is no gamepad stops the sandbox, and [`Running::breach`] says why. Without gamepad
    /// nodes the watch ends at once.
    ///
    /// # Errors
    ///
    /// As [`Self::start`]; [`Error::Unwatched`] when a gamepad node is not of `watch`'s choice.
    pub fn start_watched(
        &self,
        output: impl Into<OwnedFd>,
        descriptors: Vec<(RawFd, OwnedFd)>,
        mut watch: PadWatch,
    ) -> Result<Running, Error> {
        if self.controllers.is_empty() {
            return self.start_guarded(output, descriptors, None);
        }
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
        let judged = self.judge()?;
        let bubblewrap = usable_bubblewrap()?;
        let restricted = judged.wayland.as_deref().map(connection::restrict);
        let socket = match (&restricted, &judged.wayland) {
            (Some(Ok(restricted)), _) => Some(restricted.socket.as_ref()),
            (_, wayland) => wayland.as_deref(),
        };
        let mut command = helper(bubblewrap);
        judged
            .add(&mut command, self, socket, descriptors)
            .map_err(Error::Start)?;
        command.stdout(output);
        Running::start(command, restricted, watch)
    }

    /// What [`Self::start`] gives bubblewrap, with the Wayland socket the description names where
    /// a start may give a restricted connection's socket in its place. Starts nothing.
    ///
    /// # Errors
    ///
    /// What [`Self::start`] finds wrong with the description before it tries the sandbox.
    pub fn bubblewrap_arguments(&self) -> Result<Vec<OsString>, Error> {
        let judged = self.judge()?;
        let mut command = helper(Path::new(BUBBLEWRAP[0]));
        judged
            .add(&mut command, self, judged.wayland.as_deref(), Vec::new())
            .map_err(Error::Start)?;
        Ok(command.get_args().map(OsStr::to_owned).collect())
    }

    /// The paths of the description without links, each judged as the sandbox takes it.
    fn judge(&self) -> Result<Judged, Error> {
        let wayland = self
            .wayland
            .as_deref()
            .map(folders::wayland_socket)
            .transpose()?;
        let mounts = folders::resolve(self, wayland.as_deref())?;
        let environment = environment::build(self)?;
        let sound_server = self
            .sound_server
            .as_ref()
            .map(|server| -> Result<SoundServer, Error> {
                let socket = |path: Option<&Path>| path.map(folders::sound_socket).transpose();
                Ok(SoundServer {
                    pipewire: socket(server.pipewire.as_deref())?,
                    pulse: socket(server.pulse.as_deref())?,
                })
            })
            .transpose()?;
        Ok(Judged {
            wayland,
            mounts,
            environment,
            sound_server,
        })
    }
}

/// A description's paths without links, which bubblewrap is given.
struct Judged {
    wayland: Option<PathBuf>,
    mounts: Vec<folders::Mount>,
    environment: BTreeMap<OsString, OsString>,
    sound_server: Option<SoundServer>,
}

impl Judged {
    /// Adds what bubblewrap is given, with `wayland` as the game's window socket.
    fn add(
        &self,
        command: &mut Command,
        sandbox: &Sandbox,
        wayland: Option<&Path>,
        descriptors: Vec<(RawFd, OwnedFd)>,
    ) -> io::Result<()> {
        arguments::add(
            command,
            sandbox,
            wayland,
            self.sound_server.as_ref(),
            &self.mounts,
            &self.environment,
            descriptors,
        )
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
    let bubblewrap = BUBBLEWRAP
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .ok_or(Error::BubblewrapMissing)?;
    // One inside the other, as Proton's container will be: Ubuntu's AppArmor rule can allow the
    // first and still refuse the second.
    let trial = helper(bubblewrap)
        .args(["--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev"])
        .arg(bubblewrap)
        .args(["--unshare-user", "--unshare-pid"])
        .args(["--ro-bind", "/", "/", "--proc", "/proc", "/usr/bin/true"])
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
