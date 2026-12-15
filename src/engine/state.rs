//! The data folder, the settings and the run logs.
//!
//! The launcher keeps two kinds of files apart. The config folder holds the settings, which are
//! the launcher's trust state: the game's sandbox never mounts it. The data folder holds the
//! downloaded tools, the run logs and `game/`, the one folder in it that the game may write.

mod folders;
mod instance;
mod log;
mod settings;

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

pub use folders::{FolderError, Folders};
pub use log::{LogError, PastRun, RunLog, past_runs};
pub use settings::{
    ExtraFolder, Loaded, Profile, Proton, Recovered, SaveError, Section, Settings, Unreadable,
};

/// The launcher's files for one run: the settings, the folders and the claims on them.
#[derive(Debug)]
pub struct State {
    settings: Settings,
    recovered: Option<Recovered>,
    config: PathBuf,
    data: PathBuf,
    _config_claim: instance::ConfigClaim,
    _data_claim: instance::DataClaim,
}

impl State {
    /// Reads the settings, refuses an unusable data folder and claims both folders for this
    /// launcher.
    ///
    /// Opening creates the data folder and its lock file and nothing else (on Windows and macOS
    /// the config claim is a lock file in the config folder, so it makes that folder too): a
    /// missing settings file stays missing until [`State::save`], and an unreadable one is moved
    /// aside only once both claims are held, so a refused start writes no settings file (on
    /// Windows and macOS the config claim may leave its lock file in the config folder). A config
    /// folder that is there is opened to its user alone before the settings are read, because its
    /// mode can also keep this user out of them.
    pub fn open(folders: Folders) -> Result<Self, StartError> {
        Self::open_with_links(folders, |source, second| fs::hard_link(source, second))
    }

    fn open_with_links(
        folders: Folders,
        link: impl Fn(&Path, &Path) -> io::Result<()> + Copy,
    ) -> Result<Self, StartError> {
        let Folders {
            config,
            data: default_data,
        } = folders;
        let config_claim = instance::ConfigClaim::acquire(&config)?;
        settings::close_to_others(&config).map_err(|source| StartError::ConfigFolder {
            path: config.clone(),
            source,
        })?;
        let loaded = Settings::load(&config);
        let chosen = loaded
            .settings
            .data_folder
            .as_deref()
            .unwrap_or(default_data.as_path());
        if !chosen.is_absolute() {
            return Err(DataFolderError::NotAbsolute {
                path: chosen.to_owned(),
            }
            .into());
        }
        let data = resolve(chosen);
        let game = loaded
            .settings
            .game_folder
            .as_deref()
            .or_else(|| loaded.settings.game_exe.as_deref().and_then(Path::parent));
        check_data_folder(&data, &config, game)?;
        // A chosen folder that was used and has lost its lock file lies on a drive that is not
        // mounted: made anew, it would lie on the disk under the mount point, without the saves.
        let gone = loaded.settings.data_folder.is_some()
            && loaded.settings.used_data_folder.as_deref() == Some(data.as_path())
            && !instance::was_claimed(&data);
        if gone {
            return Err(DataFolderError::Io {
                path: data,
                source: io::Error::new(
                    ErrorKind::NotFound,
                    "the data folder used before is empty or gone: its drive may not be there",
                ),
            }
            .into());
        }
        let data_claim = instance::DataClaim::acquire_with(&data, link)?;
        let recovered = loaded
            .unreadable
            .map(|reason| settings::recover(&config, reason));
        Ok(Self {
            settings: loaded.settings,
            recovered,
            config,
            data,
            _config_claim: config_claim,
            _data_claim: data_claim,
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// Writes the settings file; the launcher holds the only copy, so a crash never splits it. The
    /// file also names the data folder in use, which a later start does not make anew once gone.
    pub fn save(&self) -> Result<(), SaveError> {
        let mut settings = self.settings.clone();
        settings.used_data_folder = Some(self.data.clone());
        settings.save(&self.config)
    }

    /// The reason the old settings file was unreadable and where it was kept, when it happened.
    pub fn recovered(&self) -> Option<&Recovered> {
        self.recovered.as_ref()
    }

    /// The data folder this run uses, after the person's choice and the defaults.
    pub fn data_folder(&self) -> &Path {
        &self.data
    }
}

/// Why a data folder cannot be used. The window shows the sentence.
#[derive(Debug, thiserror::Error)]
pub enum DataFolderError {
    #[error("the data folder {} is not an absolute path", path.display())]
    NotAbsolute { path: PathBuf },
    #[error("the data folder {} is a file: choose another data folder", path.display())]
    NotAFolder { path: PathBuf },
    #[error("the data folder {} is the game folder: choose another data folder", path.display())]
    IsGameFolder { path: PathBuf },
    #[error(
        "the data folder {} is inside the game folder {}: choose another data folder",
        data.display(),
        game.display()
    )]
    InsideGameFolder { data: PathBuf, game: PathBuf },
    #[error(
        "the data folder {} contains the game folder {}: choose another data folder",
        data.display(),
        game.display()
    )]
    ContainsGameFolder { data: PathBuf, game: PathBuf },
    #[error(
        "the data folder {} and the settings folder {} overlap: choose another data folder",
        data.display(),
        config.display()
    )]
    OverlapsConfigFolder { data: PathBuf, config: PathBuf },
    #[error(
        "the data folder {} is not writable: check its permissions or choose another data folder",
        path.display()
    )]
    NotWritable { path: PathBuf },
    #[error(
        "the data folder {} is on a drive that cannot make links, such as FAT or exFAT: downloads \
         cannot unpack there; choose another data folder",
        path.display()
    )]
    NoLinks { path: PathBuf },
    #[error("cannot use the data folder {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

