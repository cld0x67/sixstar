//! The reports a person copies or saves after a game: of the crash in front, and of any run in the
//! record. They hold what this launcher knows by name; every other text passes the [`Filter`].

use std::env;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::names::Filter;
use super::{Crash, Ending, Verdict, settings};
use crate::engine::state::{Proton, Settings, history};

/// How much of one log a run's report keeps, as its end.
pub const LOG_TAIL: u64 = 2 << 20;
/// The name the save dialog suggests for a run's report.
pub const ZIP_NAME: &str = "sixstar-report.zip";

/// What a report begins with: the same that stands beside its buttons in the window.
const CHECK_FIRST: &str = "Logs can still name you. Check and clean them before sharing.";

/// What ran, as the caller knows it.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    pub larp: &'a str,
    pub proton: &'a str,
    pub card: Option<&'a Card>,
    /// The lists switch and what the start let through, as its report line reads, when the
    /// switch was on: kept apart from the log's last lines, which a long game pushes out.
    pub lists: Option<&'a str>,
}

/// The card the game ran on, as far as the report names it: the card's name, its driver's name
/// and its version. A part that knows the system's cards fills one in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub driver: String,
    pub version: String,
}

#[cfg(any(target_os = "linux", windows))]
impl From<&crate::engine::hardware::Card> for Card {
    fn from(card: &crate::engine::hardware::Card) -> Self {
        Self {
            name: card.name.clone(),
            driver: card.driver.name.clone(),
            version: card.driver.version.clone(),
        }
    }
}

/// One run's log tail, as a report holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptLog {
    /// The log's file name in the log folder.
    pub name: String,
    /// The tail, already cut to [`LOG_TAIL`].
    pub text: String,
}

/// The computer's facts a report lists: the check's and the system's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcFacts {
    /// The card the game ran on, with its driver.
    pub card: Option<Card>,
    /// The computer's memory (RAM) in bytes.
    pub memory: Option<u64>,
    /// The processor's threads.
    pub threads: Option<u32>,
    /// The display's size in pixels.
    pub display: Option<(u32, u32)>,
    /// The processor's name, as far as the system says it.
    pub processor: String,
    /// The operating system and its version.
    pub system: String,
}

impl PcFacts {
    /// The check's facts of the card, the memory, the threads and the display, with what the
    /// system says now of the processor and the operating system.
    #[must_use]
    pub fn of(
        card: Option<Card>,
        memory: Option<u64>,
        threads: Option<u32>,
        display: Option<(u32, u32)>,
    ) -> Self {
        let (processor, system) = system_facts();
        Self {
            card,
            memory,
            threads,
            display,
            processor,
            system,
        }
    }
}

/// What a run's report is made of, before the person's names and secrets are taken out.
#[derive(Debug, Clone, Copy)]
pub struct RunSource<'a> {
    /// The run the report is for.
    pub run: &'a history::Run,
    /// The tail of the run's own log, while it is still kept.
    pub log: Option<&'a KeptLog>,
    /// The tails of the last three runs' logs that are still kept, newest first.
    pub recent: &'a [KeptLog],
    /// SixStar's settings, of which the report names those it knows.
    pub settings: &'a Settings,
    /// larp's settings files in the save set in use, by name, of which the report takes the keys
    /// of the settings table.
    pub build_settings: &'a [(String, String)],
    /// The computer's facts the check and the system gave.
    pub pc: &'a PcFacts,
}

/// A run's report as the person sees it, copies it and saves it: its text, and the other files
/// its ZIP holds beside `report.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub text: String,
    pub files: Vec<(String, String)>,
}

impl RunReport {
    /// The ZIP the SAVE button writes: `report.txt` and every other file of the report,
    /// redacted, compressed.
    ///
    /// # Errors
    ///
    /// An I/O error of the archive writer, which works on memory alone here.
    pub fn zip(&self) -> std::io::Result<Vec<u8>> {
        use std::io::{Cursor, Write};

        use zip::write::SimpleFileOptions;

        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let mut add = |name: &str, text: &str| -> std::io::Result<()> {
                writer
                    .start_file(name, options)
                    .map_err(|error| std::io::Error::other(error.to_string()))?;
                writer.write_all(text.as_bytes())
            };
            add("report.txt", &self.text)?;
            for (name, text) in &self.files {
                add(name, text)?;
            }
            writer
                .finish()
                .map_err(|error| std::io::Error::other(error.to_string()))?;
        }
        Ok(cursor.into_inner())
    }
}

