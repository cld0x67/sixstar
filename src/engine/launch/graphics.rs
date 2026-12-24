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
    ALLOWED, Allowed, DefaultValue, Destination, F10, Overrides, Place, Setting,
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
        let (files, record) = read_snapshot(&layout, self.data_folder)?;
        let own = self.own_list();
        let states = classify(&files, &record, self.settings, self.preset, &own);
        Ok(states.into_iter().filter_map(|state| state.open).collect())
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
        let (files, record) = read_snapshot(&layout, self.data_folder)?;
        let own = self.own_list();
        let states = classify(&files, &record, self.settings, self.preset, &own);
        let mut changes = BTreeMap::new();
        let mut entries = record.entries.clone();
        for state in &states {
            match &state.action {
                Action::Open => {
                    if let Some(change) = &state.open
                        && let Some(value) =
                            kept_value(state.allowed, &change.file, Overrides::of(self.settings))
                    {
                        changes.insert(state.allowed.name.to_owned(), value);
                        continue;
                    }
                    entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                }
                Action::LeftAlone | Action::Keep | Action::Write(_) | Action::Launch(_) => {
                    if !state.keep_record {
                        entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    }
                }
            }
        }
        write_record(&layout, self.data_folder, &record, &entries)?;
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
        let (files, record) = read_snapshot(&layout, self.data_folder)?;
        let own = self.own_list();
        let states = classify(&files, &record, self.settings, self.preset, &own);
        let mut entries = record.entries.clone();
        for state in &states {
            if state.keep_record && !answered.contains(state.allowed.name) {
                continue;
            }
            entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
        }
        write_record(&layout, self.data_folder, &record, &entries)?;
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
        let (files, record) = read_snapshot(&layout, self.data_folder)?;
        let own = self.own_list();
        let mut entries = record.entries.clone();
        for state in classify(&files, &record, self.settings, self.preset, &own) {
            if state.allowed.name == name {
                entries.insert(name.to_owned(), state.file_value);
            }
        }
        write_record(&layout, self.data_folder, &record, &entries)?;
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
        let (mut files, record) = read_snapshot(&layout, self.data_folder)?;
        let original = files.clone();
        let defaults = Defaults::of(&files);
        let own = self.own_list();
        let states = classify(&files, &record, self.settings, self.preset, &own);
        if !states.iter().any(|state| state.action == Action::Open) {
            return Ok(());
        }
        let mut entries = record.entries.clone();
        let overrides = Overrides::of(self.settings);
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
                        entries.insert(
                            state.allowed.name.to_owned(),
                            record_value(f10, &defaults, &value),
                        );
                    } else {
                        entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    }
                }
                Action::LeftAlone | Action::Keep | Action::Write(_) | Action::Launch(_) => {
                    if !state.keep_record {
                        entries.insert(state.allowed.name.to_owned(), state.file_value.clone());
                    }
                }
            }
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
        let planned = Planned {
            files: written_files,
            record: Some(Written {
                name: RECORD_FILE,
                temp: RECORD_TEMP,
                path: layout.record_dir.join(RECORD_FILE),
                bytes: record.bytes(&entries),
                values: Vec::new(),
                before: record.original,
            }),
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
    let defaults = Defaults::of(&files);
    let overrides = Overrides::of(settings);
    let states = classify(&files, &record, settings, preset, own);
    let mut entries = record.entries.clone();
    let mut originals = record.originals.clone();
    let mut routes = BTreeMap::new();
    let mut listed: [Vec<(String, String)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for state in &states {
        let allowed = state.allowed;
        let Some(f10) = &allowed.f10 else {
            continue;
        };
        match &state.action {
            Action::Open => {}
            Action::LeftAlone | Action::Keep => {
                if !state.keep_record {
                    entries.insert(allowed.name.to_owned(), state.file_value.clone());
                }
            }
            Action::Launch(place) => {
                routes.insert(allowed.name, *place);
                if !state.keep_record {
                    entries.insert(allowed.name.to_owned(), state.file_value.clone());
                }
            }
            Action::Write(value) => {
                apply_write(&mut files, allowed, value, overrides);
                if !state.keep_record {
                    entries.insert(allowed.name.to_owned(), record_value(f10, &defaults, value));
                }
                if let Some(text) = written_text(f10, value) {
                    listed[kind_index(f10.saved)].push((f10.key.to_owned(), text));
                } else if value != DEFAULT
                    && allowed.place == Place::File
                    && overrides.setting(allowed.name, value, None).is_ok()
                {
                    listed[kind_index(f10.saved)].push((f10.key.to_owned(), value.clone()));
                }
            }
        }
        if state.keep_record {
            entries.insert(allowed.name.to_owned(), UNANSWERED.to_owned());
        }
    }
    // Keys the table lacks that the lists switch let through: written under their section as
    // typed, after any table option, and recorded so a later start with the switch off puts back
    // a line SixStar wrote and the game left as it was.
    let mut custom: BTreeMap<String, (Destination, String, String)> = BTreeMap::new();
    for setting in preset {
        if let Some((section, key)) = setting.custom() {
            custom.insert(
                setting.name().to_owned(),
                (section, key.to_owned(), setting.value().to_owned()),
            );
        }
    }
    for (name, (section, key, value)) in &custom {
        let existing = files.file(*section).custom_value(key);
        // A line the person's file already holds with this value is not SixStar's to write or to
        // record: with the switch off, SixStar leaves it where it was.
        if existing.as_deref() == Some(value.as_str()) {
            if entries.contains_key(name) {
                entries.insert(name.clone(), value.clone());
            } else {
                originals.remove(name);
            }
        } else {
            if !entries.contains_key(name) {
                match &existing {
                    // Put back the value larp's file held before SixStar wrote over it.
                    Some(old) => {
                        originals.insert(name.clone(), old.clone());
                    }
                    None => {
                        originals.remove(name);
                    }
                }
            } else if existing.is_none() {
                originals.remove(name);
            }
            files.file_mut(*section).set_custom(*section, key, value);
            entries.insert(name.clone(), value.clone());
        }
        listed[kind_index(*section)].push((key.clone(), value.clone()));
    }
    let gone: Vec<String> = entries
        .keys()
        .filter(|name| !custom.contains_key(*name) && split_custom(name).is_some())
        .cloned()
        .collect();
    for name in gone {
        let original = originals.remove(&name);
        let Some(value) = entries.remove(&name) else {
            continue;
        };
        let Some((section, key)) = split_custom(&name) else {
            continue;
        };
        match original {
            Some(old) => files
                .file_mut(section)
                .restore_custom(section, key, &value, &old),
            None => files.file_mut(section).remove_custom(key, &value),
        }
    }
    record.originals = originals;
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
                bytes: record.bytes(&entries),
                values: Vec::new(),
                before: record.original,
            }),
            refuse: None,
        },
        routes,
    })
}