/// Why the launcher cannot start on these folders.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    DataFolder(#[from] DataFolderError),
    #[error("cannot use the config folder {}: {source}", path.display())]
    ConfigFolder { path: PathBuf, source: io::Error },
    #[error(
        "another launcher is already using the config folder {}: close it and try again",
        path.display()
    )]
    ConfigInUse { path: PathBuf },
    #[error(
        "another launcher is already using the data folder {}: close it and try again",
        path.display()
    )]
    DataInUse { path: PathBuf },
}

/// Refuses a resolved folder that would put the launcher's files among the game's or the settings
/// within the game's reach, or that cannot be used.
fn check_data_folder(
    data: &Path,
    config: &Path,
    game: Option<&Path>,
) -> Result<(), DataFolderError> {
    let config_resolved = resolve(config);
    if data.starts_with(&config_resolved) || config_resolved.starts_with(data) {
        return Err(DataFolderError::OverlapsConfigFolder {
            data: data.to_owned(),
            config: config.to_owned(),
        });
    }
    if let Some(game) = game.and_then(|game| std::path::absolute(game).ok()) {
        let game_resolved = resolve(&game);
        if data == game_resolved {
            return Err(DataFolderError::IsGameFolder {
                path: data.to_owned(),
            });
        }
        if data.starts_with(&game_resolved) {
            return Err(DataFolderError::InsideGameFolder {
                data: data.to_owned(),
                game,
            });
        }
        if game_resolved.starts_with(data) {
            return Err(DataFolderError::ContainsGameFolder {
                data: data.to_owned(),
                game,
            });
        }
    }
    match fs::metadata(data) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(DataFolderError::NotAFolder {
            path: data.to_owned(),
        }),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(source) => Err(DataFolderError::Io {
            path: data.to_owned(),
            source,
        }),
    }
}

/// The path with every existing part canonical and the missing tail tidied, so that a link or a
/// `..` into the game folder counts as inside it.
fn resolve(path: &Path) -> PathBuf {
    let mut existing = path;
    while !existing.exists() {
        match existing.parent() {
            Some(parent) => existing = parent,
            None => return path.to_owned(),
        }
    }
    let mut resolved = fs::canonicalize(existing).unwrap_or_else(|_| existing.to_owned());
    if let Ok(rest) = path.strip_prefix(existing) {
        for component in rest.components() {
            match component {
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::CurDir => {}
                other => resolved.push(other),
            }
        }
    }
    #[cfg(windows)]
    let resolved = without_verbatim(resolved);
    resolved
}

/// Without the `\\?\` prefix `canonicalize` adds on Windows, which a window or a program of the
/// system would see; a verbatim path of another kind stays as it is.
#[cfg(windows)]
fn without_verbatim(path: PathBuf) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix = [
        u16::from(b'\\'),
        u16::from(b'\\'),
        u16::from(b'?'),
        u16::from(b'\\'),
    ];
    if !wide.starts_with(&prefix) {
        return path;
    }
    let rest = &wide[prefix.len()..];
    let unc = [
        u16::from(b'U'),
        u16::from(b'N'),
        u16::from(b'C'),
        u16::from(b'\\'),
    ];
    if rest.starts_with(&unc) {
        let mut plain = vec![u16::from(b'\\'), u16::from(b'\\')];
        plain.extend_from_slice(&rest[unc.len()..]);
        return PathBuf::from(OsString::from_wide(&plain));
    }
    if rest.get(1) == Some(&u16::from(b':')) {
        return PathBuf::from(OsString::from_wide(rest));
    }
    path
}

/// Whether a failed creation at `path` means a name is taken there already: Windows refuses a
/// name held by a folder with a permission error where Unix says it already exists.
pub(super) fn name_is_taken(path: &Path, error: &io::Error) -> bool {
    error.kind() == ErrorKind::AlreadyExists
        || (error.kind() == ErrorKind::PermissionDenied && fs::symlink_metadata(path).is_ok())
}

#[cfg(all(test, windows))]
mod tests {
    use super::without_verbatim;
    use std::path::PathBuf;

    #[test]
    fn canonical_paths_lose_the_verbatim_prefix() {
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\C:\Users\me\data")),
            PathBuf::from(r"C:\Users\me\data")
        );
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\UNC\server\share\sixstar")),
            PathBuf::from(r"\\server\share\sixstar")
        );
        let volume = PathBuf::from(r"\\?\Volume{1234}\sixstar");
        assert_eq!(without_verbatim(volume.clone()), volume);
    }
}
