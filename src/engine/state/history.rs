//! The play-time record: one file for each data folder, `logs/sixstar-history.json`.
//!
//! It holds a format number, the total of all play time in seconds and the runs, newest last, at
//! most five hundred. A run that falls off keeps its seconds in the total, so the total never
//! shrinks. The file is written the way the settings file is: a new file beside it, flushed, and
//! renamed over the old one, never through a link.
//!
//! While a game runs its entry is written at the start and once a minute, marked as running. The
//! next opening of the record finds an entry marked so whose game no longer holds the game lock
//! and closes it with the length it last had, as cut off; that happens once. A damaged file is
//! moved aside to `sixstar-history.damaged.json`, an older one of that name replaced, and a new
//! one begins. A file of a newer format is neither read nor written, and nothing is shown.
//!
//! The length is measured with a clock that does not run while the computer sleeps. Where the
//! system offers none, a gap of over two minutes between two looks counts as two minutes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::Settings;
use crate::engine::launch::{self, Holder};
use crate::engine::list::{List, Preset, Setting, When};
use crate::engine::preset::{self, Computer};
use crate::engine::saves::Build;
use crate::engine::watch::{Summary, Verdict};

/// The run log's folder, where the record lies beside the run logs.
const FOLDER: &str = "logs";
const FILE: &str = "sixstar-history.json";
const TEMP_FILE: &str = "sixstar-history.json.tmp";
const DAMAGED_FILE: &str = "sixstar-history.damaged.json";
/// The record's format; a file of a newer one is left alone.
const VERSION: u32 = 1;
/// How many runs the record keeps, newest last.
const KEPT_RUNS: usize = 500;
/// How often a running game's entry is brought up to date.
const WRITE_EVERY: Duration = Duration::from_mins(1);
/// The longest gap between two looks the clock without sleep-free time counts.
const LONGEST_GAP: Duration = Duration::from_mins(2);

/// One save at a time in this process, so two threads never share the temporary file.
static SAVE: Mutex<()> = Mutex::new(());

/// A clock a run's length is measured with: the wall clock for its start, and, where the system
/// offers one, a clock that stops while the computer sleeps. Tests hand in their own.
pub trait Clock: fmt::Debug + Send {
    /// The wall clock now.
    fn wall(&self) -> SystemTime;

    /// Time since this clock was made while the computer was awake, where the system offers a
    /// clock that stops while it sleeps; `None` where the system offers none, and a gap of over
    /// two minutes between two looks counts as two minutes.
    fn awake(&self) -> Option<Duration>;
}

/// The system's clocks: wall time, and, where the system offers one, a clock that stops while
/// the computer sleeps. On Windows the standard clock is not counted on to stop while the
/// computer sleeps, so the wall clock with the two-minute cap counts the length there.
#[derive(Debug)]
pub struct SystemClock {
    #[cfg(not(windows))]
    started: std::time::Instant,
}

impl SystemClock {
    /// A clock whose awake time counts from now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            #[cfg(not(windows))]
            started: std::time::Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }

    fn awake(&self) -> Option<Duration> {
        #[cfg(not(windows))]
        {
            Some(self.started.elapsed())
        }
        #[cfg(windows)]
        {
            None
        }
    }
}

/// The build a run played, as the list names it: no repository link is kept.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BuildInfo {
    /// The id the signed list gives it, its own for a larp from a person's repository, or `None`
    /// for the official larp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub version: String,
}

impl BuildInfo {
    /// The build `build` names, without any repository link.
    #[must_use]
    pub fn of(build: &Build) -> Self {
        Self {
            id: build.id.clone(),
            name: build.name.clone(),
            version: build.version.clone(),
        }
    }
}

/// The preset a run was started with.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PresetInfo {
    /// The id it has in the signed list; `None` for a preset of the person's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
}

impl PresetInfo {
    fn of(preset: &Preset) -> Self {
        Self {
            id: Some(preset.id.clone()),
            name: preset.name.clone(),
        }
    }