/// All play time as a person reads it: "14 h 22 min", "42 min", or "less than a minute".
#[must_use]
pub fn play_time(seconds: u64) -> String {
    if seconds < 60 {
        return "less than a minute".to_owned();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {} min", minutes / 60, minutes % 60)
    }
}

/// A time in UTC as a person reads it: "2026-12-24 14:22 UTC".
#[must_use]
pub fn utc_time(seconds: u64) -> String {
    use crate::engine::list::Date;

    let days = seconds / 86_400;
    let mut year = 1970_u16;
    let mut end = 10_000_u16;
    while end - year > 1 {
        let mid = year.midpoint(end);
        let january = Date {
            year: mid,
            month: 1,
            day: 1,
        };
        if january.days() <= days {
            year = mid;
        } else {
            end = mid;
        }
    }
    let mut date = Date {
        year,
        month: 12,
        day: 1,
    };
    while date.month > 1 && date.days() > days {
        date.month -= 1;
    }
    let day = days - date.days() + 1;
    let hour = seconds / 3600 % 24;
    let minute = seconds / 60 % 60;
    format!(
        "{year:04}-{:02}-{day:02} {hour:02}:{minute:02} UTC",
        date.month
    )
}

/// How a run ended, as a report's line says it.
fn report_ending(ending: history::Ending) -> &'static str {
    match ending {
        history::Ending::Running => "still running",
        history::Ending::ByItself => "ended by itself",
        history::Ending::Stopped => "stopped",
        history::Ending::Crashed => "crashed",
        history::Ending::CutOff => "cut off",
    }
}

/// A run's report: its own row of numbers, its log while kept, the logs of the last three runs
/// still kept, and SixStar's settings, larp's settings and the computer's facts as they are now.
/// Of the settings it holds the values it knows; the logs are without `person`'s names, web
/// addresses, `sources` and lines that may hold a secret.
#[must_use]
pub fn run_report(source: &RunSource<'_>, person: &Person, sources: &[String]) -> RunReport {
    let filter = Filter::new(person, sources.iter().map(String::as_str));
    let own_log = source.log.map(|log| (&*log.name, filter.log(&log.text)));
    let recent: Vec<(&str, Option<String>)> = source
        .recent
        .iter()
        .map(|log| {
            let is_own = own_log.as_ref().is_some_and(|(own, _)| *own == log.name);
            (&*log.name, (!is_own).then(|| filter.log(&log.text)))
        })
        .collect();
    let launcher_settings = filter.hide(&settings::launcher(source.settings));
    let build_settings: Vec<(&str, String)> = source
        .build_settings
        .iter()
        .filter_map(|(name, contents)| Some((&**name, settings::larp(name, contents)?)))
        .collect();

    let mut text = format!("SixStar's report of a run.\n{CHECK_FIRST}\n");
    put_numbers(&mut text, source.run, &filter);
    match &own_log {
        Some((name, log)) => {
            put(&mut text, "the log of this run", format_args!(" ({name}):"));
            text.push_str(log);
        }
        None => text.push_str("the log of this run is no longer kept.\n"),
    }
    if recent.is_empty() {
        text.push_str("none of the last three runs' logs are kept.\n");
    } else {
        text.push_str("the last three runs' logs that are still kept:\n");
    }
    for (name, log) in &recent {
        match log {
            Some(log) => {
                put(&mut text, "== ", format_args!("{name} =="));
                text.push_str(log);
            }
            None => put(
                &mut text,
                "== ",
                format_args!("{name} (this run, above) =="),
            ),
        }
    }
    text.push_str("SixStar's settings now:\n");
    text.push_str(&launcher_settings);
    if build_settings.is_empty() {
        text.push_str("larp's settings files were not found.\n");
    }
    for (name, contents) in &build_settings {
        put(&mut text, "larp's settings now", format_args!(" ({name}):"));
        text.push_str(contents);
    }
    put_computer(&mut text, source.pc, &filter);

    let mut files: Vec<(String, String)> = Vec::new();
    let recent = recent
        .into_iter()
        .filter_map(|(name, log)| Some((name, log?)));
    for (name, log) in own_log.into_iter().chain(recent) {
        files.push((format!("logs/{name}"), log));
    }
    files.push(("launcher-settings.json".to_owned(), launcher_settings));
    for (name, contents) in build_settings {
        files.push((format!("build-settings/{name}"), contents));
    }
    RunReport { text, files }
}

/// Puts one line of `name` and `value` into `text`.
fn put(text: &mut String, name: &str, value: std::fmt::Arguments<'_>) {
    writeln!(text, "{name}{value}").expect("a string takes every text");
}

