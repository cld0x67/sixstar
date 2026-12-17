//! Lets the game be heard, and hear, without showing it the sound system of the person's desktop.
//!
//! The sandbox gets a sound system of its own, whose only output is a pipe. [`Audio`] takes the
//! samples out of that pipe and plays them on the desktop's default output. With the microphone on,
//! it records the desktop's default input into another pipe, which is the sandbox's default input.
//! Nothing but samples passes between the two sides.

mod bridge;
mod desktop;
mod error;
mod microphone;
mod player;

use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Read};
use std::os::fd::{OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fmt, mem};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

pub use error::{Error, Program};

use desktop::Address;
use player::Player;

const INSIDE: &str = include_str!("audio/inside.sh");
/// The numbers [`INSIDE`] knows its descriptors by. A POSIX shell takes one digit.
const HEARD: RawFd = 7;
const SAMPLES: RawFd = 8;
const WORD: RawFd = 9;

/// The folders the sandbox finds programs in.
const PROGRAMS: [&str; 3] = ["/usr/local/bin", "/usr/bin", "/bin"];

/// [`INSIDE`] gives up after 15 seconds. This is later, for when it cannot even do that.
const PATIENCE: Duration = Duration::from_secs(20);

/// What the person switched.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Whether the game is heard. It finds an output either way.
    pub sound: bool,
    /// Whether the game hears the desktop's default input. Otherwise it can record only its own
    /// sound.
    pub microphone: bool,
}

/// Whether sound gets through the desktop's sound server one way, told each time that changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reach {
    pub way: Way,
    /// `false` while the desktop's sound server cannot be reached, or after it dropped or refused
    /// the stream. The game plays on, and the launcher keeps trying.
    pub reached: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// The game's sound to the desktop's default output.
    Speakers,
    /// The desktop's default input to the game.
    Microphone,
}

/// What to start in the sandbox instead of the game itself.
///
/// It needs `/usr`, an `XDG_RUNTIME_DIR` that it may write and that holds no sound system, and a
/// process 1 that takes in processes without a parent.
#[derive(Debug)]
pub struct Inside {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// Each with the number it must have inside. The launcher keeps no copy: their end is how
    /// [`Audio`] learns that the sandbox is gone.
    pub descriptors: Vec<(RawFd, OwnedFd)>,
}

/// The launcher's side of the game's sound. The sound ends when this is dropped and when the sandbox
/// ends.
#[derive(Debug)]
pub struct Audio {
    word: PipeReader,
    /// `None` when the game is not heard.
    _player: Option<Player>,
    microphone: Microphone,
    told: Told,
}

#[derive(Debug)]
enum Microphone {
    Off,
    /// The way into the sandbox, until the game runs.
    Waiting(PipeWriter),
    /// While the game runs.
    Recording {
        _player: Player,
    },
}

/// The caller's `told`, which each way's thread calls.
#[derive(Clone)]
struct Told(Arc<Mutex<dyn FnMut(Reach) + Send>>);

impl Told {
    fn tell(&self, reach: Reach) {
        let mut told = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // A panic in there has been reported, and the sound goes on without that one tell.
        drop(panic::catch_unwind(AssertUnwindSafe(|| told(reach))));
    }

    /// What a thread of `way` calls.
    fn way(&self, way: Way) -> impl Fn(bool) + Send + 'static {
        let told = self.clone();
        move |reached| told.tell(Reach { way, reached })
    }
}

impl fmt::Debug for Told {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Told")
    }
}

/// Finds the first program that the game's sound needs and this system lacks.
///
/// # Errors
///
/// [`Error::Missing`], naming it.
pub fn check() -> Result<(), Error> {
    let is_there = |program: &Program| {
        PROGRAMS
            .iter()
            .any(|folder| is_program(&Path::new(folder).join(program.name())))
    };
    match Program::ALL.iter().find(|program| !is_there(program)) {
        Some(&missing) => Err(Error::Missing(missing)),
        None => Ok(()),
    }
}

