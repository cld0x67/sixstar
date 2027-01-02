//! Bringing the checked things over: the copy into SixStar's staging folder, the saves into new
//! named sets and into play, larp's settings and bindings, and the mods.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::List;
use super::places::Place;
use super::sources::{MOD_FILE, ModRow, old_config};
use crate::engine::builds;
use crate::engine::fetch::record::Hasher;
use crate::engine::fetch::unpack::folded;
use crate::engine::fetch::{Cancel, Progress, Sha256, Step};
use crate::engine::launch::graphics::{Error as SettingsError, RawSettings};
use crate::engine::list::{ALLOWED, DefaultValue, F10, Setting, export};
use crate::engine::mods::{self, Store};
use crate::engine::saves::{
    Build, Destination, Disk, Error as SavesError, MAX_ENTRIES, MAX_UNPACKED, NamedSet, Saves,
    SetError,
};
use crate::engine::state::{DataFolder, Settings};

/// Why one thing did not come over: a value, and the window words the reason.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    /// PLACEHOLDER(copy): Close <source> first, then try again.
    #[error("the source changed while it was copied")]
    SourceChanged,
    #[error("cancelled")]
    Cancelled,
    /// PLACEHOLDER(copy): Pick your game first, then SixStar can bring it over.
    #[error("SixStar does not know the game's folder")]
    NoGame,
    /// PLACEHOLDER(copy): a save for another title.
    #[error("the save belongs to another title")]
    OtherTitle,
    /// PLACEHOLDER(copy): the data folder lacks room for the checked things.
    #[error("not enough room in the data folder")]
    NoSpace { needed: u64, missing: u64 },
    #[error(transparent)]
    Save(#[from] SetError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Mod(#[from] mods::Error),
}

impl From<SavesError> for Failure {
    fn from(error: SavesError) -> Self {
        Self::Save(SetError::from(error))
    }
}

/// What became of one checked save.
#[derive(Debug)]
pub struct SaveResult {
    /// The row's name: `<source>` or `<source>, player <id>`.
    pub name: String,
    /// The new named set's name, when the import made one.
    pub set: Option<String>,
    pub result: Result<SaveState, Failure>,
}

/// Where one imported save went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveState {
    /// Imported into a new set and moved into play.
    InPlay,
    /// Imported into a new set; the set in play holds progress.
    OnPage,
}

/// What became of larp's settings.
#[derive(Debug)]
pub struct SettingsResult {
    /// How many values became the person's single changes, and how many the table refused.
    pub changed: usize,
    pub refused: usize,
    /// Whether `bindings.ini` was written beside them where SixStar had none.
    pub bindings: bool,
}

/// What became of one checked mod.
#[derive(Debug)]
pub struct ModResult {
    pub name: String,
    /// The name of the port it lies in.
    pub source: String,
    pub result: Result<(), Failure>,
}

/// What BRING OVER did.
#[derive(Debug)]
pub struct Outcome {
    /// Whether the game folder and exe were set.
    pub game: bool,
    pub saves: Vec<SaveResult>,
    pub settings: Option<Result<SettingsResult, Failure>>,
    pub mods: Vec<ModResult>,
    /// Files left out of the mods folders.
    pub left_out: usize,
    /// Whether the person cancelled before every thing came.
    pub cancelled: bool,
    /// Why the run refused before it copied anything, if it did.
    pub refused: Option<Failure>,
}

impl Outcome {
    /// Whether a save, a mod or settings came over: the result offers CLEAN UP then.
    pub fn brought(&self) -> bool {
        self.saves.iter().any(|save| save.result.is_ok())
            || self.mods.iter().any(|item| item.result.is_ok())
            || self.settings.as_ref().is_some_and(|result| {
                result
                    .as_ref()
                    .is_ok_and(|made| made.changed > 0 || made.bindings)
            })
    }

    /// Whether anything at all came over: the offer is answered then.
    pub fn came_over(&self) -> bool {
        self.game || self.brought()
    }
}