/// Puts what the record holds of `run` into `text`.
fn put_numbers(text: &mut String, run: &history::Run, filter: &Filter) {
    put(
        text,
        "launcher: ",
        format_args!("sixstar {}", env!("CARGO_PKG_VERSION")),
    );
    let started = utc_time(run.started);
    let (length, ending) = (play_time(run.length), report_ending(run.ending));
    put(text, "run: ", format_args!("{started}, {length}, {ending}"));
    let build = filter.hide(&format!("{} {}", run.build.name, run.build.version));
    put(text, "build: ", format_args!("{build}"));
    if let Some(preset) = &run.preset {
        // A preset without an id has the name the person gave it.
        let name = match preset.id {
            Some(_) => &filter.hide(&preset.name),
            None => "one of their own",
        };
        put(text, "preset: ", format_args!("{name}"));
    }
    let (Some(average), Some(lowest)) = (run.average, run.lowest) else {
        text.push_str("frames: none recorded\n");
        return;
    };
    put(text, "average: ", format_args!("{average:.0} FPS"));
    put(text, "lowest: ", format_args!("{lowest:.0} FPS"));
    if let Some(memory) = run.video_memory {
        put(
            text,
            "video memory: ",
            format_args!("{}", memory_text(memory)),
        );
    }
}

/// Puts the computer's facts into `text`.
fn put_computer(text: &mut String, pc: &PcFacts, filter: &Filter) {
    let unknown = || "unknown".to_owned();
    // A computer keeps the name its system gave it, as "fedora": only a kernel's own name, in the
    // brackets, can hold one the person chose.
    let system = match pc.system.split_once(" (") {
        Some((system, kernel)) => format!("{system} ({}", filter.hide(kernel)),
        None => filter.hide(&pc.system),
    };
    let facts = [
        ("card: ", card_text(pc.card.as_ref(), filter)),
        ("RAM: ", pc.memory.map_or_else(unknown, memory_sold)),
        (
            "threads: ",
            pc.threads
                .map_or_else(unknown, |threads| threads.to_string()),
        ),
        (
            "display: ",
            pc.display
                .map_or_else(unknown, |(width, height)| format!("{width}x{height}")),
        ),
        ("processor: ", filter.hide(&pc.processor)),
        ("OS: ", system),
    ];
    text.push_str("PC now:\n");
    for (name, fact) in facts {
        put(text, name, format_args!("{fact}"));
    }
}

fn card_text(card: Option<&Card>, filter: &Filter) -> String {
    card.map_or_else(
        || "unknown".to_owned(),
        |card| {
            filter.hide(&format!(
                "{}, driver {} {}",
                card.name, card.driver, card.version
            ))
        },
    )
}

/// Memory in MB as the window's last-game line reads it: "9.4 GB" with one decimal, or "512 MB"
/// under a gigabyte.
fn memory_text(mebibytes: u64) -> String {
    const GIB: u64 = 1 << 30;
    const NO_BREAK_SPACE: char = '\u{a0}';
    let bytes = mebibytes.saturating_mul(1 << 20);
    if bytes < GIB {
        return format!("{mebibytes}{NO_BREAK_SPACE}MB");
    }
    let tenths = u128::from(bytes) * 10 / u128::from(GIB);
    format!("{}.{}{NO_BREAK_SPACE}GB", tenths / 10, tenths % 10)
}

fn memory_sold(bytes: u64) -> String {
    if bytes < 1 << 30 {
        format!("{} MB", bytes >> 20)
    } else {
        format!("{} GB", bytes.saturating_add(1 << 29) >> 30)
    }
}

/// The processor and the operating system the launcher runs on, as far as it can read them.
fn system_facts() -> (String, String) {
    #[cfg(target_os = "linux")]
    {
        let processor = std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|text| {
                text.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    (key.trim() == "model name").then(|| value.trim().to_owned())
                })
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        let pretty = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                text.lines().find_map(|line| {
                    let value = line.strip_prefix("PRETTY_NAME=")?;
                    Some(value.trim().trim_matches('"').to_owned())
                })
            })
            .filter(|name| !name.is_empty());
        let uname = rustix::system::uname();
        let kernel = format!(
            "{} {} {}",
            uname.sysname().to_string_lossy(),
            uname.release().to_string_lossy(),
            uname.machine().to_string_lossy()
        );
        let system = match pretty {
            Some(name) => format!("{name} ({kernel})"),
            None => kernel,
        };
        (processor, system)
    }
    #[cfg(windows)]
    {
        let processor = env::var("PROCESSOR_IDENTIFIER")
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default());
        let system = match env::var("OS") {
            Ok(os) if !os.is_empty() => format!(
                "{os} ({})",
                env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default()
            ),
            _ => "Windows".to_owned(),
        };
        (processor, system)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let uname = rustix::system::uname();
        let processor = uname.machine().to_string_lossy().into_owned();
        let system = format!(
            "{} {}",
            uname.sysname().to_string_lossy(),
            uname.release().to_string_lossy()
        );
        (processor, system)
    }
}

