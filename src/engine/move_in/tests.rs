//! The look, the list and BRING OVER, on homes the tests make in a temporary folder.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;

use super::copy::{Checkpoint, FREE, hook};
use super::*;
use crate::engine::fetch::Cancel;
use crate::engine::find::CONFIG_FILE;
use crate::engine::mods;
use crate::engine::saves::{Build, Destination, Saves, Step, during};
use crate::engine::state::{DataFolder, Folders, Settings, State};

const TITLE_HEX: &str = "7952987A";
const SCID: &str = "00000000-0000-0000-0000-00007952987a";
const SLOT: &str = "SARC0003~f3a9b3e1a0576ae3";

fn plain(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        crate::engine::state::without_verbatim(path)
    }
    #[cfg(target_os = "linux")]
    {
        path
    }
}

fn homes(root: &Path) -> Homes {
    #[cfg(target_os = "linux")]
    {
        Homes {
            home: root.join("home"),
            dirs: [
                root.join("home/Downloads"),
                root.join("home/Desktop"),
                root.join("home/Documents"),
            ],
            config: root.join("xdg_config"),
            data: root.join("xdg_data"),
            cache: root.join("xdg_cache"),
        }
    }
    #[cfg(windows)]
    {
        Homes {
            home: root.join("home"),
            dirs: [
                root.join("home/Downloads"),
                root.join("home/Desktop"),
                root.join("home/Documents"),
            ],
            config: root.join("roaming"),
            local: root.join("local"),
        }
    }
}

thread_local! {
    static PAUSE: RefCell<Option<(PathBuf, Duration)>> = const { RefCell::new(None) };
}

/// Sleeps just before a title folder at `path` is read, when the test asked it to.
pub(super) fn pause(path: &Path) {
    let wait = PAUSE.with_borrow(|slot| {
        slot.as_ref()
            .filter(|(target, _)| path.starts_with(target))
            .map(|(_, delay)| *delay)
    });
    if let Some(delay) = wait {
        std::thread::sleep(delay);
    }
}

fn folders(homes: &Homes) -> Folders {
    #[cfg(target_os = "linux")]
    {
        Folders {
            config: homes.config.join("sixstar"),
            data: homes.data.join("sixstar"),
        }
    }
    #[cfg(windows)]
    {
        Folders {
            config: homes.config.join("sixstar"),
            data: homes.local.join("sixstar"),
        }
    }
}

fn vodka_data(homes: &Homes) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        homes.data.join("vodka/data")
    }
    #[cfg(windows)]
    {
        homes.config.join("app.skuza.vodka/data")
    }
}

fn vodka_config(homes: &Homes) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        homes.config.join("vodka/launcher-config.json")
    }
    #[cfg(windows)]
    {
        homes.config.join("app.skuza.vodka/launcher-config.json")
    }
}

fn victory_data(homes: &Homes) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        homes.data.join("VIctoryBogdy/data")
    }
    #[cfg(windows)]
    {
        homes.local.join("VIctoryBogdy/data")
    }
}

fn victory_config(homes: &Homes) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        homes.data.join("VIctoryBogdy/launcher/config.json")
    }
    #[cfg(windows)]
    {
        homes.local.join("VIctoryBogdy/launcher/config.json")
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the tests pass a json! literal"
)]
fn json_file(path: &Path, value: serde_json::Value) {
    write(path, value.to_string().as_bytes());
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn touch_all(root: &Path, seconds: u64) {
    let time = UNIX_EPOCH + Duration::from_secs(seconds);
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let file = fs::File::options().write(true).open(&path).unwrap();
                file.set_times(fs::FileTimes::new().set_modified(time))
                    .unwrap();
            }
        }
    }
}

fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let bytes = if path.is_dir() {
                todo.push(path.clone());
                None
            } else {
                Some(fs::read(&path).unwrap())
            };
            result.insert(path.strip_prefix(root).unwrap().to_owned(), bytes);
        }
    }
    result
}

fn stamps(root: &Path) -> BTreeMap<PathBuf, (bool, Vec<u8>, SystemTime)> {
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let modified = meta.modified().unwrap();
            let bytes = if meta.is_dir() {
                todo.push(path.clone());
                Vec::new()
            } else {
                fs::read(&path).unwrap()
            };
            result.insert(
                path.strip_prefix(root).unwrap().to_owned(),
                (meta.is_dir(), bytes, modified),
            );
        }
    }
    result
}

#[cfg(target_os = "linux")]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    junction::create(target, link).unwrap();
}

fn word(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn label(title: &str, out: &mut [u8]) {
    let mut at = 0;
    for unit in title.encode_utf16() {
        out[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
}

fn slot_data() -> Vec<u8> {
    let mut data = vec![0_u8; 0x1a0];
    data[..4].copy_from_slice(b"ASAV");
    word(&mut data, 4, 2);
    word(&mut data, 8, 1);
    word(&mut data, 0x0c, 3);
    word(&mut data, 0x10, 0x180);
    word(&mut data, 0x14, 0x170);
    word(&mut data, 0x18, 0x180);
    word(&mut data, 0x1c, 0x370);
    data[0x20..0x28].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
    label("(Test) Slam Dunk", &mut data[0x28..0x128]);
    data[0x128..0x130].copy_from_slice(b"SARC0003");
    word(&mut data, 0x154, 0x001c_a430);
    data[0x158..0x15c].copy_from_slice(&32.67_f32.to_le_bytes());
    word(&mut data, 0x15c, 3);
    word(&mut data, 0x160, 0x14c7_a6b1);
    word(&mut data, 0x168, 0x1a0);
    for (at, byte) in data[0x170..0x180].iter_mut().enumerate() {
        *byte = at as u8;
    }
    data
}

fn slot_header() -> Vec<u8> {
    let mut header = vec![0_u8; 296];
    word(&mut header, 0, 6);
    word(&mut header, 4, 0x1a0);
    word(&mut header, 8, 0x5525_f10f);
    header[0x10..0x18].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
    word(&mut header, 0x18, 0x001c_a430);
    word(&mut header, 0x1c, 0x180);
    word(&mut header, 0x20, 0x370);
    label("(Test) Slam Dunk", &mut header[0x24..0x124]);
    word(&mut header, 0x0c, 0x0fe4_baa1);
    header
}

fn slot_manifest() -> Vec<u8> {
    let mut out = Vec::new();
    for name in ["SARC0003", "SARC0003", "Save Game Data", "Save Game Header"] {
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }
    out
}

/// The folder of the story slot that [`slot_entries`] makes.
fn slot_of(title: &Path) -> PathBuf {
    title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1")
}

/// A valid save as a port's title folder keeps it: `saves` with one whole story slot and `storage`.
fn slot_entries(title: &Path) {
    let v1 = slot_of(title);
    write(&v1.join("0"), &slot_data());
    write(&v1.join("1"), &slot_header());
    write(&v1.join("manifest"), &slot_manifest());
    write(&title.join("storage/extra"), b"storage");
    dir(&title.join("storage/empty"));
}

fn game_dir(root: &Path, name: &str) -> PathBuf {
    let outer = root.join("Games").join(name);
    let game = outer.join("game");
    write(
        &game.join(CONFIG_FILE),
        format!(
            "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList><Executable Name=\"game.exe\"/></ExecutableList></Game>"
        )
        .as_bytes(),
    );
    write(&game.join("game.exe"), b"MZ");
    write(&outer.join("readme.txt"), b"text");
    game
}

struct Drive {
    root: tempfile::TempDir,
    homes: Homes,
    folders: Folders,
    game: PathBuf,
    exe: PathBuf,
}

impl Drive {
    fn new(with_game: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let base = plain(fs::canonicalize(root.path()).unwrap());
        let homes = homes(&base);
        let folders = folders(&homes);
        let game = base.join("Games").join("MyGame");
        write(
            &game.join(CONFIG_FILE),
            format!(
                "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList><Executable Name=\"game.exe\"/></ExecutableList></Game>"
            )
            .as_bytes(),
        );
        write(&game.join("game.exe"), b"MZ");
        let exe = game.join("game.exe");
        let drive = Self {
            root,
            homes,
            folders,
            game,
            exe,
        };
        let mut settings = Settings::default();
        if with_game {
            settings.game_folder = Some(drive.game.clone());
            settings.game_exe = Some(drive.exe.clone());
        }
        drive.save_settings(&settings);
        drive
    }

    fn base(&self) -> PathBuf {
        plain(fs::canonicalize(self.root.path()).unwrap())
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    fn save_settings(&self, settings: &Settings) {
        settings.save(&self.folders.config).unwrap();
    }

    fn data(&self) -> DataFolder {
        let mut state = State::open(self.folders.clone()).unwrap();
        state.judge().unwrap()
    }

    fn saves(&self) -> Saves {
        let mut state = State::open(self.folders.clone()).unwrap();
        let data = state.judge().unwrap();
        Saves::open(data, state.settings()).unwrap()
    }

    fn play(&self) -> PathBuf {
        self.folders.data.join("game/data").join(TITLE_HEX)
    }
}

/// Runs BRING OVER with a fresh DataFolder and no progress.
fn bring(drive: &Drive, settings: &mut Settings, list: &List) -> Outcome {
    let data = drive.data();
    bring_over(&data, settings, list, &Cancel::default(), &mut |_| {})
}

/// The free space the copy asks for during its run, restored when dropped.
struct FreeSpace(Option<u64>);

impl FreeSpace {
    fn set(bytes: u64) -> Self {
        Self(FREE.with(|cell| cell.replace(Some(bytes))))
    }
}

impl Drop for FreeSpace {
    fn drop(&mut self) {
        FREE.with(|cell| cell.set(self.0));
    }
}

/// A port folder named `name` in Downloads, with a valid save; `larp` adds `bin/larp.exe`.
fn port(drive: &Drive, name: &str, seconds: u64, larp: bool) -> PathBuf {
    let folder = drive.homes.home.join("Downloads").join(name);
    if larp {
        write(&folder.join("bin").join("larp.exe"), b"MZ");
    }
    let title = folder.join("data").join(TITLE_HEX);
    slot_entries(&title);
    touch_all(&title.join("saves"), seconds);
    folder
}

fn row_of<'a>(list: &'a List, name: &str) -> &'a SaveRow {
    list.saves
        .iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| {
            panic!(
                "no save row {name}: {:?}",
                list.saves.iter().map(|row| &row.name).collect::<Vec<_>>()
            )
        })
}

fn mod_row<'a>(list: &'a List, name: &str) -> &'a ModRow {
    list.mods
        .iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| {
            panic!(
                "no mod row {name}: {:?}",
                list.mods.iter().map(|row| &row.name).collect::<Vec<_>>()
            )
        })
}

