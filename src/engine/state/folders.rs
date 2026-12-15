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
    /// Resolves the folders from this system's own environment.
    pub fn from_environment() -> Result<Self, FolderError> {
        #[cfg(target_os = "windows")]
        {
            Self::windows(
                env::var_os("APPDATA").as_deref(),
                env::var_os("LOCALAPPDATA").as_deref(),
            )
        }
        #[cfg(target_os = "macos")]
        {
            Self::macos(env::var_os("HOME").as_deref())
        }
        #[cfg(target_os = "linux")]
        {
            Self::resolve(
                env::var_os("XDG_CONFIG_HOME").as_deref(),
                env::var_os("XDG_DATA_HOME").as_deref(),
                env::var_os("HOME").as_deref(),
            )
        }
    }

    /// Resolves the folders as the XDG base directory specification asks. An empty or relative
    /// value counts as unset.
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

    /// Resolves the folders from the variables of Windows, as the caller read them: the config
    /// folder is `%APPDATA%\sixstar`, the data folder `%LOCALAPPDATA%\sixstar`. An empty or
    /// relative value counts as unset.
    pub fn windows(
        appdata: Option<&OsStr>,
        local_appdata: Option<&OsStr>,
    ) -> Result<Self, FolderError> {
        let config = taken(appdata).ok_or(FolderError::WindowsVariable {
            folder: "config",
            variable: "APPDATA",
        })?;
        let data = taken(local_appdata).ok_or(FolderError::WindowsVariable {
            folder: "data",
            variable: "LOCALAPPDATA",
        })?;
        Ok(Self {
            config: config.join(APP_FOLDER),
            data: data.join(APP_FOLDER),
        })
    }

    /// Resolves the folders from the home folder of macOS: both lie under
    /// `~/Library/Application Support/sixstar/`. An empty or relative home counts as unset.
    pub fn macos(home: Option<&OsStr>) -> Result<Self, FolderError> {
        let home = taken(home).ok_or(FolderError::HomeVariable {
            folder: "config",
            variable: "HOME",
        })?;
        let app_support = home.join("Library/Application Support").join(APP_FOLDER);
        Ok(Self {
            config: app_support.join("config"),
            data: app_support.join("data"),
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

/// The value as an absolute path; an empty or relative one is as good as unset.
fn taken(value: Option<&OsStr>) -> Option<PathBuf> {
    let path = Path::new(value?);
    (!value.is_some_and(OsStr::is_empty) && path.is_absolute()).then(|| path.to_owned())
}

/// Why the folders cannot be resolved. The window shows the sentence.
#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("cannot find the {folder} folder: set ${variable} or $HOME")]
    NoHome {
        folder: &'static str,
        variable: &'static str,
    },
    #[error("cannot find the {folder} folder: set %{variable}%")]
    WindowsVariable {
        folder: &'static str,
        variable: &'static str,
    },
    #[error("cannot find the {folder} folder: set ${variable}")]
    HomeVariable {
        folder: &'static str,
        variable: &'static str,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_folders_come_from_its_variables() {
        // The values are absolute for whichever system the test runs on; the Windows spellings
        // reach the resolver from the real environment in `the_folders_follow_the_environment`.
        #[cfg(windows)]
        let appdata = Path::new(r"C:\Users\zebra\AppData\Roaming");
        #[cfg(windows)]
        let local = Path::new(r"C:\Users\zebra\AppData\Local");
        #[cfg(not(windows))]
        let appdata = Path::new("/c/Users/zebra/AppData/Roaming");
        #[cfg(not(windows))]
        let local = Path::new("/c/Users/zebra/AppData/Local");
        assert_eq!(
            Folders::windows(Some(appdata.as_os_str()), Some(local.as_os_str())).expect("resolve"),
            Folders {
                config: appdata.join("sixstar"),
                data: local.join("sixstar"),
            }
        );

        for value in ["", "relative/folder"] {
            assert_eq!(
                Folders::windows(Some(OsStr::new(value)), Some(local.as_os_str()))
                    .expect_err("no config folder")
                    .to_string(),
                "cannot find the config folder: set %APPDATA%",
                "{value:?} counts as unset"
            );
            assert_eq!(
                Folders::windows(Some(appdata.as_os_str()), Some(OsStr::new(value)))
                    .expect_err("no data folder")
                    .to_string(),
                "cannot find the data folder: set %LOCALAPPDATA%",
                "{value:?} counts as unset"
            );
        }
    }

    #[test]
    fn the_macos_folders_lie_under_the_application_support_folder() {
        #[cfg(windows)]
        let home = Path::new(r"C:\Users\zebra");
        #[cfg(not(windows))]
        let home = Path::new("/Users/zebra");
        let support = home.join("Library/Application Support").join(APP_FOLDER);
        assert_eq!(
            Folders::macos(Some(home.as_os_str())).expect("resolve"),
            Folders {
                config: support.join("config"),
                data: support.join("data"),
            }
        );
        for value in ["", "relative"] {
            assert_eq!(
                Folders::macos(Some(OsStr::new(value)))
                    .expect_err("no home folder")
                    .to_string(),
                "cannot find the config folder: set $HOME",
                "{value:?} counts as unset"
            );
        }
    }
}
