//! The threads that carry sound between the sandbox and the desktop, and the one that plays the
//! game's sound there.

use std::io::{self, PipeReader, PipeWriter, Read};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use super::Way;
use super::bridge::{Bridge, CHANNELS, Frame, loudness};
use super::desktop::{Address, Desktop, Event};

/// How long until the desktop's sound server is tried again.
pub(super) const RETRY: Duration = Duration::from_millis(250);
/// How long a server may take to open a stream, so that the caller learns within 2 s that it
/// cannot be reached. One that answers takes milliseconds.
const OPENING: Duration = Duration::from_secs(1);
/// What a pipe holds unless somebody enlarges it.
const PIPE: usize = 64 * 1024;

/// Carries sound until it is dropped or nobody holds the other end of its pipe to the sandbox any
/// more.
#[derive(Debug)]
pub(super) struct Player {
    /// Its end is the sign to stop.
    stop: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// Plays the game's sound on the desktop.
    ///
    /// `told` learns whether the desktop's sound server takes the sound, each time that changes.
    pub(super) fn start(
        samples: PipeReader,
        address: Option<Address>,
        told: impl Fn(bool) + Send + 'static,
    ) -> io::Result<Self> {
        rustix::io::ioctl_fionbio(&samples, true)?;
        Self::spawn("sound", move |stopped| {
            Work {
                samples: Samples {
                    pipe: samples,
                    buffer: vec![0; PIPE],
                    filled: 0,
                    given: 0,
                },
                stopped,
                address,
                start: Instant::now(),
                stage: Stage::Away {
                    retry_at: Duration::ZERO,
                },
                frames: Vec::new(),
                reach: Reach::new(told),
            }
            .run();
        })
    }

    /// Runs `work` on a thread named `name`, which ends when the pipe it is given ends.
    pub(super) fn spawn(
        name: &str,
        work: impl FnOnce(PipeReader) + Send + 'static,
    ) -> io::Result<Self> {
        let (stopped, stop) = io::pipe()?;
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || work(stopped))?;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            // A panic in there has already been reported, and there is no more sound to lose.
            drop(thread.join());
        }
    }
}

struct Work {
    samples: Samples,
    stopped: PipeReader,
    /// `None` in a session that has no sound server to find.
    address: Option<Address>,
    start: Instant,
    stage: Stage,
    /// Kept for its memory.
    frames: Vec<Frame>,
    reach: Reach,
}

/// Whether the sound gets through the desktop, as the caller was last told.
pub(super) struct Reach {
    told: Box<dyn Fn(bool) + Send>,
    reached: Option<bool>,
}

impl Reach {
    pub(super) fn new(told: impl Fn(bool) + Send + 'static) -> Self {
        Self {
            told: Box::new(told),
            reached: None,
        }
    }

    pub(super) fn tell(&mut self, reached: bool) {
        if self.reached != Some(reached) {
            self.reached = Some(reached);
            (self.told)(reached);
        }
    }
}

pub(super) enum Stage {
    Away {
        retry_at: Duration,
    },
    Connected {
        desktop: Desktop,
        /// Stands as soon as the stream does.
        bridge: Option<Box<Bridge>>,
        /// When a server that has not opened the stream yet counts as unreachable.
        opened_by: Duration,
    },
}

impl Stage {
    /// Connects to the server at `address` for a stream that goes `way`.
    pub(super) fn connect(address: &Address, way: Way, now: Duration) -> io::Result<Self> {
        Ok(Self::Connected {
            desktop: Desktop::connect(address, way)?,
            bridge: None,
            opened_by: now + OPENING,
        })
    }

    /// Whether the server took too long to open the stream: it is stuck, or too busy to be heard.
    pub(super) fn is_overdue(&self, now: Duration) -> bool {
        match self {
            Self::Connected {
                bridge: None,
                opened_by,
                ..
            } => now >= *opened_by,
            Self::Connected { .. } | Self::Away { .. } => false,
        }
    }

    /// How long the thread may sleep before it tries the server again or gives up on its answer,
    /// or `None` for as long as nothing happens.
    pub(super) fn patience(&self, address: Option<&Address>, now: Duration) -> Option<Timespec> {
        let until = match self {
            Self::Away { retry_at } if address.is_some() => retry_at,
            Self::Connected {
                bridge: None,
                opened_by,
                ..
            } => opened_by,
            Self::Away { .. } | Self::Connected { .. } => return None,
        };
        Timespec::try_from(until.saturating_sub(now)).ok()
    }
}

/// What woke the thread.
#[derive(Debug, Clone, Copy)]
struct Woken {
    over: bool,
    samples: bool,
    desktop: bool,
}