    fn from_chosen(chosen: Option<&preset::Chosen<'_>>) -> Option<Self> {
        match chosen? {
            preset::Chosen::Listed(picked) => Some(Self::of(picked.preset)),
            preset::Chosen::Own(picked) => Some(Self {
                id: None,
                name: picked.preset.name.clone(),
            }),
        }
    }

    /// The preset a start with `settings` on `computer` picks from `list`, with `resolved` the
    /// settings it gives larp. Where `computer` has no card, the settings identify an automatic
    /// profile's preset among the list's own, as the window on Windows has no card in its job.
    #[must_use]
    pub fn chosen(
        list: &List,
        settings: &Settings,
        computer: &Computer,
        resolved: &[Setting],
    ) -> Option<Self> {
        let chosen = preset::resolve(list, computer, &settings.profile, &settings.own_presets);
        let sure = computer.card.is_some()
            || match &chosen {
                Some(preset::Chosen::Listed(picked)) => {
                    picked.reason == preset::Reason::Chosen && picked.gone.is_none()
                }
                Some(preset::Chosen::Own(_)) | None => true,
            };
        if sure {
            return Self::from_chosen(chosen.as_ref());
        }
        let matches: Vec<&Preset> = list
            .presets
            .iter()
            .filter(|preset| settings_fit(preset, settings, resolved))
            .collect();
        match matches.as_slice() {
            [only] => Some(Self::of(only)),
            _ => Self::from_chosen(chosen.as_ref()),
        }
    }
}

/// Whether `preset`, with the person's single changes, could give the settings `resolved`.
fn settings_fit(preset: &Preset, settings: &Settings, resolved: &[Setting]) -> bool {
    let overridden = |name: &str| settings.profile_switches.contains_key(name);
    let given: BTreeMap<&str, &str> = resolved
        .iter()
        .map(|setting| (setting.name(), setting.value()))
        .filter(|&(name, _)| !overridden(name))
        .collect();
    let mut allowed: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut always: BTreeSet<&str> = BTreeSet::new();
    for choice in &preset.settings {
        let name = choice.setting.name();
        allowed
            .entry(name)
            .or_default()
            .push(choice.setting.value());
        if choice.when == When::default() {
            always.insert(name);
        }
    }
    given.iter().all(|(&name, &value)| {
        allowed
            .get(name)
            .is_some_and(|values| values.contains(&value))
    }) && always
        .iter()
        .all(|&name| overridden(name) || given.contains_key(name))
}

/// What a start played, kept with its run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Played {
    pub build: BuildInfo,
    pub preset: Option<PresetInfo>,
}

impl Played {
    /// What a start played: the build and the preset chosen from `list` for `settings` on
    /// `computer`, with `resolved` the settings the start gives larp.
    #[must_use]
    pub fn of(
        build: &Build,
        list: &List,
        settings: &Settings,
        computer: &Computer,
        resolved: &[Setting],
    ) -> Self {
        Self {
            build: BuildInfo::of(build),
            preset: PresetInfo::chosen(list, settings, computer, resolved),
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// The game runs still; the entry is brought up to date once a minute.
    Running,
    /// The game ended by itself.
    ByItself,
    /// The person stopped the game.
    Stopped,
    /// The game crashed.
    Crashed,
    /// The launcher stopped writing the run before its game ended, and its game no longer runs.
    CutOff,
}

impl Ending {
    fn of(verdict: &Verdict) -> Self {
        match verdict {
            Verdict::Stopped => Self::Stopped,
            Verdict::Ended => Self::ByItself,
            Verdict::Crashed(_) => Self::Crashed,
        }
    }
}

/// One run in the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The game's start, in seconds since 1970 UTC.
    pub started: u64,
    /// How long the game ran, in seconds.
    pub length: u64,
    pub ending: Ending,
    pub build: BuildInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<PresetInfo>,
    /// Average frames a second in the world, when larp's lines gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average: Option<f64>,
    /// Lowest frames a second in the world, when larp's lines gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lowest: Option<f64>,
    /// The most video memory used in the world, in MB, when larp's lines gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_memory: Option<u64>,
}

impl Run {
    /// Whether the run reached its world and larp's lines gave its frames: only those runs are
    /// sessions. A run without them still counts towards the play time.
    #[must_use]
    pub fn has_figures(&self) -> bool {
        self.average.is_some() && self.lowest.is_some()
    }
}

/// The record of one data folder, as `logs/sixstar-history.json` keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    version: u32,
    total: u64,
    runs: Vec<Run>,
}

