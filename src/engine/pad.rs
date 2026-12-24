//! Reads a controller for the launcher: what a person does with the directional pad, the left
//! stick, the lower and right face buttons and the two shoulder buttons, by position whatever is
//! printed on the pad.
//!
//! The caller switches the reader on while the window is in front and no game runs, and off
//! otherwise. Off, no pad is open; on, Linux waits in `poll` on the pads' own event nodes and a
//! watch for pads that come and go, and Windows asks XInput 60 times a second. A pad that cannot
//! be opened or read goes to the log once, never to the window.
//!
//! A held direction repeats after 400 ms and then every 120 ms; nothing else repeats. A stick
//! counts past half of its way and is free again below a third. After switching on, a button or
//! stick already held counts only after it has been let go once.

use std::io;

#[cfg(any(target_os = "linux", windows))]
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod xinput;

#[cfg(target_os = "linux")]
use crate::engine::sandbox::Devices;
#[cfg(target_os = "linux")]
use std::io::{PipeWriter, Write};
#[cfg(target_os = "linux")]
use std::sync::Mutex;
#[cfg(windows)]
use std::sync::mpsc::Sender;
#[cfg(any(target_os = "linux", windows))]
use std::thread::JoinHandle;

/// One thing a controller asks the launcher to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// The directional pad's up, or the left stick pushed up.
    Up,
    /// The directional pad's down, or the left stick pushed down.
    Down,
    /// The directional pad's left, or the left stick pushed left.
    Left,
    /// The directional pad's right, or the left stick pushed right.
    Right,
    /// The lower face button.
    Press,
    /// The right face button.
    Back,
    /// The right shoulder button.
    NextSection,
    /// The left shoulder button.
    PreviousSection,
}

/// Reads a person's controller on a thread of its own. Dropping it ends the thread and closes
/// every device.
#[derive(Debug)]
pub struct Reader {
    #[cfg(target_os = "linux")]
    control: Mutex<Option<PipeWriter>>,
    #[cfg(windows)]
    control: Option<Sender<bool>>,
    #[cfg(any(target_os = "linux", windows))]
    thread: Option<JoinHandle<()>>,
}

