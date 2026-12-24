//! Run history in the launcher: the data folder's record for Play's strip and the Logs page, the
//! sessions and their comparison, and the report of a row opened in place.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use crate::engine::state::{self, DataFolder, Settings, history};
use crate::engine::watch::{self, KeptLog, LOG_TAIL, PcFacts, Person, RunReport, RunSource};
use crate::ui::history as shown;
use crate::ui::screen::{
    Choice, CopiedReport, Game, LogLines, LogText, Report, ReportNote, ReportState, ReportView,
};
use crate::ui::words;

use super::{Log, Message, Page, Worker, deliver, log_end};

static TEMP: AtomicU64 = AtomicU64::new(0);

/// The log files of larp's settings a report holds, by the name they have in the save set.
#[cfg(any(target_os = "linux", windows))]
const BUILD_SETTINGS: [&str; 3] = ["settings.ini", "menu_style.ini", "controls.ini"];
/// The most of one larp settings file a report holds.
#[cfg(any(target_os = "linux", windows))]
const BUILD_SETTINGS_LIMIT: u64 = 1 << 20;

impl Worker {
    /// Reads the data folder's record and run logs for Play's strip and the Logs page. A folder
    /// that cannot be judged or read now leaves what stands: the next look or game end reads it
    /// again.
    pub(super) fn refresh_history(&mut self) {
        let data = match self.state.as_mut().map(state::State::judge) {
            Some(Ok(data)) => Some(data),
            Some(Err(error)) => {
                self.log("the data folder", &error);
                self.history = None;
                None
            }
            None => None,
        };
        if let Some(data) = data {
            let record = match history::Record::open(&data) {
                Ok(record) => Some(record),
                Err(error) => {
                    self.log("the run history", &error);
                    None
                }
            };
            self.history = record;
        }
        self.show_history();
        let changed = self.sync_logs();
        if changed && self.screen.page == Page::Logs {
            self.show_chosen();
        }
    }

    /// Puts the record's play time on Play's strip; while a game runs the line stands as it was
    /// until the run ends.
    pub(super) fn show_history(&mut self) {
        #[cfg(any(target_os = "linux", windows))]
        {
            let running = self
                .job
                .as_ref()
                .is_some_and(|job| job.kind == super::play::Kind::Game);
            if running {
                return;
            }
        }
        self.screen.play_time = self.history.as_ref().and_then(shown::play_time);
    }

    /// Rebuilds the Logs page's games from the record and the log folder, and the comparison from
    /// the record. Returns whether the list of games changed.
    pub(super) fn sync_logs(&mut self) -> bool {
        let past = match self.data_folder().map(|folder| state::past_runs(&folder)) {
            None => Vec::new(),
            Some(Ok(runs)) => runs,
            Some(Err(error)) => {
                self.log("the run logs", &error);
                Vec::new()
            }
        };
        let joined = shown::rows(self.history.as_ref(), &past);
        let games: Vec<Game> = joined.iter().map(|row| row.game.clone()).collect();
        let changed = games != self.screen.logs.games;
        self.rows = joined;
        self.screen.logs.games = games;
        self.screen.logs.groups = self.history.as_ref().map_or_else(Vec::new, shown::groups);
        if self.screen.logs.groups.len() < 2 {
            self.screen.logs.comparing = false;
        }
        if changed {
            let chosen = self
                .screen
                .logs
                .chosen
                .min(self.screen.logs.games.len().saturating_sub(1));
            self.screen.logs.chosen = chosen;
            self.screen.logs.text = LogText::None;
            self.screen.logs.showing_report = false;
            self.screen.logs.report = Report::default();
            self.report_zip = None;
            self.log_read = self.log_read.wrapping_add(1);
            self.report_open = self.report_open.wrapping_add(1);
        }
        changed
    }

    /// Lists the games afresh and shows the newest one.
    pub(super) fn list_logs(&mut self) {
        self.screen.logs.chosen = 0;
        self.refresh_history();
        if self.screen.page == Page::Logs && self.screen.logs.games.is_empty() {
            self.show_chosen();
        } else if self.screen.page == Page::Logs {
            self.choose_row(0);
        }
    }

    /// Chooses the game at `index`: shows its log, or its report when its log is no longer kept.
    pub(super) fn choose_row(&mut self, index: usize) {
        let Some(row) = self.rows.get(index) else {
            self.show_chosen();
            return;
        };
        let recorded = row.game.recorded;
        let has_log = row.log.is_some();
        self.screen.logs.chosen = index;
        self.screen.logs.report = Report::default();
        self.report_zip = None;
        self.report_open = self.report_open.wrapping_add(1);
        if has_log {
            self.screen.logs.showing_report = false;
            self.read_log(index);
        } else {
            self.log_read = self.log_read.wrapping_add(1);
            self.screen.logs.text = LogText::Gone;
            self.screen.logs.showing_report = recorded;
            if recorded {
                self.build_report(index);
            }
        }
    }