// ---- M-1: the places and the look ----

#[test]
fn m1_unpacked_in_downloads_and_beside_the_game() {
    let drive = Drive::new(true);
    let downloads = port(&drive, "Larp", 1_700_000_000, true);
    let beside = drive.base().join("Games").join("Better");
    write(&beside.join("lmb.toml"), b"[lmb]\n");
    let title = beside.join("data").join(TITLE_HEX);
    slot_entries(&title);
    touch_all(&title.join("saves"), 1_700_000_100);
    write(&beside.join("mods").join("a.asi"), b"a");
    write(&beside.join("bin/plugins").join("b.dll"), b"b");
    write(&downloads.join("mods").join("c.asi"), b"c");

    let list = look(&drive.homes, &drive.settings());
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(names, ["larp", "Larp More Better"]);
    assert_eq!(list.places[0].port.as_deref(), Some(downloads.as_path()));
    assert_eq!(list.places[0].program, Program::Larp);
    assert_eq!(list.places[1].program, Program::Lmb);
    assert_eq!(list.saves.len(), 2);
    assert_eq!(list.saves[0].name, "Larp More Better");
    assert!(list.saves[0].checked);
    assert!(!list.saves[1].checked);
    assert_eq!(mod_row(&list, "a.asi").source, "Larp More Better");
    assert_eq!(mod_row(&list, "b.dll").source, "Larp More Better");
    assert_eq!(mod_row(&list, "c.asi").source, "larp");
    let settings = list.settings.as_ref().expect("the line without a mark");
    assert_eq!(settings.place, None);
    assert_eq!(settings.name, "Larp More Better");
    assert_eq!(list.holding(), vec![1, 0]);
    assert!(list.can_bring_over(&drive.settings()));
    assert!(list.warning());
}

#[test]
fn m1_all_sources_once_newest_save_first() {
    let drive = Drive::new(true);
    port(&drive, "Alpha", 1_700_000_000, false);
    port(&drive, "Beta", 1_700_000_500, false);
    port(&drive, "Gamma", 1_700_000_200, false);

    let list = look(&drive.homes, &drive.settings());
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(names, ["Alpha", "Beta", "Gamma"]);
    let seconds: Vec<Option<u64>> = list.saves.iter().map(|row| row.seconds).collect();
    assert!(
        seconds.windows(2).all(|pair| pair[0] >= pair[1]),
        "{seconds:?}"
    );
    assert_eq!(list.saves.len(), 3);
    assert_eq!(list.saves.iter().filter(|row| row.checked).count(), 1);
    assert_eq!(list.saves[0].name, "Beta");
    assert_eq!(list.holding().len(), 3);
}

#[cfg(target_os = "linux")]
#[test]
fn m1_linux_places_found_as_ported() {
    // larp: the fixed data folder, its pfx mods and its settings.
    let drive = Drive::new(false);
    let title = drive.homes.data.join("larp/data").join(TITLE_HEX);
    slot_entries(&title);
    write(&title.join("settings.ini"), b"[picture]\ngamma = 10\n");
    let user = drive.homes.data.join("larp/pfx/drive_c/users/zebra");
    write(&user.join("AppData/Local/larp/mods/one.asi"), b"one");
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "larp");
    assert_eq!(list.places[0].program, Program::Larp);
    assert!(list.places[0].port.is_none());
    assert_eq!(list.saves.len(), 1);
    assert!(list.saves[0].gray.is_none());
    assert_eq!(mod_row(&list, "one.asi").source, "larp");
    let settings = list.settings.as_ref().expect("larp's settings");
    assert_eq!(settings.place, Some(0));
    assert_eq!(settings.name, "larp");
    assert!(settings.checked);
    assert!(list.game.is_none());

    // Vodka Continued: fixed data, its config's game, mods and larp exe.
    let drive = Drive::new(false);
    let title = drive.homes.data.join("vodka/data").join(TITLE_HEX);
    slot_entries(&title);
    let game = game_dir(&drive.base(), "VodkaGame");
    let program = drive.base().join("Games").join("VodkaProgram");
    write(&program.join("vodka-continued.exe"), b"MZ");
    write(&program.join("mods").join("beside.asi"), b"beside");
    let mods_dir = drive.base().join("OtherMods");
    write(&mods_dir.join("listed.dll"), b"listed");
    json_file(
        &drive.homes.config.join("vodka/launcher-config.json"),
        json!({"paths": {
            "dataDir": text(&drive.homes.data.join("vodka/data")),
            "gameDir": text(&game),
            "larpExe": text(&program.join("vodka-continued.exe")),
            "modsDir": text(&mods_dir),
        }}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "Vodka Continued");
    assert!(list.places[0].port.is_none());
    assert_eq!(list.saves.len(), 1);
    assert!(list.saves[0].gray.is_none());
    assert_eq!(mod_row(&list, "listed.dll").source, "Vodka Continued");
    assert!(
        list.mods.iter().all(|row| row.name != "beside.asi"),
        "modsDir wins over the folder beside larpExe"
    );
    let game_row = list.game.as_ref().expect("the game Vodka names");
    assert_eq!(game_row.folder, game);
    assert_eq!(game_row.exe, game.join("game.exe"));
    let settings = list.settings.as_ref().expect("the line without a mark");
    assert_eq!(settings.place, None);
    assert_eq!(settings.name, "Vodka Continued");
    assert!(!settings.checked);

    // VIctory: its data, its own player folder, its game_dir.
    let drive = Drive::new(false);
    let title = drive.homes.data.join("VIctoryBogdy/data").join(TITLE_HEX);
    slot_entries(&title);
    let player = title.join("profiles").join("player7");
    let v1 = player
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    write(&v1.join("0"), &slot_data());
    write(&v1.join("1"), &slot_header());
    write(&v1.join("manifest"), &slot_manifest());
    write(&player.join("storage/extra"), b"storage");
    json_file(
        &drive.homes.data.join("VIctoryBogdy/launcher/config.json"),
        json!({"game_dir": text(&game)}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "VIctory");
    assert_eq!(list.places[0].program, Program::Victory);
    let names: Vec<&str> = list.saves.iter().map(|row| row.name.as_str()).collect();
    assert!(names.contains(&"VIctory"), "{names:?}");
    assert!(names.contains(&"VIctory, player player7"), "{names:?}");
    assert_eq!(row_of(&list, "VIctory, player player7").gray, None);
    assert!(list.game.as_ref().is_some_and(|row| row.folder == game));

    // Suspect: its data and mods below its home.
    let drive = Drive::new(false);
    let suspect = drive.homes.data.join("Suspect");
    slot_entries(&suspect.join("data").join(TITLE_HEX));
    write(&suspect.join("mods").join("s.asi"), b"s");
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "Suspect");
    assert_eq!(list.places[0].program, Program::Suspect);
    assert_eq!(mod_row(&list, "s.asi").source, "Suspect");
}

