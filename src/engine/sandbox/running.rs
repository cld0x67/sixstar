//! Holds a started sandbox.

use std::fs;
use std::io::{self, PipeReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, ExitStatus};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::Duration;

use keyutils::Keyring;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

use super::connection::Restricted;
use super::{Breach, Error, NotRestricted, PadWatch, WindowConnection};

/// How long the sandbox may take to stand. Long enough for a sleeping drive to spin up.
const PATIENCE: Duration = Duration::from_secs(60);

/// A started sandbox. Every process in it ends when this is dropped, and when the launcher ends in
/// any way.
#[derive(Debug)]
pub struct Running {
    /// The sandbox's process 1. The kernel ends every other process in there before this one is
    /// gone.
    init: Arc<OwnedFd>,
    /// Its number, valid while [`Self::try_wait`] gives `None`.
    pid: u32,
    ended: Arc<OnceLock<Result<ExitStatus, io::ErrorKind>>>,
    breach: Arc<OnceLock<Breach>>,
    window: WindowConnection,
}

impl Running {
    /// Bubblewrap ends when the thread that started it ends, so a thread of its own stays with it
    /// until then. `watch` guards the sandbox from before the program enters, and ends before the
    /// sandbox counts as ended.
    pub(super) fn start(
        command: Command,
        restricted: Option<Result<Restricted, NotRestricted>>,
        mut watch: Option<PadWatch>,
    ) -> Result<Self, Error> {
        let (restricted, window) = match restricted {
            Some(Ok(restricted)) => (Some(restricted), WindowConnection::Restricted),
            Some(Err(why)) => (None, WindowConnection::Plain(why)),
            None => (None, WindowConnection::None),
        };
        let ended = Arc::<OnceLock<_>>::default();
        let end = Arc::clone(&ended);
        let breach = Arc::<OnceLock<_>>::default();
        let guarded = Arc::clone(&breach);
        let (sender, started) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("sandbox".to_owned())
            .spawn(move || match launch(command, watch.as_mut(), guarded) {
                Ok((helper, init, pid)) => {
                    // The other side waits for the answer, so sending it cannot fail.
                    drop(sender.send(Ok((Arc::clone(&init), pid))));
                    let status = wait_for_all(helper, &init).map_err(|error| error.kind());
                    drop(watch);
                    // The socket's file is gone before the launcher learns of the end.
                    drop(restricted);
                    end.get_or_init(|| status);
                }
                Err(error) => {
                    drop(watch);
                    drop(restricted);
                    drop(sender.send(Err(error)));
                }
            })
            .map_err(Error::Start)?;
        let (init, pid) = started.recv().expect("the thread answers before it ends")?;
        Ok(Self {
            init,
            pid,
            ended,
            breach,
            window,
        })
    }

    /// Why the watch over the game's pads stopped the sandbox, if it did.
    #[must_use]
    pub fn breach(&self) -> Option<&Breach> {
        self.breach.get()
    }

    /// The process number of the sandbox's process 1, as the launcher's system sees it. Every
    /// other process of the sandbox descends from it.
    #[must_use]
    pub fn process_id(&self) -> u32 {
        self.pid
    }

    /// What connects the game's window to the desktop, for the launcher's own window to say.
    #[must_use]
    pub fn window(&self) -> &WindowConnection {
        &self.window
    }

    /// How the program ended, or `None` while the sandbox runs.
    #[must_use]
    pub fn try_wait(&self) -> Option<io::Result<ExitStatus>> {
        self.ended.get().map(|end| end.map_err(Into::into))
    }

    /// Waits for the program to end, and with it every process of the sandbox. A program that a
    /// signal ended gives the exit code 128 plus the signal's number.
    ///
    /// # Errors
    ///
    /// When the system lost the exit code. The sandbox has ended then too.
    pub fn wait(&self) -> io::Result<ExitStatus> {
        (*self.ended.wait()).map_err(Into::into)
    }

