//! Linux: the pads' event nodes, opened to read only and never grabbed, watched for pads that
//! come and go.

use std::collections::HashSet;
use std::io::{self, PipeReader, Read};
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::fs::{Mode, OFlags, open};
use rustix::io::Errno;

use super::code::{EV_ABS, EV_KEY, EV_SYN, SYN_DROPPED, SYN_REPORT};
use super::{Action, Core, Reader};
use crate::engine::sandbox::{Devices, SteamLists, select_controllers};

/// A line for the log.
type Log = dyn Fn(&str) + Send + Sync;

/// The bytes of one `struct input_event` (`linux/input.h`): the timeval the kernel writes, then
/// the 16-bit type and code and the 32-bit value, in the computer's own byte order.
#[cfg(target_pointer_width = "64")]
const EVENT_TIME: usize = 16;
/// On a 32-bit computer the timeval is two 32-bit words.
#[cfg(not(target_pointer_width = "64"))]
const EVENT_TIME: usize = 8;
const EVENT: usize = EVENT_TIME + 8;
/// Room for the kernel's watch events.
const WATCH_BYTES: usize = 4096;

/// Starts the reader, off, on the devices of `devices`.
pub(super) fn start(
    devices: Devices,
    told: impl FnMut(Action) + Send + 'static,
    log: impl Fn(&str) + Send + Sync + 'static,
) -> io::Result<Reader> {
    let (control, orders) = io::pipe()?;
    let thread = thread::Builder::new()
        .name("pads".to_owned())
        .spawn(move || run(control, devices, told, log))?;
    Ok(Reader {
        control: Mutex::new(Some(orders)),
        thread: Some(thread),
    })
}