/// The report's text without web addresses, and without the hosts and repositories of `sources`,
/// the addresses the person added, however the log spells them: a private host or a repository of
/// their own names the person as their user name does.
#[must_use]
pub fn without_sources<'a>(text: &str, sources: impl IntoIterator<Item = &'a str>) -> String {
    Filter::of_sources(sources).hide(text)
}

/// Whose names a report leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub user: String,
    pub host: String,
    pub home: PathBuf,
    /// The folders they chose, which can lie on a drive with their name.
    pub folders: Vec<PathBuf>,
}

impl Person {
    /// The person this launcher runs for, as far as the system says, which knows of no folder they
    /// chose.
    #[must_use]
    pub fn this() -> Self {
        #[cfg(unix)]
        let (user, host, home) = {
            let user = env::var("USER")
                .or_else(|_| env::var("LOGNAME"))
                .unwrap_or_default();
            let host = rustix::system::uname()
                .nodename()
                .to_string_lossy()
                .into_owned();
            let home = env::var_os("HOME").map_or_default(PathBuf::from);
            (user, host, home)
        };
        #[cfg(windows)]
        let (user, host, home) = {
            let user = env::var("USERNAME").unwrap_or_default();
            let host = env::var("COMPUTERNAME").unwrap_or_default();
            let home = env::var_os("USERPROFILE").map_or_default(PathBuf::from);
            (user, host, home)
        };
        Self {
            user,
            host,
            home,
            folders: Vec::new(),
        }
    }

    /// The same person with the folders `settings` name: the game's, the extra ones, the one their
    /// own Proton lies in, and the data folder, of which `data` is the one in use.
    #[must_use]
    pub fn with_folders_of(&self, settings: &Settings, data: Option<&Path>) -> Self {
        let parent = |path: &PathBuf| path.parent().map(Path::to_path_buf);
        let proton = match &settings.proton {
            Proton::Installed { path, .. } => parent(path),
            Proton::Tested { .. } | Proton::Unknown { .. } => None,
        };
        let chosen = [
            data.map(Path::to_path_buf),
            settings.data_folder.clone(),
            settings.game_folder.clone(),
            settings.game_exe.as_ref().and_then(parent),
            proton,
        ];
        let extra = settings.extra_folders.iter();
        Self {
            folders: chosen
                .into_iter()
                .flatten()
                .chain(extra.map(|folder| folder.path.clone()))
                .collect(),
            ..self.clone()
        }
    }
}

impl Ending {
    /// The versions, the card, the verdict and the last lines, as text to paste into a report.
    /// `watch_stopped` says that the launcher's controller watch stopped a stopped game, not the
    /// person.
    #[must_use]
    pub fn report(&self, about: &About<'_>, person: &Person, watch_stopped: bool) -> String {
        let filter = Filter::new(person, []);
        let card = card_text(about.card, &filter);
        let verdict = match &self.verdict {
            Verdict::Stopped if watch_stopped => "stopped by SixStar's controller watch".to_owned(),
            Verdict::Stopped => "stopped by the person".to_owned(),
            Verdict::Ended => "ended by itself without an error".to_owned(),
            Verdict::Crashed(crash) => crashed(crash, &filter),
        };
        let lists = about
            .lists
            .map_or_default(|lists| format!("lists: {}\n", filter.hide(lists)));
        let mut text = format!(
            "SixStar's report of a game.\n{CHECK_FIRST}\nlauncher: sixstar {}\nlarp: {}\nProton: \
             {}\ncard: {card}\n{lists}verdict: {verdict}\nthe last lines of the log:\n",
            env!("CARGO_PKG_VERSION"),
            filter.hide(about.larp),
            filter.hide(about.proton),
        );
        text.push_str(&filter.log(&self.last_lines.join("\n")));
        text
    }
}

fn crashed(crash: &Crash, filter: &Filter) -> String {
    let code = crash.code.map_or_else(
        || " without an exit code".to_owned(),
        |code| format!(" with exit code {code} (0x{:08X})", code.cast_unsigned()),
    );
    let known = crash
        .known
        .map_or_default(|known| format!(": {}", known.larp_words()));
    let line = crash
        .line
        .as_ref()
        .map_or_default(|line| format!("\nthe line: {}", filter.log(line).trim_end()));
    format!("crashed{code}{known}{line}")
}
