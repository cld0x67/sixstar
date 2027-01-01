//! The settings file: what a person chose, kept across restarts.
//!
//! The file is written to a temporary file beside it, flushed, and renamed over the old one, so a
//! crash leaves either the old file or the new one and never a mixture or an empty file. A file
//! that cannot be read as settings gives the defaults, which turns the sandbox back on; the caller
//! moves it aside once it holds both folders. A setting a newer launcher adds, which this one does
//! not know, is kept through a save.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use super::sources::Sources;

pub(super) const FILE: &str = "settings.json";
const TEMP_FILE: &str = "settings.json.tmp";
const KEPT_SUFFIX: &str = ".unreadable";
const VERSION: u32 = 1;
/// The interface as designed, in percent.
const INTERFACE_SIZE: u16 = 100;
/// The smallest window size, in logical pixels at interface size 1, the settings keep.
pub const WINDOW_SIZE_MIN: u16 = 100;
/// The largest window size the settings keep, in logical pixels at interface size 1.
pub const WINDOW_SIZE_MAX: u16 = 20_000;
/// The entry of [`Settings::decisions`] that counts for every option; no option has this name.
const EVERY_OPTION: &str = "*";

/// One save at a time in this process, so two threads never share the temporary file.
static SAVE: Mutex<()> = Mutex::new(());