#[cfg(windows)]
#[test]
fn m1_windows_places_found_as_ported() {
    // larp: its config's larp_root as a port folder; %LOCALAPPDATA%\larp\mods gives no row.
    let drive = Drive::new(false);
    let root = drive.base().join("Unpacked").join("Larp");
    write(&root.join("bin").join("larp.exe"), b"MZ");
    slot_entries(&root.join("data").join(TITLE_HEX));
    write(&root.join("mods").join("port.asi"), b"p");
    write(&drive.homes.local.join("larp/mods").join("never.asi"), b"n");
    json_file(
        &drive.homes.local.join("LarpCity Launcher/config.json"),
        json!({"larp_root": text(&root)}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "larp");
    assert!(list.places[0].port.is_some());
    assert_eq!(list.saves.len(), 1);
    assert_eq!(mod_row(&list, "port.asi").source, "larp");
    assert!(list.mods.iter().all(|row| row.name != "never.asi"));

    // Vodka Continued: both data folders, its native mods, its config.
    let drive = Drive::new(false);
    for data in [
        drive.homes.config.join("app.skuza.vodka/data"),
        drive.homes.local.join("VodkaContinued/Native/data"),
    ] {
        slot_entries(&data.join(TITLE_HEX));
    }
    write(
        &drive
            .homes
            .local
            .join("VodkaContinued/Native/mods/native.asi"),
        b"n",
    );
    let game = game_dir(&drive.base(), "VodkaGame");
    let program = drive.base().join("Games").join("VodkaProgram");
    write(&program.join("vodka-continued.exe"), b"MZ");
    write(&program.join("mods").join("beside.asi"), b"b");
    json_file(
        &drive
            .homes
            .config
            .join("app.skuza.vodka/launcher-config.json"),
        json!({"paths": {
            "dataDir": text(&drive.homes.config.join("app.skuza.vodka/data")),
            "gameDir": text(&game),
            "larpExe": text(&program.join("vodka-continued.exe")),
        }}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 2);
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Vodka Continued (app.skuza.vodka)",
            "Vodka Continued (Native)"
        ]
    );
    assert_eq!(list.saves.len(), 2);
    assert_eq!(
        mod_row(&list, "native.asi").source,
        "Vodka Continued (app.skuza.vodka)"
    );
    assert_eq!(
        mod_row(&list, "beside.asi").source,
        "Vodka Continued (app.skuza.vodka)"
    );
    assert_eq!(list.game.as_ref().map(|row| row.folder.clone()), Some(game));

    // VODKA-RDNA and Tequila: fixed data folders and configs; Tequila has a player's save.
    let drive = Drive::new(false);
    slot_entries(
        &drive
            .homes
            .config
            .join("app.vglalala.vodka-rdna/data")
            .join(TITLE_HEX),
    );
    let title = drive
        .homes
        .config
        .join("app.tequila.launcher/data")
        .join(TITLE_HEX);
    slot_entries(&title);
    let player = title.join("profiles").join("p1");
    let v1 = player
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    write(&v1.join("0"), &slot_data());
    write(&v1.join("1"), &slot_header());
    write(&v1.join("manifest"), &slot_manifest());
    write(&player.join("storage/extra"), b"storage");
    for (base, key) in [
        ("app.vglalala.vodka-rdna", "VodkaRdnaGame"),
        ("app.tequila.launcher", "TequilaGame"),
    ] {
        let game = game_dir(&drive.base(), key);
        json_file(
            &drive.homes.config.join(base).join("launcher-config.json"),
            json!({"paths": {"gameDir": text(&game)}}),
        );
    }
    let list = look(&drive.homes, &drive.settings());
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(names, ["VODKA-RDNA", "Tequila"]);
    assert_eq!(list.saves.len(), 3);
    assert!(
        list.saves
            .iter()
            .any(|row| row.name == "Tequila, player p1")
    );
    assert!(list.game.is_some());

    // VIctory: four data folders, bogdy mods and its own mods book, its game_dir.
    let drive = Drive::new(false);
    for data in [
        "VIctoryBogdy/data",
        "VIctoryBogdy-NVIDIA/nativa/data",
        "bogdy/data",
        "victory/data",
    ] {
        slot_entries(&drive.homes.local.join(data).join(TITLE_HEX));
    }
    write(&drive.homes.local.join("bogdy/mods/one.asi"), b"1");
    let own = drive.homes.local.join("VIctoryBogdy/mods/own");
    write(&own.join("first").join("own.asi"), b"own");
    write(&own.join("first").join("other.asi"), b"oth");
    json_file(
        &own.join("own-mods.json"),
        json!({"mods": [
            {"name": "own.asi", "enabled": true, "files": [{"path": "own.asi"}]},
            {"name": "other.asi", "enabled": false, "files": [{"path": "other.asi"}]},
        ]}),
    );
    let game = game_dir(&drive.base(), "VictoryGame");
    json_file(
        &drive.homes.local.join("VIctoryBogdy/launcher/config.json"),
        json!({"game_dir": text(&game)}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 4);
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "VIctory (VIctoryBogdy)",
            "VIctory (nativa)",
            "VIctory (bogdy)",
            "VIctory (victory)"
        ]
    );
    assert_eq!(mod_row(&list, "one.asi").source, "VIctory (VIctoryBogdy)");
    assert!(!mod_row(&list, "own.asi").off);
    assert!(mod_row(&list, "other.asi").off);
    assert!(list.game.is_some());

    // Gimzzy Larp: its data, its local mods and local-mods.json.
    let drive = Drive::new(false);
    slot_entries(&drive.homes.config.join("GimzzyLarp/data").join(TITLE_HEX));
    let local = drive.homes.config.join("GimzzyLarp/mods/local");
    write(&local.join("g.asi"), b"g");
    write(&local.join("h.asi"), b"h");
    let mut approved = serde_json::Map::new();
    approved.insert(text(&local.join("g.asi")), json!("x"));
    json_file(
        &drive.homes.config.join("GimzzyLarp/local-mods.json"),
        json!({"enabled": true, "approved": approved}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "Gimzzy Larp");
    assert_eq!(list.places[0].program, Program::Gimzzy);
    assert!(!mod_row(&list, "g.asi").off);
    assert!(mod_row(&list, "h.asi").off);

    // Suspect: home.txt names its home; data and native/home/data are two save rows.
    let drive = Drive::new(false);
    let home = drive.base().join("SuspectHome");
    slot_entries(&home.join("data").join(TITLE_HEX));
    slot_entries(&home.join("native/home/data").join(TITLE_HEX));
    write(&home.join("mods").join("suspect.asi"), b"s");
    write(
        &drive.homes.local.join("Suspect/home.txt"),
        text(&home).as_bytes(),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 2);
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(names, ["Suspect (SuspectHome)", "Suspect (home)"]);
    assert_eq!(
        mod_row(&list, "suspect.asi").source,
        "Suspect (SuspectHome)"
    );

    // Darner and FoxHound: data and mods beside data.
    let drive = Drive::new(false);
    for folder in ["darner", "foxhound"] {
        slot_entries(&drive.homes.local.join(folder).join("data").join(TITLE_HEX));
        write(
            &drive
                .homes
                .local
                .join(folder)
                .join("mods")
                .join(format!("{folder}.asi")),
            b"m",
        );
    }
    let list = look(&drive.homes, &drive.settings());
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(names, ["Darner", "FoxHound"]);
    assert_eq!(list.saves.len(), 2);
    assert_eq!(mod_row(&list, "darner.asi").source, "Darner");
    assert_eq!(mod_row(&list, "foxhound.asi").source, "FoxHound");

    // Americas Launcher: GameFolder names the game, a *Folder key names a port folder.
    let drive = Drive::new(false);
    let game = game_dir(&drive.base(), "AmericasGame");
    let runner = drive.base().join("Runner");
    write(&runner.join("bin").join("larp.exe"), b"MZ");
    slot_entries(&runner.join("data").join(TITLE_HEX));
    json_file(
        &drive.homes.local.join("AmericasLauncher/config.json"),
        json!({
            "GameFolder": text(&game),
            "GameExe": text(&game.join("game.exe")),
            "darnerFolder": text(&runner),
        }),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 2);
    assert_eq!(list.places[0].name, "larp");
    assert_eq!(list.places[1].name, "Americas Launcher");
    assert_eq!(list.saves.len(), 1);
    let game_row = list.game.as_ref().expect("the game Americas names");
    assert_eq!(game_row.folder, game);
    assert_eq!(game_row.exe, game.join("game.exe"));
    assert_eq!(game_row.source, "Americas Launcher");

    // Gimzzy's onboarding names the data, saves and storage folders elsewhere.
    let drive = Drive::new(false);
    let data = drive.base().join("GimzzyData");
    let saves = drive.base().join("GimzzySaves");
    let storage = drive.base().join("GimzzyStorage");
    dir(&data.join(TITLE_HEX));
    let v1 = saves
        .join("0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    write(&v1.join("0"), &slot_data());
    write(&v1.join("1"), &slot_header());
    write(&v1.join("manifest"), &slot_manifest());
    write(&storage.join("extra"), b"storage");
    json_file(
        &drive.homes.config.join("GimzzyLarp/onboarding.json"),
        json!({"locations": {
            "Data": text(&data),
            "Saves": text(&saves),
            "Storage": text(&storage),
        }}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "Gimzzy Larp");
    assert_eq!(list.saves.len(), 1);
    assert!(list.saves[0].gray.is_none(), "{:?}", list.saves[0].gray);
}

#[test]
fn every_row_of_the_places_table_expands_to_a_path() {
    let drive = Drive::new(false);
    let mut paths = 0;
    for (program, data, mods, setting) in super::places::ROWS {
        for text in data.iter().chain(mods.iter()).chain(setting.iter()) {
            let text: &str = text;
            let concrete = text.replace("/*/", "/x/").replace("/*", "/x");
            assert!(
                !super::places::expand(&drive.homes, &concrete).is_empty(),
                "{program:?}: {text}"
            );
            paths += 1;
        }
    }
    assert!(paths >= 4, "the table holds {paths} paths");
    assert!(
        !super::places::expand(&drive.homes, "@Suspect/data").is_empty(),
        "the @Suspect root parses on every system"
    );
}

#[test]
fn m1_bad_homes_are_quiet_and_fast() {
    let drive = Drive::new(false);
    for value in [
        json!({"paths": {"dataDir": "relative/data"}}),
        json!({"paths": {"dataDir": "\\\\server\\share\\data"}}),
        json!({"paths": {"dataDir": "//server/share/data"}}),
    ] {
        json_file(
            &drive.homes.config.join("vodka/launcher-config.json"),
            value,
        );
        let began = std::time::Instant::now();
        let list = look(&drive.homes, &drive.settings());
        assert!(
            began.elapsed() < Duration::from_millis(100),
            "the look took {:?}",
            began.elapsed()
        );
        assert!(list.is_empty());
    }
    // A 2 MiB settings file and a broken one are passed over.
    write(
        &drive.homes.config.join("vodka/launcher-config.json"),
        &vec![b'x'; (1 << 20) * 2],
    );
    write(
        &drive.homes.config.join("GimzzyLarp/onboarding.json"),
        b"{not json",
    );
    let began = std::time::Instant::now();
    assert!(look(&drive.homes, &drive.settings()).is_empty());
    assert!(began.elapsed() < Duration::from_millis(100));

    // Every place is a file where a folder belongs, Downloads included.
    let drive = Drive::new(false);
    for path in [
        drive.homes.config.join("vodka/launcher-config.json"),
        drive.homes.config.join("GimzzyLarp/onboarding.json"),
        drive.homes.data_marker(),
        drive.homes.home.join("Downloads"),
    ] {
        dir(path.parent().unwrap());
        write(&path, b"a file");
    }
    let began = std::time::Instant::now();
    assert!(look(&drive.homes, &drive.settings()).is_empty());
    assert!(began.elapsed() < Duration::from_millis(100));

    // A folder the person cannot read is passed over without an error.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let drive = Drive::new(false);
        let locked = drive.homes.data.join("larp");
        slot_entries(&locked.join("data").join(TITLE_HEX));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let list = look(&drive.homes, &drive.settings());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        drop(list);
    }
}

impl Homes {
    fn data_marker(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            self.data.join("larp/data")
        }
        #[cfg(windows)]
        {
            self.local.join("larp/data")
        }
    }
}

// ---- M-2: BRING OVER from an empty SixStar and with progress before ----

