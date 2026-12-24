//! Puts a [`Screen`] into words and hands it to the markup, and turns what the markup reports into
//! [`Event`]s.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use slint::winit_030::WinitWindowAccessor;
use slint::{
    CloseRequestResponse, ComponentHandle, LogicalSize, Model, ModelRc, PhysicalSize, SharedString,
    VecModel,
};

use crate::markup::{
    AppWindow, Asking, BoxLeaving, Elevation, MainView, MatchView, OfferView, Panel, PathView,
    Question, SettingsView, Size, SlotView, StepState, StepView, SwitchView,
};
use crate::ui::screen::{
    Access, CrashNews, Elevate, Ending, Event, Getting, INTERFACE_SIZES, Offer, Offered, Origin,
    Phase, Picture, Platform, Progress, Readiness, Reason, Running, Screen, Slot, Stage, Step,
    Which,
};
use crate::ui::{pages, words};

/// The lines and steps the panels have room for in the smallest window.
const LOG_LINES: usize = 3;
const STEPS: usize = 5;
/// The steps there is room for under the line of a first start, which takes about two of them.
const STEPS_UNDER_ABOUT: usize = 3;
/// Letters of a file name that stay readable however little room there is.
const NAME_END: usize = 14;
/// Letters of a preset name that stay readable in the narrowest preset picker.
const PRESET_NAME_END: usize = 12;
/// Letters of a session's first line that stay readable when the line is cut in its middle.
pub(super) const TITLE_END: usize = 14;

const NO_BREAK_SPACE: char = '\u{a0}';

