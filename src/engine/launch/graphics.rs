//! larp's own settings files: the values SixStar gives larp by file before every start, the record
//! of what those files held, and the changes a game leaves in them.
//!
//! The three files lie in the title's folder of the save set that starts: `settings.ini`,
//! `menu_style.ini` and `controls.ini`, the last named to larp by `LARP_CONTROLS_INI`. Only the
//! lines of the offered options change; every other byte stays, including comments, unknown keys,
//! line ends, the encoding and its mark. Each file is replaced whole, by a new file beside it and
//! one rename, and no link is followed. The record lies in the data folder outside every folder the
//! game can write.

mod fs;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::lock::GameLock;
use crate::engine::list::{
    ALLOWED, Allowed, DefaultValue, Destination, F10, Overrides, Place, Setting, custom_text,
    custom_valid, row_named,
};
use crate::engine::state::Settings;

const SETTINGS_FILE: &str = "settings.ini";
const MENU_FILE: &str = "menu_style.ini";
const CONTROLS_FILE: &str = "controls.ini";
const RECORD_FILE: &str = "graphics.json";
const SETTINGS_TEMP: &str = "settings.ini.new";
const MENU_TEMP: &str = "menu_style.ini.new";
const CONTROLS_TEMP: &str = "controls.ini.new";
const RECORD_TEMP: &str = "graphics.json.new";
/// A larp settings file, or the record, up to this size is read; one over it refuses the start.
const LIMIT: u64 = 1 << 20;
/// larp's word for its own default in `settings.ini`, and for no line in the other two files.
const DEFAULT: &str = "default";
/// Recorded for a value changed in the game that a later start happened to want. It is no value of
/// any option, so whatever the file holds then counts as changed until the person answers.
const UNANSWERED: &str = "(unanswered)";

/// A reason the start refuses, found while the files were read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) path: PathBuf,
    pub(super) reason: String,
}

impl Failure {
    pub(super) fn new(path: impl AsRef<Path>, reason: impl Into<String>) -> Self {
        Self {
            path: path.as_ref().to_owned(),
            reason: reason.into(),
        }
    }
}

/// Why the graphics files could not be read, kept or restored.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A game of this data folder runs; keep and restore wait until it ends.
    #[error("a game of this data folder runs already")]
    Busy,
    /// A link, a folder or the disk in the way.
    #[error("cannot use {}: {reason}", path.display())]
    File { path: PathBuf, reason: String },
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        Self::File {
            path: failure.path,
            reason: failure.reason,
        }
    }
}

/// One of larp's files a start plans, with what `print-start` lists for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The file's name inside its folder.
    pub name: &'static str,
    /// The temporary name the file is made under beside it.
    pub temp: &'static str,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    /// larp's key and the value the file gives it, in the table's order.
    pub values: Vec<(String, String)>,
    /// What the file held when the plan read it, or `None` when it was not there: a file or the
    /// record that is no longer this refuses the start, and one whose bytes equal it is not
    /// written.
    before: Option<Vec<u8>>,
}

/// What a start writes for larp's settings files before larp runs, and what it refuses instead.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Planned {
    /// The three files, in the order `settings.ini`, `menu_style.ini`, `controls.ini`.
    pub files: Vec<Written>,
    /// The record written after them.
    pub record: Option<Written>,
    /// The record written before the first file changes, naming each line from before and the
    /// line that comes; a start stopped before its final record is recognised by it.
    pub pending: Option<Written>,
    /// Why the start refuses instead of writing.
    pub refuse: Option<Refusal>,
}

/// One offered option whose value in larp's files is neither what SixStar recorded nor what it
/// gives now: a change made in the game's menu or left by another save set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The option's name in the table, and the key of the person's change saved for it.
    pub name: &'static str,
    /// larp's F10 key of the option.
    pub key: &'static str,
    /// larp's F10 label of the option.
    pub label: &'static str,
    /// The value SixStar gives, or `default` where it sets none.
    pub sixstar: String,
    /// The value in larp's file; its default choice where the line is missing in `menu_style.ini`
    /// or `controls.ini`, and `default` where it is missing in `settings.ini`.
    pub file: String,
    /// For a line the table lacks: the section of larp's files it belongs to and its key. A table
    /// option leaves `name`, `key` and `label` empty here.
    pub custom: Option<(Destination, String)>,
}

/// The values SixStar itself gives larp through its files, for the card and larp's executable as
/// the setup installed it: the frame rate cap 60; on Linux, an AMD card whose larp folder holds
/// its FSR loader also gets upscaler `fsr` and upscaler mode `balanced`; on Windows, DualSense
/// adaptive triggers and button icons start as the launcher's own variables started them.
#[must_use]
#[cfg(target_os = "linux")]
pub fn own_defaults(
    card: Option<&crate::engine::hardware::Card>,
    larp_exe: &Path,
) -> Vec<(&'static str, &'static str)> {
    let mut defaults = fixed_defaults().to_vec();
    if let Some(card) = card
        && card.maker == crate::engine::hardware::Maker::Amd
    {
        let larp_bin = larp_exe.parent().unwrap_or(larp_exe);
        if larp_bin
            .join("fsr")
            .join("amd_fidelityfx_loader_dx12.dll")
            .is_file()
        {
            defaults.push(("LARP_UPSCALER", "fsr"));
            defaults.push(("LARP_UPSCALER_SCALE", "balanced"));
        }
    }
    defaults
}

/// [`own_defaults`] for the larp the setup prepared for `files` in `data_folder`, found where
/// `setup::prepare_parts` and `setup::larp` put it: the folder of links for the official release
/// (`tools/.setup/larp/<larp version>+<SDL3 version>/bin`), or the maker's prepared folder for a
/// build. Only the fixed defaults when that folder has no FSR loader there.
#[must_use]
#[cfg(target_os = "linux")]
pub fn own_defaults_for(
    data_folder: &Path,
    card: Option<&crate::engine::hardware::Card>,
    files: &crate::engine::setup::Files,
) -> Vec<(&'static str, &'static str)> {
    let Some(card) = card.filter(|card| card.maker == crate::engine::hardware::Maker::Amd) else {
        return fixed_defaults().to_vec();
    };
    let Ok(tools) = crate::engine::mods::Tools::find(data_folder) else {
        return fixed_defaults().to_vec();
    };
    let larp_bin = match &files.build {
        Some(build) => crate::engine::builds::prepared_folder(tools.path(), build.source)
            .join(&build.version)
            .join(build.executable.parent().unwrap_or_else(|| Path::new(""))),
        None => tools
            .path()
            .join(".setup")
            .join(&files.larp.name)
            .join(format!("{}+{}", files.larp.version, files.sdl3.version))
            .join("bin"),
    };
    own_defaults(Some(card), &larp_bin.join("larp.exe"))
}

/// [`own_defaults`] for the next start from `data_folder` with `settings`, for the window's
/// Graphics page and question, which hold no prepared start: the start's files are those
/// `builds::start_files` gives, the one function every start asks, so the larp of a person's
/// repository link is read where it is installed. The fixed defaults when the list names no
/// files for this computer or the link's larp cannot start here.
#[must_use]
#[cfg(target_os = "linux")]
pub fn own_defaults_of(
    data_folder: &Path,
    card: Option<&crate::engine::hardware::Card>,
    settings: &Settings,
    updates: &crate::engine::update::Updates,
) -> Vec<(&'static str, &'static str)> {
    let Some(card) = card.filter(|card| card.maker == crate::engine::hardware::Maker::Amd) else {
        return fixed_defaults().to_vec();
    };
    match crate::engine::builds::start_files(updates, Some(card), settings, data_folder) {
        Ok(files) => own_defaults_for(data_folder, Some(card), &files),
        Err(_) => fixed_defaults().to_vec(),
    }
}

/// The values SixStar itself gives larp through its files on Windows: the frame rate cap 60,
/// DualSense adaptive triggers on and button icons auto, as the launcher's own variables gave
/// them before they went by file.
#[must_use]
#[cfg(windows)]
pub fn own_defaults(
    card: Option<&crate::engine::hardware::Card>,
    larp_exe: &Path,
) -> Vec<(&'static str, &'static str)> {
    let _ = (card, larp_exe);
    fixed_defaults().to_vec()
}

fn fixed_defaults() -> &'static [(&'static str, &'static str)] {
    #[cfg(target_os = "linux")]
    {
        &[("LARP_FRAME_RATE", "60")]
    }
    #[cfg(windows)]
    {
        &[
            ("LARP_FRAME_RATE", "60"),
            ("ds_triggers", "1"),
            ("prompts", "auto"),
        ]
    }
}

/// The save set the next start uses, and the values the start gives larp: the interface the window
/// calls without knowing larp's files.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    data_folder: &'a Path,
    saves_root: &'a Path,
    title_id: u32,
    settings: &'a Settings,
    preset: &'a [Setting],
    own: &'a [(&'static str, &'static str)],
}

impl<'a> Target<'a> {
    /// The save set whose title folder is `saves_root/<title_id:08X>`: as `Saves::root` and
    /// `Saves::id` give them for the next start. `preset` holds the preset's settings and the
    /// person's single changes, merged as `launch::plan` gets them.
    #[must_use]
    pub fn new(
        data_folder: &'a Path,
        saves_root: &'a Path,
        title_id: u32,
        settings: &'a Settings,
        preset: &'a [Setting],
    ) -> Self {
        Self {
            data_folder,
            saves_root,
            title_id,
            settings,
            preset,
            own: &[],
        }
    }

    /// Adds the values SixStar gives larp for this card and larp's executable beyond the fixed
    /// ones, as [`own_defaults`] gives them.
    #[must_use]
    pub fn with_own(mut self, own: &'a [(&'static str, &'static str)]) -> Self {
        self.own = own;
        self
    }

    /// The options whose values in larp's files are open changes, in the table's order.
    ///
    /// # Errors
    ///
    /// An [`Error::File`] when a link, a folder or the disk is in the way of reading them.
    pub fn open_changes(&self) -> Result<Vec<Change>, Error> {
        let layout = self.layout()?;
        let (files, record) = read_reconciled(&layout, self.data_folder).map_err(Error::from)?;
        let own = self.own_list();
        let mut changes: Vec<Change> = classify(&files, &record, self.settings, self.preset, &own)
            .into_iter()
            .filter_map(|state| state.open)
            .collect();
        let overrides = Overrides::of(self.settings);
        for state in custom_states(&files, &record, overrides, self.preset) {
            if let Some(change) = state.open {
                changes.push(change);
            }
        }
        Ok(changes)
    }

