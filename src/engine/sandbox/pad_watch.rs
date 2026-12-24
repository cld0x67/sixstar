//! Stops a sandboxed game when a device that is no gamepad takes the device number of a pad the
//! game was given.
//!
//! The sandbox binds each pad's node by its path, and an open of that node finds the device by its
//! number. When a pad leaves, the kernel frees its number whoever holds the node open, and gives the
//! lowest free one to the next input device (linux 7.3 `drivers/input/evdev.c` `evdev_disconnect`,
//! `drivers/input/input.c` `input_get_new_minor`), so a keyboard that arrives later can be read
//! through the pad's old path. A pad's raw HID node goes the same way (`drivers/hid/hidraw.c`
//! `hidraw_connect`). The watch follows the host's own events: the kernel's new node in
//! `<dev>/input`, or `hidrawN` in `<dev>`, judged by the kernel's own account of that device under
//! `<sys>`. A raw node is judged by the marks of udev too, as the choice does, and again when udev
//! writes one: that can be long after the node appeared.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, PipeReader, PipeWriter};
use std::mem::{self, MaybeUninit};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;
use rustix::process::{Signal, pidfd_send_signal};

use super::Error;
use super::controllers::{
    self, Chosen, Devices, InputNode, Number, Pad, RawNodes, SteamLists, numbered,
};
use super::hid::{self, Hid, RawPad, Verdict};
use super::input_id;

/// Room for many events at once: each takes 16 bytes and its name.
const EVENTS: usize = 4096;

/// How long a raw node on a passed number may stand while nothing shows it to be a gamepad's: udev
/// alone marks some pads, a moment after they appear. The game can read the node all that time.
const TO_SHOW_A_GAMEPAD: Duration = Duration::from_secs(1);

/// How long udev's data folder may be gone before the watch counts as lost.
const TO_REPLACE_THE_MARKS: Duration = Duration::from_secs(1);

/// The end of a watched folder.
const GONE: WatchFlags = WatchFlags::DELETE_SELF
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR);

/// Why the watch stopped the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Breach {
    /// A node that the choice of pads would not have given the game took the device number of one
    /// it was given: a keyboard, mouse, number pad, touchpad, tablet, motion sensor or another
    /// device, or one whose kernel description could not be read; or the raw node of a HID device
    /// that types or points, or that nothing showed to be a gamepad. That can also be the very node
    /// the game was given, when udev marks its device only later. `node` is its path on the host.
    Taken { node: PathBuf },
    /// The watch lost sight of the host's input devices, or of udev's marks while the game had a raw
    /// node, so it could no longer tell.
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
    inotify: Arc<OwnedFd>,
    devices: Devices,
    /// The watch on udev's data folder, once raw nodes are asked for.
    marks: Option<i32>,
    /// The nodes chosen under this watch; once the sandbox starts, those it gives the game.
    chosen: Chosen,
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
    given: Chosen,
    marks: Option<i32>,
    breach: Arc<OnceLock<Breach>>,
}

/// What changed on the host.
enum Change {
    /// An event node of this name appeared.
    Input(OsString),
    /// A raw node of this name appeared.
    Raw(OsString),
    /// udev's data folder went.
    MarksLost,
}

/// A raw node on a number the game was given.
struct Held {
    name: OsString,
    /// When it stops the game, while nothing shows it to be a gamepad's.
    until: Option<Instant>,
}