#[test]
fn m2_bring_over_empty_and_with_progress() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let source_saves = tree(&folder.join("data").join(TITLE_HEX).join("saves"));
    let source_storage = tree(&folder.join("data").join(TITLE_HEX).join("storage"));
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert_eq!(outcome.saves.len(), 1);
    assert_eq!(outcome.saves[0].set.as_deref(), Some("From larp"));
    assert_eq!(
        outcome.saves[0].result.as_ref().unwrap(),
        &SaveState::InPlay
    );
    assert!(!outcome.game);
    assert!(outcome.brought());
    assert!(settings.move_in_done);
    assert_eq!(settings.brought_over.len(), 1);
    assert_eq!(settings.brought_over[0].name, "larp");
    assert_eq!(settings.brought_over[0].program, Program::Larp);
    drive.save_settings(&settings);
    // The next start plays with the brought save.
    drop(outcome);
    let saves = drive.saves();
    assert!(saves.has_story_slot().unwrap());
    assert_eq!(tree(&saves.title().join("saves")), source_saves);
    assert_eq!(tree(&saves.title().join("storage")), source_storage);
    assert_eq!(saves.inspect().unwrap().named, []);
    drop(saves);
    assert_eq!(
        tree(&folder.join("data").join(TITLE_HEX).join("saves")),
        source_saves
    );

    // With progress in SixStar before: the set in play stays and the save is on the Saves page.
    let drive = Drive::new(true);
    port(&drive, "Larp", 1_700_000_000, true);
    let play = drive.play();
    let v1 = play
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    write(&v1.join("0"), b"mine");
    write(&v1.join("1"), b"mine");
    write(&v1.join("manifest"), b"mine");
    write(&play.join("storage/extra"), b"mine");
    let before = tree(&play);
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert_eq!(
        outcome.saves[0].result.as_ref().unwrap(),
        &SaveState::OnPage
    );
    assert_eq!(outcome.saves[0].set.as_deref(), Some("From larp"));
    drop(outcome);
    let saves = drive.saves();
    assert_eq!(tree(&play), before);
    let inventory = saves.inspect().unwrap();
    assert_eq!(inventory.named.len(), 1);
    assert_eq!(inventory.named[0].name, "From larp");
    assert!(tree(&inventory.named[0].contents().join("saves")).len() > 1);
}

// ---- M-3: the source is only read ----

#[test]
fn m3_source_tree_unchanged_after_look_bring_refused_and_killed() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    write(&folder.join("mods").join("m.asi"), b"m");
    let whole = stamps(&folder);
    let list = look(&drive.homes, &drive.settings());
    assert!(stamps(&folder) == whole, "the look changed the source");
    let mut settings = drive.settings();
    let _outcome = bring(&drive, &mut settings, &list);
    assert!(stamps(&folder) == whole, "BRING OVER changed the source");

    // A refused save: a damaged story slot the importer refuses.
    let drive = Drive::new(true);
    let folder = drive.homes.home.join("Downloads").join("Broken");
    write(&folder.join("bin").join("larp.exe"), b"MZ");
    let title = folder.join("data").join(TITLE_HEX);
    slot_entries(&title);
    let broken = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1")
        .join("0");
    write(&broken, b"not a story container");
    let whole = stamps(&folder);
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    let Err(_) = outcome.saves[0].result else {
        panic!("the damaged slot is refused");
    };
    assert!(stamps(&folder) == whole, "a refused run changed the source");

    // A stopped run.
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let whole = stamps(&folder);
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    let stopped = std::panic::catch_unwind(AssertUnwindSafe(|| {
        hook::during(
            |step| {
                if step == Checkpoint::Copied {
                    std::panic::panic_any(Stopped);
                }
            },
            || bring(&drive, &mut settings, &list),
        )
    }));
    let Err(_) = stopped else {
        panic!("the hook did not stop");
    };
    assert!(stamps(&folder) == whole, "a stopped run changed the source");
}

struct Stopped;

// ---- M-4: links, junctions, grays and shared saves ----

#[test]
fn m4_links_grays_and_shared_saves() {
    // saves as a link or a junction, with a hard-linked file inside, is taken.
    let drive = Drive::new(true);
    let elsewhere = drive.base().join("Elsewhere");
    slot_entries(&elsewhere.join(TITLE_HEX));
    let player = elsewhere.join(TITLE_HEX).join("saves/0009000000000001");
    fs::hard_link(
        player.join(SCID).join(SLOT).join("v1").join("0"),
        player.join(SCID).join(SLOT).join("v1").join("0b"),
    )
    .unwrap();
    let folder = drive.homes.home.join("Downloads").join("Linked");
    write(&folder.join("bin").join("larp.exe"), b"MZ");
    let title = folder.join("data").join(TITLE_HEX);
    dir(&title);
    link_dir(
        &elsewhere.join(TITLE_HEX).join("saves"),
        &title.join("saves"),
    );
    write(&title.join("storage/extra"), b"storage");
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.saves.len(), 1);
    assert_eq!(list.saves[0].gray, None);
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert_eq!(
        outcome.saves[0].result.as_ref().unwrap(),
        &SaveState::InPlay
    );
    let saves = drive.saves();
    assert!(
        saves
            .title()
            .join("saves/0009000000000001")
            .join(SCID)
            .join(SLOT)
            .join("v1/0b")
            .is_file()
    );
    drop(saves);

    // A link below saves makes the row gray.
    let drive = Drive::new(true);
    let folder = drive.homes.home.join("Downloads").join("InnerLink");
    write(&folder.join("bin").join("larp.exe"), b"MZ");
    let title = folder.join("data").join(TITLE_HEX);
    slot_entries(&title);
    let target = drive.base().join("Target");
    write(&target.join("x"), b"x");
    link_dir(
        &target,
        &title
            .join("saves/0009000000000001")
            .join(SCID)
            .join(SLOT)
            .join("v1")
            .join("link"),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(row_of(&list, "larp").gray, Some(Gray::Link));

    // Two sources whose saves meet are one row with the first one's storage.
    let drive = Drive::new(true);
    let shared = drive.base().join("Shared");
    let v1 = shared
        .join("0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    write(&v1.join("0"), &slot_data());
    write(&v1.join("1"), &slot_header());
    write(&v1.join("manifest"), &slot_manifest());
    for name in ["Alpha", "Beta"] {
        let folder = drive.homes.home.join("Downloads").join(name);
        let title = folder.join("data").join(TITLE_HEX);
        dir(&title);
        link_dir(&shared, &title.join("saves"));
        write(
            &title.join("storage").join(format!("{name}.bin")),
            name.as_bytes(),
        );
    }
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.saves.len(), 1);
    let alpha = plain(fs::canonicalize(drive.homes.home.join("Downloads/Alpha")).unwrap());
    assert_eq!(list.places[0].port.as_deref(), Some(alpha.as_path()));
    let storage = list.saves[0].storage.clone().unwrap();
    assert!(storage.join("Alpha.bin").is_file());

    // No storage, another player folder, only Player~…, another configuration folder: gray.
    for (case, gray) in [
        ("no_storage", Gray::NoStorage),
        ("other_player", Gray::OtherPlayer),
        ("profile_only", Gray::NoStorySlot),
        ("other_title", Gray::OtherTitle),
    ] {
        let drive = Drive::new(true);
        let folder = drive.homes.home.join("Downloads").join("Case");
        write(&folder.join("bin").join("larp.exe"), b"MZ");
        let title = folder.join("data").join(TITLE_HEX);
        match case {
            "no_storage" => {
                let v1 = title
                    .join("saves/0009000000000001")
                    .join(SCID)
                    .join(SLOT)
                    .join("v1");
                write(&v1.join("0"), &slot_data());
                write(&v1.join("1"), &slot_header());
                write(&v1.join("manifest"), &slot_manifest());
            }
            "other_player" => {
                let v1 = title
                    .join("saves/0009000000000002")
                    .join(SCID)
                    .join(SLOT)
                    .join("v1");
                write(&v1.join("0"), &slot_data());
                write(&title.join("storage/extra"), b"storage");
            }
            "profile_only" => {
                write(
                    &title
                        .join("saves/0009000000000001")
                        .join(SCID)
                        .join("Player~333dc56ddffd8ea0")
                        .join("v1/0"),
                    b"p",
                );
                write(&title.join("storage/extra"), b"storage");
            }
            "other_title" => {
                let v1 = title
                    .join("saves/0009000000000001")
                    .join("00000000-0000-0000-0000-000000000001")
                    .join(SLOT)
                    .join("v1");
                write(&v1.join("0"), &slot_data());
                write(&v1.join("1"), &slot_header());
                write(&v1.join("manifest"), &slot_manifest());
                write(&title.join("storage/extra"), b"storage");
            }
            _ => unreachable!(),
        }
        let list = look(&drive.homes, &drive.settings());
        assert_eq!(row_of(&list, "larp").gray, Some(gray), "{case}");
    }

    // The old zero configuration folder beside the title's own is left out.
    let drive = Drive::new(true);
    let folder = drive.homes.home.join("Downloads").join("Old");
    write(&folder.join("bin").join("larp.exe"), b"MZ");
    let title = folder.join("data").join(TITLE_HEX);
    slot_entries(&title);
    let old = title
        .join("saves/0009000000000001/00000000-0000-0000-0000-000000000000")
        .join(SLOT)
        .join("v1");
    write(&old.join("0"), &slot_data());
    write(&old.join("1"), &slot_header());
    write(&old.join("manifest"), &slot_manifest());
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(row_of(&list, "larp").gray, None);
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert_eq!(
        outcome.saves[0].result.as_ref().unwrap(),
        &SaveState::InPlay
    );
    let saves = drive.saves();
    assert!(
        !saves
            .title()
            .join("saves/0009000000000001/00000000-0000-0000-0000-000000000000")
            .exists()
    );
    drop(saves);

    // SixStar started once without a save: the game's own profile containers are no progress.
    let drive = Drive::new(true);
    port(&drive, "Larp", 1_700_000_000, true);
    let play = drive.play();
    write(
        &play
            .join("saves/0009000000000001")
            .join(SCID)
            .join("Player~333dc56ddffd8ea0")
            .join("v1/0"),
        b"p",
    );
    write(
        &play
            .join("saves/0009000000000001")
            .join(SCID)
            .join("SettingsProfileSettings~333dc56ddffd8ea0")
            .join("v1/0"),
        b"p",
    );
    {
        let saves = drive.saves();
        assert!(!saves.has_story_slot().unwrap());
    }
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert_eq!(
        outcome.saves[0].result.as_ref().unwrap(),
        &SaveState::InPlay
    );
}

// ---- M-5: a changing source and a stop after each step ----

