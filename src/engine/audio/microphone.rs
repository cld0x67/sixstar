//! The thread that records the desktop's default input and hands it into the sandbox.

use std::io::{self, PipeReader, PipeWriter, Write};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;

use super::Way;
use super::bridge::{Bridge, Frame, RATE};
use super::desktop::{Address, Event};
use super::player::{Player, RETRY, Reach, Stage};

/// What the pipe into the sandbox holds, 50 ms. The program there takes up to the 20 ms it is
/// asked to hold at once, and the launcher comes about every 10 ms, both late on a busy computer.
const HOLDS: usize = RATE as usize * 50 / 1000;
const FRAME_BYTES: usize = size_of::<Frame>();

/// Hands the desktop's default input to the program at the other end of `pipe`.
///
/// `told` learns whether the desktop's sound server records for the game, each time that changes.
pub(super) fn start(
    pipe: PipeWriter,
    address: Option<Address>,
    told: impl Fn(bool) + Send + 'static,
) -> io::Result<Player> {
    rustix::io::ioctl_fionbio(&pipe, true)?;
    let holds = holds(&pipe)?;
    Player::spawn("microphone", move |stopped| {
        Work {
            holds,
            inward: Inward {
                pipe,
                bytes: Vec::new(),
            },
            stopped,
            address,
            start: Instant::now(),
            stage: Stage::Away {
                retry_at: Duration::ZERO,
            },
            reach: Reach::new(told),
            frames: Vec::new(),
            ended: false,
        }
        .run();
    })
}

/// What the bridge counts on the pipe to hold: [`HOLDS`], or less in a smaller pipe, which Linux
/// gives a person who has many pipes open (8 KiB past `fs.pipe-user-pages-soft`). What the bridge
/// gives beyond what the pipe holds is lost, each time.
fn holds(pipe: &PipeWriter) -> io::Result<usize> {
    Ok(HOLDS.min(rustix::pipe::fcntl_getpipe_size(pipe)? / FRAME_BYTES))
}

struct Work {
    /// In frames.
    holds: usize,
    inward: Inward,
    stopped: PipeReader,
    /// `None` in a session that has no sound server to find.
    address: Option<Address>,
    start: Instant,
    stage: Stage,
    reach: Reach,
    /// Kept for its memory.
    frames: Vec<Frame>,
    /// Nobody reads the pipe any more.
    ended: bool,
}

/// The pipe into the sandbox.
struct Inward {
    pipe: PipeWriter,
    /// Kept for its memory.
    bytes: Vec<u8>,
}

impl Inward {
    /// The whole frames in it.
    fn held(&self) -> io::Result<usize> {
        let bytes = rustix::io::ioctl_fionread(&self.pipe)?;
        Ok(usize::try_from(bytes).unwrap_or(usize::MAX) / FRAME_BYTES)
    }

    /// Writes what fits. What does not is lost, because the sandbox stands still.
    ///
    /// # Errors
    ///
    /// Nobody reads the pipe, or it took a part of a frame, after which no sample would be read
    /// where it starts.
    fn give(&mut self, frames: &[Frame]) -> io::Result<()> {
        self.bytes.clear();
        let samples = frames.as_flattened().iter();
        self.bytes
            .extend(samples.flat_map(|sample| sample.to_le_bytes()));
        let written = loop {
            match self.pipe.write(&self.bytes) {
                Ok(count) => break count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break 0,
                Err(error) => return Err(error),
            }
        };
        // Linux cuts a write of whole frames only between frames (measured 2026-12-13, Linux
        // 7.3: 13,203 writes of up to 3,000 frames beside random reads).
        if !written.is_multiple_of(FRAME_BYTES) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

/// What woke the thread.
#[derive(Debug, Clone, Copy)]
struct Woken {
    over: bool,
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
            if self.ended {
                return;
            }
        }
    }

    fn wait(&self) -> Result<Woken, Errno> {
        let timeout = self
            .stage
            .patience(self.address.as_ref(), self.start.elapsed());
        // The end of either pipe is told whatever is asked for.
        let mut files = vec![
            PollFd::new(&self.stopped, PollFlags::empty()),
            PollFd::new(&self.inward.pipe, PollFlags::empty()),
        ];
        if let Stage::Connected { desktop, .. } = &self.stage {
            files.push(desktop.poll_fd());
        }
        poll(&mut files, timeout.as_ref())?;
        let happened = |file: usize| files.get(file).map_or(PollFlags::empty(), PollFd::revents);
        Ok(Woken {
            over: (happened(0) | happened(1)).intersects(PollFlags::HUP | PollFlags::ERR),
            desktop: !happened(2).is_empty(),
        })
    }