    /// Keeps each changed value the table takes as the person's single change and records the
    /// files as they are for every other option. Returns the changes to save in
    /// `Settings::profile_switches`; the caller saves the settings and then calls
    /// [`Target::record_files`], and until then a changed option the table takes stays open, so a
    /// crash before that asks again rather than losing the value.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] while a game runs, or an [`Error::File`] when the files or the record
    /// cannot be read or written.
    pub fn keep(&self) -> Result<BTreeMap<String, String>, Error> {
        let layout = self.layout()?;
        let _lock = self.game_lock()?;
        let (files, record) = read_reconciled(&layout, self.data_folder).map_err(Error::from)?;
        let own = self.own_list();
        let overrides = Overrides::of(self.settings);
        let states = classify(&files, &record, self.settings, self.preset, &own);
        let customs = custom_states(&files, &record, overrides, self.preset);
        let mut changes = BTreeMap::new();
        let mut entries = record.entries.clone();
        let mut originals = record.originals.clone();
        let mut free = record.free.clone();
        for state in &states {
            match &state.action {
                Action::Open => {
                    if let Some(change) = &state.open
                        && let Some(value) = kept_value(state.allowed, &change.file, overrides)
                    {
                        changes.insert(state.allowed.name.to_owned(), value);
                        continue;
                    }
                    entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    free.remove(state.allowed.name);
                    originals.remove(state.allowed.name);
                }
                Action::LeftAlone | Action::Keep | Action::Write(_) | Action::Launch(_) => {
                    if !state.keep_record {
                        entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    }
                }
                Action::ReleaseFree => {}
            }
        }
        for state in &customs {
            if state.action != CustomAction::Open {
                continue;
            }
            match state.file.as_deref() {
                Some(value) if custom_valid(state.section, &state.key, value) => {
                    changes.insert(state.name.clone(), value.to_owned());
                }
                Some(value) => {
                    entries.insert(state.name.clone(), value.to_owned());
                }
                None => {
                    entries.remove(&state.name);
                    originals.remove(&state.name);
                }
            }
        }
        write_record(
            &layout,
            self.data_folder,
            &record,
            &entries,
            &originals,
            &free,
        )?;
        Ok(changes)
    }

    /// Records the files as they are now: the value of every offered option as larp's files hold
    /// it. Called once the settings with the kept single changes are saved, so a value whose save
    /// failed never enters the record as a settled value. An option in `answered` is recorded as
    /// the person's answer to the changed-in-game question; every other option whose file already
    /// held SixStar's value while the record held another keeps the record's old entry, so that
    /// going back to an earlier preset asks instead of overwriting the game's value.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] while a game runs, or an [`Error::File`] when the files or the record
    /// cannot be read or written.
    pub fn record_files(&self, answered: &BTreeSet<String>) -> Result<(), Error> {
        let layout = self.layout()?;
        let _lock = self.game_lock()?;
        let (files, record) = read_reconciled(&layout, self.data_folder).map_err(Error::from)?;
        let own = self.own_list();
        let overrides = Overrides::of(self.settings);
        let states = classify(&files, &record, self.settings, self.preset, &own);
        let customs = custom_states(&files, &record, overrides, self.preset);
        let mut entries = record.entries.clone();
        let mut originals = record.originals.clone();
        let mut free = record.free.clone();
        for state in &states {
            if state.keep_record && !answered.contains(state.allowed.name) {
                continue;
            }
            entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
            if answered.contains(state.allowed.name) {
                free.remove(state.allowed.name);
                originals.remove(state.allowed.name);
            }
        }
        for state in &customs {
            if !answered.contains(&state.name) {
                continue;
            }
            match state.file.as_deref() {
                Some(value) => {
                    entries.insert(state.name.clone(), value.to_owned());
                }
                None => {
                    entries.remove(&state.name);
                }
            }
        }
        write_record(
            &layout,
            self.data_folder,
            &record,
            &entries,
            &originals,
            &free,
        )?;
        Ok(())
    }

    /// Records the file's value of the one option `name` as settled, so that the next start gives
    /// larp SixStar's value over it: the person asked for that value by name.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] while a game runs, or an [`Error::File`] when the files or the record
    /// cannot be read or written.
    pub fn settle(&self, name: &str) -> Result<(), Error> {
        let layout = self.layout()?;
        let _lock = self.game_lock()?;
        let (files, record) = read_reconciled(&layout, self.data_folder).map_err(Error::from)?;
        let own = self.own_list();
        let mut entries = record.entries.clone();
        let mut originals = record.originals.clone();
        let mut free = record.free.clone();
        for state in classify(&files, &record, self.settings, self.preset, &own) {
            if state.allowed.name == name {
                entries.insert(name.to_owned(), state.file_value);
                free.remove(name);
                originals.remove(name);
            }
        }
        write_record(
            &layout,
            self.data_folder,
            &record,
            &entries,
            &originals,
            &free,
        )?;
        Ok(())
    }

    /// Writes SixStar's values over every open change and records the files as they then stand.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] while a game runs, or an [`Error::File`] when the files or the record
    /// cannot be read or written.
    pub fn restore(&self) -> Result<(), Error> {
        let layout = self.layout()?;
        let _lock = self.game_lock()?;
        let (mut files, mut record) =
            read_snapshot(&layout, self.data_folder).map_err(Error::from)?;
        let reconciled = !record.pending.is_empty();
        reconcile_pending(&files, &mut record);
        let original = files.clone();
        let defaults = Defaults::of(&files);
        let own = self.own_list();
        let overrides = Overrides::of(self.settings);
        let states = classify(&files, &record, self.settings, self.preset, &own);
        let customs = custom_states(&files, &record, overrides, self.preset);
        let any_open = states.iter().any(|state| state.action == Action::Open)
            || customs
                .iter()
                .any(|state| state.action == CustomAction::Open);
        if !any_open {
            if reconciled {
                write_record(
                    &layout,
                    self.data_folder,
                    &record,
                    &record.entries,
                    &record.originals,
                    &record.free,
                )?;
            }
            return Ok(());
        }
        let mut entries = record.entries.clone();
        let mut originals = record.originals.clone();
        let mut free = record.free.clone();
        for state in &states {
            match &state.action {
                Action::Open => {
                    let Some(f10) = &state.allowed.f10 else {
                        continue;
                    };
                    let written = match &state.effective {
                        Some(effective)
                            if effective != DEFAULT && f10.write(effective).is_none() =>
                        {
                            (state.allowed.place == Place::File
                                && overrides
                                    .setting(state.allowed.name, effective, None)
                                    .is_ok())
                            .then(|| effective.clone())
                        }
                        Some(effective) if effective != DEFAULT => Some(effective.clone()),
                        Some(_) | None => Some(DEFAULT.to_owned()),
                    };
                    if let Some(value) = written {
                        apply_write(&mut files, state.allowed, &value, overrides);
                        let free_write = value != DEFAULT
                            && state.allowed.place == Place::File
                            && f10.write(&value).is_none();
                        if free_write {
                            free.insert(state.allowed.name.to_owned());
                        } else {
                            free.remove(state.allowed.name);
                            originals.remove(state.allowed.name);
                        }
                        entries.insert(
                            state.allowed.name.to_owned(),
                            record_value(f10, &defaults, &value),
                        );
                    } else {
                        entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    }
                }
                Action::LeftAlone
                | Action::Keep
                | Action::Write(_)
                | Action::Launch(_)
                | Action::ReleaseFree => {
                    if !state.keep_record {
                        entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    }
                }
            }
        }
        for state in &customs {
            if state.action != CustomAction::Open {
                continue;
            }
            let Some(effective) = &state.effective else {
                continue;
            };
            files
                .file_mut(state.section)
                .set_custom(state.section, &state.key, effective);
            entries.insert(state.name.clone(), effective.clone());
        }
        let mut written_files = Vec::new();
        let pairs = [
            (Kind::Settings, &files.settings, &original.settings),
            (Kind::Menu, &files.menu, &original.menu),
            (Kind::Controls, &files.controls, &original.controls),
        ];
        for (kind, now, before) in pairs {
            written_files.push(Written {
                name: kind.file_name(),
                temp: kind.temp_name(),
                path: layout.folder.join(kind.file_name()),
                bytes: now.bytes(),
                values: Vec::new(),
                before: before.original.clone(),
            });
        }
        let record_bytes = record.bytes(&entries, &originals, &free, &BTreeMap::new());
        let planned = Planned {
            files: written_files,
            record: Some(Written {
                name: RECORD_FILE,
                temp: RECORD_TEMP,
                path: layout.record_dir.join(RECORD_FILE),
                bytes: record_bytes,
                values: Vec::new(),
                before: record.original.clone(),
            }),
            pending: None,
            refuse: None,
        };
        commit(&planned, self.data_folder)?;
        Ok(())
    }

    fn layout(&self) -> Result<Layout, Error> {
        Layout::new(self.data_folder, self.saves_root, self.title_id).map_err(Error::from)
    }

    /// The game lock of the data folder: [`Error::Busy`] while a game runs.
    fn game_lock(&self) -> Result<GameLock, Error> {
        match GameLock::take(self.data_folder).map_err(|source| Error::File {
            path: self.data_folder.join(super::lock::FILE),
            reason: source.to_string(),
        })? {
            Some(lock) => Ok(lock),
            None => Err(Error::Busy),
        }
    }

    fn own_list(&self) -> Vec<(&'static str, &'static str)> {
        let mut own = fixed_defaults().to_vec();
        own.extend_from_slice(self.own);
        own
    }
}

/// What `prepare` decided for a start: the files to write, and the F10 options whose values go by
/// variable or argument.
pub(super) struct Prepared {
    pub(super) planned: Planned,
    pub(super) routes: BTreeMap<&'static str, Place>,
}

/// Plans larp's files for a start. Reads the files and the record, and writes nothing.
pub(super) fn prepare(
    data_folder: &Path,
    saves_root: &Path,
    title_id: u32,
    settings: &Settings,
    preset: &[Setting],
    own: &[(&'static str, &'static str)],
) -> Prepared {
    match prepare_inner(data_folder, saves_root, title_id, settings, preset, own) {
        Ok(prepared) => prepared,
        Err(failure) => Prepared {
            planned: Planned {
                files: Vec::new(),
                record: None,
                pending: None,
                refuse: Some(Refusal {
                    path: failure.path,
                    reason: failure.reason,
                }),
            },
            routes: BTreeMap::new(),
        },
    }
}

