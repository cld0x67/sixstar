//! The window. Its markup lives in `ui/*.slint`.

#[cfg(not(target_os = "linux"))]
mod chooser;
mod launcher;
mod loom;
mod pages;
#[cfg(target_os = "linux")]
mod portal;
mod saves;
mod screen;
mod steam;
mod storage;
mod view;
mod words;

use std::env;
use std::io;
use std::rc::Rc;

use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PlatformError};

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
pub use saves::{BackupRow, SaveAction, SaveState, SavesPage};
pub use screen::{
    Access, AdvancedSettings, BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds,
    ChangedOption, ChangesQuestion, Choice, CopiedReport, CrashNews, Elevate, Ending, Event,
    ExtraFolder, FolderBox, FolderSettings, Getting, GraphicsControl, GraphicsForm, GraphicsKind,
    GraphicsNotice, GraphicsRow, GraphicsSettings, INTERFACE_SIZES, LauncherAction, LogLines,
    LogText, Logs, Match, ModAction, ModCard, ModWarning, Mods, More, NewLauncher, Offer, Offered,
    Origin, Page, Phase, Picture, Platform, Progress, ProtonBuild, ProtonSettings, ProtonSwitch,
    Readiness, Reason, Run, Running, Screen, Section, Slot, Source, Spot, Stage, SteamLine,
    SteamPage, Step, StorageBuild, StorageClear, StorageKind, StorageLine, StoragePage,
    StoragePart, TO_COME, UntestedCard, UpdateSettings, Variable, Which, WindowSettings,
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

/// Shows the window connected to the engine through `parts`, and returns once it is closed.
pub fn run(parts: Parts) -> Result<(), Error> {
    // Which installation this is, asked once at the program's start, before the window opens, and
    // handed on to the window.
    let running = match crate::engine::update::Running::current() {
        Ok(running) => Some(running),
        Err(error) => {
            (parts.log)(&format!("the running file: {error}"));
            None
        }
    };
    let window = open()?;
    let weak = window.as_weak();
    let show = move |screen| {
        // A window that closed meanwhile shows nothing more.
        let _closed = weak.upgrade_in_event_loop(move |window| window.display(&screen));
    };
    let launcher = match running {
        Some(running) => Launcher::start_with_running(parts, running, show),
        None => Launcher::start(parts, show),
    }
    .map_err(Error::Launcher)?;
    let launcher = Rc::new(launcher);
    window.on_page_shown({
        let launcher = Rc::clone(&launcher);
        move || launcher.page_shown()
    });
    window.on_event({
        let launcher = Rc::clone(&launcher);
        move |event| launcher.handle(event)
    });
    watch_display(&window, move |shown| {
        // The display the window is on now, the preset's fallback where the check reports none.
        let display = shown
            .with_winit_window(|window| window.current_monitor().map(|monitor| monitor.size()))
            .flatten();
        if let Some(size) = display {
            launcher.shown_on(size.width, size.height);
        }
        launcher.came_to_front();
    });
    window.run().map_err(Error::Window)
}

fn watch_display(window: &AppWindow, focused: impl Fn(&slint::Window) + 'static) {
    let weak = window.as_weak();
    window.window().on_winit_window_event(move |shown, event| {
        match event {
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