    /// Fails when the desktop's sound server is gone.
    fn step(&mut self, now: Duration, woken: Woken) -> io::Result<()> {
        match &mut self.stage {
            Stage::Away { retry_at } => {
                if let Some(address) = &self.address
                    && now >= *retry_at
                {
                    self.stage = Stage::connect(address, Way::Microphone, now)?;
                }
                Ok(())
            }
            Stage::Connected {
                desktop, bridge, ..
            } => {
                if !woken.desktop {
                    return Ok(());
                }
                for event in desktop.listen()? {
                    match event {
                        Event::Opened(_) => {
                            *bridge = Some(Box::new(Bridge::new(now, self.holds)));
                            self.reach.tell(true);
                        }
                        // A recording is never asked for sound.
                        Event::Resized(_) | Event::Asked(_) => {}
                    }
                }
                self.frames.clear();
                desktop.take_recorded(&mut self.frames);
                let Some(bridge) = bridge else {
                    return Ok(());
                };
                let Ok(held) = self.inward.held() else {
                    self.ended = true;
                    return Ok(());
                };
                // What the pipe lacks of what the bridge gave it is what the sandbox took.
                let taken = bridge.holds().saturating_sub(held);
                if taken > 0 {
                    bridge.ask(now, taken);
                }
                // The desktop hands over what it kept while the launcher stood still: only the newest
                // of it plays.
                bridge.take(now, self.frames.drain(..));
                bridge.keep_live();
                bridge.give(&mut self.frames);
                if let Err(error) = self.inward.give(&self.frames) {
                    // A game that ended needs no microphone.
                    if error.kind() != io::ErrorKind::BrokenPipe {
                        self.reach.tell(false);
                    }
                    self.ended = true;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn inward() -> (Inward, PipeReader) {
        let (sandbox, pipe) = io::pipe().unwrap();
        rustix::io::ioctl_fionbio(&pipe, true).unwrap();
        let inward = Inward {
            pipe,
            bytes: Vec::new(),
        };
        (inward, sandbox)
    }

    #[test]
    fn what_the_pipe_holds_is_counted_in_frames() {
        let (mut inward, mut sandbox) = inward();
        inward.give(&[[0.5, -0.5]; 3]).unwrap();
        assert_eq!(inward.held().unwrap(), 3);
        let mut frame = [0; FRAME_BYTES];
        sandbox.read_exact(&mut frame).unwrap();
        assert_eq!(
            frame,
            [0.5_f32.to_le_bytes(), (-0.5_f32).to_le_bytes()].concat()[..]
        );
        assert_eq!(inward.held().unwrap(), 2);
        // Half a frame taken leaves one whole frame.
        sandbox.read_exact(&mut [0; FRAME_BYTES / 2]).unwrap();
        assert_eq!(inward.held().unwrap(), 1);
    }

    #[test]
    fn full_pipe_loses_what_does_not_fit() {
        let (mut inward, mut sandbox) = inward();
        let full = 64 * 1024 / FRAME_BYTES;
        inward.give(&vec![[0.25, 0.25]; full - 1]).unwrap();
        // Room for one frame of the two.
        inward.give(&[[1.0, 1.0], [0.5, 0.5]]).unwrap();
        assert_eq!(inward.held().unwrap(), full - 1);
        inward.give(&[[0.5, 0.5]]).unwrap();
        assert_eq!(inward.held().unwrap(), full);
        drop(inward);
        let mut taken = Vec::new();
        sandbox.read_to_end(&mut taken).unwrap();
        let (before, last) = taken.split_last_chunk::<FRAME_BYTES>().unwrap();
        assert_eq!(
            before,
            [0.25_f32.to_le_bytes(); 2].concat().repeat(full - 1)
        );
        assert_eq!(last[..], [0.5_f32.to_le_bytes(); 2].concat());
    }

    #[test]
    fn bridge_counts_on_no_more_than_a_small_pipe_holds() {
        let (_sandbox, pipe) = io::pipe().unwrap();
        // What Linux gives a person past `fs.pipe-user-pages-soft`: 1,024 frames, 21 ms.
        rustix::pipe::fcntl_setpipe_size(&pipe, 8192).unwrap();
        assert_eq!(holds(&pipe).unwrap(), 1024);
    }

    #[test]
    fn pipe_that_nobody_reads_ends_it() {
        let (mut inward, sandbox) = inward();
        drop(sandbox);
        let gone = inward.give(&[[0.5, 0.5]]).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::BrokenPipe);
    }
}
