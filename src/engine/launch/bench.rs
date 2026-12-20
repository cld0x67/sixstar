//! A run nobody plays, for the README's chart and preset sheet: larp follows a route, the game is
//! stopped a set time after it reached the world, and what larp counted meanwhile is summed up,
//! beside what the game's processes used meanwhile: their memory and their share of the processor.
//!
//! The world begins with larp's first frame-rate line of 500 draws a frame or more: its title
//! screen and loading draw a few dozen. Everything is read from larp's own lines after that one.
//! larp counts a frame once per present of the title (`Meter::frame` in its `larp-gpu/src/host.rs`,
//! on the path of frame generation too), so the frames that frame generation adds are in none of
//! its counts.

use std::fmt;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use super::game::{Game, Outcome};
use super::processes;
use crate::engine::watch::{self, Status, lines::Lines};

/// A frame-rate line of this many draws a frame or more is a frame of the world.
const WORLD_DRAWS: u64 = 500;
/// What larp's lines about the card begin with, after their time and level.
const HOST: &str = "larp_gpu::host: ";
/// `<fps> fps, <ms> ms/frame (...), <draws> draws/frame; dropped per frame: ...`, every 5 s.
const FPS: &str = " fps, ";
const MS_PER_FRAME: &str = " ms/frame (";
const DRAWS: &str = " draws/frame; dropped per frame: ";
/// `times between presents over <n> frames: shortest <ms> ms, median <ms>, 95th percentile <ms>,
/// 99th <ms>, longest <ms>; ...`, just before the frame-rate line of the same 5 s.
const PRESENTS: &str = "times between presents over ";
/// `card memory, the system's count: the card's own in use <MB> MB of a budget of <MB> MB, ...`,
/// just after it.
const MEMORY: &str = "card memory, the system's count: the card's own in use ";
/// The share of frames below each time of a line of times between presents, in hundredths.
const MEDIAN: u64 = 50;
const P95: u64 = 95;
const P99: u64 = 99;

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

/// What larp counted in the world, in numbers alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// The time in the world that larp's frame-rate lines cover.
    pub seconds: f64,
    /// Frames a second over that time.
    pub average: f64,
    /// The lowest of larp's frame rates, each over about 5 s.
    pub lowest: f64,
    /// Frames a second at a time between frames that at most 1 % of the frames took longer than,
    /// as far as larp's lines of times between presents bound it: the true 1 % low is no lower.
    pub one_percent_low: Option<f64>,
    /// The frames counted in larp's lines of times between presents.
    pub frames: Option<u64>,
    /// The most of the card's own memory in use, in MB.
    pub video_memory: Option<u64>,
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
    let mut lines = Lines::new(game.log.clone());
    let mut measure = Measure::default();
    let mut world_at: Option<Instant> = None;
    let mut sampling = Sampling::default();
    while !game.has_ended() {
        let status = game.status();
        told(Told::Status(&status));
        lines.read(|line| measure.line(&line));
        let now = Instant::now();
        if world_at.is_none() && measure.in_the_world() {
            world_at = Some(now);
            told(Told::World(now.saturating_duration_since(started)));
        }
        if measure.in_the_world() {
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
    lines.read(|line| measure.line(&line));
    lines.finish(|line| measure.line(&line));
    Benched {
        outcome,
        world_after: world_at.map(|at| at.saturating_duration_since(started)),
        cut: sampling.cut,
        summary: measure.summary(),
        usage: sampling.used.usage(threads),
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
                (seconds > 0.0).then(|| 100.0 * busy / seconds / threads)
            });
        Usage {
            ram: self.resident.map(|bytes| bytes >> 20),
            processor_load: load,
        }
    }
}

/// Sums up larp's lines from the world on, one line at a time, without terminal colours.
#[derive(Debug, Default)]
pub struct Measure {
    /// larp's time of the last frame-rate line counted, the one that began the world first.
    last: Option<f64>,
    seconds: f64,
    /// Frames a second times the seconds they were counted over, summed.
    rated_frames: f64,
    lowest: Option<f64>,
    windows: Vec<Window>,
    video_memory: Option<u64>,
}

impl Measure {
    pub fn line(&mut self, line: &str) {
        let Some((head, message)) = line.split_once(HOST) else {
            return;
        };
        if let Some((fps, draws)) = frame_rate(message) {
            let Some(at) = head.split_whitespace().next().and_then(seconds) else {
                return;
            };
            match self.last {
                None if draws >= WORLD_DRAWS => self.last = Some(at),
                Some(last) if at > last => {
                    let seconds = at - last;
                    self.seconds += seconds;
                    self.rated_frames = fps.mul_add(seconds, self.rated_frames);
                    self.lowest = Some(self.lowest.map_or(fps, |lowest| lowest.min(fps)));
                    self.last = Some(at);
                }
                None | Some(_) => {}
            }
        } else if self.in_the_world() {
            if let Some(window) = presents(message) {
                self.windows.push(window);
            } else if let Some(used) = memory(message) {
                self.video_memory = Some(self.video_memory.map_or(used, |most| most.max(used)));
            }
        }
    }

    /// Whether larp wrote the line that begins the world.
    #[must_use]
    pub fn in_the_world(&self) -> bool {
        self.last.is_some()
    }