impl Work {
    fn run(mut self) {
        if self.address.is_none() {
            self.reach.tell(false);
        }
        loop {
            let woken = match self.wait() {
                Ok(woken) => woken,
                Err(Errno::INTR) => continue,
                // The kernel has no memory for the call.
                Err(_) => {
                    thread::sleep(RETRY);
                    continue;
                }
            };
            if woken.over {
                return;
            }
            let now = self.start.elapsed();
            if self.step(now, woken).is_err() || self.stage.is_overdue(now) {
                // The server is not there, ended, closed the stream or does not answer. Another may
                // come.
                self.stage = Stage::Away {
                    retry_at: now + RETRY,
                };
                self.reach.tell(false);
            }
        }
    }

    fn wait(&self) -> Result<Woken, Errno> {
        let timeout = self
            .stage
            .patience(self.address.as_ref(), self.start.elapsed());
        let (samples, desktop) = match &self.stage {
            Stage::Away { .. } => (PollFlags::empty(), None),
            Stage::Connected {
                desktop, bridge, ..
            } => {
                let room = bridge.as_ref().is_some_and(|bridge| !bridge.is_full());
                let samples = if room {
                    PollFlags::IN
                } else {
                    PollFlags::empty()
                };
                (samples, Some(desktop.poll_fd()))
            }
        };
        // The end of either pipe is told whatever is asked for.
        let stopped = PollFd::new(&self.stopped, PollFlags::empty());
        let mut files = vec![stopped, PollFd::new(&self.samples.pipe, samples)];
        files.extend(desktop);
        poll(&mut files, timeout.as_ref())?;
        let happened = |file: usize| files.get(file).map_or(PollFlags::empty(), PollFd::revents);
        Ok(Woken {
            over: (happened(0) | happened(1)).intersects(PollFlags::HUP | PollFlags::ERR),
            samples: happened(1).contains(PollFlags::IN),
            desktop: !happened(2).is_empty(),
        })
    }

    fn step(&mut self, now: Duration, woken: Woken) -> io::Result<()> {
        match &mut self.stage {
            Stage::Away { retry_at } => {
                if let Some(address) = &self.address
                    && now >= *retry_at
                {
                    self.stage = Stage::connect(address, Way::Speakers, now)?;
                }
                Ok(())
            }
            Stage::Connected {
                desktop, bridge, ..
            } => {
                if woken.desktop {
                    for event in desktop.listen()? {
                        match (event, bridge.as_mut()) {
                            (Event::Opened(length), _) => {
                                // What waits there is from before the stream.
                                drop(self.samples.read()?);
                                *bridge = Some(Box::new(Bridge::new(now, length)));
                                self.reach.tell(true);
                            }
                            (Event::Resized(length), Some(bridge)) => bridge.resize(length),
                            (Event::Asked(frames), Some(bridge)) => bridge.ask(now, frames),
                            (Event::Resized(_) | Event::Asked(_), None) => {}
                        }
                    }
                }
                let Some(bridge) = bridge else {
                    return Ok(());
                };
                if woken.samples {
                    bridge.take(now, self.samples.read()?);
                }
                self.frames.clear();
                bridge.give(&mut self.frames);
                desktop.play(&self.frames)
            }
        }
    }
}

/// The end of the pipe that comes out of the sandbox. Every byte in it is the game's own choice:
/// whole numbers are read, because each of them is a sample no louder than full scale.
struct Samples {
    pipe: PipeReader,
    buffer: Vec<u8>,
    /// How much of the buffer is filled, and how much of that was given out as whole frames.
    filled: usize,
    given: usize,
}

impl Samples {
    /// Takes what is there, up to the length of the buffer.
    fn read(&mut self) -> io::Result<impl Iterator<Item = Frame>> {
        self.buffer.copy_within(self.given..self.filled, 0);
        self.filled -= self.given;
        self.given = 0;
        match self.pipe.read(&mut self.buffer[self.filled..]) {
            Ok(count) => self.filled += count,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
        let (samples, _) = self.buffer[..self.filled].as_chunks();
        let (frames, _) = samples.as_chunks::<CHANNELS>();
        self.given = size_of_val(frames);
        Ok(frames.iter().map(|frame| frame.map(loudness)))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn frame_that_comes_in_pieces_is_put_together() {
        let (pipe, mut game) = io::pipe().unwrap();
        rustix::io::ioctl_fionbio(&pipe, true).unwrap();
        let mut samples = Samples {
            pipe,
            buffer: vec![0; 12],
            filled: 0,
            given: 0,
        };
        let mut read = || samples.read().unwrap().collect::<Vec<_>>();
        assert_eq!(read(), [] as [Frame; 0], "nothing is there yet");
        // Half of full scale, the loudest sample there is, and silence.
        let sound = [0x4000_0000, i32::MIN, 0, 0x4000_0000, i32::MIN, 0]
            .map(i32::to_le_bytes)
            .concat();
        let (start, end) = sound.split_at(11);
        game.write_all(start).unwrap();
        assert_eq!(read(), [[0.5, -1.0]]);
        game.write_all(end).unwrap();
        assert_eq!(read(), [[0.0, 0.5]]);
        assert_eq!(read(), [[-1.0, 0.0]]);
        assert_eq!(read(), [] as [Frame; 0]);
    }
}
