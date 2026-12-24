//! The report a person copies after a game, without their user name, host name and home folder.

use std::env;
use std::fmt::Write as _;
use std::path::{Component, PathBuf};

use super::{Crash, Ending, Verdict};
use crate::engine::state::history;

/// How much of one log a run's report keeps, as its end.
pub const LOG_TAIL: u64 = 2 << 20;
/// The name the save dialog suggests for a run's report.
// PLACEHOLDER(copy): the file name the save dialog suggests for a report ZIP.
pub const ZIP_NAME: &str = "sixstar-report.zip";

const BEST_EFFORT: &str = "SixStar's report of a game. The user name, the host name and the home \
                           folder are taken out where they were found; that is best effort, so read \
                           it before you share it.";
const HOME: &str = "~";
const USER: &str = "<user>";
const HOST: &str = "<host>";
const ADDRESS: &str = "<address>";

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

/// What a run's report holds, before the person's names and secrets are taken out.
#[derive(Debug, Clone, Copy)]
pub struct RunSource<'a> {
    /// The run the report is for.
    pub run: &'a history::Run,
    /// The tail of the run's own log, while it is still kept.
    pub log: Option<&'a KeptLog>,
    /// The tails of the last three runs' logs that are still kept, newest first.
    pub recent: &'a [KeptLog],
    /// SixStar's settings as its file holds them.
    pub launcher_settings: &'a str,
    /// larp's settings files in the save set in use, by name.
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
// PLACEHOLDER(copy): how a run's length and the play time are written.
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
// PLACEHOLDER(copy): how a run's ending is written in its report.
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
/// still kept, SixStar's settings, larp's settings and the computer's facts, with `person`'s names
/// and `sources`' addresses and secrets taken out.
#[must_use]
pub fn run_report(source: &RunSource<'_>, person: &Person, sources: &[String]) -> RunReport {
    let target = |text: &str| clean(text, person, sources);
    let run = source.run;
    let mut text = String::new();
    // PLACEHOLDER(copy): the report's first lines and its lines for a run's numbers.
    text.push_str("SixStar's report of a run.\nRead it before you share it.\n");
    writeln!(text, "launcher: sixstar {}", env!("CARGO_PKG_VERSION"))
        .expect("a string takes every text");
    writeln!(
        text,
        "run: {}, {}, {}",
        utc_time(run.started),
        play_time(run.length),
        report_ending(run.ending)
    )
    .expect("a string takes every text");
    writeln!(text, "build: {} {}", run.build.name, run.build.version)
        .expect("a string takes every text");
    if let Some(preset) = &run.preset {
        writeln!(text, "preset: {}", preset.name).expect("a string takes every text");
    }
    match (run.average, run.lowest) {
        (Some(average), Some(lowest)) => {
            writeln!(text, "average: {average:.0} FPS").expect("a string takes every text");
            writeln!(text, "lowest: {lowest:.0} FPS").expect("a string takes every text");
            if let Some(memory) = run.video_memory {
                writeln!(text, "video memory: {}", memory_text(memory))
                    .expect("a string takes every text");
            }
        }
        _ => text.push_str("frames: none recorded\n"),
    }
    // PLACEHOLDER(copy): the report's log lines: a run's own log, and whether it is still kept.
    match source.log {
        Some(log) => {
            writeln!(text, "the log of this run ({}):", log.name)
                .expect("a string takes every text");
            text.push_str(&target(&log.text));
            if !log.text.ends_with('\n') {
                text.push('\n');
            }
        }
        None => text.push_str("the log of this run is no longer kept.\n"),
    }
    // PLACEHOLDER(copy): the report's heading over the last three runs' logs, its line when none
    // of them is kept, and its line for this run's own log among them.
    if source.recent.is_empty() {
        text.push_str("none of the last three runs' logs are kept.\n");
    } else {
        text.push_str("the last three runs' logs that are still kept:\n");
        for log in source.recent {
            if source.log.is_some_and(|own| own.name == log.name) {
                writeln!(text, "== {} (this run, above) ==", log.name)
                    .expect("a string takes every text");
                continue;
            }
            writeln!(text, "== {} ==", log.name).expect("a string takes every text");
            text.push_str(&target(&log.text));
            if !log.text.ends_with('\n') {
                text.push('\n');
            }
        }
    }
    // PLACEHOLDER(copy): the report's headings over SixStar's settings and larp's settings.
    text.push_str("SixStar's settings:\n");
    text.push_str(&target(source.launcher_settings));
    if !source.launcher_settings.ends_with('\n') {
        text.push('\n');
    }
    if source.build_settings.is_empty() {
        // PLACEHOLDER(copy): the report's line when larp's settings files were not found.
        text.push_str("larp's settings files were not found.\n");
    } else {
        for (name, contents) in source.build_settings {
            writeln!(text, "larp's settings ({name}):").expect("a string takes every text");
            text.push_str(&target(contents));
            if !contents.ends_with('\n') {
                text.push('\n');
            }
        }
    }
    // PLACEHOLDER(copy): the report's lines of the computer's facts.
    let card = source.pc.card.as_ref().map_or_else(
        || "unknown".to_owned(),
        |card| format!("{}, driver {} {}", card.name, card.driver, card.version),
    );
    let or_unknown = |text: Option<String>| text.unwrap_or_else(|| "unknown".to_owned());
    text.push_str("PC:\n");
    writeln!(text, "card: {card}").expect("a string takes every text");
    writeln!(
        text,
        "RAM: {}",
        or_unknown(source.pc.memory.map(memory_sold))
    )
    .expect("a string takes every text");
    writeln!(
        text,
        "threads: {}",
        or_unknown(source.pc.threads.map(|threads| threads.to_string()))
    )
    .expect("a string takes every text");
    writeln!(
        text,
        "display: {}",
        or_unknown(
            source
                .pc
                .display
                .map(|(width, height)| format!("{width}x{height}"))
        )
    )
    .expect("a string takes every text");
    writeln!(text, "processor: {}", source.pc.processor).expect("a string takes every text");
    writeln!(text, "OS: {}", source.pc.system).expect("a string takes every text");

    let mut files: Vec<(String, String)> = Vec::new();
    let mut add = |name: String, contents: String| {
        if files.iter().all(|(other, _)| *other != name) {
            files.push((name, contents));
        }
    };
    if let Some(log) = source.log {
        add(format!("logs/{}", log.name), target(&log.text));
    }
    for log in source.recent {
        add(format!("logs/{}", log.name), target(&log.text));
    }
    add(
        "launcher-settings.json".to_owned(),
        target(source.launcher_settings),
    );
    for (name, contents) in source.build_settings {
        add(format!("build-settings/{name}"), target(contents));
    }
    RunReport { text, files }
}