/// What the launcher remembers between starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is independent, and the flat record is what lets a newer launcher's settings survive a save"
)]
pub struct Settings {
    /// The settings format this launcher speaks; a newer file keeps its own number.
    version: u32,
    /// The game's folder, as the person picked it.
    #[serde(with = "optional_path_bytes", skip_serializing_if = "Option::is_none")]
    pub game_folder: Option<PathBuf>,
    /// The game's executable, as the person picked it.
    #[serde(with = "optional_path_bytes", skip_serializing_if = "Option::is_none")]
    pub game_exe: Option<PathBuf>,
    /// The chosen data folder; `None` uses the default under `$XDG_DATA_HOME`.
    #[serde(with = "optional_path_bytes", skip_serializing_if = "Option::is_none")]
    pub data_folder: Option<PathBuf>,
    /// Whether the game gets sound, through the launcher's own output.
    pub sound: bool,
    /// Whether the game sees the marked controllers.
    pub controllers: bool,
    /// Whether the game gets outgoing connections only.
    pub network: bool,
    /// Whether the game can record from the launcher's microphone device.
    pub microphone: bool,
    /// Folders the game may reach beside its own, each read-only unless marked writable.
    pub extra_folders: Vec<ExtraFolder>,
    /// Whether the game runs without the sandbox at all.
    pub sandbox_off: bool,
    /// Whether the person turned off SixStar's lists over variables, larp's settings and Proton
    /// builds; off by default, and an older settings file loads it off.
    pub lists_off: bool,
    /// Whether the person agreed to install mods listed by SixStar on Windows, where the game
    /// runs without a sandbox. Off by default, so an older settings file asks again before the
    /// first install.
    pub mods_agreed: bool,
    /// The chosen picture profile.
    pub profile: Profile,
    /// The profile's single switches the person changed by hand.
    pub profile_switches: BTreeMap<String, String>,
    /// How often the person decided about each option, by its name, and about all of them at once
    /// under [`EVERY_OPTION`]. Saving a preset takes a change out of `profile_switches` as taking
    /// it back does, and only the second is counted here.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub decisions: BTreeMap<String, u64>,
    /// Presets the person saved of their own, in the order they were saved.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub own_presets: Vec<OwnPreset>,
    /// The Proton build the game runs with.
    pub proton: Proton,
    /// Wayland driver options passed to Proton, by name and value.
    pub wayland_driver_options: BTreeMap<String, String>,
    /// Whether Proton's HDR output is on.
    pub hdr: bool,
    /// Whether Proton uses ntsync.
    pub ntsync: bool,
    /// Extra environment variables for the game, by name and value.
    pub extra_variables: BTreeMap<String, String>,
    /// Whether the launcher looks for updates once a day.
    pub daily_update_check: bool,
    /// How large the window draws its whole interface, in percent of its design.
    pub interface_size: u16,
    /// Whether the window opens maximized.
    pub start_maximized: bool,
    /// The size the person gave the window, at 100 % interface size, in logical pixels; `None`
    /// while no size was kept.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_window_size"
    )]
    pub window_size: Option<[u16; 2]>,
    /// The build Play starts, by its id in the signed list; `None` is larp's official release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Older launchers saved ids alone. Keep them without treating them as consent.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub warned_builds: BTreeSet<String>,
    /// The source the person confirmed for each build id.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "confirmed_sources"
    )]
    pub warned_sources: BTreeMap<String, crate::engine::builds::Source>,
    /// The source the person agreed to try for each build id, after the question about a build
    /// that is not for this computer.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "confirmed_sources"
    )]
    pub tried_sources: BTreeMap<String, crate::engine::builds::Source>,
    /// The versions of each build id that the person agreed to play although the list calls them
    /// broken.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "confirmed_sources"
    )]
    pub broken_builds: BTreeMap<String, BTreeSet<String>>,
    /// The builds the person added by their repository links, in the order added. An entry this
    /// version does not read keeps its place in the file as it is.
    #[serde(
        default,
        skip_serializing_if = "crate::engine::builds::OwnBuilds::is_empty"
    )]
    pub own_builds: crate::engine::builds::OwnBuilds,
    /// The addresses, list hosts and larp repository the person added.
    pub sources: Sources,
    /// A choice follows the resolved data folder, not the spelling in the picker.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    private_saves: Vec<PrivateSaves>,
    /// Choices opening the settings ended in memory because a delete removed their build's own
    /// set, while the settings file that named them may not have been saved since. They are
    /// never written; the store keeps its ended record while one is here.
    #[serde(skip)]
    ended_private_saves: Vec<PrivateSaves>,
    /// A turned-off choice's unknown fields, carried back when it is turned on again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    retired_private_saves: Vec<PrivateSaves>,
    pub automatic_backups: bool,
    /// The offer to bring another port over is answered: NO THANKS, or a finished BRING OVER.
    #[cfg(any(target_os = "linux", windows))]
    #[serde(default, skip_serializing_if = "is_false")]
    pub move_in_done: bool,
    /// The other ports BRING OVER took saves, mods or settings from, kept so that the clean-up
    /// still knows them when the port's own settings file is gone.
    #[cfg(any(target_os = "linux", windows))]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brought_over: Vec<crate::engine::move_in::Kept>,
    /// The data folder a launcher claimed last: one the person chose that is gone later lay on a
    /// drive that is not there, and is not made anew in its place.
    #[serde(with = "optional_path_bytes", skip_serializing_if = "Option::is_none")]
    pub(super) used_data_folder: Option<PathBuf>,
    /// Every other data folder a launcher claimed, kept for the same reason: choosing one of them
    /// again must not make it anew either.
    #[serde(with = "path_list_bytes", skip_serializing_if = "Vec::is_empty")]
    pub(super) earlier_data_folders: Vec<PathBuf>,
    /// Settings a newer launcher wrote; this one keeps them as they are.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            game_folder: None,
            game_exe: None,
            data_folder: None,
            sound: true,
            controllers: true,
            network: false,
            microphone: false,
            extra_folders: Vec::new(),
            sandbox_off: false,
            lists_off: false,
            mods_agreed: false,
            profile: Profile::automatic(),
            profile_switches: BTreeMap::new(),
            decisions: BTreeMap::new(),
            own_presets: Vec::new(),
            proton: Proton::tested(),
            wayland_driver_options: BTreeMap::new(),
            hdr: false,
            ntsync: true,
            extra_variables: BTreeMap::new(),
            daily_update_check: true,
            interface_size: INTERFACE_SIZE,
            start_maximized: false,
            window_size: None,
            build: None,
            warned_builds: BTreeSet::new(),
            warned_sources: BTreeMap::new(),
            tried_sources: BTreeMap::new(),
            broken_builds: BTreeMap::new(),
            own_builds: crate::engine::builds::OwnBuilds::default(),
            sources: Sources::default(),
            private_saves: Vec::new(),
            ended_private_saves: Vec::new(),
            retired_private_saves: Vec::new(),
            automatic_backups: true,
            #[cfg(any(target_os = "linux", windows))]
            move_in_done: false,
            #[cfg(any(target_os = "linux", windows))]
            brought_over: Vec::new(),
            used_data_folder: None,
            earlier_data_folders: Vec::new(),
            unknown: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PrivateSaves {
    #[serde(with = "path_bytes")]
    folder: PathBuf,
    title: u32,
    build: Option<String>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Settings {
    /// A missing choice, including an older settings file, means shared progress.
    pub fn uses_private_saves(&self, folder: &Path, title: u32) -> bool {
        let build = crate::engine::builds::saves_build_id(self, folder);
        self.uses_private_saves_for(folder, title, build.as_deref())
    }

    /// Whether private saves are chosen for `title` at `folder` by the build `build`.
    pub(crate) fn uses_private_saves_for(
        &self,
        folder: &Path,
        title: u32,
        build: Option<&str>,
    ) -> bool {
        let folder = super::resolve(folder);
        self.private_saves.iter().any(|choice| {
            super::resolve(&choice.folder) == folder
                && choice.title == title
                && choice.build.as_deref() == build
        })
    }

    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn has_private_saves(&self, folder: &Path) -> bool {
        let build = crate::engine::builds::saves_build_id(self, folder);
        let folder = super::resolve(folder);
        self.private_saves
            .iter()
            .any(|choice| super::resolve(&choice.folder) == folder && choice.build == build)
    }

    /// The titles and builds `folder` chose private saves for, or chose before a delete ended
    /// them in memory while the settings file may still name them.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn private_saves_in(&self, folder: &Path) -> Vec<(u32, Option<String>)> {
        let folder = super::resolve(folder);
        let mut choices: Vec<(u32, Option<String>)> = Vec::new();
        for choice in self.private_saves.iter().chain(&self.ended_private_saves) {
            if super::resolve(&choice.folder) == folder {
                let found = (choice.title, choice.build.clone());
                if !choices.contains(&found) {
                    choices.push(found);
                }
            }
        }
        choices
    }

    /// Deleting a build's own set ends its separate choice in this data folder: it plays the shared
    /// set again. The settings file writes no choice; the store's ended record stays until a
    /// settings file without the choice is read.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn end_private_saves(&mut self, folder: &Path, title: u32, build: Option<&str>) {
        let folder = super::resolve(folder);
        let matches = |old: &PrivateSaves| {
            super::resolve(&old.folder) == folder
                && old.title == title
                && old.build.as_deref() == build
        };
        let old = self.private_saves.iter().find(|old| matches(old)).cloned();
        self.choose_saves(&folder, title, build, false);
        if let Some(old) = old
            && !self.ended_private_saves.iter().any(|kept| kept == &old)
        {
            self.ended_private_saves.push(old);
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn choose_saves(
        &mut self,
        folder: &Path,
        title: u32,
        build: Option<&str>,
        private: bool,
    ) {
        let folder = super::resolve(folder);
        let matches = |old: &PrivateSaves| {
            super::resolve(&old.folder) == folder
                && old.title == title
                && old.build.as_deref() == build
        };
        let unknown = self
            .private_saves
            .iter()
            .chain(&self.retired_private_saves)
            .find(|old| matches(old))
            .map_or_default(|old| old.unknown.clone());
        self.private_saves.retain(|old| !matches(old));
        if private {
            self.ended_private_saves.retain(|old| !matches(old));
        }
        self.retired_private_saves.retain(|old| !matches(old));
        let build = build.map(str::to_owned);
        if private {
            self.private_saves.push(PrivateSaves {
                folder,
                title,
                build,
                unknown,
            });
        } else if !unknown.is_empty() {
            self.retired_private_saves.push(PrivateSaves {
                folder,
                title,
                build,
                unknown,
            });
        }
    }

    /// Reads the settings file. A missing file gives the defaults and writes nothing; a file that
    /// cannot be read as settings gives the defaults and the reason and is left where it is, for
    /// the caller to move aside once it holds both folders.
    pub fn load(config_folder: &Path) -> Loaded {
        let path = config_folder.join(FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Loaded {
                    settings: Self::default(),
                    unreadable: None,
                };
            }
            Err(error) => {
                return Loaded {
                    settings: Self::default(),
                    unreadable: Some(Unreadable::Io(error)),
                };
            }
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(settings) if settings.version >= VERSION => Loaded {
                settings,
                unreadable: None,
            },
            Ok(settings) => Loaded {
                settings: Self::default(),
                unreadable: Some(Unreadable::Version(settings.version)),
            },
            Err(error) => Loaded {
                settings: Self::default(),
                unreadable: Some(Unreadable::Format(error)),
            },
        }
    }

    /// Writes the settings file. Saves in this process take turns; other launchers are kept out by
    /// the claim on the config folder.
    pub fn save(&self, config_folder: &Path) -> Result<(), SaveError> {
        let _turn = SAVE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = config_folder.join(FILE);
        self.write(config_folder)
            .map_err(|source| SaveError::Io { path, source })
    }

    /// A folder left behind is still private even if an extra folder points back into it.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn other_data_folders(&self, current: &Path) -> Vec<PathBuf> {
        self.used_data_folder
            .iter()
            .chain(&self.earlier_data_folders)
            .filter(|folder| *folder != current)
            .cloned()
            .collect()
    }

    /// Whether a launcher has claimed this resolved data folder, so that it holds the person's
    /// files once it is there.
    pub(super) fn has_used(&self, data_folder: &Path) -> bool {
        self.used_data_folder.as_deref() == Some(data_folder)
            || self
                .earlier_data_folders
                .iter()
                .any(|used| used == data_folder)
    }

    /// Records the resolved data folder as claimed. Whether the record changed.
    pub(super) fn record_used(&mut self, data_folder: &Path) -> bool {
        if self.used_data_folder.as_deref() == Some(data_folder) {
            return false;
        }
        self.earlier_data_folders.retain(|used| used != data_folder);
        if let Some(before) = self.used_data_folder.replace(data_folder.to_owned()) {
            self.earlier_data_folders.push(before);
        }
        true
    }

    /// Sets one part of the window back to the values the launcher recommends. Whether anything
    /// changed.
    pub fn reset(&mut self, section: Section) -> bool {
        let before = self.clone();
        match section {
            Section::Front => {
                self.sound = true;
                self.controllers = true;
                self.network = false;
                self.microphone = false;
                self.profile = Profile::automatic();
                self.profile_switches.clear();
            }
            Section::Graphics => {
                if !matches!(self.profile, Profile::Automatic { .. }) {
                    self.profile = Profile::automatic();
                }
                self.profile_switches.clear();
            }
            Section::Folders => {
                self.data_folder = None;
                self.extra_folders.clear();
            }
            Section::Proton => {
                self.proton = Proton::tested();
                self.wayland_driver_options.clear();
                self.hdr = false;
                self.ntsync = true;
                self.extra_variables.clear();
            }
            Section::Updates => self.daily_update_check = true,
            Section::Advanced => {
                self.sandbox_off = false;
                self.lists_off = false;
            }
            Section::InterfaceSize => self.interface_size = INTERFACE_SIZE,
            Section::StartMaximized => self.start_maximized = false,
            Section::Sources => {
                self.sources.clear();
            }
        }
        if self.profile != before.profile || self.profile_switches != before.profile_switches {
            self.decided(EVERY_OPTION);
        }
        *self != before
    }

    /// Counts a decision of the person's about the option `name`: a change set or taken back on
    /// the page, one kept from the game, or one an import or the crash panel brought. Whoever
    /// changes `profile_switches` for one of these calls it.
    pub fn decided(&mut self, name: &str) {
        let count = self.decisions.entry(name.to_owned()).or_default();
        *count = count.saturating_add(1);
    }

    /// How often the person has decided about the option `name`, alone or with every other.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn decisions_on(&self, name: &str) -> u64 {
        [name, EVERY_OPTION]
            .into_iter()
            .filter_map(|name| self.decisions.get(name))
            .fold(0, |sum, count| sum.saturating_add(*count))
    }

    /// Takes over what a person sets on the pages of a window from the window's own copy, `window`.
    /// Every field stands here by name, so that a new one is taken or left on purpose.
    pub(crate) fn take_pages(&mut self, window: &Self) {
        let Self {
            // The front screen holds these.
            game_folder: _,
            game_exe: _,
            sound: _,
            controllers: _,
            network: _,
            microphone: _,
            // The Saves page writes these at once.
            private_saves: _,
            ended_private_saves: _,
            retired_private_saves: _,
            automatic_backups: _,
            // The settings file's own.
            version: _,
            window_size: _,
            used_data_folder: _,
            earlier_data_folders: _,
            unknown: _,
            data_folder,
            extra_folders,
            sandbox_off,
            lists_off,
            mods_agreed,
            profile,
            profile_switches,
            decisions,
            own_presets,
            proton,
            wayland_driver_options,
            hdr,
            ntsync,
            extra_variables,
            daily_update_check,
            interface_size,
            start_maximized,
            build,
            warned_builds,
            warned_sources,
            tried_sources,
            broken_builds,
            own_builds,
            sources,
            #[cfg(any(target_os = "linux", windows))]
            move_in_done,
            #[cfg(any(target_os = "linux", windows))]
            brought_over,
        } = window;
        self.data_folder.clone_from(data_folder);
        self.extra_folders.clone_from(extra_folders);
        self.sandbox_off = *sandbox_off;
        self.lists_off = *lists_off;
        self.mods_agreed = *mods_agreed;
        self.profile.clone_from(profile);
        self.profile_switches.clone_from(profile_switches);
        self.decisions.clone_from(decisions);
        self.own_presets.clone_from(own_presets);
        self.proton.clone_from(proton);
        self.wayland_driver_options
            .clone_from(wayland_driver_options);
        self.hdr = *hdr;
        self.ntsync = *ntsync;
        self.extra_variables.clone_from(extra_variables);
        self.daily_update_check = *daily_update_check;
        self.interface_size = *interface_size;
        self.start_maximized = *start_maximized;
        self.build.clone_from(build);
        self.warned_builds.clone_from(warned_builds);
        self.warned_sources.clone_from(warned_sources);
        self.tried_sources.clone_from(tried_sources);
        self.broken_builds.clone_from(broken_builds);
        self.own_builds.clone_from(own_builds);
        self.sources.clone_from(sources);
        #[cfg(any(target_os = "linux", windows))]
        {
            self.move_in_done = *move_in_done;
            self.brought_over.clone_from(brought_over);
        }
    }

    /// Moves the repository link of 0.1.0 (`sources.larp_repository` and `confirmed_larp`) into an
    /// own build, as every start that reads the settings does: the old fields leave the file on
    /// its next save. On Linux the entry is an own build with larp's rule and `bin/larp.exe`, its
    /// yes the old `confirmed_larp` when that names this repository's source, and the played
    /// build when no listed build was chosen; on Windows the entry is an own build that is not
    /// played and its yes does not count. A link 0.1.0 skipped is dropped.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn migrate_link(&mut self) {
        let link = self.sources.take_unknown("larp_repository");
        let confirmed = self.unknown.remove("confirmed_larp");
        let Some(link) = link.and_then(|value| value.as_str().map(str::to_owned)) else {
            return;
        };
        if !crate::engine::list::is_repository_link(&link) {
            return;
        }
        let Ok(build) = crate::engine::builds::larp_build(&link) else {
            return;
        };
        #[cfg(target_os = "linux")]
        let yes = confirmed
            .as_ref()
            .and_then(|value| {
                serde_json::from_value::<crate::engine::builds::Source>(value.clone()).ok()
            })
            .is_some_and(|source| source == crate::engine::builds::Source::of(&build));
        #[cfg(windows)]
        let yes = {
            let _ = &confirmed;
            false
        };
        let repository = build.repository;
        if let Some(entry) = crate::engine::builds::OwnBuild::migrated(&repository, yes) {
            self.own_builds.add_migrated(entry);
        }
        #[cfg(target_os = "linux")]
        if self.build.is_none()
            && let Some(id) = crate::engine::builds::own::id_of_repository(&repository)
        {
            self.build = Some(id);
        }
    }

    /// `file`, what the settings file holds by now, with what differs in these settings from `read`,
    /// what it held when they were read from it, on top: a window that waited for another one
    /// changes only what a person changed in it. The two game paths are one choice, and each entry
    /// of a list or a map is one.
    ///
    /// The data folder is the file's: a change of it is written there first. So is what only a
    /// launcher that holds the folders records.
    #[must_use]
    pub fn on_top_of(self, read: &Self, file: Self) -> Self {
        let game = (self.game_folder, self.game_exe);
        let game_read = (read.game_folder.clone(), read.game_exe.clone());
        let (game_folder, game_exe) = changed(game, &game_read, (file.game_folder, file.game_exe));
        Self {
            version: file.version,
            game_folder,
            game_exe,
            data_folder: file.data_folder,
            sound: changed(self.sound, &read.sound, file.sound),
            controllers: changed(self.controllers, &read.controllers, file.controllers),
            network: changed(self.network, &read.network, file.network),
            microphone: changed(self.microphone, &read.microphone, file.microphone),
            extra_folders: changed_folders(
                self.extra_folders,
                &read.extra_folders,
                file.extra_folders,
            ),
            sandbox_off: changed(self.sandbox_off, &read.sandbox_off, file.sandbox_off),
            lists_off: changed(self.lists_off, &read.lists_off, file.lists_off),
            mods_agreed: changed(self.mods_agreed, &read.mods_agreed, file.mods_agreed),
            profile: changed(self.profile, &read.profile, file.profile),
            profile_switches: changed_entries(
                self.profile_switches,
                &read.profile_switches,
                file.profile_switches,
            ),
            decisions: added_counts(self.decisions, &read.decisions, file.decisions),
            own_presets: changed(self.own_presets, &read.own_presets, file.own_presets),
            proton: changed(self.proton, &read.proton, file.proton),
            wayland_driver_options: changed_entries(
                self.wayland_driver_options,
                &read.wayland_driver_options,
                file.wayland_driver_options,
            ),
            hdr: changed(self.hdr, &read.hdr, file.hdr),
            ntsync: changed(self.ntsync, &read.ntsync, file.ntsync),
            extra_variables: changed_entries(
                self.extra_variables,
                &read.extra_variables,
                file.extra_variables,
            ),
            daily_update_check: changed(
                self.daily_update_check,
                &read.daily_update_check,
                file.daily_update_check,
            ),
            interface_size: changed(
                self.interface_size,
                &read.interface_size,
                file.interface_size,
            ),
            start_maximized: changed(
                self.start_maximized,
                &read.start_maximized,
                file.start_maximized,
            ),
            build: changed(self.build, &read.build, file.build),
            warned_builds: changed(self.warned_builds, &read.warned_builds, file.warned_builds),
            warned_sources: changed_entries(
                self.warned_sources,
                &read.warned_sources,
                file.warned_sources,
            ),
            tried_sources: changed_entries(
                self.tried_sources,
                &read.tried_sources,
                file.tried_sources,
            ),
            broken_builds: changed_entries(
                self.broken_builds,
                &read.broken_builds,
                file.broken_builds,
            ),
            own_builds: crate::engine::builds::OwnBuilds::on_top_of(
                self.own_builds,
                &read.own_builds,
                file.own_builds,
            ),
            sources: changed(self.sources, &read.sources, file.sources),
            #[cfg(any(target_os = "linux", windows))]
            move_in_done: changed(self.move_in_done, &read.move_in_done, file.move_in_done),
            #[cfg(any(target_os = "linux", windows))]
            brought_over: changed(self.brought_over, &read.brought_over, file.brought_over),
            private_saves: file.private_saves,
            ended_private_saves: file.ended_private_saves,
            retired_private_saves: file.retired_private_saves,
            automatic_backups: changed(
                self.automatic_backups,
                &read.automatic_backups,
                file.automatic_backups,
            ),
            window_size: file.window_size,
            used_data_folder: file.used_data_folder,
            earlier_data_folders: file.earlier_data_folders,
            unknown: file.unknown,
        }
    }

    fn write(&self, config_folder: &Path) -> io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(config_folder)?;
        close_to_others(config_folder)?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        bytes.push(b'\n');
        let temporary = config_folder.join(TEMP_FILE);
        let written = (|| -> io::Result<()> {
            // A link to a file of the person can have the name already: it is removed, never
            // opened.
            match fs::remove_file(&temporary) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                Ok(()) | Err(_) => {}
            }
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(&temporary)?;
            #[cfg(test)]
            fault::point("temporary")?;
            #[cfg(unix)]
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            // The file can have changed since these settings were read from it.
            if Self::load(config_folder).unreadable.is_some() {
                move_aside(config_folder)?;
            }
            #[cfg(test)]
            fault::point("rename")?;
            fs::rename(&temporary, config_folder.join(FILE))?;
            #[cfg(target_os = "linux")]
            File::open(config_folder)?.sync_all()?;
            // No way to flush a folder's own list of names exists on macOS or Windows; the file's
            // bytes are on the disk by now.
            Ok(())
        })();
        if written.is_err() {
            drop(fs::remove_file(&temporary));
        }
        written
    }
}

