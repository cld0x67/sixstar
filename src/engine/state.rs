//! The data folder, the settings and the run logs.
//!
//! The launcher keeps two kinds of files apart. The config folder holds the settings, which are
//! the launcher's trust state: the game's sandbox never mounts it. The data folder holds the
//! downloaded tools, run logs, `game/` and the save store. A private run sees only its selected
//! set in the store, with shared progress hidden inside `game/`.
//!
//! Nothing is written into a data folder before [`State::judge`] has judged it against the game
//! folder and the game exe chosen at that moment, each on its own, and claimed it: that call alone
//! makes the [`DataFolder`] that the setup, fetch, run-log and launcher-download writers take, and
//! the launcher joins and starts reach the folder through paths those writers returned.

mod folders;
pub mod history;
mod instance;
mod log;
mod settings;
mod sources;

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use folders::{FolderError, Folders};
pub use instance::{Answering, ask};
pub use log::{LogError, PastRun, RunLog, log_tail, past_runs};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use settings::fault as settings_fault;
pub(crate) use settings::optional_path_bytes;
pub(crate) use settings::path_bytes;
pub use settings::{
    ExtraFolder, Loaded, NamedKind, OwnPreset, Profile, Proton, Recovered, SaveError, Section,
    Settings, Unreadable, WINDOW_SIZE_MAX, WINDOW_SIZE_MIN,
};
pub use sources::{SourceError, SourcePart, Sources};

/// The launcher's files for one run: the settings, the folders and the claims on them.
#[derive(Debug)]
pub struct State {
    settings: Settings,
    recovered: Option<Recovered>,
    config: PathBuf,
    data: PathBuf,
    /// Whether `data` is the folder the person chose, fixed at open like `data` itself.
    custom_data: bool,
    _config_claim: instance::ConfigClaim,
    /// Held from the first judgement the data folder passed on: the first write into it.
    data_claim: Option<Arc<instance::DataClaim>>,
}

/// A data folder judged against the game folder and the game exe chosen at that moment, each on
/// its own, and claimed for this launcher. Only [`State::judge`] makes one; the setup, fetch,
/// run-log and launcher-download writers take one, while `find::join::join` and `launch::start`
/// take paths reached only from a `Ready` and a `RunLog` those writers returned. The claim lasts
/// while any copy of it does.
#[derive(Debug, Clone)]
pub struct DataFolder {
    path: PathBuf,
    claim: Arc<instance::DataClaim>,
    #[cfg(target_os = "linux")]
    against: Arc<Against>,
    /// The mark of [`Self::mark_setup`], let go with the last copy of this judgement.
    #[cfg(any(target_os = "linux", windows))]
    setup: Arc<std::sync::OnceLock<Arc<fs::File>>>,
}

/// What a data folder was judged against.
#[cfg(target_os = "linux")]
#[derive(Debug)]
struct Against {
    config: PathBuf,
    game_folder: PathBuf,
    game_exe: PathBuf,
}

impl DataFolder {
    /// The judged data folder, resolved.
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn save_turn(&self) -> io::Result<Arc<std::sync::atomic::AtomicBool>> {
        self.claim.verify(&self.path)?;
        Ok(Arc::clone(&self.claim.saving))
    }

    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn verify_save_root(&self, root: (u64, u64)) -> io::Result<()> {
        if self.claim.root != root {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.claim.verify(&self.path)
    }

    /// Shows other launchers that this one gets a game ready, as [`super::launch::holder`] tells
    /// them, from now until the last copy of this judgement is gone. A Play keeps one until its game
    /// has ended, so nothing in between looks as if nobody played.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn mark_setup(&self) -> io::Result<()> {
        let mut known = self
            .claim
            .setup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mark = match known.upgrade() {
            Some(mark) => mark,
            None => {
                let mark = super::launch::lock::mark_setup(&self.path)?
                    .ok_or(ErrorKind::WouldBlock)
                    .map(Arc::new)?;
                *known = Arc::downgrade(&mark);
                mark
            }
        };
        self.setup.get_or_init(|| mark);
        Ok(())
    }

