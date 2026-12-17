use std::fmt;
use std::io;

/// Why the game has no sound system and was not started.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not installed: the game's sound needs it")]
    Missing(Program),
    #[error("the game's sound did not start: {0} failed")]
    Failed(Program),
    /// The sandbox, or what starts the sound in it, ended before the sound stood.
    #[error("the sandbox ended before the game's sound stood")]
    Ended,
    /// The sandbox still runs, and nothing in it tells how far it came.
    #[error("the sandbox does not say whether the game's sound stands")]
    NoAnswer,
    #[error("the game's sound could not be set up: {0}")]
    Setup(#[from] io::Error),
    /// The real sound server is on, and the session names neither of its sockets.
    #[error("the desktop's sound server has no socket where the session names one")]
    NoDesktopServer,
}

/// A program of the host that runs inside the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    PipeWire,
    WirePlumber,
    PipeWirePulse,
    /// Asks the sound server in the sandbox whether it stands.
    Pactl,
    /// Plays the silence that shows whether a sound would be heard.
    Pacat,
}

impl Program {
    pub(super) const ALL: [Self; 5] = [
        Self::PipeWire,
        Self::WirePlumber,
        Self::PipeWirePulse,
        Self::Pactl,
        Self::Pacat,
    ];

    /// What the file of the program is called.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::PipeWire => "pipewire",
            Self::WirePlumber => "wireplumber",
            Self::PipeWirePulse => "pipewire-pulse",
            Self::Pactl => "pactl",
            Self::Pacat => "pacat",
        }
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
