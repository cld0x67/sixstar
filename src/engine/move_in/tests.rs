//! The look, the list and BRING OVER, on homes the tests make in a temporary folder.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

use super::clean::clean_watched;
use super::copy::{Checkpoint, hook};
use super::*;
use crate::engine::fetch::Cancel;
use crate::engine::find::CONFIG_FILE;
use crate::engine::mods;
use crate::engine::saves::Saves;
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
            config: root.join("xdg_config"),
            data: root.join("xdg_data"),
            cache: root.join("xdg_cache"),
        }
    }
    #[cfg(windows)]
    {
        Homes {
            home: root.join("home"),
            config: root.join("roaming"),
            local: root.join("local"),
        }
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

/// The folders and files below `root` with their bytes; of a file that SixStar holds locked, which
/// Windows lets nobody read, only that it is locked.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    const LOCK_VIOLATION: i32 = 33;
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let bytes = if path.is_dir() {
                todo.push(path.clone());
                None
            } else {
                Some(match fs::read(&path) {
                    Err(error) if cfg!(windows) && error.raw_os_error() == Some(LOCK_VIOLATION) => {
                        b"locked".to_vec()
                    }
                    read => read.unwrap(),
                })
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

/// A valid save as a port's title folder keeps it: `saves` with one whole story slot and `storage`.
fn slot_entries(title: &Path) {
    let v1 = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1");
    write(&v1.join("0"), &slot_data());
    write(&v1.join("1"), &slot_header());
    write(&v1.join("manifest"), &slot_manifest());
    write(&title.join("storage/extra"), b"storage");
    dir(&title.join("storage/empty"));
}

fn game_dir(root: &Path, name: &str) -> PathBuf {
    let game = root.join("Games").join(name);
    write(
        &game.join(CONFIG_FILE),
        format!(
            "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList><Executable Name=\"game.exe\"/></ExecutableList></Game>"
        )
        .as_bytes(),
    );
    write(&game.join("game.exe"), b"MZ");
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
    assert_eq!(mod_row(&list, "beside.asi").source, "Vodka Continued");
    assert_eq!(mod_row(&list, "listed.dll").source, "Vodka Continued");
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
    for data in ["app.skuza.vodka/data", "VodkaContinued/Native/data"] {
        slot_entries(&drive.homes.config.join(data).join(TITLE_HEX));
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
    assert!(
        list.places
            .iter()
            .all(|place| place.name == "Vodka Continued")
    );
    assert_eq!(list.saves.len(), 2);
    assert_eq!(mod_row(&list, "native.asi").source, "Vodka Continued");
    assert_eq!(mod_row(&list, "beside.asi").source, "Vodka Continued");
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
    assert!(list.places.iter().all(|place| place.name == "VIctory"));
    assert_eq!(mod_row(&list, "one.asi").source, "VIctory");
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
    assert!(list.places.iter().all(|place| place.name == "Suspect"));
    assert_eq!(mod_row(&list, "suspect.asi").source, "Suspect");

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
    assert_eq!(list.places.len(), 1);
    assert_eq!(list.places[0].name, "larp");
    assert_eq!(list.saves.len(), 1);
    let game_row = list.game.as_ref().expect("the game Americas names");
    assert_eq!(game_row.folder, game);
    assert_eq!(game_row.exe, game.join("game.exe"));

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

// ---- The clean-up: M-C1 to M-C3 and the four wrong forms ----

#[cfg(target_os = "linux")]
fn larp_paths(homes: &Homes) -> (PathBuf, PathBuf, PathBuf) {
    (
        homes.data.join("larp"),
        homes.data.join("larp/data"),
        homes.cache.join("larp"),
    )
}

#[cfg(windows)]
fn larp_paths(homes: &Homes) -> (PathBuf, PathBuf, PathBuf) {
    (
        homes.local.join("larp"),
        homes.local.join("larp/data"),
        homes.local.join("larp/cache"),
    )
}

#[cfg(target_os = "linux")]
fn larp_mods(homes: &Homes) -> Vec<PathBuf> {
    vec![
        homes
            .data
            .join("larp/pfx/drive_c/users/u/AppData/Local/larp/mods"),
    ]
}

#[cfg(windows)]
fn larp_mods(_homes: &Homes) -> Vec<PathBuf> {
    Vec::new()
}

/// A larp port in the fixed own folder, brought over into SixStar with its save (and its mod on
/// Linux), its cache and a file of the rest.
fn brought_larp() -> (Drive, Settings, DataFolder) {
    let drive = Drive::new(true);
    let (own, data_dir, cache) = larp_paths(&drive.homes);
    let title = data_dir.join(TITLE_HEX);
    slot_entries(&title);
    write(&own.join("note.txt"), b"rest");
    write(&cache.join("blob"), b"cache");
    for mods in larp_mods(&drive.homes) {
        write(&mods.join("mod.asi"), b"mod");
    }
    let list = look(&drive.homes, &drive.settings());
    let mut settings = drive.settings();
    let outcome = bring(&drive, &mut settings, &list);
    assert!(outcome.brought(), "the fixture came over");
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    (drive, settings, data)
}

fn part_of(leftover: &Leftover, kind: PartKind) -> &Part {
    leftover
        .parts
        .iter()
        .find(|part| part.kind == kind)
        .unwrap_or_else(|| panic!("no part {kind:?}"))
}

fn joaat(seed: u32, data: &[u8]) -> u32 {
    let mut hash = seed;
    for &byte in data {
        let signed = i32::from(byte as i8);
        hash = hash.wrapping_add(signed.cast_unsigned());
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

/// A second valid story slot `slot` under the title's saves, as larp names it.
fn valid_slot(title: &Path, slot: &str) {
    let mut name = 0xcbf2_9ce4_8422_2325_u64;
    for byte in slot.bytes() {
        name ^= u64::from(byte);
        name = name.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let folder = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(format!("{slot}~{name:016x}"))
        .join("v1");
    let mut data = slot_data();
    data[0x128..0x130].copy_from_slice(slot.as_bytes());
    data[0x160..0x164].fill(0);
    let checksum = joaat(0x4BF6_72ED, &data[..0x170]);
    data[0x160..0x164].copy_from_slice(&checksum.to_le_bytes());
    let hash = joaat(0, &data);
    let mut header = slot_header();
    header[8..12].copy_from_slice(&hash.to_le_bytes());
    header[0x0c..0x10].fill(0);
    let mut chain = 0_u32;
    for (start, end) in [
        (0x10, 0x18),
        (0x24, 0x124),
        (0x18, 0x1c),
        (0x1c, 0x20),
        (0x20, 0x24),
        (0x08, 0x0c),
    ] {
        chain = joaat(chain, &header[start..end]);
    }
    header[0x0c..0x10].copy_from_slice(&chain.to_le_bytes());
    let mut manifest = Vec::new();
    for part in [slot, slot, "Save Game Data", "Save Game Header"] {
        manifest.extend_from_slice(&(part.len() as u32).to_le_bytes());
        manifest.extend_from_slice(part.as_bytes());
    }
    write(&folder.join("0"), &data);
    write(&folder.join("1"), &header);
    write(&folder.join("manifest"), &manifest);
}

fn end_of(report: &[Done], kind: PartKind) -> End {
    report
        .iter()
        .find(|done| done.kind == kind)
        .unwrap_or_else(|| panic!("no end {kind:?}"))
        .end
}

#[cfg(target_os = "linux")]
fn restore_trash(homes: &Homes) -> usize {
    use std::os::unix::ffi::OsStringExt as _;
    let trash = homes.data.join("Trash");
    let mut infos: Vec<PathBuf> = fs::read_dir(trash.join("info"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    infos.sort();
    let mut entries = Vec::new();
    for info in infos {
        let name = info.file_stem().unwrap().to_str().unwrap().to_owned();
        let text = fs::read_to_string(&info).unwrap();
        let encoded = text
            .lines()
            .find_map(|line| line.strip_prefix("Path="))
            .unwrap();
        let mut bytes = Vec::new();
        let mut chars = encoded.bytes();
        while let Some(byte) = chars.next() {
            if byte == b'%' {
                let hex = |c: u8| (c as char).to_digit(16).unwrap() as u8;
                let hi = hex(chars.next().unwrap());
                let lo = hex(chars.next().unwrap());
                bytes.push(hi * 16 + lo);
            } else {
                bytes.push(byte);
            }
        }
        entries.push((
            PathBuf::from(std::ffi::OsString::from_vec(bytes)),
            trash.join("files").join(name),
            info,
        ));
    }
    entries.sort_by_key(|(to, ..)| to.components().count());
    let count = entries.len();
    for (to, from, info) in entries {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::rename(&from, &to).unwrap();
        fs::remove_file(&info).unwrap();
    }
    count
}

#[test]
fn mc1_own_folders_in_bin_cache_gone_and_each_box_alone() {
    let (drive, settings, data) = brought_larp();
    let (own, data_dir, cache) = larp_paths(&drive.homes);
    let title = data_dir.join(TITLE_HEX);
    let other = port(&drive, "Other", 1_600_000_000, true);
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(plan.len(), 1);
    let larp = &plan[0];
    assert_eq!(larp.name, "larp");
    assert!(larp.port.is_none());
    assert_eq!(larp.parts.len(), 3);
    for part in &larp.parts {
        assert_eq!(part.gray, None, "{:?}", part.kind);
        assert!(part.checked, "{:?}", part.kind);
    }
    assert!(part_of(larp, PartKind::ShaderCache).paths.contains(&cache));
    let saves = part_of(larp, PartKind::SavesAndMods);
    assert!(saves.paths.contains(&title.join("saves")));
    assert!(saves.paths.contains(&title.join("storage")));
    for mods in larp_mods(&drive.homes) {
        assert!(saves.paths.contains(&mods));
    }
    #[cfg(target_os = "linux")]
    let before_own = tree(&own);
    #[cfg(target_os = "linux")]
    let before_title = tree(&title);
    let before_game = tree(&drive.game);
    let before_data = tree(&drive.folders.data);
    let before_other = tree(&other);
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(report.len(), 3);
    assert_eq!(end_of(&report, PartKind::ShaderCache), End::Deleted);
    assert_eq!(end_of(&report, PartKind::Rest), End::Binned);
    assert_eq!(end_of(&report, PartKind::SavesAndMods), End::Binned);
    for (done, part) in report.iter().zip([1, 2, 0]) {
        assert_eq!(done.bytes, larp.parts[part].bytes, "{:?}", done.kind);
    }
    assert!(fs::symlink_metadata(&cache).is_err(), "the cache is gone");
    assert!(
        fs::symlink_metadata(&own).is_err(),
        "the own folder is gone"
    );
    assert!(
        tree(&drive.game) == before_game,
        "the game's folder changed"
    );
    assert!(
        tree(&drive.folders.data) == before_data,
        "SixStar's data changed"
    );
    assert!(tree(&other) == before_other, "another source changed");
    #[cfg(target_os = "linux")]
    {
        assert!(restore_trash(&drive.homes) >= 3);
        assert!(
            tree(&own) == before_own,
            "the own folder did not come back whole"
        );
        assert!(
            tree(&title) == before_title,
            "the title did not come back whole"
        );
    }
    #[cfg(windows)]
    {
        fs::symlink_metadata(&title).unwrap_err();
    }

    // Each box alone: only its part goes.
    for kind in [
        PartKind::ShaderCache,
        PartKind::Rest,
        PartKind::SavesAndMods,
    ] {
        let (drive, settings, data) = brought_larp();
        let (own, data_dir, cache) = larp_paths(&drive.homes);
        let title = data_dir.join(TITLE_HEX);
        let plan = left_over(&drive.homes, &data, &settings);
        let mut chosen = plan.clone();
        for part in &mut chosen[0].parts {
            part.checked = part.kind == kind;
        }
        let report = clean(&drive.homes, &data, &settings, &chosen);
        let want = if kind == PartKind::ShaderCache {
            End::Deleted
        } else {
            End::Binned
        };
        assert_eq!(end_of(&report, kind), want, "{kind:?}");
        assert_eq!(report.len(), 1, "{kind:?}");
        for part in &plan[0].parts {
            if part.kind == kind {
                continue;
            }
            for path in &part.paths {
                assert!(
                    fs::symlink_metadata(path).is_ok(),
                    "{:?} path {} went",
                    part.kind,
                    path.display()
                );
            }
        }
        match kind {
            PartKind::ShaderCache => {
                fs::symlink_metadata(&cache).unwrap_err();
                fs::symlink_metadata(title.join("saves")).unwrap();
                assert_eq!(fs::read(own.join("note.txt")).unwrap(), b"rest");
            }
            PartKind::Rest => {
                fs::symlink_metadata(own.join("note.txt")).unwrap_err();
                fs::symlink_metadata(&cache).unwrap();
                fs::symlink_metadata(title.join("saves")).unwrap();
            }
            PartKind::SavesAndMods => {
                fs::symlink_metadata(title.join("saves")).unwrap_err();
                fs::symlink_metadata(title.join("storage")).unwrap_err();
                fs::symlink_metadata(&cache).unwrap();
                assert_eq!(fs::read(own.join("note.txt")).unwrap(), b"rest");
                for mods in larp_mods(&drive.homes) {
                    fs::symlink_metadata(&mods).unwrap_err();
                }
            }
        }
    }
}

#[test]
fn mc2_unheld_saves_keep_saves_and_mods_and_bring_over_again_takes_them() {
    // A save the port wrote after the import.
    let (drive, settings, data) = brought_larp();
    let data_dir = larp_paths(&drive.homes).1;
    let title = data_dir.join(TITLE_HEX);
    valid_slot(&title, "SARC0004");
    let plan = left_over(&drive.homes, &data, &settings);
    let saves = part_of(&plan[0], PartKind::SavesAndMods);
    assert_eq!(saves.gray, Some(Refusal::SaveNotHeld));
    assert!(!saves.checked);
    let before_saves = tree(&title.join("saves"));
    let before_storage = tree(&title.join("storage"));
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert!(
        report
            .iter()
            .all(|done| done.kind != PartKind::SavesAndMods),
        "a gray part is no chosen part"
    );
    assert_eq!(tree(&title.join("saves")), before_saves);
    assert_eq!(tree(&title.join("storage")), before_storage);
    drop(data);
    // BRING OVER again takes the newer save into a new set.
    let list = look(&drive.homes, &drive.settings());
    let mut again = drive.settings();
    let outcome = bring(&drive, &mut again, &list);
    assert_eq!(outcome.saves[0].set.as_deref(), Some("From larp"));
    assert_eq!(
        outcome.saves[0].result.as_ref().unwrap(),
        &SaveState::OnPage
    );
    drive.save_settings(&again);
    let data = drive.data();
    let settings = drive.settings();
    let plan = left_over(&drive.homes, &data, &settings);
    let saves = part_of(&plan[0], PartKind::SavesAndMods);
    assert_eq!(saves.gray, None);
    assert!(saves.checked);

    // A save in a player's folder that SixStar does not hold.
    let (drive, settings, data) = brought_larp();
    let title = larp_paths(&drive.homes).1.join(TITLE_HEX);
    let player = title.join("profiles/p2");
    let v1 = player
        .join("saves/0009000000000001")
        .join(SCID)
        .join("SARC0005~0123456789abcdef")
        .join("v1");
    write(&v1.join("0"), b"player save");
    write(&player.join("storage/extra"), b"player storage");
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(
        part_of(&plan[0], PartKind::SavesAndMods).gray,
        Some(Refusal::SaveNotHeld)
    );

    // One byte changed in a save.
    let (drive, settings, data) = brought_larp();
    let title = larp_paths(&drive.homes).1.join(TITLE_HEX);
    let slot = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1/0");
    let mut bytes = fs::read(&slot).unwrap();
    bytes[0] ^= 0xff;
    write(&slot, &bytes);
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(
        part_of(&plan[0], PartKind::SavesAndMods).gray,
        Some(Refusal::SaveNotHeld)
    );

    // A file that changes between the question and the click.
    let (drive, settings, data) = brought_larp();
    let title = larp_paths(&drive.homes).1.join(TITLE_HEX);
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(part_of(&plan[0], PartKind::SavesAndMods).gray, None);
    let slot = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join(SLOT)
        .join("v1/0");
    let mut bytes = fs::read(&slot).unwrap();
    bytes[0] ^= 0xff;
    write(&slot, &bytes);
    let before_saves = tree(&title.join("saves"));
    let before_storage = tree(&title.join("storage"));
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(
        end_of(&report, PartKind::SavesAndMods),
        End::Refused(Refusal::SaveNotHeld)
    );
    assert_eq!(tree(&title.join("saves")), before_saves);
    assert_eq!(tree(&title.join("storage")), before_storage);

    // A mod that SixStar does not hold is named, and goes to the bin with the others.
    let (drive, settings, data) = brought_larp();
    let data_dir = larp_paths(&drive.homes).1;
    write(&data_dir.join("more-mods/mods/newmod.asi"), b"new mod");
    let plan = left_over(&drive.homes, &data, &settings);
    let saves = part_of(&plan[0], PartKind::SavesAndMods);
    assert_eq!(saves.gray, None);
    assert_eq!(saves.unheld_mods, ["newmod.asi"]);
}

/// A story slot counts wherever it lies; the port's older copies and the old folder that the game
/// no longer reads do not.
#[test]
fn a_slot_that_sixstar_lacks_keeps_its_part_wherever_it_lies() {
    let slot = "SARC0007~0123456789abcdef/v1/0";
    let saves = format!("data/{TITLE_HEX}/saves");
    let zero = "0009000000000001/00000000-0000-0000-0000-000000000000";
    for (place, keeps) in [
        (
            format!("{saves}/000900000000beef/{SCID}/{slot}"),
            Some(PartKind::SavesAndMods),
        ),
        (format!("somewhere/else/{slot}"), Some(PartKind::Rest)),
        (format!("cache/{slot}"), Some(PartKind::ShaderCache)),
        (format!("{saves}/{zero}/{slot}"), None),
        (format!("saves-backup-1/{slot}"), None),
    ] {
        let (drive, settings, data) = brought_larp();
        let (own, _data_dir, cache) = larp_paths(&drive.homes);
        let at = match place.strip_prefix("cache/") {
            Some(below) => cache.join(below),
            None => own.join(&place),
        };
        write(&at, b"a save");
        let plan = left_over(&drive.homes, &data, &settings);
        for part in &plan[0].parts {
            let want = (Some(part.kind) == keeps).then_some(Refusal::SaveNotHeld);
            assert_eq!(part.gray, want, "{place}: {:?}", part.kind);
        }
        let older = usize::from(place.starts_with("saves-backup-"));
        assert_eq!(part_of(&plan[0], PartKind::SavesAndMods).older, older);
    }
}

/// The port writes between the look that compared its saves and their move.
#[test]
fn a_save_written_during_the_move_comes_back() {
    let (drive, settings, data) = brought_larp();
    let title = larp_paths(&drive.homes).1.join(TITLE_HEX);
    let storage = title.join("storage");
    let mut want = tree(&title);
    want.insert("storage/extra".into(), Some(b"played on".to_vec()));
    let plan = left_over(&drive.homes, &data, &settings);
    let report = clean_watched(&drive.homes, &data, &settings, &plan, &mut |path| {
        if path == storage {
            fs::symlink_metadata(title.join("saves")).unwrap_err();
            write(&storage.join("extra"), b"played on");
        }
    });
    assert_eq!(
        end_of(&report, PartKind::SavesAndMods),
        End::Refused(Refusal::SaveNotHeld)
    );
    assert_eq!(tree(&title), want);
}

/// Another port plays from this port's folder: through a link, or because its settings say so.
#[test]
fn what_another_port_plays_from_stays() {
    let vodka = if cfg!(windows) {
        "app.skuza.vodka"
    } else {
        "vodka"
    };
    for (how, want) in [
        ("link", Some(Refusal::Shared)),
        ("settings", Some(Refusal::Shared)),
        ("settings elsewhere", None),
    ] {
        let (drive, settings, data) = brought_larp();
        let (own, data_dir, _cache) = larp_paths(&drive.homes);
        if how == "link" {
            let other = own.with_file_name("VIctoryBogdy/data").join(TITLE_HEX);
            dir(&other);
            let saves = data_dir.join(TITLE_HEX).join("saves");
            link_dir(&saves, &other.join("saves"));
        } else {
            let elsewhere = drive.base().join("Elsewhere");
            dir(&elsewhere);
            let named = if how == "settings" {
                &data_dir
            } else {
                &elsewhere
            };
            json_file(
                &drive.homes.config.join(vodka).join("launcher-config.json"),
                json!({"paths": {"dataDir": text(named)}}),
            );
        }
        let plan = left_over(&drive.homes, &data, &settings);
        for part in &plan[0].parts {
            assert_eq!(part.gray, want, "{how}: {:?}", part.kind);
        }
    }
}

/// A folder of the person's shows in the port's own folder without a link, and would be emptied
/// with the trash.
#[cfg(target_os = "linux")]
#[test]
fn a_mounted_folder_keeps_the_port_whole() {
    let mut inside = std::process::Command::new("unshare");
    inside.args(["--user", "--map-root-user", "--mount"]);
    inside.arg(std::env::current_exe().unwrap());
    inside.args([
        "engine::move_in::tests::in_a_mount_namespace",
        "--exact",
        "--ignored",
    ]);
    let out = inside.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("1 passed"),
        "{out:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts a folder: a_mounted_folder_keeps_the_port_whole runs it in a namespace"]
fn in_a_mount_namespace() {
    let (drive, settings, data) = brought_larp();
    let at = larp_paths(&drive.homes).0.join("my games");
    dir(&at);
    let gray = || -> Vec<Option<Refusal>> {
        let plan = left_over(&drive.homes, &data, &settings);
        plan[0].parts.iter().map(|part| part.gray).collect()
    };
    assert_eq!(gray(), [None; 3]);
    let mut mount = std::process::Command::new("mount");
    mount.arg("--bind").arg(&drive.game).arg(&at);
    assert!(mount.status().unwrap().success());
    assert_eq!(gray(), [Some(Refusal::Shared); 3]);
    assert!(
        std::process::Command::new("umount")
            .arg(&at)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn nothing_goes_while_the_port_runs() {
    let (drive, settings, data) = brought_larp();
    let own = larp_paths(&drive.homes).0;
    // In Wine only the open files name the port; on Windows the program's own path does.
    #[cfg(target_os = "linux")]
    let running = fs::File::open(own.join("note.txt")).unwrap();
    #[cfg(windows)]
    let mut running = {
        let program = own.join("port.exe");
        fs::copy(r"C:\Windows\System32\sort.exe", &program).unwrap();
        // It waits for its input, which never comes.
        std::process::Command::new(program)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let gray = || -> Vec<Option<Refusal>> {
        let plan = left_over(&drive.homes, &data, &settings);
        plan[0].parts.iter().map(|part| part.gray).collect()
    };
    assert_eq!(gray(), [Some(Refusal::Running); 3]);
    #[cfg(target_os = "linux")]
    drop(running);
    #[cfg(windows)]
    {
        running.kill().unwrap();
        running.wait().unwrap();
    }
    assert_eq!(gray(), [None; 3]);
}

#[test]
fn mc3_protected_links_port_folder_and_refusing_bin_keep_everything() {
    // The game's folder inside the port's own folder.
    let drive = Drive::new(true);
    let (own, data_dir, cache) = larp_paths(&drive.homes);
    let title = data_dir.join(TITLE_HEX);
    slot_entries(&title);
    write(&own.join("note.txt"), b"rest");
    write(&cache.join("blob"), b"cache");
    let game = own.join("game");
    write(
        &game.join(CONFIG_FILE),
        format!(
            "<Game><TitleId>{TITLE_HEX}</TitleId><ExecutableList><Executable Name=\"game.exe\"/></ExecutableList></Game>"
        )
        .as_bytes(),
    );
    write(&game.join("game.exe"), b"MZ");
    let mut settings = drive.settings();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.brought_over.push(Kept {
        name: "larp".to_owned(),
        program: Program::Larp,
        data: data_dir,
        port: None,
    });
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(plan.len(), 1);
    for part in &plan[0].parts {
        assert_eq!(part.gray, Some(Refusal::Protected), "{:?}", part.kind);
    }
    let before = tree(&own);
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(report, []);
    assert!(tree(&own) == before, "the protected folder changed");

    // SixStar's data folder inside the port's own folder.
    let drive = Drive::new(true);
    let (own, data_dir, cache) = larp_paths(&drive.homes);
    slot_entries(&data_dir.join(TITLE_HEX));
    write(&own.join("note.txt"), b"rest");
    write(&cache.join("blob"), b"cache");
    let inside = own.join("sixstar-data");
    dir(&inside);
    let mut settings = drive.settings();
    settings.data_folder = Some(inside);
    settings.brought_over.push(Kept {
        name: "larp".to_owned(),
        program: Program::Larp,
        data: data_dir,
        port: None,
    });
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    let plan = left_over(&drive.homes, &data, &settings);
    for part in &plan[0].parts {
        assert_eq!(part.gray, Some(Refusal::Protected), "{:?}", part.kind);
    }
    let before = tree(&own);
    drop(clean(&drive.homes, &data, &settings, &plan));
    assert!(tree(&own) == before, "SixStar's folder inside was touched");

    // The port's own folder as a link.
    let drive = Drive::new(true);
    let (own, _data_dir, _cache) = larp_paths(&drive.homes);
    let real = drive.base().join("RealLarp");
    slot_entries(&real.join("data").join(TITLE_HEX));
    write(&real.join("note.txt"), b"rest");
    dir(own.parent().unwrap());
    link_dir(&real, &own);
    let mut settings = drive.settings();
    settings.brought_over.push(Kept {
        name: "larp".to_owned(),
        program: Program::Larp,
        data: real.join("data"),
        port: None,
    });
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    let before = tree(&real);
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(plan.len(), 1);
    for part in &plan[0].parts {
        assert_eq!(part.gray, Some(Refusal::Shared), "{:?}", part.kind);
    }
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(report, []);
    assert!(tree(&real) == before, "the link's target changed");
    assert!(fs::symlink_metadata(&own).is_ok(), "the link stays");

    // `saves` as a junction or link.
    let drive = Drive::new(true);
    let (own, data_dir, cache) = larp_paths(&drive.homes);
    let title = data_dir.join(TITLE_HEX);
    dir(&title);
    write(&own.join("note.txt"), b"rest");
    write(&cache.join("blob"), b"cache");
    let real = drive.base().join("RealSaves");
    slot_entries(&real);
    link_dir(&real.join("saves"), &title.join("saves"));
    let mut settings = drive.settings();
    settings.brought_over.push(Kept {
        name: "larp".to_owned(),
        program: Program::Larp,
        data: data_dir,
        port: None,
    });
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    let plan = left_over(&drive.homes, &data, &settings);
    for part in &plan[0].parts {
        assert_eq!(part.gray, Some(Refusal::Shared), "{:?}", part.kind);
    }
    let before = tree(&real);
    drop(clean(&drive.homes, &data, &settings, &plan));
    assert_eq!(tree(&real), before);
    fs::symlink_metadata(title.join("saves")).unwrap();

    // A data folder elsewhere named by the settings file is a port folder: OPEN FOLDER alone.
    let drive = Drive::new(true);
    let port_dir = drive.base().join("Somewhere").join("MyPort");
    slot_entries(&port_dir.join("data").join(TITLE_HEX));
    let mut settings = drive.settings();
    settings.brought_over.push(Kept {
        name: "larp".to_owned(),
        program: Program::Larp,
        data: port_dir.join("data"),
        port: Some(port_dir.clone()),
    });
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    let before = tree(&port_dir);
    let plan = left_over(&drive.homes, &data, &settings);
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].port.as_deref(), Some(port_dir.as_path()));
    assert_eq!(plan[0].parts.len(), 0);
    assert!(plan[0].bytes > 0);
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(report, []);
    assert_eq!(tree(&port_dir), before);

    // A bin that refuses.
    #[cfg(target_os = "linux")]
    {
        let (drive, settings, data) = brought_larp();
        let (own, _data_dir, cache) = larp_paths(&drive.homes);
        write(
            &drive.homes.data.join("Trash"),
            b"a file where the trash goes",
        );
        let plan = left_over(&drive.homes, &data, &settings);
        assert_eq!(
            part_of(&plan[0], PartKind::SavesAndMods).gray,
            Some(Refusal::NoBin)
        );
        assert_eq!(part_of(&plan[0], PartKind::Rest).gray, Some(Refusal::NoBin));
        let before = tree(&own);
        let report = clean(&drive.homes, &data, &settings, &plan);
        assert_eq!(end_of(&report, PartKind::ShaderCache), End::Deleted);
        assert_eq!(report.len(), 1, "the bin refused and the gray parts stay");
        assert!(tree(&own) == before, "the bin refused and nothing went");
        fs::symlink_metadata(&cache).unwrap_err();
    }

    // More than the bin takes: refused in the question, and after a click that came all the same.
    #[cfg(windows)]
    {
        let (drive, settings, data) = brought_larp();
        let own = larp_paths(&drive.homes).0;
        let large = own.join("large.bin");
        crate::windows::sparse_file(&large, 1 << 40);
        let mut plan = left_over(&drive.homes, &data, &settings);
        assert_eq!(part_of(&plan[0], PartKind::SavesAndMods).gray, None);
        assert_eq!(part_of(&plan[0], PartKind::Rest).gray, Some(Refusal::NoBin));
        for part in &mut plan[0].parts {
            part.checked = part.kind == PartKind::Rest;
            part.gray = None;
        }
        let report = clean(&drive.homes, &data, &settings, &plan);
        assert_eq!(
            end_of(&report, PartKind::Rest),
            End::Refused(Refusal::NoBin)
        );
        assert_eq!(fs::metadata(&large).unwrap().len(), 1 << 40);
        assert_eq!(fs::read(own.join("note.txt")).unwrap(), b"rest");
    }
}

#[test]
fn parts_are_lists_what_appeared_meanwhile_stays() {
    let (drive, settings, data) = brought_larp();
    let (own, _data_dir, _cache) = larp_paths(&drive.homes);
    let plan = left_over(&drive.homes, &data, &settings);
    assert!(plan[0].parts.iter().all(|part| part.gray.is_none()));
    // What appeared after the question was drawn stays.
    let fresh = own.join("fresh");
    write(&fresh.join("later.txt"), b"later");
    write(&own.join("also-new.txt"), b"new");
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(end_of(&report, PartKind::SavesAndMods), End::Binned);
    assert_eq!(fs::read(fresh.join("later.txt")).unwrap(), b"later");
    assert_eq!(fs::read(own.join("also-new.txt")).unwrap(), b"new");
    assert!(own.is_dir(), "the own folder stays with the new entries");
}

#[test]
fn larp_mods_folder_is_in_no_part() {
    let (drive, settings, data) = brought_larp();
    let (own, _data_dir, _cache) = larp_paths(&drive.homes);
    let keep = own.join("mods");
    write(&keep.join("keep.asi"), b"precious");
    let plan = left_over(&drive.homes, &data, &settings);
    for part in &plan[0].parts {
        for path in &part.paths {
            assert!(
                !path.starts_with(&keep),
                "{:?} holds {}",
                part.kind,
                path.display()
            );
        }
    }
    drop(clean(&drive.homes, &data, &settings, &plan));
    assert_eq!(fs::read(keep.join("keep.asi")).unwrap(), b"precious");
    fs::symlink_metadata(own.join("note.txt")).unwrap_err();
    assert!(own.is_dir(), "the own folder stays with its mods");
}

#[test]
fn comparison_ignores_profile_settings_file() {
    let (drive, settings, data) = brought_larp();
    let data_dir = larp_paths(&drive.homes).1;
    let title = data_dir.join(TITLE_HEX);
    // The port rewrites its own small profile file, which SixStar's set does not hold.
    let profile = title
        .join("saves/0009000000000001")
        .join(SCID)
        .join("SettingsProfileSettings~333dc56ddffd8ea0");
    write(&profile, b"changed by the port");
    let plan = left_over(&drive.homes, &data, &settings);
    let saves = part_of(&plan[0], PartKind::SavesAndMods);
    assert_eq!(
        saves.gray, None,
        "only story slots and storage are compared"
    );
    assert!(saves.checked);
    let report = clean(&drive.homes, &data, &settings, &plan);
    assert_eq!(end_of(&report, PartKind::SavesAndMods), End::Binned);
    fs::symlink_metadata(title.join("saves")).unwrap_err();
}

#[test]
fn cache_link_is_removed_as_a_link() {
    let drive = Drive::new(true);
    let (own, data_dir, cache) = larp_paths(&drive.homes);
    slot_entries(&data_dir.join(TITLE_HEX));
    write(&own.join("note.txt"), b"rest");
    let target = drive.base().join("SomeonesFolder");
    write(&target.join("keep.txt"), b"precious");
    if let Some(parent) = cache.parent() {
        dir(parent);
    }
    link_dir(&target, &cache);
    let mut settings = drive.settings();
    settings.brought_over.push(Kept {
        name: "larp".to_owned(),
        program: Program::Larp,
        data: data_dir,
        port: None,
    });
    drive.save_settings(&settings);
    let data = drive.data();
    let settings = drive.settings();
    let before = tree(&target);
    let plan = left_over(&drive.homes, &data, &settings);
    let cache_part = part_of(&plan[0], PartKind::ShaderCache);
    assert_eq!(cache_part.gray, None);
    assert!(cache_part.paths.contains(&cache));
    let mut chosen = plan.clone();
    for part in &mut chosen[0].parts {
        part.checked = part.kind == PartKind::ShaderCache;
    }
    let report = clean(&drive.homes, &data, &settings, &chosen);
    assert_eq!(end_of(&report, PartKind::ShaderCache), End::Deleted);
    assert!(fs::symlink_metadata(&cache).is_err(), "the link is gone");
    assert!(tree(&target) == before, "the link's target was emptied");
}