/// What a file holds.
enum Contents {
    Ready(Record),
    Newer { version: u32 },
}

#[derive(Deserialize)]
struct Peek {
    version: u32,
}

impl Record {
    fn empty() -> Self {
        Self {
            version: VERSION,
            total: 0,
            runs: Vec::new(),
        }
    }

    /// Opens the record of `data_folder`.
    ///
    /// A damaged or unreadable file is moved aside to `sixstar-history.damaged.json`, an older
    /// one of that name replaced, and an empty record is returned; a new one begins at the next
    /// write. A file of a newer format is neither read nor written, and [`HistoryError::Newer`]
    /// says so. A run still marked as running whose game no longer holds the game lock is closed
    /// with the length it last had, as cut off, and saved; that happens once.
    ///
    /// # Errors
    ///
    /// [`HistoryError::Newer`] for a file of a newer format, and [`HistoryError::File`] when a
    /// damaged file cannot be moved aside.
    pub fn open(data_folder: &Path) -> Result<Self, HistoryError> {
        let _turn = lock_saves();
        let mut record = match read(data_folder)? {
            Contents::Ready(record) => record,
            Contents::Newer { version } => return Err(HistoryError::Newer { version }),
        };
        if !game_runs(data_folder) && record.runs.iter().any(|run| run.ending == Ending::Running) {
            for run in &mut record.runs {
                if run.ending == Ending::Running {
                    run.ending = Ending::CutOff;
                }
            }
            // A closing that cannot be written stays in this record; the next opening tries
            // again, and the seconds already counted in the total stay as they are.
            drop(save(data_folder, &record));
        }
        Ok(record)
    }

    /// All play time ever recorded in this data folder, in seconds, including runs that fell off
    /// the end of the list.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Every run kept, oldest first, newest last; at most five hundred.
    #[must_use]
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// The newest run, whatever ended it, running or cut off included.
    #[must_use]
    pub fn last(&self) -> Option<&Run> {
        self.runs.last()
    }

    /// The runs that reached their world and gave frames, newest first; runs without the figures
    /// stay out.
    pub fn sessions(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter().rev().filter(|run| run.has_figures())
    }

    /// The comparison of this record's sessions.
    #[must_use]
    pub fn comparison(&self) -> Comparison {
        Comparison::of(self.sessions())
    }
}

/// A run already begun in a data folder's record, kept up to date while the game runs.
#[derive(Debug)]
pub struct Running {
    data_folder: PathBuf,
    started: u64,
    build: BuildInfo,
    preset: Option<PresetInfo>,
    clock: Box<dyn Clock>,
    /// The start on the clock that stops while the computer sleeps, where there is one.
    base: Option<Duration>,
    /// The wall clock at the last look, for the clock that only has the wall.
    last_wall: SystemTime,
    elapsed: Duration,
    /// The greatest length measured so far, in seconds.
    length: u64,
    /// The measured time at the last write attempt.
    last_attempt: Duration,
    /// Whether the entry was written at least once, so later writes find it in the record.
    written: bool,
    /// Whether a file of a newer format stopped all writes for this run.
    blocked: bool,
}

