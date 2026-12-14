//! Puts a [`Screen`] into words and hands it to the markup, and turns what the markup reports into
//! [`Event`]s.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::markup::{
    Air, AppWindow, MainView, MatchView, Panel, PathView, SlotView, StepState, StepView, SwitchView,
};
use crate::ui::screen::{
    Access, Event, Origin, Picture, Progress, Reason, Screen, Slot, Stage, Step, Which,
};

/// The lines and steps the panels have room for in the smallest window.
const LOG_LINES: usize = 6;
const STEPS: usize = 5;
/// Letters of a file name that stay readable however little room there is.
const NAME_END: usize = 14;

const NO_BREAK_SPACE: char = '\u{a0}';

impl AppWindow {
    /// Shows `screen` in place of what the window showed before.
    ///
    /// A [`Screen`] can cross threads, so slow work runs beside the window and hands in its result:
    ///
    /// ```no_run
    /// use sixstar::ui::{AppWindow, Screen};
    /// use slint::ComponentHandle;
    ///
    /// let window = AppWindow::new()?;
    /// let weak = window.as_weak();
    /// std::thread::spawn(move || {
    ///     let screen = Screen::default();
    ///     weak.upgrade_in_event_loop(move |window| window.display(&screen))
    /// });
    /// window.run()?;
    /// # Ok::<(), slint::PlatformError>(())
    /// ```
    pub fn display(&self, screen: &Screen) {
        let view = self.global::<MainView<'_>>();

        view.set_folder(slot_view(
            &screen.folder,
            Which::Folder,
            &view.get_folder().matches,
        ));
        view.set_exe(slot_view(&screen.exe, Which::Exe, &view.get_exe().matches));

        let missing = missing_file(screen);
        view.set_play_text(play_text(&screen.stage).into());
        view.set_running(screen.stage == Stage::Running);
        view.set_play_enabled(match screen.stage {
            Stage::Running => true,
            Stage::Ready | Stage::Advised(_) | Stage::Crashed(_) => missing.is_none(),
            Stage::Checking | Stage::Blocked(_) | Stage::Getting(_) => false,
        });
        view.set_status(status(&screen.stage, missing));
        view.set_status_is_problem(matches!(screen.stage, Stage::Blocked(_)));

        let switches = Access::ALL.map(|access| switch_view(access, &screen.allowed));
        replace(&view.get_switches(), switches.to_vec(), |model| {
            view.set_switches(model)
        });

        let Picture {
            profiles,
            chosen,
            reason,
        } = &screen.picture;
        replace(
            &view.get_profiles(),
            profiles.iter().map(|name| printable(name).into()).collect(),
            |model| view.set_profiles(model),
        );
        let chosen = (*chosen).min(profiles.len().saturating_sub(1));
        view.set_profile(i32::try_from(chosen).unwrap_or(0));
        view.set_profile_reason(match reason {
            Reason::ChosenByPerson => "Chosen by you.".into(),
            Reason::PickedFor { card, memory_gb } => {
                let card = printable(card);
                slint::format!("Picked for your {card}, {memory_gb}{NO_BREAK_SPACE}GB.")
            }
        });

        let (panel, steps, log) = match &screen.stage {
            Stage::Getting(steps) => (Panel::Getting, shown_steps(steps), [].as_slice()),
            Stage::Crashed(log) => (
                Panel::Crash,
                [].as_slice(),
                &log[log.len().saturating_sub(LOG_LINES)..],
            ),
            Stage::Ready
            | Stage::Advised(_)
            | Stage::Checking
            | Stage::Blocked(_)
            | Stage::Running => (Panel::None, [].as_slice(), [].as_slice()),
        };
        replace(
            &view.get_steps(),
            steps.iter().map(step_view).collect(),
            |model| view.set_steps(model),
        );
        view.set_progress(active_step(steps).map_or(0.0, |(_, done, total)| share(done, total)));
        replace(
            &view.get_log(),
            log.iter().map(|line| log_line(line).into()).collect(),
            |model| view.set_log(model),
        );
        view.set_panel(panel);
        view.set_pool_float(pool_float(screen));
    }

