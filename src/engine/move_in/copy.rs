//! Bringing the checked things over: the copy into SixStar's staging folder, the saves into new
//! named sets and into play, larp's settings and bindings, and the mods.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use super::List;
use super::places::Place;
use super::sources::{ModRow, old_config};
use crate::engine::builds;
use crate::engine::fetch::record::Hasher;
use crate::engine::fetch::unpack::folded;
use crate::engine::fetch::{Cancel, Progress, Sha256, Step};
use crate::engine::launch::graphics::{Error as SettingsError, RawSettings};
use crate::engine::list::{ALLOWED, DefaultValue, F10, Setting, export};
use crate::engine::mods::{self, Store};
use crate::engine::saves::{
    ArchiveError, Build, Destination, Disk, MAX_ENTRIES, MAX_UNPACKED, NamedSet, Saves, SetError,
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
    #[error(transparent)]
    Save(#[from] SetError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Mod(#[from] mods::Error),
}

impl From<crate::engine::saves::Error> for Failure {
    fn from(error: crate::engine::saves::Error) -> Self {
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
}

impl Outcome {
    /// Whether a save, a mod or settings came over: the result offers CLEAN UP then.
    pub fn brought(&self) -> bool {
        self.saves.iter().any(|save| save.result.is_ok())
            || self.mods.iter().any(|item| item.result.is_ok())
            || self.settings.as_ref().is_some_and(Result::is_ok)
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
    };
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
    bring_saves(
        data,
        settings,
        list,
        saves.as_ref(),
        &staging,
        &work,
        cancel,
        progress,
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
            progress,
            &mut outcome,
        );
    }
    if !outcome.cancelled {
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
        self.bytes = self.bytes.checked_add(bytes).ok_or_else(too_large)?;
        if self.entries > MAX_ENTRIES || self.bytes > MAX_UNPACKED {
            return Err(too_large());
        }
        Ok(())
    }
}

fn too_large() -> Failure {
    Failure::Save(SetError::Archive(ArchiveError::TooLarge))
}

/// Reports a copy's or a check's progress at most each 256 KiB and at its end.
struct Meter<'a> {
    progress: &'a mut dyn FnMut(Progress),
    step: Step,
    total: u64,
    done: u64,
    sent: u64,
}

impl<'a> Meter<'a> {
    fn new(progress: &'a mut dyn FnMut(Progress), step: Step, total: u64) -> Self {
        Self {
            progress,
            step,
            total,
            done: 0,
            sent: 0,
        }
    }

