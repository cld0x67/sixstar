use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

/// Why nothing was started.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("bubblewrap is not installed: the sandbox needs it")]
    BubblewrapMissing,
    /// Covers the namespaces that Proton's own container makes inside the sandbox too.
    #[error("the system does not let bubblewrap make a sandbox: {message}")]
    NamespacesForbidden { message: String },
    #[error("{0} is not a full path")]
    NotAFullPath(PathBuf),
    #[error("{} holds a colon, which the game's start cannot pass on", .0.display())]
    Colon(PathBuf),
    #[error("{0} does not exist")]
    Missing(PathBuf),
    #[error("{path} cannot be opened: {source}")]
    Unreadable { path: PathBuf, source: io::Error },
    #[error("{folder} would show the game {protected}, which it must never see")]
    Protected { folder: PathBuf, protected: PathBuf },
    #[error("{folder} and {other} overlap, and the game may write one of them")]
    Overlap { folder: PathBuf, other: PathBuf },
    #[error("{}", crate::engine::list::refused_variable(&.0.to_string_lossy()))]
    Variable(OsString),
    #[error("{0} is no Wayland socket")]
    NoWaylandSocket(PathBuf),
    #[error("the game's output cannot go to a terminal: the game could type into it")]
    OutputIsATerminal,
    /// Gamepad nodes reach the game only when the watch that chose them guards them.
    #[error("gamepad nodes cannot be given without the watch that chose them")]
    Unwatched,
    /// A gamepad node of another form than the choice of pads gives.
    #[error("{0} cannot be given to the game as a gamepad node")]
    Node(PathBuf),
    /// Bubblewrap, or the step inside it before the game, gave up.
    #[error("the sandbox could not be set up: {message}")]
    Setup { message: String },
    #[error("the sandbox could not be started: {0}")]
    Start(io::Error),
}