/// Begins a run in the record of `data_folder`: writes its entry at once, marked as running with
/// length zero, and closes any run still marked running, which cannot still be going because
/// this start holds the game lock.
///
/// The returned run brings its entry up to date once a minute with [`Running::keep`] and ends it
/// with [`Running::end`]. The error says why the first entry could not be written; the run keeps
/// trying and the start goes on all the same. A file of a newer format is left alone: the error
/// is [`HistoryError::Newer`] and nothing is written.
#[must_use]
pub fn begin(
    data_folder: &Path,
    played: Played,
    clock: Box<dyn Clock>,
) -> (Running, Option<HistoryError>) {
    let wall = clock.wall();
    let base = clock.awake();
    let mut run = Running {
        data_folder: data_folder.to_owned(),
        started: utc_seconds(wall),
        build: played.build,
        preset: played.preset,
        clock,
        base,
        last_wall: wall,
        elapsed: Duration::ZERO,
        length: 0,
        last_attempt: Duration::ZERO,
        written: false,
        blocked: false,
    };
    let error = match run.write(Ending::Running, 0, None, None, None) {
        Ok(()) => None,
        Err(error) => {
            if matches!(error, HistoryError::Newer { .. }) {
                run.blocked = true;
            }
            Some(error)
        }
    };
    (run, error)
}

impl Running {
    /// Brings the run's entry up to date, at most once a minute: its length so far, still marked
    /// as running. Call it as often as the game is looked at; between minutes it writes nothing.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] when the entry cannot be written; the record keeps its last written entry
    /// and the next minute tries again. A file of a newer format is left alone after one
    /// [`HistoryError::Newer`].
    pub fn keep(&mut self) -> Result<(), HistoryError> {
        if self.blocked {
            return Ok(());
        }
        let elapsed = self.look();
        if elapsed.saturating_sub(self.last_attempt) < WRITE_EVERY {
            return Ok(());
        }
        self.last_attempt = elapsed;
        let length = elapsed.as_secs().max(self.length);
        self.length = length;
        match self.write(Ending::Running, length, None, None, None) {
            Ok(()) => Ok(()),
            Err(error) => {
                if matches!(error, HistoryError::Newer { .. }) {
                    self.blocked = true;
                }
                Err(error)
            }
        }
    }

    /// Ends the run's entry with how the game ended and, when it reached the world and larp's
    /// lines gave them, the average and lowest frames and the video memory. A run without those
    /// figures still counts towards the play time and stays out of the sessions.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] when the entry cannot be written; the record keeps its last written
    /// entry, which the next opening closes as cut off at its last written length. A file of a
    /// newer format is left alone.
    pub fn end(mut self, verdict: &Verdict, ran: Option<&Summary>) -> Result<(), HistoryError> {
        if self.blocked {
            return Ok(());
        }
        let elapsed = self.look();
        let length = elapsed.as_secs().max(self.length);
        let (average, lowest, video_memory) = match ran {
            Some(summary) => (
                Some(summary.average),
                Some(summary.lowest),
                summary.video_memory,
            ),
            None => (None, None, None),
        };
        self.write(Ending::of(verdict), length, average, lowest, video_memory)
    }

    /// Time this run has lasted so far: by the clock that stops while the computer sleeps where
    /// there is one, else by the gaps between looks, each at most two minutes.
    fn look(&mut self) -> Duration {
        if let Some(base) = self.base {
            if let Some(now) = self.clock.awake() {
                self.elapsed = now.saturating_sub(base);
            }
            return self.elapsed;
        }
        let wall = self.clock.wall();
        let gap = wall
            .duration_since(self.last_wall)
            .unwrap_or(Duration::ZERO)
            .min(LONGEST_GAP);
        self.last_wall = wall;
        self.elapsed = self.elapsed.saturating_add(gap);
        self.elapsed
    }