/// A report's text without the person's names, addresses and secrets.
fn clean(text: &str, person: &Person, sources: &[String]) -> String {
    let text = without_sources(text, sources.iter().map(String::as_str));
    let text = person.hide(&text);
    hide_secrets(&text)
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

const SECRET: &str = "<secret>";
const EMAIL: &str = "<email>";
const PUNCT: &str = "\"'.,;:()[]{}<>";

/// The key names whose value is a secret, in small letters with `_` for any run of punctuation.
const SECRET_KEYS: [&str; 25] = [
    "password",
    "passwd",
    "pwd",
    "pass",
    "token",
    "secret",
    "apikey",
    "api_key",
    "access_key",
    "secret_key",
    "private_key",
    "client_secret",
    "authorization",
    "auth_token",
    "credential",
    "credentials",
    "cookie",
    "session",
    "account",
    "account_id",
    "accountid",
    "user_id",
    "userid",
    "webhook",
    "login",
];

/// A key word that names its secret value with a space or a colon after it.
const BARE_KEYS: [&str; 12] = [
    "password",
    "passwd",
    "pwd",
    "token",
    "secret",
    "apikey",
    "api_key",
    "bearer",
    "authorization",
    "credential",
    "credentials",
    "webhook",
];

/// The beginnings of well-known certificates and keys.
const TOKEN_PREFIXES: [&str; 17] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "AKIA",
    "ASIA",
    "ya29.",
];

