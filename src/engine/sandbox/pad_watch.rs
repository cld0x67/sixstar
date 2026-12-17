//! Stops a sandboxed game when a device that is no gamepad takes the device number of a pad the
//! game was given.
//!
//! The sandbox binds each pad's node by its path, and an open of that node finds the device by its
//! number. When a pad leaves, the kernel frees its number whoever holds the node open, and gives the
//! lowest free one to the next input device (linux 7.3 `drivers/input/evdev.c` `evdev_disconnect`,
//! `drivers/input/input.c` `input_get_new_minor`), so a keyboard that arrives later can be read
//! through the pad's old path. The watch follows the host's own events: the kernel's new node in
//! `<dev>/input`, and udev's entry for it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, PipeReader, PipeWriter};
use std::mem::{self, MaybeUninit};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;
use rustix::process::{Signal, pidfd_send_signal};

use super::Error;
use super::controllers::{self, Devices, InputNode, Number, Pad};

/// How long a node that took a passed pad's number may go without udev's marks before the game is
/// stopped. udev writes them within milliseconds; with the stop itself this stays within 2 s of the
/// node's appearance.
const PATIENCE: Duration = Duration::from_secs(1);
/// How soon the watch looks again for the number of a node whose `/sys` entry is not there yet.
const LOOK_AGAIN: Duration = Duration::from_millis(20);
/// Room for many events at once: each takes 16 bytes and its name.
const EVENTS: usize = 4096;

/// Why the watch stopped the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Breach {
    /// A node that the choice of pads would not have given the game took the device number of one
    /// it was given: a keyboard, a mouse, or a device whose marks did not come in time. `node` is
    /// its path on the host.
    Taken { node: PathBuf },
    /// The watch lost sight of the host's input devices, so it could no longer tell.
    Lost,
}