/// The checkpoints a test's hook hears of: `Copied` and `Checked` lie around the source's second
/// read, the rest after each step of the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Checkpoint {
    Copied,
    Checked,
    Imported,
    Moved,
    Settings,
    Mod,
}

/// The test's hook: a function called at each checkpoint on the thread that runs the copy.
pub(crate) mod hook {
    use super::Checkpoint;

    #[cfg(test)]
    pub(super) use live::at;
    #[cfg(test)]
    pub(crate) use live::during;

    /// Without a test hook the walk still names its checkpoints.
    #[cfg(not(test))]
    pub(super) fn at(_: Checkpoint) {}

    #[cfg(test)]
    mod live {
        use std::cell::RefCell;

        use super::Checkpoint;

        type Hook = Box<dyn FnMut(Checkpoint)>;

        thread_local! {
            static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
        }

        struct Clear;

        impl Drop for Clear {
            fn drop(&mut self) {
                HOOK.with_borrow_mut(|slot| *slot = None);
            }
        }

        /// Runs `run` with `hook` hearing every checkpoint, and clears the hook even on a stop.
        pub(crate) fn during<T>(
            hook: impl FnMut(Checkpoint) + 'static,
            run: impl FnOnce() -> T,
        ) -> T {
            HOOK.with_borrow_mut(|slot| *slot = Some(Box::new(hook)));
            let _clear = Clear;
            run()
        }

        pub(crate) fn at(checkpoint: Checkpoint) {
            HOOK.with_borrow_mut(|slot| {
                if let Some(hook) = slot.as_mut() {
                    hook(checkpoint);
                }
            });
        }
    }
}

