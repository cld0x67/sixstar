//! Choosing a folder or a file in the system's own window on Windows and macOS, through Windows'
//! file dialog and macOS's open panel. On Windows a file choice offers its kind first and "All
//! files" second; on macOS none, as its open panel would grey out the rest with no way back.

use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use crate::ui::screen::{Choice, Which};

/// What shows the window to choose in, and waits for the person's answer.
pub type Chooser = fn(Choice, Option<&Path>) -> Result<Option<PathBuf>, PortalError>;
/// What opens a folder in the system's file manager.
pub type OpenFolder = fn(&Path) -> Result<(), PortalError>;

/// The system's window to choose in. Named as Linux's desktop portal is, which plays its part
/// there.
#[derive(Debug, Clone)]
pub struct Portal {
    choose: Chooser,
    open: OpenFolder,
}

/// Why no window to choose in could be shown, or no file manager opened the folder.
#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("the system's window to choose in did not open: {0}")]
    Unopened(String),
    #[error("no file manager opened {0}")]
    NotOpened(String),
    #[error("no browser opened {0}")]
    NoBrowser(String),
}

impl Portal {
    /// The window of the system this program runs on.
    #[must_use]
    pub fn session() -> Self {
        Self {
            choose: system,
            open: open_folder,
        }
    }

    /// One that shows nothing of the system's and answers with `choose` instead.
    #[must_use]
    pub fn with(choose: Chooser) -> Self {
        Self {
            choose,
            open: open_folder,
        }
    }

    /// One that shows nothing of the system's for a choice and reports `open` for a folder
    /// instead of opening it in the system's file manager.
    #[must_use]
    pub fn with_folder_opener(choose: Chooser, open: OpenFolder) -> Self {
        Self { choose, open }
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

    /// Opens `folder` in the system's file manager, beside the window.
    ///
    /// # Errors
    ///
    /// A [`PortalError`] when no file manager answered.
    pub fn open_folder(&self, folder: &Path) -> Result<(), PortalError> {
        (self.open)(folder)
    }

    /// Opens `address` in the person's browser: Windows' shell `open`, which takes the address as
    /// one value, or macOS's `open`.
    ///
    /// # Errors
    ///
    /// A [`PortalError`] when no browser opened.
    pub fn open_address(&self, address: &str) -> Result<(), PortalError> {
        #[cfg(windows)]
        {
            crate::windows::open_address(address)
                .map_err(|error| PortalError::NoBrowser(error.to_string()))
        }
        #[cfg(target_os = "macos")]
        {
            let opened = std::process::Command::new("open")
                .arg(address)
                .status()
                .and_then(|status| {
                    if status.success() {
                        Ok(())
                    } else {
                        Err(std::io::Error::other(format!("open exited with {status}")))
                    }
                });
            opened.map_err(|error| PortalError::NoBrowser(error.to_string()))
        }
    }
}

/// Windows' file dialog or macOS's open panel. macOS draws it on the window's own thread, which
/// waits meanwhile; one asked for before that thread runs its windows panics in `rfd`, which is
/// taken as a window that did not open.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the chooser function pointer takes the choice by value"
)]
fn system(choice: Choice, start_in: Option<&Path>) -> Result<Option<PathBuf>, PortalError> {
    // The names of the rows the choice is for, as Linux's portal shows them.
    let (title, folder, save, suggested) = match &choice {
        Choice::Slot(Which::Folder) => ("Game folder", true, false, None),
        Choice::Slot(Which::Exe) => ("Game exe", false, false, None),
        Choice::DataFolder => (
            "Data folder (existing files stay in the old one)",
            true,
            false,
            None,
        ),
        Choice::ExtraFolder => ("Extra folders", true, false, None),
        Choice::ModFile => ("Choose a mod file", false, false, None),
        Choice::ModFolder => ("Choose a mod folder", true, false, None),
        Choice::ExportSave => ("Export settings", false, true, None),
        Choice::ReportSave => (
            "Save report",
            false,
            true,
            Some(crate::engine::watch::ZIP_NAME),
        ),
        Choice::SettingsFile => ("Import settings", false, false, None),
        Choice::SaveSet { name } => ("Export save set", false, true, Some(name.as_str())),
        Choice::SaveArchive => ("Import save set", false, false, None),
        Choice::SaveFolder => ("Import save set folder", true, false, None),
        // PLACEHOLDER(copy)
        Choice::MoveInFolder => ("Choose the other port's folder", true, false, None),
    };
    let mut dialog = rfd::FileDialog::new().set_title(title);
    // Windows' dialog keeps the dropdown at its foot, where "All files" stays beside the kinds the
    // choice is for. On macOS the open panel merges every filter into its allowed types and greys
    // the other files out with no way back, so it gets none.
    #[cfg(windows)]
    if let Some((name, extensions)) = choice.file_filters() {
        dialog = dialog
            .add_filter(name, extensions)
            .add_filter("All files", &["*"]);
    }
    if save {
        dialog = dialog.set_file_name(suggested.unwrap_or(crate::engine::list::export::FILE_NAME));
    }
    if let Some(start_in) = start_in {
        dialog = dialog.set_directory(start_in);
    }
    let shown = panic::catch_unwind(AssertUnwindSafe(move || {
        if save {
            dialog.save_file()
        } else if folder {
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

/// Opens `folder` in Windows' Explorer or macOS's Finder.
#[cfg(windows)]
fn open_folder(folder: &Path) -> Result<(), PortalError> {
    std::process::Command::new("explorer")
        .arg(folder)
        .spawn()
        .map(drop)
        .map_err(|error| PortalError::NotOpened(error.to_string()))
}

/// Opens `folder` in macOS's Finder.
#[cfg(target_os = "macos")]
fn open_folder(folder: &Path) -> Result<(), PortalError> {
    let opened = std::process::Command::new("open")
        .arg(folder)
        .status()
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!("open exited with {status}")))
            }
        });
    opened.map_err(|error| PortalError::NotOpened(error.to_string()))
}
