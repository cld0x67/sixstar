//! What the look writes for each place: the saves, settings, game folder and mods rows.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::List;
use super::places::{Found, Place, Program, SavePlace};
use crate::engine::fetch::Sha256;
use crate::engine::fetch::record::Hasher;
use crate::engine::fetch::unpack::folded;
use crate::engine::find;
use crate::engine::launch::graphics::RawSettings;
use crate::engine::mods::Store;
use crate::engine::saves::{Disk, MAX_ENTRIES, MAX_FOLDERS, MAX_UNPACKED, xbox};
use crate::engine::state::Settings;

/// Why a row is gray: a value, and the window words the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gray {
    /// PLACEHOLDER(copy): larger than the Saves page takes
    TooLarge,
    /// PLACEHOLDER(copy): a link below `saves`
    Link,
    /// PLACEHOLDER(copy): a save for another title
    OtherTitle,
    /// PLACEHOLDER(copy): a save for another player folder than `0009000000000001`
    OtherPlayer,
    /// PLACEHOLDER(copy): no `storage` folder, the game would begin anew with it
    NoStorage,
    /// PLACEHOLDER(copy): no story slot, a `SARCnnnn~…` folder with a whole version
    NoStorySlot,
    /// PLACEHOLDER(copy): SixStar holds this mod already with the same bytes
    Held,
    /// PLACEHOLDER(copy): the save or mod cannot be read, or is larger than it may be
    Unreadable,
}

/// One save of a list: a place's own, or a player's profile.
#[derive(Debug, Clone)]
pub struct SaveRow {
    pub place: usize,
    /// The place's name; for a profile row, `<source>, player <id>`.
    pub name: String,
    /// The resolved saves folder.
    pub saves: PathBuf,
    /// The resolved storage folder; `None` when the place has none.
    pub storage: Option<PathBuf>,
    /// The title id of the place's title folder.
    pub title: u32,
    /// The newest change among the files of `saves`, in seconds since the epoch.
    pub seconds: Option<u64>,
    /// The bytes of `saves` and `storage`.
    pub bytes: u64,
    pub checked: bool,
    pub gray: Option<Gray>,
}

/// One mod of a list.
#[derive(Debug, Clone)]
pub struct ModRow {
    pub place: usize,
    /// The place's name.
    pub source: String,
    /// The mod's name: its `.dll` or `.asi` file name.
    pub name: String,
    /// The file's name as it lies in the folder, `.off` or `.disabled` ending included.
    pub file: String,
    /// The folder that holds the mod's files: a mods folder or its `disabled` folder.
    pub dir: PathBuf,
    /// Whether the mod was off in the other port.
    pub off: bool,
    pub bytes: u64,
    pub seconds: Option<u64>,
    pub checked: bool,
    pub gray: Option<Gray>,
}

/// The game folder row, while SixStar has none.
#[derive(Debug, Clone)]
pub struct GameRow {
    pub place: usize,
    pub source: String,
    pub folder: PathBuf,
    pub exe: PathBuf,
    pub checked: bool,
}

/// The settings row: larp's, or the line without a mark naming another port.
#[derive(Debug, Clone)]
pub struct SettingsRow {
    /// The larp place that holds the three raw files; `None` for the line without a mark.
    pub place: Option<usize>,
    /// The place's name, or the other port's name for the line without a mark.
    pub name: String,
    pub checked: bool,
}

/// Which program's state file says which mods of a folder are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StateKind {
    Gimzzy,
    Victory,
}

/// One mods folder of a place and the state file that says which of its mods are on.
#[derive(Debug, Clone)]
pub(super) struct ModsFolder {
    pub path: PathBuf,
    pub state: Option<(PathBuf, StateKind)>,
}

impl ModsFolder {
    pub(super) fn plain(path: PathBuf) -> Self {
        Self { path, state: None }
    }

    pub(super) fn state(path: PathBuf, file: Option<PathBuf>, kind: StateKind) -> Self {
        Self {
            path,
            state: file.map(|file| (file, kind)),
        }
    }
}