    /// Shows the chosen game's log or report, or clears an empty list.
    fn show_chosen(&mut self) {
        if self.screen.logs.games.is_empty() {
            self.screen.logs.chosen = 0;
            self.screen.logs.text = LogText::None;
            self.screen.logs.showing_report = false;
            self.screen.logs.report = Report::default();
            self.report_zip = None;
            self.log_read = self.log_read.wrapping_add(1);
            self.report_open = self.report_open.wrapping_add(1);
            return;
        }
        let index = self
            .screen
            .logs
            .chosen
            .min(self.screen.logs.games.len() - 1);
        self.choose_row(index);
    }

    /// LOG: the box shows the chosen game's log again; its report stays as it was built.
    pub(super) fn show_log(&mut self) {
        let index = self.screen.logs.chosen;
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let has_log = row.log.is_some();
        self.screen.logs.showing_report = false;
        if !has_log {
            self.log_read = self.log_read.wrapping_add(1);
            self.screen.logs.text = LogText::Gone;
        } else if !matches!(self.screen.logs.text, LogText::Read(_) | LogText::Reading) {
            self.read_log(index);
        }
    }

    /// REPORT: the box shows the chosen game's report, building it once when it is not built.
    pub(super) fn show_report(&mut self) {
        let index = self.screen.logs.chosen;
        let recorded = self.rows.get(index).is_some_and(|row| row.game.recorded);
        if !recorded {
            return;
        }
        self.screen.logs.showing_report = true;
        if matches!(self.screen.logs.report.state, ReportState::None) {
            self.build_report(index);
        }
    }

    /// Reads the log of the game at `index` beside the window, and shows it once it is read.
    fn read_log(&mut self, index: usize) {
        self.log_read = self.log_read.wrapping_add(1);
        let Some(path) = self.rows.get(index).and_then(|row| row.log.clone()) else {
            self.screen.logs.text = LogText::Gone;
            return;
        };
        self.screen.logs.chosen = index;
        self.screen.logs.text = LogText::Reading;
        let (read, sender, log) = (
            self.log_read,
            self.sender.clone(),
            Arc::clone(&self.parts.log),
        );
        self.spawn("log reader", move || {
            let lines = match log_end(&path) {
                Ok(text) => Some(LogLines::new(text)),
                Err(error) => {
                    log(&format!("reading {}: {error}", path.display()));
                    None
                }
            };
            deliver(&sender, Message::LogRead(read, lines));
        });
    }

    /// Turns the list into the comparison groups, or back; dimmed below two groups.
    pub(super) fn toggle_compare(&mut self) {
        if self.screen.logs.groups.len() < 2 {
            self.screen.logs.comparing = false;
            return;
        }
        self.screen.logs.comparing = !self.screen.logs.comparing;
    }

    /// Builds the report of the game at `index` beside the window.
    fn build_report(&mut self, index: usize) {
        self.report_open = self.report_open.wrapping_add(1);
        let number = self.report_open;
        self.screen.logs.report.state = ReportState::Reading;
        self.report_zip = None;
        let Some(run) = self.rows.get(index).and_then(|row| row.run.clone()) else {
            self.screen.logs.report.state = ReportState::Unreadable;
            return;
        };
        let last_three: Vec<history::Run> = self.history.as_ref().map_or_else(Vec::new, |record| {
            record.runs().iter().rev().take(3).cloned().collect()
        });
        let Some(data) = self.state.as_mut().and_then(|state| state.judge().ok()) else {
            self.screen.logs.report.state = ReportState::Unreadable;
            return;
        };
        let mut settings = self
            .state
            .as_ref()
            .map_or_else(|| self.more.clone(), |state| state.settings().clone());
        self.keep(&mut settings);
        let pc = self.pc_facts();
        let person = self.parts.person.clone();
        let sources: Vec<String> = self
            .more
            .sources
            .every_address()
            .map(str::to_owned)
            .collect();
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let spawned = thread::Builder::new()
            .name("run report".to_owned())
            .spawn(move || {
                let built = build(
                    &data,
                    &run,
                    &last_three,
                    &settings,
                    &pc,
                    &person,
                    &sources,
                    log.as_ref(),
                );
                deliver(&sender, Message::ReportOpened(number, built));
            });
        if let Err(error) = spawned {
            self.log("the report thread", &error);
            self.screen.logs.report.state = ReportState::Unreadable;
        }
    }