/// Removes the staging folder a stopped or killed copy left in the data folder.
pub(crate) fn clear_work(data: &DataFolder) {
    if let Ok(disk) = Disk::claimed(data) {
        drop(disk.remove(&data.path().join("move-in")));
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn free_space(path: &Path) -> Option<u64> {
    let free = crate::engine::fetch::system::free_space(path).ok();
    #[cfg(test)]
    let free = FREE.with(|cell| cell.get().or(free));
    free
}

fn checked_bytes(list: &List) -> u64 {
    let saves = list
        .saves
        .iter()
        .filter(|row| row.checked && row.gray.is_none())
        .map(|row| row.bytes)
        .fold(0_u64, u64::saturating_add);
    let mods = list
        .mods
        .iter()
        .filter(|row| row.checked && row.gray.is_none())
        .map(|row| row.bytes)
        .fold(0_u64, u64::saturating_add);
    saves.saturating_mul(2).saturating_add(mods)
}

/// Brings over every checked thing of `list`: the game's folder and exe, each save, larp's
/// settings and the mods. `settings` gets the game folder, larp's single changes and the answer,
/// which the caller saves once this returns.
pub fn bring_over(
    data: &DataFolder,
    settings: &mut Settings,
    list: &List,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Outcome {
    let mut outcome = Outcome {
        game: false,
        saves: Vec::new(),
        settings: None,
        mods: Vec::new(),
        left_out: list.left_out,
        cancelled: false,
        refused: None,
    };
    let total = checked_bytes(list);
    if total > 0
        && let Some(free) = free_space(data.path())
        && total > free
    {
        outcome.refused = Some(Failure::NoSpace {
            needed: total,
            missing: total - free,
        });
        return outcome;
    }
    if settings.game_folder.is_none()
        && let Some(game) = &list.game
        && game.checked
    {
        settings.game_folder = Some(game.folder.clone());
        settings.game_exe = Some(game.exe.clone());
        outcome.game = true;
    }
    let saves = data_saves(data, settings);
    let staging = Disk::claimed(data);
    let work = data.path().join("move-in");
    if let Ok(disk) = &staging {
        drop(disk.remove(&work));
        drop(disk.create(&work));
    }
    let mut meter = Meter::new(&mut *progress, total);
    if total > 0 {
        meter.report();
    }
    bring_saves(
        data,
        settings,
        list,
        saves.as_ref(),
        &staging,
        &work,
        cancel,
        &mut meter,
        &mut outcome,
    );
    if !outcome.cancelled
        && let Some(row) = &list.settings
        && row.checked
        && let Some(index) = row.place
    {
        let title = &list.places[index].title;
        let result = settings_over(saves.as_ref(), title, settings);
        if result
            .as_ref()
            .is_ok_and(|made| made.changed > 0 || made.bindings)
        {
            remember(settings, &list.places[index]);
        }
        outcome.settings = Some(result);
    }
    if !outcome.cancelled {
        bring_mods(
            data,
            settings,
            list,
            &staging,
            &work,
            cancel,
            &mut meter,
            &mut outcome,
        );
    }
    if !outcome.cancelled && outcome.came_over() {
        settings.move_in_done = true;
    }
    if let Ok(disk) = &staging {
        drop(disk.remove(&work));
    }
    outcome
}

/// The saves of `settings` game, when SixStar knows it.
fn data_saves(data: &DataFolder, settings: &Settings) -> Option<Saves> {
    (settings.game_folder.is_some() && settings.game_exe.is_some())
        .then(|| Saves::open(data.clone(), settings).ok())
        .flatten()
}

/// Notes a place in the settings for the clean-up, once for each place.
fn remember(settings: &mut Settings, place: &Place) {
    let kept = super::Kept {
        name: place.name.clone(),
        program: place.program,
        data: place.data.clone(),
        port: place.port.clone(),
    };
    if !settings.brought_over.contains(&kept) {
        settings.brought_over.push(kept);
    }
}

/// How many files and bytes a copy has taken, bounded as the Saves page takes a set.
#[derive(Default)]
struct Budget {
    entries: usize,
    bytes: u64,
}

impl Budget {
    fn take(&mut self, bytes: u64) -> Result<(), Failure> {
        self.entries += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        // The look grays a save that is too large: this one grew since.
        if self.entries > MAX_ENTRIES || self.bytes > MAX_UNPACKED {
            return Err(Failure::SourceChanged);
        }
        Ok(())
    }
}

/// What a failed read of another port says. The look found no link there: what is gone, held or
/// something else by now was changed by that port.
fn source_failed(error: SavesError) -> Failure {
    // Windows: access denied, which a file that is being deleted answers as one without the rights
    // does; not shared; locked in part; being deleted. Linux: a link on the way.
    let codes: &[i32] = if cfg!(windows) {
        &[5, 32, 33, 303]
    } else {
        &[40]
    };
    let changed = match &error {
        SavesError::Changed | SavesError::Unsafe => true,
        SavesError::File(error) => {
            matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidData
            ) || error
                .raw_os_error()
                .is_some_and(|code| codes.contains(&code))
        }
        _ => false,
    };
    if changed {
        Failure::SourceChanged
    } else {
        Failure::from(error)
    }
}

/// Reports one run's progress from 0 to 100: its step's word and the bytes done of all things.
struct Meter<'a> {
    progress: &'a mut dyn FnMut(Progress),
    step: Step,
    total: u64,
    done: u64,
    share: u16,
    sent_at: Option<Instant>,
}

impl<'a> Meter<'a> {
    fn new(progress: &'a mut dyn FnMut(Progress), total: u64) -> Self {
        Self {
            progress,
            step: Step::Unpacking,
            total,
            done: 0,
            share: u16::MAX,
            sent_at: None,
        }
    }

    fn share(done: u64, total: u64) -> u16 {
        if total == 0 {
            100
        } else {
            let share = u128::from(done.min(total)) * 100 / u128::from(total);
            u16::try_from(share).unwrap_or(100)
        }
    }

    fn report(&mut self) {
        self.share = Self::share(self.done, self.total);
        self.sent_at = Some(Instant::now());
        (self.progress)(Progress {
            step: self.step,
            done: self.done,
            total: self.total,
        });
    }

    fn set_step(&mut self, step: Step) {
        if self.step != step {
            self.step = step;
            self.report();
        }
    }

    fn add(&mut self, bytes: u64) {
        self.done = self.done.saturating_add(bytes).min(self.total);
        let share = Self::share(self.done, self.total);
        let due = self
            .sent_at
            .is_none_or(|at| at.elapsed() >= Duration::from_millis(100));
        if self.done >= self.total || (share != self.share && due) {
            self.report();
        }
    }
}

/// Copies or re-reads the tree below `root`: with a sink it writes each file to `to`, without
/// one it only hashes the files. The zero configuration folder is left out.
fn walk(
    source: &Disk,
    folder: &Path,
    root: &Path,
    sink: Option<(&Disk, &Path)>,
    budget: &mut Budget,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<BTreeMap<PathBuf, (u64, Sha256)>, Failure> {
    let mut files = BTreeMap::new();
    for (child, metadata) in source.listing(folder).map_err(source_failed)? {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let relative = child
            .strip_prefix(root)
            .map_err(|_| Failure::from(SavesError::Unsafe))?
            .to_owned();
        let parts: Vec<&str> = relative.iter().filter_map(|part| part.to_str()).collect();
        if old_config(&parts) {
            continue;
        }
        if metadata.ok_or(Failure::SourceChanged)?.is_dir() {
            if let Some((disk, to)) = sink {
                disk.ensure(&to.join(&relative))?;
            }
            files.extend(walk(source, &child, root, sink, budget, cancel, meter)?);
            continue;
        }
        let bytes = source
            .read_source(&child, MAX_UNPACKED)
            .map_err(source_failed)?;
        let size = bytes.len() as u64;
        budget.take(size)?;
        let writer = sink
            .map(|(disk, to)| disk.new_file(&to.join(&relative)))
            .transpose()?;
        let hash = put(&bytes, writer, cancel, meter)?;
        files.insert(relative, (size, hash));
    }
    Ok(files)
}

/// Hashes what was read of a source, and writes it into the new file `to` where there is one.
fn put(
    bytes: &[u8],
    mut to: Option<fs::File>,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<Sha256, Failure> {
    let mut hasher = Hasher::new();
    for piece in bytes.chunks(64 * 1024) {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        hasher.update(piece);
        if let Some(out) = &mut to {
            out.write_all(piece).map_err(SavesError::File)?;
        }
        meter.add(piece.len() as u64);
    }
    if let Some(out) = to {
        out.sync_all().map_err(SavesError::File)?;
    }
    Ok(hasher.finish())
}

fn source_disk(from: &Path) -> Result<Disk, Failure> {
    Disk::source(from).map_err(|error| source_failed(SavesError::File(error)))
}

/// Copies one tree of a save into staging and gives its files as they were copied.
fn copy_tree(
    from: &Path,
    disk: &Disk,
    to: &Path,
    budget: &mut Budget,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<BTreeMap<PathBuf, (u64, Sha256)>, Failure> {
    let source = source_disk(from)?;
    disk.ensure(to)?;
    meter.set_step(Step::Unpacking);
    let copied = walk(&source, from, from, Some((disk, to)), budget, cancel, meter)?;
    hook::at(Checkpoint::Copied);
    Ok(copied)
}

/// Reads the source's every file again and refuses the save when one differs from the copy.
fn check_tree(
    from: &Path,
    copied: &BTreeMap<PathBuf, (u64, Sha256)>,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<(), Failure> {
    let source = source_disk(from)?;
    meter.set_step(Step::Checking);
    let again = {
        let mut ignored = Budget::default();
        walk(&source, from, from, None, &mut ignored, cancel, meter)?
    };
    if *copied != again {
        return Err(Failure::SourceChanged);
    }
    hook::at(Checkpoint::Checked);
    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "the work of one call")]
fn bring_saves(
    data: &DataFolder,
    settings: &mut Settings,
    list: &List,
    saves: Option<&Saves>,
    staging: &io::Result<Disk>,
    work: &Path,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
    outcome: &mut Outcome,
) {
    let checked = || {
        list.saves
            .iter()
            .filter(|row| row.checked && row.gray.is_none())
    };
    let disk = match staging {
        Ok(disk) => disk,
        Err(error) => {
            for row in checked() {
                let error = Failure::from(SavesError::File(again(error)));
                outcome.saves.push(SaveResult {
                    name: row.name.clone(),
                    set: None,
                    result: Err(error),
                });
            }
            return;
        }
    };
    let Some(saves) = saves else {
        for row in checked() {
            outcome.saves.push(SaveResult {
                name: row.name.clone(),
                set: None,
                result: Err(Failure::NoGame),
            });
        }
        return;
    };
    let mut first: Option<(usize, NamedSet, usize)> = None;
    for (index, row) in list.saves.iter().enumerate() {
        if !row.checked || row.gray.is_some() {
            continue;
        }
        if cancel.is_cancelled() {
            outcome.cancelled = true;
            break;
        }
        let mut result = SaveResult {
            name: row.name.clone(),
            set: None,
            result: Ok(SaveState::OnPage),
        };
        if row.title != saves.id() {
            result.result = Err(Failure::OtherTitle);
            outcome.saves.push(result);
            continue;
        }
        let title = format!("{:08X}", saves.id());
        let stage = work.join(format!("saves-{index}"));
        let folder = stage.join(&title);
        let attempt = (|| -> Result<NamedSet, Failure> {
            disk.create(&stage)?;
            disk.create(&folder)?;
            let mut budget = Budget::default();
            let saves_seen = copy_tree(
                &row.saves,
                disk,
                &folder.join("saves"),
                &mut budget,
                cancel,
                meter,
            )?;
            let storage_seen = row
                .storage
                .as_ref()
                .map(|from| {
                    copy_tree(
                        from,
                        disk,
                        &folder.join("storage"),
                        &mut budget,
                        cancel,
                        meter,
                    )
                })
                .transpose()?;
            check_tree(&row.saves, &saves_seen, cancel, meter)?;
            if let (Some(from), Some(seen)) = (&row.storage, &storage_seen) {
                check_tree(from, seen, cancel, meter)?;
            }
            // PLACEHOLDER(copy): From <source>
            let base = format!("From {}", row.name);
            let base: String = base.chars().take(70).collect();
            let base = base.trim_end().to_owned();
            let mut number = 1_u32;
            loop {
                let name = if number == 1 {
                    base.clone()
                } else {
                    format!("{base} {number}")
                };
                match saves.import(&folder, Some(&name)) {
                    Ok(set) => break Ok(set),
                    Err(SetError::NameTaken) if number < 10_000 => number += 1,
                    Err(error) => break Err(Failure::from(error)),
                }
            }
        })();
        drop(disk.remove(&stage));
        match attempt {
            Ok(set) => {
                result.set = Some(set.name.clone());
                hook::at(Checkpoint::Imported);
                if first.is_none() {
                    first = Some((outcome.saves.len(), set, row.place));
                }
                remember(settings, &list.places[row.place]);
                outcome.saves.push(result);
            }
            Err(Failure::Cancelled) => {
                outcome.cancelled = true;
                result.result = Err(Failure::Cancelled);
                outcome.saves.push(result);
                break;
            }
            Err(error) => {
                result.result = Err(error);
                outcome.saves.push(result);
            }
        }
    }
    let Some((index, named, place)) = first else {
        return;
    };
    if outcome.cancelled || list.cut {
        return;
    }
    let build = build_of(settings, data.path());
    let to = if saves.is_private() {
        Destination::Own
    } else {
        Destination::Shared
    };
    match saves.move_named_without_story_slot(&named, to, &build) {
        Ok(true) => {
            outcome.saves[index].result = Ok(SaveState::InPlay);
            hook::at(Checkpoint::Moved);
            remember(settings, &list.places[place]);
        }
        Ok(false) => {}
        Err(error) => outcome.saves[index].result = Err(Failure::from(error)),
    }
}

/// The build the next start plays with, as the Saves page's USE names it.
fn build_of(settings: &Settings, data: &Path) -> Build {
    match builds::saves_build_id(settings, data) {
        Some(id) => Build {
            id: Some(id),
            name: builds::LARP.to_owned(),
            version: Build::UNKNOWN.to_owned(),
            repository: None,
        },
        None => Build::official(Build::UNKNOWN),
    }
}

fn again(error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), error.to_string())
}

/// Applies larp's raw settings files to the person's single changes and copies `bindings.ini`
/// beside them where SixStar has none.
fn settings_over(
    saves: Option<&Saves>,
    title: &Path,
    settings: &mut Settings,
) -> Result<SettingsResult, Failure> {
    let raw = match RawSettings::read(title) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            return Ok(SettingsResult {
                changed: 0,
                refused: 0,
                bindings: false,
            });
        }
        Err(error) => return Err(Failure::Settings(error)),
    };
    let mut changed = 0;
    let mut refused = 0;
    let mut applied: Vec<(String, String)> = Vec::new();
    for allowed in ALLOWED {
        let Some(option) = &allowed.f10 else {
            continue;
        };
        if allowed.switch_decided() || export::excluded(option.key) {
            continue;
        }
        let Some(text) = raw.value(option) else {
            continue;
        };
        let Some(value) = option.read(&text) else {
            refused += 1;
            continue;
        };
        if value == "default" || default_of(option, &raw).is_some_and(|default| default == value) {
            continue;
        }
        match Setting::new(allowed.name, value) {
            Ok(setting) => {
                applied.push((setting.name().to_owned(), setting.value().to_owned()));
                changed += 1;
            }
            Err(_) => refused += 1,
        }
    }
    let bindings = match (saves, bindings_of(title)) {
        (Some(saves), Some(bytes)) => saves.keep_file("bindings.ini", &bytes)?,
        _ => false,
    };
    for (name, value) in applied {
        settings.decided(&name);
        settings.profile_switches.insert(name, value);
    }
    hook::at(Checkpoint::Settings);
    Ok(SettingsResult {
        changed,
        refused,
        bindings,
    })
}