fn prepare_inner(
    data_folder: &Path,
    saves_root: &Path,
    title_id: u32,
    settings: &Settings,
    preset: &[Setting],
    own: &[(&'static str, &'static str)],
) -> Result<Prepared, Failure> {
    let layout = Layout::new(data_folder, saves_root, title_id)?;
    let (mut files, mut record) = read_snapshot(&layout, data_folder)?;
    reconcile_pending(&files, &mut record);
    let defaults = Defaults::of(&files);
    let overrides = Overrides::of(settings);
    let states = classify(&files, &record, settings, preset, own);
    let old_entries = record.entries.clone();
    let old_originals = record.originals.clone();
    let old_free = record.free.clone();
    let mut entries = record.entries.clone();
    let mut originals = record.originals.clone();
    let mut free = record.free.clone();
    let mut pending: BTreeMap<String, Pending> = BTreeMap::new();
    let mut routes = BTreeMap::new();
    let mut listed: [Vec<(String, String)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for state in &states {
        let allowed = state.allowed;
        let name = allowed.name;
        let Some(f10) = &allowed.f10 else {
            continue;
        };
        let mut answer_unanswered = false;
        match &state.action {
            Action::Open => {}
            Action::LeftAlone | Action::Keep => {
                if !state.keep_record {
                    entries.insert(name.to_owned(), state.file_value.clone());
                }
                answer_unanswered = state.keep_record;
            }
            Action::Launch(place) => {
                routes.insert(name, *place);
                if !state.keep_record {
                    entries.insert(name.to_owned(), state.file_value.clone());
                }
                answer_unanswered = state.keep_record;
            }
            Action::Write(value) => {
                let before_observed = files.value_of(f10);
                let was_owned = record.entries.contains_key(name);
                let was_free = record.free.contains(name);
                let free_write = value != DEFAULT
                    && allowed.place == Place::File
                    && f10.write(value).is_none()
                    && overrides.setting(name, value, None).is_ok();
                // A line the person's file already holds with this free value is not SixStar's to
                // write or to record: with the switch off, SixStar leaves it where it was.
                if free_write
                    && !was_owned
                    && before_observed.as_deref() == Some(canonical_file(f10, value).as_str())
                {
                    listed[kind_index(f10.saved)].push((f10.key.to_owned(), value.clone()));
                    continue;
                }
                apply_write(&mut files, allowed, value, overrides);
                let after_observed = files.value_of(f10);
                if free_write {
                    free.insert(name.to_owned());
                    if !was_owned {
                        match &before_observed {
                            Some(old) => {
                                originals.insert(name.to_owned(), old.clone());
                            }
                            None => {
                                originals.remove(name);
                            }
                        }
                    } else if !was_free {
                        originals.remove(name);
                    }
                } else {
                    free.remove(name);
                    originals.remove(name);
                }
                let record_after = if state.keep_record {
                    UNANSWERED.to_owned()
                } else {
                    record_value(f10, &defaults, value)
                };
                entries.insert(name.to_owned(), record_after.clone());
                if before_observed != after_observed {
                    pending.insert(
                        name.to_owned(),
                        Pending {
                            before: before_observed,
                            after: after_observed,
                            action: PendingAction::Set,
                            free: free_write,
                            original: if free_write {
                                originals.get(name).cloned()
                            } else {
                                None
                            },
                            record: Some(record_after),
                        },
                    );
                }
                if let Some(text) = written_text(f10, value) {
                    listed[kind_index(f10.saved)].push((f10.key.to_owned(), text));
                } else if value != DEFAULT
                    && allowed.place == Place::File
                    && overrides.setting(name, value, None).is_ok()
                {
                    listed[kind_index(f10.saved)].push((f10.key.to_owned(), value.clone()));
                }
            }
            Action::ReleaseFree => {
                let before = files.value_of(f10);
                let recorded = record.entries.get(name).cloned().unwrap_or_default();
                if before.as_deref() != Some(recorded.as_str()) {
                    // The line already sits at larp's default: end ownership without changing it.
                    let value = release_record(f10, &defaults, before);
                    entries.insert(name.to_owned(), value);
                    originals.remove(name);
                    free.remove(name);
                } else if let Some(old) = originals.get(name).cloned() {
                    restore_value(&mut files, allowed, f10, &old);
                    let after = files.value_of(f10);
                    entries.remove(name);
                    originals.remove(name);
                    free.remove(name);
                    if before != after {
                        pending.insert(
                            name.to_owned(),
                            Pending {
                                before,
                                after,
                                action: PendingAction::Restore,
                                free: false,
                                original: None,
                                record: None,
                            },
                        );
                    }
                } else {
                    apply_write(&mut files, allowed, DEFAULT, overrides);
                    let after = files.value_of(f10);
                    let value = release_record(f10, &defaults, after.clone());
                    entries.insert(name.to_owned(), value.clone());
                    originals.remove(name);
                    free.remove(name);
                    if before != after {
                        pending.insert(
                            name.to_owned(),
                            Pending {
                                before,
                                after,
                                action: PendingAction::Release,
                                free: false,
                                original: None,
                                record: Some(value),
                            },
                        );
                    }
                    if let Some(text) = written_text(f10, DEFAULT) {
                        listed[kind_index(f10.saved)].push((f10.key.to_owned(), text));
                    }
                }
            }
        }
        if answer_unanswered {
            entries.insert(name.to_owned(), UNANSWERED.to_owned());
        }
    }
    // Keys the table lacks that the lists switch let through: written under their section as
    // typed, after any table option, and recorded so a later start with the switch off puts back
    // a line SixStar wrote and the game left as it was.
    let customs = custom_states(&files, &record, overrides, preset);
    for state in &customs {
        match &state.action {
            CustomAction::Open | CustomAction::LeftAlone => {}
            CustomAction::ReleaseUntouched => {
                entries.remove(&state.name);
                originals.remove(&state.name);
            }
            CustomAction::Unchanged => {
                if let Some(value) = &state.effective {
                    listed[kind_index(state.section)].push((state.key.clone(), value.clone()));
                }
            }
            CustomAction::KeepUnanswered => {
                entries.insert(state.name.clone(), UNANSWERED.to_owned());
                if let Some(value) = &state.effective {
                    listed[kind_index(state.section)].push((state.key.clone(), value.clone()));
                }
            }
            CustomAction::Write(value) => {
                let before = files
                    .file(state.section)
                    .custom_value(state.section, &state.key);
                files
                    .file_mut(state.section)
                    .set_custom(state.section, &state.key, value);
                let after = files
                    .file(state.section)
                    .custom_value(state.section, &state.key);
                if state.recorded.is_none() {
                    match &before {
                        Some(old) => {
                            originals.insert(state.name.clone(), old.clone());
                        }
                        None => {
                            originals.remove(&state.name);
                        }
                    }
                }
                entries.insert(state.name.clone(), value.clone());
                if before != after {
                    pending.insert(
                        state.name.clone(),
                        Pending {
                            before,
                            after,
                            action: PendingAction::Set,
                            free: false,
                            original: originals.get(&state.name).cloned(),
                            record: Some(value.clone()),
                        },
                    );
                }
                listed[kind_index(state.section)].push((state.key.clone(), value.clone()));
            }
            CustomAction::Restore(old) => {
                let before = files
                    .file(state.section)
                    .custom_value(state.section, &state.key);
                files
                    .file_mut(state.section)
                    .set_custom(state.section, &state.key, old);
                let after = files
                    .file(state.section)
                    .custom_value(state.section, &state.key);
                entries.remove(&state.name);
                originals.remove(&state.name);
                if before != after {
                    pending.insert(
                        state.name.clone(),
                        Pending {
                            before,
                            after,
                            action: PendingAction::Restore,
                            free: false,
                            original: None,
                            record: None,
                        },
                    );
                }
            }
            CustomAction::Remove => {
                let before = files
                    .file(state.section)
                    .custom_value(state.section, &state.key);
                if let Some(value) = before.as_deref() {
                    files
                        .file_mut(state.section)
                        .remove_custom(state.section, &state.key, value);
                }
                let after = files
                    .file(state.section)
                    .custom_value(state.section, &state.key);
                entries.remove(&state.name);
                originals.remove(&state.name);
                if before != after {
                    pending.insert(
                        state.name.clone(),
                        Pending {
                            before,
                            after,
                            action: PendingAction::Release,
                            free: false,
                            original: None,
                            record: None,
                        },
                    );
                }
            }
        }
    }
    let record_bytes = record.bytes(&entries, &originals, &free, &BTreeMap::new());
    let pending_written = (!pending.is_empty()).then(|| Written {
        name: RECORD_FILE,
        temp: RECORD_TEMP,
        path: layout.record_dir.join(RECORD_FILE),
        bytes: record.bytes(&old_entries, &old_originals, &old_free, &pending),
        values: Vec::new(),
        before: record.original.clone(),
    });
    let mut files_out = Vec::new();
    for kind in [Kind::Settings, Kind::Menu, Kind::Controls] {
        let index = match kind {
            Kind::Settings => 0,
            Kind::Menu => 1,
            Kind::Controls => 2,
        };
        let text = match kind {
            Kind::Settings => &files.settings,
            Kind::Menu => &files.menu,
            Kind::Controls => &files.controls,
        };
        files_out.push(Written {
            name: kind.file_name(),
            temp: kind.temp_name(),
            path: layout.folder.join(kind.file_name()),
            bytes: text.bytes(),
            values: std::mem::take(&mut listed[index]),
            before: text.original.clone(),
        });
    }
    Ok(Prepared {
        planned: Planned {
            files: files_out,
            record: Some(Written {
                name: RECORD_FILE,
                temp: RECORD_TEMP,
                path: layout.record_dir.join(RECORD_FILE),
                bytes: record_bytes,
                values: Vec::new(),
                before: record.original,
            }),
            pending: pending_written,
            refuse: None,
        },
        routes,
    })
}

/// Writes what `prepare` planned: the record naming the lines about to change, then the three
/// files, then the record again. Called inside `launch::start` after the game lock is held, and by
/// `restore`. A file or record that is no longer what the plan read refuses the start before
/// anything is written, and one whose bytes would stay the same is not written; a file that would
/// be empty is not created.
pub(super) fn commit(planned: &Planned, data_folder: &Path) -> Result<(), Failure> {
    if let Some(refusal) = &planned.refuse {
        return Err(Failure::new(&refusal.path, refusal.reason.clone()));
    }
    for file in &planned.files {
        let folder = file
            .path
            .parent()
            .ok_or_else(|| Failure::new(&file.path, "it has no folder"))?;
        let current = fs::read_file(data_folder, folder, file.name, LIMIT)?;
        if current != file.before {
            return Err(Failure::new(
                &file.path,
                "it changed after the start was planned",
            ));
        }
    }
    if let Some(record) = &planned.record {
        let folder = record
            .path
            .parent()
            .ok_or_else(|| Failure::new(&record.path, "it has no folder"))?;
        let current = fs::read_file(data_folder, folder, record.name, LIMIT)?;
        if current != record.before {
            return Err(Failure::new(
                &record.path,
                "it changed after the start was planned",
            ));
        }
    }
    for file in &planned.files {
        let folder = file
            .path
            .parent()
            .ok_or_else(|| Failure::new(&file.path, "it has no folder"))?;
        fs::ensure_folder(data_folder, folder)?;
    }
    if let Some(record) = &planned.record {
        let folder = record
            .path
            .parent()
            .ok_or_else(|| Failure::new(&record.path, "it has no folder"))?;
        fs::ensure_folder(data_folder, folder)?;
    }
    for file in &planned.files {
        let folder = file
            .path
            .parent()
            .ok_or_else(|| Failure::new(&file.path, "it has no folder"))?;
        fs::preflight(folder, file.name, file.temp)?;
    }
    if let Some(record) = &planned.record {
        let folder = record
            .path
            .parent()
            .ok_or_else(|| Failure::new(&record.path, "it has no folder"))?;
        fs::preflight(folder, record.name, record.temp)?;
    }
    let wrote_pending = if let Some(pending) = &planned.pending
        && needs_write(&pending.bytes, pending.before.as_deref())
    {
        let folder = pending
            .path
            .parent()
            .ok_or_else(|| Failure::new(&pending.path, "it has no folder"))?;
        fs::write_atomic(folder, pending.name, pending.temp, &pending.bytes)?;
        true
    } else {
        false
    };
    for file in &planned.files {
        if !needs_write(&file.bytes, file.before.as_deref()) {
            continue;
        }
        let folder = file
            .path
            .parent()
            .ok_or_else(|| Failure::new(&file.path, "it has no folder"))?;
        fs::write_atomic(folder, file.name, file.temp, &file.bytes)?;
        #[cfg(test)]
        stop_after_one(file)?;
    }
    if let Some(record) = &planned.record
        && (wrote_pending || needs_write(&record.bytes, record.before.as_deref()))
    {
        let folder = record
            .path
            .parent()
            .ok_or_else(|| Failure::new(&record.path, "it has no folder"))?;
        fs::write_atomic(folder, record.name, record.temp, &record.bytes)?;
    }
    Ok(())
}

/// Whether `bytes` differ from what was there, and a file that would be empty is not created.
fn needs_write(bytes: &[u8], before: Option<&[u8]>) -> bool {
    match before {
        Some(before) => before != bytes,
        None => !bytes.is_empty(),
    }
}

/// The text larp's file takes for `value`, or `None` where the line goes or the file cannot hold
/// it.
fn written_text(f10: &F10, value: &str) -> Option<String> {
    f10.write(value)
}

#[cfg(test)]
thread_local! {
    static STOP_AFTER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn stop_after_files(count: usize) {
    STOP_AFTER.with(|left| left.set(count));
}

#[cfg(test)]
fn stop_after_one(file: &Written) -> Result<(), Failure> {
    let left = STOP_AFTER.with(std::cell::Cell::get);
    if left == 0 {
        return Ok(());
    }
    STOP_AFTER.with(|remaining| remaining.set(left - 1));
    if left == 1 {
        return Err(Failure::new(&file.path, "stopped for the test"));
    }
    Ok(())
}

fn write_record(
    layout: &Layout,
    data_folder: &Path,
    record: &Record,
    entries: &BTreeMap<String, String>,
    originals: &BTreeMap<String, String>,
    free: &BTreeSet<String>,
) -> Result<(), Failure> {
    let planned = Planned {
        files: Vec::new(),
        record: Some(Written {
            name: RECORD_FILE,
            temp: RECORD_TEMP,
            path: layout.record_dir.join(RECORD_FILE),
            bytes: record.bytes(entries, originals, free, &BTreeMap::new()),
            values: Vec::new(),
            before: record.original.clone(),
        }),
        pending: None,
        refuse: None,
    };
    commit(&planned, data_folder)
}

struct Layout {
    folder: PathBuf,
    record_dir: PathBuf,
    key: String,
}

impl Layout {
    fn new(data_folder: &Path, saves_root: &Path, title_id: u32) -> Result<Self, Failure> {
        let folder = saves_root.join(format!("{title_id:08X}"));
        let record_dir = data_folder
            .join("save-store")
            .join(format!("{title_id:08X}"));
        let relative = folder
            .strip_prefix(data_folder)
            .map_err(|_| Failure::new(&folder, "it lies outside the data folder"))?;
        let parts: Vec<String> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        if parts.is_empty() || parts.iter().any(String::is_empty) {
            return Err(Failure::new(&folder, "it lies outside the data folder"));
        }
        Ok(Self {
            folder,
            record_dir,
            key: parts.join("/"),
        })
    }
}

fn read_snapshot(layout: &Layout, data_folder: &Path) -> Result<(FileSet, Record), Failure> {
    let settings_raw = fs::read_file(data_folder, &layout.folder, SETTINGS_FILE, LIMIT)?;
    let menu_raw = fs::read_file(data_folder, &layout.folder, MENU_FILE, LIMIT)?;
    let controls_raw = fs::read_file(data_folder, &layout.folder, CONTROLS_FILE, LIMIT)?;
    let record_raw = fs::read_file(data_folder, &layout.record_dir, RECORD_FILE, LIMIT)?;
    let settings = TextFile::parse(Kind::Settings, settings_raw)
        .map_err(|reason| Failure::new(layout.folder.join(SETTINGS_FILE), reason))?;
    let menu = TextFile::parse(Kind::Menu, menu_raw)
        .map_err(|reason| Failure::new(layout.folder.join(MENU_FILE), reason))?;
    let controls = TextFile::parse(Kind::Controls, controls_raw)
        .map_err(|reason| Failure::new(layout.folder.join(CONTROLS_FILE), reason))?;
    Ok((
        FileSet {
            settings,
            menu,
            controls,
        },
        Record::parse(record_raw, &layout.key),
    ))
}

/// Reads larp's files and the record, settling a stopped start's pending lines in memory.
fn read_reconciled(layout: &Layout, data_folder: &Path) -> Result<(FileSet, Record), Failure> {
    let (files, mut record) = read_snapshot(layout, data_folder)?;
    reconcile_pending(&files, &mut record);
    Ok((files, record))
}

#[derive(Debug, Clone)]
struct FileSet {
    settings: TextFile,
    menu: TextFile,
    controls: TextFile,
}

impl FileSet {
    fn file(&self, destination: Destination) -> &TextFile {
        match destination {
            Destination::Picture | Destination::Untested => &self.settings,
            Destination::MenuStyle => &self.menu,
            Destination::Controls => &self.controls,
        }
    }

    fn file_mut(&mut self, destination: Destination) -> &mut TextFile {
        match destination {
            Destination::Picture | Destination::Untested => &mut self.settings,
            Destination::MenuStyle => &mut self.menu,
            Destination::Controls => &mut self.controls,
        }
    }

    /// The value larp's own file reader gets for the option, as a table value, or the raw text of
    /// the line larp reads when no line holds a value larp takes (`ditto`, a sensitivity outside
    /// the table). `None` when larp reads no value: a line larp skips is no value, and a key in
    /// the wrong case names no option of larp's. The line larp reads is the last one his reader
    /// takes:
    ///
    /// - `settings.ini`: larp matches the key exactly, renames an old key of [`F10::renamed_key`]
    ///   to its current one, and keeps the last line whose value its parser takes (a bad line is
    ///   warned about and skipped, so an earlier good line still counts). Where no line is taken,
    ///   the last non-empty line's text stays the option's raw value.
    /// - `menu_style.ini`: larp matches the key exactly and drops an empty value line.
    /// - `controls.ini`: larp lowercases keys, splits at `;` or `#`, drops an empty value line, and
    ///   its own key wins over the older `mouse_sensitivity` key for `sensitivity`.
    fn value_of(&self, f10: &F10) -> Option<String> {
        let file = self.file(f10.saved);
        match file.kind {
            Kind::Settings => {
                let mut taken: Option<&'static str> = None;
                let mut raw: Option<String> = None;
                for line in &file.lines {
                    let Some(entry) = settings_entry(file.encoding, &line.units) else {
                        continue;
                    };
                    if !key_matches(Kind::Settings, f10, &entry.key) {
                        continue;
                    }
                    let text = entry.value.trim();
                    if let Some(value) = f10.read(text) {
                        taken = Some(value);
                    } else if !text.is_empty() {
                        raw = Some(text.to_owned());
                    }
                }
                taken.map(str::to_owned).or(raw)
            }
            Kind::Menu => {
                let mut value = None;
                for line in &file.lines {
                    let Some(entry) = menu_entry(file.encoding, &line.units) else {
                        continue;
                    };
                    if !key_matches(Kind::Menu, f10, &entry.key) || entry.value.is_empty() {
                        continue;
                    }
                    value = Some(
                        f10.read(&entry.value)
                            .map_or_else(|| entry.value.trim().to_owned(), str::to_owned),
                    );
                }
                value
            }
            Kind::Controls => {
                let mut exact = None;
                let mut alias = None;
                for line in &file.lines {
                    let Some(entry) = controls_entry(file.encoding, &line.units) else {
                        continue;
                    };
                    if entry.value.is_empty() {
                        continue;
                    }
                    if entry.key == f10.key {
                        exact = Some(entry.value);
                    } else if f10.matches_key(&entry.key) {
                        alias = Some(entry.value);
                    }
                }
                let text = exact.or(alias)?;
                Some(
                    f10.read(&text)
                        .map_or_else(|| text.trim().to_owned(), str::to_owned),
                )
            }
        }
    }
}

/// Whether `key`, as written in larp's file, names the option `f10` with larp's reader of that
/// file: exact in `settings.ini` (and [`F10::renamed_key`]'s old keys) and `menu_style.ini`,
/// and any case in `controls.ini`.
fn key_matches(kind: Kind, f10: &F10, key: &str) -> bool {
    match kind {
        Kind::Settings => key == f10.key || F10::renamed_key(key) == Some(f10.key),
        Kind::Menu => key == f10.key,
        Kind::Controls => f10.matches_key(key),
    }
}

#[derive(Debug, Clone)]
struct Record {
    root: Map<String, Value>,
    key: String,
    entries: BTreeMap<String, String>,
    /// For a custom line, or a file row written with an out-of-table value, that SixStar wrote
    /// over a line larp's file already had: the value that line held, put back when SixStar lets
    /// the line go.
    originals: BTreeMap<String, String>,
    /// Table rows whose recorded value SixStar itself wrote as an out-of-table value under the
    /// switch, so nobody setting them takes the line back instead of leaving it alone.
    free: BTreeSet<String>,
    /// What a stopped start was about to change in larp's files: the value before and the value
    /// that comes, with the record state a completed write leaves.
    pending: BTreeMap<String, Pending>,
    original: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    before: Option<String>,
    after: Option<String>,
    action: PendingAction,
    free: bool,
    original: Option<String>,
    record: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingAction {
    Set,
    Release,
    Restore,
}

impl PendingAction {
    fn token(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Release => "release",
            Self::Restore => "restore",
        }
    }

    fn from_token(token: &str) -> Option<Self> {
        [Self::Set, Self::Release, Self::Restore]
            .into_iter()
            .find(|action| action.token() == token)
    }
}

impl Record {
    fn parse(bytes: Option<Vec<u8>>, key: &str) -> Self {
        let original = bytes.clone();
        let root = match bytes {
            Some(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(map)) => map,
                _ => empty_record_root(),
            },
            None => empty_record_root(),
        };
        let folder = |top: &str| {
            root.get(top)
                .and_then(Value::as_object)
                .and_then(|folders| folders.get(key))
                .and_then(Value::as_object)
                .map_or_else(BTreeMap::new, |folder| {
                    folder
                        .iter()
                        .filter_map(|(name, value)| {
                            value.as_str().map(|value| (name.clone(), value.to_owned()))
                        })
                        .collect()
                })
        };
        let entries = folder("folders");
        let originals = folder("originals");
        let free = root
            .get("free")
            .and_then(Value::as_object)
            .and_then(|folders| folders.get(key))
            .and_then(Value::as_array)
            .map_or_else(BTreeSet::new, |names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
        let pending = root
            .get("pending")
            .and_then(Value::as_object)
            .and_then(|folders| folders.get(key))
            .and_then(Value::as_object)
            .map_or_else(BTreeMap::new, |map| {
                map.iter()
                    .filter_map(|(name, value)| {
                        let object = value.as_object()?;
                        let action = PendingAction::from_token(object.get("action")?.as_str()?)?;
                        Some((
                            name.clone(),
                            Pending {
                                before: object
                                    .get("before")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                                after: object
                                    .get("after")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                                action,
                                free: object.get("free").and_then(Value::as_bool).unwrap_or(false),
                                original: object
                                    .get("original")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                                record: object
                                    .get("record")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                            },
                        ))
                    })
                    .collect()
            });
        Self {
            root,
            key: key.to_owned(),
            entries,
            originals,
            free,
            pending,
            original,
        }
    }

    fn bytes(
        &self,
        entries: &BTreeMap<String, String>,
        originals: &BTreeMap<String, String>,
        free: &BTreeSet<String>,
        pending: &BTreeMap<String, Pending>,
    ) -> Vec<u8> {
        let mut root = self.root.clone();
        let mut folders = match root.remove("folders") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        let values: Map<String, Value> = entries
            .iter()
            .map(|(name, value)| (name.clone(), Value::String(value.clone())))
            .collect();
        folders.insert(self.key.clone(), Value::Object(values));
        root.insert("folders".to_owned(), Value::Object(folders));
        let mut originals_map = match root.remove("originals") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if originals.is_empty() {
            originals_map.remove(&self.key);
        } else {
            originals_map.insert(
                self.key.clone(),
                Value::Object(
                    originals
                        .iter()
                        .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                        .collect(),
                ),
            );
        }
        if originals_map.is_empty() {
            root.remove("originals");
        } else {
            root.insert("originals".to_owned(), Value::Object(originals_map));
        }
        let mut free_map = match root.remove("free") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if free.is_empty() {
            free_map.remove(&self.key);
        } else {
            free_map.insert(
                self.key.clone(),
                Value::Array(
                    free.iter()
                        .map(|name| Value::String(name.clone()))
                        .collect(),
                ),
            );
        }
        if free_map.is_empty() {
            root.remove("free");
        } else {
            root.insert("free".to_owned(), Value::Object(free_map));
        }
        let mut pending_map = match root.remove("pending") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if pending.is_empty() {
            pending_map.remove(&self.key);
        } else {
            pending_map.insert(
                self.key.clone(),
                Value::Object(
                    pending
                        .iter()
                        .map(|(name, pending)| {
                            let mut map = Map::new();
                            map.insert(
                                "before".to_owned(),
                                pending
                                    .before
                                    .as_ref()
                                    .map_or(Value::Null, |value| Value::String(value.clone())),
                            );
                            map.insert(
                                "after".to_owned(),
                                pending
                                    .after
                                    .as_ref()
                                    .map_or(Value::Null, |value| Value::String(value.clone())),
                            );
                            map.insert(
                                "action".to_owned(),
                                Value::String(pending.action.token().to_owned()),
                            );
                            if pending.free {
                                map.insert("free".to_owned(), Value::Bool(true));
                            }
                            if let Some(original) = &pending.original {
                                map.insert("original".to_owned(), Value::String(original.clone()));
                            }
                            if let Some(record) = &pending.record {
                                map.insert("record".to_owned(), Value::String(record.clone()));
                            }
                            (name.clone(), Value::Object(map))
                        })
                        .collect(),
                ),
            );
        }
        if pending_map.is_empty() {
            root.remove("pending");
        } else {
            root.insert("pending".to_owned(), Value::Object(pending_map));
        }
        if !root.contains_key("version") {
            root.insert("version".to_owned(), Value::from(1));
        }
        serde_json::to_vec(&Value::Object(root)).expect("a record of strings serializes")
    }
}

/// The value larp's file holds for `name`, a custom name or a table row's name, when it holds one.
fn observed(files: &FileSet, name: &str) -> Option<String> {
    if let Some((section, key)) = split_custom(name) {
        return files.file(section).custom_value(section, key);
    }
    let allowed = ALLOWED.iter().find(|allowed| allowed.name == name)?;
    let f10 = allowed.f10.as_ref()?;
    files.value_of(f10)
}

/// Settles what a stopped start left in `pending` against the files now: a line holding the
/// value that came is SixStar's write and the record takes its ownership and original; a line
/// still holding the value from before means the write did not land; anything else is the
/// person's or larp's and SixStar claims nothing of it.
fn reconcile_pending(files: &FileSet, record: &mut Record) {
    if record.pending.is_empty() {
        return;
    }
    let defaults = Defaults::of(files);
    let pending = std::mem::take(&mut record.pending);
    for (name, entry) in pending {
        let current = observed(files, &name);
        let custom = split_custom(&name);
        let row = ALLOWED
            .iter()
            .find(|allowed| allowed.name == name)
            .and_then(|allowed| allowed.f10.as_ref().map(|f10| (allowed, f10)));
        if current == entry.after {
            match entry.action {
                PendingAction::Set => {
                    if let Some((_allowed, f10)) = row {
                        let value = entry
                            .record
                            .unwrap_or_else(|| default_value(f10, &defaults));
                        record.entries.insert(name.clone(), value);
                        if entry.free {
                            record.free.insert(name.clone());
                            match &entry.original {
                                Some(old) => {
                                    record.originals.insert(name.clone(), old.clone());
                                }
                                None => {
                                    record.originals.remove(&name);
                                }
                            }
                        } else {
                            record.free.remove(&name);
                            record.originals.remove(&name);
                        }
                    } else if custom.is_some() {
                        let value = entry
                            .record
                            .clone()
                            .or_else(|| entry.after.clone())
                            .unwrap_or_default();
                        record.entries.insert(name.clone(), value);
                        match &entry.original {
                            Some(old) => {
                                record.originals.insert(name.clone(), old.clone());
                            }
                            None => {
                                record.originals.remove(&name);
                            }
                        }
                    }
                }
                PendingAction::Release => {
                    if let Some((_allowed, f10)) = row {
                        let value = entry
                            .record
                            .unwrap_or_else(|| default_value(f10, &defaults));
                        record.entries.insert(name.clone(), value);
                        record.free.remove(&name);
                        record.originals.remove(&name);
                    } else {
                        record.entries.remove(&name);
                        record.originals.remove(&name);
                    }
                }
                PendingAction::Restore => {
                    record.entries.remove(&name);
                    record.originals.remove(&name);
                    record.free.remove(&name);
                }
            }
        } else if current == entry.before {
            // The start stopped before this line changed: the record stays as it was.
        } else if entry.action != PendingAction::Set {
            // Changed since the stopped start: the person's line; a release ends ownership.
            record.entries.remove(&name);
            record.originals.remove(&name);
            record.free.remove(&name);
        }
    }
}

fn empty_record_root() -> Map<String, Value> {
    let mut root = Map::new();
    root.insert("version".to_owned(), Value::from(1));
    root
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    /// The value in larp's file is a change: its line is left alone and no variable or argument
    /// goes to larp for it; the record keeps what it held.
    Open,
    /// A recorded value the table does not take stays in the file and is left alone until the
    /// person changes that option on the page.
    LeftAlone,
    /// Nothing to write or send: an option nobody sets stays at larp's default.
    Keep,
    /// The option's line in its file takes this value; `default` is larp's marker in
    /// `settings.ini` and no line in the other two files.
    Write(String),
    /// A table value larp's file does not take: it goes by this variable or argument, and the
    /// file's line stays as it is.
    Launch(Place),
    /// A recorded out-of-table value SixStar wrote under the switch that nobody sets now: the
    /// line goes back to the original value when there was one, else to larp's default.
    ReleaseFree,
}

#[derive(Debug, Clone)]
struct OptionState {
    allowed: &'static Allowed,
    action: Action,
    file_value: String,
    effective: Option<String>,
    open: Option<Change>,
    /// The file already held SixStar's value while the record held another: no answer but the
    /// person's settles it, so a value changed in the game stays one until it is answered.
    keep_record: bool,
}

fn classify(
    files: &FileSet,
    record: &Record,
    settings: &Settings,
    preset: &[Setting],
    own: &[(&'static str, &'static str)],
) -> Vec<OptionState> {
    let defaults = Defaults::of(files);
    let effective = effective_values(preset, own);
    let overridden = override_names(settings);
    let overrides = Overrides::of(settings);
    let mut states = Vec::new();
    for allowed in ALLOWED {
        let Some(f10) = &allowed.f10 else {
            continue;
        };
        // `profile` counts only with the key bindings of that profile: SixStar leaves it alone.
        if f10.key == "profile" {
            continue;
        }
        if allowed.switch_decided() || overridden.contains(allowed.name) {
            continue;
        }
        let default = default_value(f10, &defaults);
        let file_value = files.value_of(f10).unwrap_or_else(|| default.clone());
        let recorded = record.entries.get(allowed.name).cloned();
        let unanswered = recorded.as_deref() == Some(UNANSWERED);
        let recorded_canonical = recorded.map(|text| {
            if unanswered {
                text
            } else {
                canonical_file(f10, &text)
            }
        });
        let effective_value = effective.get(allowed.name).cloned();
        let effective_canonical = effective_canonical(f10, &defaults, effective_value.as_deref());
        let keep_record = recorded_canonical
            .as_ref()
            .is_some_and(|recorded| *recorded != file_value && file_value == effective_canonical);
        let changed = match &recorded_canonical {
            Some(recorded) => file_value != *recorded && file_value != effective_canonical,
            None => file_value != default && file_value != effective_canonical,
        };
        let (action, open) = if changed {
            let change = Change {
                name: allowed.name,
                key: f10.key,
                label: f10.label,
                sixstar: effective_value
                    .clone()
                    .unwrap_or_else(|| DEFAULT.to_owned()),
                file: file_value.clone(),
                custom: None,
            };
            (Action::Open, Some(change))
        } else if !unanswered
            && record.free.contains(allowed.name)
            && effective_value.is_none()
            && recorded_canonical
                .as_deref()
                .is_some_and(|recorded| recorded != default)
        {
            (Action::ReleaseFree, None)
        } else if let Some(recorded) = &recorded_canonical
            && !unanswered
            && !record.free.contains(allowed.name)
            && *recorded != default
            && kept_value(allowed, recorded, overrides).is_none()
            && !settings.profile_switches.contains_key(allowed.name)
        {
            (Action::LeftAlone, None)
        } else {
            let action = match &effective_value {
                Some(value) if value != DEFAULT => {
                    if f10.write(value).is_some() {
                        Action::Write(value.clone())
                    } else {
                        match allowed.place {
                            Place::Variable => Action::Launch(Place::Variable),
                            Place::Argument => Action::Launch(Place::Argument),
                            Place::File => Action::Write(value.clone()),
                        }
                    }
                }
                Some(_) => Action::Write(DEFAULT.to_owned()),
                // `keyboard_driving`'s default follows `profile`, which larp keeps in sync with the
                // line it writes itself: SixStar never removes a line larp may have written.
                None if f10.key == "keyboard_driving" => Action::Keep,
                None => match &recorded_canonical {
                    Some(recorded) if *recorded != default => Action::Write(DEFAULT.to_owned()),
                    _ => Action::Keep,
                },
            };
            (action, None)
        };
        states.push(OptionState {
            allowed,
            action,
            file_value,
            effective: effective_value,
            open,
            keep_record,
        });
    }
    states
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CustomState {
    name: String,
    section: Destination,
    key: String,
    effective: Option<String>,
    file: Option<String>,
    recorded: Option<String>,
    action: CustomAction,
    open: Option<Change>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CustomAction {
    Unchanged,
    KeepUnanswered,
    LeftAlone,
    Open,
    Write(String),
    ReleaseUntouched,
    Restore(String),
    Remove,
}

fn custom_change(section: Destination, key: &str, sixstar: String, file: Option<&str>) -> Change {
    Change {
        name: "",
        key: "",
        label: "",
        sixstar,
        file: file.unwrap_or_default().to_owned(),
        custom: Some((section, key.to_owned())),
    }
}

/// The custom settings `preset` gives with the switch on, by stored name.
fn effective_custom(
    preset: &[Setting],
    overrides: Overrides,
) -> BTreeMap<String, (Destination, String, String)> {
    let mut map = BTreeMap::new();
    if !overrides.lists_off() {
        return map;
    }
    for setting in preset {
        let Some((section, key)) = setting.custom() else {
            continue;
        };
        if let Ok(checked) = overrides.setting(key, setting.value(), Some(section))
            && checked.name() == setting.name()
        {
            map.insert(
                setting.name().to_owned(),
                (section, key.to_owned(), setting.value().to_owned()),
            );
        }
    }
    map
}

/// The state of every custom line in larp's files: the custom settings `preset` gives under the
/// switch, and every custom line the record still owns.
fn custom_states(
    files: &FileSet,
    record: &Record,
    overrides: Overrides,
    preset: &[Setting],
) -> Vec<CustomState> {
    let effective = effective_custom(preset, overrides);
    let mut names: BTreeSet<String> = effective.keys().cloned().collect();
    for name in record.entries.keys() {
        if split_custom(name).is_some() {
            names.insert(name.clone());
        }
    }
    let mut states = Vec::new();
    for name in names {
        let Some((section, key)) = split_custom(&name) else {
            continue;
        };
        let effective_value = effective.get(&name).map(|(_, _, value)| value.clone());
        let file = files.file(section).custom_value(section, key);
        let recorded = record.entries.get(&name).cloned();
        let original = record.originals.get(&name).cloned();
        let mut open = None;
        let action = if let Some(value) = effective_value.clone() {
            match recorded.as_deref() {
                Some(UNANSWERED) => {
                    if file.as_deref() == Some(value.as_str()) {
                        CustomAction::KeepUnanswered
                    } else {
                        open = Some(custom_change(section, key, value, file.as_deref()));
                        CustomAction::Open
                    }
                }
                Some(current) if file.as_deref() == Some(current) => {
                    if !custom_valid(section, key, current) {
                        CustomAction::LeftAlone
                    } else if current == value {
                        CustomAction::Unchanged
                    } else {
                        CustomAction::Write(value)
                    }
                }
                Some(_) if file.as_deref() == Some(value.as_str()) => CustomAction::KeepUnanswered,
                Some(_) => {
                    open = Some(custom_change(section, key, value, file.as_deref()));
                    CustomAction::Open
                }
                None => {
                    if file.as_deref() == Some(value.as_str()) {
                        CustomAction::Unchanged
                    } else {
                        CustomAction::Write(value)
                    }
                }
            }
        } else if let Some(current) = recorded.clone() {
            if current == UNANSWERED {
                CustomAction::ReleaseUntouched
            } else if file.as_deref() == Some(current.as_str()) {
                if !custom_valid(section, key, &current) {
                    CustomAction::LeftAlone
                } else {
                    match original {
                        Some(old) if old != current => CustomAction::Restore(old),
                        Some(_) => CustomAction::ReleaseUntouched,
                        None => CustomAction::Remove,
                    }
                }
            } else {
                CustomAction::ReleaseUntouched
            }
        } else {
            continue;
        };
        states.push(CustomState {
            name: name.clone(),
            section,
            key: key.to_owned(),
            effective: effective_value,
            file,
            recorded,
            action,
            open,
        });
    }
    states
}

fn effective_values(
    preset: &[Setting],
    own: &[(&'static str, &'static str)],
) -> BTreeMap<&'static str, String> {
    let mut map = BTreeMap::new();
    for setting in preset {
        if setting.switch_decided() {
            continue;
        }
        let Some(allowed) = setting.allowed() else {
            continue;
        };
        let Some(f10) = &allowed.f10 else {
            continue;
        };
        if f10.key == "profile" {
            continue;
        }
        map.insert(allowed.name, setting.value().to_owned());
    }
    for (name, value) in own {
        if let Some(allowed) = ALLOWED.iter().find(|allowed| allowed.name == *name)
            && let Some(f10) = &allowed.f10
            && f10.key != "profile"
            && !allowed.switch_decided()
        {
            map.entry(allowed.name)
                .or_insert_with(|| (*value).to_owned());
        }
    }
    map
}

/// The F10 options the Proton page's typed variables name themselves, so their file lines stay
/// as they are and the variable reaches the game over them. With the lists off, a typed entry
/// names its option whatever value it holds (without a hidden character); with them on, only a
/// value the table takes and that is not its `default` sentinel does.
fn override_names(settings: &Settings) -> BTreeSet<&'static str> {
    let overrides = Overrides::of(settings);
    let mut names = BTreeSet::new();
    for (name, value) in settings.launch_overrides() {
        let allowed = if overrides.lists_off() {
            row_named(name)
        } else {
            ALLOWED.iter().find(|allowed| allowed.name == name.as_str())
        };
        let Some(allowed) = allowed else {
            continue;
        };
        if allowed.place == Place::File || allowed.f10.is_none() {
            continue;
        }
        if overrides.lists_off() {
            if overrides.setting(allowed.name, value, None).is_ok() {
                names.insert(allowed.name);
            }
            continue;
        }
        match Setting::new(allowed.name, value) {
            Ok(setting) if !setting.is_default() => {
                names.insert(allowed.name);
            }
            _ => {}
        }
    }
    names
}

/// The values larp's own file holds by default and the profile its `controls.ini` gives.
#[derive(Debug, Clone)]
struct Defaults {
    keyboard_driving: String,
}

impl Defaults {
    fn of(files: &FileSet) -> Self {
        let profile = ALLOWED
            .iter()
            .find_map(|allowed| allowed.f10.as_ref().filter(|f10| f10.key == "profile"))
            .map_or_else(
                || "classic".to_owned(),
                |f10| files.value_of(f10).unwrap_or_else(|| default_choice(f10)),
            );
        let keyboard_driving = if profile.eq_ignore_ascii_case("classic") {
            "on"
        } else {
            "off"
        };
        Self {
            keyboard_driving: keyboard_driving.to_owned(),
        }
    }
}

fn default_choice(f10: &F10) -> String {
    match f10.default {
        DefaultValue::Choice(choice) | DefaultValue::Own(choice) => choice.to_owned(),
        DefaultValue::Dynamic | DefaultValue::FollowsProfile => DEFAULT.to_owned(),
    }
}

/// The value larp's file holds when the line is missing: `default` in `settings.ini`, the option's
/// default choice in the other two files, and larp's own value for `keyboard_driving`.
fn default_value(f10: &F10, defaults: &Defaults) -> String {
    if f10.key == "keyboard_driving" {
        return defaults.keyboard_driving.clone();
    }
    match f10.saved {
        Destination::Picture | Destination::Untested => DEFAULT.to_owned(),
        Destination::MenuStyle | Destination::Controls => default_choice(f10),
    }
}

/// The table value a text of larp's file stands for, by larp's own reader; a value larp's reader
/// does not take keeps its raw text.
fn canonical_file(f10: &F10, text: &str) -> String {
    let text = text.trim();
    f10.read(text)
        .map_or_else(|| text.to_owned(), str::to_owned)
}

/// The value an effective text stands for: `default` leaves larp its own default.
fn effective_canonical(f10: &F10, defaults: &Defaults, value: Option<&str>) -> String {
    match value {
        Some(value) if value != DEFAULT => canonical_file(f10, value),
        _ => default_value(f10, defaults),
    }
}

/// The value recorded for an option: larp's default value for `default`, else the table value.
fn record_value(f10: &F10, defaults: &Defaults, value: &str) -> String {
    if value == DEFAULT {
        default_value(f10, defaults)
    } else {
        canonical_file(f10, value)
    }
}

/// The table value the person keeps for a value in larp's file: larp's reader first, else a raw
/// value the table takes (such as a frame-rate cap outside larp's file choices). A value the table
/// does not take stays in the file and is left alone, unless the lists are off.
fn kept_value(allowed: &Allowed, file_value: &str, overrides: Overrides) -> Option<String> {
    let f10 = allowed.f10.as_ref()?;
    if let Some(canonical) = f10.read(file_value) {
        return overrides
            .setting(allowed.name, canonical, None)
            .ok()
            .map(|_| canonical.to_owned());
    }
    let trimmed = file_value.trim();
    if trimmed.eq_ignore_ascii_case(DEFAULT) {
        return None;
    }
    overrides
        .setting(allowed.name, trimmed, None)
        .ok()
        .map(|_| trimmed.to_owned())
}

fn apply_write(files: &mut FileSet, allowed: &Allowed, value: &str, overrides: Overrides) {
    let Some(f10) = allowed.f10 else {
        return;
    };
    let file = files.file_mut(f10.saved);
    match f10.write(value) {
        Some(text) => file.set_value(&f10, &text),
        None if value == DEFAULT => file.remove_key(&f10),
        // With the lists off a value larp's menu has no choice for is still the person's value:
        // the table's place holds it as typed.
        None if allowed.place == Place::File
            && overrides.setting(allowed.name, value, None).is_ok() =>
        {
            file.set_custom(f10.saved, f10.key, value);
        }
        None => {}
    }
}

/// Puts back a value larp's file held before SixStar wrote over the row with an out-of-table
/// value: larp's own text for a table choice, else the raw value as typed.
fn restore_value(files: &mut FileSet, allowed: &Allowed, f10: &F10, old: &str) {
    let file = files.file_mut(f10.saved);
    match f10.write(old) {
        Some(text) => file.set_value(f10, &text),
        None if allowed.place == Place::File => file.set_custom(f10.saved, f10.key, old),
        None => {}
    }
}

/// What the record holds for a row SixStar let go back to larp's default: the value larp's file
/// then reads.
fn release_record(f10: &F10, defaults: &Defaults, after: Option<String>) -> String {
    match after {
        Some(text) => canonical_file(f10, &text),
        None => default_value(f10, defaults),
    }
}

fn kind_index(destination: Destination) -> usize {
    match destination {
        Destination::Picture | Destination::Untested => 0,
        Destination::MenuStyle => 1,
        Destination::Controls => 2,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Settings,
    Menu,
    Controls,
}

impl Kind {
    fn file_name(self) -> &'static str {
        match self {
            Self::Settings => SETTINGS_FILE,
            Self::Menu => MENU_FILE,
            Self::Controls => CONTROLS_FILE,
        }
    }

    fn temp_name(self) -> &'static str {
        match self {
            Self::Settings => SETTINGS_TEMP,
            Self::Menu => MENU_TEMP,
            Self::Controls => CONTROLS_TEMP,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

#[derive(Debug, Clone)]
struct Line {
    units: Vec<u16>,
    eol: Vec<u16>,
}

#[derive(Debug, Clone)]
struct TextFile {
    kind: Kind,
    bom: Vec<u8>,
    encoding: Encoding,
    lines: Vec<Line>,
    original: Option<Vec<u8>>,
}

#[derive(Debug)]
struct Entry {
    key: String,
    value: String,
    span: (usize, usize),
}

impl TextFile {
    fn parse(kind: Kind, bytes: Option<Vec<u8>>) -> Result<Self, &'static str> {
        let original = bytes.clone();
        let Some(bytes) = bytes else {
            return Ok(Self {
                kind,
                bom: Vec::new(),
                encoding: Encoding::Utf8,
                lines: Vec::new(),
                original,
            });
        };
        let (bom, encoding, rest): (Vec<u8>, Encoding, &[u8]) = if bytes.starts_with(&[0xFF, 0xFE])
        {
            (vec![0xFF, 0xFE], Encoding::Utf16Le, &bytes[2..])
        } else if bytes.starts_with(&[0xFE, 0xFF]) {
            (vec![0xFE, 0xFF], Encoding::Utf16Be, &bytes[2..])
        } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            (vec![0xEF, 0xBB, 0xBF], Encoding::Utf8, &bytes[3..])
        } else {
            (Vec::new(), Encoding::Utf8, &bytes[..])
        };
        let units: Vec<u16> = match encoding {
            Encoding::Utf8 => rest.iter().map(|&byte| u16::from(byte)).collect(),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let (pairs, []) = rest.as_chunks::<2>() else {
                    return Err("it is not whole UTF-16 text");
                };
                pairs
                    .iter()
                    .map(|pair| {
                        if encoding == Encoding::Utf16Le {
                            u16::from_le_bytes(*pair)
                        } else {
                            u16::from_be_bytes(*pair)
                        }
                    })
                    .collect()
            }
        };
        Ok(Self {
            kind,
            bom,
            encoding,
            lines: split_lines(&units),
            original,
        })
    }

    fn bytes(&self) -> Vec<u8> {
        let mut units = Vec::new();
        for line in &self.lines {
            units.extend_from_slice(&line.units);
            units.extend_from_slice(&line.eol);
        }
        let mut out = self.bom.clone();
        match self.encoding {
            Encoding::Utf8 => {
                out.extend(units.iter().map(|&unit| u8::try_from(unit).unwrap_or(b'?')));
            }
            Encoding::Utf16Le => {
                for unit in units {
                    out.extend_from_slice(&unit.to_le_bytes());
                }
            }
            Encoding::Utf16Be => {
                for unit in units {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
            }
        }
        out
    }

    fn default_eol(&self) -> Vec<u16> {
        self.lines
            .iter()
            .find(|line| !line.eol.is_empty())
            .map_or_else(|| vec![u16::from(b'\n')], |line| line.eol.clone())
    }

    fn set_value(&mut self, f10: &F10, value: &str) {
        let exact = self
            .lines
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, line)| {
                parse_entry(self.kind, self.encoding, &line.units)
                    .filter(|entry| match self.kind {
                        Kind::Controls => entry.key == f10.key,
                        _ => key_matches(self.kind, f10, &entry.key),
                    })
                    .map(|entry| (index, entry.span))
            });
        let found = exact.or_else(|| {
            if self.kind != Kind::Controls {
                return None;
            }
            self.lines
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, line)| {
                    parse_entry(self.kind, self.encoding, &line.units)
                        .filter(|entry| f10.matches_key(&entry.key))
                        .map(|entry| (index, entry.span))
                })
        });
        if let Some((index, (start, end))) = found {
            self.replace_value(index, (start, end), value);
            return;
        }
        let line = format!("{} = {value}", f10.key);
        let header = (self.kind == Kind::Settings).then_some(match f10.saved {
            Destination::Untested => "[untested]",
            Destination::Picture | Destination::MenuStyle | Destination::Controls => "[picture]",
        });
        self.insert_line(&line, header);
    }

    /// The lines inside `section`'s header in `settings.ini`; all lines for the files without
    /// sections and when `section` has no header yet.
    fn section_lines(&self, section: Destination) -> Option<(usize, usize)> {
        if self.kind != Kind::Settings {
            return Some((0, self.lines.len()));
        }
        let header = match section {
            Destination::Untested => "[untested]",
            Destination::Picture | Destination::MenuStyle | Destination::Controls => "[picture]",
        };
        let start = self
            .lines
            .iter()
            .position(|line| is_header(&line.units, header))?;
        let mut end = self.lines.len();
        for (offset, line) in self.lines.iter().enumerate().skip(start + 1) {
            let (open, close) = trim_range(&line.units);
            if open < close && u16::from(b'[') == line.units[open] {
                end = offset;
                break;
            }
        }
        Some((start + 1, end))
    }

    /// The last line inside `section` that names the custom key `key`.
    fn custom_line(&self, section: Destination, key: &str) -> Option<(usize, Entry)> {
        let (start, end) = self.section_lines(section)?;
        self.lines[start..end]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(offset, line)| {
                parse_entry(self.kind, self.encoding, &line.units)
                    .filter(|entry| custom_key_matches(self.kind, key, &entry.key))
                    .map(|entry| (start + offset, entry))
            })
    }

    /// A key the table lacks that the lists switch let through: `key = value` in place of the
    /// key's last line inside `section`, or at the end of that section, as larp's own menu writes
    /// it. `controls.ini` keys larp reads in any case, so its key is matched that way.
    fn set_custom(&mut self, section: Destination, key: &str, value: &str) {
        let written = custom_text(section, value);
        if let Some((index, entry)) = self.custom_line(section, key) {
            self.replace_value(index, entry.span, &written);
            return;
        }
        let line = format!("{key} = {written}");
        let header = (self.kind == Kind::Settings).then_some(match section {
            Destination::Untested => "[untested]",
            Destination::Picture | Destination::MenuStyle | Destination::Controls => "[picture]",
        });
        self.insert_line(&line, header);
    }

    /// Takes back the line SixStar wrote for a key the table lacks inside `section`, when it is
    /// the last line of that key there and still holds the value SixStar wrote; a value changed
    /// since stays.
    fn remove_custom(&mut self, section: Destination, key: &str, value: &str) {
        if let Some((index, entry)) = self.custom_line(section, key)
            && entry.value == value
        {
            self.lines.remove(index);
        }
    }

    /// The value larp's file holds for the custom key `key` in `section` on its last line, when
    /// it has one.
    fn custom_value(&self, section: Destination, key: &str) -> Option<String> {
        self.custom_line(section, key).map(|(_, entry)| entry.value)
    }

    fn replace_value(&mut self, index: usize, (start, end): (usize, usize), value: &str) {
        let units = &self.lines[index].units;
        let mut replaced = Vec::with_capacity(units.len() + value.len());
        replaced.extend_from_slice(&units[..start]);
        replaced.extend(value_units(self.encoding, value));
        replaced.extend_from_slice(&units[end..]);
        self.lines[index].units = replaced;
    }

    fn insert_line(&mut self, line: &str, header: Option<&str>) {
        let units = value_units(self.encoding, line);
        let eol = self.default_eol();
        if let Some(header) = header {
            if let Some(start) = self
                .lines
                .iter()
                .position(|line| is_header(&line.units, header))
            {
                let mut end = self.lines.len();
                for (offset, line) in self.lines.iter().enumerate().skip(start + 1) {
                    let (open, close) = trim_range(&line.units);
                    if open < close && u16::from(b'[') == line.units[open] {
                        end = offset;
                        break;
                    }
                }
                let mut after = start;
                for index in (start + 1..end).rev() {
                    if parse_entry(self.kind, self.encoding, &self.lines[index].units).is_some() {
                        after = index;
                        break;
                    }
                }
                self.insert_after(after, units, eol);
            } else {
                self.append(value_units(self.encoding, header), eol.clone());
                self.append(units, eol);
            }
        } else {
            self.append(units, eol);
        }
    }

    fn remove_key(&mut self, f10: &F10) {
        self.lines.retain(|line| {
            parse_entry(self.kind, self.encoding, &line.units)
                .is_none_or(|entry| !key_matches(self.kind, f10, &entry.key))
        });
    }

    fn insert_after(&mut self, index: usize, units: Vec<u16>, eol: Vec<u16>) {
        if let Some(previous) = self.lines.get_mut(index)
            && previous.eol.is_empty()
        {
            previous.eol.clone_from(&eol);
        }
        self.lines.insert(index + 1, Line { units, eol });
    }

    fn append(&mut self, units: Vec<u16>, eol: Vec<u16>) {
        if let Some(previous) = self.lines.last_mut()
            && previous.eol.is_empty()
        {
            previous.eol.clone_from(&eol);
        }
        self.lines.push(Line { units, eol });
    }
}