/// Emails, account ids, tokens, API keys, passwords and webhook addresses, taken out of a report.
/// Web addresses, webhooks among them, were already taken out by [`without_sources`]. When a
/// value could be a secret it is taken out, so the report hides more when unsure.
fn hide_secrets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // A secret key stood alone: the next value is its secret.
    let mut pending = false;
    // "account" stood alone: an "id" after it names the key.
    let mut expecting_id = false;
    // A secret whose quoted value has not ended yet.
    let mut quoted: Option<char> = None;
    while !rest.is_empty() {
        let space = rest
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(rest.len());
        out.push_str(&rest[..space]);
        rest = &rest[space..];
        if rest.is_empty() {
            break;
        }
        let length = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (token, after) = rest.split_at(length);
        rest = after;
        if let Some(quote) = quoted {
            if let Some(at) = token.find(quote) {
                out.push_str(&token[at + quote.len_utf8()..]);
                quoted = None;
            }
            continue;
        }
        // A stand-in is done already.
        if token.starts_with('<') && token.ends_with('>') && token.len() > 2 {
            out.push_str(token);
            continue;
        }
        let (lead, core, trail) = split_punctuation(token);
        let normalized = normalize(core);
        if pending {
            if BARE_KEYS.contains(&normalized.as_str())
                || matches!(normalized.as_str(), "id" | "is" | "was" | "are")
                || core.is_empty()
                || normalized.is_empty()
            {
                out.push_str(token);
                continue;
            }
            out.push_str(lead);
            out.push_str(SECRET);
            out.push_str(trail);
            pending = false;
            expecting_id = false;
            if let Some(quote) = lead.chars().find(|c| *c == '"' || *c == '\'')
                && !trail.contains(quote)
            {
                quoted = Some(quote);
            }
            continue;
        }
        if expecting_id {
            expecting_id = false;
            if normalized == "id" {
                pending = true;
                out.push_str(token);
                continue;
            }
        }
        // `key=value`, `key: value`, `"key":"value"`, and further pairs in one token.
        if let Some((redacted, waits, open)) = hide_pairs(token) {
            out.push_str(&redacted);
            pending = waits;
            expecting_id = false;
            quoted = open;
            continue;
        }
        if normalized == "account" {
            expecting_id = true;
            out.push_str(token);
            continue;
        }
        if BARE_KEYS.contains(&normalized.as_str()) {
            pending = true;
            out.push_str(token);
            continue;
        }
        if is_email(core) {
            out.push_str(lead);
            out.push_str(EMAIL);
            out.push_str(trail);
            continue;
        }
        if is_token(core) {
            out.push_str(lead);
            out.push_str(SECRET);
            out.push_str(trail);
            continue;
        }
        out.push_str(token);
    }
    out
}

/// A token's `key=value` pairs, as in settings JSON or a web query, with every secret value
/// hidden: the token as it should stand, whether a secret key waits for its value in the next
/// token, and a quote left open by a value that goes on in the next token. `None` when the token
/// holds no secret key.
fn hide_pairs(token: &str) -> Option<(String, bool, Option<char>)> {
    let mut out = String::with_capacity(token.len());
    let mut changed = false;
    let mut pending = false;
    let mut open: Option<char> = None;
    // A token split off the middle of a quoted word starts inside its quote: its first quote
    // closes that word, and the commas inside the word are not boundaries.
    let mut quote: Option<char> = if token.starts_with('"') || token.starts_with('\'') {
        None
    } else if token.matches('"').count() % 2 == 1 {
        Some('"')
    } else if token.matches('\'').count() % 2 == 1 {
        Some('\'')
    } else {
        None
    };
    let mut start = 0;
    let mut index = 0;
    loop {
        let at_end = index >= token.len();
        let next = if at_end {
            None
        } else {
            token[index..].chars().next()
        };
        let boundary =
            at_end || (quote.is_none() && next.is_some_and(|c| matches!(c, ',' | ';' | '&')));
        if boundary {
            let segment = &token[start..index];
            if let Some(at) = segment.find(['=', ':']) {
                let key = normalize(&segment[..at]);
                if is_secret_key(&key) {
                    let value = &segment[at + 1..];
                    let (value_lead, value_core, value_trail) = split_punctuation(value);
                    if value_core.is_empty() {
                        pending = true;
                        out.push_str(segment);
                    } else {
                        out.push_str(&segment[..=at]);
                        out.push_str(value_lead);
                        out.push_str(SECRET);
                        out.push_str(value_trail);
                        changed = true;
                        open = value_lead
                            .chars()
                            .find(|c| *c == '"' || *c == '\'')
                            .filter(|quote| !value_trail.contains(*quote));
                    }
                } else {
                    out.push_str(segment);
                }
            } else {
                out.push_str(segment);
            }
            if at_end {
                break;
            }
            let boundary_char = next.expect("a boundary before the end is a character");
            out.push(boundary_char);
            index += boundary_char.len_utf8();
            start = index;
            continue;
        }
        let ch = next.expect("a character before the end");
        if ch == '"' || ch == '\'' {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            }
        }
        index += ch.len_utf8();
    }
    if !changed && !pending {
        return None;
    }
    Some((out, pending, open))
}