#[test]
fn m5_source_change_refused_and_stop_after_each_step() {
    // A file of the source that changes between the copy and the check refuses that save only.
    let drive = Drive::new(true);
    let first = port(&drive, "Alpha", 1_700_000_500, false);
    port(&drive, "Beta", 1_700_000_000, false);
    write(&first.join("mods").join("alpha.asi"), b"alpha");
    let mut list = look(&drive.homes, &drive.settings());
    for row in &mut list.saves {
        row.checked = true;
    }
    let live = first
        .join("data")
        .join(TITLE_HEX)
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1")
        .join("0");
    let changed = Rc::new(RefCell::new(false));
    let mark = Rc::clone(&changed);
    let mut settings = drive.settings();
    let data = drive.data();
    let outcome = hook::during(
        move |step| {
            if step == Checkpoint::Copied && !mark.replace(true) {
                let mut bytes = fs::read(&live).unwrap();
                bytes.push(0);
                fs::write(&live, bytes).unwrap();
            }
        },
        || bring_over(&data, &mut settings, &list, &Cancel::default(), &mut |_| {}),
    );
    assert_eq!(outcome.saves.len(), 2);
    assert!(
        outcome.saves[0]
            .result
            .as_ref()
            .is_err_and(|error| matches!(error, Failure::SourceChanged)),
        "{:?}",
        outcome.saves[0].result
    );
    assert!(
        outcome.saves[1].result.is_ok(),
        "{:?}",
        outcome.saves[1].result
    );
    assert_eq!(outcome.saves[1].name, "Beta");
    assert!(
        outcome
            .mods
            .iter()
            .any(|item| item.name == "alpha.asi" && item.result.is_ok())
    );
    drop(data);
    let data = drive.data();
    let store = mods::Store::read(data.path()).unwrap();
    assert!(
        store
            .installed()
            .iter()
            .any(|item| item.name() == "alpha.asi")
    );
    drop(store);
    drop(data);

    // A stop after each step: the next start finds whole things only, and the offer.
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let title = folder.join("data").join(TITLE_HEX);
    write(&title.join("settings.ini"), b"[picture]\nupscaler = dlss\n");
    write(&title.join("bindings.ini"), b"bindings");
    write(&folder.join("mods").join("m.asi"), b"m");
    let list = look(&drive.homes, &drive.settings());
    assert!(list.saves[0].checked);
    assert!(list.settings.as_ref().is_some_and(|row| row.checked));
    let expected_saves = tree(&title.join("saves"));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&seen);
    let mut settings = drive.settings();
    {
        let data = drive.data();
        drop(hook::during(
            move |step| record.borrow_mut().push(step),
            || bring_over(&data, &mut settings, &list, &Cancel::default(), &mut |_| {}),
        ));
    }
    let total = seen.borrow().len();
    assert!(total >= 4, "checkpoints: {:?}", seen.borrow());
    for stop in 1..=total {
        let drive = Drive::new(true);
        let folder = port(&drive, "Larp", 1_700_000_000, true);
        let title = folder.join("data").join(TITLE_HEX);
        write(&title.join("settings.ini"), b"[picture]\nupscaler = dlss\n");
        write(&title.join("bindings.ini"), b"bindings");
        write(&folder.join("mods").join("m.asi"), b"m");
        let list = look(&drive.homes, &drive.settings());
        let mut settings = drive.settings();
        let count = Rc::new(RefCell::new(0_usize));
        let seen_at = Rc::clone(&count);
        let stopped = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let data = drive.data();
            hook::during(
                move |_| {
                    let mut count = seen_at.borrow_mut();
                    *count += 1;
                    if *count == stop {
                        std::panic::panic_any(Stopped);
                    }
                },
                || bring_over(&data, &mut settings, &list, &Cancel::default(), &mut |_| {}),
            )
        }));
        assert!(stopped.is_err(), "the hook did not stop");
        // The next start: whole things only, and the offer still stands.
        {
            let saves = drive.saves();
            let inventory = saves.inspect().unwrap();
            assert!(inventory.named.len() <= 1);
            for set in &inventory.named {
                assert_eq!(tree(&set.contents().join("saves")), expected_saves);
            }
            if saves.title().try_exists().unwrap() {
                assert_eq!(
                    tree(&saves.title().join("saves")),
                    expected_saves,
                    "the set in play is not whole"
                );
            }
        }
        assert!(!drive.settings().move_in_done);
        assert!(!look(&drive.homes, &drive.settings()).is_empty());
        // The next BRING OVER goes on cleanly.
        let list = look(&drive.homes, &drive.settings());
        let mut settings = drive.settings();
        let outcome = bring(&drive, &mut settings, &list);
        assert!(
            outcome.saves[0].result.is_ok(),
            "stop {stop}: {:?}",
            outcome.saves[0].result
        );
        drive.save_settings(&settings);
        assert!(drive.saves().has_story_slot().unwrap());
    }
}

/// A change of `saves` after its copy and before `storage`'s copy ended refuses the save.
#[test]
fn a_change_of_saves_while_storage_copies_refuses_the_save() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Alpha", 1_700_000_500, false);
    let mut list = look(&drive.homes, &drive.settings());
    for row in &mut list.saves {
        row.checked = true;
    }
    let live = folder
        .join("data")
        .join(TITLE_HEX)
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1")
        .join("0");
    let copies = Rc::new(RefCell::new(0_usize));
    let count = Rc::clone(&copies);
    let mut settings = drive.settings();
    let data = drive.data();
    let outcome = hook::during(
        move |step| {
            if step != Checkpoint::Copied {
                return;
            }
            let mut count = count.borrow_mut();
            *count += 1;
            if *count == 2 {
                let mut bytes = fs::read(&live).unwrap();
                bytes.push(b'!');
                fs::write(&live, bytes).unwrap();
            }
        },
        || bring_over(&data, &mut settings, &list, &Cancel::default(), &mut |_| {}),
    );
    assert_eq!(*copies.borrow(), 2, "saves and storage are each copied");
    assert!(
        outcome.saves[0]
            .result
            .as_ref()
            .is_err_and(|error| matches!(error, Failure::SourceChanged)),
        "{:?}",
        outcome.saves[0].result
    );
}

/// A look cut at its deadline says so, and its save goes to the Saves page instead of into play.
#[test]
fn a_look_cut_at_its_deadline_keeps_its_save_on_the_page() {
    let drive = Drive::new(true);
    port(&drive, "Larp", 1_700_000_000, true);
    let settings = drive.settings();
    let cut = look_until(&drive.homes, &settings, &[], Instant::now());
    assert!(cut.cut, "a passed deadline cuts the look");
    let mut list = look(&drive.homes, &settings);
    assert!(!list.cut, "a look that ended in time is whole");
    list.cut = true;
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert!(
        matches!(&outcome.saves[0].result, Ok(SaveState::OnPage)),
        "{:?}",
        outcome.saves[0].result
    );
    drop(outcome);
    let saves = drive.saves();
    assert_eq!(saves.inspect().unwrap().named.len(), 1);
    assert!(
        !saves.has_story_slot().unwrap(),
        "a save of a cut look went into play"
    );
}

/// A port's game goes on saving while SixStar looks at its save of 30 files and copies it. Each
/// time SixStar has something there open, it waits for a whole round of the game's writes and
/// renames: a few hundred rounds take their time.
#[test]
fn a_game_saves_without_a_failure_while_its_port_is_looked_at_and_copied() {
    let drive = Drive::new(true);
    let title = port(&drive, "Alpha", 1_700_000_500, false)
        .join("data")
        .join(TITLE_HEX);
    let slot = slot_of(&title);
    for index in 0..27_u8 {
        write(&slot.join(format!("part{index:02}")), &[index; 4096]);
    }
    let rounds = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let game = {
        let (rounds, stop) = (Arc::clone(&rounds), Arc::clone(&stop));
        let folders = [slot, title.join("storage")];
        thread::spawn(move || {
            let mut failed = Vec::new();
            let mut round = 0_u64;
            while !stop.load(Ordering::SeqCst) {
                round += 1;
                let bytes = round.to_le_bytes();
                for folder in &folders {
                    let (new, save) = (folder.join("z.tmp"), folder.join("autosave"));
                    for (call, result) in [
                        ("write", fs::write(&new, bytes)),
                        ("rename", fs::rename(&new, &save)),
                        ("write in place", fs::write(&save, bytes)),
                    ] {
                        if let Err(error) = result {
                            failed.push(format!("{call} in {}: {error}", folder.display()));
                        }
                    }
                }
                rounds.store(round, Ordering::SeqCst);
            }
            failed
        })
    };
    let data = drive.data();
    while rounds.load(Ordering::SeqCst) < 300 {
        let (title, rounds) = (title.clone(), Arc::clone(&rounds));
        let wait = move |step, path: &Path| {
            if step == Step::Read && path.starts_with(&title) {
                let begun = Instant::now();
                // The round that runs now may be past its rename.
                let whole = rounds.load(Ordering::SeqCst) + 2;
                while rounds.load(Ordering::SeqCst) < whole {
                    assert!(begun.elapsed() < Duration::from_secs(30), "no more rounds");
                    thread::yield_now();
                }
            }
            Ok(())
        };
        let (gray, outcome) = during(wait, || {
            let mut settings = drive.settings();
            let list = look(&drive.homes, &settings);
            let cancel = Cancel::default();
            let outcome = bring_over(&data, &mut settings, &list, &cancel, &mut |_| {});
            (list.saves[0].gray, outcome)
        });
        assert_eq!(gray, None);
        assert!(
            matches!(outcome.saves[0].result, Err(Failure::SourceChanged)),
            "{:?}",
            outcome.saves[0].result
        );
    }
    stop.store(true, Ordering::SeqCst);
    let failed = game.join().unwrap();
    assert!(
        failed.is_empty(),
        "{} calls of the game failed, the first: {}",
        failed.len(),
        failed[0]
    );
}