fn split_lines(units: &[u16]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start < units.len() {
        let mut end = start;
        while end < units.len() && units[end] != u16::from(b'\n') {
            end += 1;
        }
        if end < units.len() {
            let eol_start = if end > start && units[end - 1] == u16::from(b'\r') {
                end - 1
            } else {
                end
            };
            lines.push(Line {
                units: units[start..eol_start].to_vec(),
                eol: units[eol_start..=end].to_vec(),
            });
            start = end + 1;
        } else {
            lines.push(Line {
                units: units[start..].to_vec(),
                eol: Vec::new(),
            });
            start = units.len();
        }
    }
    lines
}

fn parse_entry(kind: Kind, encoding: Encoding, line: &[u16]) -> Option<Entry> {
    match kind {
        Kind::Settings => settings_entry(encoding, line),
        Kind::Menu => menu_entry(encoding, line),
        Kind::Controls => controls_entry(encoding, line),
    }
}

fn settings_entry(encoding: Encoding, line: &[u16]) -> Option<Entry> {
    let (start, end) = trim_range(line);
    if start >= end {
        return None;
    }
    let first = line[start];
    if first == u16::from(b';') || first == u16::from(b'#') || first == u16::from(b'[') {
        return None;
    }
    let eq = (start..end).find(|&index| line[index] == u16::from(b'='))?;
    let (key_start, key_end) = trim_range(&line[start..eq]);
    if key_start >= key_end {
        return None;
    }
    let key = unit_text(encoding, &line[start + key_start..start + key_end]);
    let area = &line[eq + 1..end];
    let (value_start, value_end, span_start, span_end) = split_value(area);
    let value = unit_text(encoding, &area[value_start..value_end]);
    Some(Entry {
        key,
        value,
        span: (eq + 1 + span_start, eq + 1 + span_end),
    })
}