/// `mine` where it differs from what was `read`, else what the `file` says.
/// A switch at its default value is left out of the file.
#[cfg(any(target_os = "linux", windows))]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

fn changed<T: PartialEq>(mine: T, read: &T, file: T) -> T {
    if mine == *read { file } else { mine }
}

/// As [`changed`], entry by entry.
fn changed_entries<K: Ord, V: PartialEq>(
    mine: BTreeMap<K, V>,
    read: &BTreeMap<K, V>,
    mut file: BTreeMap<K, V>,
) -> BTreeMap<K, V> {
    file.retain(|key, _| mine.contains_key(key) || !read.contains_key(key));
    for (key, value) in mine {
        if read.get(&key) != Some(&value) {
            file.insert(key, value);
        }
    }
    file
}

/// A map of build ids to what the person confirmed, a source or versions. An entry of another form
/// is left out, and so is everything where the map itself is damaged: neither gives a yes, and the
/// rest of the file and its yeses stand.
fn confirmed_sources<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    deserializer: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    let Value::Object(raw) = Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(raw
        .into_iter()
        .filter_map(|(id, value)| Some((id, serde_json::from_value(value).ok()?)))
        .collect())
}

/// A window size from the settings: two whole numbers from [`WINDOW_SIZE_MIN`] to
/// [`WINDOW_SIZE_MAX`], anything else dropped alone and the rest of the file read.
fn read_window_size<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<[u16; 2]>, D::Error> {
    let Value::Array(values) = Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    let [width, height] = values.as_slice() else {
        return Ok(None);
    };
    let whole = |value: &Value| {
        u16::try_from(value.as_u64()?)
            .ok()
            .filter(|number| (WINDOW_SIZE_MIN..=WINDOW_SIZE_MAX).contains(number))
    };
    Ok(whole(width).zip(whole(height)).map(|(w, h)| [w, h]))
}