    /// What larp counted after the line that began the world, once it wrote a frame-rate line
    /// after that one.
    #[must_use]
    pub fn summary(&self) -> Option<Summary> {
        let lowest = self.lowest?;
        Some(Summary {
            seconds: self.seconds,
            average: self.rated_frames / self.seconds,
            lowest,
            one_percent_low: one_percent_low(&self.windows),
            frames: (!self.windows.is_empty())
                .then(|| self.windows.iter().map(|window| window.frames).sum()),
            video_memory: self.video_memory,
        })
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const NOT_SAID: &str = "not in larp's lines";
        writeln!(f, "measured: {:.1} s in the world", self.seconds)?;
        writeln!(f, "average: {:.1} fps", self.average)?;
        writeln!(f, "lowest: {:.1} fps over about 5 s", self.lowest)?;
        match self.one_percent_low {
            Some(fps) => writeln!(f, "1% low: {fps:.1} fps or more")?,
            None => writeln!(f, "1% low: {NOT_SAID}")?,
        }
        match self.frames {
            Some(frames) => writeln!(f, "frames: {frames}, without generated frames")?,
            None => writeln!(f, "frames: {NOT_SAID}")?,
        }
        match self.video_memory {
            Some(used) => writeln!(f, "video memory: {used} MB at most"),
            None => writeln!(f, "video memory: {NOT_SAID}"),
        }
    }
}

/// One line of times between presents: the frames of about 5 s.
#[derive(Debug, Clone, Copy)]
struct Window {
    frames: u64,
    /// The median, the 95th and the 99th percentile and the longest, in ms.
    times: [f64; 4],
}

impl Window {
    /// At most how many of its frames took longer than `ms`. larp names the time at place
    /// `round((n - 1) * share)` of the sorted times, which is no place before `floor`.
    fn longer_than(&self, ms: f64) -> u64 {
        let [median, p95, p99, longest] = self.times;
        let last = self.frames - 1;
        let after = |share: u64| last - last * share / 100;
        if ms < median {
            self.frames
        } else if ms < p95 {
            after(MEDIAN)
        } else if ms < p99 {
            after(P95)
        } else if ms < longest {
            after(P99)
        } else {
            0
        }
    }
}

/// The 1 % low that the lines bound: of the times they name, the shortest that at most 1 % of all
/// frames can have taken longer than.
fn one_percent_low(windows: &[Window]) -> Option<f64> {
    let frames: u64 = windows.iter().map(|window| window.frames).sum();
    let mut times: Vec<f64> = windows.iter().flat_map(|window| window.times).collect();
    times.sort_by(f64::total_cmp);
    // Fewer frames take longer than a longer time, so the times that fit come last.
    let first = times.partition_point(|&ms| {
        windows
            .iter()
            .map(|window| window.longer_than(ms))
            .sum::<u64>()
            * 100
            > frames
    });
    let ms = *times.get(first)?;
    (ms > 0.0).then(|| 1000.0 / ms)
}

/// Frames a second and draws a frame of a frame-rate line's message.
fn frame_rate(message: &str) -> Option<(f64, u64)> {
    let (fps, rest) = message.split_once(FPS)?;
    let (_, rest) = rest.split_once(MS_PER_FRAME)?;
    let (before, _) = rest.split_once(DRAWS)?;
    let (_, draws) = before.rsplit_once(' ')?;
    Some((amount(fps)?, draws.parse().ok()?))
}

fn presents(message: &str) -> Option<Window> {
    let rest = message.strip_prefix(PRESENTS)?;
    let (frames, rest) = rest.split_once(" frames: shortest ")?;
    let (_, rest) = rest.split_once(" ms, median ")?;
    let (median, rest) = rest.split_once(", 95th percentile ")?;
    let (p95, rest) = rest.split_once(", 99th ")?;
    let (p99, rest) = rest.split_once(", longest ")?;
    let (longest, _) = rest.split_once(';')?;
    let frames: u32 = frames.parse().ok()?;
    let times = [
        amount(median)?,
        amount(p95)?,
        amount(p99)?,
        amount(longest)?,
    ];
    // larp writes the line for two frames or more, its times sorted.
    let sorted = times.is_sorted_by(|shorter, longer| shorter <= longer);
    (frames >= 2 && sorted).then_some(Window {
        frames: u64::from(frames),
        times,
    })
}

fn memory(message: &str) -> Option<u64> {
    let (used, _) = message
        .trim_start()
        .strip_prefix(MEMORY)?
        .split_once(" MB")?;
    used.parse().ok()
}

/// A number larp wrote with `{:.1}`: neither negative nor endless.
fn amount(text: &str) -> Option<f64> {
    let value: f64 = text.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

/// Seconds since 1970 of larp's time, `2026-12-14T10:47:20.002370Z`.
fn seconds(stamp: &str) -> Option<f64> {
    let (date, time) = stamp.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.splitn(3, '-');
    let year: i32 = date.next()?.parse().ok()?;
    let month: i32 = date.next()?.parse().ok()?;
    let day: i32 = date.next()?.parse().ok()?;
    let mut time = time.splitn(3, ':');
    let hour: i32 = time.next()?.parse().ok()?;
    let minute: i32 = time.next()?.parse().ok()?;
    let second = amount(time.next()?)?;
    let fits = (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && second < 61.0;
    fits.then(|| {
        f64::from(days_since_1970(year, month, day))
            .mul_add(86_400.0, f64::from(hour * 3600 + minute * 60) + second)
    })
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar, after the well-known
/// `days_from_civil` algorithm. A year from 1970 to 9999 keeps every step far inside `i32`.
fn days_since_1970(year: i32, month: i32, day: i32) -> i32 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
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