fn menu_entry(encoding: Encoding, line: &[u16]) -> Option<Entry> {
    let eq = line.iter().position(|&unit| unit == u16::from(b'='))?;
    let (key_start, key_end) = trim_range(&line[..eq]);
    if key_start >= key_end {
        return None;
    }
    let key = unit_text(encoding, &line[key_start..key_end]);
    let area = &line[eq + 1..];
    let (value_start, value_end) = trim_range(area);
    let value = if value_start < value_end {
        unit_text(encoding, &area[value_start..value_end])
    } else {
        String::new()
    };
    Some(Entry {
        key,
        value,
        span: (eq + 1 + value_start, eq + 1 + value_end),
    })
}

fn controls_entry(encoding: Encoding, line: &[u16]) -> Option<Entry> {
    let code_end = line
        .iter()
        .position(|&unit| unit == u16::from(b';') || unit == u16::from(b'#'))
        .unwrap_or(line.len());
    let code = &line[..code_end];
    let (start, end) = trim_range(code);
    if start >= end || code[start] == u16::from(b'[') {
        return None;
    }
    let eq = (start..end).find(|&index| code[index] == u16::from(b'='))?;
    let (key_start, key_end) = trim_range(&code[start..eq]);
    if key_start >= key_end {
        return None;
    }
    let key = unit_text(encoding, &code[start + key_start..start + key_end]);
    let key = key.trim_start_matches('\u{FEFF}').to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    let area = &code[eq + 1..end];
    let (value_start, value_end) = trim_range(area);
    let value = if value_start < value_end {
        unit_text(encoding, &area[value_start..value_end])
    } else {
        String::new()
    };
    Some(Entry {
        key,
        value,
        span: (eq + 1 + value_start, eq + 1 + value_end),
    })
}

