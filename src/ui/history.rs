//! The run history in the window: Play's play-time line, the Logs page's sessions and their
//! comparison, and the report of the row opened in place.

use std::any::Any;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use slint::{ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

use super::screen::{
    Event, Group, LogLines, LogText, Logs, PlayTime, ReportState, Screen, Session,
};
use super::view::{printable, replace};
use super::words;
use crate::engine::state::history;
use crate::markup::{GroupView, LogsView, RunView, SessionView};

/// The play-time line's numbers: no run, no line; a newer or unreadable record shows nothing.
pub(super) fn play_time(record: &history::Record) -> Option<PlayTime> {
    let last = record.last()?;
    Some(PlayTime {
        total: record.total(),
        last: SystemTime::UNIX_EPOCH + Duration::from_secs(last.started),
    })
}

/// The recorded sessions, newest first, as the Logs page lists them.
pub(super) fn sessions(record: &history::Record) -> Vec<Session> {
    record.sessions().map(session_of).collect()
}

fn session_of(run: &history::Run) -> Session {
    Session {
        started: SystemTime::UNIX_EPOCH + Duration::from_secs(run.started),
        length: run.length,
        ending: run.ending,
        build: run.build.name.clone(),
        version: run.build.version.clone(),
        preset: run.preset.as_ref().map(|preset| preset.name.clone()),
        average: format!("{:.0}", run.average.unwrap_or(0.0)),
        lowest: format!("{:.0}", run.lowest.unwrap_or(0.0)),
        video_memory: run
            .video_memory
            .map(|mebibytes| words::amount(mebibytes.saturating_mul(1 << 20))),
    }
}

/// The comparison's groups, each with its sentences against the groups it may be set against.
pub(super) fn groups(record: &history::Record) -> Vec<Group> {
    let comparison = record.comparison();
    let title = |group: &history::Group| {
        words::session_title(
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
        &view.get_runs(),
        logs.runs
            .iter()
            .map(|run| RunView {
                when: words::ago(run.started, now).into(),
                ending: run.ending.map_or("", words::ending).into(),
            })
            .collect(),
        |model| view.set_runs(model),
    );
    let chosen = logs.chosen.min(logs.runs.len().saturating_sub(1));
    view.set_run(i32::try_from(chosen).unwrap_or(0));
    view.set_log_problem(match logs.text {
        LogText::Unreadable => words::FAULT.into(),
        LogText::None | LogText::Reading | LogText::Read(_) => SharedString::new(),
    });
    let lines = match &logs.text {
        LogText::Read(lines) => Some(lines),
        LogText::None | LogText::Reading | LogText::Unreadable => None,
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
        &view.get_sessions(),
        logs.sessions.iter().map(session_view).collect(),
        |model| view.set_sessions(model),
    );
    replace(
        &view.get_groups(),
        logs.groups.iter().map(group_view).collect(),
        |model| view.set_groups(model),
    );
    view.set_comparing(logs.comparing);
    view.set_opened(
        logs.opened
            .map_or(-1, |index| i32::try_from(index).unwrap_or(-1)),
    );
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

fn session_view(session: &Session) -> SessionView {
    let title = printable(&words::session_title(
        &session.build,
        &session.version,
        session.preset.as_deref(),
    ));
    let (start, end) = title_parts(&title);
    let started = session
        .started
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let when = printable(&words::session_when(started, session.length));
    let average = format!("{} FPS", session.average);
    let lowest = format!("{} FPS", session.lowest);
    let memory = session
        .video_memory
        .clone()
        .unwrap_or_else(|| "—".to_owned());
    // PLACEHOLDER(copy): what a screen reader calls a session row on the Logs page, with its
    // three figures.
    let name = format!("{title}, {when}, {average}, {lowest}, {memory}");
    SessionView {
        title: title.into(),
        title_start: start.into(),
        title_end: end.into(),
        when: when.into(),
        name: name.into(),
        average: average.into(),
        lowest: lowest.into(),
        memory: memory.into(),
    }
}

/// A title's beginning and its last letters, which a line shortened in its middle keeps.
fn title_parts(title: &str) -> (String, String) {
    let end_at = title
        .char_indices()
        .rev()
        .nth(super::view::TITLE_END - 1)
        .map_or(0, |(at, _)| at);
    let (start, end) = title.split_at(end_at);
    (start.to_owned(), end.to_owned())
}

fn group_view(group: &Group) -> GroupView {
    let title = printable(&words::session_title(
        &group.build,
        &group.version,
        group.preset.as_deref(),
    ));
    GroupView {
        title: title.into(),
        range: printable(&words::group_range(
            group.count,
            &group.lowest,
            &group.highest,
        ))
        .into(),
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
    view.on_pick_log({
        let report = Rc::clone(report);
        move |index: i32| {
            if let Ok(index) = usize::try_from(index) {
                report(Event::PickLog(index));
            }
        }
    });
    view.on_pick_session({
        let report = Rc::clone(report);
        move |index: i32| {
            if let Ok(index) = usize::try_from(index) {
                report(Event::PickSession(index));
            }
        }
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