/// The punctuation around a word: the quotes and brackets before it, the word, and what follows.
fn split_punctuation(token: &str) -> (&str, &str, &str) {
    let start = token
        .find(|c: char| !PUNCT.contains(c))
        .unwrap_or(token.len());
    let (lead, rest) = token.split_at(start);
    let end = rest.rfind(|c: char| !PUNCT.contains(c)).map_or(0, |at| {
        at + rest[at..].chars().next().map_or(0, char::len_utf8)
    });
    let (core, trail) = rest.split_at(end);
    (lead, core, trail)
}

/// A key name in small letters, with any run of other letters' punctuation as one `_`.
fn normalize(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for c in key.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_owned()
}

fn is_secret_key(key: &str) -> bool {
    SECRET_KEYS.contains(&key)
        || [
            "_token",
            "_secret",
            "_password",
            "_api_key",
            "_apikey",
            "_account_id",
            "_webhook",
            "_credential",
            "_credentials",
            "_cookie",
            "_session",
            "_key",
        ]
        .iter()
        .any(|ending| key.ends_with(ending) && key.len() > ending.len())
}

fn is_email(word: &str) -> bool {
    let Some((local, domain)) = word.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

fn is_token(word: &str) -> bool {
    if TOKEN_PREFIXES
        .iter()
        .any(|prefix| word.starts_with(prefix) && word.len() >= prefix.len() + 8)
    {
        return true;
    }
    let long = word.len() >= 24;
    let shaped = word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-+/=".contains(c));
    let mixed =
        word.chars().any(|c| c.is_ascii_digit()) && word.chars().any(|c| c.is_ascii_alphabetic());
    long && shaped && mixed
}

/// The report's text without web addresses, and without the hosts and repositories of `sources`,
/// the addresses the person added, however the log spells them: a private host or a repository of
/// their own names the person as their user name does.
#[must_use]
pub fn without_sources<'a>(text: &str, sources: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = replace(text, ADDRESS, address_at);
    for source in sources {
        let address = source
            .split_once("://")
            .map_or(source, |(_, address)| address);
        let (server, path) = address.split_once('/').unwrap_or((address, ""));
        let host = server.split_once(':').map_or(server, |(host, _)| host);
        let mut names = path.split('/').filter(|name| !name.is_empty());
        let repository = names
            .next()
            .zip(names.next())
            .map(|(owner, name)| format!("{owner}/{name}"));
        for name in repository.as_deref().into_iter().chain([server, host]) {
            if !name.is_empty() {
                text = replace(&text, ADDRESS, |rest| word_at(rest, name));
            }
        }
    }
    text
}

/// The length of the web address at the start of `text`.
fn address_at(text: &str) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find_map(|scheme| starts_with_any_case(text, scheme))?;
    let end = text[scheme..]
        .find(|c: char| c.is_whitespace() || "\"'<>)],;".contains(c))
        .map_or(text.len(), |end| scheme + end);
    Some(end)
}

/// Whose names a report leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub user: String,
    pub host: String,
    pub home: PathBuf,
}

impl Person {
    /// The person this launcher runs for, as far as the system says.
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
        Self { user, host, home }
    }
}