/// What was counted here since the file was `read`, on top of what the `file` counts by now: a count
/// never goes back.
fn added_counts(
    mine: BTreeMap<String, u64>,
    read: &BTreeMap<String, u64>,
    mut file: BTreeMap<String, u64>,
) -> BTreeMap<String, u64> {
    for (name, count) in mine {
        let added = count.saturating_sub(read.get(&name).copied().unwrap_or(0));
        if added > 0 {
            let counted = file.entry(name).or_default();
            *counted = counted.saturating_add(added);
        }
    }
    file
}

/// As [`changed`], folder by folder.
fn changed_folders(
    mine: Vec<ExtraFolder>,
    read: &[ExtraFolder],
    mut file: Vec<ExtraFolder>,
) -> Vec<ExtraFolder> {
    let names = |folders: &[ExtraFolder], path: &Path| folders.iter().any(|had| had.path == path);
    file.retain(|kept| names(&mine, &kept.path) || !names(read, &kept.path));
    for folder in mine {
        if read.contains(&folder) {
            continue;
        }
        match file.iter_mut().find(|kept| kept.path == folder.path) {
            Some(kept) => kept.writable = folder.writable,
            None => file.push(folder),
        }
    }
    file
}

/// One folder the game may reach beside its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtraFolder {
    #[serde(with = "path_bytes")]
    pub path: PathBuf,
    pub writable: bool,
    /// Fields a newer launcher wrote; this one keeps them as they are.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl ExtraFolder {
    pub fn new(path: PathBuf, writable: bool) -> Self {
        Self {
            path,
            writable,
            unknown: Map::new(),
        }
    }
}