/// However a source changes under the copy, the save is refused as changed by its port.
#[test]
fn a_source_written_deleted_or_held_under_the_copy_is_one_refusal() {
    type Change = fn(&Path) -> Option<fs::File>;
    let changes: &[(&str, Change)] = &[
        ("written", |title| {
            fs::write(slot_of(title).join("0"), b"new").unwrap();
            None
        }),
        ("deleted", |title| {
            fs::remove_file(slot_of(title).join("1")).unwrap();
            None
        }),
        ("storage deleted", |title| {
            fs::remove_dir_all(title.join("storage")).unwrap();
            None
        }),
        #[cfg(windows)]
        ("held", |title| {
            use std::os::windows::fs::OpenOptionsExt as _;
            let mut options = fs::OpenOptions::new();
            let held = options.write(true).share_mode(0);
            Some(held.open(slot_of(title).join("1")).unwrap())
        }),
    ];
    for &(name, change) in changes {
        let drive = Drive::new(true);
        let title = port(&drive, "Alpha", 1_700_000_500, false)
            .join("data")
            .join(TITLE_HEX);
        let mut settings = drive.settings();
        let list = look(&drive.homes, &settings);
        let data = drive.data();
        let first = slot_of(&title).join("0");
        let mut change = Some(change);
        let mut held = Vec::new();
        let hook = move |step, path: &Path| {
            if step == Step::Read
                && path == first
                && let Some(change) = change.take()
            {
                held.extend(change(&title));
            }
            Ok(())
        };
        let cancel = Cancel::default();
        let outcome = during(hook, || {
            bring_over(&data, &mut settings, &list, &cancel, &mut |_| {})
        });
        assert!(
            matches!(outcome.saves[0].result, Err(Failure::SourceChanged)),
            "{name}: {:?}",
            outcome.saves[0].result
        );
    }
}

// ---- M-6: the mods ----

#[test]
fn m6_mods_states_one_warning_and_cancel() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Port", 1_700_000_000, false);
    let mods_dir = folder.join("mods");
    for (name, bytes) in [
        ("on.asi", b"1".as_slice()),
        ("off.asi.off", b"2"),
        ("dis.asi.disabled", b"3"),
        ("comp.asi", b"4"),
        ("held.asi", b"5"),
        ("readme.txt", b"text"),
        ("xinput1_4.dll", b"v"),
        ("vise_core.dll", b"v"),
        ("winmm.dll", b"v"),
    ] {
        write(&mods_dir.join(name), bytes);
    }
    write(&mods_dir.join("comp.ini"), b"ini");
    write(&mods_dir.join("comp").join("data.bin"), b"bin");
    write(&mods_dir.join("disabled").join("in.asi"), b"6");
    // SixStar holds one of them already with the same bytes.
    write(&drive.base().join("pre/held.asi/held.asi"), b"5");
    {
        let data = drive.data();
        let selection = mods::inspect(&drive.base().join("pre/held.asi")).unwrap();
        selection.import(&data, &Cancel::default()).unwrap();
    }
    let list = look(&drive.homes, &drive.settings());
    let names: Vec<&str> = list.mods.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "comp.asi", "dis.asi", "held.asi", "in.asi", "off.asi", "on.asi"
        ]
    );
    assert!(!mod_row(&list, "on.asi").off);
    assert!(mod_row(&list, "off.asi").off);
    assert!(mod_row(&list, "dis.asi").off);
    assert!(mod_row(&list, "in.asi").off);
    assert!(!mod_row(&list, "comp.asi").off);
    assert_eq!(mod_row(&list, "held.asi").gray, Some(Gray::Held));
    assert!(!mod_row(&list, "held.asi").checked);
    assert_eq!(mod_row(&list, "comp.asi").bytes, 1 + 3 + 3);
    assert_eq!(list.left_out, 1, "the text file alone is counted");
    assert!(list.warning());
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert_eq!(outcome.mods.len(), 5);
    assert!(outcome.mods.iter().all(|item| item.result.is_ok()));
    let data = drive.data();
    let store = mods::Store::read(data.path()).unwrap();
    let installed = |name: &str| {
        store
            .installed()
            .iter()
            .find(|item| item.name() == name)
            .unwrap_or_else(|| panic!("no installed mod {name}"))
    };
    assert!(installed("on.asi").enabled());
    assert!(installed("comp.asi").enabled());
    assert!(!installed("off.asi").enabled());
    assert!(!installed("dis.asi").enabled());
    assert!(!installed("in.asi").enabled());
    assert_eq!(
        store
            .installed()
            .iter()
            .filter(|item| item.name() == "held.asi")
            .count(),
        1
    );
    let package = installed("comp.asi").folder(&data);
    assert!(package.join("comp.asi").is_file());
    assert!(package.join("comp.ini").is_file());
    assert!(package.join("comp").join("data.bin").is_file());

    // CANCEL brings nothing: with no row checked, BRING OVER changes nothing.
    let drive = Drive::new(true);
    port(&drive, "Port", 1_700_000_000, false);
    write(
        &drive.homes.home.join("Downloads/Port/mods/one.asi"),
        b"one",
    );
    let mut list = look(&drive.homes, &drive.settings());
    for row in &mut list.mods {
        row.checked = false;
    }
    assert!(!list.warning());
    for row in &mut list.saves {
        row.checked = false;
    }
    if let Some(row) = &mut list.settings {
        row.checked = false;
    }
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert!(!outcome.brought());
    assert!(outcome.mods.is_empty());
    let data = drive.data();
    assert_eq!(mods::Store::read(data.path()).unwrap().installed(), []);

    // all-off.txt means that all were off.
    let drive = Drive::new(true);
    let folder = port(&drive, "Tequila", 1_700_000_000, false);
    write(&folder.join("mods").join("all-off.txt"), b"");
    write(&folder.join("mods").join("a.asi"), b"a");
    write(&folder.join("mods").join("b.dll"), b"b");
    let list = look(&drive.homes, &drive.settings());
    assert!(mod_row(&list, "a.asi").off);
    assert!(mod_row(&list, "b.dll").off);
}

#[cfg(windows)]
#[test]
fn m6_windows_local_mods_json_and_larp_mods() {
    // Gimzzy's local-mods.json says which are on; one that cannot be read leaves all off.
    let drive = Drive::new(true);
    slot_entries(&drive.homes.config.join("GimzzyLarp/data").join(TITLE_HEX));
    let local = drive.homes.config.join("GimzzyLarp/mods/local");
    write(&local.join("a.asi"), b"a");
    write(&local.join("b.asi"), b"b");
    let mut approved = serde_json::Map::new();
    approved.insert(text(&local.join("a.asi")), json!("x"));
    json_file(
        &drive.homes.config.join("GimzzyLarp/local-mods.json"),
        json!({"enabled": true, "approved": approved}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert!(!mod_row(&list, "a.asi").off);
    assert!(mod_row(&list, "b.asi").off);
    let mut settings = drive.settings();
    let _outcome = bring(&drive, &mut settings, &list);
    let data = drive.data();
    let store = mods::Store::read(data.path()).unwrap();
    assert!(
        store
            .installed()
            .iter()
            .any(|item| item.name() == "a.asi" && item.enabled())
    );
    assert!(
        store
            .installed()
            .iter()
            .any(|item| item.name() == "b.asi" && !item.enabled())
    );
    drop(store);
    drop(data);
    write(
        &drive.homes.config.join("GimzzyLarp/local-mods.json"),
        b"{bad",
    );
    let list = look(&drive.homes, &drive.settings());
    assert!(mod_row(&list, "a.asi").off);
    assert!(mod_row(&list, "b.asi").off);

    // %LOCALAPPDATA%\larp\mods gives no mod row.
    let drive = Drive::new(true);
    slot_entries(&drive.homes.local.join("larp/data").join(TITLE_HEX));
    write(&drive.homes.local.join("larp/mods/never.asi"), b"n");
    let list = look(&drive.homes, &drive.settings());
    assert!(list.mods.is_empty(), "{:?}", list.mods);
}

// ---- M-7: larp's settings and bindings ----

#[test]
fn m7_settings_values_and_bindings() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let title = folder.join("data").join(TITLE_HEX);
    write(
        &title.join("settings.ini"),
        b"[picture]\nupscaler = dlss\nupscaler_mode = performance\nupscaler_stabilise = bogus\nnot_a_key = 5\n",
    );
    write(
        &title.join("menu_style.ini"),
        b"panel_scale = 120\nadvisor = 1\n",
    );
    write(
        &title.join("controls.ini"),
        b"enabled = 1\nsensitivity = 9.00\n",
    );
    write(&title.join("bindings.ini"), b"their bindings");
    let list = look(&drive.homes, &drive.settings());
    let row = list.settings.as_ref().expect("larp's settings");
    assert_eq!(row.place, Some(0));
    assert!(row.checked);
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    let made = outcome.settings.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(made.changed, 2, "{:?}", settings.profile_switches);
    assert_eq!(made.refused, 2);
    assert!(made.bindings);
    assert_eq!(
        settings
            .profile_switches
            .get("LARP_UPSCALER")
            .map(String::as_str),
        Some("dlss")
    );
    assert_eq!(
        settings
            .profile_switches
            .get("panel_scale")
            .map(String::as_str),
        Some("120")
    );
    assert_eq!(settings.profile_switches.len(), 2);
    {
        let saves = drive.saves();
        assert_eq!(
            fs::read(saves.title().join("bindings.ini")).unwrap(),
            b"their bindings"
        );
    }

    // The person had changed a setting before: the row is not checked, and unchecked brings none.
    let drive2 = Drive::new(true);
    let folder = port(&drive2, "Larp", 1_700_000_000, true);
    let title = folder.join("data").join(TITLE_HEX);
    write(&title.join("settings.ini"), b"[picture]\nupscaler = dlss\n");
    let mut touched = drive2.settings();
    touched
        .profile_switches
        .insert("panel_scale".to_owned(), "120".to_owned());
    drive2.save_settings(&touched);
    let list = look(&drive2.homes, &drive2.settings());
    assert!(!list.settings.as_ref().unwrap().checked);
    let mut settings = drive2.settings();
    let mut unchecked = list;
    for row in &mut unchecked.saves {
        row.checked = false;
    }
    let outcome = bring(&drive2, &mut settings, &unchecked);
    assert!(outcome.settings.is_none());
    assert_eq!(settings.profile_switches.len(), 1);

    // bindings.ini is never written over.
    let drive3 = Drive::new(true);
    let folder = port(&drive3, "Larp", 1_700_000_000, true);
    let title = folder.join("data").join(TITLE_HEX);
    write(&title.join("settings.ini"), b"[picture]\nupscaler = dlss\n");
    write(&title.join("bindings.ini"), b"their bindings");
    let play = drive3.play();
    write(&play.join("bindings.ini"), b"mine");
    slot_entries(&play);
    let list = look(&drive3.homes, &drive3.settings());
    let mut settings = drive3.settings();
    let outcome = bring(&drive3, &mut settings, &list);
    let made = outcome.settings.as_ref().unwrap().as_ref().unwrap();
    assert!(!made.bindings);
    assert_eq!(fs::read(play.join("bindings.ini")).unwrap(), b"mine");
}

// ---- M-9: Choose a folder ----

#[test]
fn m9_choose_a_folder_with_ports_unpacked_anywhere() {
    let drive = Drive::new(false);
    for (case, layout) in [
        ("data", "data"),
        ("userdata", "userdata/data"),
        ("below", "Inner/data"),
    ] {
        let base = drive.base().join("Elsewhere").join(case);
        let holder = if layout.starts_with("Inner") {
            base.join("Inner")
        } else {
            base.clone()
        };
        write(&holder.join("bin").join("larp.exe"), b"MZ");
        slot_entries(&base.join(layout).join(TITLE_HEX));
        let list = look_with(&drive.homes, &drive.settings(), std::slice::from_ref(&base));
        assert_eq!(list.places.len(), 1, "{case}");
        assert_eq!(list.places[0].name, "larp", "{case}");
        assert!(
            list.places[0].port.as_deref()
                == Some(plain(fs::canonicalize(&holder).unwrap()).as_path()),
            "{case}"
        );
        assert_eq!(list.saves.len(), 1, "{case}");
        assert_eq!(list.saves[0].gray, None, "{case}");
        assert!(list.places[0].data.ends_with(layout), "{case}");
    }
    // A folder with no port in it finds nothing.
    let empty = drive.base().join("Nothing");
    dir(&empty);
    assert!(look_with(&drive.homes, &drive.settings(), &[empty]).is_empty());
}

// ---- The fixes of the readers' and driver's findings ----

#[test]
fn the_look_ends_at_its_deadline_with_what_it_has() {
    let drive = Drive::new(true);
    port(&drive, "Larp", 1_700_000_000, true);
    let settings = drive.settings();
    let late = look_until(&drive.homes, &settings, &[], Instant::now());
    assert!(late.is_empty(), "a passed deadline finds nothing: {late:?}");
    let fresh = look_until(
        &drive.homes,
        &settings,
        &[],
        Instant::now() + Duration::from_secs(3),
    );
    assert_eq!(fresh.places.len(), 1);
    assert_eq!(fresh.saves.len(), 1);
}

/// The files are sparse: hashing them takes seconds, while opening them without reading does not.
#[cfg(unix)]
#[test]
fn the_look_reads_no_mod_content_unless_sixstar_may_hold_it() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let mods = folder.join("mods");
    dir(&mods);
    for index in 0..80_u32 {
        let file = fs::File::create(mods.join(format!("mod{index:02}.asi"))).unwrap();
        file.set_len(120 << 20).unwrap();
    }
    let started = Instant::now();
    let list = look(&drive.homes, &drive.settings());
    let elapsed = started.elapsed();
    assert_eq!(list.mods.len(), 80);
    assert!(
        elapsed < Duration::from_secs(2),
        "the look took {elapsed:?} to open 80 mods"
    );
}

