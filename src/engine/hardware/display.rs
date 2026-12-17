//! The size of the display the game is shown on: the current mode of the session's largest Wayland
//! output. A session whose socket says nothing in time says nothing.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};

use crate::engine::list::Size;

/// How long the compositor gets for the whole question; one that is not busy needs milliseconds.
const PATIENCE: Duration = Duration::from_millis(500);
/// The version of `wl_output` this reads; nothing after the fourth says a mode.
const OUTPUT_VERSION: u32 = 4;
/// How many answers the question takes: the first brings the outputs, which are bound as it is
/// read, and the second their modes.
const ANSWERS: u32 = 2;

/// The largest output's current mode, in pixels; `None` where no output answers in time.
pub(super) fn size(socket: &Path) -> Option<Size> {
    let deadline = Instant::now() + PATIENCE;
    let mut asked = Asked::connect(socket, deadline).ok()?;
    for _ in 0..ANSWERS {
        asked.wait_for_answer().ok()?;
    }
    asked.largest()
}

/// The connection of this question. The crate's own way to wait for an answer has no time limit.
struct Asked {
    connection: Connection,
    queue: EventQueue<Modes>,
    modes: Modes,
    deadline: Instant,
}

#[derive(Default)]
struct Modes {
    /// The outputs, kept so that their events reach this question.
    outputs: Vec<WlOutput>,
    /// The current mode of each output, in pixels.
    current: Vec<(i32, i32)>,
    /// Whether the last `sync` was answered.
    is_complete: bool,
}

impl Asked {
    fn connect(socket: &Path, deadline: Instant) -> io::Result<Self> {
        let connection =
            Connection::from_socket(UnixStream::connect(socket)?).map_err(io::Error::other)?;
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        Ok(Self {
            connection,
            queue,
            modes: Modes::default(),
            deadline,
        })
    }

    /// Returns once the compositor has worked through all requests sent so far.
    fn wait_for_answer(&mut self) -> io::Result<()> {
        self.modes.is_complete = false;
        self.connection.display().sync(&self.queue.handle(), ());
        loop {
            self.queue
                .dispatch_pending(&mut self.modes)
                .map_err(io::Error::other)?;
            if self.modes.is_complete {
                return Ok(());
            }
            self.queue.flush().map_err(io::Error::other)?;
            let left = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(unanswered)?;
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let left = Timespec::try_from(left).map_err(io::Error::other)?;
            let mut answer = [PollFd::from_borrowed_fd(
                guard.connection_fd(),
                PollFlags::IN,
            )];
            match poll(&mut answer, Some(&left)) {
                Ok(0) => return Err(unanswered()),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(error) => return Err(io::Error::from(error)),
            }
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }

    fn largest(&self) -> Option<Size> {
        let (width, height) = self
            .modes
            .current
            .iter()
            .copied()
            .filter(|&(width, height)| width > 0 && height > 0)
            .max_by_key(|&(width, height)| i64::from(width) * i64::from(height))?;
        Some(Size {
            width: width as u32,
            height: height as u32,
        })
    }
}

fn unanswered() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the compositor did not answer")
}

impl Dispatch<WlRegistry, ()> for Modes {
    fn event(
        state: &mut Self,
        proxy: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        qhandle: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
            && interface == WlOutput::interface().name
        {
            state
                .outputs
                .push(proxy.bind(name, version.min(OUTPUT_VERSION), qhandle, ()));
        }
    }
}

impl Dispatch<WlOutput, ()> for Modes {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Mode {
            flags,
            width,
            height,
            ..
        } = event
            && flags
                .into_result()
                .is_ok_and(|flags| flags.contains(wl_output::Mode::Current))
        {
            state.current.push((width, height));
        }
    }
}

impl Dispatch<WlCallback, ()> for Modes {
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

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    use tempfile::TempDir;

    use super::{PATIENCE, size};

    /// A socket that takes the connection and says nothing: the question ends by its patience,
    /// well within a second, and nothing stays behind.
    #[test]
    fn a_compositor_that_never_answers_leaves_the_display_absent_within_a_second() {
        let folder = TempDir::with_prefix("display").expect("a folder for the test");
        let socket = folder.path().join("wayland-9");
        let _silent = UnixListener::bind(&socket).expect("listen");
        let started = Instant::now();
        assert_eq!(size(&socket), None);
        let took = started.elapsed();
        assert!(
            took >= PATIENCE / 2,
            "{took:?}: the question was not asked on the socket"
        );
        assert!(took < super::Duration::from_secs(1), "{took:?}");
    }

    /// No socket at all is no display either.
    #[test]
    fn a_socket_that_is_not_there_leaves_the_display_absent() {
        let folder = TempDir::with_prefix("display").expect("a folder for the test");
        assert_eq!(size(&folder.path().join("wayland-9")), None);
    }
}