    /// The report the thread of `number` built.
    pub(super) fn report_opened(&mut self, number: u64, built: Option<(String, Vec<u8>, bool)>) {
        if number != self.report_open {
            return;
        }
        let Some((text, zip, log_kept)) = built else {
            self.screen.logs.report.state = ReportState::Unreadable;
            self.report_zip = None;
            return;
        };
        let text: Arc<str> = Arc::from(text);
        let lines = LogLines::shared(Arc::clone(&text));
        self.screen.logs.report.state = ReportState::Ready(Box::new(ReportView {
            text,
            lines,
            log_kept,
            copied: None,
            saving: false,
            note: None,
        }));
        self.report_zip = Some(zip);
    }

    /// Puts the report of the opened row on the clipboard once.
    pub(super) fn copy_session_report(&mut self) {
        if let ReportState::Ready(report) = &mut self.screen.logs.report.state {
            self.report_copies = self.report_copies.wrapping_add(1);
            if self.report_copies <= 0 {
                self.report_copies = 1;
            }
            report.copied = Some(CopiedReport {
                number: self.report_copies,
                text: Arc::clone(&report.text),
            });
        }
    }

    /// SAVE of an opened report: asks the desktop where its ZIP goes.
    pub(super) fn ask_save_report(&mut self) {
        let ReportState::Ready(report) = &mut self.screen.logs.report.state else {
            return;
        };
        if report.saving || self.report_zip.is_none() {
            return;
        }
        report.note = None;
        self.choose(Choice::ReportSave);
    }

    /// A note under the opened report: why the save dialog did not open.
    pub(super) fn report_dialog_failed(&mut self) {
        if let ReportState::Ready(report) = &mut self.screen.logs.report.state {
            report.note = Some(ReportNote {
                text: words::REPORT_DIALOG_FAILED.to_owned(),
                failed: true,
            });
        }
    }

    /// Writes the opened report's ZIP to `path` beside the window.
    pub(super) fn start_save_report(&mut self, path: PathBuf) {
        let Some(zip) = self.report_zip.clone() else {
            return;
        };
        let ReportState::Ready(report) = &mut self.screen.logs.report.state else {
            return;
        };
        if report.saving {
            return;
        }
        report.saving = true;
        report.note = None;
        self.report_save = self.report_save.wrapping_add(1);
        let number = self.report_save;
        let sender = self.sender.clone();
        let spawned = thread::Builder::new()
            .name("report save".to_owned())
            .spawn(move || {
                let result = write_whole(&path, &zip).map(|()| path);
                deliver(&sender, Message::ReportSaved(number, result));
            });
        if let Err(error) = spawned {
            self.log("the report save thread", &error);
            self.report_saved(number, Err(error));
        }
    }

    /// What the thread that saved the report of `number` left: where it lies, or why it does not.
    pub(super) fn report_saved(&mut self, number: u64, result: Result<PathBuf, io::Error>) {
        if number != self.report_save {
            return;
        }
        if !matches!(self.screen.logs.report.state, ReportState::Ready(_)) {
            return;
        }
        let note = match result {
            Ok(path) => ReportNote {
                text: words::report_saved(&state::resolve(&path), self.parts.home.as_deref()),
                failed: false,
            },
            Err(error) => {
                self.log("the report save", &error);
                ReportNote {
                    text: words::report_failed(&error),
                    failed: true,
                }
            }
        };
        if let ReportState::Ready(report) = &mut self.screen.logs.report.state {
            report.saving = false;
            report.note = Some(note);
        }
    }

    /// The computer's facts a report lists: the check's and the system's own.
    #[cfg(any(target_os = "linux", windows))]
    fn pc_facts(&self) -> PcFacts {
        let report = self.report.as_ref();
        PcFacts::of(
            report
                .and_then(|report| report.card.as_ref())
                .map(watch::Card::from),
            report.and_then(|report| report.memory),
            report.and_then(|report| report.threads),
            report
                .and_then(|report| report.display)
                .map(|size| (size.width, size.height)),
        )
    }

    /// macOS runs no system check yet: no card, memory, threads or display are known.
    #[cfg(not(any(target_os = "linux", windows)))]
    fn pc_facts(&self) -> PcFacts {
        PcFacts::of(None, None, None, None)
    }
}

