//! Starts the game, as larp's own release does: umu starts `cmd /c` with a batch file, which starts
//! larp with its output in the run log and writes larp's exit code after it. The game runs in the
//! sandbox with its sound, or without the sandbox when the person turned it off. [`Game`] stops it
//! and says how it ended.
//!
//! [`plan`] decides everything and writes nothing, so what larp gets can be printed; [`start`]
//! carries it out.

mod awake;
mod bench;
mod game;
mod lock;
mod plan;
mod processes;
mod signals;

pub use awake::KeptAwake;
pub use bench::{Benched, Cut, Measure, Summary, Timing, Told, bench};
pub use game::{Desktop, Game, Outcome, StartError, Stopper, start};
pub use lock::is_running;
pub use plan::{Fence, Inputs, Isolation, PlanError, Route, Start, Switch, plan};
pub use signals::{Signals, stop_on_signals};