impl Default for ExtraFolder {
    fn default() -> Self {
        Self::new(PathBuf::new(), false)
    }
}

/// A preset the person saved of their own: a name and the settings it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnPreset {
    /// The name the person gave it.
    pub name: String,
    /// Its settings, by setting name and value, as they were in effect when it was saved.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    /// Fields a newer launcher wrote inside the preset; this one keeps them as they are.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl OwnPreset {
    /// A preset named `name` with `settings`.
    pub fn new(name: String, settings: BTreeMap<String, String>) -> Self {
        Self {
            name,
            settings,
            unknown: Map::new(),
        }
    }
}

/// Whether a named profile holds a signed-list preset's id or an own preset's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedKind {
    /// The id of one of the signed list's presets.
    Listed,
    /// The name of a preset the person saved.
    Own,
}

/// The picture profile the game runs with.
// Written by hand so that an own preset is its own kind in the file, which a launcher of today
// keeps as a choice it does not know, while the variants stay the ones the window matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Profile {
    /// Chosen from the detected hardware.
    Automatic {
        /// Fields a newer launcher wrote inside the choice; this one keeps them as they are.
        unknown: Map<String, Value>,
    },
    /// A named profile: a signed-list preset id or an own preset's name, as `kind` says.
    Named {
        name: String,
        kind: NamedKind,
        /// Fields a newer launcher wrote inside the profile; this one keeps them as they are.
        unknown: Map<String, Value>,
    },
    /// A kind of choice only a newer launcher knows; a save keeps it as it is.
    Unknown {
        kind: String,
        /// Fields a newer launcher wrote inside the choice; this one keeps them as they are.
        unknown: Map<String, Value>,
    },
}

