//! Puts a [`Screen`] into words and hands it to the markup, and turns what the markup reports into
//! [`Event`]s.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use slint::private_unstable_api::re_exports::{ChangeTracker, WindowInner};
use slint::winit_030::WinitWindowAccessor;
#[cfg(target_os = "linux")]
use slint::winit_030::winit::window::UserAttentionType;
use slint::{
    CloseRequestResponse, ComponentHandle, LogicalPosition, LogicalSize, Model, ModelRc,
    PhysicalPosition, PhysicalSize, SharedString, Timer, VecModel,
};

use crate::engine::state::{WINDOW_SIZE_MAX, WINDOW_SIZE_MIN};
use crate::engine::watch;
use crate::markup::{
    AccessView, AppWindow, Asking, BoxLeaving, Cut, DropTarget, Elevation, MainView, MatchView,
    MoveInRowView, MoveInView, Panel, PathView, Question, ReplaceView, SettingsView, Size,
    SlotState, SlotView, StepState, StepView, SwitchView, Tips,
};
use crate::ui::screen::{
    Access, CrashNews, Elevate, Event, Getting, INTERFACE_SIZES, MoveIn, MoveInAction, MoveInRow,
    Origin, Page, Phase, Picture, Platform, Progress, Readiness, Reason, Running, Screen, Slot,
    Stage, Step, Which,
};
use crate::ui::{pages, words};

/// The last lines of the log that the panel after a crash shows.
const LOG_LINES: usize = 3;
/// Letters of a file name that stay readable however little room there is.
const NAME_END: usize = 14;
/// Letters of a preset name that stay readable in the narrowest preset picker.
const PRESET_NAME_END: usize = 12;
/// Letters of a session's first line that stay readable when the line is cut in its middle.
pub(super) const TITLE_END: usize = 14;

/// The tiles, in the order they stand.
const SWITCHES: [Access; 3] = [Access::Sound, Access::Controller, Access::Microphone];
/// A star that is full, in the thousandths the stars are counted in.
const FULL_STAR: u16 = 1000;
/// The last three stars, which the bytes of the first Play's parts fill as one span.
const BYTES_SPAN: u16 = 3 * FULL_STAR;
/// How long after the window moves under a tip its round runs: long enough for a layout to take
/// out what went, short enough that a gone control's tip goes at once.
const TIPS_ROUND: Duration = Duration::from_millis(100);

std::thread_local! {
    /// A round of the tips is due for this window's thread.
    static TIPS_ROUND_DUE: Cell<bool> = const { Cell::new(false) };
    static CLOSING: Arc<AtomicBool> = Arc::default();
}