/// What the window offers a switch for. The game gets no network in this version, so that one has
/// none.
const SWITCHES: [Access; 3] = [Access::Sound, Access::Controller, Access::Microphone];
/// A star that is full, in the thousandths the stars are counted in.
const FULL_STAR: u16 = 1000;
/// The last three stars, which the bytes of the first Play's parts fill as one span.
const BYTES_SPAN: u16 = 3 * FULL_STAR;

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
        self.set_checked_answered(screen.check_answered);

        let sandboxed = screen.platform == Platform::Linux;
        view.set_sandboxed(sandboxed);
        let line = |line: Option<String>| line.map_or_else(SharedString::new, SharedString::from);
        view.set_no_sandbox_line(line(words::no_sandbox(screen.platform)));
        view.set_untested_line(line(words::untested_system(screen.platform)));
        view.set_untested_card(line(
            screen
                .untested_card
                .filter(|_| sandboxed)
                .map(words::untested_card),
        ));
        let missing = missing_file(screen);
        view.set_elevation(if missing.is_some() {
            Elevation::None
        } else {
            match screen.elevate {
                Elevate::None => Elevation::None,
                Elevate::Offered => Elevation::Offered,
                Elevate::Running => Elevation::Running,
            }
        });

        view.set_folder(slot_view(
            &screen.folder,
            Which::Folder,
            &view.get_folder().matches,
        ));
        view.set_exe(slot_view(&screen.exe, Which::Exe, &view.get_exe().matches));
        let slots = [&screen.folder, &screen.exe];
        view.set_game_stands(slots.iter().all(|slot| slot.beneath().path().is_some()));

        view.set_play_text(play_text(&screen.stage).into());
        view.set_running(matches!(screen.stage, Stage::Running(_)));
        view.set_play_enabled(
            match &screen.stage {
                Stage::Running(running) => running.phase != Phase::Stopping,
                Stage::Ready
                | Stage::Advised(_)
                | Stage::Failed(_)
                | Stage::Stopped
                | Stage::Closed
                | Stage::Crashed(_) => missing.is_none(),
                Stage::Checking | Stage::CheckingSaves | Stage::Blocked(_) | Stage::Getting(_) => {
                    false
                }
            } && !screen.saves.reading,
        );
        // Why there is a box to type in, in place of the file to choose: that slot can hold one.
        let typing = slots.iter().find_map(|slot| match slot {
            Slot::Typing { sentence, .. } => Some(sentence.as_str()),
            _ => None,
        });
        let mut said = status(&screen.stage, typing.or(missing), screen.platform);
        if let Some(why) = typing.filter(|why| *why != said.as_str()) {
            said = slint::format!("{said}\n{why}");
        }
        // The panel after a crash has a line of its own for it.
        let crashed = matches!(screen.stage, Stage::Crashed(_));
        let no_backup = screen.no_backup.as_deref();
        if let Some(why) = no_backup.filter(|_| !crashed && missing.is_none()) {
            said = slint::format!("{said}\n{why}");
        }
        view.set_status(said);
        view.set_crash_no_backup(pages::text(no_backup.filter(|_| crashed)));
        view.set_status_is_problem(matches!(screen.stage, Stage::Blocked(_) | Stage::Failed(_)));

        // The sandbox's switches, which a system without the sandbox leaves out.
        let switches = if sandboxed {
            SWITCHES
                .map(|access| switch_view(access, &screen.allowed))
                .to_vec()
        } else {
            Vec::new()
        };
        replace(&view.get_switches(), switches, |model| {
            view.set_switches(model)
        });

        let Picture {
            profiles,
            own,
            chosen,
            reason,
            line,
            short,
            frames,
            advice,
            computer,
        } = &screen.picture;
        replace(
            &view.get_profiles(),
            profiles.iter().map(|name| printable(name).into()).collect(),
            |model| view.set_profiles(model),
        );
        replace(&view.get_profile_owns(), own.clone(), |model| {
            view.set_profile_owns(model)
        });
        let chosen = (*chosen).min(profiles.len().saturating_sub(1));
        view.set_profile(i32::try_from(chosen).unwrap_or(0));
        view.set_profile_reason(match reason {
            Reason::ChosenByPerson => SharedString::new(),
            Reason::PickedFor { card, memory_gb } => {
                let card = printable(card);
                slint::format!("Recommended for your {card}, {memory_gb}{NO_BREAK_SPACE}GB.")
            }
            Reason::Unknown { card } => printable(&words::unknown_card(card.as_deref())).into(),
        });
        view.set_profile_chosen(matches!(reason, Reason::ChosenByPerson));
        let mut shown_name = profiles
            .get(chosen)
            .map_or_else(String::new, |name| printable(name));
        if matches!(reason, Reason::ChosenByPerson) {
            shown_name.push_str(" *");
        }
        let (start, end) = preset_name_parts(&shown_name);
        view.set_profile_start(start.into());
        view.set_profile_end(end.into());
        view.set_profile_line(pages::text(line.as_deref()));
        view.set_profile_short(pages::text(short.as_deref()));
        replace(
            &view.get_profile_facts(),
            frames
                .iter()
                .chain(advice)
                .chain(computer)
                .map(|fact| printable(fact).into())
                .collect(),
            |model| view.set_profile_facts(model),
        );
        replace(
            &view.get_offers(),
            screen.more.updates.offers.iter().map(offer_view).collect(),
            |model| view.set_offers(model),
        );
        view.set_last_game(pages::text(screen.last_game.as_deref()));
        view.set_play_time(
            screen
                .play_time
                .as_ref()
                .map_or_else(SharedString::new, |play| {
                    words::play_time(play.total, play.last, SystemTime::now()).into()
                }),
        );
        self.show_crash(&screen.crash);

        let (panel, steps, log) = match &screen.stage {
            Stage::Getting(getting) => {
                let room = if getting.about.is_some() {
                    STEPS_UNDER_ABOUT
                } else {
                    STEPS
                };
                (
                    Panel::Getting,
                    shown_steps(&getting.steps, room),
                    [].as_slice(),
                )
            }
            Stage::Crashed(log) => (
                Panel::Crash,
                [].as_slice(),
                &log[log.len().saturating_sub(LOG_LINES)..],
            ),
            Stage::Ready
            | Stage::Advised(_)
            | Stage::Checking
            | Stage::CheckingSaves
            | Stage::Blocked(_)
            | Stage::Running(_)
            | Stage::Failed(_)
            | Stage::Stopped
            | Stage::Closed => (Panel::None, [].as_slice(), [].as_slice()),
        };
        view.set_getting_about(match &screen.stage {
            Stage::Getting(Getting {
                about: Some(about), ..
            }) => printable(about).into(),
            _ => SharedString::new(),
        });
        view.set_getting_eta(match &screen.stage {
            Stage::Getting(Getting { eta: Some(eta), .. }) => printable(eta).into(),
            _ => SharedString::new(),
        });
        replace(
            &view.get_steps(),
            steps.iter().map(step_view).collect(),
            |model| view.set_steps(model),
        );
        view.set_progress(active_step(steps).map_or(0.0, |step| match step.progress {
            Progress::Active { done, total } => share(done, total),
            Progress::Checking | Progress::Unpacking => 1.0,
            Progress::Waiting
            | Progress::Reconnecting { .. }
            | Progress::Preparing
            | Progress::Done => 0.0,
        }));
        replace(
            &view.get_log(),
            log.iter().map(|line| log_line(line).into()).collect(),
            |model| view.set_log(model),
        );
        view.set_panel(panel);
        let stars = stars(screen);
        replace(
            &view.get_stars(),
            stars
                .map(|star| f32::from(star) / f32::from(FULL_STAR))
                .to_vec(),
            |model| view.set_stars(model),
        );
        view.set_stars_ready(stars == [FULL_STAR; 6]);
        // PLACEHOLDER(copy): what a screen reader calls the six stars, and how many are full.
        view.set_stars_name("Readiness".into());
        view.set_stars_value(stars_value(stars));
        self.show_interface_size(screen.more.window.interface_size);
        pages::display(self, screen);
        super::loom::display(self);
        if screen.maximize {
            self.window().set_maximized(true);
        }
        // The game the person closed the window over has ended: the window goes as asked. One the
        // platform cannot hide stays open, and its close button then closes it at once.
        if screen.close {
            self.leave_for_close();
            let _shown = self.hide();
        }
    }

    /// What the window does before it goes, closed by hand or by Relaunch: an open box leaves
    /// and takes what was typed, and a selection is dropped.
    pub(super) fn leave_for_close(&self) {
        self.global::<Question<'_>>().invoke_discard_selection();
        // An open box hears of it only once the markup's change handlers run, and nothing runs
        // them for a window that is gone.
        self.global::<BoxLeaving<'_>>().invoke_ask();
        slint::platform::update_timers_and_animations();
    }

    /// What the panel after a crash says and offers. A report asked for goes on the clipboard here,
    /// once.
    fn show_crash(&self, crash: &CrashNews) {
        let view = self.global::<MainView<'_>>();
        view.set_crash_meaning(pages::text(crash.meaning.as_deref()));
        view.set_crash_cause(pages::text(crash.cause.as_deref()));
        let fix = |words: fn(&str) -> String| {
            crash
                .fix
                .as_deref()
                .map_or_else(SharedString::new, |setting| {
                    printable(&words(setting)).into()
                })
        };
        view.set_fix_text(fix(words::fix_button));
        view.set_fix_name(fix(words::fix_name));
        let copied = crash.report.as_ref().map(|_| words::REPORT_COPIED);
        view.set_report_copied(pages::text(copied));
        if let Some(report) = &crash.report
            && report.number != view.get_report_number()
        {
            view.set_report_number(report.number);
            self.invoke_copy_text(SharedString::from(&*report.text));
        }
    }

    /// Calls `report` on the window's thread for everything a person does. It must return at once:
    /// the window stands still until it does.
    pub fn on_event(&self, report: impl Fn(Event) + 'static) {
        let report: Rc<dyn Fn(Event)> = Rc::new(report);
        pages::on_event(self, &report);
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
        view.on_stop_typing({
            let report = Rc::clone(&report);
            move |slot| {
                if let Some(which) = which(slot) {
                    report(Event::StopTyping(which));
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
        view.on_stop_and_close(always(Event::StopAndClose));
        // Closing while the game runs asks first; the game runs on until the person says stop.
        self.window().on_close_requested({
            let window = self.as_weak();
            move || match window.upgrade() {
                Some(window) if window.global::<MainView<'_>>().get_running() => {
                    window.global::<Question<'_>>().invoke_ask(Asking::Close);
                    CloseRequestResponse::KeepWindowShown
                }
                Some(window) => {
                    // The launcher hears of the close itself only once the window is gone, behind
                    // whatever it is told in between.
                    window.invoke_question_opened();
                    window.leave_for_close();
                    CloseRequestResponse::HideWindow
                }
                None => CloseRequestResponse::HideWindow,
            }
        });
        view.on_cancel(always(Event::CancelGetting));
        view.on_take_offer({
            let report = Rc::clone(&report);
            move |larp, version| {
                let what = if larp { Offered::Larp } else { Offered::Proton };
                report(Event::TakeOffer(what, version.to_string()));
            }
        });
        view.on_apply_fix(always(Event::ApplyFix));
        view.on_copy_report(always(Event::CopyReport));
        view.on_open_full_log(always(Event::OpenFullLog));
        view.on_elevate(always(Event::Elevate));
        view.on_switch_access({
            let report = Rc::clone(&report);
            move |index, on| {
                let access = usize::try_from(index)
                    .ok()
                    .and_then(|index| SWITCHES.get(index).copied());
                if let Some(access) = access {
                    report(Event::Allow(access, on));
                }
            }
        });
        view.on_pick_profile({
            let report = Rc::clone(&report);
            move |index| {
                if let Ok(index) = usize::try_from(index) {
                    report(Event::PickProfile(index));
                }
            }
        });
        view.on_open_graphics({
            let report = Rc::clone(&report);
            move || report(Event::ShowSection(crate::ui::screen::Section::Graphics))
        });
    }

    /// Draws the interface at the size of [`INTERFACE_SIZES`] the person keeps, or at the largest
    /// one the window's display has room for, and offers the sizes that fit that display. The
    /// window follows its interface: it grows or shrinks by as much, no further than the display
    /// and no smaller than the size's smallest window.
    fn show_interface_size(&self, kept: usize) {
        let size = self.global::<Size<'_>>();
        let kept = kept.min(INTERFACE_SIZES.len().saturating_sub(1));
        size.set_kept(i32::try_from(kept).unwrap_or(0));
        let smallest = LogicalSize::new(size.get_smallest_width(), size.get_smallest_height());
        let display = self.display_size();
        let offered = sizes_that_fit(smallest, display);
        let drawn = kept.min(offered.saturating_sub(1));
        let settings = self.global::<SettingsView<'_>>();
        let sizes = settings.get_interface_sizes();
        // A drag can send many moves on one display. The choices are always a
        // prefix of INTERFACE_SIZES, but an initial resize may still be pending.
        if !size.get_unbounded()
            && sizes.row_count() == offered
            && usize::try_from(settings.get_interface_size()) == Ok(drawn)
        {
            return;
        }
        replace(
            &sizes,
            INTERFACE_SIZES
                .iter()
                .take(offered)
                .map(|percent| slint::format!("{percent}%"))
                .collect(),
            |model| settings.set_interface_sizes(model),
        );
        settings.set_interface_size(i32::try_from(drawn).unwrap_or(0));

        let factor = INTERFACE_SIZES
            .get(drawn)
            .map_or(1.0, |&percent| f32::from(percent) / 100.0);
        let grown = factor / size.get_interface();
        size.set_interface(factor);

        // A maximized or full-screen window keeps its size, and lays the page out anew in it.
        let window = self.window();
        if window.is_maximized() || window.is_fullscreen() {
            return;
        }
        let changed = (grown - 1.0).abs() > f32::EPSILON;
        if !changed && !size.get_unbounded() {
            return;
        }
        let now = window.size().to_logical(window.scale_factor());
        // A window that is not on the desktop yet opens at the size its interface asks for.
        if now.width <= 0.0 || now.height <= 0.0 {
            size.set_unbounded(true);
            return;
        }
        if changed || display.is_some() {
            let wanted = if changed {
                LogicalSize::new((now.width * grown).round(), (now.height * grown).round())
            } else {
                now
            };
            let least = LogicalSize::new(smallest.width * factor, smallest.height * factor);
            let sized = bounded(wanted, display, least);
            if sized != now {
                window.set_size(sized);
            }
        }
        // Held to its display once: from then on the person sizes the window as they like.
        size.set_unbounded(display.is_none());
    }

    /// Shows the interface size again for the display the window stands on now: the sizes on
    /// offer follow that display, and a window sized before anybody knew it is held to it.
    pub(super) fn fit_display(&self) {
        let kept = self.global::<Size<'_>>().get_kept();
        self.show_interface_size(usize::try_from(kept).unwrap_or(0));
    }

    /// The display the window is on, in the window's own pixels: what the window system says
    /// now, else what it said last, and `None` while it has said nothing.
    fn display_size(&self) -> Option<LogicalSize> {
        let window = self.window();
        let scale = window.scale_factor();
        let told = window
            .with_winit_window(|shown| {
                shown.current_monitor().map(|monitor| {
                    let size = monitor.size();
                    PhysicalSize::new(size.width, size.height).to_logical(scale)
                })
            })
            .flatten();
        if let Some(told) = told {
            self.set_display_width(told.width.floor());
            self.set_display_height(told.height.floor());
        }
        let (width, height) = (self.get_display_width(), self.get_display_height());
        (width > 0.0 && height > 0.0).then_some(LogicalSize::new(width, height))
    }
}

/// How many of [`INTERFACE_SIZES`], from the smallest up, draw their smallest window on a display
/// of this size: all of them while nobody knows the display, and never none.
fn sizes_that_fit(smallest: LogicalSize, display: Option<LogicalSize>) -> usize {
    let Some(display) = display else {
        return INTERFACE_SIZES.len();
    };
    INTERFACE_SIZES
        .iter()
        .take_while(|&&percent| {
            let percent = f32::from(percent);
            smallest.width * percent / 100.0 <= display.width
                && smallest.height * percent / 100.0 <= display.height
        })
        .count()
        .max(1)
}

/// `wanted`, no larger than the display where somebody knows it and no smaller than `least`,
/// which wins where both cannot hold.
fn bounded(wanted: LogicalSize, display: Option<LogicalSize>, least: LogicalSize) -> LogicalSize {
    let within = display.map_or(wanted, |display| {
        LogicalSize::new(
            wanted.width.min(display.width),
            wanted.height.min(display.height),
        )
    });
    LogicalSize::new(
        within.width.max(least.width),
        within.height.max(least.height),
    )
}

/// Puts `rows` into `model` where it has as many already, because a new model builds its controls
/// anew and the one a person is on would lose the keyboard.
pub(super) fn replace<T: Clone + PartialEq + 'static>(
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
    let path = slot
        .beneath()
        .shown_path()
        .map_or_else(PathView::default, path_view);
    // The box to type in stands in the path's place, and starts with it.
    let typing = matches!(slot, Slot::Typing { .. });
    let (path, typed_from) = if typing {
        (PathView::default(), path.whole)
    } else {
        (path, SharedString::new())
    };
    let matches = match slot {
        Slot::Several { matches, .. } => matches.as_slice(),
        Slot::Empty
        | Slot::NotFound
        | Slot::Filled { .. }
        | Slot::Told { .. }
        | Slot::Refused { .. }
        | Slot::Searching { .. }
        | Slot::Typing { .. } => &[],
    };
    let matches: Vec<MatchView> = matches
        .iter()
        .map(|found| MatchView {
            path: path_view(&found.path),
            note: found
                .origin
                .map_or_else(SharedString::new, |origin| origin_note(origin).into()),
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
        path,
        note: slot_note(slot, which).into(),
        is_problem: matches!(slot.beneath(), Slot::NotFound | Slot::Refused { .. }),
        empty: matches!(slot, Slot::Empty),
        typing,
        typed_from,
        matches: model,
    }
}

fn slot_note(slot: &Slot, which: Which) -> String {
    match (slot, which) {
        (Slot::Empty, Which::Folder) => "The folder with game files (~208GB).".to_owned(),
        (Slot::Empty, Which::Exe) => "The game executable (game_scarlett_master.exe).".to_owned(),
        (Slot::Filled { origin, .. }, _) => origin_note(*origin).to_owned(),
        (Slot::NotFound, Which::Folder) => "No game folder detected.".to_owned(),
        (Slot::NotFound, Which::Exe) => "No exe found.".to_owned(),
        (Slot::Searching { slow: true, .. }, Which::Folder) => "Searching for the exe.".to_owned(),
        (Slot::Searching { slow: true, .. }, Which::Exe) => {
            "Searching for the game folder.".to_owned()
        }
        (Slot::Searching { slow: false, .. }, _) => String::new(),
        (
            Slot::Refused {
                sentence,
                kept: Some(kept),
                ..
            },
            _,
        ) => {
            format!("{sentence} {}", words::still_using(kept))
        }
        (
            Slot::Told { sentence, .. }
            | Slot::Refused { sentence, .. }
            | Slot::Several { sentence, .. }
            | Slot::Typing { sentence, .. },
            _,
        ) => sentence.clone(),
    }
}

fn offer_view(offer: &Offer) -> OfferView {
    let Offer {
        what,
        version,
        sentence,
        notes,
        size,
        waits,
        cancels,
        source_larp,
        problem,
    } = offer;
    let (install, install_name) = if *waits {
        (SharedString::new(), SharedString::new())
    } else if *cancels {
        (
            words::LARP_CANCEL.into(),
            words::larp_cancel_name(version).into(),
        )
    } else if *source_larp {
        (
            words::larp_source_get(*size).into(),
            words::larp_source_get_name(version).into(),
        )
    } else {
        (
            words::build_install(false, Some(*size)).into(),
            printable(&words::install_name(*what, version)).into(),
        )
    };
    OfferView {
        larp: *what == Offered::Larp,
        version: version.into(),
        sentence: printable(sentence).into(),
        notes: if *waits {
            words::OFFER_WAITS.into()
        } else {
            printable(notes).into()
        },
        install,
        install_name,
        problem: pages::text(problem.as_deref()),
    }
}

/// How a path was found.
fn origin_note(origin: Origin) -> &'static str {
    match origin {
        Origin::Chosen => "",
        Origin::FoundInside | Origin::FoundBeside | Origin::FoundAbove | Origin::FoundBelow => {
            "Auto-detected."
        }
    }
}

pub(super) fn path_view(path: &Path) -> PathView {
    let whole = printable(&path.to_string_lossy());
    // Windows takes `\` as well as `/` between the names of a path.
    let name_at = whole
        .trim_end_matches(std::path::is_separator)
        .rfind(std::path::is_separator)
        .unwrap_or(0);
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

/// A preset name's beginning and its last letters, which a line shortened in its middle keeps.
fn preset_name_parts(name: &str) -> (String, String) {
    let end_at = name
        .char_indices()
        .rev()
        .nth(PRESET_NAME_END - 1)
        .map_or(0, |(at, _)| at);
    let (start, end) = name.split_at(end_at);
    (start.to_owned(), end.to_owned())
}

/// A line break or another control character inside a name or a log line would leave its row.
pub(super) fn printable(text: &str) -> String {
    text.replace(char::is_control, "\u{fffd}")
}

/// Several lines of text, each made printable, with the line breaks between them kept.
pub(super) fn printable_lines(text: &str) -> String {
    text.split('\n')
        .map(printable)
        .collect::<Vec<String>>()
        .join("\n")
}

/// Windows programs end their lines with a carriage return and line them up with tabs.
pub(super) fn log_line(line: &str) -> String {
    printable(&line.trim_end().replace('\t', "    "))
}

/// The sentence that names the file to choose next.
pub(super) fn missing_file(screen: &Screen) -> Option<&'static str> {
    let has_path = |slot: &Slot| slot.path().is_some();
    match (has_path(&screen.folder), has_path(&screen.exe)) {
        (true, true) => None,
        (true, false) => Some("Choose the game exe."),
        (false, true) => Some("Choose the game folder."),
        (false, false) => Some("Choose the game folder or exe. The other is auto-detected."),
    }
}

/// How full each of the six stars is, in thousandths: one for each slot that holds its path, one
/// for the system check, and three that fill as one span with the share of the first Play's bytes
/// that are on the computer.
fn stars(screen: &Screen) -> [u16; 6] {
    let full = |is: bool| if is { FULL_STAR } else { 0 };
    let Readiness {
        checked,
        have,
        total,
    } = screen.ready;
    let got = (u128::from(have.min(total)) * u128::from(BYTES_SPAN))
        .checked_div(total.into())
        .unwrap_or(0);
    let got = u16::try_from(got).unwrap_or(BYTES_SPAN);
    // The part of the span that lies in the star starting at `start`.
    let within = |start: u16| got.saturating_sub(start).min(FULL_STAR);
    [
        full(screen.folder.path().is_some()),
        full(screen.exe.path().is_some()),
        full(checked),
        within(0),
        within(FULL_STAR),
        within(2 * FULL_STAR),
    ]
}

/// "4 of 6", or "4.5 of 6" with a star partly full: tenths, rounded down.
fn stars_value(stars: [u16; 6]) -> SharedString {
    let tenths: u16 = stars.iter().sum::<u16>() / (FULL_STAR / 10);
    let (whole, tenth) = (tenths / 10, tenths % 10);
    // PLACEHOLDER(copy): how many of the six stars are full, for a screen reader.
    if tenth == 0 {
        slint::format!("{whole} of 6")
    } else {
        slint::format!("{whole}.{tenth} of 6")
    }
}

fn play_text(stage: &Stage) -> &'static str {
    match stage {
        Stage::Ready
        | Stage::Advised(_)
        | Stage::Checking
        | Stage::CheckingSaves
        | Stage::Blocked(_)
        | Stage::Getting(_)
        | Stage::Failed(_)
        | Stage::Stopped
        | Stage::Closed => "Play",
        Stage::Running(_) => "Stop",
        Stage::Crashed(_) => "Play again",
    }
}