/// The title's old configuration folder, which the game no longer reads.
pub(super) const ZERO_CONFIG: &str = "00000000-0000-0000-0000-000000000000";
/// VISE's own files, left out of the mods.
const VISE: [&str; 3] = ["xinput1_4.dll", "vise_core.dll", "winmm.dll"];
/// The largest file and the most entries a mod may hold.
const MOD_FILE: u64 = 128 << 20;
const MOD_ENTRIES: usize = 4096;

/// The rows of every place, in the order the places were found.
pub(super) fn build(found: Vec<Found>, settings: &Settings, store: &Store) -> List {
    let known = settings
        .game_folder
        .as_deref()
        .and_then(|folder| find::title_id(folder).ok());
    let other = found
        .iter()
        .any(|item| !(item.place.program == Program::Larp && item.place.port.is_none()));
    let mut places: Vec<Place> = Vec::new();
    let mut saves: Vec<SaveRow> = Vec::new();
    let mut mods: Vec<ModRow> = Vec::new();
    let mut game: Option<GameRow> = None;
    let mut left_out = 0;
    let mut scanned = BTreeSet::new();
    let mut settings_place = None;
    for item in found {
        let index = places.len();
        let title_ok = known.is_none_or(|id| id == item.place.title_id);
        for save in &item.saves {
            let row = save_row(index, &item.place.name, item.place.title_id, save, title_ok);
            if save.player.is_some() && row.gray == Some(Gray::NoStorySlot) {
                continue;
            }
            saves.push(row);
        }
        let (rows, left) = scan_mods(index, &item.place.name, &item.mods, store, &mut scanned);
        mods.extend(rows);
        left_out += left;
        if game.is_none()
            && settings.game_folder.is_none()
            && let Some(found_game) = item.game
        {
            game = Some(GameRow {
                place: index,
                source: item.place.name.clone(),
                folder: found_game.folder,
                exe: found_game.exe,
                checked: true,
            });
        }
        let larp = item.place.program == Program::Larp;
        let named = item.place.port.is_some() || !other;
        if larp && named && matches!(RawSettings::read(&item.place.title), Ok(Some(_))) {
            settings_place.get_or_insert(index);
        }
        places.push(item.place);
    }
    let other_place = places.iter().find(|place| place.program != Program::Larp);
    let settings = match settings_place {
        Some(index) => Some(SettingsRow {
            place: Some(index),
            name: places[index].name.clone(),
            checked: unchanged(settings),
        }),
        None => other_place.map(|place| SettingsRow {
            place: None,
            name: place.name.clone(),
            checked: false,
        }),
    };
    saves.sort_by_key(|row| std::cmp::Reverse(row.seconds));
    if let Some(newest) = saves.iter_mut().find(|row| row.gray.is_none()) {
        newest.checked = true;
    }
    mods.sort_by(|left, right| {
        folded(&left.name)
            .cmp(&folded(&right.name))
            .then_with(|| left.name.cmp(&right.name))
    });
    List {
        places,
        game,
        saves,
        settings,
        mods,
        left_out,
    }
}

/// Whether the person has changed no setting in SixStar yet: the automatic pick with no single
/// change.
fn unchanged(settings: &Settings) -> bool {
    settings.profile_switches.is_empty()
        && settings.profile.listed().is_none()
        && settings.profile.own_name().is_none()
}

fn save_row(place: usize, source: &str, title: u32, save: &SavePlace, title_ok: bool) -> SaveRow {
    let name = match &save.player {
        Some(player) => format!("{source}, player {player}"),
        None => source.to_owned(),
    };
    let mut row = SaveRow {
        place,
        name,
        saves: save.saves.clone(),
        storage: save.storage.clone(),
        title,
        seconds: None,
        bytes: 0,
        checked: false,
        gray: (!title_ok).then_some(Gray::OtherTitle),
    };
    let mut story = false;
    if row.gray.is_none()
        && let Err(gray) = walk(&save.saves, true, &mut row, &mut story)
    {
        row.gray = Some(gray);
    }
    if let Some(storage) = &save.storage
        && row.gray.is_none()
    {
        let mut counted = SaveRow {
            seconds: None,
            bytes: 0,
            ..row.clone()
        };
        if let Err(gray) = walk(storage, false, &mut counted, &mut story) {
            row.gray = Some(gray);
        }
        row.bytes = row.bytes.saturating_add(counted.bytes);
    }
    if row.gray.is_none() && save.storage.is_none() {
        row.gray = Some(Gray::NoStorage);
    }
    if row.gray.is_none() && !story {
        row.gray = Some(Gray::NoStorySlot);
    }
    row
}