/// Whether the window of this thread is closing: from then on a second start is told `no`.
pub(super) fn closing() -> Arc<AtomicBool> {
    CLOSING.with(Arc::clone)
}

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
        if screen.page != Page::Main {
            self.global::<DropTarget<'_>>().set_over(false);
        }
        self.set_checked_answered(screen.check_answered);

        let sandboxed = screen.platform == Platform::Linux;
        view.set_sandboxed(sandboxed);
        let line = |line: Option<String>| line.map_or_else(SharedString::new, SharedString::from);
        view.set_sandbox_line(if sandboxed {
            words::sandbox_line(screen.fence()).into()
        } else {
            SharedString::new()
        });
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

        show_bar(&view, &screen.stage, screen.shaders_share);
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
        // The panel after a crash has a line of its own for a backup that failed.
        let crashed = matches!(screen.stage, Stage::Crashed(_));
        let no_backup = screen.no_backup.as_deref();
        // A slot that is being searched for says so itself, and may be filled the next moment.
        let searching = slots
            .iter()
            .any(|slot| matches!(slot, Slot::Searching { .. }));
        let to_choose = missing.filter(|_| !searching);
        let mut said = status(&screen.stage, typing.or(to_choose));
        for why in [
            typing,
            no_backup.filter(|_| !crashed && missing.is_none()),
            screen.left_out.as_deref().filter(|_| missing.is_none()),
        ]
        .into_iter()
        .flatten()
        {
            if !said.iter().any(|line| line == why) {
                said.push(why.to_owned());
            }
        }
        if let Some(line) = first_start(screen, missing.is_none() && typing.is_none() && !searching)
        {
            said.push(line);
        }
        view.set_status(said.join("\n").into());
        view.set_crash_no_backup(pages::text(no_backup.filter(|_| crashed)));
        view.set_status_is_problem(match &screen.stage {
            Stage::Blocked(_) => true,
            Stage::Failed(sentence) => sentence != words::STOPPED,
            _ => false,
        });

        // The sandbox's switches, which a system without the sandbox leaves out.
        let switches = if sandboxed {
            SWITCHES
                .into_iter()
                .filter_map(|access| switch_view(access, screen))
                .collect()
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
            recommended,
            line,
            lines,
            short,
            frames,
            advice,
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
        // The star on the preset says why it was picked; a card nobody could tell has no such one.
        view.set_profile_reason(match reason {
            Reason::ChosenByPerson | Reason::PickedFor { .. } => SharedString::new(),
            Reason::Unknown { card } => printable(&words::unknown_card(card.as_deref())).into(),
        });
        let recommended = recommended
            .as_ref()
            .filter(|recommended| recommended.profile == chosen && !profiles.is_empty());
        view.set_recommended_for(recommended.map_or_else(SharedString::new, |recommended| {
            words::recommended_for(&printable(&recommended.card), recommended.memory_gb).into()
        }));
        view.set_profile_edited(screen.more.graphics.has_changes);
        let shown_name = profiles
            .get(chosen)
            .map_or_else(String::new, |name| printable(name));
        let (start, end) = preset_name_parts(&shown_name);
        view.set_profile_start(start.into());
        view.set_profile_end(end.into());
        view.set_profile_line(pages::text(line.as_deref()));
        replace(
            &view.get_profile_lines(),
            lines.iter().map(|line| printable(line).into()).collect(),
            |model| view.set_profile_lines(model),
        );
        view.set_profile_short(pages::text(short.as_deref()));
        view.set_profile_frames(pages::text(frames.as_deref()));
        replace(
            &view.get_profile_advice(),
            advice.iter().map(|fact| printable(fact).into()).collect(),
            |model| view.set_profile_advice(model),
        );
        view.set_has_update(has_update(screen));
        show_figures(&view, screen);
        self.show_crash(&screen.crash);

        let (panel, steps, log) = match &screen.stage {
            Stage::Getting(getting) => (Panel::Getting, getting.steps.as_slice(), [].as_slice()),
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
        replace(
            &view.get_steps(),
            steps.iter().map(step_view).collect(),
            |model| view.set_steps(model),
        );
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
        view.set_stars_name("Readiness".into());
        view.set_stars_value(stars_value(stars));
        let size = self.global::<Size<'_>>();
        if let Some([width, height]) = screen.more.window.kept_size
            && size.get_base_width() <= 0.0
        {
            size.set_base_width(f32::from(width));
            size.set_base_height(f32::from(height));
        }
        self.show_interface_size(screen.more.window.interface_size);
        pages::display(self, screen);
        show_move_in(&self.global::<MoveInView<'_>>(), &screen.move_in);
        let replace = self.global::<ReplaceView<'_>>();
        if let Some(question) = &screen.replacing {
            replace.set_title(printable(&question.title).into());
            replace.set_text(printable(&question.text).into());
        }
        replace.set_number(screen.replacing.as_ref().map_or(0, |asked| asked.number));
        super::loom::display(self);
        if screen.maximize {
            self.window().set_maximized(true);
        }
        // The game the person closed the window over has ended: the window goes as asked. One the
        // platform cannot hide stays open, and its close button then closes it at once.
        if screen.close {
            closing().store(true, Ordering::SeqCst);
            self.leave_for_close();
            let _shown = self.hide();
        }
        self.tips_moved();
    }

    /// Something the window shows changed: a tip of a control that went follows its round.
    pub(super) fn tips_moved(&self) {
        if !self.global::<Tips<'_>>().get_asked() {
            return;
        }
        TIPS_ROUND_DUE.with(|due| {
            if due.replace(true) {
                return;
            }
            let window = self.as_weak();
            Timer::single_shot(TIPS_ROUND, move || {
                TIPS_ROUND_DUE.with(|due| due.set(false));
                if let Some(window) = window.upgrade() {
                    // The change handlers answer the change first, as the event loop would before
                    // a layout, and then Slint takes out what went, so the round sees the tree
                    // as the next frame would.
                    ChangeTracker::run_change_handlers();
                    WindowInner::from_pub(window.window()).ensure_tree_instantiated();
                    let tips = window.global::<Tips<'_>>();
                    if tips.get_asked() {
                        tips.invoke_call_roll();
                    }
                }
            });
        });
    }

    /// Whether closing may go on now: asks first while the game runs, and tells the launcher.
    pub(super) fn close_asked(&self) -> bool {
        if self.global::<MainView<'_>>().get_running() {
            self.global::<Question<'_>>().invoke_ask(Asking::Close);
            return false;
        }
        // The launcher hears of the close once the window is gone, behind what it is told.
        self.invoke_question_opened();
        self.leave_for_close();
        closing().store(true, Ordering::SeqCst);
        true
    }

    /// Brings the window to the front on its own thread, out of minimized first, with `token`
    /// where the desktop hands focus by one; `false` while it has no winit window yet.
    pub(super) fn bring_to_front(&self, token: Option<&str>) -> bool {
        #[cfg(not(target_os = "linux"))]
        let _ = token;
        self.window()
            .with_winit_window(|shown| {
                shown.set_minimized(false);
                #[cfg(target_os = "linux")]
                if crate::wayland::bring_to_front(shown, token) {
                    return;
                }
                shown.focus_window();
                #[cfg(target_os = "linux")]
                if !shown.has_focus() {
                    shown.request_user_attention(Some(UserAttentionType::Informational));
                }
            })
            .is_some()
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
        // The first sentence of a known cause is the panel's title, and the rest stands under it.
        let (title, rest) = match crash.cause.as_deref() {
            None => (words::CRASHED, ""),
            Some(cause) => cause
                .split_once(". ")
                .map_or((cause, ""), |(first, rest)| (first, rest)),
        };
        view.set_crash_title(printable(title.trim_end_matches('.')).into());
        view.set_crash_cause(printable(rest).into());
        view.set_crash_meaning(pages::text(crash.meaning.as_deref()));
        view.set_fix_changes(pages::text(crash.fix.as_deref()));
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
        let cut = self.global::<Cut<'_>>();
        let letters = |count: i32| usize::try_from(count).unwrap_or(0);
        cut.on_start(move |text, count| {
            let start: String = text.chars().take(letters(count)).collect();
            start.trim_end().into()
        });
        cut.on_rest(move |text, count| {
            text.chars().skip(letters(count)).collect::<String>().into()
        });
        self.global::<Tips<'_>>().on_moved({
            let window = self.as_weak();
            move || {
                if let Some(window) = window.upgrade() {
                    window.tips_moved();
                }
            }
        });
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
        let stop_and_close = always(Event::StopAndClose);
        view.on_stop_and_close(move || {
            closing().store(true, Ordering::SeqCst);
            stop_and_close();
        });
        // Closing while the game runs asks first; the game runs on until the person says stop.
        self.window().on_close_requested({
            let window = self.as_weak();
            move || match window.upgrade() {
                Some(window) if window.close_asked() => CloseRequestResponse::HideWindow,
                Some(_) => CloseRequestResponse::KeepWindowShown,
                None => CloseRequestResponse::HideWindow,
            }
        });
        view.on_run_length(|since| {
            since
                .parse()
                .ok()
                .and_then(|since| {
                    let since = SystemTime::UNIX_EPOCH + Duration::from_secs(since);
                    SystemTime::now().duration_since(since).ok()
                })
                .map_or_else(SharedString::new, |run| {
                    words::running_for(run.as_secs()).into()
                })
        });
        view.on_open_logs(always(Event::OpenLogs));
        view.on_cancel(always(Event::CancelGetting));
        view.on_apply_fix(always(Event::ApplyFix));
        view.on_copy_report(always(Event::CopyReport));
        view.on_open_full_log(always(Event::OpenFullLog));
        view.on_elevate(always(Event::Elevate));
        self.global::<ReplaceView<'_>>().on_answer({
            let report = Rc::clone(&report);
            move |number, is_agreed| report(Event::AnswerReplace(number, is_agreed))
        });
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
        let moved = self.global::<MoveInView<'_>>();
        let send = |action: MoveInAction| {
            let report = Rc::clone(&report);
            move || report(Event::MoveIn(action))
        };
        moved.on_card_bring_over(send(MoveInAction::OpenList));
        moved.on_card_no_thanks(send(MoveInAction::NoThanks));
        moved.on_list_choose_folder(send(MoveInAction::ChooseFolder));
        moved.on_list_cancel(send(MoveInAction::Cancel));
        moved.on_list_bring_over(send(MoveInAction::BringOver));
        moved.on_copy_cancel(send(MoveInAction::Stop));
        moved.on_result_clean_up(send(MoveInAction::CleanUp));
        moved.on_result_later(send(MoveInAction::Later));
        moved.on_saves_bring_over(send(MoveInAction::Look));
        moved.on_row_toggled({
            let report = Rc::clone(&report);
            move |index, on| {
                if let Ok(index) = usize::try_from(index) {
                    report(Event::MoveIn(MoveInAction::Toggle(index, on)));
                }
            }
        });
    }

    /// The size the person gave the window at interface size 1, rounded; `None` while the
    /// person did not resize it.
    pub fn window_size(&self) -> Option<[u16; 2]> {
        let size = self.global::<Size<'_>>();
        if !size.get_resized() {
            return None;
        }
        let (least, most) = (f32::from(WINDOW_SIZE_MIN), f32::from(WINDOW_SIZE_MAX));
        let whole = |length: f32| length.round().clamp(least, most) as u16;
        Some([whole(size.get_base_width()), whole(size.get_base_height())])
    }

    /// Asks a window made anew on show for the size it had, and its next look to size it again.
    pub fn restore_size(&self) {
        let size = self.global::<Size<'_>>();
        let (width, height) = (size.get_shown_width(), size.get_shown_height());
        if self.window().has_winit_window() || width <= 0.0 || height <= 0.0 {
            return;
        }
        size.set_shown_width(0.0);
        size.set_shown_height(0.0);
        self.window().set_size(LogicalSize::new(width, height));
    }

    /// Draws the interface at the size of [`INTERFACE_SIZES`] the person keeps, or at the largest
    /// one the display has room for, keeping each size's window unless the person resized between.
    fn show_interface_size(&self, kept: usize) {
        let size = self.global::<Size<'_>>();
        let kept = kept.min(INTERFACE_SIZES.len().saturating_sub(1));
        size.set_kept(i32::try_from(kept).unwrap_or(0));
        let smallest = LogicalSize::new(size.get_smallest_width(), size.get_smallest_height());
        let display = self.display_size();
        let moved = display.is_some_and(|at| {
            let (w, h) = (
                size.get_sized_display_width(),
                size.get_sized_display_height(),
            );
            // A window no display has held yet is held to this one, on every system and at 100 %.
            w <= 0.0 || h <= 0.0 || !same(at.size, LogicalSize::new(w, h))
        });
        let window = self.window();
        let scale = window.scale_factor();
        let now = window.size().to_logical(scale);
        let place = window.position().to_logical(scale);
        // The frame is measured before the window is asked for another size, while its outer size
        // and its content still belong to one another.
        let frame = window
            .with_winit_window(|shown| {
                let outer = shown.outer_size();
                let inner = shown.inner_size();
                frame_between(
                    PhysicalSize::new(outer.width, outer.height).to_logical(scale),
                    PhysicalSize::new(inner.width, inner.height).to_logical(scale),
                )
            })
            .unwrap_or_default();
        let offered = sizes_that_fit(smallest, display, frame);
        let drawn = kept.min(offered.saturating_sub(1));
        let settings = self.global::<SettingsView<'_>>();
        let sizes = settings.get_interface_sizes();
        let same_rows = sizes.row_count() == offered
            && usize::try_from(settings.get_interface_size()) == Ok(drawn);
        let factor = INTERFACE_SIZES
            .get(drawn)
            .map_or(1.0, |&percent| f32::from(percent) / 100.0);
        let previous = size.get_interface();
        let changed = (factor - previous).abs() > f32::EPSILON;
        let deferred = size.get_deferred_resize();
        let unbounded = size.get_unbounded();
        // A kept size in the base sizes the window on its first look, which has no size yet.
        let opening = size.get_shown_width() <= 0.0 && size.get_base_width() > 0.0;
        // A drag can send many moves on one display. The choices are always a
        // prefix of INTERFACE_SIZES, but an initial resize may still be pending.
        let early = !unbounded && !deferred && !moved && same_rows && !changed;
        let acts = changed || deferred || moved || unbounded || opening;

        // A maximized or full-screen window keeps its size, and lays the page out anew in it; its
        // size is never the person's own.
        if window.is_maximized() || window.is_fullscreen() {
            if !early {
                show_sizes(&settings, &sizes, offered, drawn);
                size.set_interface(factor);
            }
            if changed {
                size.set_deferred_resize(true);
            }
            return;
        }
        if !early {
            show_sizes(&settings, &sizes, offered, drawn);
            size.set_interface(factor);
        }
        // A window that is not on the desktop yet opens at the size its interface asks for.
        if now.width <= 0.0 || now.height <= 0.0 {
            if acts {
                size.set_sized_at(factor);
                size.set_unbounded(true);
            }
            return;
        }
        // A person's resize sets the base size; a size the window has because SixStar asked for
        // it, or because the display held it smaller, is not the person's.
        let mut known = Known {
            base: LogicalSize::new(size.get_base_width(), size.get_base_height()),
            shown: LogicalSize::new(size.get_shown_width(), size.get_shown_height()),
            asked: LogicalSize::new(size.get_asked_width(), size.get_asked_height()),
        };
        let fresh = absent(known.shown);
        if opening {
            known.shown = now;
        } else if known.took(now, size.get_sized_at(), unbounded) == Whose::Person && !fresh {
            size.set_resized(true);
        }
        remember(&size, known);
        if !acts {
            return;
        }
        let wanted = if opening || changed || deferred || moved {
            LogicalSize::new(
                (known.base.width * factor).round(),
                (known.base.height * factor).round(),
            )
        } else {
            now
        };
        let least = LogicalSize::new(smallest.width * factor, smallest.height * factor);
        let sized = bounded(wanted, display, frame, least);
        if sized != now || !absent(known.asked) {
            window.set_size(sized);
            known.asked_for(sized, window.size().to_logical(scale));
        } else {
            known.shown = sized;
            known.asked = LogicalSize::default();
        }
        remember(&size, known);
        size.set_sized_at(factor);
        size.set_deferred_resize(false);
        size.set_sized_display_width(display.map_or(0.0, |at| at.size.width));
        size.set_sized_display_height(display.map_or(0.0, |at| at.size.height));
        if changed || deferred || moved || sized != now {
            self.keep_on_display(display, place, sized, frame);
        }
        // Held to its display once: from then on the person sizes the window as they like.
        size.set_unbounded(display.is_none());
    }

    /// Keeps the window's whole frame, including the frame around it, on `display`; the frame
    /// was measured before the window was asked for its new `sized` content.
    fn keep_on_display(
        &self,
        display: Option<Display>,
        place: LogicalPosition,
        sized: LogicalSize,
        frame: LogicalSize,
    ) {
        let Some(display) = display else {
            return;
        };
        let at = kept_at(place, sized, frame, display);
        if (at.x - place.x).abs() > 0.5 || (at.y - place.y).abs() > 0.5 {
            let scale = self.window().scale_factor();
            let (x, y) = ((at.x * scale).round() as i32, (at.y * scale).round() as i32);
            self.window().set_position(PhysicalPosition::new(x, y));
        }
    }

    /// Shows the interface size again for the display the window stands on now: the sizes on
    /// offer follow that display, and a window sized before anybody knew it is held to it.
    pub(super) fn fit_display(&self) {
        let kept = self.global::<Size<'_>>().get_kept();
        self.show_interface_size(usize::try_from(kept).unwrap_or(0));
    }

    /// The display the window is on, in the window's own pixels: what the window system says
    /// now, else what it said last, and `None` while it has said nothing.
    fn display_size(&self) -> Option<Display> {
        let window = self.window();
        let scale = window.scale_factor();
        let told = window
            .with_winit_window(|shown| {
                shown.current_monitor().map(|monitor| {
                    let (x, y, width, height) = monitor_area(&monitor);
                    Display {
                        at: LogicalPosition::new(x as f32 / scale, y as f32 / scale),
                        size: PhysicalSize::new(width, height).to_logical(scale),
                    }
                })
            })
            .flatten();
        if let Some(display) = told {
            self.set_display_x(display.at.x.floor());
            self.set_display_y(display.at.y.floor());
            self.set_display_width(display.size.width.floor());
            self.set_display_height(display.size.height.floor());
        }
        let (width, height) = (self.get_display_width(), self.get_display_height());
        (width > 0.0 && height > 0.0).then(|| Display {
            at: LogicalPosition::new(self.get_display_x(), self.get_display_y()),
            size: LogicalSize::new(width, height),
        })
    }
}