impl Profile {
    pub fn automatic() -> Self {
        Self::Automatic {
            unknown: Map::new(),
        }
    }

    pub fn named(name: String) -> Self {
        Self::Named {
            name,
            kind: NamedKind::Listed,
            unknown: Map::new(),
        }
    }

    pub fn own(name: String) -> Self {
        Self::Named {
            name,
            kind: NamedKind::Own,
            unknown: Map::new(),
        }
    }

    /// The signed-list preset id this choice names, when it chooses one of the list's presets.
    pub fn listed(&self) -> Option<&str> {
        match self {
            Self::Named {
                name,
                kind: NamedKind::Listed,
                ..
            } => Some(name),
            _ => None,
        }
    }

    /// The own preset name this choice names, when it chooses one of the person's own presets.
    pub fn own_name(&self) -> Option<&str> {
        match self {
            Self::Named {
                name,
                kind: NamedKind::Own,
                ..
            } => Some(name),
            _ => None,
        }
    }
}

impl Serialize for Profile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = Map::new();
        let (kind, name) = match self {
            Self::Automatic { unknown } => {
                fields.extend(unknown.clone());
                ("automatic", None)
            }
            Self::Named {
                name,
                kind,
                unknown,
            } => {
                fields.extend(unknown.clone());
                let kind = match kind {
                    NamedKind::Listed => "named",
                    NamedKind::Own => "own",
                };
                (kind, Some(name.as_str()))
            }
            Self::Unknown { kind, unknown } => {
                fields.extend(unknown.clone());
                (kind.as_str(), None)
            }
        };
        fields.insert("kind".to_owned(), Value::String(kind.to_owned()));
        if let Some(name) = name {
            fields.insert("name".to_owned(), Value::String(name.to_owned()));
        }
        fields.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut fields = Map::<String, Value>::deserialize(deserializer)?;
        let Some(Value::String(kind)) = fields.remove("kind") else {
            return Err(D::Error::custom("the profile has no kind"));
        };
        match kind.as_str() {
            "automatic" => Ok(Self::Automatic { unknown: fields }),
            "named" | "own" => {
                let Some(Value::String(name)) = fields.remove("name") else {
                    return Err(D::Error::custom("the profile has no name"));
                };
                Ok(Self::Named {
                    name,
                    kind: if kind == "own" {
                        NamedKind::Own
                    } else {
                        NamedKind::Listed
                    },
                    unknown: fields,
                })
            }
            _ => Ok(Self::Unknown {
                kind,
                unknown: fields,
            }),
        }
    }
}

/// The Proton build the game runs with.
// `expecting` ends the sentence of `Unreadable::Format`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    expecting = "the Proton choice is incomplete"
)]
pub enum Proton {
    /// The build the signed list names, which the launcher downloads itself.
    Tested {
        /// Fields a newer launcher wrote inside the choice; this one keeps them as they are.
        #[serde(flatten)]
        unknown: Map<String, Value>,
    },
    /// A GE-Proton already installed on this machine, at this path.
    Installed {
        #[serde(with = "path_bytes")]
        path: PathBuf,
        /// Fields a newer launcher wrote inside the choice; this one keeps them as they are.
        #[serde(flatten)]
        unknown: Map<String, Value>,
    },
    /// A kind of choice only a newer launcher knows; a save keeps it as it is.
    #[serde(untagged)]
    Unknown {
        #[serde(deserialize_with = "unknown_proton_kind")]
        kind: String,
        #[serde(flatten)]
        unknown: Map<String, Value>,
    },
}

impl Proton {
    pub fn tested() -> Self {
        Self::Tested {
            unknown: Map::new(),
        }
    }

    pub fn installed(path: PathBuf) -> Self {
        Self::Installed {
            path,
            unknown: Map::new(),
        }
    }
}

fn unknown_proton_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    unknown_kind(deserializer, &["tested", "installed"])
}

/// Reads a kind this launcher does not know. A known one only gets here when the rest of its
/// choice is broken, which makes the file unreadable.
fn unknown_kind<'de, D: Deserializer<'de>>(
    deserializer: D,
    known: &[&str],
) -> Result<String, D::Error> {
    let kind = String::deserialize(deserializer)?;
    if known.contains(&kind.as_str()) {
        return Err(D::Error::custom("the choice is incomplete"));
    }
    Ok(kind)
}

/// One part of the window, as "Back to recommended" resets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The front screen: the four switches, the profile and the switches changed by hand.
    Front,
    /// The Graphics page: the picture preset and the switches changed by hand.
    Graphics,
    /// The data folder and the extra folders.
    Folders,
    /// The Proton build, the driver options, HDR, ntsync and the extra variables.
    Proton,
    /// The daily update check.
    Updates,
    /// The switch that runs the game without the sandbox.
    Advanced,
    /// How large the window draws its interface.
    InterfaceSize,
    /// Whether the window opens maximized.
    StartMaximized,
    /// The addresses, list hosts and larp repository the person added.
    Sources,
}

