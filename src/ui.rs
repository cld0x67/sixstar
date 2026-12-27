//! The window. Its markup lives in `ui/*.slint`.

mod about;
#[cfg(not(target_os = "linux"))]
mod chooser;
mod history;
mod launcher;
mod loom;
mod pages;
#[cfg(target_os = "linux")]
mod portal;
mod saves;
mod screen;
mod sources;
mod steam;
mod storage;
mod updates;
mod view;
mod words;

use std::cell::{Cell, RefCell};
use std::env;
use std::io;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::Duration;

use slint::winit_030::winit::event::WindowEvent;
#[cfg(target_os = "macos")]
use slint::winit_030::winit::keyboard::ModifiersState;
#[cfg(any(target_os = "macos", test))]
use slint::winit_030::winit::keyboard::{Key, KeyCode, PhysicalKey};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PlatformError, Timer};

pub use crate::markup::AppWindow;
#[cfg(not(target_os = "linux"))]
pub use chooser::{Chooser, Portal, PortalError};
#[cfg(windows)]
pub use launcher::RaiseShaderHeap;
pub use launcher::{AskSite, InstallBuild, LookUp, OpenBrowser};
#[cfg(any(target_os = "linux", windows))]
pub use launcher::{Check, Prepare, StartGame};
pub use launcher::{Launcher, Log, Parts};
#[cfg(target_os = "linux")]
pub use launcher::{ResetWindowsFolder, Trial, Winecfg};
#[cfg(target_os = "linux")]
pub use portal::{Portal, PortalError};
pub use saves::{
    BackupRow, PathTyping, SaveAction, SaveQuestion, SaveState, SavesPage, SetCard, SetTarget,
};
pub use screen::{
    Access, AdvancedSettings, BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds,
    ChangedOption, ChangesQuestion, Choice, CopiedReport, CrashNews, Elevate, Event, ExtraFolder,
    Faults, FolderBox, FolderSettings, Game, Getting, Given, GraphicsControl, GraphicsForm,
    GraphicsKind, GraphicsNotice, GraphicsRow, GraphicsSettings, Group, INTERFACE_SIZES, LastGame,
    LauncherAction, LogLines, LogText, Logs, Match, ModAction, ModCard, ModTyping, ModWarning,
    Mods, More, NewLauncher, Offer, Offered, Origin, Page, Phase, Picture, Platform, PlayTime,
    Progress, ProtonBuild, ProtonSettings, ProtonSwitch, Readiness, Reason, Recommended,
    ReplaceQuestion, Report, ReportNote, ReportState, ReportView, Request, Running, Screen,
    Section, SettingFile, Slot, Source, SourceKind, SourceRow, SourceSettings, Spot, Stage,
    SteamLine, SteamPage, Step, StorageBuild, StorageClear, StorageKind, StorageLine, StoragePage,
    StoragePart, UntestedCard, UpdateSettings, Variable, VariableRow, Which, WindowSettings,
};

const APP_ID: &str = "io.github.uwuclxdy.sixstar";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no desktop session found: start sixstar from a Wayland or X11 desktop")]
    NoDesktopSession,
    #[error("the window failed: {0}")]
    Window(PlatformError),
    #[error("the launcher cannot start: {0}")]
    Launcher(io::Error),
}

/// Shows the window connected to the engine through what `parts` gives, and returns once it is
/// closed. A window that closes for Relaunch starts the new file once nothing of its launcher is
/// left; when that fails, the same window comes back with a launcher of new `parts`.
pub fn run(parts: impl Fn() -> Parts) -> Result<(), Error> {
    let first = parts();
    // Which installation this is, asked once at the program's start, before the window opens, and
    // handed on to the window.
    let running = match crate::engine::update::Running::current() {
        Ok(running) => Some(running),
        Err(error) => {
            (first.log)(&format!("the running file: {error}"));
            None
        }
    };
    let window = open()?;
    let behind = Behind::default();
    connect(&window, &behind);
    let (token, show) = screens(&window);
    let launcher = match running {
        Some(running) => Launcher::start_with_running(first, running, show),
        None => Launcher::start(first, show),
    }
    .map_err(Error::Launcher)?;
    behind.begin(launcher, token);
    loop {
        window.run().map_err(Error::Window)?;
        let Some(Err(stayed)) = behind.end().map(launcher::Relaunch::start) else {
            return Ok(());
        };
        let (token, show) = screens(&window);
        let launcher = Launcher::start_after(parts(), stayed, show).map_err(Error::Launcher)?;
        behind.begin(launcher, token);
    }
}

/// The launcher behind the window: none while one ends, and another one after a Relaunch that did
/// not start the new file.
#[derive(Clone, Default)]
struct Behind(Rc<RefCell<Option<Connected>>>);

/// A launcher whose screens are shown while the token is kept.
struct Connected {
    launcher: Launcher,
    _token: Arc<()>,
}

impl Behind {
    fn begin(&self, launcher: Launcher, token: Arc<()>) {
        self.0.replace(Some(Connected {
            launcher,
            _token: token,
        }));
    }

    /// Ends the launcher as every close does.
    fn end(&self) -> Option<launcher::Relaunch> {
        self.0.take()?.launcher.close()
    }

    fn tell(&self, tell: impl FnOnce(&Launcher)) {
        if let Some(connected) = &*self.0.borrow() {
            tell(&connected.launcher);
        }
    }
}