impl Reader {
    /// Starts the reader, off: no pad is open until [`Self::set_on`] is called with `true`.
    ///
    /// `told` is called on the reader's thread for each action and must return at once. `log`
    /// gets one line for a pad that cannot be opened or read; nothing about a pad goes anywhere
    /// else.
    ///
    /// # Errors
    ///
    /// When the system refuses the reader's thread.
    pub fn start(
        told: impl FnMut(Action) + Send + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            linux::start(Devices::host(), told, log)
        }
        #[cfg(windows)]
        {
            let _kept = log;
            xinput::start(told)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _kept = (told, log);
            Ok(Self {})
        }
    }

    /// [`Self::start`] over the devices of `devices` instead of this computer's, for tests.
    ///
    /// # Errors
    ///
    /// When the system refuses the reader's thread.
    #[cfg(target_os = "linux")]
    pub fn start_in(
        devices: Devices,
        told: impl FnMut(Action) + Send + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        linux::start(devices, told, log)
    }

    /// Switches the reader on or off. Off closes every pad and watches and opens none; on opens
    /// the pads the Controllers rule chooses for the game. A control already held when reading
    /// starts counts only after it has been let go once.
    pub fn set_on(&self, on: bool) {
        #[cfg(target_os = "linux")]
        {
            if let Ok(mut control) = self.control.lock()
                && let Some(pipe) = control.as_mut()
            {
                drop(pipe.write_all(&[u8::from(on)]));
            }
        }
        #[cfg(windows)]
        if let Some(control) = &self.control {
            let _ = control.send(on);
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = on;
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if let Ok(mut control) = self.control.lock() {
                drop(control.take());
            }
        }
        #[cfg(windows)]
        {
            drop(self.control.take());
        }
        #[cfg(any(target_os = "linux", windows))]
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// The kernel's input codes and record layout (`linux/input.h`, `linux/input-event-codes.h`).
#[cfg(any(target_os = "linux", windows))]
mod code {
    #[cfg(target_os = "linux")]
    pub(super) const EV_SYN: u16 = 0x00;
    #[cfg(target_os = "linux")]
    pub(super) const EV_KEY: u16 = 0x01;
    #[cfg(target_os = "linux")]
    pub(super) const EV_ABS: u16 = 0x03;
    #[cfg(target_os = "linux")]
    pub(super) const SYN_REPORT: u16 = 0;
    #[cfg(target_os = "linux")]
    pub(super) const SYN_DROPPED: u16 = 3;
    pub(super) const BTN_SOUTH: u16 = 0x130;
    pub(super) const BTN_EAST: u16 = 0x131;
    pub(super) const BTN_TL: u16 = 0x136;
    pub(super) const BTN_TR: u16 = 0x137;
    pub(super) const BTN_DPAD_UP: u16 = 0x220;
    pub(super) const BTN_DPAD_DOWN: u16 = 0x221;
    pub(super) const BTN_DPAD_LEFT: u16 = 0x222;
    pub(super) const BTN_DPAD_RIGHT: u16 = 0x223;
    pub(super) const ABS_X: u16 = 0x00;
    pub(super) const ABS_Y: u16 = 0x01;
    pub(super) const ABS_HAT0X: u16 = 0x10;
    pub(super) const ABS_HAT0Y: u16 = 0x11;
}

/// How long a direction that stays held waits before it repeats, and then between repeats.
#[cfg(any(target_os = "linux", windows))]
const FIRST_REPEAT: Duration = Duration::from_millis(400);
#[cfg(any(target_os = "linux", windows))]
const NEXT_REPEAT: Duration = Duration::from_millis(120);

/// A stick's travel as a gamepad reports it: -32768 to 32767. Past half of its way it counts;
/// below a third (of 32767, rounded up) it is free again.
#[cfg(any(target_os = "linux", windows))]
const AXIS_ENGAGE: i64 = 16_384;
#[cfg(any(target_os = "linux", windows))]
const AXIS_FREE: i64 = 10_923;

/// The directions, indexed as the directional pad's slots are.
#[cfg(any(target_os = "linux", windows))]
const DIRECTIONS: [Action; 4] = [Action::Up, Action::Down, Action::Left, Action::Right];

/// The controls of one pad, turned into actions and their repeat timing.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug)]
pub(super) struct Core {
    /// The face and shoulder buttons: South, East, TL, TR.
    buttons: [Button; 4],
    /// The directional pad's buttons: up, down, left, right.
    pad: [Button; 4],
    /// The directional pad's hat axes, as `signum`: x negative left, y negative up.
    hat: (i32, i32),
    /// The left stick's x and y axes, as `signum`: x negative left, y negative up.
    stick: [Axis; 2],
    /// Whether each direction was active at the last packet.
    active: [bool; 4],
    /// The active directions from least to most recently engaged.
    recent: Vec<Action>,
    /// The direction that is held now, and when it next repeats.
    current: Option<Action>,
    next_repeat: Option<Instant>,
    /// Face and shoulder presses since the last packet ended.
    pending: Vec<Action>,
}

#[cfg(any(target_os = "linux", windows))]
impl Core {
    pub(super) fn new() -> Self {
        Self {
            buttons: [Button::default(); 4],
            pad: [Button::default(); 4],
            hat: (0, 0),
            // A stick that is held when reading starts waits until it is let go below a third.
            stick: [Axis::Held; 2],
            active: [false; 4],
            recent: Vec::new(),
            current: None,
            next_repeat: None,
            pending: Vec::new(),
        }
    }

    /// A button or direction held when reading starts: it counts only after it is released.
    #[cfg(any(windows, test))]
    pub(super) fn held(&mut self, code: u16) {
        match code {
            code::BTN_SOUTH => self.buttons[0].block(),
            code::BTN_EAST => self.buttons[1].block(),
            code::BTN_TL => self.buttons[2].block(),
            code::BTN_TR => self.buttons[3].block(),
            code::BTN_DPAD_UP => self.pad[0].block(),
            code::BTN_DPAD_DOWN => self.pad[1].block(),
            code::BTN_DPAD_LEFT => self.pad[2].block(),
            code::BTN_DPAD_RIGHT => self.pad[3].block(),
            _ => {}
        }
    }

    /// A key went down (`true`) or up (`false`).
    pub(super) fn key(&mut self, code: u16, down: bool) {
        match code {
            code::BTN_SOUTH => self.button(0, Action::Press, down),
            code::BTN_EAST => self.button(1, Action::Back, down),
            code::BTN_TL => self.button(2, Action::PreviousSection, down),
            code::BTN_TR => self.button(3, Action::NextSection, down),
            code::BTN_DPAD_UP => self.pad[0].set(down),
            code::BTN_DPAD_DOWN => self.pad[1].set(down),
            code::BTN_DPAD_LEFT => self.pad[2].set(down),
            code::BTN_DPAD_RIGHT => self.pad[3].set(down),
            _ => {}
        }
    }

    fn button(&mut self, slot: usize, action: Action, down: bool) {
        if down {
            if self.buttons[slot].press() {
                self.pending.push(action);
            }
        } else {
            self.buttons[slot].release();
        }
    }

    /// An axis or hat moved. Stick axes run -32768 to 32767, y negative up; hat axes are -1, 0
    /// or 1, x negative left and y negative up.
    pub(super) fn axis(&mut self, code: u16, value: i32) {
        match code {
            code::ABS_X => self.stick[0].update(value),
            code::ABS_Y => self.stick[1].update(value),
            code::ABS_HAT0X => self.hat.0 = value.signum(),
            code::ABS_HAT0Y => self.hat.1 = value.signum(),
            _ => {}
        }
    }

    /// Ends the packet of events that a `SYN_REPORT` closes: tells the buttons that were pressed
    /// and any direction that engaged.
    pub(super) fn packet(&mut self, now: Instant, out: &mut impl FnMut(Action)) {
        for action in self.pending.drain(..) {
            out(action);
        }
        for index in 0..DIRECTIONS.len() {
            let is_active = self.direction(index);
            let was = self.active[index];
            self.active[index] = is_active;
            if is_active != was {
                let action = DIRECTIONS[index];
                self.recent.retain(|one| *one != action);
                if is_active {
                    self.recent.push(action);
                }
            }
        }
        let wanted = self.recent.last().copied();
        if wanted != self.current {
            self.current = wanted;
            self.next_repeat = wanted.map(|_| now + FIRST_REPEAT);
            if let Some(action) = wanted {
                out(action);
            }
        }
    }

    fn direction(&self, index: usize) -> bool {
        let from_pad = self.pad[index].down;
        let from_hat = match index {
            0 => self.hat.1 < 0,
            1 => self.hat.1 > 0,
            2 => self.hat.0 < 0,
            3 => self.hat.0 > 0,
            _ => false,
        };
        let from_stick = match index {
            0 => self.stick[1] == Axis::Negative,
            1 => self.stick[1] == Axis::Positive,
            2 => self.stick[0] == Axis::Negative,
            3 => self.stick[0] == Axis::Positive,
            _ => false,
        };
        from_pad || from_hat || from_stick
    }

    /// When the held direction next repeats; `None` while no direction is held.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn next_due(&self) -> Option<Instant> {
        self.next_repeat
    }

    /// Repeats the held direction when its time came, keeping the 120 ms beat.
    pub(super) fn tick(&mut self, now: Instant, out: &mut impl FnMut(Action)) {
        let Some(direction) = self.current else {
            self.next_repeat = None;
            return;
        };
        let Some(due) = self.next_repeat else {
            return;
        };
        if now < due {
            return;
        }
        out(direction);
        // Skip any beat the reader slept through; the next one stays on the beat.
        let mut next = due + NEXT_REPEAT;
        while next <= now {
            next += NEXT_REPEAT;
        }
        self.next_repeat = Some(next);
    }
}