/// What the watch's thread reads.
struct Watched {
    inotify: Arc<OwnedFd>,
    input: i32,
    /// `<sys>/class/input`.
    class: i32,
    /// `<dev>`, where the raw nodes appear, and the name of its folder `input`: a folder whose
    /// child the sandbox has bound stays alive after `rmdir`, so its own watch sees no
    /// `DELETE_SELF`; the parent's `DELETE` or `MOVED_FROM` names the entry going.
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
        let input = inotify::add_watch(
            &inotify,
            devices.dev.join("input"),
            WatchFlags::CREATE | WatchFlags::MOVED_TO | GONE,
        )
        .map_err(io::Error::from)?;
        let class = inotify::add_watch(&inotify, devices.sys.join("class/input"), GONE)
            .map_err(io::Error::from)?;
        let input_parent = inotify::add_watch(
            &inotify,
            &devices.dev,
            WatchFlags::CREATE
                | WatchFlags::MOVED_TO
                | WatchFlags::DELETE
                | WatchFlags::MOVED_FROM
                | GONE,
        )
        .map_err(io::Error::from)?;
        let (quit_reader, quit) = io::pipe()?;
        let (guard, guarded) = mpsc::sync_channel(1);
        let inotify = Arc::new(inotify);
        let watched = Watched {
            inotify: Arc::clone(&inotify),
            input,
            class,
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
            inotify,
            devices: devices.clone(),
            marks: None,
            chosen: Chosen::default(),
            guard: Some(guard),
            quit: Some(quit),
            thread: Some(thread),
        })
    }

    /// Chooses the nodes as [`super::select_controllers`] does, under the watch. No raw node is
    /// chosen when udev's marks cannot be watched: the pads then go by their event nodes alone.
    pub fn select(&mut self, steam: SteamLists, raw: RawNodes) -> Vec<InputNode> {
        // Before the choice, which passes a device that udev has yet to mark.
        self.marks = match raw {
            RawNodes::Passed => watch_marks(&self.inotify, &self.devices.udev).ok(),
            RawNodes::Withheld => None,
        };
        let raw = if self.marks.is_some() {
            RawNodes::Passed
        } else {
            RawNodes::Withheld
        };
        self.chosen = controllers::choose(&self.devices, steam, raw);
        self.chosen.nodes().cloned().collect()
    }

    /// Keeps of the chosen nodes `nodes` alone, which the sandbox gives the game.
    pub(super) fn keep(&mut self, nodes: &[InputNode]) -> Result<(), Error> {
        if !nodes
            .iter()
            .all(|node| self.chosen.nodes().any(|chosen| chosen == node))
        {
            return Err(Error::Unwatched);
        }
        self.chosen.keep(nodes);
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
        let given = mem::take(&mut self.chosen);
        guard
            .send(Target {
                init,
                given,
                marks: self.marks,
                breach,
            })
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
        let Chosen { pads, raw } = &target.given;
        let mut buffer = [MaybeUninit::uninit(); EVENTS];
        let mut held: Vec<Held> = raw
            .iter()
            .filter_map(|raw| raw.node.host.file_name())
            .map(|name| Held {
                name: name.to_owned(),
                until: None,
            })
            .collect();
        let mut marks = target.marks;
        // When a udev folder that went and has not come back stops the game.
        let mut marks_until: Option<Instant> = None;
        loop {
            let mut ready = [
                PollFd::new(&*self.inotify, PollFlags::IN),
                PollFd::new(&*target.init, PollFlags::IN),
                PollFd::new(&self.quit, PollFlags::IN),
            ];
            let left = held
                .iter()
                .filter_map(|held| held.until)
                .chain(marks_until)
                .min()
                .map(|until| until.saturating_duration_since(Instant::now()));
            let Ok(left) = left.map(Timespec::try_from).transpose() else {
                return Some(Breach::Lost);
            };
            match poll(&mut ready, left.as_ref()) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(_) => return Some(Breach::Lost),
            }
            let [changed, ended, quit] = ready.map(|fd| !fd.revents().is_empty());
            if ended || quit {
                return None;
            }
            let mut changes = Vec::new();
            if changed && let Err(breach) = self.read(&mut buffer, marks, &mut changes) {
                return Some(breach);
            }
            for change in changes {
                let judged = match change {
                    Change::Input(name) => self.judge(&name, pads),
                    Change::Raw(name) => self.hold(name, raw, &mut held),
                    Change::MarksLost => {
                        if !raw.is_empty() && marks_until.is_none() {
                            marks_until = Some(Instant::now() + TO_REPLACE_THE_MARKS);
                            self.watch_for_new_marks();
                        }
                        None
                    }
                };
                if judged.is_some() {
                    return judged;
                }
            }
            if let Some(until) = marks_until {
                if let Ok(new) = watch_marks(&self.inotify, &self.devices.udev) {
                    marks = Some(new);
                    marks_until = None;
                } else if until <= Instant::now() {
                    return Some(Breach::Lost);
                }
            }
            // Each time: a new input device, or an entry udev wrote, can belong to the HID device of
            // a node held already. A new folder of udev's can hold entries from before its watch.
            let judged = self.judge_held(&mut held, raw);
            if judged.is_some() {
                return judged;
            }
        }
    }

    /// Lets a new data folder of udev's wake the thread, by a watch on the folder it lies in.
    fn watch_for_new_marks(&self) {
        if let Some(parent) = self.devices.udev.parent() {
            // When that folder went too, the last look at the end of the wait finds a new one.
            let _ = inotify::add_watch(
                &*self.inotify,
                parent,
                WatchFlags::CREATE
                    | WatchFlags::MOVED_TO
                    | WatchFlags::ONLYDIR
                    | WatchFlags::MASK_ADD,
            );
        }
    }

    /// Takes in every event since the last read and collects what changed; `marks` is the watch on
    /// udev's data folder.
    fn read(
        &self,
        buffer: &mut [MaybeUninit<u8>],
        marks: Option<i32>,
        changes: &mut Vec<Change>,
    ) -> Result<(), Breach> {
        let lost = ReadFlags::QUEUE_OVERFLOW
            | ReadFlags::IGNORED
            | ReadFlags::DELETE_SELF
            | ReadFlags::MOVE_SELF
            | ReadFlags::UNMOUNT;
        let mut events = inotify::Reader::new(&*self.inotify, buffer);
        loop {
            let event = match events.next() {
                Ok(event) => event,
                Err(Errno::AGAIN) => return Ok(()),
                Err(Errno::INTR) => continue,
                Err(_) => return Err(Breach::Lost),
            };
            let flags = event.events();
            if flags.intersects(lost) {
                let watched = [self.input, self.class, self.input_parent];
                if flags.contains(ReadFlags::QUEUE_OVERFLOW) || watched.contains(&event.wd()) {
                    return Err(Breach::Lost);
                }
                // Any other is a folder of udev's that was replaced already.
                if marks == Some(event.wd()) {
                    changes.push(Change::MarksLost);
                }
                continue;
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
            if !flags.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO)
                || flags.contains(ReadFlags::ISDIR)
            {
                continue;
            }
            if event.wd() == self.input {
                changes.push(Change::Input(name.to_owned()));
            } else if event.wd() == self.input_parent && numbered(hid::NODE, name) {
                changes.push(Change::Raw(name.to_owned()));
            }
        }
    }

    /// Stops the game when the node that appeared at `name` holds a passed pad's device number and
    /// is a device the Controllers switch would not pass, or its kernel description cannot be read.
    fn judge(&self, name: &OsStr, pads: &[Pad]) -> Option<Breach> {
        let node = self.devices.dev.join("input").join(name);
        match is_device(&node) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(_) => return Some(Breach::Taken { node }),
        }
        let Some(number) = Number::of(&self.devices.sys, "input", name) else {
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
        // udev's hardware database marks some pads a joystick against input_id's own sort
        // (systemd `hwdb.d/60-input-id.hwdb`), so a pad the choice passed can sort here as no
        // gamepad: a device that neither types nor points and carries a passed pad's kernel
        // description is taken for that pad.
        let as_passed = !description.sort().keyboard_or_mouse()
            && pads
                .iter()
                .any(|pad| pad.description.as_ref() == Some(&description));
        (!description.vouches_for_a_gamepad() && !as_passed).then_some(Breach::Taken { node })
    }

    /// Takes the raw node that appeared at `name` into `held` when it has the device number of one
    /// of `given`. Stops the game when its number cannot be read.
    fn hold(&self, name: OsString, given: &[RawPad], held: &mut Vec<Held>) -> Option<Breach> {
        if given.is_empty() {
            return None;
        }
        let node = self.devices.dev.join(&name);
        match is_device(&node) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(_) => return Some(Breach::Taken { node }),
        }
        let Some(number) = Number::of(&self.devices.sys, hid::CLASS, &name) else {
            return taken_unless_gone(node);
        };
        held.retain(|held| held.name != name);
        if given.iter().any(|raw| raw.number == number) {
            held.push(Held { name, until: None });
        }
        None
    }

    /// Judges the raw nodes on the numbers of `given`: stops the game for one whose HID device types
    /// or points, and for one that nothing has shown to be a gamepad's in time. A node that is gone
    /// is no longer held: what takes its number appears anew.
    fn judge_held(&self, held: &mut Vec<Held>, given: &[RawPad]) -> Option<Breach> {
        let now = Instant::now();
        for mut raw in mem::take(held) {
            let node = self.devices.dev.join(&raw.name);
            if is_gone(&node) {
                continue;
            }
            // A device that cannot be read may be leaving: the kernel takes a HID device's ids and
            // reports first, then has its driver take the raw node (linux 7.3
            // `drivers/base/core.c` `device_del`).
            let verdict = Hid::of(&self.devices.sys, &raw.name).map_or(Verdict::Undecided, |hid| {
                hid.judge(&self.devices.udev, given)
            });
            let refused = match verdict {
                Verdict::TypesOrPoints => true,
                Verdict::Gamepad => {
                    raw.until = None;
                    false
                }
                Verdict::Undecided => *raw.until.get_or_insert(now + TO_SHOW_A_GAMEPAD) <= now,
            };
            if !refused {
                held.push(raw);
                continue;
            }
            let breach = taken_unless_gone(node);
            if breach.is_some() {
                return breach;
            }
        }
        None
    }
}

/// Whether a device's node is at `node`. A folder or a link beside the nodes is none, and one that
/// is gone is none any more: what takes its number appears anew.
fn is_device(node: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(node) {
        Ok(found) => Ok(!found.is_dir() && !found.is_symlink()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Stops the game for a node whose own `/sys` entries cannot be read, unless the node is gone: the
/// kernel takes a leaving device's node before those entries (linux 7.3
/// `drivers/base/core.c` `device_del`).
fn taken_unless_gone(node: PathBuf) -> Option<Breach> {
    (!is_gone(&node)).then_some(Breach::Taken { node })
}

fn is_gone(node: &Path) -> bool {
    fs::symlink_metadata(node).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Watches udev's data folder. udev writes an entry under another name and moves it to its own.
fn watch_marks(inotify: &OwnedFd, udev: &Path) -> Result<i32, Errno> {
    inotify::add_watch(
        inotify,
        udev,
        WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::CLOSE_WRITE | GONE,
    )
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
