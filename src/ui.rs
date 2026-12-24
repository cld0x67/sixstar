//! The window. Its markup lives in `ui/*.slint`.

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
mod view;
mod words;

use std::cell::{Cell, RefCell};
use std::env;
use std::io;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::Duration;

use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PlatformError, Timer};

pub use crate::markup::AppWindow;
#[cfg(not(target_os = "linux"))]
pub use chooser::{Chooser, Portal, PortalError};
#[cfg(windows)]
pub use launcher::RaiseShaderHeap;
#[cfg(any(target_os = "linux", windows))]
pub use launcher::{Check, Prepare, StartGame};
pub use launcher::{InstallBuild, LookUp};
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
    ChangedOption, ChangesQuestion, Choice, CopiedReport, CrashNews, Elevate, Ending, Event,
    ExtraFolder, FolderBox, FolderSettings, Getting, GraphicsControl, GraphicsForm, GraphicsKind,
    GraphicsNotice, GraphicsRow, GraphicsSettings, INTERFACE_SIZES, LauncherAction, LogLines,
    LogText, Logs, Match, ModAction, ModCard, ModTyping, ModWarning, Mods, More, NewLauncher,
    Offer, Offered, Origin, Page, Phase, Picture, Platform, Progress, ProtonBuild, ProtonSettings,
    ProtonSwitch, Readiness, Reason, Run, Running, Screen, Section, SettingFile, Slot, Source,
    SourceKind, SourceRow, SourceSettings, Spot, Stage, SteamLine, SteamPage, Step, StorageBuild,
    StorageClear, StorageKind, StorageLine, StoragePage, StoragePart, TO_COME, UntestedCard,
    UpdateSettings, Variable, VariableRow, Which, WindowSettings,
    ExtraFolder, FolderBox, FolderSettings, Game, Getting, GraphicsControl, GraphicsForm,
    GraphicsKind, GraphicsNotice, GraphicsRow, GraphicsSettings, Group, INTERFACE_SIZES,
    LauncherAction, LogLines, LogText, Logs, Match, ModAction, ModCard, ModTyping, ModWarning,
    Mods, More, NewLauncher, Offer, Offered, Origin, Page, Phase, Picture, Platform, PlayTime,
    Progress, ProtonBuild, ProtonSettings, ProtonSwitch, Readiness, Reason, Report, ReportNote,
    ReportState, ReportView, Running, Screen, Section, Slot, Source, SourceKind, SourceRow,
    SourceSettings, Spot, Stage, SteamLine, SteamPage, Step, StorageBuild, StorageClear,
    StorageKind, StorageLine, StoragePage, StoragePart, TO_COME, UntestedCard, UpdateSettings,
    Variable, Which, WindowSettings,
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

fn watch_display(
    window: &AppWindow,
    focused: impl Fn(&slint::Window) + 'static,
    painted: impl Fn() + 'static,
) {
    let weak = window.as_weak();
    window.window().on_winit_window_event(move |shown, event| {
        match event {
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