/// How a launcher shows its screens in `window`, for as long as the token is kept: a screen that an
/// ended launcher left on its way, such as the one that closed the window, is not shown any more.
fn screens(window: &AppWindow) -> (Arc<()>, impl Fn(Screen) + Send + use<>) {
    let token = Arc::new(());
    let kept = Arc::downgrade(&token);
    let weak = window.as_weak();
    let show = move |screen| {
        let kept = Weak::clone(&kept);
        // A window that closed meanwhile shows nothing more.
        let _closed = weak.upgrade_in_event_loop(move |window| {
            if kept.strong_count() > 0 {
                window.display(&screen);
            }
        });
    };
    (token, show)
}

/// Hands what happens in the window to the launcher behind it.
fn connect(window: &AppWindow, behind: &Behind) {
    window.on_event({
        let behind = behind.clone();
        move |event| behind.tell(|launcher| launcher.handle(event))
    });
    let unpainted = Rc::new(Cell::new(false));
    window.on_page_shown({
        let (behind, unpainted) = (behind.clone(), Rc::clone(&unpainted));
        let weak = window.as_weak();
        move || {
            // macOS paints from its display link, which no event of the window tells.
            if cfg!(target_os = "macos") {
                behind.tell(Launcher::page_shown);
            } else if let Some(window) = weak.upgrade() {
                unpainted.set(true);
                window.window().request_redraw();
            }
        }
    });
    window.on_question_opened({
        let behind = behind.clone();
        move || behind.tell(Launcher::question_opened)
    });
    let painted = {
        let behind = behind.clone();
        move || {
            if unpainted.take() {
                // The window hears of a frame before Slint draws it; a timer runs after it.
                let behind = behind.clone();
                Timer::single_shot(Duration::ZERO, move || behind.tell(Launcher::page_shown));
            }
        }
    };
    let behind = behind.clone();
    let focused = move |shown: &slint::Window| {
        // The display the window is on now, the preset's fallback where the check reports none.
        let display = shown
            .with_winit_window(|window| window.current_monitor().map(|monitor| monitor.size()))
            .flatten();
        behind.tell(|launcher| {
            if let Some(size) = display {
                launcher.shown_on(size.width, size.height);
            }
            launcher.came_to_front();
        });
    };
    watch_display(window, focused, painted);
}

/// Whether `key` is W: its own letter is W, or where the layout gives no Latin letter on that
/// key, the key on the place of W.
#[cfg(any(target_os = "macos", test))]
fn is_w(logical: &Key, physical: PhysicalKey) -> bool {
    match logical {
        Key::Character(letter) if letter.as_str().eq_ignore_ascii_case("w") => true,
        Key::Character(letter) if letter.chars().any(|c| c.is_ascii_alphabetic()) => false,
        _ => matches!(physical, PhysicalKey::Code(KeyCode::KeyW)),
    }
}

fn watch_display(
    window: &AppWindow,
    focused: impl Fn(&slint::Window) + 'static,
    painted: impl Fn() + 'static,
) {
    let weak = window.as_weak();
    #[cfg(target_os = "macos")]
    let mut modifiers = ModifiersState::empty();
    window.window().on_winit_window_event(move |shown, event| {
        #[cfg(target_os = "macos")]
        if let WindowEvent::ModifiersChanged(changed) = event {
            modifiers = changed.state();
            return EventResult::Propagate;
        }
        // Cmd+W closes as the red button does; the macOS menu has no Close item.
        match event {
            #[cfg(target_os = "macos")]
            WindowEvent::KeyboardInput { event, .. }
                if event.state == slint::winit_030::winit::event::ElementState::Pressed
                    && !event.repeat
                    && modifiers == ModifiersState::SUPER
                    && is_w(&event.logical_key, event.physical_key) =>
            {
                let _closed = weak.upgrade_in_event_loop(|window| {
                    if window.close_asked() {
                        let _shown = window.hide();
                    }
                });
                return EventResult::PreventDefault;
            }
            WindowEvent::RedrawRequested => {
                painted();
                return EventResult::Propagate;
            }
            WindowEvent::Focused(true) => focused(shown),
            WindowEvent::Moved(_)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. } => {}
            _ => return EventResult::Propagate,
        }
        // The filter runs before Slint applies the new scale and size.
        let _closed = weak.upgrade_in_event_loop(|window| window.fit_display());
        EventResult::Propagate
    });
}

fn open() -> Result<AppWindow, Error> {
    let window = AppWindow::new().map_err(|error| {
        if desktop_session_is_set() {
            Error::Window(error)
        } else {
            Error::NoDesktopSession
        }
    })?;
    slint::set_xdg_app_id(APP_ID).map_err(Error::Window)?;
    window.display(&Screen::default());
    Ok(window)
}

/// Winit looks at the same three variables and takes an empty one as unset. Windows and macOS
/// always have their desktop.
fn desktop_session_is_set() -> bool {
    Platform::THIS != Platform::Linux
        || ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
            .into_iter()
            .any(|name| env::var(name).is_ok_and(|value| !value.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::is_w;
    use slint::winit_030::winit::keyboard::{Key, KeyCode, PhysicalKey};

    /// The key on the place of W closes the window where the layout gives no Latin letter there:
    /// Cyrillic and Greek letters do, a Latin one from another layout does not, and another key's
    /// non-Latin letter is not W.
    #[test]
    fn the_place_of_w_counts_where_the_layout_gives_no_latin_letter() {
        let cases = [
            ("w", KeyCode::KeyW, true),
            ("W", KeyCode::KeyQ, true),
            ("ц", KeyCode::KeyW, true),
            ("ς", KeyCode::KeyW, true),
            ("z", KeyCode::KeyW, false),
            ("ц", KeyCode::KeyQ, false),
        ];
        for (letter, code, wanted) in cases {
            let logical: Key = Key::Character(letter.into());
            assert_eq!(
                is_w(&logical, PhysicalKey::Code(code)),
                wanted,
                "{letter} at {code:?}"
            );
        }
    }
}