/// A key's state. A blocked key was held when reading started and counts only after a release.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, Copy, Default)]
struct Button {
    down: bool,
    blocked: bool,
}

#[cfg(any(target_os = "linux", windows))]
impl Button {
    /// Whether this press counts: not already down and not held from before reading started.
    fn press(&mut self) -> bool {
        if self.blocked || self.down {
            return false;
        }
        self.down = true;
        true
    }

    fn release(&mut self) {
        self.down = false;
        self.blocked = false;
    }

    #[cfg(any(windows, test))]
    fn block(&mut self) {
        self.blocked = true;
    }

    fn set(&mut self, down: bool) {
        if down {
            self.press();
        } else {
            self.release();
        }
    }
}

/// A stick along one axis: counts past half of its way and is free again below a third.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Axis {
    /// Reading just started: a stick held already waits until it is below a third.
    #[default]
    Held,
    Free,
    Positive,
    Negative,
}

#[cfg(any(target_os = "linux", windows))]
impl Axis {
    fn update(&mut self, value: i32) {
        let value = i64::from(value);
        let magnitude = value.abs();
        let engaged = if value >= AXIS_ENGAGE {
            Self::Positive
        } else if value <= -AXIS_ENGAGE {
            Self::Negative
        } else {
            Self::Free
        };
        *self = match *self {
            Self::Held if magnitude < AXIS_FREE => Self::Free,
            Self::Held => Self::Held,
            _ if magnitude < AXIS_FREE => Self::Free,
            _ if engaged != Self::Free => engaged,
            current => current,
        };
    }
}

