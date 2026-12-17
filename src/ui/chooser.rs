//! Choosing a folder or a file in the system's own window on Windows and macOS, through Windows'
//! file dialog and macOS's open panel.

use std::path::{Path, PathBuf};

use crate::ui::screen::{Choice, Which};

/// What shows the window to choose in, and waits for the person's answer.
pub type Chooser = fn(Choice, Option<&Path>) -> Result<Option<PathBuf>, PortalError>;

/// The system's window to choose in. Named as Linux's desktop portal is, which plays its part
/// there.
#[derive(Debug, Clone)]
pub struct Portal {
    choose: Chooser,
}

/// Why no window to choose in could be shown.
#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("the system's window to choose in did not open: {0}")]
    Unopened(String),
}

impl Portal {
    /// The window of the system this program runs on.
    #[must_use]
    pub fn session() -> Self {
        Self { choose: system }
    }

    /// One that shows nothing of the system's and answers with `choose` instead.
    #[must_use]
    pub fn with(choose: Chooser) -> Self {
        Self { choose }
    }

    /// Shows the window to choose what `choice` names, starting in `start_in`, and waits until
    /// the person chose one or closed it, which gives `None`. Blocks for as long as the window is
    /// open, so it belongs on a thread other than the window's.
    ///
    /// # Errors
    ///
    /// A [`PortalError`] when the window could not be shown.
    pub fn choose(
        &self,
        choice: Choice,
        start_in: Option<&Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        (self.choose)(choice, start_in)
    }
}

/// The names of the rows the choice is for, as Linux's portal shows them, and whether it names a
/// folder.
fn choice_name(choice: Choice) -> (&'static str, bool) {
    match choice {
        Choice::Slot(Which::Folder) => ("Game folder", true),
        Choice::Slot(Which::Exe) => ("Game exe", false),
        Choice::DataFolder => ("Data folder", true),
        Choice::ExtraFolder => ("Extra folders", true),
    }
}

/// Windows' file dialog, through the Shell's own interface, which tells a window that failed to
/// open from one the person closed.
#[cfg(windows)]
fn system(choice: Choice, start_in: Option<&Path>) -> Result<Option<PathBuf>, PortalError> {
    let (title, folder) = choice_name(choice);
    crate::windows::choose_path(folder, title, start_in)
        .map_err(|error| PortalError::Unopened(error.to_string()))
}

/// macOS's open panel. It draws on the window's own thread, which waits meanwhile; one asked for
/// before that thread runs its windows panics in `rfd`, which is taken as a window that did not
/// open.
#[cfg(target_os = "macos")]
fn system(choice: Choice, start_in: Option<&Path>) -> Result<Option<PathBuf>, PortalError> {
    use std::panic::{self, AssertUnwindSafe};

    let (title, folder) = choice_name(choice);
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some(start_in) = start_in {
        dialog = dialog.set_directory(start_in);
    }
    let shown = panic::catch_unwind(AssertUnwindSafe(move || {
        if folder {
            dialog.pick_folder()
        } else {
            dialog.pick_file()
        }
    }));
    shown.map_err(|panicked| {
        let said = panicked
            .downcast_ref::<&str>()
            .map(|said| (*said).to_owned())
            .or_else(|| panicked.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        PortalError::Unopened(said)
    })
}