    /// Calls `report` on the window's thread for everything a person does. It must return at once:
    /// the window stands still until it does.
    pub fn on_event(&self, report: impl Fn(Event) + 'static) {
        let report = Rc::new(report);
        let view = self.global::<MainView<'_>>();
        let always = |event: Event| {
            let report = Rc::clone(&report);
            move || report(event.clone())
        };

        view.on_choose_folder(always(Event::ChooseFolder));
        view.on_choose_exe(always(Event::ChooseExe));
        view.on_typed({
            let report = Rc::clone(&report);
            move |slot, text| {
                if let Some(which) = which(slot)
                    && !text.is_empty()
                {
                    report(Event::Typed(which, PathBuf::from(text.as_str())));
                }
            }
        });
        view.on_pick_match({
            let report = Rc::clone(&report);
            move |slot, index| {
                if let (Some(which), Ok(index)) = (which(slot), usize::try_from(index)) {
                    report(Event::PickMatch(which, index));
                }
            }
        });
        view.on_play(always(Event::Play));
        view.on_stop(always(Event::Stop));
        view.on_cancel(always(Event::CancelGetting));
        view.on_copy_report(always(Event::CopyReport));
        view.on_open_full_log(always(Event::OpenFullLog));
        view.on_open_logs(always(Event::OpenLogs));
        view.on_open_settings(always(Event::OpenSettings));
        view.on_switch_access({
            let report = Rc::clone(&report);
            move |index, on| {
                let access = usize::try_from(index)
                    .ok()
                    .and_then(|index| Access::ALL.get(index).copied());
                if let Some(access) = access {
                    report(Event::Allow(access, on));
                }
            }
        });
        view.on_pick_profile(move |index| {
            if let Ok(index) = usize::try_from(index) {
                report(Event::PickProfile(index));
            }
        });
    }
}

/// Puts `rows` into `model` where it has as many already, because a new model builds its controls
/// anew and the one a person is on would lose the keyboard.
fn replace<T: Clone + PartialEq + 'static>(
    model: &ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    if model.row_count() != rows.len() {
        set(ModelRc::new(VecModel::from(rows)));
        return;
    }
    for (index, row) in rows.into_iter().enumerate() {
        if model.row_data(index).as_ref() != Some(&row) {
            model.set_row_data(index, row);
        }
    }
}

fn which(slot: i32) -> Option<Which> {
    match slot {
        0 => Some(Which::Folder),
        1 => Some(Which::Exe),
        _ => None,
    }
}

/// `shown` is the list the slot shows now. It stays while it holds the same rows, so that showing
/// the screen again keeps where the person scrolled it; other rows are a new list, which starts at
/// its top.
fn slot_view(slot: &Slot, which: Which, shown: &ModelRc<MatchView>) -> SlotView {
    let (path, matches) = match slot {
        Slot::Filled { path, .. } | Slot::Told { path, .. } | Slot::Searching { path, .. } => {
            (Some(path), [].as_slice())
        }
        Slot::Refused { path, .. } => (path.as_ref(), [].as_slice()),
        Slot::Several { path, matches, .. } => (path.as_ref(), matches.as_slice()),
        Slot::Empty | Slot::NotFound | Slot::Typing { .. } => (None, [].as_slice()),
    };
    let matches: Vec<MatchView> = matches
        .iter()
        .map(|found| MatchView {
            path: path_view(&found.path),
            note: found.origin.map_or_else(SharedString::new, |origin| {
                origin_note(which, origin).into()
            }),
        })
        .collect();
    let same = shown.row_count() == matches.len()
        && shown.iter().zip(&matches).all(|(row, found)| row == *found);
    let model = if same {
        shown.clone()
    } else {
        ModelRc::new(VecModel::from(matches))
    };
    SlotView {
        path: path.map_or_else(PathView::default, |path| path_view(path)),
        note: slot_note(slot, which).into(),
        is_problem: matches!(slot, Slot::NotFound | Slot::Refused { .. }),
        typing: matches!(slot, Slot::Typing { .. }),
        matches: model,
    }
}

