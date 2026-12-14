//! Asks the compositor for a connection with fewer rights than other programs have.

use std::fs;
use std::io::{self, ErrorKind, PipeWriter};
use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use tempfile::TempPath;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle, delegate_noop,
};
use wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1;
use wayland_protocols::wp::security_context::v1::client::wp_security_context_v1::WpSecurityContextV1;

/// How long the compositor may take for all of it. One that is busy needs far less.
const PATIENCE: Duration = Duration::from_secs(5);

/// How the compositor knows this sandbox and what runs in it.
const NAME: &str = "io.github.uwuclxdy.sixstar";

/// What a restricted connection must not offer: the interfaces of KWin, Hyprland and the
/// compositors built on wlroots that type or read keys, record the screen or read the clipboard
/// unasked, and the one that makes further connections.
const DANGEROUS: [&str; 16] = [
    "ext_data_control_manager_v1",
    "ext_image_copy_capture_manager_v1",
    "hyprland_input_capture_manager_v1",
    "hyprland_toplevel_export_manager_v1",
    "org_kde_kwin_fake_input",
    "org_kde_kwin_remote_access_manager",
    "wp_security_context_manager_v1",
    "xx_input_method_manager_v2",
    "zkde_screencast_unstable_v1",
    "zwlr_data_control_manager_v1",
    "zwlr_export_dmabuf_manager_v1",
    "zwlr_screencopy_manager_v1",
    "zwlr_virtual_pointer_manager_v1",
    "zwp_input_method_manager_v2",
    "zwp_input_method_v1",
    "zwp_virtual_keyboard_manager_v1",
];

/// What connects the game's window to the person's desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowConnection {
    /// One made for this run. The compositor offers the game nothing on it that types keys, records
    /// the screen or reads the clipboard unasked.
    Restricted,
    /// The one that every program of the person has. On some desktops the game can type keys,
    /// record the screen or read the clipboard through it.
    Plain(NotRestricted),
    /// The description gave no Wayland socket: the program can open no window.
    None,
}

/// Why the game's window has the plain connection.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotRestricted {
    #[error("the desktop offers no restricted connection")]
    NotOffered,
    #[error("the desktop's restricted connection still offers {0}")]
    StillOffers(String),
    #[error("the desktop gave no answer about a restricted connection")]
    NoAnswer,
    #[error("no restricted connection could be made: {message}")]
    Refused { message: String },
}

impl From<io::Error> for NotRestricted {
    fn from(error: io::Error) -> Self {
        Self::Refused {
            message: error.to_string(),
        }
    }
}

impl From<WaylandError> for NotRestricted {
    fn from(error: WaylandError) -> Self {
        Self::Refused {
            message: error.to_string(),
        }
    }
}

impl From<DispatchError> for NotRestricted {
    fn from(error: DispatchError) -> Self {
        Self::Refused {
            message: error.to_string(),
        }
    }
}

/// A socket on which the compositor takes programs with fewer rights, for as long as the sandbox
/// runs.
#[derive(Debug)]
pub(super) struct Restricted {
    /// The file stays while the sandbox runs: Proton's container binds the socket again by its name
    /// inside, and a bind from a socket whose file is gone fails. A launcher that is killed leaves
    /// it; the next start takes it away.
    pub(super) socket: TempPath,
    /// The compositor takes programs until this is closed.
    _open: PipeWriter,
}

/// How the sockets of the restricted connections begin.
const PREFIX: &str = ".sixstar-";

