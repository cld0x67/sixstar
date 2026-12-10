//! The window. Its markup lives in `ui/*.slint`.

use std::env;

use slint::{ComponentHandle, PlatformError};

pub use crate::markup::AppWindow;

const APP_ID: &str = "io.github.uwuclxdy.larp-launcher-cl";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no desktop session found: start larp-launcher-cl from a Wayland or X11 desktop")]
    NoDesktopSession,
    #[error("the window failed: {0}")]
    Window(PlatformError),
}

/// Shows the window and returns once it is closed.
pub fn run() -> Result<(), Error> {
    let window = AppWindow::new().map_err(|error| {
        if desktop_session_is_set() {
            Error::Window(error)
        } else {
            Error::NoDesktopSession
        }
    })?;
    slint::set_xdg_app_id(APP_ID).map_err(Error::Window)?;
    window.run().map_err(Error::Window)
}

/// Winit looks at the same three variables and takes an empty one as unset.
fn desktop_session_is_set() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
        .into_iter()
        .any(|name| env::var(name).is_ok_and(|value| !value.is_empty()))
}