#[test]
fn the_look_reads_the_person_s_folders_it_is_given() {
    let mut drive = Drive::new(false);
    let elsewhere = drive.base().join("Elsewhere");
    drive.homes.dirs = [
        elsewhere.join("One"),
        elsewhere.join("Two"),
        elsewhere.join("Three"),
    ];
    for (parent, name) in [
        (&drive.homes.dirs[0], "DownPort"),
        (&drive.homes.dirs[1], "DeskPort"),
        (&drive.homes.dirs[2], "DocPort"),
    ] {
        slot_entries(&parent.join(name).join("data").join(TITLE_HEX));
    }
    slot_entries(
        &drive
            .homes
            .home
            .join("Downloads/Ignored/data")
            .join(TITLE_HEX),
    );
    let list = look(&drive.homes, &drive.settings());
    let names: Vec<&str> = list
        .places
        .iter()
        .map(|place| place.name.as_str())
        .collect();
    assert_eq!(names, ["DownPort", "DeskPort", "DocPort"]);
    assert_eq!(list.saves.len(), 3);
}

#[cfg(target_os = "linux")]
#[test]
fn user_dirs_reads_the_user_dirs_file() {
    let drive = Drive::new(false);
    let home = drive.homes.home.clone();
    let config = &drive.homes.config;
    let plain = super::places::user_dirs(&home, config);
    assert_eq!(
        plain,
        [
            home.join("Downloads"),
            home.join("Desktop"),
            home.join("Documents")
        ]
    );
    write(
        &config.join("user-dirs.dirs"),
        b"# a comment\nXDG_DOWNLOAD_DIR=\"$HOME/Telechargements\"\n\
          XDG_DESKTOP_DIR=\"/mnt/desk\"\nXDG_DOCUMENTS_DIR=\"$HOME\"\n",
    );
    assert_eq!(
        super::places::user_dirs(&home, config),
        [
            home.join("Telechargements"),
            PathBuf::from("/mnt/desk"),
            home.clone()
        ]
    );
}

#[test]
fn a_settings_file_with_a_utf8_bom_is_read_and_utf16_stays_unread() {
    let drive = Drive::new(false);
    let port = drive.base().join("VodkaBom");
    slot_entries(&port.join("data").join(TITLE_HEX));
    let config = drive
        .homes
        .config
        .join("app.skuza.vodka/launcher-config.json");
    let body = json!({"paths": {"dataDir": text(&port.join("data"))}}).to_string();
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(body.as_bytes());
    for path in [
        &config,
        &drive.homes.config.join("vodka/launcher-config.json"),
    ] {
        write(path, &bytes);
    }
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "Vodka Continued");
    assert_eq!(list.saves.len(), 1);

    let drive = Drive::new(false);
    let port = drive.base().join("VodkaWide");
    slot_entries(&port.join("data").join(TITLE_HEX));
    let config = drive
        .homes
        .config
        .join("app.skuza.vodka/launcher-config.json");
    let body = json!({"paths": {"dataDir": text(&port.join("data"))}}).to_string();
    let mut bytes = vec![0xFF, 0xFE];
    for unit in body.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    for path in [
        &config,
        &drive.homes.config.join("vodka/launcher-config.json"),
    ] {
        write(path, &bytes);
    }
    let list = look(&drive.homes, &drive.settings());
    assert!(list.places.is_empty(), "{:?}", list.places);
    assert!(list.saves.is_empty());
}

#[test]
fn a_look_cut_inside_one_port_keeps_the_place_found_before_it() {
    let drive = Drive::new(false);
    let fast = port(&drive, "Fast", 1_700_000_000, true);
    write(&fast.join("mods").join("FastMod.asi"), b"fast");
    let slow = drive.homes.dirs[1].join("Slow");
    write(&slow.join("bin").join("larp.exe"), b"MZ");
    slot_entries(&slow.join("data").join(TITLE_HEX));
    let data = plain(fs::canonicalize(slow.join("data")).unwrap());
    PAUSE.with_borrow_mut(|slot| *slot = Some((data, Duration::from_millis(150))));
    let list = look_until(
        &drive.homes,
        &drive.settings(),
        &[],
        Instant::now() + Duration::from_millis(100),
    );
    PAUSE.with_borrow_mut(|slot| *slot = None);
    assert!(list.cut, "the look did not say it was cut");
    assert_eq!(
        list.places.len(),
        1,
        "{:?}",
        list.places.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
    assert_eq!(list.places[0].port.as_deref(), Some(fast.as_path()));
    assert_eq!(list.saves.len(), 1);
    assert_eq!(list.saves[0].name, "larp");
    assert!(
        list.mods
            .iter()
            .any(|row| row.name == "FastMod.asi" && row.source == "larp"),
        "{:?}",
        list.mods.iter().map(|r| &r.name).collect::<Vec<_>>()
    );
}

#[test]
fn a_copy_with_little_free_space_refuses_before_writing() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    write(&folder.join("mods").join("extra.asi"), b"extra");
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    {
        let _free = FreeSpace::set(0);
        let outcome = bring(&drive, &mut settings, &list);
        assert!(
            matches!(&outcome.refused, Some(Failure::NoSpace { .. })),
            "{:?}",
            outcome.refused
        );
        assert!(outcome.saves.is_empty() && outcome.mods.is_empty());
        assert!(outcome.settings.is_none());
        assert!(!settings.move_in_done);
        assert!(!drive.folders.data.join("move-in").exists());
        assert!(!drive.play().exists(), "a save was written");
    }
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert!(outcome.brought());
    assert!(settings.move_in_done);
}

#[test]
fn one_progress_rises_once_over_the_whole_run() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    write(&folder.join("mods").join("extra.asi"), b"abc");
    let list = look(&drive.homes, &drive.settings());
    let seen = RefCell::new(Vec::new());
    let data = drive.data();
    let mut settings = drive.settings();
    let outcome = bring_over(&data, &mut settings, &list, &Cancel::default(), &mut |p| {
        seen.borrow_mut().push((p.step, p.done, p.total));
    });
    assert!(outcome.brought());
    let seen = seen.into_inner();
    assert_ne!(seen, []);
    // 416 + 296 + 62 bytes of the save, 7 of its storage, copied and checked, and 3 of the mod.
    let total = 2 * (416 + 296 + 62 + 7) + 3;
    assert_eq!(seen[0].2, total as u64);
    assert!(seen.iter().all(|&(_, _, all)| all == total as u64));
    assert_eq!(seen[0].1, 0);
    for pair in seen.windows(2) {
        assert!(pair[1].1 >= pair[0].1, "the progress fell back: {seen:?}");
    }
    assert_eq!(seen.last().unwrap().1, total as u64);
}