    /// A move followed by a new folder at the old name does not transfer the claim.
    #[cfg(target_os = "linux")]
    pub(crate) fn check_location(&self) -> io::Result<()> {
        self.claim.verify(&self.path)
    }

    /// Whether a link in the data folder may lead to `place`, a folder without links on its way: it
    /// is neither the game's nor one the game may write, and shows nothing of the settings or the
    /// stored saves. A drive that also holds the game is fine.
    #[cfg(target_os = "linux")]
    pub(crate) fn may_lead_to(&self, place: &Path) -> bool {
        let Against {
            config,
            game_folder,
            game_exe,
        } = &*self.against;
        let writable = self.path.join("game");
        let in_the_game = places(game_folder)
            .iter()
            .any(|folder| place.starts_with(folder))
            || places(game_exe)
                .iter()
                .any(|exe| exe.parent() == Some(place));
        check_config(place, config).is_ok()
            && !in_the_game
            && !place.starts_with(&writable)
            && !place.starts_with(self.path.join("save-store"))
            && !writable.starts_with(place)
    }

    /// Whether `folder`, resolved as data folders are, is the claimed one.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn is_at(&self, folder: &Path) -> bool {
        self.path == resolve(folder)
    }
}

impl State {
    /// Claims the config folder, reads the settings and refuses a data folder that cannot be used,
    /// in or around a game path chosen so far, or held by another launcher. Nothing is written into
    /// the data folder, not even the folder or its lock file: only [`State::judge`] claims it, which
    /// a start with both game paths chosen calls at once.
    ///
    /// A missing settings file stays missing until [`State::save`], and an unreadable one is moved
    /// aside only once the config folder is claimed, so a refused start writes no settings file
    /// (on Windows and macOS the config claim is a lock file in the config folder, so it makes
    /// that folder and may leave its lock file there). A settings file that another program is
    /// using, or that cannot be moved aside, refuses the start and stays as it is: a state on the
    /// defaults would save them over it. A config folder that is there is opened to its user alone
    /// before the settings are read, because its mode can also keep this user out of them. A
    /// config folder another launcher is closing is waited for a short, bounded time
    /// before the start is refused as in use, so a relaunched launcher opens at once. A build's
    /// own set that a delete removed in a stop before the settings were saved leaves its record in
    /// the store, and opening ends that build's separate choice in the settings it hands out
    /// without writing the settings file: the store keeps its record until settings that no
    /// longer hold the choice were saved.
    pub fn open(folders: Folders) -> Result<Self, StartError> {
        Self::open_holding(folders, None, None)
    }