/// Walks one tree of a save, counting its bytes and newest change and refusing a link, another
/// player's or another title's folder, and one larger than the Saves page takes. `story` marks
/// the `saves` tree, whose folders have their shape checked and where a story slot is looked for.
fn walk(root: &Path, story: bool, row: &mut SaveRow, has_story: &mut bool) -> Result<(), Gray> {
    let disk = Disk::source(root).map_err(|_| Gray::Unreadable)?;
    let mut stack = vec![root.to_owned()];
    let mut entries = 0_usize;
    while let Some(folder) = stack.pop() {
        for child in disk.children(&folder).map_err(|error| walk_gray(&error))? {
            let relative = child.strip_prefix(root).unwrap_or(&child);
            let parts: Vec<&str> = relative.iter().filter_map(|part| part.to_str()).collect();
            if story && old_config(&parts) {
                continue;
            }
            entries += 1;
            if entries > MAX_ENTRIES || parts.len() > MAX_FOLDERS + 1 {
                return Err(Gray::TooLarge);
            }
            let Some((is_dir, bytes)) = disk.stat(&child).map_err(|error| walk_gray(&error))?
            else {
                continue;
            };
            if story {
                match parts.as_slice() {
                    [user] if *user != xbox::USER_FOLDER || !is_dir => {
                        return Err(Gray::OtherPlayer);
                    }
                    [user, config]
                        if *user == xbox::USER_FOLDER
                            && (!is_dir || !config.eq_ignore_ascii_case(xbox::SCID)) =>
                    {
                        return Err(Gray::OtherTitle);
                    }
                    _ => {}
                }
            }
            if is_dir {
                if story
                    && parts.len() == 4
                    && xbox::slot_folder(parts[2]).is_some()
                    && xbox::version_number(parts[3]).is_some()
                {
                    *has_story = true;
                }
                stack.push(child);
                continue;
            }
            row.bytes = row.bytes.checked_add(bytes).ok_or(Gray::TooLarge)?;
            if row.bytes > MAX_UNPACKED {
                return Err(Gray::TooLarge);
            }
            if story && let Some(seconds) = modified(&child) {
                row.seconds = Some(row.seconds.map_or(seconds, |old| old.max(seconds)));
            }
        }
    }
    Ok(())
}

/// Whether an entry of the `saves` tree is the title's old configuration folder.
pub(super) fn old_config(parts: &[&str]) -> bool {
    parts.len() >= 2 && parts[0] == xbox::USER_FOLDER && parts[1] == ZERO_CONFIG
}

fn walk_gray(error: &crate::engine::saves::Error) -> Gray {
    match error {
        crate::engine::saves::Error::Unsafe => Gray::Link,
        _ => Gray::Unreadable,
    }
}

/// The time the file at `path` was last changed, in seconds since the epoch.
pub(super) fn modified(path: &Path) -> Option<u64> {
    let changed = fs::symlink_metadata(path).ok()?.modified().ok()?;
    Some(changed.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// An entry of a mods folder: its name, path, whether it is a folder, bytes and change time.
type Entry = (String, PathBuf, bool, u64, Option<u64>);

fn entries(folder: &Path) -> Vec<Entry> {
    let mut list: Vec<Entry> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).ok()?;
            let name = entry.file_name().to_str()?.to_owned();
            let seconds = modified(&path);
            Some((name, path, meta.is_dir(), meta.len(), seconds))
        })
        .collect();
    list.sort_by(|left, right| left.0.cmp(&right.0));
    list
}

/// The mods of one place's mods folders, and the files left out of them.
pub(super) fn scan_mods(
    place: usize,
    source: &str,
    folders: &[ModsFolder],
    store: &Store,
    scanned: &mut BTreeSet<PathBuf>,
) -> (Vec<ModRow>, usize) {
    let mut rows = Vec::new();
    let mut left_out = 0;
    for folder in folders {
        let Ok(path) = fs::canonicalize(&folder.path) else {
            continue;
        };
        if !path.is_dir() || !scanned.insert(path.clone()) {
            continue;
        }
        let (here, left) = scan_folder(place, source, &path, folder, store);
        rows.extend(here);
        left_out += left;
    }
    (rows, left_out)
}