/// Writes what `prepare` planned: the three files, then the record. Called inside `launch::start`
/// after the game lock is held, and by `restore`. A file or record that is no longer what the plan
/// read refuses the start before anything is written, and one whose bytes would stay the same is
/// not written; a file that would be empty is not created.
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
        && needs_write(&record.bytes, record.before.as_deref())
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
) -> Result<(), Failure> {
    let planned = Planned {
        files: Vec::new(),
        record: Some(Written {
            name: RECORD_FILE,
            temp: RECORD_TEMP,
            path: layout.record_dir.join(RECORD_FILE),
            bytes: record.bytes(entries),
            values: Vec::new(),
            before: record.original.clone(),
        }),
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
    /// For a key the table lacks that SixStar wrote over a line larp's file already had: the
    /// value that line held, put back when the key is no longer set.
    originals: BTreeMap<String, String>,
    original: Option<Vec<u8>>,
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
        Self {
            root,
            key: key.to_owned(),
            entries,
            originals,
            original,
        }
    }

    fn bytes(&self, entries: &BTreeMap<String, String>) -> Vec<u8> {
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
        let mut originals = match root.remove("originals") {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if self.originals.is_empty() {
            originals.remove(&self.key);
        } else {
            originals.insert(
                self.key.clone(),
                Value::Object(
                    self.originals
                        .iter()
                        .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                        .collect(),
                ),
            );
        }
        if originals.is_empty() {
            root.remove("originals");
        } else {
            root.insert("originals".to_owned(), Value::Object(originals));
        }
        if !root.contains_key("version") {
            root.insert("version".to_owned(), Value::from(1));
        }
        serde_json::to_vec(&Value::Object(root)).expect("a record of strings serializes")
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
            };
            (Action::Open, Some(change))
        } else if let Some(recorded) = &recorded_canonical
            && !unanswered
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
        let Some(allowed) = ALLOWED.iter().find(|allowed| allowed.name == name.as_str()) else {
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

    /// A key the table lacks that the lists switch let through: `key = value` in place of the
    /// key's last line, or at the end of its section, as larp's own menu writes it. `control.ini`
    /// keys larp reads in any case, so its key is matched that way.
    fn set_custom(&mut self, section: Destination, key: &str, value: &str) {
        let written = match self.kind {
            Kind::Settings => quoted(value),
            Kind::Menu | Kind::Controls => value.to_owned(),
        };
        let found = self
            .lines
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, line)| {
                parse_entry(self.kind, self.encoding, &line.units)
                    .filter(|entry| custom_key_matches(self.kind, key, &entry.key))
                    .map(|entry| (index, entry.span))
            });
        if let Some((index, span)) = found {
            self.replace_value(index, span, &written);
            return;
        }
        let line = format!("{key} = {written}");
        let header = (self.kind == Kind::Settings).then_some(match section {
            Destination::Untested => "[untested]",
            Destination::Picture | Destination::MenuStyle | Destination::Controls => "[picture]",
        });
        self.insert_line(&line, header);
    }

    /// Takes back the line SixStar wrote for a key the table lacks, when it is the last line of
    /// that key and still holds the value SixStar wrote; a value changed since stays.
    fn remove_custom(&mut self, key: &str, value: &str) {
        let found = self
            .lines
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, line)| {
                parse_entry(self.kind, self.encoding, &line.units)
                    .filter(|entry| custom_key_matches(self.kind, key, &entry.key))
                    .map(|entry| (index, entry.value))
            });
        if let Some((index, found)) = found
            && found == value
        {
            self.lines.remove(index);
        }
    }

    /// The value larp's file holds for the custom key `key` on its last line, when it has one.
    fn custom_value(&self, key: &str) -> Option<String> {
        self.lines.iter().rev().find_map(|line| {
            parse_entry(self.kind, self.encoding, &line.units)
                .filter(|entry| custom_key_matches(self.kind, key, &entry.key))
                .map(|entry| entry.value)
        })
    }

    /// Puts back the value larp's file held before SixStar wrote `written` for the key, when the
    /// line still holds that value; a value changed since stays.
    fn restore_custom(&mut self, section: Destination, key: &str, written: &str, old: &str) {
        let found = self.lines.iter().rev().find_map(|line| {
            parse_entry(self.kind, self.encoding, &line.units)
                .filter(|entry| custom_key_matches(self.kind, key, &entry.key))
                .map(|entry| entry.value)
        });
        if found.as_deref() == Some(written) {
            self.set_custom(section, key, old);
        }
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

/// A custom value as larp's `settings.ini` writer writes it: in double quotes when written plain
/// it would not read back as itself.
fn quoted(value: &str) -> String {
    if value.contains([';', '#']) || value.trim() != value || value.starts_with('"') {
        format!("\"{value}\"")
    } else {
        value.to_owned()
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
        assert!(
            !data.join("save-store/00000000/graphics.json").exists(),
            "the record comes after the files"
        );

        let next = prepare(&data, &saves, 0, &settings, &preset, &own);
        commit(&next.planned, &data).expect("the next start writes the rest");
        assert_eq!(std::fs::read(&file).expect("read the first file"), expected);
        assert_eq!(
            std::fs::read(saves.join("00000000/menu_style.ini")).expect("read the menu file"),
            menu
        );
        assert!(!saves.join("00000000/controls.ini").exists());
        assert!(data.join("save-store/00000000/graphics.json").exists());
    }
}