fn split_value(area: &[u16]) -> (usize, usize, usize, usize) {
    let mut start = 0;
    while start < area.len() && is_ws(area[start]) {
        start += 1;
    }
    if start < area.len() && area[start] == u16::from(b'"') {
        let rest = &area[start + 1..];
        let mut end = None;
        for (at, &unit) in rest.iter().enumerate() {
            if unit == u16::from(b'"') {
                let mut next = at + 1;
                while next < rest.len() && is_ws(rest[next]) {
                    next += 1;
                }
                if next < rest.len()
                    && (rest[next] == u16::from(b';') || rest[next] == u16::from(b'#'))
                {
                    end = Some(at);
                    break;
                }
            }
        }
        if end.is_none()
            && let Some(at) = rest.iter().rposition(|&unit| unit == u16::from(b'"'))
            && rest[at + 1..].iter().all(|&unit| is_ws(unit))
        {
            end = Some(at);
        }
        if let Some(end) = end {
            return (start + 1, start + 1 + end, start, start + 1 + end + 1);
        }
    }
    let comment = area
        .iter()
        .position(|&unit| unit == u16::from(b';') || unit == u16::from(b'#'));
    let value_start = start;
    let mut value_end = comment.unwrap_or(area.len());
    while value_end > value_start && is_ws(area[value_end - 1]) {
        value_end -= 1;
    }
    (value_start, value_end, value_start, value_end)
}