    /// Ends every process of the sandbox at once, whatever they do about signals.
    /// [`Self::wait`] returns when they are gone.
    ///
    /// # Errors
    ///
    /// When the kernel refuses the signal. A sandbox that has already ended is no error.
    pub fn stop(&self) -> io::Result<()> {
        match pidfd_send_signal(&self.init, Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Nobody is left to tell. The launcher's own end still ends the sandbox.
        drop(self.stop());
    }
}

fn launch(
    mut command: Command,
    watch: Option<&mut PadWatch>,
    breach: Arc<OnceLock<Breach>>,
) -> Result<(Child, Arc<OwnedFd>, u32), Error> {
    leave_the_keys_behind().map_err(Error::Start)?;
    let (gate, inner_gate) = UnixStream::pair().map_err(Error::Start)?;
    let (errors, inner_errors) = io::pipe().map_err(Error::Start)?;
    command
        .stdin(OwnedFd::from(inner_gate))
        .stderr(inner_errors);
    // Bubblewrap hands on every file it is started with. What the launcher and its libraries hold
    // open ends here, and `command` then gives the child its own files.
    close_fds::set_fds_cloexec_threadsafe(3, &[]);
    let mut helper = command.spawn().map_err(Error::Start)?;
    // Until these copies are closed, `gate` and `errors` never reach their end.
    drop(command);
    match open_gate(&helper, gate, watch, breach) {
        Ok((init, pid)) => Ok((helper, init, pid)),
        Err(error) => Err(give_up(&mut helper, &error, errors)),
    }
}

/// Keys of the person's session (logins, mounted drives, encrypted folders) cross into any child:
/// no namespace holds them back (measured 2026-12-10 on Linux 7.3.8). This thread, and so the
/// child, gets an empty ring instead.
fn leave_the_keys_behind() -> io::Result<()> {
    match Keyring::join_anonymous_session() {
        Ok(_) => Ok(()),
        // A kernel without keys.
        Err(error) if error.0 == Errno::NOSYS.raw_os_error() => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Waits until the sandbox stands, hands it to the watch, then lets the program in.
fn open_gate(
    helper: &Child,
    mut gate: UnixStream,
    watch: Option<&mut PadWatch>,
    breach: Arc<OnceLock<Breach>>,
) -> io::Result<(Arc<OwnedFd>, u32)> {
    gate.set_read_timeout(Some(PATIENCE))?;
    gate.read_exact(&mut [0])?;
    // The sandbox waits for the answer below, so its process 1 is alive and the number is still its
    // own.
    let helper = helper.id();
    let children = fs::read_to_string(format!("/proc/{helper}/task/{helper}/children"))?;
    let init = children
        .split_whitespace()
        .next()
        .and_then(|number| Pid::from_raw(number.parse().ok()?))
        .ok_or_else(|| io::Error::other("bubblewrap has no child process"))?;
    let pid = init.as_raw_pid().unsigned_abs();
    let init = Arc::new(pidfd_open(init, PidfdFlags::empty())?);
    if let Some(watch) = watch {
        watch.guard(Arc::clone(&init), breach)?;
    }
    gate.write_all(b"\n")?;
    Ok((init, pid))
}

/// Bubblewrap itself can end before the last process of the sandbox: it only waits for the exit
/// code.
fn wait_for_all(mut helper: Child, init: &OwnedFd) -> io::Result<ExitStatus> {
    let status = helper.wait();
    let mut gone = [PollFd::new(init, PollFlags::IN)];
    loop {
        match poll(&mut gone, None) {
            Ok(_) => return status,
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

fn give_up(helper: &mut Child, error: &io::Error, mut errors: PipeReader) -> Error {
    let mut words = Vec::new();
    let ended = helper
        .kill()
        .and_then(|()| helper.wait())
        .and_then(|_| errors.read_to_end(&mut words));
    let words = String::from_utf8_lossy(&words);
    let message = match (words.trim(), ended) {
        ("", Ok(_)) => error.to_string(),
        ("", Err(ended)) => format!("{error}, then {ended}"),
        (words, _) => words.to_owned(),
    };
    Error::Setup { message }
}
