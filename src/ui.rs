//! The window. Its markup lives in `ui/*.slint`.

#[cfg(not(target_os = "linux"))]
mod chooser;
mod launcher;
mod pages;
#[cfg(target_os = "linux")]
mod portal;
mod screen;
mod view;
mod words;

use std::env;
use std::io;
use std::rc::Rc;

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
pub use screen::{
    Access, AdvancedSettings, BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds,
    Choice, Elevate, Ending, Event, ExtraFolder, FolderSettings, Getting, INTERFACE_SIZES,
    LogLines, LogText, Logs, Match, More, Origin, Page, Phase, Picture, Platform, ProfileSetting,
    Progress, ProtonBuild, ProtonSettings, ProtonSwitch, Readiness, Reason, Run, Running, Screen,
    Section, Slot, Source, Spot, Stage, Step, UntestedCard, UpdateSettings, Variable, Which,
    WindowSettings,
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
    use slint::winit_030::winit::event::WindowEvent;
    use slint::winit_030::{EventResult, WinitWindowAccessor};

    let window = open()?;
    let weak = window.as_weak();
    let launcher = Launcher::start(parts, move |screen| {
        // A window that closed meanwhile shows nothing more.
        let _closed = weak.upgrade_in_event_loop(move |window| window.display(&screen));
    })
    .map_err(Error::Launcher)?;
    let launcher = Rc::new(launcher);
    window.on_event({
        let launcher = Rc::clone(&launcher);
        move |event| launcher.handle(event)
    });
    window.window().on_winit_window_event({
        let weak = window.as_weak();
        move |shown, event| {
            if matches!(event, WindowEvent::Focused(true)) {
                // The display the window is on now, the preset's fallback where the check
                // reports none.
                let display = shown
                    .with_winit_window(|window| {
                        window.current_monitor().map(|monitor| monitor.size())
                    })
                    .flatten();
                if let Some(size) = display {
                    launcher.shown_on(size.width, size.height);
                }
                launcher.came_to_front();
                // That display also bounds the interface size. Fitted once this event is dealt
                // with: a window that closed meanwhile has nothing to fit.
                let _closed = weak.upgrade_in_event_loop(|window| window.fit_display());
            }
            EventResult::Propagate
        }
    });
    window.run().map_err(Error::Window)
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
