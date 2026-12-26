//! How a running game is doing, read from larp's log while it grows, and how the game ended.
//!
//! The caller starts and stops the game and tells [`Watch`] what it knows of the process: its
//! processor time while it runs, and how it ended. This part reads the log and nothing else; it
//! never stops a game, and a long silence is a fact for the person, never a reason.

mod credentials;
mod frames;
mod larp;
mod lines;
mod names;
mod report;
mod settings;
mod spelling;

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use frames::{Measure, Summary};
pub use larp::Known;
pub use report::{
    About, Card, KeptLog, LOG_TAIL, PcFacts, Person, RunReport, RunSource, ZIP_NAME, play_time,
    run_report, utc_time, without_sources,
};

/// How often the caller asks: what larp writes is known this long after at the latest.
pub const INTERVAL: Duration = Duration::from_millis(250);
/// A log without a new line for this long is said to be silent.
pub const SILENT_AFTER: Duration = Duration::from_mins(1);
/// How many of the last log lines an ending keeps.
pub const LAST_LINES: usize = 200;

/// Reads one run's log from its first byte on, as it grows.
#[derive(Debug)]
pub struct Watch {
    lines: lines::Lines,
    said: larp::Said,
    measure: Measure,
    last: VecDeque<String>,
    grew_at: Instant,
    processor_time_then: Duration,
}

/// What the log said so far, and how long it has been silent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// larp is preparing shaders, and the person waits.
    pub shaders: Option<Shaders>,
    /// The game has shown a picture.
    pub pictures: bool,
    pub silence: Option<Silence>,
    /// Why the log could not be read at the last ask. A log that is not there yet is no reason.
    pub unreadable: Option<io::ErrorKind>,
}

/// How far larp is with preparing shaders, in its own counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shaders {
    /// Shaders still to make, as larp last counted them.
    pub left: u64,
    /// How many there are in all, when larp named a total or a count rose: a total grows with
    /// each batch the title queues, and a first rise with none named gives the new count.
    pub all: Option<u64>,
}

/// No new log line for a while. Shaders keep a game silent and busy for half an hour on its first
/// start, so the processor time says whether it still works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silence {
    pub quiet_for: Duration,
    /// The processor time of the game's processes so far, as the caller counted it.
    pub processor_time: Duration,
    /// The part of it spent since the last log line.
    pub busy_meanwhile: Duration,
}

/// How the process ended, as the caller knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The person stopped the game.
    Stopped,
    /// The process ended by itself, with its exit code, or none when a signal ended it.
    ByItself { code: Option<i32> },
}

/// The end of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    pub verdict: Verdict,
    /// The last [`LAST_LINES`] lines of the log, oldest first, without terminal colours.
    pub last_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The person stopped the game.
    Stopped,
    /// The game ended by itself without an error.
    Ended,
    Crashed(Crash),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    /// larp's own exit code, or the process's when larp wrote none.
    pub code: Option<i32>,
    /// The first line that told of the failure.
    pub line: Option<String>,
    /// What larp documents for the line, or else for the exit code.
    pub known: Option<Known>,
}

impl Watch {
    /// Watches the log at `log`, which need not be there yet. Its silence counts from `now`.
    #[must_use]
    pub fn new(log: PathBuf, now: Instant) -> Self {
        Self {
            lines: lines::Lines::new(log),
            said: larp::Said::default(),
            measure: Measure::default(),
            last: VecDeque::with_capacity(LAST_LINES),
            grew_at: now,
            processor_time_then: Duration::ZERO,
        }
    }

    /// Reads what the log gained since the last ask. `processor_time` is the game's so far.
    pub fn poll(&mut self, now: Instant, processor_time: Duration) -> Status {
        let Self {
            lines,
            said,
            measure,
            last,
            ..
        } = self;
        let grew = lines.read(|piece| take(said, measure, last, piece));
        if grew {
            self.grew_at = now;
            self.processor_time_then = processor_time;
        }
        let quiet_for = now.saturating_duration_since(self.grew_at);
        Status {
            shaders: self.said.shaders(),
            pictures: self.said.pictures(),
            silence: (quiet_for >= SILENT_AFTER).then(|| Silence {
                quiet_for,
                processor_time,
                busy_meanwhile: processor_time.saturating_sub(self.processor_time_then),
            }),
            unreadable: self.lines.unreadable(),
        }
    }

    /// Whether the log said so far that the game reached its world.
    #[must_use]
    pub fn in_the_world(&self) -> bool {
        self.measure.in_the_world()
    }

    /// Reads the rest of the log, the unfinished last line too, and judges the run.
    #[must_use]
    pub fn end(self, ended: Ended) -> Ending {
        self.end_measured(ended).0
    }

    /// As [`Watch::end`], with what larp counted in the world; `None` for a game that never
    /// reached it, or whose log gives no frame rate there.
    #[must_use]
    pub fn end_measured(mut self, ended: Ended) -> (Ending, Option<Summary>) {
        let Self {
            lines,
            said,
            measure,
            last,
            ..
        } = &mut self;
        lines.read(|piece| take(said, measure, last, piece));
        lines.finish(|piece| take(said, measure, last, piece));
        let ending = Ending {
            verdict: self.said.verdict(ended),
            last_lines: self.last.into(),
        };
        (ending, self.measure.summary())
    }
}

fn take(
    said: &mut larp::Said,
    measure: &mut Measure,
    last: &mut VecDeque<String>,
    piece: lines::Piece,
) {
    let line = match piece {
        // Another log, or one cut short: what was counted before is not this log's.
        lines::Piece::Anew => {
            *measure = Measure::default();
            return;
        }
        lines::Piece::Line(line) => line,
    };
    said.line(&line);
    measure.line(&line);
    if last.len() == LAST_LINES {
        last.pop_front();
    }
    last.push_back(line);
}