/// A display's corner and size, in the window's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Display {
    at: LogicalPosition,
    size: LogicalSize,
}

/// The corner and size of the monitor `monitor` the window may fill, in physical pixels: on
/// Windows the work area, the screen without the taskbar; the whole monitor on every other
/// system.
fn monitor_area(monitor: &slint::winit_030::winit::monitor::MonitorHandle) -> (i32, i32, u32, u32) {
    let (at, size) = (monitor.position(), monitor.size());
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows as _;
        if let Some((x, y, width, height)) = crate::windows::work_area(monitor.hmonitor()) {
            return (x, y, width, height);
        }
    }
    (at.x, at.y, size.width, size.height)
}

/// What SixStar knows of the window's content size: the person's own size at interface size 1,
/// the size the window has as SixStar last knew it, and the size SixStar asked it for that the
/// window has not been seen at yet (zero while none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Known {
    base: LogicalSize,
    shown: LogicalSize,
    asked: LogicalSize,
}

/// What the window's content size is: SixStar's own, or the person's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    Ours,
    Person,
}

impl Known {
    /// Takes the window's content size `now` at interface size `sized_at`. A size SixStar asked
    /// for, a smaller one the display held it to, or one within what it gave the window while
    /// `unbounded`, is SixStar's; any other size is the person's, and sets the base size.
    fn took(&mut self, now: LogicalSize, sized_at: f32, unbounded: bool) -> Whose {
        if !absent(self.shown) && same(now, self.shown) {
            return Whose::Ours;
        }
        if !absent(self.asked) && within(now, self.asked)
            || unbounded && !absent(self.shown) && within(now, self.shown)
        {
            self.shown = now;
            self.asked = LogicalSize::default();
            return Whose::Ours;
        }
        self.base = LogicalSize::new(now.width / sized_at, now.height / sized_at);
        self.shown = now;
        self.asked = LogicalSize::default();
        Whose::Person
    }

