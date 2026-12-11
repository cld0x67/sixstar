//! Where the two folders live.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const APP_FOLDER: &str = "sixstar";

/// The two folders the launcher keeps its files in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// Holds the settings file; the game's sandbox never mounts it.
    pub config: PathBuf,
    /// Holds the downloaded tools, the game's own folders and the run logs.
    pub data: PathBuf,
}

impl Folders {
    /// Resolves the folders from the process environment.
    pub fn from_environment() -> Result<Self, FolderError> {
        Self::resolve(
            env::var_os("XDG_CONFIG_HOME").as_deref(),
            env::var_os("XDG_DATA_HOME").as_deref(),
            env::var_os("HOME").as_deref(),
        )
    }

    /// Resolves the folders from given values, as the caller read them. An empty or relative
    /// `*_home` counts as unset, as the XDG base directory specification asks.
    pub fn resolve(
        config_home: Option<&OsStr>,
        data_home: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> Result<Self, FolderError> {
        let config = base(config_home, home, ".config").ok_or(FolderError::NoHome {
            folder: "config",
            variable: "XDG_CONFIG_HOME",
        })?;
        let data = base(data_home, home, ".local/share").ok_or(FolderError::NoHome {
            folder: "data",
            variable: "XDG_DATA_HOME",
        })?;
        Ok(Self {
            config: config.join(APP_FOLDER),
            data: data.join(APP_FOLDER),
        })
    }
}

/// The folder an XDG variable names, or the one under `$HOME`.
fn base(variable: Option<&OsStr>, home: Option<&OsStr>, under_home: &str) -> Option<PathBuf> {
    if let Some(value) = variable {
        let path = Path::new(value);
        if !value.is_empty() && path.is_absolute() {
            return Some(path.to_owned());
        }
    }
    let home = home?;
    if home.is_empty() || !Path::new(home).is_absolute() {
        return None;
    }
    Some(Path::new(home).join(under_home))
}

/// Why the folders cannot be resolved. The window shows the sentence.
#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("cannot find the {folder} folder: set ${variable} or $HOME")]
    NoHome {
        folder: &'static str,
        variable: &'static str,
    },
}