impl Ending {
    /// The versions, the card, the verdict and the last lines, as text to paste into a report.
    /// `watch_stopped` says that the launcher's controller watch stopped a stopped game, not the
    /// person.
    #[must_use]
    pub fn report(&self, about: &About<'_>, person: &Person, watch_stopped: bool) -> String {
        let card = about.card.map_or_else(
            || "unknown".to_owned(),
            |card| format!("{}, driver {} {}", card.name, card.driver, card.version),
        );
        let verdict = match &self.verdict {
            Verdict::Stopped if watch_stopped => "stopped by SixStar's controller watch".to_owned(),
            Verdict::Stopped => "stopped by the person".to_owned(),
            Verdict::Ended => "ended by itself without an error".to_owned(),
            Verdict::Crashed(crash) => crashed(crash),
        };
        let lists = about
            .lists
            .map_or_default(|lists| format!("lists: {lists}\n"));
        let mut text = format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: {}\nProton: {}\ncard: {card}\n{lists}\
             verdict: {verdict}\nthe last lines of the log:\n",
            env!("CARGO_PKG_VERSION"),
            about.larp,
            about.proton,
        );
        for line in &self.last_lines {
            text.push_str(line);
            text.push('\n');
        }
        person.hide(&text)
    }
}

fn crashed(crash: &Crash) -> String {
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
        .map_or_default(|line| format!("\nthe line: {line}"));
    format!("crashed{code}{known}{line}")
}

impl Person {
    /// The text with the home folder in each form a Linux or a Windows program writes it, the host
    /// name and the user name replaced, in any letter case.
    fn hide(&self, text: &str) -> String {
        let home: Vec<String> = self
            .home
            .components()
            .filter_map(|component| match component {
                Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let mut text = if home.is_empty() {
            text.to_owned()
        } else {
            replace(text, HOME, |rest| home_at(rest, &home))
        };
        for (name, stand_in) in [(&self.host, HOST), (&self.user, USER)] {
            if !name.is_empty() {
                text = replace(&text, stand_in, |rest| word_at(rest, name));
            }
        }
        text
    }
}

/// The text with `stand_in` for each part that `found` measures at its start.
fn replace(text: &str, stand_in: &str, found: impl Fn(&str) -> Option<usize>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut after_word = false;
    while let Some(next) = rest.chars().next() {
        if !after_word && let Some(length) = found(rest) {
            drop_drive(&mut out, stand_in == HOME);
            out.push_str(stand_in);
            rest = &rest[length..];
            after_word = false;
            continue;
        }
        out.push(next);
        after_word = is_word(next);
        rest = &rest[next.len_utf8()..];
    }
    out
}

/// Takes the drive letter of a Windows path off the end of `out` when a home follows it.
fn drop_drive(out: &mut String, home: bool) {
    let mut end = out.chars().rev();
    if home
        && end.next() == Some(':')
        && end
            .next()
            .is_some_and(|letter| letter.is_ascii_alphabetic())
        && !end.next().is_some_and(is_word)
    {
        out.truncate(out.len() - 2);
    }
}

/// The length of the home folder at the start of `text`: each name after one or more slashes or
/// backslashes, and no more of a name after the last.
fn home_at(text: &str, home: &[String]) -> Option<usize> {
    let mut at = 0;
    for name in home {
        let slashes = text[at..]
            .bytes()
            .take_while(|&byte| byte == b'/' || byte == b'\\')
            .count();
        if slashes == 0 {
            return None;
        }
        at += slashes;
        at += starts_with_any_case(&text[at..], name)?;
    }
    (!text[at..].chars().next().is_some_and(is_word)).then_some(at)
}

/// The length of `word` at the start of `text`, when no more of a word follows it.
fn word_at(text: &str, word: &str) -> Option<usize> {
    let length = starts_with_any_case(text, word)?;
    (!text[length..].chars().next().is_some_and(is_word)).then_some(length)
}

/// The length in `text` of `start` at its start, in any letter case.
fn starts_with_any_case(text: &str, start: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for wanted in start.chars() {
        let (_, found) = chars.next()?;
        if !found.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(at, _)| at))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
