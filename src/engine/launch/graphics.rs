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
use super::saved;
use crate::engine::list::{
    ALLOWED, Allowed, Brought, DefaultValue, Destination, F10, Overrides, Place, Rules, Setting,
    custom_text, custom_valid, split_custom,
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
#[derive(Debug, Clone)]
pub struct Target<'a> {
    data_folder: &'a Path,
    saves_root: &'a Path,
    title_id: u32,
    settings: &'a Settings,
    preset: &'a [Setting],
    own: &'a [(&'static str, &'static str)],
    rules: Rules,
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
            rules: Rules::default(),
        }
    }

    /// Adds the values SixStar gives larp for this card and larp's executable beyond the fixed
    /// ones, as [`own_defaults`] gives them.
    #[must_use]
    pub fn with_own(mut self, own: &'a [(&'static str, &'static str)]) -> Self {
        self.own = own;
        self
    }

    /// Adds the rows and swaps of the build the start chooses, as its entry or record gives them.
    #[must_use]
    pub fn with_rules(mut self, rules: Rules) -> Self {
        self.rules = rules;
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
        let (own, given) = (self.own_list(), self.given());
        let states = classify(&files, &record, self.settings, &given, &own, &self.rules);
        let customs = custom_states(&files, &record, &given);
        Ok(states
            .into_iter()
            .filter_map(|state| state.open)
            .chain(customs.into_iter().filter_map(|state| state.open))
            .collect())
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
        let (own, given) = (self.own_list(), self.given());
        let overrides = Overrides::of(self.settings);
        let mut changes = BTreeMap::new();
        let mut marks = record.marks.clone();
        for state in classify(&files, &record, self.settings, &given, &own, &self.rules) {
            let name = state.allowed.name;
            if matches!(state.action, Action::Untouched | Action::Given(_)) {
                continue;
            }
            if state.action == Action::Open {
                match kept_value(state.allowed, &state.file_value, overrides) {
                    Some(value) => {
                        changes.insert(name.to_owned(), value);
                    }
                    None => {
                        marks.insert(name.to_owned(), Mark::kept(self.settings, state));
                    }
                }
            } else if !state.keep_record {
                hold(&mut marks, name, state.file_value);
            }
        }
        for state in custom_states(&files, &record, &given) {
            if state.action != CustomAction::Open {
                continue;
            }
            match state.file {
                Some(held) if held.can_be_written(state.section, &state.key) => {
                    changes.insert(state.name, held.value);
                }
                Some(held) => {
                    marks.insert(state.name, Mark::settled(held.value));
                }
                None => {
                    marks.remove(&state.name);
                }
            }
        }
        write_record(&layout, self.data_folder, &record, &marks)?;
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
        let (own, given) = (self.own_list(), self.given());
        let mut marks = record.marks.clone();
        for state in classify(&files, &record, self.settings, &given, &own, &self.rules) {
            let name = state.allowed.name;
            if matches!(state.action, Action::Untouched | Action::Given(_)) {
                continue;
            }
            if answered.contains(name) {
                let mut mark = Mark::kept(self.settings, state);
                mark.sixstar = true;
                marks.insert(name.to_owned(), mark);
            } else if !state.keep_record {
                hold(&mut marks, name, state.file_value);
            }
        }
        for state in custom_states(&files, &record, &given) {
            if !answered.contains(&state.name) {
                continue;
            }
            marks.remove(&state.name);
            if let Some(held) = state.file {
                // Where SixStar wrote the line first, the person's own words over it are what
                // stood there from now on.
                let mark = Mark {
                    value: held.value,
                    free: false,
                    original: Some(held.raw),
                    decision: None,
                    sixstar: false,
                };
                marks.insert(state.name, mark);
            }
        }
        write_record(&layout, self.data_folder, &record, &marks)?;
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
        let (own, given) = (self.own_list(), self.given());
        let mut marks = record.marks.clone();
        for state in classify(&files, &record, self.settings, &given, &own, &self.rules) {
            if state.allowed.name == name
                && !matches!(state.action, Action::Untouched | Action::Given(_))
            {
                give_way(&mut marks, state);
            }
        }
        write_record(&layout, self.data_folder, &record, &marks)?;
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
        let (own, given) = (self.own_list(), self.given());
        let overrides = Overrides::of(self.settings);
        let states = classify(&files, &record, self.settings, &given, &own, &self.rules);
        let customs = custom_states(&files, &record, &given);
        let any_open = states.iter().any(|state| state.action == Action::Open)
            || customs
                .iter()
                .any(|state| state.action == CustomAction::Open);
        if !any_open {
            if reconciled {
                write_record(&layout, self.data_folder, &record, &record.marks)?;
            }
            return Ok(());
        }
        let mut marks = record.marks.clone();
        for state in states {
            let name = state.allowed.name;
            if matches!(state.action, Action::Untouched | Action::Given(_)) {
                continue;
            }
            let Some(f10) = &state.allowed.f10 else {
                continue;
            };
            if state.action != Action::Open {
                if !state.keep_record {
                    hold(&mut marks, name, state.file_value);
                }
                continue;
            }
            let value = state.effective.as_deref().unwrap_or(DEFAULT);
            let free = is_free(state.allowed, value, overrides);
            if value != DEFAULT && !free && f10.write(value).is_none() {
                // It goes by variable or argument: the file has no text for it.
                give_way(&mut marks, state);
                continue;
            }
            apply_write(&mut files, f10, value, free);
            let before = marks.remove(name).filter(|_| free);
            let value = record_value(f10, &defaults, value);
            let mark = Mark {
                free,
                original: before.and_then(|mark| mark.original),
                decision: if free {
                    Some(Decision::now(self.settings, name))
                } else {
                    Decision::behind(&value, &state.default, self.settings, name)
                },
                sixstar: true,
                value,
            };
            marks.insert(name.to_owned(), mark);
        }
        for state in customs {
            if state.action == CustomAction::Open
                && let Some(effective) = state.effective
            {
                files.file_mut(state.section).write(
                    Slot::Custom(state.section, &state.key),
                    &custom_text(state.section, &effective),
                );
                hold(&mut marks, &state.name, effective);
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
        let record_bytes = record.bytes(&marks, &BTreeMap::new());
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

    /// What the start with these settings gives larp, as `launch::plan` hands it to [`prepare`].
    fn given(&self) -> Vec<Setting> {
        saved::given(self.settings, self.preset)
    }
}

/// What `prepare` decided for a start: the files to write, and the F10 options whose values go by
/// variable or argument.
pub(super) struct Prepared {
    pub(super) planned: Planned,
    pub(super) routes: BTreeMap<&'static str, (Place, String)>,
}

/// Plans larp's files for a start. Reads the files and the record, and writes nothing.
pub(super) fn prepare(
    data_folder: &Path,
    saves_root: &Path,
    title_id: u32,
    settings: &Settings,
    preset: &[Setting],
    own: &[(&'static str, &'static str)],
    rules: &Rules,
) -> Prepared {
    match prepare_inner(
        data_folder,
        saves_root,
        title_id,
        settings,
        preset,
        own,
        rules,
    ) {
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
    rules: &Rules,
) -> Result<Prepared, Failure> {
    let layout = Layout::new(data_folder, saves_root, title_id)?;
    let (mut files, record) = read_reconciled(&layout, data_folder)?;
    let defaults = Defaults::of(&files);
    let overrides = Overrides::of(settings);
    let mut marks = record.marks.clone();
    let mut pending: BTreeMap<String, Pending> = BTreeMap::new();
    let mut routes = BTreeMap::new();
    let mut listed: [Vec<(String, String)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for state in classify(&files, &record, settings, preset, own, rules) {
        let allowed = state.allowed;
        let name = allowed.name;
        let Some(f10) = &allowed.f10 else {
            continue;
        };
        let slot = Slot::Row(f10);
        let before = files.raw(slot);
        let listed = &mut listed[kind_index(f10.saved)];
        match state.action {
            Action::Open | Action::Untouched => continue,
            Action::Given(place) => {
                if let Some(value) = &state.effective {
                    routes.insert(name, (place, value.clone()));
                }
                continue;
            }
            Action::LeftAlone | Action::Keep | Action::Launch(_) => {
                let value = if state.keep_record {
                    UNANSWERED.to_owned()
                } else {
                    state.file_value
                };
                let mark = hold(&mut marks, name, value);
                if let Action::Launch(place) = state.action {
                    if let Some(value) = &state.effective {
                        routes.insert(name, (place, value.clone()));
                    }
                } else if state.action == Action::Keep {
                    // Nobody sets it: whatever comes into the line from here on is larp's, and what
                    // stood under a value the person took back stays gone.
                    if mark
                        .decision
                        .take()
                        .is_some_and(|by| by.is_over(settings, name, false))
                    {
                        mark.free = false;
                        mark.original = None;
                    }
                } else {
                    // From here on the value stands by what the person has decided until now, also
                    // where an older launcher recorded it or the settings lost their counts.
                    let now = Decision::now(settings, name);
                    if now.change.is_none() {
                        mark.decision = Some(now);
                    }
                }
                continue;
            }
            Action::Write(value) => {
                let free = is_free(allowed, &value, overrides);
                let old = marks.get(name);
                // A line the person's file already holds with this free value is not SixStar's to
                // write or to record: with the switch off, SixStar leaves it where it was.
                if free && old.is_none() && state.file_value == canonical_file(f10, &value) {
                    listed.push((f10.key.to_owned(), value));
                    continue;
                }
                let original = match old {
                    _ if !free => None,
                    Some(mark) if mark.free => mark.original.clone(),
                    Some(mark) if may_be_sixstars(allowed, &mark.value, &defaults) => None,
                    Some(_) | None => before.clone(),
                };
                apply_write(&mut files, f10, &value, free);
                let written = record_value(f10, &defaults, &value);
                let mark = Mark {
                    free,
                    original,
                    // A free value stands by a decision even where larp reads it as its default.
                    decision: if free {
                        Some(Decision::now(settings, name))
                    } else {
                        Decision::behind(&written, &state.default, settings, name)
                    },
                    sixstar: true,
                    value: if state.keep_record {
                        UNANSWERED.to_owned()
                    } else {
                        written
                    },
                };
                marks.insert(name.to_owned(), mark);
                if let Some(text) = f10.write(&value).or_else(|| free.then_some(value)) {
                    listed.push((f10.key.to_owned(), text));
                }
            }
            Action::ReleaseFree => {
                // A line that already sits at larp's default stays: only SixStar's hold on it ends.
                if let Some(mark) = marks
                    .get(name)
                    .filter(|mark| mark.value == state.file_value)
                {
                    release_row(files.file_mut(f10.saved), f10, mark);
                    if mark.original.is_none()
                        && let Some(text) = f10.write(DEFAULT)
                    {
                        listed.push((f10.key.to_owned(), text));
                    }
                }
                let value = files.value_of(f10).unwrap_or_else(|| state.default.clone());
                let mut decision = Decision::behind(&value, &state.default, settings, name);
                if let Some(decision) = &mut decision {
                    // What came back stood there before the change the lists refuse now, which
                    // counts once more as soon as they take it.
                    decision.change = None;
                }
                let mark = Mark {
                    decision,
                    ..Mark::settled(value)
                };
                marks.insert(name.to_owned(), mark);
            }
        }
        note_change(&mut pending, name, before, files.raw(slot), &marks);
    }
    // Keys the table lacks that the lists switch let through: written under their section as
    // typed, after any table option, and recorded so a later start with the switch off puts back
    // what stood there.
    let refused = saved::left_out_changes(settings);
    for state in custom_states(&files, &record, preset) {
        let name = &state.name;
        let slot = Slot::Custom(state.section, &state.key);
        let before = files.raw(slot);
        let listed = &mut listed[kind_index(state.section)];
        match state.action {
            CustomAction::Open | CustomAction::LeftAlone => continue,
            CustomAction::ReleaseUntouched => {
                if refused.iter().any(|entry| entry.name == *name) {
                    // The entry is still saved: a line changed since SixStar wrote it stays
                    // unanswered for the start that takes the entry again.
                    hold(&mut marks, name, UNANSWERED.to_owned());
                } else {
                    marks.remove(name);
                }
                continue;
            }
            CustomAction::Unchanged | CustomAction::KeepUnanswered => {
                if state.action == CustomAction::KeepUnanswered {
                    hold(&mut marks, name, UNANSWERED.to_owned());
                }
                if let Some(value) = state.effective {
                    listed.push((state.key.clone(), value));
                }
                continue;
            }
            CustomAction::Write(value) => {
                files
                    .file_mut(state.section)
                    .write(slot, &custom_text(state.section, &value));
                let original = match marks.remove(name) {
                    Some(mark) => mark.original,
                    None => before.clone(),
                };
                let mark = Mark {
                    value: value.clone(),
                    free: false,
                    original,
                    decision: None,
                    sixstar: false,
                };
                marks.insert(name.clone(), mark);
                listed.push((state.key.clone(), value));
            }
            CustomAction::Release => {
                if let Some(mark) = marks.remove(name) {
                    let file = files.file_mut(state.section);
                    match &mark.original {
                        Some(original) => file.put_back(slot, original),
                        None => {
                            file.take_back(slot, &mark.value);
                        }
                    }
                }
            }
        }
        note_change(&mut pending, name, before, files.raw(slot), &marks);
    }
    let record_bytes = record.bytes(&marks, &BTreeMap::new());
    let record_path = layout.record_dir.join(RECORD_FILE);
    check_record_size(&record_path, &record_bytes)?;
    let pending_bytes = (!pending.is_empty()).then(|| record.bytes(&record.marks, &pending));
    if let Some(bytes) = &pending_bytes {
        check_record_size(&record_path, bytes)?;
    }
    let pending_written = pending_bytes.map(|bytes| Written {
        name: RECORD_FILE,
        temp: RECORD_TEMP,
        path: record_path.clone(),
        bytes,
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
                path: record_path,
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

/// Notes a line the start is about to change, with what the record then says of it.
fn note_change(
    pending: &mut BTreeMap<String, Pending>,
    name: &str,
    before: Option<Raw>,
    after: Option<Raw>,
    marks: &BTreeMap<String, Mark>,
) {
    if before != after {
        let then = marks.get(name).cloned();
        let change = Pending {
            before,
            after,
            then,
        };
        pending.insert(name.to_owned(), change);
    }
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
    for record in planned.record.iter().chain(planned.pending.iter()) {
        check_record_size(&record.path, &record.bytes)?;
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

/// Refuses a record its own reader would not take back whole, up to [`LIMIT`].
fn check_record_size(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    if bytes.len() as u64 > LIMIT {
        return Err(Failure::new(path, "the record would be larger than 1 MiB"));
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
    marks: &BTreeMap<String, Mark>,
) -> Result<(), Failure> {
    let planned = Planned {
        files: Vec::new(),
        record: Some(Written {
            name: RECORD_FILE,
            temp: RECORD_TEMP,
            path: layout.record_dir.join(RECORD_FILE),
            bytes: record.bytes(marks, &BTreeMap::new()),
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

/// larp's three raw settings files as another port wrote them in its title folder, read the way a
/// start reads SixStar's own.
#[derive(Debug, Clone)]
pub struct RawSettings {
    files: FileSet,
}

impl RawSettings {
    /// Reads `settings.ini`, `menu_style.ini` and `controls.ini` in `folder`; `Ok(None)` when the
    /// folder holds none of them.
    ///
    /// # Errors
    ///
    /// [`Error::File`] when a link, a folder or a file over 1 MiB lies where one belongs, or a
    /// file cannot be read as larp's text.
    pub fn read(folder: &Path) -> Result<Option<Self>, Error> {
        let settings_raw =
            fs::read_file(folder, folder, SETTINGS_FILE, LIMIT).map_err(Error::from)?;
        let menu_raw = fs::read_file(folder, folder, MENU_FILE, LIMIT).map_err(Error::from)?;
        let controls_raw =
            fs::read_file(folder, folder, CONTROLS_FILE, LIMIT).map_err(Error::from)?;
        if settings_raw.is_none() && menu_raw.is_none() && controls_raw.is_none() {
            return Ok(None);
        }
        let parse = |kind, raw, name: &str| {
            TextFile::parse(kind, raw)
                .map_err(|reason| Error::from(Failure::new(folder.join(name), reason)))
        };
        Ok(Some(Self {
            files: FileSet {
                settings: parse(Kind::Settings, settings_raw, SETTINGS_FILE)?,
                menu: parse(Kind::Menu, menu_raw, MENU_FILE)?,
                controls: parse(Kind::Controls, controls_raw, CONTROLS_FILE)?,
            },
        }))
    }

    /// The value the option's own file holds for it as larp's reader gets it, `None` when no line
    /// gives a value.
    pub fn value(&self, option: &F10) -> Option<String> {
        self.files.value_of(option)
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
            Destination::Picture | Destination::Untested | Destination::Layer => &self.settings,
            Destination::MenuStyle => &self.menu,
            Destination::Controls => &self.controls,
        }
    }

    fn file_mut(&mut self, destination: Destination) -> &mut TextFile {
        match destination {
            Destination::Picture | Destination::Untested | Destination::Layer => &mut self.settings,
            Destination::MenuStyle => &mut self.menu,
            Destination::Controls => &mut self.controls,
        }
    }

    /// What stands in the file at `slot`, when a line of it is there.
    fn held(&self, slot: Slot<'_>) -> Option<Held> {
        let file = self.file(slot.section());
        let (index, entry) = file.line_of(slot)?;
        let (start, end) = entry.span;
        Some(Held {
            raw: Raw::of(file.encoding, &file.lines[index].units[start..end]),
            value: entry.value,
        })
    }

    fn raw(&self, slot: Slot<'_>) -> Option<Raw> {
        self.held(slot).map(|held| held.raw)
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

/// A line of larp's files SixStar may write.
#[derive(Debug, Clone, Copy)]
enum Slot<'a> {
    /// An F10 option's, by any name larp's reader takes for it.
    Row(&'a F10),
    /// One for a key the table lacks, in its section alone.
    Custom(Destination, &'a str),
}

impl<'a> Slot<'a> {
    /// The line the record knows by `name`: a custom setting's name or a table row's.
    fn named(name: &'a str) -> Option<Self> {
        if let Some((section, key)) = split_custom(name) {
            return Some(Self::Custom(section, key));
        }
        let allowed = ALLOWED.iter().find(|allowed| allowed.name == name)?;
        allowed.f10.as_ref().map(Self::Row)
    }

    fn section(self) -> Destination {
        match self {
            Self::Row(f10) => f10.saved,
            Self::Custom(section, _) => section,
        }
    }

    fn key(self) -> &'a str {
        match self {
            Self::Row(f10) => f10.key,
            Self::Custom(_, key) => key,
        }
    }
}

/// What stands behind the `=` of a line, in the file's own bytes: an old file of the person's may
/// hold bytes that are no text, which a decoded value would lose.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Raw {
    Text(String),
    /// Bytes of a file without a UTF-16 mark that are no UTF-8.
    Bytes(Vec<u8>),
    /// Units of a UTF-16 file that are no text.
    Wide(Vec<u16>),
}

impl Raw {
    fn of(encoding: Encoding, units: &[u16]) -> Self {
        match encoding {
            Encoding::Utf8 => String::from_utf8(unit_bytes(units))
                .map_or_else(|error| Self::Bytes(error.into_bytes()), Self::Text),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                String::from_utf16(units).map_or_else(|_| Self::Wide(units.to_vec()), Self::Text)
            }
        }
    }

    /// The units a file of `encoding` holds it in. larp saves a file anew as UTF-8, where what is
    /// no text can only come back as its replacement.
    fn units(&self, encoding: Encoding) -> Vec<u16> {
        match (self, encoding) {
            (Self::Text(text), _) => value_units(encoding, text),
            (Self::Bytes(bytes), Encoding::Utf8) => {
                bytes.iter().map(|&byte| u16::from(byte)).collect()
            }
            (Self::Bytes(bytes), Encoding::Utf16Le | Encoding::Utf16Be) => {
                value_units(encoding, &String::from_utf8_lossy(bytes))
            }
            (Self::Wide(units), Encoding::Utf16Le | Encoding::Utf16Be) => units.clone(),
            (Self::Wide(units), Encoding::Utf8) => {
                value_units(encoding, &String::from_utf16_lossy(units))
            }
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Text(text) => Value::String(text.clone()),
            Self::Bytes(bytes) => serde_json::json!({ "bytes": bytes }),
            Self::Wide(units) => serde_json::json!({ "utf16": units }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        if let Some(text) = value.as_str() {
            return Some(Self::Text(text.to_owned()));
        }
        let numbers = |name: &str| {
            let numbers = value.get(name)?.as_array()?;
            numbers
                .iter()
                .map(Value::as_u64)
                .collect::<Option<Vec<_>>>()
        };
        if let Some(bytes) = numbers("bytes") {
            let bytes: Result<_, _> = bytes.into_iter().map(u8::try_from).collect();
            return bytes.ok().map(Self::Bytes);
        }
        let units: Result<_, _> = numbers("utf16")?.into_iter().map(u16::try_from).collect();
        units.ok().map(Self::Wide)
    }
}

/// What a line holds: its bytes, and the value larp's reader takes from them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    raw: Raw,
    value: String,
}

impl Held {
    /// Whether SixStar could write the value there itself, so that it can be the person's change:
    /// text that larp's reader gives back.
    fn can_be_written(&self, section: Destination, key: &str) -> bool {
        matches!(self.raw, Raw::Text(_)) && custom_valid(section, key, &self.value)
    }
}

/// How far the person had decided about an option when its value was settled. A value settled at
/// one point stands until they decide again; saving or picking a preset moves neither field to
/// another decision.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Decision {
    /// [`Settings::decisions_on`] of the option.
    count: u64,
    /// What they set the option to themselves, beside which the value was settled: an older
    /// launcher changes it without counting.
    change: Option<String>,
}

impl Decision {
    fn now(settings: &Settings, name: &str) -> Self {
        let typed = saved::typed_rows(settings).filter(|setting| setting.name() == name);
        let change = typed.last().map(|setting| setting.value().to_owned());
        Self {
            count: settings.decisions_on(name),
            change: change.or_else(|| settings.profile_switches.get(name).cloned()),
        }
    }

    /// The decision a `value` settled now stands by; larp's own `default` needs none.
    fn behind(value: &str, default: &str, settings: &Settings, name: &str) -> Option<Self> {
        (value != default).then(|| Self::now(settings, name))
    }

    /// Whether the person decided again since, by a change that is `in_force` or by taking theirs
    /// back. A change the lists refuse decides nothing until they take it.
    fn is_over(&self, settings: &Settings, name: &str, in_force: bool) -> bool {
        let now = Self::now(settings, name);
        // Settings that were lost count fewer decisions, which is no new one.
        let counted = now.count > self.count;
        match &now.change {
            Some(_) => in_force && (counted || now.change != self.change),
            None => counted,
        }
    }

    /// The decision beside the `value` settled by it, so that an older launcher, which keeps the
    /// entry while it records another value, leaves none for that one.
    fn to_json(&self, value: &str) -> Value {
        let mut map = Map::new();
        map.insert("value".to_owned(), Value::String(value.to_owned()));
        map.insert("count".to_owned(), Value::from(self.count));
        if let Some(change) = &self.change {
            map.insert("change".to_owned(), Value::String(change.clone()));
        }
        Value::Object(map)
    }

    fn from_json(held: &Value, value: &str) -> Option<Self> {
        let text = |key: &str| held.get(key).and_then(Value::as_str);
        if text("value") != Some(value) {
            return None;
        }
        Some(Self {
            count: held.get("count")?.as_u64()?,
            change: text("change").map(str::to_owned),
        })
    }
}

/// What the record says of one line: what stood there before SixStar, and what is settled now.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    /// The value the file held when it was settled last, whoever wrote it, or [`UNANSWERED`].
    value: String,
    /// For a table row: SixStar wrote the value with the lists off, and the table does not take
    /// it. The line goes back once nobody sets it.
    free: bool,
    /// What stood there before SixStar wrote a custom line or a free value, put back when SixStar
    /// lets the line go; `None` where no line stood.
    original: Option<Raw>,
    /// The decision the value stands by, for one SixStar gave or the person kept; `None` for one
    /// larp wrote on its own, larp's default, and one an older launcher recorded.
    decision: Option<Decision>,
    /// SixStar gave the value for a preset or a change; without it a line is larp's own.
    sixstar: bool,
}

impl Mark {
    /// A value nobody has to put back.
    fn settled(value: String) -> Self {
        Self {
            value,
            free: false,
            original: None,
            decision: None,
            sixstar: false,
        }
    }

    /// The option's value in larp's file, which the person just kept.
    fn kept(settings: &Settings, state: OptionState) -> Self {
        let (value, name) = (state.file_value, state.allowed.name);
        Self {
            decision: Decision::behind(&value, &state.default, settings, name),
            ..Self::settled(value)
        }
    }
}

/// Settles `value` for `name` and keeps what the record says of the line before SixStar, and of
/// the decision when the value is still the one it was about.
fn hold<'a>(marks: &'a mut BTreeMap<String, Mark>, name: &str, value: String) -> &'a mut Mark {
    let mark = marks
        .entry(name.to_owned())
        .or_insert_with(|| Mark::settled(value.clone()));
    if mark.value != value {
        mark.value = value;
        mark.decision = None;
        mark.sixstar = false;
    }
    mark
}

/// Settles the option's value in larp's file as one the person decided against: any decision of
/// theirs is a later one, also where they take back the change that goes over it.
fn give_way(marks: &mut BTreeMap<String, Mark>, state: OptionState) {
    let decision = (state.file_value != state.default).then(Decision::default);
    hold(marks, state.allowed.name, state.file_value).decision = decision;
}

#[derive(Debug, Clone)]
struct Record {
    root: Map<String, Value>,
    key: String,
    marks: BTreeMap<String, Mark>,
    /// What a stopped start was about to change in larp's files.
    pending: BTreeMap<String, Pending>,
    original: Option<Vec<u8>>,
}

/// A line a start is about to change.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    /// What stands there, when a line does.
    before: Option<Raw>,
    /// What comes, when a line stays.
    after: Option<Raw>,
    /// What the record says of the line once it is written.
    then: Option<Mark>,
}

impl Pending {
    fn to_json(&self) -> Value {
        let raw = |raw: &Option<Raw>| raw.as_ref().map_or(Value::Null, Raw::to_json);
        let mut map = Map::new();
        map.insert("before".to_owned(), raw(&self.before));
        map.insert("after".to_owned(), raw(&self.after));
        if let Some(mark) = &self.then {
            map.insert("record".to_owned(), Value::String(mark.value.clone()));
            if mark.free {
                map.insert("free".to_owned(), Value::Bool(true));
            }
            if let Some(original) = &mark.original {
                map.insert("original".to_owned(), original.to_json());
            }
            if let Some(decision) = &mark.decision {
                map.insert("decision".to_owned(), decision.to_json(&mark.value));
            }
            if mark.sixstar {
                map.insert("sixstar".to_owned(), Value::Bool(true));
            }
        }
        Value::Object(map)
    }

    fn from_json(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let raw = |name: &str| map.get(name).and_then(Raw::from_json);
        let value = map.get("record").and_then(Value::as_str);
        Some(Self {
            before: raw("before"),
            after: raw("after"),
            then: value.map(|value| Mark {
                value: value.to_owned(),
                free: map.get("free").and_then(Value::as_bool).unwrap_or(false),
                original: raw("original"),
                decision: map
                    .get("decision")
                    .and_then(|held| Decision::from_json(held, value)),
                sixstar: map.get("sixstar").and_then(Value::as_bool).unwrap_or(false),
            }),
        })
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
        let folder = |top: &str| root.get(top)?.as_object()?.get(key);
        let names = |top: &str| folder(top).and_then(Value::as_object).into_iter().flatten();
        let mut marks: BTreeMap<String, Mark> = names("folders")
            .filter_map(|(name, value)| {
                let value = value.as_str()?.to_owned();
                Some((name.clone(), Mark::settled(value)))
            })
            .collect();
        for (name, original) in names("originals") {
            if let Some(mark) = marks.get_mut(name) {
                mark.original = Raw::from_json(original);
            }
        }
        let free = folder("free")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for name in free.filter_map(Value::as_str) {
            if let Some(mark) = marks.get_mut(name) {
                mark.free = true;
            }
        }
        for name in folder("sixstar")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(name) = name.as_str()
                && let Some(mark) = marks.get_mut(name)
            {
                mark.sixstar = true;
            }
        }
        for (name, held) in names("decisions") {
            if let Some(mark) = marks.get_mut(name) {
                mark.decision = Decision::from_json(held, &mark.value);
            }
        }
        let pending = names("pending")
            .filter_map(|(name, value)| Some((name.clone(), Pending::from_json(value)?)))
            .collect();
        Self {
            root,
            key: key.to_owned(),
            marks,
            pending,
            original,
        }
    }

    fn bytes(
        &self,
        marks: &BTreeMap<String, Mark>,
        pending: &BTreeMap<String, Pending>,
    ) -> Vec<u8> {
        let mut root = self.root.clone();
        let mut put = |top: &str, held: Option<Value>| {
            let mut folders = match root.remove(top) {
                Some(Value::Object(map)) => map,
                _ => Map::new(),
            };
            match held {
                Some(held) => folders.insert(self.key.clone(), held),
                None => folders.remove(&self.key),
            };
            if !folders.is_empty() {
                root.insert(top.to_owned(), Value::Object(folders));
            }
        };
        let values: Map<String, Value> = marks
            .iter()
            .map(|(name, mark)| (name.clone(), Value::String(mark.value.clone())))
            .collect();
        put("folders", Some(Value::Object(values)));
        let originals: Map<String, Value> = marks
            .iter()
            .filter_map(|(name, mark)| Some((name.clone(), mark.original.as_ref()?.to_json())))
            .collect();
        put(
            "originals",
            (!originals.is_empty()).then_some(Value::Object(originals)),
        );
        let free: Vec<Value> = marks
            .iter()
            .filter(|(_, mark)| mark.free)
            .map(|(name, _)| Value::String(name.clone()))
            .collect();
        put("free", (!free.is_empty()).then_some(Value::Array(free)));
        let sixstar: Vec<Value> = marks
            .iter()
            .filter(|(_, mark)| mark.sixstar)
            .map(|(name, _)| Value::String(name.clone()))
            .collect();
        put(
            "sixstar",
            (!sixstar.is_empty()).then_some(Value::Array(sixstar)),
        );
        let decisions: Map<String, Value> = marks
            .iter()
            .filter_map(|(name, mark)| {
                let decision = mark.decision.as_ref()?;
                Some((name.clone(), decision.to_json(&mark.value)))
            })
            .collect();
        put(
            "decisions",
            (!decisions.is_empty()).then_some(Value::Object(decisions)),
        );
        let pending: Map<String, Value> = pending
            .iter()
            .map(|(name, pending)| (name.clone(), pending.to_json()))
            .collect();
        put(
            "pending",
            (!pending.is_empty()).then_some(Value::Object(pending)),
        );
        if !root.contains_key("version") {
            root.insert("version".to_owned(), Value::from(1));
        }
        serde_json::to_vec(&Value::Object(root)).expect("a record of strings serializes")
    }
}

/// Settles what a stopped start left in `pending` against the files now, by the files' own bytes:
/// a line holding what was to come is SixStar's write, and the record says of it what the start
/// would have; one still holding what stood before was not written. Anything else is the person's
/// or larp's since: SixStar claims nothing of it, and a line of the person's own stays open until
/// it is answered.
fn reconcile_pending(files: &FileSet, record: &mut Record) {
    for (name, change) in std::mem::take(&mut record.pending) {
        let Some(slot) = Slot::named(&name) else {
            continue;
        };
        let current = files.raw(slot);
        if current == change.after {
            match change.then {
                Some(mark) => record.marks.insert(name, mark),
                None => record.marks.remove(&name),
            };
        } else if current != change.before
            && let Slot::Custom(..) = slot
            && let Some(mark) = change.then
        {
            let mark = Mark {
                value: UNANSWERED.to_owned(),
                ..mark
            };
            record.marks.insert(name, mark);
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
    /// A row the build's `unread` leaves alone: its line, its record mark and an open question
    /// stay exactly as they are.
    Untouched,
    /// A row the build's `unread` gives by variable or argument: the line and the mark stay as
    /// they are and the start passes this value.
    Given(Place),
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
    /// larp's own value, which a missing line leaves it.
    default: String,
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
    rules: &Rules,
) -> Vec<OptionState> {
    let defaults = Defaults::of(files);
    let effective = effective_values(preset, own);
    let overridden = override_names(settings);
    let by_the_person = names_the_person_sets(settings);
    let overrides = Overrides::of(settings);
    let lists_off = overrides.lists_off();
    let typed_files: BTreeSet<&'static str> = saved::typed_rows(settings)
        .filter(|setting| setting.place() == Place::File)
        .filter_map(|setting| setting.allowed().map(|allowed| allowed.name))
        .collect();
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
        let mark = record.marks.get(allowed.name);
        let unanswered = mark.is_some_and(|mark| mark.value == UNANSWERED);
        let free = mark.is_some_and(|mark| mark.free);
        let decision = mark.and_then(|mark| mark.decision.as_ref());
        // Whether the person decided about the option after the recorded value was settled, so
        // that SixStar's value goes over it. A value an older launcher recorded gives way to a
        // change alone, as it did there.
        let in_force = by_the_person.contains(allowed.name);
        let decided_since = decision.map_or(in_force, |decision| {
            decision.is_over(settings, allowed.name, in_force)
        });
        // A value of the person's that stood under a free one gave way to it, and comes back only
        // where the lists refuse the free one now.
        let goes_back = if mark.is_some_and(|mark| stood_outside_the_table(allowed, mark)) {
            !lists_off
        } else {
            !effective.contains_key(allowed.name)
        };
        let recorded_canonical = mark.map(|mark| {
            if unanswered {
                mark.value.clone()
            } else {
                canonical_file(f10, &mark.value)
            }
        });
        let wanted = effective.get(allowed.name).cloned();
        // What a person typed on the Proton page, and a value only the turned-off lists let
        // through, pass as they do with larp itself.
        let ruled = !typed_files.contains(allowed.name)
            && wanted
                .as_deref()
                .is_none_or(|value| !is_free(allowed, value, overrides));
        let brought = ruled.then(|| rules.brought(allowed, wanted.as_deref()));
        let unread = rules.unread_row(allowed);
        let send = match &brought {
            Some(Brought::Variable(_)) => Some(Place::Variable),
            Some(Brought::Argument(_)) => Some(Place::Argument),
            _ => None,
        };
        let effective_value = match &brought {
            Some(Brought::Nothing | Brought::Untouched) => None,
            Some(Brought::Default) => Some(DEFAULT.to_owned()),
            Some(Brought::File(value) | Brought::Variable(value) | Brought::Argument(value)) => {
                Some(value.clone())
            }
            None => wanted,
        };
        if matches!(brought.as_ref(), Some(Brought::Untouched)) || (unread && send.is_some()) {
            let action = match send {
                Some(place) => Action::Given(place),
                None => Action::Untouched,
            };
            states.push(OptionState {
                allowed,
                action,
                file_value,
                default,
                effective: effective_value,
                open: None,
                keep_record: false,
            });
            continue;
        }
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
        } else if !unanswered && free && !in_force && !decided_since && !keep_record && goes_back {
            (Action::ReleaseFree, None)
        } else if let Some(recorded) = &recorded_canonical
            && !unanswered
            && !free
            && *recorded != default
            // Not SixStar's, which writes only what the table takes while the lists are on, and
            // marks what it writes with them off.
            && kept_value(allowed, recorded, Overrides::strict()).is_none()
            && !decided_since
        {
            (Action::LeftAlone, None)
        } else {
            let action = match &effective_value {
                Some(value) if value != DEFAULT => match send {
                    Some(place) => Action::Launch(place),
                    None if f10.write(value).is_some() => Action::Write(value.clone()),
                    None => match allowed.place {
                        Place::Variable => Action::Launch(Place::Variable),
                        Place::Argument => Action::Launch(Place::Argument),
                        Place::File => Action::Write(value.clone()),
                    },
                },
                Some(_) => Action::Write(DEFAULT.to_owned()),
                // A line SixStar did not write stays; one it gave goes back to larp's default.
                None if !mark.is_some_and(|mark| mark.sixstar) => Action::Keep,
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
            default,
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
    file: Option<Held>,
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
    /// Nobody sets the line, and it is no longer SixStar's: the record forgets it.
    ReleaseUntouched,
    /// Nobody sets the line SixStar wrote: what stood there before comes back.
    Release,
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

/// The state of every custom line in larp's files: the custom settings among `given`, what the
/// lists let the start give larp, and every custom line the record still knows.
fn custom_states(files: &FileSet, record: &Record, given: &[Setting]) -> Vec<CustomState> {
    let effective: BTreeMap<&str, &str> = given
        .iter()
        .filter(|setting| setting.custom().is_some())
        .map(|setting| (setting.name(), setting.value()))
        .collect();
    let names: BTreeSet<&str> = effective
        .keys()
        .copied()
        .chain(record.marks.keys().map(String::as_str))
        .collect();
    let mut states = Vec::new();
    for name in names {
        let Some((section, key)) = split_custom(name) else {
            continue;
        };
        let value = effective.get(name).copied();
        let recorded = record.marks.get(name).map(|mark| mark.value.as_str());
        let file = files.held(Slot::Custom(section, key));
        let there = file.as_ref().map(|held| held.value.as_str());
        // Settled as the person's by a Keep: SixStar could not have written it.
        let is_persons = file
            .as_ref()
            .is_some_and(|held| !held.can_be_written(section, key));
        let action = match (value, recorded) {
            (None, None) => continue,
            (None, Some(recorded)) if there != Some(recorded) => CustomAction::ReleaseUntouched,
            (None, Some(_)) if is_persons => CustomAction::LeftAlone,
            (None, Some(_)) => CustomAction::Release,
            (Some(value), None) if there == Some(value) => CustomAction::Unchanged,
            (Some(value), Some(recorded)) if there == Some(value) => {
                if recorded == value {
                    CustomAction::Unchanged
                } else {
                    CustomAction::KeepUnanswered
                }
            }
            (Some(_), Some(recorded)) if there != Some(recorded) => CustomAction::Open,
            (Some(_), Some(_)) if is_persons => CustomAction::LeftAlone,
            (Some(value), _) => CustomAction::Write(value.to_owned()),
        };
        let open = value
            .filter(|_| action == CustomAction::Open)
            .map(|value| custom_change(section, key, value.to_owned(), there));
        states.push(CustomState {
            name: name.to_owned(),
            section,
            key: key.to_owned(),
            effective: value.map(str::to_owned),
            open,
            action,
            file,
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
/// as they are and the variable reaches the game over them.
fn override_names(settings: &Settings) -> BTreeSet<&'static str> {
    saved::typed_rows(settings)
        .filter_map(|setting| setting.allowed())
        .filter(|allowed| allowed.place != Place::File && allowed.f10.is_some())
        .map(|allowed| allowed.name)
        .collect()
}

/// The options the person sets themselves, by a single change or on the Proton page, to a value
/// the lists take.
fn names_the_person_sets(settings: &Settings) -> BTreeSet<&'static str> {
    let overrides = Overrides::of(settings);
    settings
        .profile_switches
        .iter()
        .filter_map(|(name, value)| overrides.setting(name, value, None).ok())
        .chain(saved::typed_rows(settings))
        .filter_map(|setting| setting.allowed())
        .map(|allowed| allowed.name)
        .collect()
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
        Destination::Picture | Destination::Untested | Destination::Layer => DEFAULT.to_owned(),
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

/// Whether `value` goes into larp's file as typed because the lists are off: larp's menu has no
/// choice for it, and the row has no other place.
fn is_free(allowed: &Allowed, value: &str, overrides: Overrides) -> bool {
    value != DEFAULT
        && allowed.place == Place::File
        && allowed.f10.is_some_and(|f10| f10.write(value).is_none())
        && overrides.setting(allowed.name, value, None).is_ok()
}

/// Whether a settled value of a row can be one SixStar wrote with the lists on, which nobody has to
/// have back; one the table does not take, and larp's own default, stood there without SixStar.
fn may_be_sixstars(allowed: &Allowed, settled: &str, defaults: &Defaults) -> bool {
    allowed
        .f10
        .is_some_and(|f10| settled != default_value(&f10, defaults))
        && kept_value(allowed, settled, Overrides::strict()).is_some()
}

/// Whether a value of the person's the table does not take stood in the line before a free one.
fn stood_outside_the_table(allowed: &Allowed, mark: &Mark) -> bool {
    match &mark.original {
        Some(Raw::Text(text)) => {
            let text = text.trim_matches('"');
            !text.trim().is_empty() && kept_value(allowed, text, Overrides::strict()).is_none()
        }
        Some(Raw::Bytes(_) | Raw::Wide(_)) => true,
        None => false,
    }
}

/// Gives the row's line `value`; a [`is_free`] one as typed.
fn apply_write(files: &mut FileSet, f10: &F10, value: &str, free: bool) {
    let file = files.file_mut(f10.saved);
    match f10.write(value) {
        Some(text) => file.write(Slot::Row(f10), &text),
        None if value == DEFAULT => file.remove_key(f10),
        None if free => file.write(Slot::Row(f10), &custom_text(f10.saved, value)),
        None => {}
    }
}

/// Takes SixStar's free value out of a row's line: what stood there comes back, else larp's
/// default.
fn release_row(file: &mut TextFile, f10: &F10, mark: &Mark) {
    let slot = Slot::Row(f10);
    if let Some(original) = &mark.original {
        file.put_back(slot, original);
    } else if let Some(text) = f10.write(DEFAULT) {
        file.write(slot, &text);
    } else if !file.take_back(slot, &mark.value)
        && let Some(text) = f10.write(&default_choice(f10))
    {
        // The person added to the line, which stays with larp's default in it.
        file.write(slot, &text);
    }
}

fn kind_index(destination: Destination) -> usize {
    match destination {
        Destination::Picture | Destination::Untested | Destination::Layer => 0,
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

    /// The line larp reads for `slot`, where one is there: an option's last line in any section,
    /// under its own key before an older one of `controls.ini`; a custom key's last line in its
    /// section.
    fn line_of(&self, slot: Slot<'_>) -> Option<(usize, Entry)> {
        let f10 = match slot {
            Slot::Row(f10) => f10,
            Slot::Custom(section, key) => return self.custom_line(section, key),
        };
        let last = |names: &dyn Fn(&str) -> bool| {
            let mut lines = self.lines.iter().enumerate().rev();
            lines.find_map(|(index, line)| {
                parse_entry(self.kind, self.encoding, &line.units)
                    .filter(|entry| names(&entry.key))
                    .map(|entry| (index, entry))
            })
        };
        match self.kind {
            Kind::Settings | Kind::Menu => last(&|key| key_matches(self.kind, f10, key)),
            Kind::Controls => {
                last(&|key| key == f10.key).or_else(|| last(&|key| f10.matches_key(key)))
            }
        }
    }

    /// Gives `slot`'s line the value `text`, as larp's own menu writes it: in place of the value
    /// that stands there, or on a new line at the end of its section.
    fn write(&mut self, slot: Slot<'_>, text: &str) {
        if let Some((index, entry)) = self.line_of(slot) {
            self.replace_value(index, entry.span, &value_units(self.encoding, text));
            return;
        }
        let line = format!("{} = {text}", slot.key());
        let header = (self.kind == Kind::Settings).then(|| section_header(slot.section()));
        self.insert_line(&line, header);
    }

    /// Puts what stood behind the `=` of `slot`'s line back there.
    fn put_back(&mut self, slot: Slot<'_>, original: &Raw) {
        if let Some((index, entry)) = self.line_of(slot) {
            self.replace_value(index, entry.span, &original.units(self.encoding));
        }
    }

    /// Takes the line SixStar added for `slot` with `value` out again, and says whether it did: a
    /// line the person added to, such as a comment behind the value, is theirs and stays.
    fn take_back(&mut self, slot: Slot<'_>, value: &str) -> bool {
        let Some((index, _)) = self.line_of(slot) else {
            return false;
        };
        let line = format!("{} = {}", slot.key(), custom_text(slot.section(), value));
        let is_as_written = self.lines[index].units == value_units(self.encoding, &line);
        if is_as_written {
            self.lines.remove(index);
        }
        is_as_written
    }

    /// The lines inside `section`'s header in `settings.ini`; all lines for the files without
    /// sections and when `section` has no header yet.
    fn section_lines(&self, section: Destination) -> Option<(usize, usize)> {
        if self.kind != Kind::Settings {
            return Some((0, self.lines.len()));
        }
        let header = section_header(section);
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

    /// The last line inside `section` that names the custom key `key`. `controls.ini` keys larp
    /// reads in any case, so its key is matched that way.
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

    fn replace_value(&mut self, index: usize, (start, end): (usize, usize), value: &[u16]) {
        let units = &mut self.lines[index].units;
        units.splice(start..end, value.iter().copied());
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
        Encoding::Utf8 => String::from_utf8_lossy(&unit_bytes(units)).into_owned(),
        Encoding::Utf16Le | Encoding::Utf16Be => String::from_utf16_lossy(units),
    }
}

/// The bytes of a UTF-8 [`TextFile`]'s units, one each.
fn unit_bytes(units: &[u16]) -> Vec<u8> {
    units
        .iter()
        .map(|&unit| u8::try_from(unit).unwrap_or(b'?'))
        .collect()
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

/// The header a section of `settings.ini` stands under; the other two files have none.
fn section_header(section: Destination) -> &'static str {
    match section {
        Destination::Untested => "[untested]",
        Destination::Layer => "[layer]",
        Destination::Picture | Destination::MenuStyle | Destination::Controls => "[picture]",
    }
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

        let first = prepare(
            &data,
            &saves,
            0,
            &settings,
            &preset,
            &own,
            &Rules::default(),
        );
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

        let next = prepare(
            &data,
            &saves,
            0,
            &settings,
            &preset,
            &own,
            &Rules::default(),
        );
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
            let first = prepare(&data, &saves, 0, &settings, &preset, &[], &Rules::default());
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
            let next = prepare(&data, &saves, 0, &settings, &preset, &[], &Rules::default());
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
            let off = prepare(&data, &saves, 0, &settings, &[], &[], &Rules::default());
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

    /// A start stopped between larp's file and the record cannot tell the person's next edit of
    /// the line from its own by the record: what it was about to write tells it. The edit stays and
    /// is asked about, and stays once the lists are on again.
    #[test]
    fn an_edit_after_a_stopped_start_is_the_persons() {
        let (_folder, data, saves) = fixture();
        let mut settings = Settings::default();
        settings.lists_off = true;
        let preset = [Overrides::of(&settings)
            .setting("foo", "7", Some(Destination::Picture))
            .expect("custom")];
        let file = saves.join("00000000/settings.ini");
        let first = prepare(&data, &saves, 0, &settings, &preset, &[], &Rules::default());
        stop_after_files(1);
        assert!(commit(&first.planned, &data).is_err(), "the stop");
        stop_after_files(0);
        let written = std::fs::read_to_string(&file).expect("settings.ini");
        assert!(written.lines().any(|line| line == "foo = 7"), "{written}");
        let edited = written.replace("foo = 7", "foo = 8");
        std::fs::write(&file, &edited).expect("the person's edit");

        let next = prepare(&data, &saves, 0, &settings, &preset, &[], &Rules::default());
        commit(&next.planned, &data).expect("the next start");
        let open: Vec<(String, String)> = Target::new(&data, &saves, 0, &settings, &preset)
            .open_changes()
            .expect("the open changes")
            .into_iter()
            .map(|change| (change.sixstar, change.file))
            .collect();
        assert_eq!(open, [("7".to_owned(), "8".to_owned())]);
        settings.lists_off = false;
        let off = prepare(&data, &saves, 0, &settings, &[], &[], &Rules::default());
        commit(&off.planned, &data).expect("the start with the lists on");
        assert_eq!(
            std::fs::read_to_string(&file).expect("settings.ini"),
            edited
        );
    }

    /// A line nobody decided about in SixStar stays when the table's default for its row changes.
    #[test]
    fn a_larps_own_line_stays_when_the_tables_default_changes() {
        let (_folder, data, saves) = fixture();
        let title = saves.join("00000000");
        std::fs::create_dir_all(&title).expect("the title's folder");
        let file = title.join("menu_style.ini");
        std::fs::write(&file, "mfg_unlocker = 0\nfg_backend = ngx\n").expect("menu_style.ini");
        let record = data.join("save-store/00000000/graphics.json");
        std::fs::create_dir_all(record.parent().expect("its folder")).expect("the record folder");
        std::fs::write(
            &record,
            r#"{"version":1,"folders":{"game/data/00000000":{"mfg_unlocker":"0","fg_backend":"ngx"}}}"#,
        )
        .expect("the record");
        let prepared = prepare(
            &data,
            &saves,
            0,
            &Settings::default(),
            &[],
            &[],
            &Rules::default(),
        );
        commit(&prepared.planned, &data).expect("the start");
        let text = std::fs::read_to_string(&file).expect("menu_style.ini");
        for line in ["mfg_unlocker = 0", "fg_backend = ngx"] {
            assert!(text.lines().any(|own| own == line), "{line} lost: {text:?}");
        }
    }

    /// A value of larp's that the table did not know when the person kept it stays once the table
    /// knows it, while a value SixStar gives for a preset goes over it.
    #[test]
    fn a_kept_value_stays_when_the_table_knows_it_and_a_preset_goes_over_it() {
        let (_folder, data, saves) = fixture();
        let title = saves.join("00000000");
        std::fs::create_dir_all(&title).expect("the title's folder");
        let settings_file = title.join("settings.ini");
        std::fs::write(&settings_file, "[picture]\nshadow_sharpness = 25%\n")
            .expect("settings.ini");
        let menu_file = title.join("menu_style.ini");
        std::fs::write(&menu_file, "haptics_gain = 1\n").expect("menu_style.ini");
        let record = data.join("save-store/00000000/graphics.json");
        std::fs::create_dir_all(record.parent().expect("its folder")).expect("the record folder");
        std::fs::write(
            &record,
            r#"{"version":1,"folders":{"game/data/00000000":{"shadow_sharpness":"25%","haptics_gain":"1"}},"decisions":{"game/data/00000000":{"shadow_sharpness":{"value":"25%","count":0},"haptics_gain":{"value":"1","count":0}}}}"#,
        )
        .expect("the record");
        let settings = Settings::default();
        let prepared = prepare(&data, &saves, 0, &settings, &[], &[], &Rules::default());
        commit(&prepared.planned, &data).expect("the start");
        let text = std::fs::read_to_string(&settings_file).expect("settings.ini");
        assert!(
            text.lines().any(|line| line == "shadow_sharpness = 25%"),
            "{text:?}"
        );
        let text = std::fs::read_to_string(&menu_file).expect("menu_style.ini");
        assert!(
            text.lines().any(|line| line == "haptics_gain = 1"),
            "{text:?}"
        );
        let preset = [Setting::new("shadow_sharpness", "50%").expect("on the table")];
        let prepared = prepare(&data, &saves, 0, &settings, &preset, &[], &Rules::default());
        commit(&prepared.planned, &data).expect("the preset's start");
        let text = std::fs::read_to_string(&settings_file).expect("settings.ini");
        assert!(
            text.lines().any(|line| line == "shadow_sharpness = 50%"),
            "{text:?}"
        );
    }

    /// A record its own reader would refuse is refused before the start writes anything: a line of
    /// the person's whose bytes would make the pending record pass the 1 MiB limit refuses the
    /// start, while one that fits writes the line. The pending record holds the line's bytes twice,
    /// once as before and once as the mark's original, with a few hundred bytes around them.
    #[test]
    fn a_record_that_would_pass_its_limit_refuses_the_start_before_anything_is_written() {
        for (len, refused) in [(520_000, false), (524_288, true)] {
            let (_folder, data, saves) = fixture();
            let mut settings = Settings::default();
            settings.lists_off = true;
            let overrides = Overrides::of(&settings);
            let preset = [overrides
                .setting("my_key", "7", Some(Destination::Picture))
                .expect("custom")];
            let title = saves.join("00000000");
            std::fs::create_dir_all(&title).expect("make the title's folder");
            let file = title.join("settings.ini");
            let persons = format!("[picture]\nmy_key = {}\n", "x".repeat(len));
            std::fs::write(&file, &persons).expect("the person's settings");
            let prepared = prepare(&data, &saves, 0, &settings, &preset, &[], &Rules::default());
            let record = data.join("save-store/00000000/graphics.json");
            if refused {
                let refusal = prepared
                    .planned
                    .refuse
                    .as_ref()
                    .expect("the start refuses the record");
                assert_eq!(refusal.path, record);
                assert!(
                    refusal.reason.contains("larger than 1 MiB"),
                    "{}",
                    refusal.reason
                );
                assert!(commit(&prepared.planned, &data).is_err());
                assert_eq!(
                    std::fs::read_to_string(&file).expect("settings.ini"),
                    persons
                );
                assert!(!record.exists(), "a record was written");
            } else {
                assert!(
                    prepared.planned.refuse.is_none(),
                    "{:?}",
                    prepared.planned.refuse
                );
                commit(&prepared.planned, &data).expect("the start writes the line");
                let text = std::fs::read_to_string(&file).expect("settings.ini");
                assert!(text.lines().any(|line| line == "my_key = 7"), "{text}");
                assert!(std::fs::metadata(&record).expect("the record").len() <= LIMIT);
            }
        }
    }
}