/// One folder: its direct `.dll` and `.asi` mods with their companions, and its `disabled`
/// folders, whose mods were off.
fn scan_folder(
    place: usize,
    source: &str,
    folder: &Path,
    spec: &ModsFolder,
    store: &Store,
) -> (Vec<ModRow>, usize) {
    let all = entries(folder);
    let all_off = all
        .iter()
        .any(|(name, ..)| name.eq_ignore_ascii_case("all-off.txt"));
    let on_set = spec
        .state
        .as_ref()
        .map(|(file, kind)| state_on(file, *kind));
    let mut dirs = vec![(folder.to_owned(), false)];
    let mut disabled = BTreeSet::new();
    for (name, path, is_dir, ..) in &all {
        let off_dir =
            name.eq_ignore_ascii_case("disabled") || name.eq_ignore_ascii_case(".disabled");
        if *is_dir && off_dir {
            dirs.push((path.clone(), true));
            disabled.insert(name.clone());
        }
    }
    let mut rows = Vec::new();
    let mut left_out = 0;
    for (dir, forced_off) in &dirs {
        let listed = if dir == folder {
            all.clone()
        } else {
            entries(dir)
        };
        let mut candidates: BTreeMap<String, (String, String, bool)> = BTreeMap::new();
        for (name, ..) in &listed {
            let (base, ended) = strip_ending(name);
            let lower = base.to_ascii_lowercase();
            if !mod_file(base) || VISE.contains(&lower.as_str()) {
                continue;
            }
            let key = folded(base);
            if candidates
                .get(&key)
                .is_some_and(|(_, _, other)| *other && !ended)
            {
                continue;
            }
            candidates.insert(key, (base.to_owned(), name.clone(), ended));
        }
        let mut consumed: BTreeSet<String> = BTreeSet::new();
        for (name, ..) in &listed {
            if VISE.contains(&name.to_ascii_lowercase().as_str()) {
                consumed.insert(name.clone());
            }
        }
        for (_, file, _) in candidates.values() {
            consumed.insert(file.clone());
        }
        for (name, file, ended) in candidates.values() {
            let stem = folded(
                name.rsplit_once('.')
                    .map_or(name.as_str(), |(stem, _)| stem),
            );
            let companions: Vec<Entry> = listed
                .iter()
                .filter(|(other, _, is_dir, ..)| {
                    if consumed.contains(other) {
                        return false;
                    }
                    if *is_dir {
                        folded(other) == stem
                    } else {
                        let other_stem = other
                            .rsplit_once('.')
                            .map_or(other.as_str(), |(stem, _)| stem);
                        folded(other_stem) == stem
                    }
                })
                .cloned()
                .collect();
            let mut contents: BTreeMap<String, (u64, Sha256)> = BTreeMap::new();
            let mut bytes = 0_u64;
            let mut seconds = None;
            let mut unreadable = false;
            if let Some((size, hash)) =
                hash_file(&dir.join(file), &mut bytes, &mut seconds, &mut unreadable)
            {
                contents.insert(name.clone(), (size, hash));
            }
            for (other, path, is_dir, ..) in &companions {
                if *is_dir {
                    walk_mod_folder(
                        path,
                        other,
                        &mut contents,
                        &mut bytes,
                        &mut seconds,
                        &mut unreadable,
                    );
                } else if let Some((size, hash)) =
                    hash_file(path, &mut bytes, &mut seconds, &mut unreadable)
                {
                    contents.insert(other.clone(), (size, hash));
                }
                consumed.insert(other.clone());
            }
            let off = *forced_off
                || all_off
                || *ended
                || match &on_set {
                    None => false,
                    Some(on) => !on.contains(&file.to_ascii_lowercase()),
                };
            let gray = if unreadable {
                Some(Gray::Unreadable)
            } else if store.contains(&contents) {
                Some(Gray::Held)
            } else {
                None
            };
            rows.push(ModRow {
                place,
                source: source.to_owned(),
                name: name.clone(),
                file: file.clone(),
                dir: dir.clone(),
                off,
                bytes,
                seconds,
                checked: gray.is_none(),
                gray,
            });
        }
        for (other, ..) in &listed {
            if !consumed.contains(other) && !(dir == folder && disabled.contains(other)) {
                left_out += 1;
            }
        }
    }
    (rows, left_out)
}

