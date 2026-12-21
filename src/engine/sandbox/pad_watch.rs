//! Stops a sandboxed game when a device that is no gamepad takes the device number of a pad the
//! game was given.
//!
//! The sandbox binds each pad's node by its path, and an open of that node finds the device by its
//! number. When a pad leaves, the kernel frees its number whoever holds the node open, and gives the
//! lowest free one to the next input device (linux 7.3 `drivers/input/evdev.c` `evdev_disconnect`,
//! `drivers/input/input.c` `input_get_new_minor`), so a keyboard that arrives later can be read
//! through the pad's old path. The watch follows the host's own events: the kernel's new node in
//! `<dev>/input`, judged by the kernel's own description of that device under `<sys>`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, PipeReader, PipeWriter};
use std::mem::{self, MaybeUninit};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::{self, JoinHandle};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;
use rustix::process::{Signal, pidfd_send_signal};

use super::Error;
use super::controllers::{self, Devices, InputNode, Number, Pad, SteamLists};
use super::input_id;

/// Room for many events at once: each takes 16 bytes and its name.
const EVENTS: usize = 4096;

/// Why the watch stopped the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Breach {
    /// A node that the choice of pads would not have given the game took the device number of one
    /// it was given: a keyboard, mouse, number pad, touchpad, tablet, motion sensor or another
    /// device, or one whose kernel description could not be read. `node` is its path on the host.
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
    /// The parent of `<dev>/input`, and its name: a folder whose child the sandbox has bound stays
    /// alive after `rmdir`, so its own watch sees no `DELETE_SELF`; the parent's `DELETE` or
    /// `MOVED_FROM` names the entry going.
    input_parent: i32,
    input_name: OsString,
    devices: Devices,
    quit: PipeReader,
}

impl PadWatch {
    /// Begins watching the input devices of `devices` and the kernel's descriptions of them. Choose
    /// the pads with [`Self::select`] after it, so that no change between the choice and the game's
    /// end goes unseen.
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
        inotify::add_watch(&inotify, devices.sys.join("class/input"), gone)
            .map_err(io::Error::from)?;
        let input_parent = inotify::add_watch(
            &inotify,
            &devices.dev,
            WatchFlags::DELETE | WatchFlags::MOVED_FROM | gone,
        )
        .map_err(io::Error::from)?;
        let (quit_reader, quit) = io::pipe()?;
        let (guard, guarded) = mpsc::sync_channel(1);
        let watched = Watched {
            inotify,
            input,
            input_parent,
            input_name: OsString::from("input"),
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
    pub fn select(&mut self, steam: SteamLists) -> Vec<InputNode> {
        let Devices { dev, udev, sys } = &self.devices;
        self.pads = controllers::pads(dev, udev, sys, steam);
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

    /// Follows the host's devices until the sandbox ends or a device takes a passed number.
    fn follow(&self, target: &Target) -> Option<Breach> {
        let mut buffer = [MaybeUninit::uninit(); EVENTS];
        loop {
            let mut ready = [
                PollFd::new(&self.inotify, PollFlags::IN),
                PollFd::new(&*target.init, PollFlags::IN),
                PollFd::new(&self.quit, PollFlags::IN),
            ];
            match poll(&mut ready, None) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(_) => return Some(Breach::Lost),
            }
            let [changed, ended, quit] = ready.map(|fd| !fd.revents().is_empty());
            if ended || quit {
                return None;
            }
            if changed {
                let mut arrivals = Vec::new();
                if let Err(breach) = self.read(&mut buffer, &mut arrivals) {
                    return Some(breach);
                }
                for name in arrivals {
                    if let Some(breach) = self.judge(name.as_os_str(), &target.pads) {
                        return Some(breach);
                    }
                }
            }
        }
    }

    /// Takes in every event since the last read and collects the names of the nodes that appeared.
    fn read(
        &self,
        buffer: &mut [MaybeUninit<u8>],
        arrivals: &mut Vec<OsString>,
    ) -> Result<(), Breach> {
        let lost = ReadFlags::QUEUE_OVERFLOW
            | ReadFlags::IGNORED
            | ReadFlags::DELETE_SELF
            | ReadFlags::MOVE_SELF
            | ReadFlags::UNMOUNT;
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
            if entry_gone && event.wd() == self.input_parent && name == self.input_name.as_os_str()
            {
                return Err(Breach::Lost);
            }
            if event.wd() == self.input
                && flags.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO)
                && !flags.contains(ReadFlags::ISDIR)
            {
                arrivals.push(name.to_owned());
            }
        }
    }

    /// Stops the game when the node that appeared at `name` holds a passed pad's device number and
    /// is a device the Controllers switch would not pass, or its kernel description cannot be read.
    fn judge(&self, name: &OsStr, pads: &[Pad]) -> Option<Breach> {
        let node = self.devices.dev.join("input").join(name);
        match fs::symlink_metadata(&node) {
            // What takes the number of a node that is gone appears anew.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Ok(found) if found.is_dir() || found.is_symlink() => return None,
            Ok(_) => {}
            Err(_) => return Some(Breach::Taken { node }),
        }
        let Some(number) = Number::of(&self.devices.sys, name) else {
            return taken_unless_gone(node);
        };
        if !pads.iter().any(|pad| pad.number == number) {
            return None;
        }
        let device = self
            .devices
            .sys
            .join("class/input")
            .join(name)
            .join("device");
        let Ok(description) = input_id::describe(&device) else {
            return taken_unless_gone(node);
        };
        let marks = description.sort();
        // udev's hardware database marks some pads a joystick against input_id's own sort
        // (systemd `hwdb.d/60-input-id.hwdb`), so a pad the choice passed can sort here as no
        // gamepad: a device that neither types nor points and carries a passed pad's kernel
        // description is taken for that pad.
        let as_passed = !marks.keyboard_or_mouse()
            && pads
                .iter()
                .any(|pad| pad.description.as_ref() == Some(&description));
        (!marks.gamepad_alone() && !as_passed).then_some(Breach::Taken { node })
    }
}

/// Stops the game for a node whose `/sys` entries cannot be read, unless the node is gone: the
/// kernel takes a leaving device's node before those entries (linux 7.3
/// `drivers/base/core.c` `device_del`).
fn taken_unless_gone(node: PathBuf) -> Option<Breach> {
    match fs::symlink_metadata(&node) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        _ => Some(Breach::Taken { node }),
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