/// What stops the game comes before the file still to choose: choosing it would not let the game
/// start. The slot lines name that file all the same.
fn status(stage: &Stage, missing: Option<&str>, platform: Platform) -> SharedString {
    match (stage, missing) {
        (Stage::Running(running), _) => running_status(running).into(),
        (Stage::Getting(getting), _) => getting_status(&getting.steps, platform).into(),
        (Stage::Blocked(sentence) | Stage::Failed(sentence), _)
        | (Stage::Advised(sentence), None) => sentence.into(),
        (
            Stage::Ready
            | Stage::Advised(_)
            | Stage::Checking
            | Stage::CheckingSaves
            | Stage::Stopped
            | Stage::Closed
            | Stage::Crashed(_),
            Some(missing),
        ) => missing.into(),
        (Stage::Ready, None) => "Ready to play!".into(),
        (Stage::Checking, None) => "Checking your system.".into(),
        // PLACEHOLDER(copy): beside Play while a save operation reads the store.
        (Stage::CheckingSaves, None) => "Checking your saves.".into(),
        // R8, R9, R10, as the Logs page says how each run ended.
        (Stage::Stopped, None) => words::ending(Ending::Stopped).into(),
        (Stage::Closed, None) => words::ending(Ending::Closed).into(),
        (Stage::Crashed(_), None) => words::ending(Ending::Crashed).into(),
    }
}