fn trim_range(units: &[u16]) -> (usize, usize) {
    let mut start = 0;
    let mut end = units.len();
    while start < end && is_ws(units[start]) {
        start += 1;
    }
    while end > start && is_ws(units[end - 1]) {
        end -= 1;
    }
    (start, end)
}

fn is_ws(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09 | 0x0A | 0x0B | 0x0C | 0x0D)
}

fn unit_text(encoding: Encoding, units: &[u16]) -> String {
    match encoding {
        Encoding::Utf8 => {
            let bytes: Vec<u8> = units
                .iter()
                .map(|&unit| u8::try_from(unit).unwrap_or(b'?'))
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        Encoding::Utf16Le | Encoding::Utf16Be => String::from_utf16_lossy(units),
    }
}

/// `text` in the units [`TextFile`] holds: raw bytes in a UTF-8 file, UTF-16 code units in a
/// UTF-16 one.
fn value_units(encoding: Encoding, text: &str) -> Vec<u16> {
    match encoding {
        Encoding::Utf8 => text.bytes().map(u16::from).collect(),
        Encoding::Utf16Le | Encoding::Utf16Be => text.encode_utf16().collect(),
    }
}

/// Whether `key`, as written in larp's file, names the custom key `wanted`: exact in `settings.ini`
/// and `menu_style.ini`, any case in `controls.ini`, where larp lowercases keys.
fn custom_key_matches(kind: Kind, wanted: &str, key: &str) -> bool {
    match kind {
        Kind::Settings | Kind::Menu => key == wanted,
        Kind::Controls => key.eq_ignore_ascii_case(wanted),
    }
}

/// The section and key a stored name of a key the table lacks carries.
fn split_custom(name: &str) -> Option<(Destination, &str)> {
    let (token, key) = name.split_once('/')?;
    Some((Destination::from_token(token)?, key)).filter(|(_, key)| !key.is_empty())
}

fn is_header(units: &[u16], header: &str) -> bool {
    let (start, end) = trim_range(units);
    let trimmed = &units[start..end];
    trimmed.len() == header.len()
        && trimmed
            .iter()
            .zip(header.bytes())
            .all(|(&unit, byte)| unit == u16::from(byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let folder = tempfile::Builder::new()
            .prefix("graphics-")
            .tempdir()
            .expect("a folder for the test");
        let root = std::fs::canonicalize(folder.path()).expect("the folder exists");
        let data = root.join("data");
        let saves = data.join("game/data");
        std::fs::create_dir_all(&saves).expect("make the data folders");
        (folder, data, saves)
    }

    #[test]
    fn a_start_stopped_between_two_files_leaves_whole_files_and_the_next_loses_none() {
        let (_folder, data, saves) = fixture();
        let settings = Settings::default();
        let preset = [
            Setting::new("gamma", "10").expect("on the table"),
            Setting::new("style", "new").expect("on the table"),
        ];
        let own = [("LARP_FRAME_RATE", "60")];
        let expected = b"[picture]\nframe_rate = 60\ngamma = 10\n";
        let menu = b"style = new\n";

        let first = prepare(&data, &saves, 0, &settings, &preset, &own);
        stop_after_files(1);
        let stopped = commit(&first.planned, &data);
        stop_after_files(0);
        assert!(stopped.is_err(), "the stop between files");
        let file = saves.join("00000000/settings.ini");
        assert_eq!(
            std::fs::read(&file).expect("read the first file"),
            expected,
            "the first file is whole"
        );
        assert!(
            !saves.join("00000000/menu_style.ini").exists(),
            "the second file is not written"
        );
        let record = data.join("save-store/00000000/graphics.json");
        let pending: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&record).expect("the pending record"))
                .expect("the pending record is JSON");
        assert_eq!(
            pending["pending"]["game/data/00000000"]["gamma"]["after"], "10",
            "the pending record names the line that comes"
        );
        assert_eq!(
            pending["pending"]["game/data/00000000"]["style"]["after"], "new",
            "the pending record names every line that comes"
        );

        let next = prepare(&data, &saves, 0, &settings, &preset, &own);
        commit(&next.planned, &data).expect("the next start writes the rest");
        assert_eq!(std::fs::read(&file).expect("read the first file"), expected);
        assert_eq!(
            std::fs::read(saves.join("00000000/menu_style.ini")).expect("read the menu file"),
            menu
        );
        assert!(!saves.join("00000000/controls.ini").exists());
        let final_record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&record).expect("the final record"))
                .expect("the final record is JSON");
        assert!(
            final_record.get("pending").is_none(),
            "the final record clears the pending lines"
        );
    }

    #[test]
    fn a_start_stopped_after_a_custom_line_is_recovered_and_put_back_when_the_switch_is_off() {
        for before in [Some("old"), None] {
            let (_folder, data, saves) = fixture();
            let mut settings = Settings::default();
            settings.lists_off = true;
            let overrides = Overrides::of(&settings);
            let preset = [overrides
                .setting("foo", "new", Some(Destination::Picture))
                .expect("custom")];
            let file = saves.join("00000000/settings.ini");
            if let Some(before) = before {
                std::fs::create_dir_all(saves.join("00000000")).expect("the title folder");
                std::fs::write(&file, format!("[picture]\nfoo = {before}\n"))
                    .expect("the person's file");
            }
            let first = prepare(&data, &saves, 0, &settings, &preset, &[]);
            stop_after_files(1);
            assert!(commit(&first.planned, &data).is_err());
            stop_after_files(0);
            let text = std::fs::read_to_string(&file).expect("settings.ini");
            assert!(text.lines().any(|line| line == "foo = new"), "{text}");
            let record_path = data.join("save-store/00000000/graphics.json");
            let pending: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&record_path).expect("the pending record"))
                    .expect("the pending record is JSON");
            assert_eq!(
                pending["pending"]["game/data/00000000"]["picture/foo"]["after"],
                "new"
            );
            // The next start recognises SixStar's line and keeps the person's original.
            let next = prepare(&data, &saves, 0, &settings, &preset, &[]);
            commit(&next.planned, &data).expect("the next start");
            let final_record: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&record_path).expect("the final record"))
                    .expect("the final record is JSON");
            assert!(final_record.get("pending").is_none(), "{final_record}");
            assert_eq!(
                final_record["folders"]["game/data/00000000"]["picture/foo"],
                "new"
            );
            if before.is_some() {
                assert_eq!(
                    final_record["originals"]["game/data/00000000"]["picture/foo"],
                    "old"
                );
            } else {
                assert!(final_record.get("originals").is_none(), "{final_record}");
            }
            // With the switch off the line goes back to the person's, or goes away.
            settings.lists_off = false;
            let off = prepare(&data, &saves, 0, &settings, &[], &[]);
            commit(&off.planned, &data).expect("the switch-off start");
            let text = std::fs::read_to_string(&file).expect("settings.ini");
            match before {
                Some(old) => {
                    assert!(
                        text.lines().any(|line| line == format!("foo = {old}")),
                        "{text}"
                    );
                    assert!(!text.lines().any(|line| line == "foo = new"), "{text}");
                }
                None => assert!(!text.contains("foo"), "{text}"),
            }
        }
    }
}