fn slot_note(slot: &Slot, which: Which) -> &str {
    match (slot, which) {
        (Slot::Empty, Which::Folder) => "The folder with the game's files.",
        (Slot::Empty, Which::Exe) => "The file that starts the game.",
        (Slot::Filled { origin, .. }, _) => origin_note(which, *origin),
        (Slot::NotFound, Which::Folder) => {
            "No game folder near this exe.\nChoose the folder yourself."
        }
        (Slot::NotFound, Which::Exe) => {
            "No exe found in or beside this folder.\nChoose the exe yourself."
        }
        (Slot::Searching { slow: true, .. }, _) => "Searching around this folder.",
        (Slot::Searching { slow: false, .. }, _) => "Chosen by you.",
        (
            Slot::Told { sentence, .. }
            | Slot::Refused { sentence, .. }
            | Slot::Several { sentence, .. }
            | Slot::Typing { sentence },
            _,
        ) => sentence,
    }
}

/// How a path was found, told from the exe for the folder and from the game folder for the exe.
fn origin_note(which: Which, origin: Origin) -> &'static str {
    match (which, origin) {
        (_, Origin::Chosen) => "Chosen by you.",
        (_, Origin::FoundBelow) => "Found inside the folder you chose.",
        (Which::Folder, Origin::FoundInside) => "Found in your exe's folder.",
        (Which::Folder, Origin::FoundBeside) => "Found beside your exe's folder.",
        (Which::Folder, Origin::FoundAbove) => "Found above your exe's folder.",
        (Which::Exe, Origin::FoundInside) => "Found in your game folder.",
        (Which::Exe, Origin::FoundBeside) => "Found beside your game folder.",
        (Which::Exe, Origin::FoundAbove) => "Found next to your game folder.",
    }
}

fn path_view(path: &Path) -> PathView {
    let whole = printable(&path.to_string_lossy());
    let name_at = whole.trim_end_matches('/').rfind('/').unwrap_or(0);
    let (folder, name) = whole.split_at(name_at);
    let end_at = name
        .char_indices()
        .rev()
        .nth(NAME_END - 1)
        .map_or(0, |(at, _)| at);
    let (name_start, name_end) = name.split_at(end_at);
    PathView {
        folder: folder.into(),
        name: name.into(),
        name_start: name_start.into(),
        name_end: name_end.into(),
        whole: whole.into(),
    }
}

/// A line break or another control character inside a name or a log line would leave its row.
fn printable(text: &str) -> String {
    text.replace(char::is_control, "\u{fffd}")
}

/// Windows programs end their lines with a carriage return and line them up with tabs.
fn log_line(line: &str) -> String {
    printable(&line.trim_end().replace('\t', "    "))
}

/// The sentence that names the file to choose next.
fn missing_file(screen: &Screen) -> Option<&'static str> {
    let has_path = |slot: &Slot| slot.path().is_some();
    match (has_path(&screen.folder), has_path(&screen.exe)) {
        (true, true) => None,
        (true, false) => Some("Choose the game exe to play."),
        (false, true) => Some("Choose the game folder to play."),
        (false, false) => {
            Some("Choose your game folder or the exe. The other one is found for you.")
        }
    }
}

/// Flat after the game died, half full until a file is chosen.
fn pool_float(screen: &Screen) -> Air {
    let has_path = |slot: &Slot| slot.path().is_some() || matches!(slot, Slot::Searching { .. });
    if matches!(screen.stage, Stage::Crashed(_)) {
        Air::Flat
    } else if has_path(&screen.folder) || has_path(&screen.exe) {
        Air::Full
    } else {
        Air::Half
    }
}

fn play_text(stage: &Stage) -> &'static str {
    match stage {
        Stage::Ready
        | Stage::Advised(_)
        | Stage::Checking
        | Stage::Blocked(_)
        | Stage::Getting(_) => "Play",
        Stage::Running => "Stop",
        Stage::Crashed(_) => "Play again",
    }
}

