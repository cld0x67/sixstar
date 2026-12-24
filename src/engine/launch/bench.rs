//! A run nobody plays, for the README's chart and preset sheet: larp follows a route, the game is
//! stopped a set time after it reached the world, and what larp counted meanwhile is summed up, as
//! after every game, beside what the game's processes used meanwhile: their memory and their share
//! of the processor.

use std::fmt;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use super::game::{Game, Outcome};
use super::processes;
use crate::engine::watch::{self, Status, Summary};

/// When the bench stops the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// This long after the game reached the world; without it the game runs until it ends or is
    /// stopped.
    pub seconds: Option<Duration>,
    /// A game that has not reached the world this long after the start is stopped.
    pub limit: Duration,
}

/// Why the bench stopped the game itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// It ran the seconds asked for in the world.
    Measured,
    /// It had not reached the world at the limit.
    NeverInTheWorld,
}

/// What the bench learns while the game runs. The callee must return at once.
#[derive(Debug)]
pub enum Told<'a> {
    Status(&'a Status),
    /// The game reached the world this long after the start.
    World(Duration),
    /// The system refused to stop the game; the bench asks again.
    NotStopped(&'a io::Error),
}

/// How a bench run went.
#[derive(Debug)]
pub struct Benched {
    pub outcome: Outcome,
    /// How long after the start the launcher saw the game reach the world.
    pub world_after: Option<Duration>,
    /// Set when the bench stopped the game itself.
    pub cut: Option<Cut>,
    /// What larp counted in the world, when it wrote a frame-rate line there.
    pub summary: Option<Summary>,
    /// What the game's processes used in the world.
    pub usage: Usage,
}

/// What the game's processes used while the bench measured, in numbers alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usage {
    /// The most its processes held resident at once, in MiB.
    pub ram: Option<u64>,
    /// Their processor time over the time that passed, as a share of the whole processor: 100 when
    /// every thread of the computer was busy.
    pub processor_load: Option<f64>,
}

impl fmt::Display for Usage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const NOT_MEASURED: &str = "not measured";
        match self.ram {
            Some(mib) => writeln!(f, "ram: {mib} MiB at most")?,
            None => writeln!(f, "ram: {NOT_MEASURED}")?,
        }
        match self.processor_load {
            Some(load) => writeln!(f, "processor load: {load:.1}% of the whole processor")?,
            None => writeln!(f, "processor load: {NOT_MEASURED}")?,
        }
        Ok(())
    }
}