/// What a load found: the settings, and why the file could not be read when it could not.
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    /// Set when the settings file cannot be read as settings; the file is still where it was.
    pub unreadable: Option<Unreadable>,
}

/// An unreadable settings file that was moved aside so a save cannot overwrite it.
#[derive(Debug)]
pub struct Recovered {
    /// Why the file could not be read as settings, as a sentence the window can show.
    pub reason: Unreadable,
    /// Where the file now sits beside `settings.json`.
    pub kept_as: PathBuf,
}

/// Why the settings file could not be read as settings.
#[derive(Debug, thiserror::Error)]
pub enum Unreadable {
    #[error("the settings file cannot be read: {0}")]
    Io(#[source] io::Error),
    #[error("the settings file does not hold settings: {0}")]
    Format(#[source] serde_json::Error),
    #[error("the settings file has version {0}, which this launcher cannot read")]
    Version(u32),
}

impl Unreadable {
    /// Whether another program keeps the file from being read, which says nothing against what
    /// the file holds.
    pub(crate) fn is_in_use(&self) -> bool {
        const SHARING_VIOLATION: i32 = 32;
        const LOCK_VIOLATION: i32 = 33;
        cfg!(windows)
            && matches!(self, Self::Io(error)
                if matches!(error.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION)))
    }
}

/// Why the settings file could not be written. The window shows the sentence.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("cannot write the settings file {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

/// Opens the config folder to its user alone, whoever made it; a missing one stays missing.
/// Windows needs no change of permissions: a folder under the person's profile is already theirs
/// alone.
pub(super) fn close_to_others(config_folder: &Path) -> io::Result<()> {
    match fs::metadata(config_folder) {
        Ok(metadata) if metadata.is_dir() => {
            #[cfg(unix)]
            fs::set_permissions(config_folder, fs::Permissions::from_mode(0o700))?;
            Ok(())
        }
        Ok(_) => Err(ErrorKind::NotADirectory.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Moves an unreadable settings file aside; the caller must have claimed both folders.
pub(super) fn recover(config_folder: &Path, reason: Unreadable) -> io::Result<Recovered> {
    move_aside(config_folder).map(|kept_as| Recovered { reason, kept_as })
}

fn move_aside(config_folder: &Path) -> io::Result<PathBuf> {
    let mut counter = 0;
    loop {
        let name = if counter == 0 {
            format!("{FILE}{KEPT_SUFFIX}")
        } else {
            format!("{FILE}{KEPT_SUFFIX}.{counter}")
        };
        let candidate = config_folder.join(name);
        if fs::symlink_metadata(&candidate).is_err() {
            #[cfg(test)]
            fault::point("aside")?;
            fs::rename(config_folder.join(FILE), &candidate)?;
            // A link keeps its target's mode: that file is the person's own. A file another user
            // owns refuses this; the closed config folder still hides it.
            #[cfg(unix)]
            drop(fs::symlink_metadata(&candidate).and_then(|metadata| {
                if metadata.is_symlink() {
                    return Ok(());
                }
                let mode = (metadata.permissions().mode() & 0o700) | 0o600;
                fs::set_permissions(&candidate, fs::Permissions::from_mode(mode))
            }));
            return Ok(candidate);
        }
        counter += 1;
    }
}

/// The bytes a path's field holds: on Unix the path's own bytes, on Windows its UTF-16 code
/// units, little endian, so no path is lost and a file of one system stays unreadable on the
/// other.
pub(crate) mod path_bytes {
    use super::{Deserialize, Deserializer, Path, PathBuf, Serializer};

    pub(crate) fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&encode(path))
    }

    #[cfg(unix)]
    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<PathBuf, D::Error> {
        Vec::<u8>::deserialize(deserializer).map(|bytes| decode(&bytes))
    }

    #[cfg(windows)]
    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<PathBuf, D::Error> {
        use serde::de::Error as _;
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        decode(&bytes).map_err(D::Error::custom)
    }

    #[cfg(unix)]
    pub(crate) fn encode(path: &Path) -> Vec<u8> {
        use super::OsStrExt as _;
        path.as_os_str().as_bytes().to_vec()
    }

    #[cfg(unix)]
    pub(crate) fn decode(bytes: &[u8]) -> PathBuf {
        use super::OsStringExt as _;
        PathBuf::from(super::OsString::from_vec(bytes.to_vec()))
    }

    #[cfg(windows)]
    pub(crate) fn encode(path: &Path) -> Vec<u8> {
        use super::OsStrExt as _;
        utf16_le_bytes(path.as_os_str().encode_wide())
    }

    #[cfg(windows)]
    pub(crate) fn decode(bytes: &[u8]) -> Result<PathBuf, &'static str> {
        use super::OsStringExt as _;
        if !bytes.len().is_multiple_of(2) {
            return Err("a path field has half a UTF-16 code unit");
        }
        let wide: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        Ok(PathBuf::from(super::OsString::from_wide(&wide)))
    }

    /// The bytes of `wide`, little endian, and back: the pair compiles on every system, so the
    /// tests pin it here too.
    #[cfg(any(windows, test))]
    pub(crate) fn utf16_le_bytes(wide: impl Iterator<Item = u16>) -> Vec<u8> {
        wide.flat_map(u16::to_le_bytes).collect()
    }
}

mod path_list_bytes {
    use super::{Deserialize, Deserializer, PathBuf, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        paths: &[PathBuf],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            paths
                .iter()
                .map(|path| Bytes(super::path_bytes::encode(path))),
        )
    }

    #[cfg(unix)]
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<PathBuf>, D::Error> {
        let paths = Vec::<Vec<u8>>::deserialize(deserializer)?;
        Ok(paths
            .iter()
            .map(|bytes| super::path_bytes::decode(bytes))
            .collect())
    }

    #[cfg(windows)]
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<PathBuf>, D::Error> {
        use serde::de::Error as _;
        let paths = Vec::<Vec<u8>>::deserialize(deserializer)?;
        paths
            .iter()
            .map(|bytes| super::path_bytes::decode(bytes).map_err(D::Error::custom))
            .collect()
    }