/// Makes the socket beside the plain one, `wayland`: the game gets no folder that shows it.
pub(super) fn restrict(wayland: &Path) -> Result<Restricted, NotRestricted> {
    let deadline = Instant::now() + PATIENCE;
    let mut plain = Compositor::connect(wayland, deadline)?;
    let &(number, _) = plain
        .offered
        .globals
        .iter()
        .find(|(_, interface)| interface == WpSecurityContextManagerV1::interface().name)
        .ok_or(NotRestricted::NotOffered)?;

    let folder = wayland.parent().unwrap_or(wayland);
    take_away_deserted(folder);
    let (listener, socket) = tempfile::Builder::new()
        .prefix(PREFIX)
        .make_in(folder, |path| UnixListener::bind(path))?
        .into_parts();
    let (end, open) = io::pipe()?;
    let queue = plain.queue.handle();
    let manager: WpSecurityContextManagerV1 = plain.registry.bind(number, 1, &queue, ());
    let context = manager.create_listener(listener.as_fd(), end.as_fd(), &queue, ());
    context.set_sandbox_engine(NAME.to_owned());
    context.set_app_id(NAME.to_owned());
    context.commit();
    plain.wait_for_answer()?;
    // The compositor has its own copies. While these are open, a program could connect although
    // nobody answers.
    drop((plain, listener, end));

    let offered = Compositor::connect(&socket, deadline)?.offered;
    match offered
        .globals
        .into_iter()
        .find(|(_, interface)| DANGEROUS.contains(&interface.as_str()))
    {
        Some((_, interface)) => Err(NotRestricted::StillOffers(interface)),
        None => Ok(Restricted {
            socket,
            _open: open,
        }),
    }
}

/// Takes away the sockets that killed launchers left in `folder`: those of this launcher's name
/// that nobody listens on any more. One that cannot be taken away costs nothing and goes with the
/// session's folder.
fn take_away_deserted(folder: &Path) {
    let Ok(entries) = folder.read_dir() else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let is_ours = entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(PREFIX.as_bytes());
        let is_socket = entry.file_type().is_ok_and(|kind| kind.is_socket());
        let path = entry.path();
        if is_ours && is_socket && is_deserted(&path) {
            drop(fs::remove_file(path));
        }
    }
}

/// Whether the socket refuses programs. A socket with a listener that is too busy to take one more
/// is not deserted: the question does not wait for it.
fn is_deserted(socket: &Path) -> bool {
    let Ok(address) = SocketAddrUnix::new(socket) else {
        return false;
    };
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)
        .is_ok_and(|asking| connect(asking, &address) == Err(Errno::CONNREFUSED))
}

/// A connection of the launcher's own. The crate's way to wait for an answer has no time limit.
struct Compositor {
    connection: Connection,
    queue: EventQueue<Offered>,
    registry: WlRegistry,
    offered: Offered,
    deadline: Instant,
}

impl Compositor {
    /// Connects and asks for everything that is offered.
    fn connect(socket: &Path, deadline: Instant) -> Result<Self, NotRestricted> {
        let connection =
            Connection::from_socket(UnixStream::connect(socket)?).map_err(io::Error::other)?;
        let queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        let mut compositor = Self {
            connection,
            queue,
            registry,
            offered: Offered::default(),
            deadline,
        };
        compositor.wait_for_answer()?;
        Ok(compositor)
    }

    /// Returns once the compositor has worked through all requests.
    fn wait_for_answer(&mut self) -> Result<(), NotRestricted> {
        self.offered.is_complete = false;
        self.connection.display().sync(&self.queue.handle(), ());
        loop {
            self.queue.dispatch_pending(&mut self.offered)?;
            if self.offered.is_complete {
                return Ok(());
            }
            self.queue.flush()?;
            let left = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or(NotRestricted::NoAnswer)?;
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let left = Timespec::try_from(left).map_err(io::Error::other)?;
            let mut answer = [PollFd::from_borrowed_fd(
                guard.connection_fd(),
                PollFlags::IN,
            )];
            match poll(&mut answer, Some(&left)) {
                Ok(0) => return Err(NotRestricted::NoAnswer),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(error) => return Err(io::Error::from(error).into()),
            }
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

#[derive(Debug, Default)]
struct Offered {
    /// The number and the interface of each.
    globals: Vec<(u32, String)>,
    is_complete: bool,
}

impl Dispatch<WlRegistry, ()> for Offered {
    fn event(
        state: &mut Self,
        _: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            state.globals.push((name, interface));
        }
    }
}

impl Dispatch<WlCallback, ()> for Offered {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.is_complete = true;
    }
}

delegate_noop!(Offered: WpSecurityContextManagerV1);
delegate_noop!(Offered: WpSecurityContextV1);
