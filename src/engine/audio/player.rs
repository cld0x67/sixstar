//! The thread that takes the game's sound out of the sandbox and plays it on the desktop.

use std::io::{self, PipeReader, PipeWriter, Read};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use super::bridge::{Bridge, CHANNELS, Frame};
use super::desktop::{Address, Desktop, Event};

/// How long until the desktop's sound server is tried again.
const RETRY: Duration = Duration::from_millis(250);
/// What a pipe holds unless somebody enlarges it.
const PIPE: usize = 64 * 1024;

/// Plays until it is dropped or nobody holds the other end of the pipe any more.
#[derive(Debug)]
pub(super) struct Player {
    /// Its end is the sign to stop.
    stop: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    pub(super) fn start(samples: PipeReader, address: Option<Address>) -> io::Result<Self> {
        rustix::io::ioctl_fionbio(&samples, true)?;
        let (stopped, stop) = io::pipe()?;
        let work = Work {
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
        };
        let thread = thread::Builder::new()
            .name("sound".to_owned())
            .spawn(move || work.run())?;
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
}

enum Stage {
    Away {
        retry_at: Duration,
    },
    Connected {
        desktop: Desktop,
        /// Stands as soon as the stream does.
        bridge: Option<Box<Bridge>>,
    },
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
            if self.step(now, woken).is_err() {
                // The server is not there, ended, or closed the stream. Another may come.
                self.stage = Stage::Away {
                    retry_at: now + RETRY,
                };
            }
        }
    }

    fn wait(&self) -> Result<Woken, Errno> {
        let mut samples = PollFlags::empty();
        let mut timeout = None;
        let mut desktop = None;
        match &self.stage {
            Stage::Away { retry_at } if self.address.is_some() => {
                let left = retry_at.saturating_sub(self.start.elapsed());
                timeout = Some(Timespec {
                    tv_sec: 0,
                    tv_nsec: left.subsec_nanos().into(),
                });
            }
            Stage::Away { .. } => {}
            Stage::Connected {
                desktop: connection,
                bridge,
            } => {
                if bridge.as_ref().is_some_and(|bridge| !bridge.is_full()) {
                    samples = PollFlags::IN;
                }
                let mut wanted = PollFlags::IN;
                wanted.set(PollFlags::OUT, connection.is_behind());
                desktop = Some(PollFd::new(connection, wanted));
            }
        }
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
                    self.stage = Stage::Connected {
                        desktop: Desktop::connect(address)?,
                        bridge: None,
                    };
                }
                Ok(())
            }
            Stage::Connected { desktop, bridge } => {
                if woken.desktop {
                    for event in desktop.listen()? {
                        match (event, bridge.as_mut()) {
                            (Event::Opened(length), _) => {
                                // What waits there is from before the stream.
                                drop(self.samples.read()?);
                                *bridge = Some(Box::new(Bridge::new(now, length)));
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

/// A sample as a part of full scale.
fn loudness(sample: [u8; 4]) -> f32 {
    i32::from_le_bytes(sample) as f32 / -(i32::MIN as f32)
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
