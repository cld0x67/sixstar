//! Starts the game, as larp's own release does: umu starts `cmd /c` with a batch file, which starts
//! larp with its output in the run log and writes larp's exit code after it. The game runs in the
//! sandbox with its sound, or without the sandbox when the person turned it off. [`Game`] stops it
//! and says how it ended.
//!
//! [`plan`] decides everything and writes nothing, so what larp gets can be printed; [`start`]
//! carries it out.
//!
//! On Windows `larp.exe` is started directly, without a sandbox, in a job that ends with the
//! launcher, as larp's documented direct start and its own launcher's variables have it.

#[cfg(target_os = "linux")]
mod awake;
#[cfg(target_os = "linux")]
mod bench;
#[cfg(target_os = "linux")]
mod game;
pub mod graphics;
pub(crate) mod lock;
#[cfg(target_os = "linux")]
mod plan;
#[cfg(target_os = "linux")]
mod processes;
mod saved;
mod signals;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use awake::KeptAwake;
#[cfg(target_os = "linux")]
pub use bench::{Benched, Cut, Timing, Told, Usage, bench};
#[cfg(target_os = "linux")]
pub use game::{Desktop, Game, Outcome, StartError, Stopper, start};
#[cfg(target_os = "linux")]
pub(crate) use lock::GameLock;
pub use lock::{Holder, holder, is_running};
#[cfg(target_os = "linux")]
pub use plan::{Fence, Inputs, Isolation, PlanError, Route, Start, Switch, plan};
pub use saved::LeftOut;
pub(crate) use saved::typed_rows;
pub use signals::{Signals, stop_on_signals};
#[cfg(windows)]
pub use windows::{Game, Inputs, Outcome, PlanError, Start, StartError, Stopper, plan, start};
#[cfg(windows)]
pub(crate) use windows::{LARP_LOG, LARP_LOGS};

#[cfg(target_os = "linux")]
pub use super::watch::{Measure, Summary};