/// One pad's complete control state, as XInput reports it on each poll: its button bits
/// (`xinput.h` `XINPUT_GAMEPAD_*`) and the left stick, x negative left and y positive up.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Snapshot {
    pub(super) buttons: u16,
    pub(super) left_x: i16,
    pub(super) left_y: i16,
}

/// The XInput button bits of the controls the launcher reads (`xinput.h`).
#[cfg(any(windows, test))]
mod xinput_bits {
    pub(super) const A: u16 = 0x1000;
    pub(super) const B: u16 = 0x2000;
    pub(super) const LEFT_SHOULDER: u16 = 0x0100;
    pub(super) const RIGHT_SHOULDER: u16 = 0x0200;
    pub(super) const DPAD_UP: u16 = 0x0001;
    pub(super) const DPAD_DOWN: u16 = 0x0002;
    pub(super) const DPAD_LEFT: u16 = 0x0004;
    pub(super) const DPAD_RIGHT: u16 = 0x0008;
}

/// Turns complete snapshots of a pad's controls into actions.
#[cfg(any(windows, test))]
#[derive(Debug)]
pub(super) struct Level {
    core: Core,
    buttons: u16,
}

#[cfg(any(windows, test))]
const LEVEL_BUTTONS: [(u16, u16); 8] = [
    (xinput_bits::A, code::BTN_SOUTH),
    (xinput_bits::B, code::BTN_EAST),
    (xinput_bits::LEFT_SHOULDER, code::BTN_TL),
    (xinput_bits::RIGHT_SHOULDER, code::BTN_TR),
    (xinput_bits::DPAD_UP, code::BTN_DPAD_UP),
    (xinput_bits::DPAD_DOWN, code::BTN_DPAD_DOWN),
    (xinput_bits::DPAD_LEFT, code::BTN_DPAD_LEFT),
    (xinput_bits::DPAD_RIGHT, code::BTN_DPAD_RIGHT),
];

#[cfg(any(windows, test))]
impl Level {
    /// The first snapshot of a pad while reading: buttons already down wait for their release,
    /// and the sticks count only after they have been let go once.
    pub(super) fn first(snapshot: Snapshot, now: Instant, out: &mut impl FnMut(Action)) -> Self {
        let mut core = Core::new();
        for (bit, code) in LEVEL_BUTTONS {
            if snapshot.buttons & bit != 0 {
                core.held(code);
            }
        }
        core.axis(code::ABS_X, i32::from(snapshot.left_x));
        core.axis(code::ABS_Y, -i32::from(snapshot.left_y));
        core.packet(now, out);
        Self {
            core,
            buttons: snapshot.buttons,
        }
    }

    /// A later snapshot of the same pad, which asks it again.
    pub(super) fn next(&mut self, snapshot: Snapshot, now: Instant, out: &mut impl FnMut(Action)) {
        for (bit, code) in LEVEL_BUTTONS {
            let was = self.buttons & bit != 0;
            let is = snapshot.buttons & bit != 0;
            if was != is {
                self.core.key(code, is);
            }
        }
        self.core.axis(code::ABS_X, i32::from(snapshot.left_x));
        self.core.axis(code::ABS_Y, -i32::from(snapshot.left_y));
        self.core.packet(now, out);
        self.core.tick(now, out);
        self.buttons = snapshot.buttons;
    }
}

#[cfg(all(test, any(target_os = "linux", windows)))]
#[path = "../../tests/unit/pad.rs"]
mod tests;
