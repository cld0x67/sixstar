//! The run history in the window: Play's play-time line, the Logs page's games and their
//! comparison, and the chosen game's log and report.

use std::any::Any;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use slint::{ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

use super::screen::{Event, Game, Group, LogLines, LogText, Logs, PlayTime, ReportState, Screen};
use super::view::{TITLE_END, printable, replace};
use super::words;
use crate::engine::state::history::Ending;
use crate::engine::state::{self, history};
use crate::markup::{EndingView, GameView, GroupView, LogsView};

/// How far an older record's run, which carries no log file name, may be from the log's start.
const JOIN_SECONDS: u64 = 120;

/// One game as the Logs page lists it, with where its log and its record lie.
pub(super) struct Row {
    pub(super) game: Game,
    /// The run log's path in the data folder while it is kept.
    pub(super) log: Option<PathBuf>,
    /// The record's run while it is kept.
    pub(super) run: Option<history::Run>,
}

/// Every game played, newest first: one row for each record run and each kept log joined by the
/// run they belong to.
///
/// A run that carries its log's file name joins the log of that name. A run of an older record,
/// without a name, joins the nearest unclaimed log started within `JOIN_SECONDS` of its start. A
/// log no run claims stands as a row of its own, and a run whose log is gone keeps its figures.
pub(super) fn rows(record: Option<&history::Record>, logs: &[state::PastRun]) -> Vec<Row> {
    let mut claimed = vec![false; logs.len()];
    let mut rows: Vec<Row> = Vec::new();
    if let Some(record) = record {
        for run in record.runs().iter().rev() {
            let log_index = match &run.log {
                Some(name) => logs.iter().enumerate().position(|(index, past)| {
                    !claimed[index]
                        && past.path.file_name().and_then(|file| file.to_str())
                            == Some(name.as_str())
                }),
                None => closest_log(logs, &claimed, run.started),
            };
            if let Some(index) = log_index {
                claimed[index] = true;
            }
            let log = log_index.map(|index| logs[index].path.clone());
            rows.push(Row {
                game: game_of_run(run, log.is_some()),
                log,
                run: Some(run.clone()),
            });
        }
    }
    for (index, past) in logs.iter().enumerate() {
        if claimed[index] {
            continue;
        }
        rows.push(Row {
            game: Game {
                started: past.started,
                ending: None,
                build: String::new(),
                version: String::new(),
                preset: None,
                length: None,
                average: None,
                lowest: None,
                video_memory: None,
                has_log: true,
                recorded: false,
            },
            log: Some(past.path.clone()),
            run: None,
        });
    }
    rows.sort_by_key(|one| std::cmp::Reverse(one.game.started));
    rows
}

/// The unclaimed log closest to `started`, within `JOIN_SECONDS`.
fn closest_log(logs: &[state::PastRun], claimed: &[bool], started: u64) -> Option<usize> {
    logs.iter()
        .enumerate()
        .filter(|(index, _)| !claimed[*index])
        .filter_map(|(index, past)| {
            let at = past
                .started
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_secs();
            let distance = at.abs_diff(started);
            (distance <= JOIN_SECONDS).then_some((distance, index))
        })
        .min_by_key(|(distance, index)| (*distance, *index))
        .map(|(_, index)| index)
}

fn game_of_run(run: &history::Run, has_log: bool) -> Game {
    Game {
        started: SystemTime::UNIX_EPOCH + Duration::from_secs(run.started),
        ending: Some(run.ending),
        build: run.build.name.clone(),
        version: run.build.version.clone(),
        preset: run.preset.as_ref().map(|preset| preset.name.clone()),
        length: Some(run.length),
        average: run.average.map(|average| format!("{average:.0}")),
        lowest: run.lowest.map(|lowest| format!("{lowest:.0}")),
        video_memory: run
            .video_memory
            .map(|mebibytes| words::amount(mebibytes.saturating_mul(1 << 20))),
        has_log,
        recorded: true,
    }
}

/// The play-time line's numbers: no run, no line; a newer or unreadable record shows nothing.
pub(super) fn play_time(record: &history::Record) -> Option<PlayTime> {
    let last = record.last()?;
    Some(PlayTime {
        total: record.total(),
        last: SystemTime::UNIX_EPOCH + Duration::from_secs(last.started),
    })
}

/// The comparison's groups, each with its sentences against the groups it may be set against.
pub(super) fn groups(record: &history::Record) -> Vec<Group> {
    let comparison = record.comparison();
    let title = |group: &history::Group| {
        words::group_title(
            &group.build_name,
            &group.build_version,
            group.preset.as_ref().map(|preset| preset.name.as_str()),
        )
    };
    let titles: Vec<String> = comparison.groups.iter().map(title).collect();
    let mut lines: Vec<Vec<String>> = vec![Vec::new(); comparison.groups.len()];
    for (one, first) in comparison.groups.iter().enumerate() {
        for (two, second) in comparison.groups.iter().enumerate().skip(one + 1) {
            if !history::comparable(first, second) {
                continue;
            }
            let difference = comparison.differences.iter().find(|difference| {
                (difference.faster == one && difference.slower == two)
                    || (difference.faster == two && difference.slower == one)
            });
            let line = if let Some(difference) = difference {
                let faster = &comparison.groups[difference.faster];
                let slower = &comparison.groups[difference.slower];
                words::group_apart(
                    &titles[difference.faster],
                    &titles[difference.slower],
                    &format!("{:.0}", difference.gap),
                    &format!("{:.0}", faster.middle),
                    &format!("{:.0}", slower.middle),
                )
            } else if first.count < 3 || second.count < 3 {
                words::group_too_few(&titles[one], &titles[two])
            } else {
                words::group_spread(&titles[one], &titles[two])
            };
            lines[one].push(line);
        }
    }
    comparison
        .groups
        .iter()
        .zip(lines)
        .map(|(group, lines)| Group {
            build: group.build_name.clone(),
            version: group.build_version.clone(),
            preset: group.preset.as_ref().map(|preset| preset.name.clone()),
            count: group.count,
            lowest: format!("{:.0}", group.lowest),
            highest: format!("{:.0}", group.highest),
            lines,
        })
        .collect()
}

/// Puts the Logs page of `screen` into the markup.
pub(super) fn display(window: &super::AppWindow, screen: &Screen, now: SystemTime) {
    let view = window.global::<LogsView<'_>>();
    let logs: &Logs = &screen.logs;
    replace(
        &view.get_games(),
        logs.games.iter().map(|game| game_view(game, now)).collect(),
        |model| view.set_games(model),
    );
    let chosen = logs.chosen.min(logs.games.len().saturating_sub(1));
    view.set_chosen(i32::try_from(chosen).unwrap_or(0));
    view.set_showing_report(logs.showing_report);
    view.set_report_available(logs.games.get(chosen).is_some_and(|game| game.recorded));
    view.set_log_problem(match logs.text {
        LogText::Unreadable => words::FAULT.into(),
        LogText::None | LogText::Reading | LogText::Read(_) | LogText::Gone => SharedString::new(),
    });
    view.set_log_gone(matches!(logs.text, LogText::Gone));
    let lines = match &logs.text {
        LogText::Read(lines) => Some(lines),
        LogText::None | LogText::Reading | LogText::Gone | LogText::Unreadable => None,
    };
    if !same_lines(&view.get_log(), lines) {
        view.set_log(lines.map_or_else(ModelRc::default, |lines| {
            ModelRc::new(LogModel {
                lines: lines.clone(),
                notify: ModelNotify::default(),
            })
        }));
        view.set_log_generation(view.get_log_generation().wrapping_add(1));
    }

    replace(
        &view.get_groups(),
        logs.groups.iter().map(group_view).collect(),
        |model| view.set_groups(model),
    );
    view.set_comparing(logs.comparing);
    view.set_report_reading(matches!(logs.report.state, ReportState::Reading));
    view.set_report_unreadable(matches!(logs.report.state, ReportState::Unreadable));
    let report = match &logs.report.state {
        ReportState::Ready(report) => Some(report),
        ReportState::None | ReportState::Reading | ReportState::Unreadable => None,
    };
    view.set_report_ready(report.is_some());
    view.set_report_saving(report.is_some_and(|report| report.saving));
    view.set_report_note(
        report
            .and_then(|report| report.note.as_ref())
            .map_or_else(SharedString::new, |note| printable(&note.text).into()),
    );
    view.set_report_note_failed(
        report
            .and_then(|report| report.note.as_ref())
            .is_some_and(|note| note.failed),
    );
    view.set_report_copied(
        report
            .filter(|report| report.copied.is_some())
            .map_or_else(SharedString::new, |_| words::REPORT_COPIED.into()),
    );
    let report_lines = report.map(|report| &report.lines);
    if !same_lines(&view.get_report_lines(), report_lines) {
        view.set_report_lines(report_lines.map_or_else(ModelRc::default, |lines| {
            ModelRc::new(LogModel {
                lines: lines.clone(),
                notify: ModelNotify::default(),
            })
        }));
        view.set_report_generation(view.get_report_generation().wrapping_add(1));
    }
    if let Some(copied) = report.and_then(|report| report.copied.as_ref())
        && copied.number != view.get_copy_number()
    {
        view.set_copy_number(copied.number);
        window.invoke_copy_text(SharedString::from(&*copied.text));
    }
}

/// Whether the model holds these lines, without making it anew.
fn same_lines(model: &ModelRc<SharedString>, lines: Option<&LogLines>) -> bool {
    model
        .as_any()
        .downcast_ref::<LogModel>()
        .map_or_else(|| lines.is_none(), |model| Some(&model.lines) == lines)
}

fn game_view(game: &Game, now: SystemTime) -> GameView {
    // How it ended is a glyph beside this, and words to a screen reader.
    let first = printable(&words::ago(game.started, now));
    let when = printable(&words::game_when(game.started, game.ending, now));
    let second = printable(&words::game_details(
        &game.build,
        &game.version,
        game.preset.as_deref(),
        game.length,
    ));
    let average = game.average.as_deref().map_or_default(printable);
    let lowest = game.lowest.as_deref().map_or_default(printable);
    let memory = game.video_memory.as_deref().map_or_default(printable);
    let name = printable(&words::game_name(
        &when,
        &second,
        game.average.as_deref(),
        game.lowest.as_deref(),
        game.video_memory.as_deref(),
    ));
    let ending = match game.ending {
        None | Some(Ending::ByItself) => EndingView::Closed,
        Some(Ending::Running) => EndingView::Running,
        Some(Ending::Stopped) => EndingView::Stopped,
        Some(Ending::Crashed) => EndingView::Crashed,
        Some(Ending::CutOff) => EndingView::CutOff,
    };
    GameView {
        ending,
        ending_name: match ending {
            EndingView::Closed => SharedString::new(),
            _ => game.ending.map_or("", words::history_ending).into(),
        },
        first: first.into(),
        second: second.into(),
        name: name.into(),
        average: average.into(),
        lowest: lowest.into(),
        memory: memory.into(),
    }
}

/// A group title's beginning and its last letters, which a title shortened in its middle keeps.
fn title_parts(title: &str) -> (String, String) {
    let end_at = title
        .char_indices()
        .rev()
        .nth(TITLE_END - 1)
        .map_or(0, |(at, _)| at);
    let (start, end) = title.split_at(end_at);
    (start.to_owned(), end.to_owned())
}

fn group_view(group: &Group) -> GroupView {
    let title = printable(&words::group_title(
        &group.build,
        &group.version,
        group.preset.as_deref(),
    ));
    let (title_start, title_end) = title_parts(&title);
    GroupView {
        title: title.into(),
        title_start: title_start.into(),
        title_end: title_end.into(),
        count: printable(&words::group_count(group.count)).into(),
        lowest: printable(&group.lowest).into(),
        highest: printable(&group.highest).into(),
        lines: ModelRc::new(VecModel::from(
            group
                .lines
                .iter()
                .map(|line| printable(line).into())
                .collect::<Vec<SharedString>>(),
        )),
    }
}

/// A log's lines, or a report's, as the markup asks for them: one at a time, and only those in
/// view.
pub(super) struct LogModel {
    lines: LogLines,
    notify: ModelNotify,
}

impl Model for LogModel {
    type Data = SharedString;

    fn row_count(&self) -> usize {
        self.lines.len()
    }

    fn row_data(&self, row: usize) -> Option<SharedString> {
        self.lines
            .line(row)
            .map(|line| super::view::log_line(line).into())
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Calls `report` for everything a person does on the Logs page.
pub(super) fn on_event(window: &super::AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<LogsView<'_>>();
    view.on_pick_game({
        let report = Rc::clone(report);
        move |index: i32| {
            if let Ok(index) = usize::try_from(index) {
                report(Event::PickGame(index));
            }
        }
    });
    view.on_show_log({
        let report = Rc::clone(report);
        move || report(Event::ShowLog)
    });
    view.on_show_report({
        let report = Rc::clone(report);
        move || report(Event::ShowReport)
    });
    view.on_toggle_compare({
        let report = Rc::clone(report);
        move || report(Event::ToggleCompare)
    });
    view.on_copy_report({
        let report = Rc::clone(report);
        move || report(Event::CopyReport)
    });
    view.on_save_report({
        let report = Rc::clone(report);
        move || report(Event::SaveReport)
    });
}