#[test]
fn nothing_brought_leaves_the_offer_unanswered() {
    let drive = Drive::new(true);
    let folder = drive.homes.home.join("Downloads/Other");
    write(&folder.join("bin/larp.exe"), b"MZ");
    slot_entries(&folder.join("data/12345678"));
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(row_of(&list, "larp").gray, Some(Gray::OtherTitle));
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert!(!outcome.brought());
    assert!(!outcome.came_over());
    assert!(
        !settings.move_in_done,
        "the offer was answered with nothing"
    );

    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    write(
        &folder.join("data").join(TITLE_HEX).join("settings.ini"),
        b"[picture]\nupscaler = bogus\n",
    );
    let mut list = look(&drive.homes, &drive.settings());
    for row in &mut list.saves {
        row.checked = false;
    }
    assert!(list.settings.as_ref().is_some_and(|row| row.checked));
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    let made = outcome.settings.as_ref().unwrap().as_ref().unwrap();
    assert_eq!((made.changed, made.bindings), (0, false));
    assert!(
        !outcome.brought(),
        "settings that changed nothing came over"
    );
    assert!(!settings.move_in_done);
}

#[test]
fn a_named_set_replaces_a_player_profile_only_without_a_story_slot() {
    let drive = Drive::new(true);
    let source = drive.base().join("incoming");
    let title = source.join(TITLE_HEX);
    slot_entries(&title);
    let play = drive.play();
    write(
        &play
            .join("saves/0009000000000001")
            .join(SCID)
            .join("Player~333dc56ddffd8ea0")
            .join("v1/0"),
        b"p",
    );
    let saves = drive.saves();
    assert!(!saves.has_story_slot().unwrap());
    let named = saves.import(&title, Some("Incoming")).unwrap();
    let build = Build::official(Build::UNKNOWN);
    let moved = saves
        .move_named_without_story_slot(&named, Destination::Shared, &build)
        .unwrap();
    assert!(moved, "a player profile is no story slot");
    assert!(saves.has_story_slot().unwrap());

    let before = tree(&saves.title().join("saves"));
    let second = saves.import(&title, Some("Second")).unwrap();
    let moved = saves
        .move_named_without_story_slot(&second, Destination::Shared, &build)
        .unwrap();
    assert!(!moved, "a story slot in play was replaced");
    assert_eq!(tree(&saves.title().join("saves")), before);
}

#[test]
fn mod_choices_and_caps() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let mods = folder.join("mods");
    write(&mods.join("both.asi"), b"on");
    write(&mods.join("both.asi.off"), b"off");
    for index in 0..105_u32 {
        write(&mods.join(format!("m{index:03}.asi")), b"x");
    }
    let list = look(&drive.homes, &drive.settings());
    let both = mod_row(&list, "both.asi");
    assert_eq!(both.file, "both.asi");
    assert!(!both.off, "the variant that is on counts");
    assert_eq!(list.mods.len(), 100);
    assert_eq!(list.left_out, 7);

    // Without modsDir, the mods beside larpExe are the ones Vodka names.
    let drive = Drive::new(false);
    let title = vodka_data(&drive.homes).join(TITLE_HEX);
    slot_entries(&title);
    let program = drive.base().join("Games/VodkaProgram");
    write(&program.join("vodka-continued.exe"), b"MZ");
    write(&program.join("mods/beside.asi"), b"beside");
    json_file(
        &vodka_config(&drive.homes),
        json!({"paths": {
            "dataDir": text(&vodka_data(&drive.homes)),
            "larpExe": text(&program.join("vodka-continued.exe")),
        }}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(mod_row(&list, "beside.asi").source, "Vodka Continued");
}

#[cfg(windows)]
#[test]
fn larp_machine_mods_are_never_offered() {
    let drive = Drive::new(false);
    let local_larp = drive.homes.local.join("larp");
    write(&local_larp.join("bin/larp.exe"), b"MZ");
    let title = local_larp.join("userdata/data").join(TITLE_HEX);
    slot_entries(&title);
    write(&local_larp.join("mods/leak.asi"), b"leak");
    write(&local_larp.join("bin/mods/kept.asi"), b"kept");
    let picked = look_with(
        &drive.homes,
        &drive.settings(),
        std::slice::from_ref(&local_larp),
    );
    assert!(picked.mods.iter().all(|row| row.name != "leak.asi"));
    assert!(picked.mods.iter().any(|row| row.name == "kept.asi"));
    json_file(
        &drive.homes.local.join("LarpCity Launcher/config.json"),
        json!({"larp_root": text(&local_larp)}),
    );
    let rooted = look(&drive.homes, &drive.settings());
    assert!(rooted.mods.iter().all(|row| row.name != "leak.asi"));
    assert!(rooted.mods.iter().any(|row| row.name == "kept.asi"));
}

#[test]
fn a_named_game_is_offered_only_with_one_match() {
    let drive = Drive::new(false);
    let title = vodka_data(&drive.homes).join(TITLE_HEX);
    slot_entries(&title);
    let two = drive.base().join("Games/Two");
    write(
        &two.join(CONFIG_FILE),
        format!(
            "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList>\
             <Executable Name=\"game.exe\"/><Executable Name=\"other.exe\"/>\
             </ExecutableList></Game>"
        )
        .as_bytes(),
    );
    write(&two.join("game.exe"), b"MZ");
    write(&two.join("other.exe"), b"MZ");
    let config = vodka_config(&drive.homes);
    json_file(
        &config,
        json!({"paths": {
            "dataDir": text(&vodka_data(&drive.homes)),
            "gameDir": text(&two),
        }}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert!(list.game.is_none(), "two exes named a game anyway");

    let one = game_dir(&drive.base(), "One");
    json_file(
        &config,
        json!({"paths": {
            "dataDir": text(&vodka_data(&drive.homes)),
            "gameDir": text(&one),
        }}),
    );
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(list.game.as_ref().map(|game| &game.folder), Some(&one));
}

#[cfg(unix)]
#[test]
fn an_unreadable_mod_and_save_are_gray() {
    use std::os::unix::fs::PermissionsExt as _;
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    write(&folder.join("mods/good.asi"), b"good");
    let bad_mod = folder.join("mods/bad.asi");
    write(&bad_mod, b"bad");
    fs::set_permissions(&bad_mod, fs::Permissions::from_mode(0o000)).unwrap();
    let slot = folder
        .join("data")
        .join(TITLE_HEX)
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1/0");
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o000)).unwrap();
    let list = look(&drive.homes, &drive.settings());
    assert_eq!(mod_row(&list, "bad.asi").gray, Some(Gray::Unreadable));
    assert_eq!(mod_row(&list, "good.asi").gray, None);
    assert_eq!(row_of(&list, "larp").gray, Some(Gray::Unreadable));
}

#[test]
fn a_copy_does_not_flood_progress() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    for index in 0..4_u32 {
        write(
            &folder.join("mods").join(format!("big{index}.asi")),
            &vec![0_u8; 8 << 20],
        );
    }
    let list = look(&drive.homes, &drive.settings());
    let seen = RefCell::new(Vec::new());
    let data = drive.data();
    let mut settings = drive.settings();
    let outcome = bring_over(&data, &mut settings, &list, &Cancel::default(), &mut |p| {
        seen.borrow_mut().push(p);
    });
    assert!(outcome.brought());
    let seen = seen.into_inner();
    assert!(
        seen.len() <= 24,
        "{} progress updates for 32 MiB",
        seen.len()
    );
    assert_eq!(seen.last().unwrap().done, seen.last().unwrap().total);
}

#[test]
fn a_game_any_settings_file_names_is_offered_with_the_newest_source_or_the_first_in_the_table() {
    // A settings file names a game, and its program has no place with saves: the game stands
    // alone, and a card stands for it.
    let drive = Drive::new(false);
    let first = game_dir(&drive.base(), "One");
    let second = game_dir(&drive.base(), "Two");
    json_file(
        &vodka_config(&drive.homes),
        json!({"paths": {"gameDir": text(&first)}}),
    );
    let list = look(&drive.homes, &drive.settings());
    let game_row = list.game.as_ref().expect("the game Vodka names");
    assert_eq!(game_row.folder, first);
    assert_eq!(game_row.source, "Vodka Continued");
    assert!(!list.is_empty());
    assert!(!list.holding().is_empty(), "no card would stand");
    assert!(list.can_bring_over(&drive.settings()));

    // Two files name different games: the source with the newest save counts.
    slot_entries(&victory_data(&drive.homes).join(TITLE_HEX));
    json_file(
        &victory_config(&drive.homes),
        json!({"game_dir": text(&second)}),
    );
    let list = look(&drive.homes, &drive.settings());
    let game_row = list.game.as_ref().expect("the game the newest save names");
    assert_eq!(game_row.folder, second);
    assert_eq!(game_row.source, "VIctory");

    // With no save either way, the first in the table counts.
    let drive = Drive::new(false);
    let first = game_dir(&drive.base(), "One");
    let second = game_dir(&drive.base(), "Two");
    json_file(
        &vodka_config(&drive.homes),
        json!({"paths": {"gameDir": text(&first)}}),
    );
    json_file(
        &victory_config(&drive.homes),
        json!({"game_dir": text(&second)}),
    );
    let list = look(&drive.homes, &drive.settings());
    let game_row = list.game.as_ref().expect("the first game in the table");
    assert_eq!(game_row.folder, first);
    assert_eq!(game_row.source, "Vodka Continued");
}

#[test]
fn bindings_into_a_game_that_never_started_find_their_folder_made() {
    let drive = Drive::new(true);
    let folder = port(&drive, "Larp", 1_700_000_000, true);
    let title = folder.join("data").join(TITLE_HEX);
    write(&title.join("settings.ini"), b"[picture]\nupscaler = dlss\n");
    write(&title.join("bindings.ini"), b"their bindings");
    let mut list = look(&drive.homes, &drive.settings());
    for row in &mut list.saves {
        row.checked = false;
    }
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    let made = outcome
        .settings
        .as_ref()
        .expect("the settings row")
        .as_ref()
        .expect("bindings were written");
    assert!(made.bindings);
    assert_eq!(made.changed, 1);
    let play = drive.play();
    assert_eq!(
        fs::read(play.join("bindings.ini")).unwrap(),
        b"their bindings"
    );
    assert_eq!(
        settings
            .profile_switches
            .get("LARP_UPSCALER")
            .map(String::as_str),
        Some("dlss")
    );
}