/// A file's name without the `.off` or `.disabled` ending, and whether it had one.
pub(super) fn strip_ending(name: &str) -> (&str, bool) {
    let lower = name.to_ascii_lowercase();
    for ending in [".off", ".disabled"] {
        if lower.ends_with(ending) {
            return (&name[..name.len() - ending.len()], true);
        }
    }
    (name, false)
}

/// The files whose names the state file says are on; one that cannot be read leaves them all
/// off.
fn state_on(file: &Path, kind: StateKind) -> BTreeSet<String> {
    let mut on = BTreeSet::new();
    let Ok(bytes) = fs::read(file) else {
        return on;
    };
    if bytes.len() > 1 << 20 {
        return on;
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return on;
    };
    match kind {
        StateKind::Gimzzy => {
            if json.get("enabled").and_then(serde_json::Value::as_bool) != Some(true) {
                return on;
            }
            for path in json
                .get("approved")
                .and_then(serde_json::Value::as_object)
                .into_iter()
                .flat_map(|approved| approved.keys())
            {
                on.insert(base_name(path).to_ascii_lowercase());
            }
        }
        StateKind::Victory => {
            for entry in json
                .get("mods")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                if entry.get("enabled").and_then(serde_json::Value::as_bool) != Some(true) {
                    continue;
                }
                for file in entry
                    .get("files")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(path) = file.get("path").and_then(serde_json::Value::as_str) {
                        on.insert(base_name(path).to_ascii_lowercase());
                    }
                }
            }
        }
    }
    on
}

/// The last component of a path another launcher wrote with `/` or `\`.
fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether a file name ends in `.dll` or `.asi`, whatever its case.
pub(super) fn mod_file(name: &str) -> bool {
    matches!(
        name.rsplit_once('.'),
        Some((_, ext)) if ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("asi")
    )
}

/// Hashes a file, counting its bytes and change time; `None` when it is too large or unreadable.
fn hash_file(
    path: &Path,
    bytes: &mut u64,
    seconds: &mut Option<u64>,
    unreadable: &mut bool,
) -> Option<(u64, Sha256)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MOD_FILE {
        *unreadable = true;
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Hasher::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut size = 0_u64;
    loop {
        let count = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(_) => {
                *unreadable = true;
                return None;
            }
        };
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
    *bytes = bytes.saturating_add(size);
    if let Some(changed) = modified(path) {
        *seconds = Some(seconds.map_or(changed, |old| old.max(changed)));
    }
    Some((size, hasher.finish()))
}

/// Adds a companion folder's files to a mod's contents, bounded as a mod is.
fn walk_mod_folder(
    root: &Path,
    prefix: &str,
    contents: &mut BTreeMap<String, (u64, Sha256)>,
    bytes: &mut u64,
    seconds: &mut Option<u64>,
    unreadable: &mut bool,
) {
    let mut stack = vec![(root.to_owned(), prefix.to_owned(), 0_usize)];
    while let Some((folder, relative, depth)) = stack.pop() {
        if depth > 16 || contents.len() > MOD_ENTRIES {
            *unreadable = true;
            return;
        }
        let Ok(list) = fs::read_dir(&folder) else {
            *unreadable = true;
            return;
        };
        for entry in list.flatten() {
            let path = entry.path();
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                *unreadable = true;
                return;
            };
            let Ok(meta) = fs::symlink_metadata(&path) else {
                *unreadable = true;
                return;
            };
            let next = format!("{relative}/{name}");
            if meta.is_dir() {
                stack.push((path, next, depth + 1));
            } else if meta.is_file() {
                if let Some((size, hash)) = hash_file(&path, bytes, seconds, unreadable) {
                    contents.insert(next, (size, hash));
                }
            } else {
                *unreadable = true;
                return;
            }
            if contents.len() > MOD_ENTRIES {
                *unreadable = true;
                return;
            }
        }
    }
}