    /// Like [`State::open`], with a data claim this launcher already holds for the chosen folder,
    /// as its running job does: the folder counts as this launcher's, not another launcher's. And
    /// with a window's answering end, which answers second starts while the settings are held.
    pub fn open_holding(
        folders: Folders,
        held: Option<&DataFolder>,
        answering: Option<&Answering>,
    ) -> Result<Self, StartError> {
        let Folders {
            config,
            data: default_data,
        } = folders;
        let config_claim = instance::ConfigClaim::acquire(&config, answering)?;
        settings::close_to_others(&config).map_err(|source| StartError::ConfigFolder {
            path: config.clone(),
            source,
        })?;
        #[cfg(any(target_os = "linux", windows))]
        let mut loaded = Settings::load(&config);
        #[cfg(any(target_os = "linux", windows))]
        loaded.settings.migrate_link();
        #[cfg(not(any(target_os = "linux", windows)))]
        let loaded = Settings::load(&config);
        let settings_held = || StartError::SettingsHeld {
            path: config.join(settings::FILE),
        };
        // Before the data folder is judged, which only the defaults name here.
        if loaded
            .unreadable
            .as_ref()
            .is_some_and(Unreadable::is_in_use)
        {
            return Err(settings_held());
        }
        let custom_data = loaded.settings.data_folder.is_some();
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
        check_config(&data, &config)?;
        // Against what is chosen so far: a folder in or around one of the game's paths is refused
        // before the other one is chosen, and before anything is written.
        check_game(
            &data,
            loaded.settings.game_folder.as_deref(),
            loaded.settings.game_exe.as_deref(),
        )?;
        check_folder(&data)?;
        refuse_gone(&loaded.settings, &data, custom_data)?;
        let data_claim = held
            .filter(|held| held.path == data)
            .map(|held| Arc::clone(&held.claim));
        if data_claim.is_none() && instance::held_by_another(&data) {
            return Err(StartError::DataInUse { path: data });
        }
        // A delete of a build's own set that stopped before the caller saved the settings keeps
        // its record in the store: end that choice in the settings this opening hands out,
        // without writing the settings file, so the build plays the shared set and an unwritable
        // settings folder stops no start.
        #[cfg(any(target_os = "linux", windows))]
        let _ = crate::engine::saves::end_deleted_private_saves(&data, &mut loaded.settings);
        let recovered = loaded
            .unreadable
            .map(|reason| settings::recover(&config, reason))
            .transpose()
            .map_err(|_still_in_place| settings_held())?;
        Ok(Self {
            settings: loaded.settings,
            recovered,
            config,
            data,
            custom_data,
            _config_claim: config_claim,
            data_claim,
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// Judges the data folder against the game folder and the game exe the settings name now,
    /// each on its own, and claims it the first time it passes. The claim and its record in the
    /// settings file are the first things written for it.
    ///
    /// # Errors
    ///
    /// [`StartError::GameNotChosen`] while either path is missing, a [`DataFolderError`] for a
    /// folder in or around the game's files or one that cannot be used, [`StartError::DataInUse`]
    /// when another launcher holds it, and [`StartError::Unrecorded`] when the settings file cannot
    /// name it as used. Nothing is written into the data folder after any of these.
    pub fn judge(&mut self) -> Result<DataFolder, StartError> {
        self.judge_with_links(|source, second| fs::hard_link(source, second), true)
    }

    /// Judges the data folder and claims it as [`Self::judge`] does, without writing its used
    /// record into the settings file: a bench run leaves the person's settings as they were.
    /// A chosen data folder must already be recorded there as used by normal play; the default
    /// folder is claimed without one.
    ///
    /// # Errors
    ///
    /// As [`Self::judge`], except that a chosen data folder the settings do not record as used
    /// gives [`StartError::NotUsed`], and the settings file is not recorded and cannot be
    /// unrecorded.
    pub fn judge_keeping_settings(&mut self) -> Result<DataFolder, StartError> {
        self.judge_with_links(|source, second| fs::hard_link(source, second), false)
    }

    /// Refuses a chosen data folder normal play has not recorded as used, which a bench run may
    /// not claim: the bench keeps the settings file as it was and so cannot add the record that
    /// the missing-drive refusal later reads. The default folder needs no record.
    ///
    /// # Errors
    ///
    /// [`StartError::NotUsed`] when the person chose a data folder the settings do not record as
    /// used.
    pub fn check_bench_folder(&self) -> Result<(), StartError> {
        if self.custom_data && !self.settings.has_used(&self.data) {
            return Err(StartError::NotUsed {
                path: self.data.clone(),
            });
        }
        Ok(())
    }

    fn judge_with_links(
        &mut self,
        link: impl Fn(&Path, &Path) -> io::Result<()> + Copy,
        record: bool,
    ) -> Result<DataFolder, StartError> {
        let (Some(game_folder), Some(game_exe)) =
            (&self.settings.game_folder, &self.settings.game_exe)
        else {
            return Err(StartError::GameNotChosen);
        };
        check_config(&self.data, &self.config)?;
        check_game(&self.data, Some(game_folder), Some(game_exe))?;
        check_folder(&self.data)?;
        refuse_gone(&self.settings, &self.data, self.custom_data)?;
        if !record {
            self.check_bench_folder()?;
        }
        #[cfg(target_os = "linux")]
        let against = Arc::new(Against {
            config: self.config.clone(),
            game_folder: game_folder.clone(),
            game_exe: game_exe.clone(),
        });
        let claim = match &self.data_claim {
            Some(claim) => Arc::clone(claim),
            None => {
                let before = (
                    self.settings.used_data_folder.clone(),
                    self.settings.earlier_data_folders.clone(),
                );
                // Written before the folder is: a start that finds it gone later must know that it
                // held the person's files.
                let recorded = record && self.settings.record_used(&self.data);
                if recorded && let Err(error) = self.save() {
                    self.restore_used(before);
                    return Err(StartError::Unrecorded(error));
                }
                let claim = match instance::DataClaim::acquire_with(&self.data, link) {
                    Ok(claim) => Arc::new(claim),
                    Err(error) => {
                        // Nothing was written into the folder: it is not one the launcher used.
                        if recorded {
                            self.restore_used(before);
                            drop(self.save());
                        }
                        return Err(error);
                    }
                };
                // What a kill left of a build's install, update or removal is cleared or put
                // back as the next opening of this data folder.
                #[cfg(windows)]
                {
                    crate::engine::builds::recover(&self.data);
                }
                self.data_claim = Some(Arc::clone(&claim));
                claim
            }
        };
        Ok(DataFolder {
            path: self.data.clone(),
            claim,
            #[cfg(target_os = "linux")]
            against,
            #[cfg(any(target_os = "linux", windows))]
            setup: Arc::default(),
        })
    }

    /// Whether the data folder is claimed, which only a judgement it passed does.
    pub fn is_claimed(&self) -> bool {
        self.data_claim.is_some()
    }

    /// Whether another launcher holds the data folder now. A folder this window claimed is its
    /// own, not another's; only reads, as [`Self::open`] does.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn data_held_by_another(&self) -> bool {
        !self.is_claimed() && instance::held_by_another(&self.data)
    }

    /// Puts the used record back as it was before a claim that failed.
    fn restore_used(&mut self, before: (Option<PathBuf>, Vec<PathBuf>)) {
        self.settings.used_data_folder = before.0;
        self.settings.earlier_data_folders = before.1;
    }

    /// Writes the settings file; the launcher holds the only copy, so a crash never splits it. The
    /// file names the data folders a launcher claimed as this one holds them, so that a later start
    /// does not make one anew once it is gone.
    pub fn save(&self) -> Result<(), SaveError> {
        self.settings.save(&self.config)
    }

    /// The reason the old settings file was unreadable and where it was kept, when it happened.
    pub fn recovered(&self) -> Option<&Recovered> {
        self.recovered.as_ref()
    }

    /// The data folder this run uses, after the person's choice and the defaults: to show and to
    /// read. Writing into it takes a [`DataFolder`] from [`State::judge`].
    pub fn data_folder(&self) -> &Path {
        &self.data
    }
}

/// Why a data folder cannot be used.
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
        "the data folder {} is the game exe {} or lies in its place: choose another data folder",
        data.display(),
        exe.display()
    )]
    InsideGameExe { data: PathBuf, exe: PathBuf },
    #[error(
        "the data folder {} contains the game exe {}: choose another data folder or move the game",
        data.display(),
        exe.display()
    )]
    ContainsGameExe { data: PathBuf, exe: PathBuf },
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
    #[error(
        "the data folder {} holds a colon, which Proton's container cannot be given: choose \
         another data folder",
        path.display()
    )]
    Colon { path: PathBuf },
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
    /// The settings file was neither read as settings nor moved aside.
    // PLACEHOLDER(copy)
    #[error(
        "cannot read the settings file {}: another program may be using it; try again in a moment",
        path.display()
    )]
    SettingsHeld { path: PathBuf },
    /// The data folder is judged against both game paths, and one of them is not chosen yet.
    #[error("the game folder and the game exe must be chosen before the data folder is used")]
    GameNotChosen,
    /// The settings file could not name the data folder as used, so it is not claimed.
    #[error("the data folder is not used: {0}")]
    Unrecorded(#[source] SaveError),
    /// A bench run's chosen data folder that normal play has never recorded: the bench keeps the
    /// settings file as it was and does not claim a folder it cannot record.
    #[error(
        "the data folder {} has not been used for normal play: use the folder for normal play first",
        path.display()
    )]
    NotUsed { path: PathBuf },
}