/// What stops the game comes before the file still to choose: choosing it would not let the game
/// start. The slot lines name that file all the same.
fn status(stage: &Stage, missing: Option<&'static str>) -> SharedString {
    match (stage, missing) {
        (Stage::Running, _) => "The game is running.".into(),
        (Stage::Getting(steps), _) => match active_step(steps) {
            Some((name, _, 0)) => slint::format!("Getting {}.", printable(name)),
            Some((name, done, total)) => {
                slint::format!("Getting {}. {}.", printable(name), amount(done, total))
            }
            None => "Getting ready.".into(),
        },
        (Stage::Blocked(sentence), _) | (Stage::Advised(sentence), None) => sentence.into(),
        (Stage::Ready | Stage::Advised(_) | Stage::Checking | Stage::Crashed(_), Some(missing)) => {
            missing.into()
        }
        (Stage::Ready, None) => "Ready to play.".into(),
        (Stage::Checking, None) => "Checking your computer.".into(),
        (Stage::Crashed(_), None) => "The game stopped by itself.".into(),
    }
}

fn switch_view(access: Access, allowed: &std::collections::BTreeSet<Access>) -> SwitchView {
    let on = allowed.contains(&access);
    let (name, line) = match (access, on) {
        (Access::Sound, true) => ("Sound", "The game can play sound."),
        (Access::Sound, false) => ("Sound", "The game can't play sound."),
        (Access::Controller, true) => ("Controller", "The game can use a controller."),
        (Access::Controller, false) => ("Controller", "The game can't use a controller."),
        (Access::Network, true) => ("Network", "The game can go online."),
        (Access::Network, false) => ("Network", "The game can't go online."),
        (Access::Microphone, true) => ("Microphone", "The game can hear you."),
        (Access::Microphone, false) => ("Microphone", "The game can't hear you."),
    };
    SwitchView {
        name: name.into(),
        line: line.into(),
        on,
    }
}

/// The steps the panel has room for, with the active one among them.
fn shown_steps(steps: &[Step]) -> &[Step] {
    let reached = steps
        .iter()
        .rposition(|step| step.progress != Progress::Waiting)
        .unwrap_or(0);
    let end = (reached + 2).clamp(STEPS.min(steps.len()), steps.len());
    &steps[end.saturating_sub(STEPS)..end]
}

fn step_view(step: &Step) -> StepView {
    let (state, amount) = match step.progress {
        Progress::Waiting => (StepState::Waiting, SharedString::new()),
        Progress::Active { total: 0, .. } => (StepState::Active, SharedString::new()),
        Progress::Active { done, total } => (StepState::Active, amount(done, total)),
        Progress::Done => (StepState::Done, "Done".into()),
    };
    StepView {
        name: printable(&step.name).into(),
        amount,
        state,
    }
}

/// Name, bytes done and bytes in total of the step that is under way.
fn active_step(steps: &[Step]) -> Option<(&str, u64, u64)> {
    steps.iter().find_map(|step| match step.progress {
        Progress::Active { done, total } => Some((step.name.as_str(), done, total)),
        Progress::Waiting | Progress::Done => None,
    })
}

/// "1.2 of 2.9 GB". The amount done is rounded down and the total up, so the two read the same
/// only once every byte is in.
fn amount(done: u64, total: u64) -> SharedString {
    const GB: u64 = 1_000_000_000;
    const MB: u64 = 1_000_000;
    // A total that rounds up to 1000 MB reads as 1.0 GB.
    let (unit, name) = if total > 999 * MB {
        (GB, "GB")
    } else {
        (MB, "MB")
    };
    let tenths = unit == GB || total < 10 * MB;
    let step = if tenths { unit / 10 } else { unit };
    let number = |steps: u64| {
        if tenths {
            format!("{}.{}", steps / 10, steps % 10)
        } else {
            format!("{steps}")
        }
    };
    let total_steps = total.div_ceil(step);
    let done_steps = if done >= total {
        total_steps
    } else {
        done / step
    };
    slint::format!("{} of {} {name}", number(done_steps), number(total_steps))
}

fn share(done: u64, total: u64) -> f32 {
    let thousandths = (u128::from(done.min(total)) * 1000)
        .checked_div(total.into())
        .unwrap_or(0);
    u16::try_from(thousandths).map_or(1.0, f32::from) / 1000.0
}