/// Builds the report of `run`: its own log while kept, the last three runs' logs still kept,
/// SixStar's settings, larp's settings and the computer's facts, redacted, with the ZIP of it.
#[expect(
    clippy::too_many_arguments,
    reason = "one report takes the run, its logs, the settings, the computer and the person as they are"
)]
fn build(
    data: &DataFolder,
    run: &history::Run,
    last_three: &[history::Run],
    settings: &Settings,
    pc: &PcFacts,
    person: &Person,
    sources: &[String],
    log: &Log,
) -> Option<(String, Vec<u8>, bool)> {
    let logs = data.path().join("logs");
    let own = kept_log(&logs, run, log);
    let recent: Vec<KeptLog> = last_three
        .iter()
        .filter_map(|other| kept_log(&logs, other, log))
        .collect();
    let launcher_settings = settings_json(settings);
    let build_settings = build_settings(data, settings);
    let source = RunSource {
        run,
        log: own.as_ref(),
        recent: &recent,
        launcher_settings: &launcher_settings,
        build_settings: &build_settings,
        pc,
    };
    let report: RunReport = watch::run_report(&source, person, sources);
    let zip = match report.zip() {
        Ok(zip) => zip,
        Err(error) => {
            log(&format!("making the report ZIP: {error}"));
            return None;
        }
    };
    let kept = own.is_some();
    Some((report.text, zip, kept))
}

/// SixStar's settings as JSON text, with each stored path's bytes written as the path itself, so
/// that the report's redaction takes the person's home folder and user name out of it. A path is
/// stored as bytes so that a file keeps no path lost and one system cannot read the other's.
fn settings_json(settings: &Settings) -> String {
    let Ok(mut value) = serde_json::to_value(settings) else {
        return String::new();
    };
    paths_as_text(&mut value);
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

fn paths_as_text(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(items) => {
            if let Some(path) = path_bytes_text(items) {
                *value = serde_json::Value::String(path);
                return;
            }
            for item in items {
                paths_as_text(item);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values_mut() {
                paths_as_text(item);
            }
        }
        _ => {}
    }
}

fn path_bytes_text(items: &[serde_json::Value]) -> Option<String> {
    let bytes = items
        .iter()
        .map(|item| {
            let byte = item.as_u64()?;
            u8::try_from(byte).ok()
        })
        .collect::<Option<Vec<u8>>>()?;
    let looks_like_path = |text: &str| text.contains('/') || text.contains('\\');
    #[cfg(not(windows))]
    {
        String::from_utf8(bytes)
            .ok()
            .filter(|text| looks_like_path(text))
    }
    #[cfg(windows)]
    {
        // Windows stores a path as its UTF-16 code units; a file from Linux may hold UTF-8 bytes.
        if let Ok(text) = String::from_utf8(bytes.clone())
            && looks_like_path(&text)
        {
            return Some(text);
        }
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let wide: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16(&wide)
            .ok()
            .filter(|text| looks_like_path(text))
    }
}

/// The tail of `run`'s log, while it is still kept in `logs`.
fn kept_log(logs: &Path, run: &history::Run, log: &Log) -> Option<KeptLog> {
    let name = run.log.as_deref()?;
    // Only a plain file name of the log folder; anything else names no log of ours.
    if Path::new(name).file_name().and_then(|file| file.to_str()) != Some(name) {
        return None;
    }
    match state::log_tail(&logs.join(name), LOG_TAIL) {
        Ok(text) => Some(KeptLog {
            name: name.to_owned(),
            text,
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            log(&format!("reading the run log {name}: {error}"));
            None
        }
    }
}

/// larp's settings files in the save set the next start uses, while they are there.
#[cfg(any(target_os = "linux", windows))]
fn build_settings(data: &DataFolder, settings: &Settings) -> Vec<(String, String)> {
    let Ok(saves) = crate::engine::saves::Saves::open(data.clone(), settings) else {
        return Vec::new();
    };
    let folder = saves.title();
    let mut files = Vec::new();
    for name in BUILD_SETTINGS {
        let path = folder.join(name);
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > BUILD_SETTINGS_LIMIT {
            continue;
        }
        if let Ok(contents) = fs::read_to_string(&path) {
            files.push((name.to_owned(), contents));
        }
    }
    files
}

/// macOS keeps no saves yet, so no larp settings file is read there.
#[cfg(not(any(target_os = "linux", windows)))]
fn build_settings(_data: &DataFolder, _settings: &Settings) -> Vec<(String, String)> {
    Vec::new()
}

/// Writes `bytes` whole to `path`, through a new file beside it and one rename, so that a kill
/// or a full disk leaves either the old file or the whole new one and no partial file.
pub(super) fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "it has no file name",
        ));
    }
    let parent = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "it is a folder",
        ));
    }
    let sequence = TEMP.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".sixstar-export-{}-{sequence}.tmp",
        std::process::id()
    ));
    let written = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        #[cfg(target_os = "linux")]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if written.is_err() {
        drop(fs::remove_file(&temporary));
    }
    written
}