/// Refuses a resolved folder that would put the settings within the game's reach.
fn check_config(data: &Path, config: &Path) -> Result<(), DataFolderError> {
    let config_resolved = resolve(config);
    if data.starts_with(&config_resolved) || config_resolved.starts_with(data) {
        return Err(DataFolderError::OverlapsConfigFolder {
            data: data.to_owned(),
            config: config.to_owned(),
        });
    }
    Ok(())
}

/// Refuses a resolved folder that cannot be used. Only reads: the claim's own check makes and
/// removes a file once the folder may be written.
fn check_folder(data: &Path) -> Result<(), DataFolderError> {
    #[cfg(target_os = "linux")]
    crate::engine::find::colon(data)
        .map_err(|refused| DataFolderError::Colon { path: refused.path })?;
    match fs::metadata(data) {
        Ok(metadata) if metadata.is_dir() => {
            // std has no write-access query on Windows: there the claim's own check answers.
            #[cfg(unix)]
            if let Err(rustix::io::Errno::ACCESS | rustix::io::Errno::ROFS) =
                rustix::fs::access(data, rustix::fs::Access::WRITE_OK)
            {
                return Err(DataFolderError::NotWritable {
                    path: data.to_owned(),
                });
            }
            Ok(())
        }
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

/// Refuses a resolved data folder at, in or around the game folder, and one at, in or around the
/// game exe, each judged on its own: an exe inside the data folder is refused wherever the game
/// folder lies. Each path counts both as spelled, its last link not followed, and as resolved; a
/// path not chosen yet refuses nothing.
fn check_game(
    data: &Path,
    game_folder: Option<&Path>,
    game_exe: Option<&Path>,
) -> Result<(), DataFolderError> {
    for (game, game_folder) in game_folder
        .into_iter()
        .flat_map(|folder| places(folder).into_iter().map(move |game| (game, folder)))
    {
        if data == game {
            return Err(DataFolderError::IsGameFolder {
                path: data.to_owned(),
            });
        }
        if data.starts_with(&game) {
            return Err(DataFolderError::InsideGameFolder {
                data: data.to_owned(),
                game: game_folder.to_owned(),
            });
        }
        if game.starts_with(data) {
            return Err(DataFolderError::ContainsGameFolder {
                data: data.to_owned(),
                game: game_folder.to_owned(),
            });
        }
    }
    for (exe, game_exe) in game_exe
        .into_iter()
        .flat_map(|exe| places(exe).into_iter().map(move |place| (place, exe)))
    {
        if data.starts_with(&exe) {
            return Err(DataFolderError::InsideGameExe {
                data: data.to_owned(),
                exe: game_exe.to_owned(),
            });
        }
        if exe.starts_with(data) {
            return Err(DataFolderError::ContainsGameExe {
                data: data.to_owned(),
                exe: game_exe.to_owned(),
            });
        }
    }
    Ok(())
}

/// Where a game path lies: its own place, a link in that place left as it is, and where it leads.
fn places(path: &Path) -> Vec<PathBuf> {
    let Ok(path) = std::path::absolute(path) else {
        return Vec::new();
    };
    let own = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolve(parent).join(name),
        _ => resolve(&path),
    };
    let resolved = resolve(&path);
    if own == resolved {
        vec![own]
    } else {
        vec![own, resolved]
    }
}

/// Refuses a chosen data folder that a launcher claimed before and that has lost its lock file: it
/// lies on a drive that is not mounted, and made anew it would lie on the disk under the mount
/// point, without the saves. The default folder is made anew.
fn refuse_gone(settings: &Settings, data: &Path, custom: bool) -> Result<(), DataFolderError> {
    if custom && settings.has_used(data) && !instance::was_claimed(data) {
        return Err(DataFolderError::Io {
            path: data.to_owned(),
            source: io::Error::new(
                ErrorKind::NotFound,
                "the data folder used before is empty or gone: its drive may not be there",
            ),
        });
    }
    Ok(())
}

/// The path with every existing part canonical and the missing tail tidied, so that a link or a
/// `..` into the game folder counts as inside it.
pub(crate) fn resolve(path: &Path) -> PathBuf {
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
pub(super) fn without_verbatim(path: PathBuf) -> PathBuf {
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

/// What the tests of Windows' long paths share: a data folder of a chosen length, and a child
/// process run with Windows' long paths turned off.
#[cfg(all(test, windows))]
pub(crate) mod long_paths {
    use std::env;
    use std::fs::OpenOptions;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// A root under `base` whose data folder, `<root>\data`, has `data_len` characters.
    pub(crate) fn long_root(base: &Path, data_len: usize) -> PathBuf {
        // The data folder is `<root>\data`, and every name pushed adds its separator too.
        let mut root = base.to_owned();
        let mut need = data_len
            .checked_sub("\\data".len() + root.as_os_str().len())
            .expect("the data folder is long enough to hold the base path");
        while need > 0 {
            // A name takes its separator and at least one letter, so take one letter less when
            // one character would be left after it.
            let mut take = (need - 1).min(40);
            if need - take - 1 == 1 {
                take -= 1;
            }
            root.push("d".repeat(take));
            need -= take + 1;
        }
        root
    }

    /// Sets Windows' long-path setting to `value` in the registry; false where that cannot be done.
    fn set_long_paths(value: u32) -> bool {
        Command::new("reg")
            .args(["add", r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem"])
            .args(["/v", "LongPathsEnabled", "/t", "REG_DWORD", "/d"])
            .arg(value.to_string())
            .arg("/f")
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Windows' long-path setting as the registry holds it; `None` where it cannot be read.
    fn long_paths_enabled() -> Option<u32> {
        let output = Command::new("reg")
            .args(["query", r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem"])
            .args(["/v", "LongPathsEnabled"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        let word = text
            .lines()
            .find(|line| line.contains("LongPathsEnabled"))?
            .split_whitespace()
            .last()?;
        u32::from_str_radix(word.trim_start_matches("0x"), 16).ok()
    }

    /// Runs the test `child`, named by its path in the test binary, in a child process with
    /// Windows' long paths turned off and puts the setting back afterwards: `Some` whether it
    /// passed, `None` where the setting could not be turned off. Tests take turns through a lock
    /// file, as the setting is the computer's.
    pub(crate) fn child_without_long_paths(child: &str) -> Option<bool> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(env::temp_dir().join("sixstar-long-paths.lock"))
            .expect("the long-path lock file");
        lock.lock().expect("the long-path lock");
        let prior = long_paths_enabled();
        if prior == Some(1) && !set_long_paths(0) {
            return None;
        }
        let status = Command::new(env::current_exe().expect("this test binary"))
            .args([child, "--exact", "--ignored", "--nocapture"])
            .status();
        if prior == Some(1) {
            assert!(set_long_paths(1), "the long-path setting goes back");
        }
        Some(status.expect("the child test runs").success())
    }
}