fn run(
    mut control: PipeReader,
    devices: Devices,
    mut told: impl FnMut(Action) + Send,
    log: impl Fn(&str) + Send + Sync + 'static,
) {
    let mut state = State {
        devices,
        log: Arc::new(log),
        on: None,
        reported_watch: false,
    };
    loop {
        let now = Instant::now();
        let timeout = state
            .on
            .as_ref()
            .and_then(Watching::next_due)
            .map(|due| due.saturating_duration_since(now));
        let timespec = timeout.and_then(|wait| Timespec::try_from(wait).ok());
        let inotify_watched = state
            .on
            .as_ref()
            .is_some_and(|watching| watching.inotify.is_some());
        let polled = {
            let mut fds = Vec::new();
            fds.push(PollFd::new(&control, PollFlags::IN));
            if let Some(watching) = &state.on {
                if let Some(inotify) = &watching.inotify {
                    fds.push(PollFd::new(inotify, PollFlags::IN));
                }
                for pad in &watching.pads {
                    fds.push(PollFd::new(&pad.fd, PollFlags::IN));
                }
            }
            match poll(&mut fds, timespec.as_ref()) {
                Ok(_) => fds.iter().map(PollFd::revents).collect::<Vec<_>>(),
                Err(Errno::INTR) => continue,
                Err(error) => {
                    state.report(format_args!("the pads: {error}"));
                    return;
                }
            }
        };
        // The control pipe first: switching on or off changes which other fds are polled.
        if !polled[0].is_empty() {
            let mut bytes = [0u8; 32];
            match control.read(&mut bytes) {
                Ok(0) => return,
                Ok(count) => {
                    let want = bytes[count - 1] != 0;
                    if want != state.on.is_some() {
                        if want {
                            state.switch_on();
                        } else {
                            state.switch_off();
                        }
                        continue;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            }
        }
        let mut actions = Vec::new();
        // Which pads were reported ready, by path: a rescan can replace the pad list.
        let mut ready = Vec::new();
        if let Some(watching) = &state.on {
            let start = 1 + usize::from(inotify_watched);
            for (offset, pad) in watching.pads.iter().enumerate() {
                if !polled[start + offset].is_empty() {
                    ready.push(pad.path.clone());
                }
            }
        }
        let rescan = inotify_watched && !polled[1].is_empty();
        if rescan
            && let Some(watching) = &state.on
            && let Some(inotify) = &watching.inotify
        {
            drain_inotify(inotify);
        }
        if let Some(watching) = &mut state.on {
            if rescan {
                watching.rescan();
            }
            let now = Instant::now();
            let mut index = 0;
            while index < watching.pads.len() {
                if ready.contains(&watching.pads[index].path) {
                    match watching.pads[index].receive(now, &mut actions) {
                        Ok(()) => {}
                        Err(error) => {
                            let pad = watching.pads.swap_remove(index);
                            if watching.reported.insert(pad.path.clone()) {
                                (watching.log)(&format!("the pad {}: {error}", pad.path.display()));
                            }
                            watching.unusable.insert(pad.path);
                            continue;
                        }
                    }
                }
                index += 1;
            }
            let now = Instant::now();
            for pad in &mut watching.pads {
                pad.core.tick(now, &mut |action| actions.push(action));
            }
        }
        for action in actions {
            told(action);
        }
    }
}

/// What the reader is doing now: off, or watching the devices.
struct State {
    devices: Devices,
    log: Arc<Log>,
    on: Option<Watching>,
    /// Whether a failed watch was already written to the log.
    reported_watch: bool,
}

impl State {
    /// Tells a line that is not about one pad, once for the reader's life.
    fn report(&mut self, line: std::fmt::Arguments<'_>) {
        if !self.reported_watch {
            self.reported_watch = true;
            (self.log)(&line.to_string());
        }
    }

    fn switch_on(&mut self) {
        let inotify = open_inotify(&self.devices, self.log.as_ref(), &mut self.reported_watch);
        let mut watching = Watching {
            devices: self.devices.clone(),
            log: Arc::clone(&self.log),
            inotify,
            pads: Vec::new(),
            unusable: HashSet::new(),
            reported: HashSet::new(),
        };
        watching.rescan();
        self.on = Some(watching);
    }

    fn switch_off(&mut self) {
        // Dropping the watch closes every pad node and the inotify descriptor.
        self.on = None;
    }
}

/// What is open while the reader is on.
struct Watching {
    devices: Devices,
    log: Arc<Log>,
    inotify: Option<OwnedFd>,
    pads: Vec<OpenPad>,
    /// Pads that failed to open or read and stay out while the rule still chooses them.
    unusable: HashSet<PathBuf>,
    /// Pads whose failure was already written to the log.
    reported: HashSet<PathBuf>,
}

impl Watching {
    /// Opens the pads the Controllers rule chooses and no others, closes those it no longer
    /// chooses, and notices pads that came or went.
    fn rescan(&mut self) {
        let chosen = select_controllers(
            &self.devices.dev,
            &self.devices.udev,
            &self.devices.sys,
            SteamLists::Absent,
        );
        let wanted: HashSet<PathBuf> = chosen.iter().map(|node| node.host.clone()).collect();
        self.pads.retain(|pad| wanted.contains(&pad.path));
        self.unusable.retain(|path| wanted.contains(path));
        self.reported.retain(|path| wanted.contains(path));
        for node in chosen {
            let path = node.host;
            if self.pads.iter().any(|pad| pad.path == path) || self.unusable.contains(&path) {
                continue;
            }
            match open(
                &path,
                OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => {
                    self.reported.remove(&path);
                    self.pads.push(OpenPad::new(path, fd));
                }
                Err(error) => {
                    if self.reported.insert(path.clone()) {
                        (self.log)(&format!(
                            "the pad {}: {}",
                            path.display(),
                            io::Error::from(error)
                        ));
                    }
                }
            }
        }
    }

    fn next_due(&self) -> Option<Instant> {
        self.pads.iter().filter_map(|pad| pad.core.next_due()).min()
    }
}

/// One open pad event node and the events read from it so far.
struct OpenPad {
    path: PathBuf,
    fd: OwnedFd,
    core: Core,
    /// Bytes of a record that arrived in part.
    bytes: Vec<u8>,
    /// Whether a `SYN_DROPPED` said to skip records until the next `SYN_REPORT`.
    dropped: bool,
}

impl OpenPad {
    fn new(path: PathBuf, fd: OwnedFd) -> Self {
        Self {
            path,
            fd,
            core: Core::new(),
            bytes: Vec::new(),
            dropped: false,
        }
    }

    /// Reads every event ready on the node and applies the complete records to the pad's core.
    fn receive(&mut self, now: Instant, actions: &mut Vec<Action>) -> io::Result<()> {
        let mut buffer = [0u8; 1024];
        loop {
            match rustix::io::read(&self.fd, &mut buffer) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => {
                    self.bytes.extend_from_slice(&buffer[..count]);
                    self.decode(now, actions);
                }
                Err(Errno::AGAIN) => return Ok(()),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn decode(&mut self, now: Instant, actions: &mut Vec<Action>) {
        let mut done = 0;
        while done + EVENT <= self.bytes.len() {
            let mut record = [0u8; EVENT];
            record.copy_from_slice(&self.bytes[done..done + EVENT]);
            done += EVENT;
            let kind = u16::from_ne_bytes([record[EVENT_TIME], record[EVENT_TIME + 1]]);
            let code = u16::from_ne_bytes([record[EVENT_TIME + 2], record[EVENT_TIME + 3]]);
            let value = i32::from_ne_bytes([
                record[EVENT_TIME + 4],
                record[EVENT_TIME + 5],
                record[EVENT_TIME + 6],
                record[EVENT_TIME + 7],
            ]);
            if kind == EV_SYN {
                match code {
                    SYN_REPORT => {
                        if !self.dropped {
                            self.core.packet(now, &mut |action| actions.push(action));
                        }
                        self.dropped = false;
                    }
                    SYN_DROPPED => self.dropped = true,
                    _ => {}
                }
            } else if !self.dropped {
                match kind {
                    EV_KEY => match value {
                        1 => self.core.key(code, true),
                        0 => self.core.key(code, false),
                        _ => {}
                    },
                    EV_ABS => self.core.axis(code, value),
                    _ => {}
                }
            }
        }
        if done > 0 {
            self.bytes.drain(..done);
        }
    }
}

/// Watches `<dev>/input` for nodes that appear or leave and the udev data folder for entries
/// that udev writes, so a pad that arrives is chosen again.
fn open_inotify(devices: &Devices, log: &Log, reported: &mut bool) -> Option<OwnedFd> {
    let mut tell = |line: &str| {
        if !*reported {
            *reported = true;
            log(line);
        }
    };
    let fd = match inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK) {
        Ok(fd) => fd,
        Err(error) => {
            tell(&format!("the pads: {}", io::Error::from(error)));
            return None;
        }
    };
    let gone = WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF | WatchFlags::ONLYDIR;
    let nodes = WatchFlags::CREATE
        | WatchFlags::MOVED_TO
        | WatchFlags::DELETE
        | WatchFlags::MOVED_FROM
        | gone;
    if let Err(error) = inotify::add_watch(&fd, devices.dev.join("input"), nodes) {
        tell(&format!("the pads: {}", io::Error::from(error)));
    }
    let entries = WatchFlags::CREATE
        | WatchFlags::MOVED_TO
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::DELETE
        | WatchFlags::MOVED_FROM
        | gone;
    if let Err(error) = inotify::add_watch(&fd, &devices.udev, entries) {
        tell(&format!("the pads: {}", io::Error::from(error)));
    }
    Some(fd)
}

/// Takes in every watch event since the last read; the caller rescans on any of them.
fn drain_inotify(fd: &OwnedFd) {
    let mut buffer = [MaybeUninit::uninit(); WATCH_BYTES];
    let mut events = inotify::Reader::new(fd, &mut buffer);
    while let Ok(_event) = events.next() {}
}