    fn add(&mut self, bytes: u64) {
        self.done = self.done.saturating_add(bytes);
        if self.done.saturating_sub(self.sent) >= 256 * 1024 || self.done >= self.total {
            self.sent = self.done;
            (self.progress)(Progress {
                step: self.step,
                done: self.done,
                total: self.total,
            });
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
    let mut children = source.children(folder)?;
    children.sort();
    for child in children {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let relative = child
            .strip_prefix(root)
            .map_err(|_| Failure::from(crate::engine::saves::Error::Unsafe))?
            .to_owned();
        let parts: Vec<&str> = relative.iter().filter_map(|part| part.to_str()).collect();
        if old_config(&parts) {
            continue;
        }
        let (is_dir, _) = source
            .stat(&child)?
            .ok_or_else(|| Failure::from(crate::engine::saves::Error::Changed))?;
        if is_dir {
            if let Some((disk, to)) = sink {
                disk.ensure(&to.join(&relative))?;
            }
            files.extend(walk(source, &child, root, sink, budget, cancel, meter)?);
            continue;
        }
        let (mut reader, size) = source.open_read(&child)?;
        budget.take(size)?;
        let mut hasher = Hasher::new();
        let mut writer = match sink {
            Some((disk, to)) => Some(disk.new_file(&to.join(&relative))?),
            None => None,
        };
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut read = 0_u64;
        loop {
            if cancel.is_cancelled() {
                return Err(Failure::Cancelled);
            }
            let count = reader
                .read(&mut buffer)
                .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            if let Some(out) = writer.as_mut() {
                out.write_all(&buffer[..count])
                    .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
            }
            read += count as u64;
            meter.add(count as u64);
        }
        if read != size {
            return Err(Failure::from(crate::engine::saves::Error::Changed));
        }
        if let Some(out) = writer.take() {
            out.sync_all()
                .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
        }
        files.insert(relative, (size, hasher.finish()));
    }
    Ok(files)
}

/// Copies one tree of a save into staging, then reads the source's every file again and refuses
/// the save when one differs.
fn stage_tree(
    from: &Path,
    disk: &Disk,
    to: &Path,
    budget: &mut Budget,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
    total: u64,
) -> Result<(), Failure> {
    let source = Disk::source(from)
        .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
    disk.ensure(to)?;
    let copied = {
        let mut unpack = Meter::new(&mut *progress, Step::Unpacking, total);
        walk(
            &source,
            from,
            from,
            Some((disk, to)),
            budget,
            cancel,
            &mut unpack,
        )?
    };
    hook::at(Checkpoint::Copied);
    let again = {
        let mut check = Meter::new(&mut *progress, Step::Checking, total);
        let mut ignored = Budget::default();
        walk(&source, from, from, None, &mut ignored, cancel, &mut check)?
    };
    if copied != again {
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
    progress: &mut dyn FnMut(Progress),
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
                let error = Failure::Save(SetError::Saves(crate::engine::saves::Error::File(
                    again(error),
                )));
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
            stage_tree(
                &row.saves,
                disk,
                &folder.join("saves"),
                &mut budget,
                cancel,
                progress,
                row.bytes.max(1),
            )?;
            if let Some(storage) = &row.storage {
                stage_tree(
                    storage,
                    disk,
                    &folder.join("storage"),
                    &mut budget,
                    cancel,
                    progress,
                    row.bytes.max(1),
                )?;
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
    if outcome.cancelled {
        return;
    }
    match saves.has_story_slot() {
        Ok(false) => {
            let build = build_of(settings, data.path());
            let to = if saves.is_private() {
                Destination::Own
            } else {
                Destination::Shared
            };
            match saves.move_named_when(&named, to, &build, true) {
                Ok(true) => {
                    outcome.saves[index].result = Ok(SaveState::InPlay);
                    hook::at(Checkpoint::Moved);
                    remember(settings, &list.places[place]);
                }
                Ok(false) => {}
                Err(error) => outcome.saves[index].result = Err(Failure::from(error)),
            }
        }
        Ok(true) => {}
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
                settings
                    .profile_switches
                    .insert(setting.name().to_owned(), setting.value().to_owned());
                changed += 1;
            }
            Err(_) => refused += 1,
        }
    }
    let bindings = match (saves, bindings_of(title)) {
        (Some(saves), Some(bytes)) => saves.keep_file("bindings.ini", &bytes)?,
        _ => false,
    };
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
            let classic =
                raw.value(profile).and_then(|text| profile.read(&text)) == Some("classic");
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
    progress: &mut dyn FnMut(Progress),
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
            let mut meter = Meter::new(&mut *progress, Step::Unpacking, row.bytes.max(1));
            stage_mod(row, disk, &folder, cancel, &mut meter)?;
            let selection = mods::inspect(&folder)?;
            let store = Store::read(data.path())?;
            if selection.held_by(&store) {
                return Ok(false);
            }
            selection.import_state(data, cancel, !row.off)?;
            Ok(true)
        })();
        drop(disk.remove(&stage));
        let name = row.name.clone();
        match attempt {
            Ok(false) => {}
            Ok(true) => {
                hook::at(Checkpoint::Mod);
                remember(settings, &list.places[row.place]);
                outcome.mods.push(ModResult {
                    name,
                    result: Ok(()),
                });
            }
            Err(Failure::Cancelled) => {
                outcome.cancelled = true;
                outcome.mods.push(ModResult {
                    name,
                    result: Err(Failure::Cancelled),
                });
                break;
            }
            Err(error) => outcome.mods.push(ModResult {
                name,
                result: Err(error),
            }),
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
    let source = Disk::source(&row.dir)
        .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
    let stem = folded(stem_of(&row.name));
    copy_one(
        &source,
        &row.dir.join(&row.file),
        disk,
        &folder.join(&row.name),
        cancel,
        meter,
    )?;
    let mut children = source.children(&row.dir)?;
    children.sort();
    for child in children {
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
        let (is_dir, _) = source
            .stat(&child)?
            .ok_or_else(|| Failure::from(crate::engine::saves::Error::Changed))?;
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
    let (mut reader, _) = source.open_read(from)?;
    let mut writer = disk.new_file(to)?;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let count = reader
            .read(&mut buffer)
            .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
        if count == 0 {
            break;
        }
        writer
            .write_all(&buffer[..count])
            .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
        meter.add(count as u64);
    }
    writer
        .sync_all()
        .map_err(|error| Failure::from(crate::engine::saves::Error::File(error)))?;
    Ok(())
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
    let mut children = source.children(from)?;
    children.sort();
    for child in children {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let Some(name) = child.file_name() else {
            continue;
        };
        let target = to.join(name);
        let (is_dir, _) = source
            .stat(&child)?
            .ok_or_else(|| Failure::from(crate::engine::saves::Error::Changed))?;
        if is_dir {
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