    /// Writes this run's entry into the record, adding a new run or bringing its own up to date.
    fn write(
        &mut self,
        ending: Ending,
        length: u64,
        average: Option<f64>,
        lowest: Option<f64>,
        video_memory: Option<u64>,
    ) -> Result<(), HistoryError> {
        let _turn = lock_saves();
        let mut record = match read(&self.data_folder)? {
            Contents::Ready(record) => record,
            Contents::Newer { version } => return Err(HistoryError::Newer { version }),
        };
        let ours = |run: &Run| {
            run.started == self.started && run.build == self.build && run.preset == self.preset
        };
        let found = if self.written {
            record.runs.iter().rposition(ours)
        } else {
            // A start that held the game lock before us can be closed now, as its game cannot
            // still be running beside ours.
            for prior in &mut record.runs {
                if prior.ending == Ending::Running {
                    prior.ending = Ending::CutOff;
                }
            }
            None
        };
        match found {
            Some(index) => {
                let run = &mut record.runs[index];
                let old = run.length;
                let length = length.max(old);
                run.length = length;
                run.ending = ending;
                run.average = average;
                run.lowest = lowest;
                run.video_memory = video_memory;
                record.total = record.total.saturating_add(length - old);
            }
            None => {
                record.runs.push(Run {
                    started: self.started,
                    length,
                    ending,
                    build: self.build.clone(),
                    preset: self.preset.clone(),
                    average,
                    lowest,
                    video_memory,
                });
                record.total = record.total.saturating_add(length);
                while record.runs.len() > KEPT_RUNS {
                    record.runs.remove(0);
                }
            }
        }
        record.version = VERSION;
        save(&self.data_folder, &record)?;
        self.written = true;
        Ok(())
    }
}

/// A group of sessions of one build and one preset.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The build's name.
    pub build_name: String,
    /// The build's version.
    pub build_version: String,
    /// The preset, when the runs name one.
    pub preset: Option<PresetInfo>,
    /// How many sessions the group holds.
    pub count: usize,
    /// The lowest session average, in frames a second.
    pub lowest: f64,
    /// The highest session average, in frames a second.
    pub highest: f64,
    /// The middle average: the median of the sessions' averages, the mean of the two middle
    /// ones for an even count.
    pub middle: f64,
}

/// The gap between two groups whose average ranges do not overlap.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    /// The index in [`Comparison::groups`] of the group with the higher middle average.
    pub faster: usize,
    /// The index in [`Comparison::groups`] of the group with the lower middle average.
    pub slower: usize,
    /// The faster group's middle average less the slower one's, in frames a second.
    pub gap: f64,
}

/// The comparison of a record's sessions: grouped by build name, build version and preset, with
/// the differences between groups set against each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub groups: Vec<Group>,
    pub differences: Vec<Difference>,
}

impl Comparison {
    fn of<'a>(sessions: impl Iterator<Item = &'a Run>) -> Self {
        let mut grouped: BTreeMap<(String, String, Option<PresetInfo>), Vec<f64>> = BTreeMap::new();
        for run in sessions {
            if let (Some(average), Some(_)) = (run.average, run.lowest) {
                grouped
                    .entry((
                        run.build.name.clone(),
                        run.build.version.clone(),
                        run.preset.clone(),
                    ))
                    .or_default()
                    .push(average);
            }
        }
        let mut groups: Vec<Group> = Vec::with_capacity(grouped.len());
        for ((build_name, build_version, preset), mut averages) in grouped {
            let lowest = averages.iter().copied().fold(f64::INFINITY, f64::min);
            let highest = averages.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let middle = median(&mut averages);
            groups.push(Group {
                build_name,
                build_version,
                preset,
                count: averages.len(),
                lowest,
                highest,
                middle,
            });
        }
        let mut differences = Vec::new();
        for (faster, high) in groups.iter().enumerate() {
            for (slower, low) in groups.iter().enumerate() {
                if faster == slower
                    || high.count < 3
                    || low.count < 3
                    || !comparable(high, low)
                    || high.lowest <= low.highest
                {
                    continue;
                }
                differences.push(Difference {
                    faster,
                    slower,
                    gap: high.middle - low.middle,
                });
            }
        }
        Self {
            groups,
            differences,
        }
    }
}