impl Audio {
    /// Prepares the sound for a game, and says what to start in its place.
    ///
    /// `told` learns each change of [`Reach`] of each way that is on, the first one included, on a
    /// thread of the sound's own: it must return at once. Only when the microphone cannot be
    /// recorded at all is it told so inside [`Audio::wait`].
    ///
    /// # Errors
    ///
    /// What [`check`] finds, or [`Error::Setup`].
    pub fn start(
        settings: Settings,
        program: PathBuf,
        arguments: impl IntoIterator<Item = OsString>,
        told: impl FnMut(Reach) + Send + 'static,
    ) -> Result<(Self, Inside), Error> {
        check()?;
        let told = Told(Arc::new(Mutex::new(told)));
        let (word, inner_word) = io::pipe()?;
        let mut descriptors = vec![(WORD, inner_word.into())];
        let (player, sound) = if settings.sound {
            let (samples, inner_samples) = io::pipe()?;
            descriptors.push((SAMPLES, inner_samples.into()));
            let address = Address::of_this_session();
            let player = Player::start(samples, address, told.way(Way::Speakers))?;
            (Some(player), "out")
        } else {
            (None, "silent")
        };
        let (microphone, hearing) = if settings.microphone {
            let (inner_heard, heard) = io::pipe()?;
            descriptors.push((HEARD, inner_heard.into()));
            (Microphone::Waiting(heard), "in")
        } else {
            (Microphone::Off, "none")
        };
        let inside = Inside {
            program: "/bin/sh".into(),
            arguments: ["-c", INSIDE, "sh", sound, hearing]
                .into_iter()
                .map(Into::into)
                .chain([program.into()])
                .chain(arguments)
                .collect(),
            descriptors,
        };
        let audio = Self {
            word,
            _player: player,
            microphone,
            told,
        };
        Ok((audio, inside))
    }

    /// Blocks until the sound stands in the sandbox and the game starts, which takes about half a
    /// second. Only then is the microphone recorded.
    ///
    /// # Errors
    ///
    /// The game has not started. [`Error::Failed`] names the program that is to blame, after 15
    /// seconds at most, and the sandbox ends by itself. After [`Error::NoAnswer`] the caller has to
    /// end it, or the game may still start.
    pub fn wait(&mut self) -> Result<(), Error> {
        self.wait_for(PATIENCE)?;
        if let Microphone::Waiting(heard) = mem::replace(&mut self.microphone, Microphone::Off) {
            let told = self.told.way(Way::Microphone);
            match microphone::start(heard, Address::of_this_session(), told) {
                Ok(player) => self.microphone = Microphone::Recording { _player: player },
                // The game plays on without it.
                Err(_) => self.told.tell(Reach {
                    way: Way::Microphone,
                    reached: false,
                }),
            }
        }
        Ok(())
    }

    fn wait_for(&mut self, patience: Duration) -> Result<(), Error> {
        let start = Instant::now();
        let mut word = Vec::new();
        loop {
            let left = patience.saturating_sub(start.elapsed());
            let timeout = Timespec::try_from(left).map_err(io::Error::other)?;
            match poll(
                &mut [PollFd::new(&self.word, PollFlags::IN)],
                Some(&timeout),
            ) {
                Ok(0) => return Err(Error::NoAnswer),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(error) => return Err(Error::Setup(error.into())),
            }
            let mut buffer = [0; 16];
            match self.word.read(&mut buffer)? {
                0 => return Err(Error::Ended),
                count => word.extend(&buffer[..count]),
            }
            if word == b"ready\n" {
                return Ok(());
            }
            let failed = Program::ALL
                .into_iter()
                .find(|program| word.strip_suffix(b"\n") == Some(program.name().as_bytes()));
            if let Some(program) = failed {
                return Err(Error::Failed(program));
            }
        }
    }
}

fn is_program(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// One that hears the sandbox on `word`, with nothing else on.
    fn listening(word: PipeReader) -> Audio {
        Audio {
            word,
            _player: None,
            microphone: Microphone::Off,
            told: Told(Arc::new(Mutex::new(|_| {}))),
        }
    }

    #[test]
    fn word_from_the_sandbox_is_understood_also_in_pieces() {
        for (pieces, expected) in [
            (vec!["ready\n"], "Ok(())"),
            (vec!["rea", "dy\n"], "Ok(())"),
            (vec!["pipewire-", "pulse\n"], "Err(Failed(PipeWirePulse))"),
            (vec!["pipewire\n"], "Err(Failed(PipeWire))"),
            // It ended in the middle of the word, or without one.
            (vec!["ready"], "Err(Ended)"),
            (vec![], "Err(Ended)"),
        ] {
            let (word, mut inside) = io::pipe().unwrap();
            for piece in &pieces {
                inside.write_all(piece.as_bytes()).unwrap();
            }
            drop(inside);
            let mut audio = listening(word);
            let found = format!("{:?}", audio.wait_for(Duration::from_secs(60)));
            assert_eq!(found, expected, "{pieces:?}");
        }
    }

    #[test]
    fn sandbox_that_says_nothing_is_given_up() {
        let (word, _inside) = io::pipe().unwrap();
        let mut audio = listening(word);
        let found = audio.wait_for(Duration::from_millis(20));
        assert!(matches!(found, Err(Error::NoAnswer)), "{found:?}");
    }
}