/// Watches `game` until it ends, and stops it as `timing` says. Then sums up larp's lines, and
/// what the game's processes used from the world on: the most memory they held, and their processor
/// time between the first and the last look in the world over that time, as a share of the
/// `threads` of the computer.
///
/// `told` learns the game's status at each look, and when the game reached the world.
#[must_use]
pub fn bench(
    mut game: Game,
    timing: Timing,
    threads: Option<u32>,
    mut told: impl FnMut(Told<'_>),
) -> Benched {
    let started = Instant::now();
    let mut world_at: Option<Instant> = None;
    let mut sampling = Sampling::default();
    while !game.has_ended() {
        let status = game.status();
        told(Told::Status(&status));
        let now = Instant::now();
        if world_at.is_none() && game.in_the_world() {
            world_at = Some(now);
            told(Told::World(now.saturating_duration_since(started)));
        }
        if game.in_the_world() {
            sampling.look(now, game.usage());
        }
        let due = match world_at {
            Some(at) => timing
                .seconds
                .filter(|&seconds| now.saturating_duration_since(at) >= seconds)
                .map(|_| Cut::Measured),
            None => (now.saturating_duration_since(started) >= timing.limit)
                .then_some(Cut::NeverInTheWorld),
        };
        if sampling.cut.is_none()
            && let Some(due) = due
            && let Err(error) = sampling.stop(due, game.stop())
        {
            told(Told::NotStopped(&error));
        }
        thread::sleep(watch::INTERVAL);
    }
    let outcome = game.wait();
    Benched {
        world_after: world_at.map(|at| at.saturating_duration_since(started)),
        cut: sampling.cut,
        summary: outcome.ran.clone(),
        usage: sampling.used.usage(threads),
        outcome,
    }
}

/// The figures the bench takes while the game is in the world. A Stop the game accepted ends
/// them: teardown can leave no process of the game to read, and a look with none would replace
/// the valid processor time with none.
#[derive(Debug, Default)]
struct Sampling {
    used: Used,
    /// Why the bench stopped the game itself, set once the game accepted the Stop.
    cut: Option<Cut>,
}

impl Sampling {
    fn look(&mut self, now: Instant, usage: processes::Usage) {
        if self.cut.is_none() {
            self.used.look(now, usage);
        }
    }

    fn stop(&mut self, due: Cut, answer: io::Result<()>) -> io::Result<()> {
        if answer.is_ok() {
            self.cut = Some(due);
        }
        answer
    }
}

/// What the game's processes used, kept from look to look in the world.
#[derive(Debug, Default)]
struct Used {
    /// The most memory the processes held at one look, in bytes.
    resident: Option<u64>,
    /// The first look in the world and the last one, with the processor time at each.
    first: Option<(Instant, Duration)>,
    last: Option<(Instant, Duration)>,
}

impl Used {
    fn look(&mut self, now: Instant, usage: processes::Usage) {
        if let Some(bytes) = usage.resident {
            self.resident = Some(self.resident.map_or(bytes, |most| most.max(bytes)));
        }
        let look = Some((now, usage.processor_time));
        if self.first.is_none() {
            self.first = look;
        }
        self.last = look;
    }

    fn usage(&self, threads: Option<u32>) -> Usage {
        let load = self
            .first
            .zip(self.last)
            .and_then(|((start, then), (end, now))| {
                let seconds = end.checked_duration_since(start)?.as_secs_f64();
                let busy = now.checked_sub(then)?.as_secs_f64();
                let threads = f64::from(threads.filter(|&threads| threads > 0)?);
                (seconds > 0.0).then(|| 100.0 * busy / seconds / threads.min(1.0))
            });
        Usage {
            ram: self.resident.map(|bytes| bytes >> 20),
            processor_load: load,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::{Duration, Instant};

    use super::super::processes;
    use super::{Cut, Sampling, Usage, Used};

    fn look(seconds: u64, resident: Option<u64>) -> processes::Usage {
        processes::Usage {
            processor_time: Duration::from_secs(seconds),
            resident,
        }
    }

    /// A look whose processes could not be read says nothing about memory, never 0, and one that
    /// could keeps the most it saw.
    #[test]
    fn a_look_that_could_not_read_the_memory_leaves_it_absent() {
        let now = Instant::now();
        let look = |resident| processes::Usage {
            processor_time: Duration::ZERO,
            resident,
        };
        let mut used = Used::default();
        used.look(now, look(None));
        assert_eq!(used.usage(Some(4)).ram, None);
        used.look(now, look(Some(64 << 20)));
        used.look(now, look(None));
        assert_eq!(used.usage(Some(4)).ram, Some(64));
    }

    /// Two looks in the world followed by a successful Stop keep their load and peak through
    /// teardown, where the game's processes are gone: no look after the Stop counts.
    #[test]
    fn a_look_after_a_successful_stop_keeps_the_in_world_figures() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut two = Sampling::default();
        two.look(at(0), look(1, Some(100 << 20)));
        two.look(at(1), look(2, Some(80 << 20)));
        let mut teardown = Sampling::default();
        teardown.look(at(0), look(1, Some(100 << 20)));
        teardown.look(at(1), look(2, Some(80 << 20)));
        teardown
            .stop(Cut::Measured, Ok(()))
            .expect("the Stop was accepted");
        teardown.look(at(2), look(0, None));
        assert_eq!(teardown.cut, Some(Cut::Measured));
        assert_eq!(
            teardown.used.usage(Some(2)),
            Usage {
                ram: Some(100),
                processor_load: Some(50.0),
            }
        );
        assert_eq!(teardown.used.usage(Some(2)), two.used.usage(Some(2)));
    }

    /// A refused Stop leaves the measurement open, so later looks count.
    #[test]
    fn a_refused_stop_keeps_taking_looks() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut sampling = Sampling::default();
        sampling.look(at(0), look(1, Some(100 << 20)));
        sampling.look(at(1), look(2, Some(80 << 20)));
        let error = sampling
            .stop(Cut::Measured, Err(io::Error::other("refused")))
            .expect_err("the refused Stop is reported");
        assert_eq!(error.to_string(), "refused");
        assert_eq!(sampling.cut, None);
        sampling.look(at(2), look(4, Some(90 << 20)));
        sampling
            .stop(Cut::Measured, Ok(()))
            .expect("the later Stop was accepted");
        sampling.look(at(3), look(0, None));
        assert_eq!(sampling.cut, Some(Cut::Measured));
        assert_eq!(
            sampling.used.usage(Some(2)),
            Usage {
                ram: Some(100),
                processor_load: Some(75.0),
            }
        );
    }

    /// One look in the world has no span to divide processor time by, so it claims no load.
    #[test]
    fn a_single_look_never_claims_a_load() {
        let mut sampling = Sampling::default();
        sampling.look(Instant::now(), look(1, Some(100 << 20)));
        assert_eq!(
            sampling.used.usage(Some(2)),
            Usage {
                ram: Some(100),
                processor_load: None,
            }
        );
    }
}