/// The value larp's file holds when the option stands at the table's own default.
fn default_of(option: &F10, raw: &RawSettings) -> Option<String> {
    match option.default {
        DefaultValue::Choice(value) | DefaultValue::Own(value) => Some(value.to_owned()),
        DefaultValue::Dynamic => Some("default".to_owned()),
        DefaultValue::FollowsProfile => {
            let profile = ALLOWED.iter().find_map(|allowed| {
                (allowed.name == "profile")
                    .then_some(allowed.f10.as_ref())
                    .flatten()
            })?;
            let classic = raw
                .value(profile)
                .and_then(|text| profile.read(&text))
                .is_none_or(|value| value == "classic");
            Some(if classic { "on" } else { "off" }.to_owned())
        }
    }
}

/// The bytes of a port's `bindings.ini`: a plain file of at most 1 MiB.
fn bindings_of(title: &Path) -> Option<Vec<u8>> {
    let path = title.join("bindings.ini");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 1 << 20 {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .ok()?
        .take((1 << 20) + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= 1 << 20).then_some(bytes)
}

#[expect(clippy::too_many_arguments, reason = "the work of one call")]
fn bring_mods(
    data: &DataFolder,
    settings: &mut Settings,
    list: &List,
    staging: &io::Result<Disk>,
    work: &Path,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
    outcome: &mut Outcome,
) {
    let Ok(disk) = staging else {
        return;
    };
    for (index, row) in list.mods.iter().enumerate() {
        if !row.checked || row.gray.is_some() {
            continue;
        }
        if cancel.is_cancelled() {
            outcome.cancelled = true;
            break;
        }
        let stage = work.join(format!("mods-{index}"));
        let folder = stage.join(&row.name);
        let attempt = (|| -> Result<bool, Failure> {
            disk.create(&stage)?;
            disk.ensure(&folder)?;
            meter.set_step(Step::Unpacking);
            stage_mod(row, disk, &folder, cancel, meter)?;
            let selection = mods::inspect(&folder)?;
            let store = Store::read(data.path())?;
            if selection.held_by(&store) {
                return Ok(false);
            }
            selection.import_state(data, cancel, !row.off)?;
            Ok(true)
        })();
        drop(disk.remove(&stage));
        let result = match attempt {
            Ok(false) => continue,
            Ok(true) => {
                hook::at(Checkpoint::Mod);
                remember(settings, &list.places[row.place]);
                Ok(())
            }
            Err(error) => Err(error),
        };
        outcome.cancelled = matches!(result, Err(Failure::Cancelled));
        outcome.mods.push(ModResult {
            name: row.name.clone(),
            source: row.source.clone(),
            result,
        });
        if outcome.cancelled {
            break;
        }
    }
}

/// Copies a mod's files into a staged package named by the mod: the `.dll` or `.asi`, with its
/// ending's `.off` or `.disabled` gone, and the files and folder of the same stem beside it.
fn stage_mod(
    row: &ModRow,
    disk: &Disk,
    folder: &Path,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<(), Failure> {
    let source = source_disk(&row.dir)?;
    let stem = folded(stem_of(&row.name));
    copy_one(
        &source,
        &row.dir.join(&row.file),
        disk,
        &folder.join(&row.name),
        cancel,
        meter,
    )?;
    for (child, metadata) in source.listing(&row.dir).map_err(source_failed)? {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let Some(name) = child
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        if name == row.file || is_mod_file(&name) {
            continue;
        }
        let is_dir = metadata.ok_or(Failure::SourceChanged)?.is_dir();
        let companion = if is_dir {
            folded(&name) == stem
        } else {
            folded(stem_of(&name)) == stem
        };
        if !companion {
            continue;
        }
        if is_dir {
            copy_folder(&source, &child, disk, &folder.join(&name), cancel, meter)?;
        } else {
            copy_one(&source, &child, disk, &folder.join(&name), cancel, meter)?;
        }
    }
    Ok(())
}

/// Copies one file of a mod into its staged package.
fn copy_one(
    source: &Disk,
    from: &Path,
    disk: &Disk,
    to: &Path,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<(), Failure> {
    let bytes = source.read_source(from, MOD_FILE).map_err(source_failed)?;
    if bytes.len() as u64 > MOD_FILE {
        return Err(Failure::SourceChanged);
    }
    put(&bytes, Some(disk.new_file(to)?), cancel, meter).map(drop)
}

/// Copies a companion folder of a mod into its staged package.
fn copy_folder(
    source: &Disk,
    from: &Path,
    disk: &Disk,
    to: &Path,
    cancel: &Cancel,
    meter: &mut Meter<'_>,
) -> Result<(), Failure> {
    disk.ensure(to)?;
    for (child, metadata) in source.listing(from).map_err(source_failed)? {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let Some(name) = child.file_name() else {
            continue;
        };
        let target = to.join(name);
        if metadata.ok_or(Failure::SourceChanged)?.is_dir() {
            copy_folder(source, &child, disk, &target, cancel, meter)?;
        } else {
            copy_one(source, &child, disk, &target, cancel, meter)?;
        }
    }
    Ok(())
}

/// A file name's part before its last `.`.
fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Whether a file of a mods folder is a mod of its own: a `.dll` or `.asi`, either ending
/// included.
fn is_mod_file(name: &str) -> bool {
    let (base, _) = super::sources::strip_ending(name);
    super::sources::mod_file(base)
}