/// R1, R2, R4 and R7, with each sentence that holds while the game runs on a line of its own under
/// it.
fn running_status(running: &Running) -> String {
    let status = match running.phase {
        Phase::Starting => "Starting the game!".to_owned(),
        Phase::Shaders(percent) => format!("Compiling shaders: {percent}%."),
        Phase::Playing => "The game is running!".to_owned(),
        Phase::Stopping => "Stopping the game.".to_owned(),
    };
    std::iter::once(status)
        .chain(running.lines.iter().map(|line| printable(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// For the step under way. A step without a byte count is the game's Windows
/// folder on Linux, and larp's own folder on Windows.
fn getting_status(steps: &[Step], platform: Platform) -> String {
    let Some(step) = active_step(steps) else {
        return "Getting everything ready...".to_owned();
    };
    let name = printable(&step.name);
    match step.progress {
        Progress::Active { total: 0, .. } => format!("Getting {name}."),
        Progress::Active { done, total } => format!("Getting {name}: {}.", percent(done, total)),
        Progress::Reconnecting { done } => format!(
            "Connection lost. Retrying, keeping the {} already downloaded.",
            words::amount(done)
        ),
        Progress::Checking => format!("Checking {name}."),
        Progress::Unpacking => format!("Unpacking {name}."),
        Progress::Preparing if platform == Platform::Linux => {
            "Setting up the game's Windows folder.".to_owned()
        }
        // PLACEHOLDER(copy): what the window says while larp's folder is set up on Windows.
        Progress::Preparing => format!("Setting up {name}."),
        Progress::Waiting | Progress::Done => "Getting everything ready...".to_owned(),
    }
}

fn switch_view(access: Access, allowed: &std::collections::BTreeSet<Access>) -> SwitchView {
    let on = allowed.contains(&access);
    let name = match access {
        Access::Sound => "Sound",
        Access::Controller => "Controller",
        Access::Network => "Network",
        Access::Microphone => "Microphone",
    };
    let line = match (access, on) {
        (Access::Sound | Access::Controller, _) => "",
        (Access::Network, true) => "Allow the game to go online.",
        (Access::Network, false) => "Don't allow the game to go online.",
        (Access::Microphone, true) => "Allow the game to access your microphone.",
        (Access::Microphone, false) => "Don't allow the game to access your microphone.",
    };
    SwitchView {
        name: name.into(),
        line: line.into(),
        on,
    }
}

/// The `room` steps the panel has room for, with the active one among them.
fn shown_steps(steps: &[Step], room: usize) -> &[Step] {
    let reached = steps
        .iter()
        .rposition(|step| step.progress != Progress::Waiting)
        .unwrap_or(0);
    let end = (reached + 2).clamp(room.min(steps.len()), steps.len());
    &steps[end.saturating_sub(room)..end]
}

fn step_view(step: &Step) -> StepView {
    let (state, amount) = match step.progress {
        Progress::Waiting => (StepState::Waiting, SharedString::new()),
        Progress::Active { total: 0, .. } | Progress::Preparing => {
            (StepState::Active, SharedString::new())
        }
        Progress::Active { done, total } => (StepState::Active, percent(done, total)),
        Progress::Reconnecting { .. } => (StepState::Active, "Waiting for the connection".into()),
        Progress::Checking => (StepState::Active, "Checking".into()),
        Progress::Unpacking => (StepState::Active, "Unpacking".into()),
        Progress::Done => (StepState::Done, "Done".into()),
    };
    StepView {
        name: printable(&step.name).into(),
        amount,
        state,
    }
}

/// The step that is under way.
fn active_step(steps: &[Step]) -> Option<&Step> {
    steps.iter().find(|step| match step.progress {
        Progress::Active { .. }
        | Progress::Reconnecting { .. }
        | Progress::Checking
        | Progress::Unpacking
        | Progress::Preparing => true,
        Progress::Waiting | Progress::Done => false,
    })
}

/// "41%" of a known total. Rounded down, so 100% shows only once every byte is in.
fn percent(done: u64, total: u64) -> SharedString {
    slint::format!("{}%", words::share_percent(done, total))
}

fn share(done: u64, total: u64) -> f32 {
    let thousandths = (u128::from(done.min(total)) * 1000)
        .checked_div(total.into())
        .unwrap_or(0);
    u16::try_from(thousandths).map_or(1.0, f32::from) / 1000.0
}