    /// Records the window's content size right after SixStar asked for `sized`: a window that
    /// already has it, as Wayland gives it at once, has settled; one that still keeps its old
    /// size waits for the desktop's answer.
    fn asked_for(&mut self, sized: LogicalSize, after: LogicalSize) {
        if same(after, sized) {
            self.shown = sized;
            self.asked = LogicalSize::default();
        } else {
            self.asked = sized;
        }
    }
}

/// Writes `known` into the window's [`Size`] global.
fn remember(size: &Size<'_>, known: Known) {
    size.set_base_width(known.base.width);
    size.set_base_height(known.base.height);
    size.set_shown_width(known.shown.width);
    size.set_shown_height(known.shown.height);
    size.set_asked_width(known.asked.width);
    size.set_asked_height(known.asked.height);
}

/// Lists the interface sizes on offer and chooses `drawn` among them.
fn show_sizes(
    settings: &SettingsView<'_>,
    sizes: &ModelRc<SharedString>,
    offered: usize,
    drawn: usize,
) {
    replace(
        sizes,
        INTERFACE_SIZES
            .iter()
            .take(offered)
            .map(|percent| slint::format!("{percent}%"))
            .collect(),
        |model| settings.set_interface_sizes(model),
    );
    settings.set_interface_size(i32::try_from(drawn).unwrap_or(0));
}

/// Whether `one` and `other` name the same size to the subpixel.
fn same(one: LogicalSize, other: LogicalSize) -> bool {
    (one.width - other.width).abs() <= 0.5 && (one.height - other.height).abs() <= 0.5
}

/// Whether `now` is no larger than `asked` in either direction: the window has the size asked
/// for, or the display held it smaller.
fn within(now: LogicalSize, asked: LogicalSize) -> bool {
    now.width <= asked.width + 0.5 && now.height <= asked.height + 0.5
}

/// Whether a size is unset: a window always has a positive content size.
fn absent(size: LogicalSize) -> bool {
    size.width <= 0.0 || size.height <= 0.0
}

/// The frame around a window: its outer size less its content's, both read before the window is
/// asked for another size.
fn frame_between(outer: LogicalSize, content: LogicalSize) -> LogicalSize {
    LogicalSize::new(
        (outer.width - content.width).max(0.0),
        (outer.height - content.height).max(0.0),
    )
}

/// How many of [`INTERFACE_SIZES`], from the smallest up, draw their smallest window with its
/// frame on a display of this size: all of them while nobody knows the display, and never none.
fn sizes_that_fit(smallest: LogicalSize, display: Option<Display>, frame: LogicalSize) -> usize {
    let Some(display) = display else {
        return INTERFACE_SIZES.len();
    };
    INTERFACE_SIZES
        .iter()
        .take_while(|&&percent| {
            let factor = f32::from(percent) / 100.0;
            smallest.width.mul_add(factor, frame.width) <= display.size.width
                && smallest.height.mul_add(factor, frame.height) <= display.size.height
        })
        .count()
        .max(1)
}

/// `wanted`, with its frame no larger than the display where somebody knows it and no smaller
/// than `least`, which wins where both cannot hold.
fn bounded(
    wanted: LogicalSize,
    display: Option<Display>,
    frame: LogicalSize,
    least: LogicalSize,
) -> LogicalSize {
    let inner = display.map_or(wanted, |display| {
        LogicalSize::new(
            wanted.width.min(display.size.width - frame.width),
            wanted.height.min(display.size.height - frame.height),
        )
    });
    LogicalSize::new(inner.width.max(least.width), inner.height.max(least.height))
}

/// Where the window stands so its content `sized` with `frame` around it stays whole on `display`,
/// and never left of or above the display's corner.
fn kept_at(
    place: LogicalPosition,
    sized: LogicalSize,
    frame: LogicalSize,
    display: Display,
) -> LogicalPosition {
    let outer = LogicalSize::new(sized.width + frame.width, sized.height + frame.height);
    LogicalPosition::new(
        place
            .x
            .min(display.at.x + display.size.width - outer.width)
            .max(display.at.x),
        place
            .y
            .min(display.at.y + display.size.height - outer.height)
            .max(display.at.y),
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
    let mut paths: Vec<PathView> = matches.iter().map(|found| path_view(&found.path)).collect();
    tell_apart(&mut paths);
    let matches: Vec<MatchView> = paths.into_iter().map(|path| MatchView { path }).collect();
    let same = shown.row_count() == matches.len()
        && shown.iter().zip(&matches).all(|(row, found)| row == *found);
    let model = if same {
        shown.clone()
    } else {
        ModelRc::new(VecModel::from(matches))
    };
    SlotView {
        hint: match which {
            _ if typing || !path.whole.is_empty() => SharedString::new(),
            Which::Folder => "The folder with game files (~208GB).".into(),
            Which::Exe => "The game executable (game_scarlett_master.exe).".into(),
        },
        path,
        note: slot_note(slot, which).into(),
        state: match slot {
            Slot::Empty | Slot::Typing { .. } | Slot::Several { .. } => SlotState::Quiet,
            Slot::Filled {
                origin: Origin::Chosen,
                ..
            }
            | Slot::Told { .. } => SlotState::Good,
            Slot::Filled { .. } => SlotState::Found,
            Slot::Searching { .. } => SlotState::Searching,
            Slot::NotFound | Slot::Refused { .. } => SlotState::Problem,
        },
        is_problem: matches!(slot.beneath(), Slot::NotFound | Slot::Refused { .. }),
        typing,
        typed_from,
        matches: model,
    }
}

fn slot_note(slot: &Slot, which: Which) -> String {
    match (slot, which) {
        (Slot::NotFound, Which::Folder) => "No game folder found.".to_owned(),
        (Slot::NotFound, Which::Exe) => "No game exe found.".to_owned(),
        // The hint, the check and the spinner in the field say these.
        (Slot::Empty | Slot::Filled { .. } | Slot::Searching { .. }, _) => String::new(),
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
        told_by: SharedString::new(),
        whole: whole.into(),
    }
}

/// The names of a path from the last one back, each with where it begins, the separator before it
/// included.
fn names_from_the_end(path: &str) -> Vec<(usize, &str)> {
    let mut names = Vec::new();
    let mut rest = path.trim_end_matches(std::path::is_separator);
    while !rest.is_empty() {
        let at = rest.rfind(std::path::is_separator).unwrap_or(0);
        let (before, name) = rest.split_at(at);
        names.push((at, name.trim_start_matches(std::path::is_separator)));
        rest = before.trim_end_matches(std::path::is_separator);
    }
    names
}

fn name_at<'a>(names: &[(usize, &'a str)], depth: usize) -> Option<&'a str> {
    names.get(depth).map(|&(_, name)| name)
}