/// Whether two groups can be set against each other: those of one build, with its name and
/// version, or those of one preset. A group without a preset names none to share.
fn comparable(one: &Group, other: &Group) -> bool {
    (one.build_name == other.build_name && one.build_version == other.build_version)
        || (one.preset.is_some() && one.preset == other.preset)
}

/// The middle value of `values`: the median, the mean of the two middle values for an even
/// count.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        values[middle - 1].midpoint(values[middle])
    } else {
        values[middle]
    }
}

/// Why the history record could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    /// The record is of a format this launcher does not know: neither read nor written.
    #[error("the run history is a newer format (version {version})")]
    Newer { version: u32 },
    /// The record file could not be read, moved aside or written.
    #[error("cannot use the run history {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

/// Whether a game of `data_folder` holds its locks. A lock that cannot be opened counts as held:
/// a run is never called cut off while its game may still be going.
fn game_runs(data_folder: &Path) -> bool {
    match launch::holder(data_folder) {
        Ok(Some(Holder::Game)) | Err(_) => true,
        Ok(_) => false,
    }
}

fn lock_saves() -> MutexGuard<'static, ()> {
    SAVE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn utc_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Reads the record of `data_folder`, moving a damaged or unreadable file aside.
fn read(data_folder: &Path) -> Result<Contents, HistoryError> {
    let logs = data_folder.join(FOLDER);
    let path = logs.join(FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(Contents::Ready(Record::empty()));
        }
        Err(_unreadable) => {
            set_aside(data_folder)?;
            return Ok(Contents::Ready(Record::empty()));
        }
    };
    let peek: Peek = match serde_json::from_slice(&bytes) {
        Ok(peek) => peek,
        Err(_damaged) => return damaged(data_folder),
    };
    if peek.version > VERSION {
        return Ok(Contents::Newer {
            version: peek.version,
        });
    }
    if peek.version != VERSION {
        return damaged(data_folder);
    }
    match serde_json::from_slice::<Record>(&bytes) {
        Ok(record) => Ok(Contents::Ready(record)),
        Err(_damaged) => damaged(data_folder),
    }
}

/// Moves a damaged record aside and begins with an empty one.
fn damaged(data_folder: &Path) -> Result<Contents, HistoryError> {
    set_aside(data_folder)?;
    Ok(Contents::Ready(Record::empty()))
}

/// Moves the record to `sixstar-history.damaged.json`, replacing an older one of that name.
fn set_aside(data_folder: &Path) -> Result<(), HistoryError> {
    let logs = data_folder.join(FOLDER);
    let path = logs.join(FILE);
    let damaged = logs.join(DAMAGED_FILE);
    match fs::remove_file(&damaged) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            return Err(HistoryError::File {
                path: damaged,
                source: error,
            });
        }
        Ok(()) | Err(_) => {}
    }
    rename(&path, &damaged).map_err(|source| HistoryError::File { path, source })
}

/// Writes the record: a new file beside it, flushed, renamed over the old one, never through a
/// link.
fn save(data_folder: &Path, record: &Record) -> Result<(), HistoryError> {
    let logs = data_folder.join(FOLDER);
    fs::create_dir_all(&logs).map_err(|source| HistoryError::File {
        path: logs.clone(),
        source,
    })?;
    let path = logs.join(FILE);
    let temporary = logs.join(TEMP_FILE);
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|error| HistoryError::File {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    bytes.push(b'\n');
    let written = (|| -> io::Result<()> {
        // A link to a file of the person can have the name already: it is removed, never opened.
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            Ok(()) | Err(_) => {}
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        rename(&temporary, &path)?;
        #[cfg(target_os = "linux")]
        std::fs::File::open(&logs)?.sync_all()?;
        Ok(())
    })();
    if written.is_err() {
        drop(fs::remove_file(&temporary));
    }
    written.map_err(|source| HistoryError::File { path, source })
}

#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(to, || fs::rename(from, to))
}

#[cfg(not(windows))]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}