    struct Bytes(Vec<u8>);

    impl Serialize for Bytes {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_bytes(&self.0)
        }
    }
}

mod optional_path_bytes {
    use super::{Deserialize, Deserializer, PathBuf, Serialize, Serializer};

    #[expect(
        clippy::ref_option,
        reason = "serde's `with` module receives an Option field by reference"
    )]
    pub(super) fn serialize<S: Serializer>(
        path: &Option<PathBuf>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match path {
            Some(path) => serializer.serialize_some(&Bytes(super::path_bytes::encode(path))),
            None => serializer.serialize_none(),
        }
    }

    #[cfg(unix)]
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<PathBuf>, D::Error> {
        let bytes = Option::<Vec<u8>>::deserialize(deserializer)?;
        Ok(bytes.map(|bytes| super::path_bytes::decode(&bytes)))
    }

    #[cfg(windows)]
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<PathBuf>, D::Error> {
        use serde::de::Error as _;
        let bytes = Option::<Vec<u8>>::deserialize(deserializer)?;
        bytes
            .map(|bytes| super::path_bytes::decode(&bytes).map_err(D::Error::custom))
            .transpose()
    }

    struct Bytes(Vec<u8>);

    impl Serialize for Bytes {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_bytes(&self.0)
        }
    }
}

/// Lets an inline test make a step on the settings file fail: one of [`Settings::write`] once the
/// temporary file is made, to see the temporary removed and the first error kept, or the move
/// aside.
#[cfg(test)]
pub(crate) mod fault {
    use std::cell::RefCell;
    use std::io;

    type Act = Box<dyn FnOnce() -> io::Result<()>>;

    thread_local! {
        static AT: RefCell<Option<(&'static str, Act)>> = const { RefCell::new(None) };
    }

    /// Has `act` run once, when this thread reaches `step`.
    pub(crate) fn at(step: &'static str, act: impl FnOnce() -> io::Result<()> + 'static) {
        AT.with_borrow_mut(|at| *at = Some((step, Box::new(act))));
    }

    /// Runs the act waiting for `step`, which may set the next one; any other step passes.
    pub(super) fn point(step: &'static str) -> io::Result<()> {
        let act = AT.with_borrow_mut(|at| at.take_if(|(waiting, _)| *waiting == step));
        act.map_or(Ok(()), |(_, act)| act())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;

    use super::fault;
    use super::path_bytes::utf16_le_bytes;
    use super::{SaveError, Settings};

    /// A save that fails after its temporary file is made removes the temporary, keeps the
    /// settings file's bytes and returns the first error, also when the cleanup fails too.
    #[test]
    fn a_save_that_fails_after_the_temporary_is_made_removes_it_and_keeps_the_first_error() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let config = folder.path().join("config");
        let temporary = config.join("settings.json.tmp");
        for (step, cleanup_fails) in [("temporary", false), ("rename", false), ("rename", true)] {
            Settings::default()
                .save(&config)
                .expect("save the first settings");
            let before = fs::read(config.join("settings.json")).expect("read the saved settings");
            let changed = Settings {
                sound: false,
                ..Settings::default()
            };
            let at = temporary.clone();
            fault::at(step, move || {
                if cleanup_fails {
                    fs::remove_file(&at).expect("take the temporary away");
                    fs::create_dir_all(&at).expect("take the temporary name with a folder");
                    fs::write(at.join("in-the-way"), "a file").expect("keep it a folder");
                }
                Err(ErrorKind::StorageFull.into())
            });
            let error = changed.save(&config).expect_err("the save fails");
            assert!(
                matches!(
                    &error,
                    SaveError::Io { source, .. } if source.kind() == ErrorKind::StorageFull
                ),
                "{step}, cleanup fails: {cleanup_fails}: {error:?}"
            );
            assert_eq!(
                fs::read(config.join("settings.json")).expect("the stored settings"),
                before,
                "{step}: the settings file changed"
            );
            if cleanup_fails {
                fs::remove_dir_all(&temporary).expect("free the temporary name");
            } else {
                assert!(!temporary.exists(), "{step}: the temporary stayed behind");
            }
            assert_eq!(Settings::load(&config).settings, Settings::default());
        }
    }

    /// The yes to installing listed mods on Windows lives in the settings file: an older file
    /// without it reads as not asked yet, and a yes survives a save and a fresh read.
    #[test]
    fn the_mod_install_yes_survives_a_restart_and_an_older_file_has_not_asked_yet() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let config = folder.path().join("config");
        fs::create_dir_all(&config).expect("make the config folder");
        let older: serde_json::Value =
            serde_json::to_value(Settings::default()).expect("the defaults");
        let mut older = older.as_object().expect("the settings' keys").clone();
        older.remove("mods_agreed");
        fs::write(
            config.join("settings.json"),
            serde_json::Value::Object(older).to_string(),
        )
        .expect("write the older settings");
        assert!(!Settings::load(&config).settings.mods_agreed);

        let agreed = Settings {
            mods_agreed: true,
            ..Settings::default()
        };
        agreed.save(&config).expect("save the yes");
        assert!(Settings::load(&config).settings.mods_agreed);
        let on_top = agreed.on_top_of(&Settings::default(), Settings::default());
        assert!(on_top.mods_agreed);
    }

    /// Every UTF-16 code unit round-trips through the bytes, a surrogate half and an astral pair
    /// included, and the bytes are little endian.
    #[test]
    fn utf16_code_units_round_trip_as_little_endian_bytes() {
        let wide = [0x0041, 0x00e9, 0xd83d, 0xde00, 0xffff, 0x0000];
        let bytes = utf16_le_bytes(wide.iter().copied());
        assert_eq!(
            bytes,
            [
                0x41, 0x00, 0xe9, 0x00, 0x3d, 0xd8, 0x00, 0xde, 0xff, 0xff, 0x00, 0x00
            ]
        );
        let back: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        assert_eq!(back, wide);
    }
}