/// In a list whose paths share their last name, the short form of each keeps the folder nearest to
/// that name that no other one has there, else the nearest that is not the same in all of them.
fn tell_apart(paths: &mut [PathView]) {
    let wholes: Vec<String> = paths.iter().map(|path| path.whole.to_string()).collect();
    let names: Vec<Vec<(usize, &str)>> = wholes
        .iter()
        .map(|whole| names_from_the_end(whole))
        .collect();
    for (index, ((path, whole), own)) in paths.iter_mut().zip(&wholes).zip(&names).enumerate() {
        let last = name_at(own, 0);
        let alike: Vec<&[(usize, &str)]> = names
            .iter()
            .enumerate()
            .filter(|&(other, names)| other != index && name_at(names, 0) == last)
            .map(|(_, names)| names.as_slice())
            .collect();
        // The nearest folder that at least `least` of the others have not in its place.
        let nearest = |least: usize| {
            own.iter().enumerate().skip(1).find(|&(depth, &(_, name))| {
                let without = alike
                    .iter()
                    .filter(|other| name_at(other, depth) != Some(name));
                without.count() >= least
            })
        };
        let differs = nearest(alike.len().max(1)).or_else(|| nearest(1));
        let (Some(last), Some((depth, &(at, told_by)))) = (last, differs) else {
            continue;
        };
        let (folder, name) = whole.split_at(at);
        let dots = '\u{2026}';
        let separator = std::path::MAIN_SEPARATOR;
        let skipped = last.chars().count().saturating_sub(NAME_END);
        let last = if skipped > NAME_END {
            format!("{dots}{}", last.chars().skip(skipped).collect::<String>())
        } else {
            last.to_owned()
        };
        path.folder = folder.into();
        path.name = name.into();
        path.told_by = format!("{dots}{separator}{told_by}").into();
        path.name_end = if depth > 1 {
            format!("{separator}{dots}{separator}{last}").into()
        } else {
            format!("{separator}{last}").into()
        };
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
    if tenth == 0 {
        slint::format!("{whole} of 6")
    } else {
        slint::format!("{whole}.{tenth} of 6")
    }
}

/// What Play's bar and the line of its work show.
#[derive(Default)]
struct Bar {
    text: &'static str,
    /// How full the bar is, from 0 to 1; `None` for a bar that is a button alone.
    share: Option<f32>,
    /// How full the bar is in percent; empty where no percentage stands in it.
    percent: String,
    /// The bar shows work whose end nobody knows: it moves, and says no percentage.
    moves: bool,
    /// Something is under way beside the button: its spinner and what a screen reader hears.
    busy: &'static str,
    /// The part the work is at, how far it is there, and how long it takes until the game shows.
    part: String,
    amount: String,
    left: String,
}

/// The move-in's card, list, copy and result.
fn show_move_in(view: &MoveInView<'_>, move_in: &MoveIn) {
    let card = move_in.offer.as_ref();
    view.set_card_shown(card.is_some());
    view.set_card_line(pages::text(card.map(|card| card.line.as_str())));
    view.set_card_summary(pages::text(card.map(|card| card.summary.as_str())));
    view.set_card_pick(pages::text(card.map(|card| card.pick.as_str())));
    view.set_card_bring(card.is_some_and(|card| card.pick.is_empty()));
    view.set_copying(move_in.copying.is_some());
    if let Some(copying) = &move_in.copying {
        let share = if copying.total == 0 {
            0.0
        } else {
            f32::from(words::share_percent(copying.done, copying.total)) / 100.0
        };
        view.set_copy_word(pages::text(Some(&copying.word)));
        view.set_copy_share(share);
        view.set_copy_percent(slint::format!(
            "{}%",
            words::share_percent(copying.done, copying.total)
        ));
    }
    let result = move_in.result.as_ref();
    view.set_result_shown(result.is_some());
    view.set_result_line(pages::text(result.map(|result| result.line.as_str())));
    let notes = result.map(|result| {
        result
            .notes
            .iter()
            .map(|note| pages::text(Some(note)))
            .collect()
    });
    replace(
        &view.get_result_notes(),
        notes.unwrap_or_default(),
        |model| {
            view.set_result_notes(model);
        },
    );
    let missed = result.map(|result| {
        result
            .missed
            .iter()
            .map(|missed| pages::text(Some(missed)))
            .collect()
    });
    replace(
        &view.get_result_missed(),
        missed.unwrap_or_default(),
        |model| view.set_result_missed(model),
    );
    view.set_clean_up(result.is_some_and(|result| result.clean_up));
    let list = move_in.list.as_ref();
    view.set_open(list.is_some());
    view.set_list_problem(pages::text(list.map(|list| list.problem.as_str())));
    view.set_list_source(pages::text(list.map(|list| list.source.as_str())));
    view.set_list_note(pages::text(list.map(|list| list.note.as_str())));
    view.set_list_warning(pages::text(list.map(|list| list.warning.as_str())));
    view.set_can_bring(
        list.is_some_and(|list| list.ready && list.rows.iter().any(|row| row.checked && !row.gray)),
    );
    let rows = list.map(|list| list.rows.iter().map(row_view).collect());
    replace(&view.get_rows(), rows.unwrap_or_default(), |model| {
        view.set_rows(model);
    });
}

fn row_view(row: &MoveInRow) -> MoveInRowView {
    MoveInRowView {
        heading: pages::text(Some(&row.heading)),
        name: pages::text(Some(&row.name)),
        source: pages::text(Some(&row.source)),
        line: pages::text(Some(&row.line)),
        off: row.off,
        toggle: row.toggle,
        checked: row.checked,
        gray: row.gray,
    }
}

/// Puts the bar of `stage` into the window: its word, how full it is, how long the game runs, and
/// the line of the work under way.
fn show_bar(view: &MainView<'_>, stage: &Stage, shaders_share: Option<u16>) {
    let bar = bar(stage, shaders_share);
    view.set_play_text(bar.text.into());
    view.set_bar_share(bar.share.unwrap_or(-1.0));
    view.set_bar_moves(bar.moves);
    view.set_bar_percent(bar.percent.into());
    view.set_bar_busy(bar.busy.into());
    view.set_work_part(printable(&bar.part).into());
    view.set_work_amount(bar.amount.into());
    view.set_work_left(bar.left.into());
    // Whole seconds since 1970, which the markup hands back to count from.
    let since = match stage {
        Stage::Running(Running {
            phase: Phase::Playing,
            since: Some(since),
            ..
        }) => since
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or_default(|since| slint::format!("{}", since.as_secs())),
        _ => SharedString::new(),
    };
    view.set_running_since(since);
}

fn bar(stage: &Stage, shaders_share: Option<u16>) -> Bar {
    match stage {
        Stage::Ready
        | Stage::Advised(_)
        | Stage::Blocked(_)
        | Stage::Failed(_)
        | Stage::Stopped
        | Stage::Closed
        | Stage::Crashed(_) => Bar {
            text: "Play",
            ..Bar::default()
        },
        Stage::Checking => Bar {
            text: "Play",
            busy: "Checking your system",
            ..Bar::default()
        },
        Stage::CheckingSaves => Bar {
            text: "Play",
            busy: "Checking your saves",
            ..Bar::default()
        },
        // Nobody knows yet what there is to do.
        Stage::Getting(getting) if getting.steps.is_empty() => Bar {
            text: "Getting ready",
            moves: true,
            ..Bar::default()
        },
        Stage::Getting(getting) => {
            let (part, amount) = step_at_work(&getting.steps).map_or_else(Default::default, work);
            Bar {
                text: "Getting ready",
                share: Some(f32::from(getting.share) / f32::from(Getting::ALL_DONE)),
                percent: format!(
                    "{}%",
                    words::share_percent(getting.share.into(), Getting::ALL_DONE.into())
                ),
                part,
                amount,
                left: getting.left.clone().unwrap_or_default(),
                ..Bar::default()
            }
        }
        Stage::Running(running) => match running.phase {
            Phase::Shaders {
                left,
                all: Some(all),
            } => {
                let done = all.saturating_sub(left);
                let (share, percent) = match shaders_share {
                    Some(held) => (
                        f32::from(held) / f32::from(Getting::ALL_DONE),
                        words::share_percent(u64::from(held), Getting::ALL_DONE.into()),
                    ),
                    None => (share(done, all), words::share_percent(done, all)),
                };
                Bar {
                    text: "Compiling shaders",
                    share: Some(share),
                    percent: format!("{percent}%"),
                    amount: format!("{} of {} shaders", words::count(done), words::count(all)),
                    ..Bar::default()
                }
            }
            Phase::Shaders { left, all: None } => Bar {
                text: "Compiling shaders",
                moves: true,
                amount: format!("{} shaders left", words::count(left)),
                ..Bar::default()
            },
            Phase::Starting => Bar {
                text: "Starting",
                share: Some(0.0),
                busy: "Starting the game",
                ..Bar::default()
            },
            Phase::Playing => Bar {
                text: "Stop",
                ..Bar::default()
            },
            Phase::Stopping => Bar {
                text: "Stopping",
                busy: "Stopping the game",
                ..Bar::default()
            },
        },
    }
}

/// Before the first Play, with both paths good: what the click starts, the bytes still to download
/// by the signed list and the shaders after them. It is gone once a game has started.
fn first_start(screen: &Screen, paths_good: bool) -> Option<String> {
    let ready = matches!(
        screen.stage,
        Stage::Ready | Stage::Advised(_) | Stage::Failed(_)
    );
    (paths_good && ready && screen.play_time.is_none() && screen.ready.total > 0)
        .then(|| words::first_start(screen.ready.total.saturating_sub(screen.ready.have)))
}

/// The step under way: its name, and how far it is.
fn work(step: &Step) -> (String, String) {
    let amount = match step.progress {
        Progress::Active { total: 0, .. } | Progress::Waiting | Progress::Done => String::new(),
        Progress::Active { done, total } => words::amount_of(done, total),
        Progress::Reconnecting { .. } => "Connection lost. Retrying.".to_owned(),
        Progress::Checking => "Checking".to_owned(),
        Progress::Unpacking => "Unpacking".to_owned(),
        Progress::Preparing => "Setting up".to_owned(),
    };
    (step.name.clone(), amount)
}

/// What stands under Play's bar, a sentence a line; nothing while everything is as it should be.
/// What stops the game comes before the file still to choose: choosing it would not let the game
/// start.
fn status(stage: &Stage, missing: Option<&str>) -> Vec<String> {
    match (stage, missing) {
        (Stage::Running(running), _) => running.lines.iter().map(|line| printable(line)).collect(),
        // While the game is got ready, the line of the work says it all; while something is
        // checked, the bar turns a spinner.
        (Stage::Getting(_), _)
        | (
            Stage::Ready
            | Stage::Checking
            | Stage::CheckingSaves
            | Stage::Stopped
            | Stage::Closed
            | Stage::Crashed(_),
            None,
        ) => Vec::new(),
        (Stage::Blocked(sentence) | Stage::Failed(sentence), _)
        | (Stage::Advised(sentence), None) => vec![sentence.clone()],
        (
            Stage::Ready
            | Stage::Advised(_)
            | Stage::Checking
            | Stage::CheckingSaves
            | Stage::Stopped
            | Stage::Closed
            | Stage::Crashed(_),
            Some(missing),
        ) => vec![missing.to_owned()],
    }
}

/// Play's three figures: all play time, and the newest run's average frames and video memory.
fn show_figures(view: &MainView<'_>, screen: &Screen) {
    let play = screen.play_time.as_ref();
    view.set_play_time(play.map_or_else(SharedString::new, |play| {
        watch::play_time(play.total).into()
    }));
    view.set_play_time_tip(play.map_or_else(SharedString::new, |play| {
        words::last_played(play.last, SystemTime::now()).into()
    }));
    let last = screen.last_game.as_ref();
    view.set_last_frames(last.map_or_else(SharedString::new, |last| {
        slint::format!("{} FPS", last.average)
    }));
    view.set_last_frames_tip(last.map_or_else(SharedString::new, |last| {
        words::last_frames(last.lowest).into()
    }));
    view.set_last_memory(pages::text(
        last.and_then(|last| last.video_memory.as_deref()),
    ));
    view.set_last_memory_tip(words::LAST_MEMORY.into());
}

/// Whether SixStar, larp, Proton or the build Play starts has a newer version to take.
fn has_update(screen: &Screen) -> bool {
    let updates = &screen.more.updates;
    let builds = &screen.builds;
    let played = builds.cards.get(builds.chosen);
    updates.new_launcher.is_some()
        || !updates.offers.is_empty()
        || played.is_some_and(|build| build.installed && build.offer.is_some())
}

/// The tile of one switch; `None` for what the window offers no switch for. Without the sandbox the
/// game uses it whatever the switch says: the tile shows it on, and cannot be pressed.
fn switch_view(access: Access, screen: &Screen) -> Option<SwitchView> {
    let on = screen.allowed.contains(&access);
    let sandbox_off = screen.more.advanced.sandbox_off;
    let given = screen.given.as_ref();
    let (view, name) = match access {
        // The game gets no network in this version.
        Access::Network => return None,
        Access::Sound => (AccessView::Sound, "Sound"),
        Access::Controller => (AccessView::Controller, "Controller"),
        Access::Microphone => (AccessView::Microphone, "Microphone"),
    };
    let on_now = on || sandbox_off;
    Some(SwitchView {
        access: view,
        name: name.into(),
        tip: words::access_tip(access, on, sandbox_off, given).into(),
        on: on_now,
        fixed: sandbox_off,
        next_start: given.is_some_and(|given| given.uses(access) != on_now),
    })
}

fn step_view(step: &Step) -> StepView {
    StepView {
        name: printable(&step.name).into(),
        state: match step.progress {
            Progress::Waiting => StepState::Waiting,
            Progress::Active { .. }
            | Progress::Reconnecting { .. }
            | Progress::Checking
            | Progress::Unpacking
            | Progress::Preparing => StepState::Active,
            Progress::Done => StepState::Done,
        },
    }
}

/// The step that is under way, or between two of them the one that comes next.
fn step_at_work(steps: &[Step]) -> Option<&Step> {
    let under_way = |step: &&Step| match step.progress {
        Progress::Active { .. }
        | Progress::Reconnecting { .. }
        | Progress::Checking
        | Progress::Unpacking
        | Progress::Preparing => true,
        Progress::Waiting | Progress::Done => false,
    };
    let to_come = |step: &&Step| step.progress == Progress::Waiting;
    steps
        .iter()
        .find(under_way)
        .or_else(|| steps.iter().find(to_come))
}

fn share(done: u64, total: u64) -> f32 {
    let thousandths = (u128::from(done.min(total)) * 1000)
        .checked_div(total.into())
        .unwrap_or(0);
    u16::try_from(thousandths).map_or(1.0, f32::from) / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: f32, height: f32) -> LogicalSize {
        LogicalSize::new(width, height)
    }

    fn at(x: f32, y: f32) -> LogicalPosition {
        LogicalPosition::new(x, y)
    }

    fn display(width: f32, height: f32) -> Display {
        Display {
            at: at(0.0, 0.0),
            size: size(width, height),
        }
    }

    /// The readers' numbers: on a 1920 by 1080 display, a 1000 by 680 window with a 32 px title
    /// bar stands at (460, 96). The frame is read before the window is asked to grow; 150% puts
    /// the whole 1500 by 1052 frame on the display, 125% fits where it stands, and 100% keeps
    /// the corner the clamp gave it.
    #[test]
    fn a_window_grows_and_shrinks_with_the_frame_before_the_ask() {
        let screen = display(1920.0, 1080.0);
        let frame = frame_between(size(1000.0, 712.0), size(1000.0, 680.0));
        assert_eq!(frame, size(0.0, 32.0));
        let smallest = size(760.0, 560.0);
        let place = at(460.0, 96.0);
        let now = size(1000.0, 680.0);
        // 150%: 1500 by 1020 content, 1500 by 1052 with the title bar.
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 6);
        let sized = bounded(
            size(1500.0, 1020.0),
            Some(screen),
            frame,
            size(1140.0, 840.0),
        );
        assert_eq!(sized, size(1500.0, 1020.0));
        assert_eq!(kept_at(place, sized, frame, screen), at(420.0, 28.0));
        // 125%: 1250 by 850 content, 1250 by 882 with the title bar, whole where it stands, also
        // once the clamp moved it.
        let sized = bounded(size(1250.0, 850.0), Some(screen), frame, size(950.0, 700.0));
        assert_eq!(sized, size(1250.0, 850.0));
        assert_eq!(kept_at(place, sized, frame, screen), place);
        assert_eq!(
            kept_at(at(420.0, 28.0), sized, frame, screen),
            at(420.0, 28.0)
        );
        // Back at 100% the window keeps the 420, 28 corner; the clamp never pushes it out again.
        let sized = bounded(now, Some(screen), frame, smallest);
        assert_eq!(sized, now);
        assert_eq!(
            kept_at(at(420.0, 28.0), sized, frame, screen),
            at(420.0, 28.0)
        );
    }

    /// The frame counts in the sizes that fit and in the size chosen: on a 1366 by 768 display
    /// at 125% the window is 1250 by 736 content and its 1250 by 768 frame is whole there; the
    /// 150% smallest window, 872 high with its title bar, does not fit.
    #[test]
    fn the_frame_counts_in_the_sizes_that_fit_and_the_size_chosen() {
        let screen = display(1366.0, 768.0);
        let frame = size(0.0, 32.0);
        let smallest = size(760.0, 560.0);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 5);
        let sized = bounded(size(1250.0, 850.0), Some(screen), frame, size(950.0, 700.0));
        assert_eq!(sized, size(1250.0, 736.0));
        let outer = size(sized.width + frame.width, sized.height + frame.height);
        assert_eq!(outer, size(1250.0, 768.0));
        assert_eq!(kept_at(at(0.0, 0.0), sized, frame, screen), at(0.0, 0.0));
        // A display 860 high has room for the 150% smallest window without the frame (840) and
        // not with it (872).
        let tall = display(1140.0, 860.0);
        assert_eq!(sizes_that_fit(smallest, Some(tall), frame), 5);
        assert_eq!(sizes_that_fit(smallest, Some(tall), size(0.0, 0.0)), 6);
    }

    /// Start at 150% with the window maximized: the display holds its 1500 by 1020 content to
    /// 941 high (1500 by 973 with the title bar). Unmaximized it is still SixStar's size, so the
    /// 100% window is still 1000 by 680.
    #[test]
    fn a_size_given_after_a_maximize_is_still_sixstars() {
        let mut known = Known {
            base: size(1000.0, 680.0),
            shown: size(1000.0, 680.0),
            asked: LogicalSize::default(),
        };
        known.asked_for(size(1500.0, 1020.0), size(1000.0, 680.0));
        assert_eq!(known.asked, size(1500.0, 1020.0));
        // The old size seen before the desktop's answer is not a person's resize.
        assert_eq!(known.took(size(1000.0, 680.0), 1.5, false), Whose::Ours);
        assert_eq!(known.asked, size(1500.0, 1020.0));
        // Maximized, the window is 1920 by 941, which show_interface_size does not read.
        // Unmaximized it comes back held to the display: 1500 by 941 content.
        assert_eq!(known.took(size(1500.0, 941.0), 1.5, false), Whose::Ours);
        assert_eq!(known.base, size(1000.0, 680.0));
        assert_eq!(known.shown, size(1500.0, 941.0));
        assert_eq!(known.asked, LogicalSize::default());
        // Choosing 100% from there: the 1500 by 941 window is still SixStar's size.
        assert_eq!(known.took(size(1500.0, 941.0), 1.5, false), Whose::Ours);
        let sized = bounded(
            known.base,
            Some(display(1920.0, 1080.0)),
            size(0.0, 32.0),
            size(760.0, 560.0),
        );
        assert_eq!(sized, size(1000.0, 680.0));
    }

    /// An answer the display holds smaller in both directions is still the answer to what
    /// SixStar asked for.
    #[test]
    fn a_smaller_answer_held_by_the_display_is_sixstars() {
        let mut known = Known {
            base: size(1000.0, 680.0),
            shown: size(1000.0, 680.0),
            asked: LogicalSize::default(),
        };
        known.asked_for(size(1500.0, 1020.0), size(1000.0, 680.0));
        assert_eq!(known.took(size(1200.0, 941.0), 1.5, false), Whose::Ours);
        assert_eq!(known.base, size(1000.0, 680.0));
        assert_eq!(known.shown, size(1200.0, 941.0));
    }

    /// On Wayland the window has the asked size at once and no answer event comes. A later drag
    /// is the person's: 1200 by 900 at 150% leaves an 800 by 600 window at 100%.
    #[test]
    fn a_size_wayland_takes_at_once_stays_sixstars_until_a_person_resizes() {
        let mut known = Known {
            base: size(1000.0, 680.0),
            shown: size(1000.0, 680.0),
            asked: LogicalSize::default(),
        };
        known.asked_for(size(1500.0, 1020.0), size(1500.0, 1020.0));
        assert_eq!(known.shown, size(1500.0, 1020.0));
        assert_eq!(known.asked, LogicalSize::default());
        // The person drags the window to 1200 by 900 while at 150%.
        assert_eq!(known.took(size(1200.0, 900.0), 1.5, false), Whose::Person);
        assert_eq!(known.base, size(800.0, 600.0));
        // Choosing 100%: the window still has the person's 1200 by 900.
        assert_eq!(known.took(size(1200.0, 900.0), 1.5, false), Whose::Ours);
        let sized = bounded(
            known.base,
            Some(display(1920.0, 1080.0)),
            size(0.0, 32.0),
            size(760.0, 560.0),
        );
        assert_eq!(sized, size(800.0, 600.0));
    }

    /// The work area a Windows run measured, in physical pixels, in the window's own pixels.
    fn work_area(scale: f32, width: u32, height: u32) -> Display {
        Display {
            at: at(0.0, 0.0),
            size: size(width as f32 / scale, height as f32 / scale),
        }
    }

    /// A frame a Windows run measured, in physical pixels, in the window's own pixels.
    fn measured_frame(scale: f32, width: f32, height: f32) -> LogicalSize {
        size(width / scale, height / scale)
    }

    fn physical(one: LogicalSize, scale: f32) -> (i32, i32) {
        (
            (one.width * scale).round() as i32,
            (one.height * scale).round() as i32,
        )
    }

    fn physical_at(one: LogicalPosition, scale: f32) -> (i32, i32) {
        (
            (one.x * scale).round() as i32,
            (one.y * scale).round() as i32,
        )
    }

    fn outer_of(sized: LogicalSize, frame: LogicalSize) -> LogicalSize {
        size(sized.width + frame.width, sized.height + frame.height)
    }

    /// The rows a Windows run on a 1920 by 1080 screen measured at 100, 125, 150 and 175 %,
    /// with the taskbar shown and hidden: the display is the monitor's work area, the frame
    /// counts in the size chosen and in the place kept, a size that does not fit gets smaller
    /// against the work area, and a place the system's cascade put too low or too far right
    /// moves in.
    #[test]
    fn the_work_area_holds_the_window_at_every_windows_scale() {
        let smallest = size(760.0, 560.0);
        let base = size(1000.0, 680.0);
        // 100 %: the taskbar takes 48 px, all six interface sizes fit, and the cascade's 52, 52
        // stands whole.
        let screen = work_area(1.0, 1920, 1032);
        let frame = measured_frame(1.0, 16.0, 39.0);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 6);
        let sized = bounded(base, Some(screen), frame, smallest);
        assert_eq!(sized, base);
        assert_eq!(physical(outer_of(sized, frame), 1.0), (1016, 719));
        let placed = kept_at(at(52.0, 52.0), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.0), (52, 52));
        // The same window too far right moves back in.
        let placed = kept_at(at(1200.0, 52.0), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.0), (904, 52));

        // 125 %: 1920 by 1020 holds the 1268 by 897 window, and the cascade's 128, 128 leaves
        // 5 px below the taskbar, so it moves up to 123.
        let screen = work_area(1.25, 1920, 1020);
        let frame = measured_frame(1.25, 18.0, 47.0);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 5);
        let sized = bounded(base, Some(screen), frame, smallest);
        assert_eq!(sized, base);
        assert_eq!(physical(outer_of(sized, frame), 1.25), (1268, 897));
        let placed = kept_at(at(128.0 / 1.25, 128.0 / 1.25), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.25), (128, 123));

        // 150 %, taskbar shown: 1920 by 1008 holds 75, 90, 100 and 110 %, not 125 %. The 100 %
        // window is 1522 by 1008, not 1522 by 1076, and the cascade's 152, 152 moves to the top.
        let screen = work_area(1.5, 1920, 1008);
        let frame = measured_frame(1.5, 22.0, 56.0);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 4);
        let sized = bounded(base, Some(screen), frame, smallest);
        assert_eq!(physical(outer_of(sized, frame), 1.5), (1522, 1008));
        let placed = kept_at(at(152.0 / 1.5, 152.0 / 1.5), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.5), (152, 0));
        // Kept at 75 %: 750 by 510 content stays 1147 by 821, and the cascade's 190, 190 moves
        // to 187 so its bottom stands on the taskbar's line (1008), not 41 px behind it.
        let sized = bounded(size(750.0, 510.0), Some(screen), frame, size(570.0, 420.0));
        assert_eq!(physical(outer_of(sized, frame), 1.5), (1147, 821));
        let placed = kept_at(at(190.0 / 1.5, 190.0 / 1.5), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.5), (190, 187));
        // Kept at 125 % (index 4) is drawn at 110 %, the largest offered: 1100 by 748 content is
        // held to 1100 by 634.667, an outer 1672 by 1008.
        let sized = bounded(size(1100.0, 748.0), Some(screen), frame, size(836.0, 616.0));
        assert_eq!(physical(outer_of(sized, frame), 1.5), (1672, 1008));

        // 175 %, taskbar shown: 1920 by 996 offers 75 and 90 % only (the 100 % smallest window is
        // 1044 px high with its frame), so a kept 100 % is drawn at 90 %: 900 by 612 content,
        // held to 900 by 532.571, an outer 1599 by 996.
        let screen = work_area(1.75, 1920, 996);
        let frame = measured_frame(1.75, 24.0, 64.0);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 2);
        let sized = bounded(size(900.0, 612.0), Some(screen), frame, size(684.0, 504.0));
        assert_eq!(physical(outer_of(sized, frame), 1.75), (1599, 996));
        let placed = kept_at(at(88.0 / 1.75, 88.0 / 1.75), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.75), (88, 0));

        // 175 %, taskbar hidden: 1920 by 1080 offers 75, 90 and 100 %; the 100 % content is held
        // to 580.571 high, an outer 1774 by 1080, whole with the cascade's 88, 88 moved up.
        let screen = work_area(1.75, 1920, 1080);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 3);
        let sized = bounded(base, Some(screen), frame, smallest);
        assert_eq!(physical(outer_of(sized, frame), 1.75), (1774, 1080));
        let placed = kept_at(at(88.0 / 1.75, 88.0 / 1.75), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.75), (88, 0));

        // 150 %, taskbar hidden: 1920 by 1080 holds the 1522 by 1076 window; the cascade's 228,
        // 228 moves to y = 4, not 148 px below the screen.
        let screen = work_area(1.5, 1920, 1080);
        let frame = measured_frame(1.5, 22.0, 56.0);
        assert_eq!(sizes_that_fit(smallest, Some(screen), frame), 4);
        let sized = bounded(base, Some(screen), frame, smallest);
        assert_eq!(physical(outer_of(sized, frame), 1.5), (1522, 1076));
        let placed = kept_at(at(228.0 / 1.5, 228.0 / 1.5), sized, frame, screen);
        assert_eq!(physical_at(placed, 1.5), (228, 4));
    }
}