/// The watch could not begin; the game then gets no pad.
#[derive(Debug, thiserror::Error)]
#[error("the input devices cannot be watched: {0}")]
pub struct WatchError(#[from] io::Error);

/// The host's input devices, watched from before the pads are chosen until the sandbox that got
/// them ends. Dropping it ends the watch.
#[derive(Debug)]
pub struct PadWatch {
    devices: Devices,
    /// The pads chosen under this watch; once the sandbox starts, those it gives the game.
    pads: Vec<Pad>,
    /// Hands the watch's thread the sandbox it guards.
    guard: Option<mpsc::SyncSender<Target>>,
    /// Ends the thread when it closes.
    quit: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

/// The sandbox a watch guards.
struct Target {
    /// Its process 1.
    init: Arc<OwnedFd>,
    pads: Vec<Pad>,
    breach: Arc<OnceLock<Breach>>,
}

/// What the watch's thread reads.
struct Watched {
    inotify: OwnedFd,
    input: i32,
    udev: i32,
    /// The parents of the two watched folders, and the names of their entries: a folder whose
    /// child the sandbox has bound stays alive after `rmdir`, so its own watch sees no
    /// `DELETE_SELF`; the parent's `DELETE` or `MOVED_FROM` names the entry going.
    input_parent: i32,
    udev_parent: i32,
    input_name: OsString,
    udev_name: OsString,
    devices: Devices,
    quit: PipeReader,
}

/// A node that appeared in `<dev>/input` and is not settled yet.
struct Newcomer {
    name: OsString,
    seen: Instant,
    number: Option<Number>,
    /// The numbers whose udev entry was written since the node appeared: only those can hold its
    /// own marks.
    written: Vec<Number>,
}

enum Settled {
    Harmless,
    Breach,
    Open,
}

impl PadWatch {
    /// Begins watching the input devices of `devices`. Choose the pads with [`Self::select`] after
    /// it, so that no change between the choice and the game's end goes unseen.
    ///
    /// # Errors
    ///
    /// When the system refuses the watch or its thread.
    pub fn begin(devices: &Devices) -> Result<Self, WatchError> {
        let inotify =
            inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).map_err(io::Error::from)?;
        let gone = WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF | WatchFlags::ONLYDIR;
        let input = inotify::add_watch(
            &inotify,
            devices.dev.join("input"),
            WatchFlags::CREATE | WatchFlags::MOVED_TO | gone,
        )
        .map_err(io::Error::from)?;
        let udev = inotify::add_watch(
            &inotify,
            &devices.udev,
            WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | gone,
        )
        .map_err(io::Error::from)?;
        let udev_name = devices
            .udev
            .file_name()
            .ok_or_else(|| io::Error::other("the udev data folder has no name"))?
            .to_owned();
        let udev_parent = devices
            .udev
            .parent()
            .ok_or_else(|| io::Error::other("the udev data folder has no parent"))?;
        let entry_gone = WatchFlags::DELETE | WatchFlags::MOVED_FROM | gone;
        let input_parent =
            inotify::add_watch(&inotify, &devices.dev, entry_gone).map_err(io::Error::from)?;
        let udev_parent =
            inotify::add_watch(&inotify, udev_parent, entry_gone).map_err(io::Error::from)?;
        let (quit_reader, quit) = io::pipe()?;
        let (guard, guarded) = mpsc::sync_channel(1);
        let watched = Watched {
            inotify,
            input,
            udev,
            input_parent,
            udev_parent,
            input_name: OsString::from("input"),
            udev_name,
            devices: devices.clone(),
            quit: quit_reader,
        };
        let thread = thread::Builder::new()
            .name("pad watch".to_owned())
            .spawn(move || {
                // A watch dropped before its sandbox stood has nothing to guard.
                if let Ok(target) = guarded.recv() {
                    watched.stand_guard(&target);
                }
            })?;
        Ok(Self {
            devices: devices.clone(),
            pads: Vec::new(),
            guard: Some(guard),
            quit: Some(quit),
            thread: Some(thread),
        })
    }

    /// Chooses the pads as [`super::select_controllers`] does, under the watch.
    pub fn select(&mut self) -> Vec<InputNode> {
        self.pads = controllers::pads(&self.devices.dev, &self.devices.udev, &self.devices.sys);
        self.pads.iter().map(|pad| pad.node.clone()).collect()
    }

    /// Keeps of the chosen pads `nodes` alone, which the sandbox gives the game.
    pub(super) fn keep(&mut self, nodes: &[InputNode]) -> Result<(), Error> {
        if !nodes
            .iter()
            .all(|node| self.pads.iter().any(|pad| pad.node == *node))
        {
            return Err(Error::Unwatched);
        }
        self.pads.retain(|pad| nodes.contains(&pad.node));
        Ok(())
    }

    /// Hands the thread the sandbox whose process 1 is `init`, before the program enters it.
    pub(super) fn guard(
        &mut self,
        init: Arc<OwnedFd>,
        breach: Arc<OnceLock<Breach>>,
    ) -> io::Result<()> {
        let ended = || io::Error::other("the watch over the pads has ended");
        let guard = self.guard.take().ok_or_else(ended)?;
        let pads = mem::take(&mut self.pads);
        guard
            .send(Target { init, pads, breach })
            .map_err(|_| ended())
    }
}

impl Drop for PadWatch {
    fn drop(&mut self) {
        drop(self.guard.take());
        drop(self.quit.take());
        if let Some(thread) = self.thread.take() {
            // A thread that failed has stopped its sandbox on the way out.
            drop(thread.join());
        }
    }
}

impl Watched {
    fn stand_guard(&self, target: &Target) {
        let _failing = StopOnFailure(target);
        if let Some(breach) = self.follow(target) {
            stop(target, breach);
        }
    }

    /// Follows the host's devices until the sandbox ends or a newcomer breaches it.
    fn follow(&self, target: &Target) -> Option<Breach> {
        let mut newcomers = Vec::new();
        let mut rewritten = Vec::new();
        let mut buffer = [MaybeUninit::uninit(); EVENTS];
        loop {
            let now = Instant::now();
            let wake = newcomers
                .iter()
                .map(|newcomer: &Newcomer| newcomer.wake(now))
                .min()
                .map(|wake| Timespec::try_from(wake).expect("a wait of a second at most fits"));
            let mut ready = [
                PollFd::new(&self.inotify, PollFlags::IN),
                PollFd::new(&*target.init, PollFlags::IN),
                PollFd::new(&self.quit, PollFlags::IN),
            ];
            match poll(&mut ready, wake.as_ref()) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(_) => return Some(Breach::Lost),
            }
            let [changed, ended, quit] = ready.map(|fd| !fd.revents().is_empty());
            if ended || quit {
                return None;
            }
            if changed && let Err(breach) = self.read(&mut buffer, &mut newcomers, &mut rewritten) {
                return Some(breach);
            }
            if let Some(breach) = self.judge(&mut newcomers, &target.pads) {
                return Some(breach);
            }
            if let Some(breach) = self.recheck(&mut rewritten, &target.pads) {
                return Some(breach);
            }
        }
    }

    /// Takes in every event since the last read, and the numbers whose udev entry was written.
    fn read(
        &self,
        buffer: &mut [MaybeUninit<u8>],
        newcomers: &mut Vec<Newcomer>,
        rewritten: &mut Vec<Number>,
    ) -> Result<(), Breach> {
        let lost = ReadFlags::QUEUE_OVERFLOW
            | ReadFlags::IGNORED
            | ReadFlags::DELETE_SELF
            | ReadFlags::MOVE_SELF
            | ReadFlags::UNMOUNT;
        let now = Instant::now();
        let mut events = inotify::Reader::new(&self.inotify, buffer);
        loop {
            let event = match events.next() {
                Ok(event) => event,
                Err(Errno::AGAIN) => return Ok(()),
                Err(Errno::INTR) => continue,
                Err(_) => return Err(Breach::Lost),
            };
            let flags = event.events();
            if flags.intersects(lost) {
                return Err(Breach::Lost);
            }
            let Some(name) = event.file_name() else {
                continue;
            };
            let name = OsStr::from_bytes(name.to_bytes());
            let entry_gone = flags.intersects(ReadFlags::DELETE | ReadFlags::MOVED_FROM);
            if entry_gone
                && ((event.wd() == self.input_parent && name == self.input_name.as_os_str())
                    || (event.wd() == self.udev_parent && name == self.udev_name.as_os_str()))
            {
                return Err(Breach::Lost);
            }
            if event.wd() == self.input && !flags.contains(ReadFlags::ISDIR) {
                newcomers.push(Newcomer {
                    name: name.to_owned(),
                    seen: now,
                    number: None,
                    written: Vec::new(),
                });
            } else if event.wd() == self.udev
                && let Some(number) = Number::of_entry(name)
            {
                for newcomer in newcomers.iter_mut() {
                    if !newcomer.written.contains(&number) {
                        newcomer.written.push(number);
                    }
                }
                if !rewritten.contains(&number) {
                    rewritten.push(number);
                }
            }
        }
    }

    /// Settles each newcomer that can be settled.
    fn judge(&self, newcomers: &mut Vec<Newcomer>, pads: &[Pad]) -> Option<Breach> {
        let now = Instant::now();
        let input = self.devices.dev.join("input");
        let mut breach = None;
        newcomers.retain_mut(|newcomer| {
            let node = input.join(&newcomer.name);
            match self.settle(newcomer, &node, pads) {
                Settled::Harmless => false,
                Settled::Open if now.saturating_duration_since(newcomer.seen) < PATIENCE => true,
                Settled::Breach | Settled::Open => {
                    breach.get_or_insert(Breach::Taken { node });
                    true
                }
            }
        });
        breach
    }

    /// Whether a newcomer at `node` may stay: harmless when it is gone, holds no passed pad's
    /// number, is the chosen pad's own node, or udev's entry for it marks a gamepad alone as the
    /// choice of pads asks; a breach when its entry marks anything else; open otherwise, until
    /// [`Self::judge`]'s wait runs out.
    fn settle(&self, newcomer: &mut Newcomer, node: &Path, pads: &[Pad]) -> Settled {
        let file = match fs::symlink_metadata(node) {
            // What takes the number of a node that is gone appears anew.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Settled::Harmless,
            Ok(found) if found.is_dir() || found.is_symlink() => return Settled::Harmless,
            Ok(found) => Some((found.dev(), found.ino())),
            Err(_) => None,
        };
        if newcomer.number.is_none() {
            newcomer.number = Number::of(&self.devices.sys, &newcomer.name);
        }
        let Some(number) = newcomer.number else {
            return Settled::Open;
        };
        let Some(pad) = pads.iter().find(|pad| pad.number == number) else {
            return Settled::Harmless;
        };
        let Ok(entry) = number.entry(&self.devices.udev) else {
            return Settled::Open;
        };
        // The pad's own entry tells nothing of a newcomer, unless the newcomer is the chosen node
        // itself: its node event can reach the watch with no entry write after it.
        if controllers::initialized(&entry) == pad.initialized.as_deref() {
            return if file.is_some() && file == pad.file {
                Settled::Harmless
            } else {
                Settled::Open
            };
        }
        if !newcomer.written.contains(&number) {
            return Settled::Open;
        }
        if controllers::gamepad_alone(&entry) {
            Settled::Harmless
        } else {
            Settled::Breach
        }
    }

    /// Judges every write of a passed number's udev entry on its own: a newcomer settled harmless
    /// by an earlier device's entry still meets its own, written later, since udev runs one device
    /// id's events in their order (systemd 262 `udev-manager.c` `event_find_blocker`).
    fn recheck(&self, rewritten: &mut Vec<Number>, pads: &[Pad]) -> Option<Breach> {
        rewritten.drain(..).find_map(|number| {
            let pad = pads.iter().find(|pad| pad.number == number)?;
            let entry = number.entry(&self.devices.udev).ok()?;
            (!controllers::gamepad_alone(&entry)).then(|| Breach::Taken {
                node: pad.node.host.clone(),
            })
        })
    }
}

impl Newcomer {
    /// How long the watch may sleep before this newcomer needs another look.
    fn wake(&self, now: Instant) -> Duration {
        let left = PATIENCE.saturating_sub(now.saturating_duration_since(self.seen));
        if self.number.is_none() {
            left.min(LOOK_AGAIN)
        } else {
            left
        }
    }
}

/// Stops the sandbox when the watch's thread fails on a bug: no game keeps its pads unwatched.
struct StopOnFailure<'a>(&'a Target);

impl Drop for StopOnFailure<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            stop(self.0, Breach::Lost);
        }
    }
}

/// Records why, then ends every process of the sandbox, as Stop does.
fn stop(target: &Target, breach: Breach) {
    target.breach.get_or_init(|| breach);
    // The signal fails only for a sandbox that has ended already: the launcher's own processes
    // accept it.
    let _ = pidfd_send_signal(&target.init, Signal::KILL);
}
