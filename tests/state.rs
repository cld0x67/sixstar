use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::saves::Build;
use sixstar::engine::state::history::{
    self, BuildInfo, Ending, HistoryError, Played, PresetInfo, Record,
};
use sixstar::engine::state::{
    DataFolder, DataFolderError, ExtraFolder, Folders, NamedKind, OwnPreset, Profile, Proton,
    RunLog, SaveError, Section, Settings, SourceError, SourcePart, Sources, StartError, State,
    Unreadable, past_runs,
};
use sixstar::engine::watch::{Crash, Summary, Verdict};

#[path = "support/clock.rs"]
mod clock;

use clock::FakeClock;

fn scratch(name: &str) -> PathBuf {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("state-{name}-{}", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("clear the old test folder");
    }
    fs::create_dir_all(&root).expect("create the test folder");
    root
}

fn folders(root: &Path) -> Folders {
    Folders::resolve(
        Some(root.join("config-home").as_os_str()),
        Some(root.join("data-home").as_os_str()),
        None,
    )
    .expect("resolve the folders")
}

fn folders_holding(root: &Path, settings: &Settings) -> Folders {
    let folders = folders(root);
    settings.save(&folders.config).expect("write the settings");
    folders
}

/// Opens the launcher's folders, retrying while a claim lags. A process forked by another test
/// thread for a moment still holds copies of the released sockets and lock descriptors, so a
/// released claim can stay held for a few milliseconds.
fn open_retrying(folders: &Folders) -> Result<State, StartError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match State::open(folders.clone()) {
            Err(StartError::ConfigInUse { .. } | StartError::DataInUse { .. })
                if Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            other => return other,
        }
    }
}

fn open_when_free(folders: &Folders) -> State {
    match open_retrying(folders) {
        Ok(state) => state,
        Err(error) => panic!("cannot open the freed folders: {error}"),
    }
}

/// Judges the data folder, retrying while a claim lags as [`open_retrying`] does.
fn judge_retrying(state: &mut State) -> Result<DataFolder, StartError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match state.judge() {
            Err(StartError::DataInUse { .. }) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            other => return other,
        }
    }
}

/// Names a stand-in game in `settings`, lying apart from every folder of the launcher, as a person
/// picks one before the data folder is used.
fn with_game(root: &Path, mut settings: Settings) -> Settings {
    let game = root.join("disk/game");
    fs::create_dir_all(&game).expect("make the stand-in game folder");
    fs::write(game.join("game.exe"), b"MZ").expect("write the stand-in exe");
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings
}

/// Opens the folders a start with both game paths chosen opens, and claims the data folder as it
/// does.
fn open_judged(folders: &Folders) -> Result<(State, DataFolder), StartError> {
    let mut state = open_retrying(folders)?;
    let data = judge_retrying(&mut state)?;
    Ok((state, data))
}

/// The folders of `root` with `settings` and a stand-in game in them.
fn folders_with_game(root: &Path, settings: Settings) -> Folders {
    folders_holding(root, &with_game(root, settings))
}

/// The data folder `root/data`, judged and claimed against a stand-in game.
fn judged_data(root: &Path) -> (State, DataFolder) {
    let mut settings = with_game(root, Settings::default());
    settings.data_folder = Some(root.join("data"));
    let folders = folders_holding(root, &settings);
    open_judged(&folders).expect("judge the data folder")
}

/// The data folder `path` of `root`, judged and claimed against a stand-in game. The claim lasts
/// as long as the returned folder.
fn claimed_data(root: &Path, path: &Path) -> DataFolder {
    let mut settings = with_game(root, Settings::default());
    settings.data_folder = Some(path.to_owned());
    let folders = folders_holding(root, &settings);
    let (state, data) = open_judged(&folders).expect("judge the data folder");
    drop(state);
    data
}

fn entries(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("list the folder")
        .map(|entry| {
            entry
                .expect("a folder entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The folders `Folders::from_environment` makes for a child started with these variables set, and
/// the variables themselves.
fn environment_of(root: &Path) -> (Folders, Vec<(&'static str, OsString)>) {
    #[cfg(target_os = "linux")]
    {
        let variables = [
            ("XDG_CONFIG_HOME", root.join("config-home").into_os_string()),
            ("XDG_DATA_HOME", root.join("data-home").into_os_string()),
        ];
        let folders = Folders::resolve(
            Some(root.join("config-home").as_os_str()),
            Some(root.join("data-home").as_os_str()),
            None,
        )
        .expect("resolve the folders");
        (folders, variables.to_vec())
    }
    #[cfg(target_os = "windows")]
    {
        let variables = [
            ("APPDATA", root.join("AppData/Roaming").into_os_string()),
            ("LOCALAPPDATA", root.join("AppData/Local").into_os_string()),
            ("USERPROFILE", root.join("Users/zebra").into_os_string()),
        ];
        let folders = Folders::windows(
            Some(root.join("AppData/Roaming").as_os_str()),
            Some(root.join("AppData/Local").as_os_str()),
        )
        .expect("resolve the folders");
        (folders, variables.to_vec())
    }
    #[cfg(target_os = "macos")]
    {
        let variables = [("HOME", root.join("home").into_os_string())];
        let folders =
            Folders::macos(Some(root.join("home").as_os_str())).expect("resolve the folders");
        (folders, variables.to_vec())
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    let metadata = fs::metadata(path).expect("stat the path");
    metadata.permissions().mode() & 0o777
}

#[cfg(unix)]
fn byte_path(base: &Path, suffix: &[u8]) -> PathBuf {
    let mut bytes = base.as_os_str().as_bytes().to_vec();
    bytes.push(b'/');
    bytes.extend_from_slice(suffix);
    PathBuf::from(OsString::from_vec(bytes))
}

/// A path field as `settings.json` stores it: Unix path bytes, Windows UTF-16 code units.
#[cfg(unix)]
fn stored_path(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

#[cfg(windows)]
fn stored_path(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn marked_settings(marker: &str) -> Settings {
    let mut settings = Settings::default();
    settings.sound = marker == "old";
    settings.network = marker == "new";
    settings.extra_variables = (0..500)
        .map(|index| {
            (
                format!("VARIABLE_{index}"),
                format!("{marker}-{index}-0123456789abcdef"),
            )
        })
        .collect();
    settings
}

fn all_changed(root: &Path) -> Settings {
    let mut settings = Settings::default();
    settings.game_folder = Some(root.join("game"));
    settings.game_exe = Some(root.join("game/game.exe"));
    settings.data_folder = Some(root.join("data"));
    settings.sound = false;
    settings.controllers = false;
    settings.network = true;
    settings.microphone = true;
    settings.extra_folders = vec![ExtraFolder::new(root.join("extra"), true)];
    settings.sandbox_off = true;
    settings.lists_off = true;
    settings.profile = Profile::named("low".to_owned());
    settings
        .profile_switches
        .insert("scale".to_owned(), "0.5".to_owned());
    settings.own_presets = vec![OwnPreset::new(
        "Mine".to_owned(),
        BTreeMap::from([
            ("gamma".to_owned(), "15".to_owned()),
            ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
        ]),
    )];
    settings.proton = Proton::installed(root.join("proton"));
    settings
        .wayland_driver_options
        .insert("option".to_owned(), "on".to_owned());
    settings.hdr = true;
    settings.ntsync = false;
    settings
        .extra_variables
        .insert("VARIABLE".to_owned(), "value".to_owned());
    settings.daily_update_check = false;
    settings.interface_size = 125;
    settings.start_maximized = true;
    settings.window_size = Some([1300, 900]);
    settings
        .sources
        .add_address(SourcePart::Larp, "https://larp-one.example/file.zip")
        .expect("an address");
    settings
        .sources
        .add_address(SourcePart::Larp, "https://larp-two.example/file.zip")
        .expect("an address");
    settings
        .sources
        .add_address(SourcePart::Proton, "https://proton.example/file.tar.gz")
        .expect("an address");
    settings
        .sources
        .add_address(SourcePart::Umu, "https://umu.example/file.tar")
        .expect("an address");
    settings
        .sources
        .add_address(SourcePart::Runtime, "https://runtime.example/file.tar.xz")
        .expect("an address");
    settings
        .sources
        .add_address(SourcePart::Sdl3, "https://sdl3.example/file.zip")
        .expect("an address");
    settings
        .sources
        .add_address(SourcePart::D3dCompiler, "https://compiler.example/file.cab")
        .expect("an address");
    settings
        .sources
        .add_host("https://host-one.example/list/")
        .expect("a list host");
    settings
        .sources
        .add_host("https://host-two.example/list/")
        .expect("a list host");
    settings
        .own_builds
        .add("https://forge.example/maker/larp", true);
    settings
}

/// Every field another window can have written, the ones that no code outside the settings can set
/// among them.
fn written_by_another(root: &Path) -> Settings {
    let mut written = serde_json::to_value(all_changed(root)).expect("the settings as JSON");
    let choice = |title: u32| {
        let folder = stored_path("/saves");
        serde_json::json!([{"folder": folder, "title": title, "build": "fast"}])
    };
    for (name, value) in [
        ("version", serde_json::json!(2)),
        ("build", serde_json::json!("fast")),
        ("warned_builds", serde_json::json!(["fast"])),
        (
            "warned_sources",
            serde_json::json!({"fast": {
                "id": "fast",
                "repository": "https://forge.example/maker/fast",
                "executable": "bin/run.exe",
                "tag_prefix": null,
                "archive_name": null,
                "archive_parts": null,
            }}),
        ),
        (
            "tried_sources",
            serde_json::json!({"fast": {
                "id": "fast",
                "repository": "https://forge.example/maker/fast",
                "executable": "bin/run.exe",
                "tag_prefix": null,
                "archive_name": null,
                "archive_parts": null,
            }}),
        ),
        ("broken_builds", serde_json::json!({"fast": ["v1"]})),
        ("private_saves", choice(1)),
        ("retired_private_saves", choice(2)),
        ("automatic_backups", serde_json::json!(false)),
        ("mods_agreed", serde_json::json!(true)),
        ("used_data_folder", serde_json::json!(stored_path("/used"))),
        (
            "earlier_data_folders",
            serde_json::json!([stored_path("/earlier")]),
        ),
        ("window_size", serde_json::json!([1040, 720])),
        ("future", serde_json::json!("kept")),
    ] {
        written[name] = value;
    }
    let written: Settings = serde_json::from_value(written).expect("settings");
    let untouched = serde_json::to_value(Settings::default()).expect("the defaults as JSON");
    let changed = serde_json::to_value(&written).expect("the settings as JSON");
    for (name, value) in changed.as_object().expect("the settings by name") {
        assert_ne!(untouched.get(name), Some(value), "{name} is as by default");
    }
    written
}

#[test]
fn a_window_that_waited_puts_only_its_own_changes_on_top_of_the_file() {
    let root = scratch("on-top");
    let (read, file) = (Settings::default(), written_by_another(&root));
    // Nothing changed here: all of the file stands.
    assert_eq!(read.clone().on_top_of(&read, file.clone()), file);

    // Everything changed here: only what is written with the folders held stays the file's.
    let mut expected = serde_json::to_value(&file).expect("the settings as JSON");
    let fields = expected.as_object_mut().expect("the settings by name");
    for name in [
        "data_folder",
        "private_saves",
        "retired_private_saves",
        "used_data_folder",
        "earlier_data_folders",
        "window_size",
        "future",
    ] {
        assert!(fields.remove(name).is_some(), "{name}");
    }
    fields.insert("version".to_owned(), serde_json::json!(1));
    let expected: Settings = serde_json::from_value(expected).expect("settings");
    assert_eq!(file.clone().on_top_of(&read, read.clone()), expected);

    // One switch moved here, over a file whose other fields are all another window's.
    let mut mine = read.clone();
    mine.interface_size = 150;
    let mut expected = file.clone();
    expected.interface_size = 150;
    assert_eq!(mine.on_top_of(&read, file), expected);
}

#[test]
fn two_windows_changes_of_one_list_or_map_both_stand() {
    let variables = |entries: &[(&str, &str)]| {
        let mut settings = Settings::default();
        settings.extra_variables = entries
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        settings
    };
    let read = variables(&[
        ("KEPT", "1"),
        ("GONE", "1"),
        ("MOVED", "1"),
        ("THEIRS", "1"),
    ]);
    let mine = variables(&[("KEPT", "1"), ("MOVED", "2"), ("THEIRS", "1"), ("NEW", "1")]);
    let file = variables(&[("KEPT", "9"), ("GONE", "9"), ("MOVED", "9"), ("OTHER", "1")]);
    assert_eq!(
        mine.on_top_of(&read, file),
        variables(&[("KEPT", "9"), ("MOVED", "2"), ("NEW", "1"), ("OTHER", "1")])
    );

    // A count goes on from the other window's: going back to a lower one would hide a decision.
    let decided = |entries: &[(&str, u64)]| {
        let mut settings = Settings::default();
        settings.decisions = entries
            .iter()
            .map(|&(name, count)| (name.to_owned(), count))
            .collect();
        settings
    };
    let read = decided(&[("gamma", 2), ("stretch", 1)]);
    let mine = decided(&[("gamma", 3), ("stretch", 1), ("scale", 1)]);
    let file = decided(&[("gamma", 6), ("stretch", 4)]);
    assert_eq!(
        mine.on_top_of(&read, file),
        decided(&[("gamma", 7), ("stretch", 4), ("scale", 1)])
    );

    let folders = |entries: &[(&str, bool)]| {
        let mut settings = Settings::default();
        settings.extra_folders = entries
            .iter()
            .map(|&(path, writable)| ExtraFolder::new(path.into(), writable))
            .collect();
        settings
    };
    let read = folders(&[("/a", false), ("/b", false), ("/c", false), ("/d", false)]);
    let mine = folders(&[("/a", false), ("/b", true), ("/d", false), ("/new", false)]);
    let file = folders(&[("/c", true), ("/b", false), ("/a", true), ("/other", false)]);
    assert_eq!(
        mine.on_top_of(&read, file),
        folders(&[
            ("/b", true),
            ("/a", true),
            ("/other", false),
            ("/new", false)
        ])
    );
}

/// A folder and an exe are one game: another exe picked here takes its folder along, and none of
/// another window's game joins it.
#[test]
fn the_two_game_paths_change_together() {
    let game = |folder: &str, exe: &str| {
        let mut settings = Settings::default();
        settings.game_folder = Some(folder.into());
        settings.game_exe = Some(exe.into());
        settings
    };
    let (read, theirs) = (game("/one", "/one/a.exe"), game("/two", "/two/b.exe"));
    let mine = game("/one", "/one/other.exe");
    assert_eq!(mine.clone().on_top_of(&read, theirs.clone()), mine);
    assert_eq!(read.clone().on_top_of(&read, theirs.clone()), theirs);
}

#[test]
fn defaults_come_back_and_loading_writes_nothing() {
    let root = scratch("defaults");
    let config = root.join("config");
    let loaded = Settings::load(&config);
    assert_eq!(loaded.settings, Settings::default());
    assert!(loaded.unreadable.is_none());
    assert!(!config.exists(), "loading created the config folder");

    fs::create_dir_all(&config).expect("create the config folder");
    let loaded = Settings::load(&config);
    assert_eq!(loaded.settings, Settings::default());
    assert!(entries(&config).is_empty(), "loading wrote a file");
}

#[test]
fn ntsync_is_on_by_default_and_a_file_that_names_it_keeps_its_value() {
    let root = scratch("ntsync-default");
    let config = root.join("config");
    assert!(
        Settings::load(&config).settings.ntsync,
        "a new settings file leaves ntsync off"
    );

    fs::create_dir_all(&config).expect("create the config folder");
    for (written, kept) in [(None, true), (Some(false), false), (Some(true), true)] {
        let mut file = serde_json::json!({"version": 1});
        if let Some(value) = written {
            file["ntsync"] = serde_json::json!(value);
        }
        fs::write(config.join("settings.json"), file.to_string()).expect("write the settings");
        let loaded = Settings::load(&config);
        assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
        assert_eq!(loaded.settings.ntsync, kept, "{written:?}");
    }

    Settings::default()
        .save(&config)
        .expect("save a new settings file");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved file"),
    )
    .expect("parse the saved file");
    assert_eq!(saved["ntsync"], true);
    assert!(Settings::load(&config).settings.ntsync);
}

/// A file without a chosen build, as an older launcher wrote it, loads with larp's official
/// release chosen; a chosen build and the builds whose warning was answered come back as written
/// and stay through a save; larp's official release chosen writes neither.
#[test]
fn the_chosen_build_and_the_answered_warnings_come_back_and_an_older_file_has_official_larp() {
    let root = scratch("chosen-build");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let file = config.join("settings.json");

    fs::write(&file, r#"{"version": 1, "sound": false}"#).expect("write an older file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert_eq!(loaded.settings.build, None);
    assert_eq!(loaded.settings.warned_builds, BTreeSet::new());
    assert!(!loaded.settings.sound);

    fs::write(
        &file,
        r#"{"version": 1, "build": "fast", "warned_builds": ["fast", "wide"]}"#,
    )
    .expect("write a newer file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert_eq!(loaded.settings.build.as_deref(), Some("fast"));
    let warned = BTreeSet::from(["fast".to_owned(), "wide".to_owned()]);
    assert_eq!(loaded.settings.warned_builds, warned);
    assert!(loaded.settings.warned_sources.is_empty());
    loaded.settings.save(&config).expect("save it again");
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).expect("read the saved file"))
            .expect("parse the saved file");
    assert_eq!(saved["build"], "fast");
    assert_eq!(saved["warned_builds"], serde_json::json!(["fast", "wide"]));
    assert_eq!(Settings::load(&config).settings, loaded.settings);

    Settings::default()
        .save(&config)
        .expect("save the defaults");
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).expect("read the saved file"))
            .expect("parse the saved file");
    assert_eq!(saved.get("build"), None);
    assert_eq!(saved.get("warned_builds"), None);
    assert_eq!(saved.get("warned_sources"), None);
}

/// A confirmed source comes back as the one the list names. One with a field only a newer launcher
/// knows stays in the file as it is, costs no other setting, and confirms nothing here.
#[test]
fn a_confirmed_source_comes_back_and_a_newer_launchers_source_confirms_nothing() {
    use sixstar::engine::builds::Source;
    use sixstar::engine::list::{Build, System};

    let root = scratch("confirmed-source");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let file = config.join("settings.json");
    let build = Build {
        id: "fast".to_owned(),
        name: "Fast".to_owned(),
        line: "A build of the test's own.".to_owned(),
        repository: "https://forge.example/maker/fast".to_owned(),
        executable: "bin/run.exe".to_owned(),
        tag_prefix: Some("engine-".to_owned()),
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: Some("fast-{tag}.zip".to_owned()),
        archive_parts: Some(4),
        systems: vec![System::Linux],
        makers: vec![],
        not_makers: vec![],
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    };
    let source = serde_json::json!({
        "id": "fast",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "tag_prefix": "engine-",
        "archive_name": "fast-{tag}.zip",
        "archive_parts": 4,
    });
    let mut newer = source.clone();
    newer["archive_sum"] = serde_json::json!("sums.txt");
    for (written, confirms) in [(source, true), (newer, false)] {
        let settings = serde_json::json!({
            "version": 1, "sound": false, "build": "fast", "warned_sources": {"fast": written},
        });
        fs::write(&file, settings.to_string()).expect("write the settings");
        let loaded = Settings::load(&config);
        assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
        assert!(!loaded.settings.sound);
        assert_eq!(
            loaded.settings.warned_sources.get("fast") == Some(&Source::of(&build)),
            confirms
        );
        loaded.settings.save(&config).expect("save it again");
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).expect("read the saved file"))
                .expect("parse the saved file");
        assert_eq!(saved["warned_sources"]["fast"], written);
    }
}

/// A window size that is not two whole numbers from 100 to 20000 is dropped alone: every other
/// setting is read, the file is not moved aside, and a later save keeps the rest; a valid size,
/// at either end too, and a file without the key read as before.
#[test]
fn a_window_size_of_any_other_shape_is_dropped_and_the_rest_stays() {
    let root = scratch("window-size");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let path = folders.config.join("settings.json");
    let bad = [
        serde_json::json!(0),
        serde_json::json!(-5),
        serde_json::json!("big"),
        serde_json::json!([1300]),
        serde_json::json!([1300, 900, 700]),
        serde_json::json!([0, 900]),
        serde_json::json!([-1, 900]),
        serde_json::json!(["1300", 900]),
        serde_json::json!([1300, 100_000]),
        serde_json::json!([99, 900]),
        serde_json::json!([1300, 20_001]),
        serde_json::json!([1300.5, 900]),
        serde_json::json!(null),
    ];
    for value in bad {
        let file = serde_json::json!({
            "version": 1,
            "sound": false,
            "network": true,
            "interface_size": 125,
            "start_maximized": true,
            "window_size": value,
            "future": "kept",
        });
        fs::write(&path, file.to_string()).expect("write the settings");
        let mut state = open_retrying(&folders).expect("open the settings");
        assert!(
            state.recovered().is_none(),
            "{value}: {:?}",
            state.recovered()
        );
        assert_eq!(state.settings().window_size, None, "{value}");
        assert!(!state.settings().sound, "{value}");
        assert!(state.settings().network, "{value}");
        assert_eq!(state.settings().interface_size, 125, "{value}");
        assert!(state.settings().start_maximized, "{value}");
        assert!(path.exists(), "{value}: the file moved aside");
        assert!(
            !folders.config.join("settings.json.unreadable").exists(),
            "{value}"
        );
        state.settings_mut().daily_update_check = false;
        state.save().expect("save the settings");
        drop(state);
        let kept: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("read the saved settings"))
                .expect("parse the saved settings");
        assert_eq!(kept["sound"], false, "{value}");
        assert_eq!(kept["network"], true, "{value}");
        assert_eq!(kept["interface_size"], 125, "{value}");
        assert_eq!(kept["start_maximized"], true, "{value}");
        assert_eq!(kept["daily_update_check"], false, "{value}");
        assert_eq!(kept["future"], "kept", "{value}");
        assert!(kept.get("window_size").is_none(), "{value}: {kept}");
    }
    let good: [(serde_json::Value, [u16; 2]); 3] = [
        (serde_json::json!([100, 100]), [100, 100]),
        (serde_json::json!([1300, 900]), [1300, 900]),
        (serde_json::json!([20_000, 20_000]), [20_000, 20_000]),
    ];
    for (value, expected) in good {
        let file = serde_json::json!({
            "version": 1,
            "sound": false,
            "window_size": value,
        });
        fs::write(&path, file.to_string()).expect("write the settings");
        let state = open_retrying(&folders).expect("open the settings");
        assert!(state.recovered().is_none(), "{value}");
        assert_eq!(state.settings().window_size, Some(expected), "{value}");
        assert!(!state.settings().sound, "{value}");
        drop(state);
        let loaded = Settings::load(&folders.config);
        loaded
            .settings
            .save(&folders.config)
            .expect("save the settings");
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("read the saved settings"))
                .expect("parse the saved settings");
        assert_eq!(saved["window_size"], value, "{value}");
    }
    fs::write(&path, r#"{"version": 1, "sound": false}"#).expect("write an older file");
    let loaded = Settings::load(&folders.config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(!loaded.settings.sound);
    assert_eq!(loaded.settings.window_size, None);
}

/// The try yes is kept by id and source beside the warning's; an older file has none, a damaged
/// entry or a damaged map gives none and leaves the file and its other settings readable, and a
/// source a newer launcher wrote stays as it is and gives no yes here.
#[test]
fn the_tried_yes_is_kept_for_one_source_and_a_damaged_entry_gives_none() {
    use sixstar::engine::builds::Source;
    use sixstar::engine::list::{Build, System};

    let root = scratch("tried-sources");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let file = config.join("settings.json");
    let build = Build {
        id: "fast".to_owned(),
        name: "Fast".to_owned(),
        line: "A build of the test's own.".to_owned(),
        repository: "https://forge.example/maker/fast".to_owned(),
        executable: "bin/run.exe".to_owned(),
        tag_prefix: Some("engine-".to_owned()),
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: Some("fast-{tag}.zip".to_owned()),
        archive_parts: Some(4),
        systems: vec![System::Linux],
        makers: vec![],
        not_makers: vec![],
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    };
    let source = serde_json::json!({
        "id": "fast",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "tag_prefix": "engine-",
        "archive_name": "fast-{tag}.zip",
        "archive_parts": 4,
    });

    // An older file without the field has no try yes.
    fs::write(&file, r#"{"version": 1, "sound": false}"#).expect("write an older file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(loaded.settings.tried_sources.is_empty());
    assert!(!loaded.settings.sound);

    // A damaged entry gives no yes and costs neither the file nor another entry.
    let damaged = serde_json::json!({
        "version": 1,
        "sound": false,
        "build": "fast",
        "tried_sources": {"fast": "not a source", "wide": source},
        "warned_sources": {"fast": {"id": 5}, "wide": source},
    });
    fs::write(&file, damaged.to_string()).expect("write a damaged file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(!loaded.settings.sound);
    assert_eq!(loaded.settings.build.as_deref(), Some("fast"));
    assert_eq!(
        loaded.settings.tried_sources.get("wide"),
        Some(&Source::of(&build))
    );
    assert_eq!(loaded.settings.tried_sources.len(), 1);
    assert_eq!(
        loaded.settings.warned_sources.get("wide"),
        Some(&Source::of(&build))
    );
    assert_eq!(loaded.settings.warned_sources.len(), 1);
    loaded.settings.save(&config).expect("save it again");
    let kept: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).expect("read the saved file"))
            .expect("parse the saved file");
    assert_eq!(kept["tried_sources"], serde_json::json!({"wide": source}));
    assert_eq!(kept["warned_sources"], serde_json::json!({"wide": source}));
    assert_eq!(Settings::load(&config).settings, loaded.settings);

    // A map that is not an object gives no yes and costs no other setting.
    let not_maps = [
        serde_json::json!(null),
        serde_json::json!([]),
        serde_json::json!("not a map"),
        serde_json::json!(7),
    ];
    for name in ["broken_builds", "tried_sources", "warned_sources"] {
        for not_map in &not_maps {
            let mut damaged_map = serde_json::json!({
                "version": 1, "sound": false, "build": "fast",
            });
            damaged_map[name] = not_map.clone();
            fs::write(&file, damaged_map.to_string()).expect("write a damaged map");
            let loaded = Settings::load(&config);
            assert!(
                loaded.unreadable.is_none(),
                "{name} {not_map}: {:?}",
                loaded.unreadable
            );
            let mut expected = Settings::default();
            expected.sound = false;
            expected.build = Some("fast".to_owned());
            assert_eq!(loaded.settings, expected, "{name} {not_map}");
        }
    }

    // A source a newer launcher wrote stays as written and gives no yes here.
    let mut newer = source;
    newer["archive_sum"] = serde_json::json!("sums.txt");
    let written = serde_json::json!({
        "version": 1, "tried_sources": {"fast": newer},
    });
    fs::write(&file, written.to_string()).expect("write a newer file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert_ne!(
        loaded.settings.tried_sources.get("fast"),
        Some(&Source::of(&build))
    );
    loaded.settings.save(&config).expect("save it again");
    let kept: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).expect("read the saved file"))
            .expect("parse the saved file");
    assert_eq!(kept["tried_sources"]["fast"], newer);
}

/// The build choice, both kinds of its warnings, the daily check and the person's sources share
/// one file with a setting only a newer launcher knows: a save keeps each as it was written, and
/// a reset of the daily check and the sources leaves the build and its warnings.
#[test]
fn the_build_choice_and_the_persons_sources_are_kept_side_by_side() {
    let root = scratch("build-and-sources");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let file = config.join("settings.json");
    let read = || -> serde_json::Value {
        serde_json::from_slice(&fs::read(&file).expect("read the saved file"))
            .expect("parse the saved file")
    };
    let written = serde_json::json!({
        "version": 1,
        "build": "fast",
        "warned_builds": ["wide"],
        "warned_sources": {"fast": {
            "id": "fast",
            "repository": "https://forge.example/maker/fast",
            "executable": "bin/run.exe",
            "tag_prefix": null,
            "archive_name": null,
            "archive_parts": null,
        }},
        "daily_update_check": false,
        "sources": {
            "larp": ["https://larp-one.example/larp.zip", "https://larp-two.example/larp.zip"],
            "proton": [],
            "umu": [],
            "runtime": [],
            "sdl3": ["https://sdl-one.example/sdl.zip"],
            "d3dcompiler": [],
            "hosts": ["https://host-one.example/list/"],
            "larp_repository": "https://forge.example/person/larp",
        },
        "from_a_newer_launcher": {"kept": true},
    });
    fs::write(&file, written.to_string()).expect("write the settings");

    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    let mut settings = loaded.settings;
    settings.save(&config).expect("save it again");
    let kept = read();
    for (name, value) in written.as_object().expect("the settings' fields") {
        assert_eq!(&kept[name], value, "{name}");
    }

    settings.reset(Section::Updates);
    settings.reset(Section::Sources);
    settings.save(&config).expect("save the reset");
    let mut expected = kept;
    expected["daily_update_check"] = true.into();
    for part in ["larp", "sdl3", "hosts"] {
        expected["sources"][part] = serde_json::json!([]);
    }
    assert_eq!(read(), expected);
}

/// The own builds the person added come back across a save, follow another window's change only
/// where this one did not change it, and stay when the sources section is reset.
#[test]
fn the_own_builds_are_kept_and_stay_when_the_sources_section_is_reset() {
    let root = scratch("confirmed-larp");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let file = config.join("settings.json");
    let link = "https://forge.example/maker/larp";

    // A settings file from before has none.
    fs::write(&file, r#"{"version": 1, "sound": false}"#).expect("write an older file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(loaded.settings.own_builds.is_empty());

    let mut settings = Settings::default();
    settings.own_builds.add(link, true);
    assert!(
        settings
            .own_builds
            .find_repository(link)
            .is_some_and(|e| e.confirmed)
    );
    // Adding the same repository in another case changes nothing; a bad link adds nothing.
    assert_eq!(
        settings
            .own_builds
            .add("https://FORGE.example/maker/larp", false),
        Some(link.to_owned())
    );
    assert_eq!(settings.own_builds.iter().count(), 1);
    assert_eq!(settings.own_builds.add("not a link", true), None);
    settings
        .own_builds
        .add("https://forge.example/maker/other", true);
    settings.save(&config).expect("save the settings");
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).expect("the saved file")).expect("the JSON");
    assert_eq!(saved["own_builds"][0]["repository"], link);
    assert_eq!(saved["own_builds"][0]["confirmed"], true);
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert_eq!(loaded.settings, settings);

    // A window that read none of it takes the file's builds; one that changed one keeps its own
    // over the file's.
    let read = Settings::default();
    assert_eq!(
        read.clone().on_top_of(&read, settings.clone()).own_builds,
        settings.own_builds
    );
    let mut mine = read.clone();
    mine.own_builds
        .add("https://forge.example/maker/mine", true);
    let joined = mine.on_top_of(&read, settings.clone());
    assert_eq!(joined.own_builds.iter().count(), 3);
    assert!(
        joined
            .own_builds
            .find_repository("https://forge.example/maker/mine")
            .is_some()
    );

    // "Back to recommended" of the sources leaves the builds alone, and nothing else.
    settings.sound = false;
    settings.daily_update_check = false;
    let before = settings.own_builds.clone();
    assert!(settings.reset(Section::Updates));
    assert_eq!(settings.own_builds, before);
    settings
        .sources
        .add_host("https://host.example/list/")
        .expect("a host");
    assert!(settings.reset(Section::Sources));
    assert_eq!(settings.own_builds, before);
    assert!(settings.sources.is_recommended());
    assert!(!settings.sound);
    assert!(settings.daily_update_check);
}

// The XDG base directory rule is Linux's.
#[cfg(target_os = "linux")]
#[test]
fn the_default_folders_follow_the_xdg_variables() {
    let home = Path::new("/home/someone");
    let under_home = Folders {
        config: home.join(".config/sixstar"),
        data: home.join(".local/share/sixstar"),
    };
    assert_eq!(
        Folders::resolve(None, None, Some(home.as_os_str())).expect("resolve"),
        under_home
    );

    let config_home = Path::new("/tmp/xdg-config");
    let data_home = Path::new("/tmp/xdg-data");
    assert_eq!(
        Folders::resolve(
            Some(config_home.as_os_str()),
            Some(data_home.as_os_str()),
            None
        )
        .expect("resolve"),
        Folders {
            config: config_home.join("sixstar"),
            data: data_home.join("sixstar"),
        }
    );

    for value in ["", "relative/folder"] {
        assert_eq!(
            Folders::resolve(
                Some(OsStr::new(value)),
                Some(OsStr::new(value)),
                Some(home.as_os_str())
            )
            .expect("resolve"),
            under_home,
            "{value:?} counts as unset"
        );
    }

    let error = Folders::resolve(None, None, None).expect_err("no home folder");
    assert_eq!(
        error.to_string(),
        "cannot find the config folder: set $XDG_CONFIG_HOME or $HOME"
    );
    let error = Folders::resolve(Some(Path::new("/tmp/config").as_os_str()), None, None)
        .expect_err("no data folder");
    assert_eq!(
        error.to_string(),
        "cannot find the data folder: set $XDG_DATA_HOME or $HOME"
    );
}

#[test]
fn the_folders_follow_the_environment() {
    let root = scratch("environment");
    let (expected, variables) = environment_of(&root);
    let child = Command::new(env::current_exe().expect("path of this test binary"))
        .args(["--exact", "--ignored", "child_reads_the_environment"])
        .envs(variables)
        .env("EXPECTED_CONFIG", &expected.config)
        .env("EXPECTED_DATA", &expected.data)
        .output()
        .expect("start the child");
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
}

#[test]
#[ignore = "started by another test with its own environment"]
fn child_reads_the_environment() {
    let folders = Folders::from_environment().expect("resolve from the environment");
    assert_eq!(
        folders.config,
        PathBuf::from(env::var_os("EXPECTED_CONFIG").expect("the test set the expected name"))
    );
    assert_eq!(
        folders.data,
        PathBuf::from(env::var_os("EXPECTED_DATA").expect("the test set the expected name"))
    );
}

/// Paths with the letters a person's folders really hold round-trip through a save on every
/// system: spaces, non-ASCII letters and the letters the Windows start cannot treat specially.
#[test]
fn every_setting_comes_back_equal_including_paths_with_special_letters() {
    let root = scratch("round-trip-letters");
    let config = root.join("config");
    let game = root.join("Zebra & co (1)% ünïcode's");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("gàme file!.exe"));
    settings.data_folder = Some(root.join("dätä & (1)%"));
    settings.extra_folders = vec![ExtraFolder::new(root.join("sâve folder & more"), true)];

    settings.save(&config).expect("save the settings");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(loaded.settings, settings);
}

/// Windows paths are kept as UTF-16 code units, so a drive letter and every letter of a Windows
/// name come back.
#[cfg(windows)]
#[test]
fn every_setting_comes_back_equal_including_windows_paths() {
    let root = scratch("round-trip-windows");
    let config = root.join("config");
    let game = root.join(r"C:\Games\Zebra & co (1)% ünïcode's");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("gàme file!.exe"));
    settings.data_folder = Some(root.join(r"D:\Launcher Data (1)%"));
    // An unpaired surrogate: only the UTF-16 bytes keep it, an encoding that goes through text
    // would not.
    settings.extra_folders = vec![ExtraFolder::new(
        PathBuf::from(OsString::from_wide(&[
            0x0073, 0x0061, 0x0076, 0x0065, 0xd800,
        ])),
        true,
    )];

    settings.save(&config).expect("save the settings");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(loaded.settings, settings);
}

// Windows cannot hold a name whose bytes are no UTF-8; on Unix the bytes come back as they were.
#[cfg(unix)]
#[test]
fn every_setting_comes_back_equal_including_non_utf8_paths() {
    let root = scratch("round-trip");
    let config = root.join("config");
    let mut settings = Settings::default();
    settings.game_folder = Some(byte_path(&root, b"game-\xff"));
    settings.game_exe = Some(byte_path(&root, b"exe-\xfe.exe"));
    settings.data_folder = Some(byte_path(&root, b"data-\xfd"));
    settings.sound = false;
    settings.controllers = false;
    settings.network = true;
    settings.microphone = true;
    settings.extra_folders = vec![
        ExtraFolder::new(byte_path(&root, b"save-\xfc"), true),
        ExtraFolder::new(root.join("read-only-extra"), false),
    ];
    settings.sandbox_off = true;
    settings.profile = Profile::named("high".to_owned());
    settings
        .profile_switches
        .insert("render_scale".to_owned(), "0.75".to_owned());
    settings.proton = Proton::installed(byte_path(&root, b"proton-\xfb"));
    settings
        .wayland_driver_options
        .insert("driver_option".to_owned(), "1".to_owned());
    settings.hdr = true;
    settings.ntsync = false;
    settings
        .extra_variables
        .insert("EXTRA_VARIABLE".to_owned(), "on".to_owned());
    settings.daily_update_check = false;

    settings.save(&config).expect("save the settings");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(loaded.settings, settings);
}

#[test]
fn a_reader_never_sees_a_half_written_settings_file() {
    let root = scratch("atomic-reader");
    let config = root.join("config");
    let old = marked_settings("old");
    let new = marked_settings("new");
    old.save(&config).expect("write the first settings");

    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            for round in 0..200 {
                let settings = if round % 2 == 0 { &new } else { &old };
                settings.save(&config).expect("save the settings");
            }
            done.store(true, Ordering::Relaxed);
        });
        while !done.load(Ordering::Relaxed) {
            let loaded = Settings::load(&config);
            assert!(
                loaded.unreadable.is_none(),
                "a half-written file was read as unreadable"
            );
            assert!(
                loaded.settings == old || loaded.settings == new,
                "a mixture of the old and the new settings was read"
            );
        }
    });
}

#[test]
fn a_kill_mid_save_leaves_the_old_or_the_new_settings() {
    let root = scratch("killed-save");
    let config = root.join("config");
    let old = marked_settings("old");
    let new = marked_settings("new");
    old.save(&config).expect("write the first settings");

    for round in 0..20 {
        let mut child = Command::new(env::current_exe().expect("path of this test binary"))
            .args(["--exact", "--ignored", "child_saves_alternately"])
            .env("STATE_SETTINGS_FOLDER", &config)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the saving child");
        thread::sleep(Duration::from_millis(1 + (round * 7) % 23));
        let killed = child.kill();
        match &killed {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::InvalidInput => {}
            Err(error) => panic!("round {round}: cannot kill the child: {error}"),
        }
        let output = child.wait_with_output().expect("wait for the child");
        #[cfg(unix)]
        assert_eq!(
            output.status.signal(),
            Some(9),
            "round {round}: the child ended by itself: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        #[cfg(windows)]
        assert!(
            !output.status.success(),
            "round {round}: the child ended by itself: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let loaded = Settings::load(&config);
        assert!(
            loaded.unreadable.is_none(),
            "round {round}: an unreadable file was left behind"
        );
        assert!(
            loaded.settings == old || loaded.settings == new,
            "round {round}: the file holds neither the old nor the new settings"
        );
        assert!(config.join("settings.json").exists());
    }
}

#[test]
#[ignore = "started by another test, which kills it mid-save"]
fn child_saves_alternately() {
    let config =
        PathBuf::from(env::var_os("STATE_SETTINGS_FOLDER").expect("started by another test"));
    let old = marked_settings("old");
    let new = marked_settings("new");
    loop {
        old.save(&config).expect("save the old settings");
        new.save(&config).expect("save the new settings");
    }
}

#[test]
fn an_unreadable_settings_file_is_kept_beside_and_defaults_follow() {
    let root = scratch("unreadable");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let path = folders.config.join("settings.json");
    let broken = "{\"sandbox_off\": true, \"sound\": ";
    fs::write(&path, broken).expect("write the broken settings");

    let state = State::open(folders.clone()).expect("open with the defaults");
    assert_eq!(state.settings(), &Settings::default());
    assert!(
        !state.settings().sandbox_off,
        "the sandbox did not come back on"
    );
    let recovered = state.recovered().expect("the reason and the kept name");
    assert_eq!(
        recovered.kept_as,
        folders.config.join("settings.json.unreadable")
    );
    assert_eq!(
        fs::read(folders.config.join("settings.json.unreadable")).expect("read the kept file"),
        broken.as_bytes()
    );
    assert!(!path.exists(), "the unreadable file stayed in place");
    let reason = recovered.reason.to_string();
    assert!(
        reason.starts_with("the settings file does not hold settings: "),
        "{reason}"
    );
}

#[test]
fn a_settings_file_with_a_wrong_type_or_an_old_version_is_kept_too() {
    let root = scratch("unreadable-kinds");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let path = folders.config.join("settings.json");

    fs::write(&path, "{\"sound\": \"loud\"}").expect("write the wrong type");
    let state = open_retrying(&folders).expect("open");
    assert_eq!(state.settings(), &Settings::default());
    assert!(
        matches!(
            state.recovered().map(|recovered| &recovered.reason),
            Some(Unreadable::Format(_))
        ),
        "{:?}",
        state.recovered()
    );
    assert!(folders.config.join("settings.json.unreadable").exists());
    drop(state);

    fs::write(&path, "{\"version\": 0}").expect("write the old version");
    let state = open_retrying(&folders).expect("open");
    assert_eq!(state.settings(), &Settings::default());
    assert!(
        matches!(
            state.recovered().map(|recovered| &recovered.reason),
            Some(Unreadable::Version(0))
        ),
        "{:?}",
        state.recovered()
    );
    assert!(folders.config.join("settings.json.unreadable.1").exists());
    drop(state);

    fs::write(&path, "").expect("write an empty file");
    let state = open_retrying(&folders).expect("open");
    assert_eq!(state.settings(), &Settings::default());
    assert!(
        matches!(
            state.recovered().map(|recovered| &recovered.reason),
            Some(Unreadable::Format(_))
        ),
        "{:?}",
        state.recovered()
    );
    assert!(folders.config.join("settings.json.unreadable.2").exists());
}

#[test]
fn a_newer_file_keeps_settings_this_launcher_does_not_know() {
    let root = scratch("newer");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let p = stored_path("/p");
    let g = stored_path("/g");
    let newer = serde_json::json!({
        "version": 2,
        "sound": false,
        "profile": {"kind": "named", "name": "high", "source": "measured"},
        "proton": {"kind": "installed", "path": p, "verified": true},
        "future_setting": {"deep": [1, true, "kept"]},
        "extra_folders": [{"path": g, "writable": true, "recursive": true}],
        "private_saves": [{"folder": g, "title": 0, "build": "fast", "future": true}]
    });
    fs::write(config.join("settings.json"), newer.to_string()).expect("write the newer settings");

    let loaded = Settings::load(&config);
    assert!(
        loaded.unreadable.is_none(),
        "a newer file was called unreadable"
    );
    assert!(!loaded.settings.sound);
    match &loaded.settings.profile {
        Profile::Named { name, .. } => assert_eq!(name, "high"),
        Profile::Automatic { .. } | Profile::Unknown { .. } => panic!("the profile is not named"),
    }
    assert!(matches!(
        &loaded.settings.proton,
        Proton::Installed { path, .. } if path == Path::new("/p")
    ));
    assert_eq!(loaded.settings.extra_folders[0].path, Path::new("/g"));
    loaded
        .settings
        .save(&config)
        .expect("save over the newer file");

    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(saved["version"], 2);
    assert_eq!(
        saved["future_setting"],
        serde_json::json!({"deep": [1, true, "kept"]})
    );
    assert_eq!(saved["extra_folders"][0]["recursive"], true);
    assert_eq!(saved["private_saves"][0]["future"], true);
    assert_eq!(saved["private_saves"][0]["build"], "fast");
    assert_eq!(saved["profile"]["source"], "measured");
    assert_eq!(saved["proton"]["verified"], true);
    assert_eq!(saved["proton"]["path"], serde_json::json!(p));
    assert_eq!(saved["sound"], false);

    let with_automatic = r#"{
        "version": 2,
        "profile": {"kind": "automatic", "source": "hardware"},
        "proton": {"kind": "tested", "verified": true}
    }"#;
    fs::write(config.join("settings.json"), with_automatic).expect("write the automatic settings");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    loaded
        .settings
        .save(&config)
        .expect("save the automatic settings");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(saved["profile"]["kind"], "automatic");
    assert_eq!(saved["profile"]["source"], "hardware");
    assert_eq!(saved["proton"]["kind"], "tested");
    assert_eq!(saved["proton"]["verified"], true);
}

#[test]
fn a_number_this_launcher_does_not_know_keeps_every_digit() {
    let root = scratch("newer-number");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let path = config.join("settings.json");
    let number = "39.430133835633676";
    fs::write(
        &path,
        format!("{{\"version\": 2, \"future_setting\": {number}}}"),
    )
    .expect("write the newer settings");

    Settings::load(&config)
        .settings
        .save(&config)
        .expect("save over the newer file");
    let saved = fs::read_to_string(&path).expect("read the saved settings");
    assert!(
        saved.contains(&format!("\"future_setting\": {number}\n")),
        "{saved}"
    );
}

#[test]
fn a_choice_of_an_unknown_kind_is_shown_as_unknown_and_kept() {
    let root = scratch("unknown-kind");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let path = folders.config.join("settings.json");
    let profile = serde_json::json!({"kind": "hardware", "source": {"deep": [1, "kept"]}});
    let proton = serde_json::json!({"kind": "managed", "path": [47, 112]});
    let newer =
        serde_json::json!({"version": 2, "sound": false, "profile": profile, "proton": proton});
    fs::write(&path, newer.to_string()).expect("write the newer settings");

    let mut state = State::open(folders).expect("open the newer settings");
    assert!(state.recovered().is_none(), "{:?}", state.recovered());
    assert!(!state.settings().sound, "the other settings were reset");
    assert!(
        matches!(&state.settings().profile, Profile::Unknown { kind, .. } if kind == "hardware"),
        "{:?}",
        state.settings().profile
    );
    assert!(
        matches!(&state.settings().proton, Proton::Unknown { kind, .. } if kind == "managed"),
        "{:?}",
        state.settings().proton
    );
    state.settings_mut().network = true;
    state.save().expect("save over the newer file");

    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read the saved settings"))
            .expect("parse the saved settings");
    assert_eq!(saved["profile"], profile);
    assert_eq!(saved["proton"], proton);
    assert_eq!(saved["sound"], false);
    assert_eq!(saved["network"], true);
}

#[test]
fn a_choice_that_names_no_kind_or_breaks_a_known_one_is_unreadable() {
    let root = scratch("broken-choice");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    for broken in [
        r#"{"profile": {"kind": "named"}}"#,
        r#"{"profile": {"kind": "named", "name": 5}}"#,
        r#"{"profile": {"name": "high"}}"#,
        r#"{"profile": {"kind": 5}}"#,
        r#"{"profile": "hardware"}"#,
        r#"{"proton": {"kind": "installed"}}"#,
        r#"{"proton": {"kind": "installed", "path": "/p"}}"#,
        r#"{"proton": {"path": [47, 112]}}"#,
        r#"{"proton": null}"#,
    ] {
        fs::write(config.join("settings.json"), broken).expect("write the broken choice");
        let loaded = Settings::load(&config);
        assert!(
            matches!(loaded.unreadable, Some(Unreadable::Format(_))),
            "{broken} was read as {:?}",
            loaded.settings
        );
        assert_eq!(loaded.settings, Settings::default());
    }
}

#[test]
fn back_to_recommended_restores_one_section_and_leaves_the_rest() {
    let root = scratch("sections");
    let changed = all_changed(&root);
    for section in [
        Section::Front,
        Section::Graphics,
        Section::Folders,
        Section::Proton,
        Section::Updates,
        Section::Advanced,
        Section::InterfaceSize,
        Section::StartMaximized,
        Section::Sources,
    ] {
        let mut settings = changed.clone();
        settings.reset(section);
        let mut expected = changed.clone();
        match section {
            Section::Front => {
                expected.sound = true;
                expected.controllers = true;
                expected.network = false;
                expected.microphone = false;
                expected.profile = Profile::automatic();
                expected.profile_switches.clear();
                expected.decided("*");
            }
            Section::Graphics => {
                expected.profile = Profile::automatic();
                expected.profile_switches.clear();
                expected.decided("*");
            }
            Section::Folders => {
                expected.data_folder = None;
                expected.extra_folders.clear();
            }
            Section::Proton => {
                expected.proton = Proton::tested();
                expected.wayland_driver_options.clear();
                expected.hdr = false;
                expected.ntsync = true;
                expected.extra_variables.clear();
            }
            Section::Updates => expected.daily_update_check = true,
            Section::Advanced => {
                expected.sandbox_off = false;
                expected.lists_off = false;
            }
            Section::InterfaceSize => expected.interface_size = 100,
            Section::StartMaximized => expected.start_maximized = false,
            Section::Sources => expected.sources.clear(),
        }
        assert_eq!(settings, expected, "{section:?}");
    }
}

#[test]
fn every_source_part_comes_back_in_order_and_reset_clears_only_sources() {
    let root = scratch("sources-roundtrip");
    let config = root.join("config");
    let mut settings = Settings::default();
    settings.sound = false;
    for (part, address) in [
        (SourcePart::Larp, "https://larp-one.example/file.zip"),
        (SourcePart::Proton, "https://proton.example/file.tar.gz"),
        (SourcePart::Umu, "https://umu.example/file.tar"),
        (SourcePart::Runtime, "https://runtime.example/file.tar.xz"),
        (SourcePart::Sdl3, "https://sdl3.example/file.zip"),
        (SourcePart::D3dCompiler, "https://compiler.example/file.cab"),
    ] {
        settings
            .sources
            .add_address(part, address)
            .expect("an address");
    }
    settings
        .sources
        .add_address(SourcePart::Larp, "https://larp-two.example/file.zip")
        .expect("a second larp address");
    settings
        .sources
        .add_host("https://host-one.example/list/")
        .expect("a list host");
    settings
        .sources
        .add_host("https://host-two.example/list/")
        .expect("a second list host");
    settings
        .own_builds
        .add("https://forge.example/maker/larp", true);
    settings.save(&config).expect("save the settings");

    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(loaded.settings, settings);
    let larp: Vec<&str> = loaded
        .settings
        .sources
        .addresses(SourcePart::Larp)
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        larp,
        vec![
            "https://larp-one.example/file.zip",
            "https://larp-two.example/file.zip"
        ]
    );
    let hosts: Vec<&str> = loaded
        .settings
        .sources
        .hosts()
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        hosts,
        vec![
            "https://host-one.example/list/",
            "https://host-two.example/list/"
        ]
    );
    assert!(
        loaded
            .settings
            .own_builds
            .find_repository("https://forge.example/maker/larp")
            .is_some_and(|entry| entry.confirmed)
    );
    assert!(!loaded.settings.sources.is_recommended());

    let mut reset = loaded.settings.clone();
    reset.reset(Section::Sources);
    assert!(reset.sources.is_recommended());
    assert_eq!(reset.sources, Sources::default());
    assert!(!reset.sound);
}

#[test]
fn removing_a_source_address_or_list_host_removes_only_one_that_is_there_once() {
    let parts = [
        (
            SourcePart::Larp,
            "https://larp-one.example/larp.zip",
            "https://larp-two.example/larp.zip",
        ),
        (
            SourcePart::Proton,
            "https://proton-one.example/proton.tar.gz",
            "https://proton-two.example/proton.tar.gz",
        ),
        (
            SourcePart::Umu,
            "https://umu-one.example/umu.tar",
            "https://umu-two.example/umu.tar",
        ),
        (
            SourcePart::Runtime,
            "https://runtime-one.example/runtime.tar.xz",
            "https://runtime-two.example/runtime.tar.xz",
        ),
        (
            SourcePart::Sdl3,
            "https://sdl3-one.example/sdl3.zip",
            "https://sdl3-two.example/sdl3.zip",
        ),
        (
            SourcePart::D3dCompiler,
            "https://compiler-one.example/compiler.cab",
            "https://compiler-two.example/compiler.cab",
        ),
    ];
    let mut sources = Sources::default();
    for (part, _, _) in parts {
        assert_eq!(
            sources.remove_address(part, "https://absent.example/larp.zip"),
            None
        );
        assert_eq!(sources.addresses(part), &[] as &[String]);
    }
    assert_eq!(sources.remove_host("https://absent.example/list/"), None);
    assert_eq!(sources.hosts(), &[] as &[String]);

    for (part, first, second) in parts {
        sources.add_address(part, first).expect("an address");
        sources.add_address(part, second).expect("a second address");
    }
    sources
        .add_host("https://host-one.example/list/")
        .expect("a first host");
    sources
        .add_host("https://host-two.example/list/")
        .expect("a second host");

    for (part, first, second) in parts {
        let before: Vec<(SourcePart, Vec<String>)> = parts
            .iter()
            .map(|&(other, _, _)| (other, sources.addresses(other).to_vec()))
            .collect();
        assert_eq!(
            sources.remove_address(part, "https://absent.example/larp.zip"),
            None
        );
        assert_eq!(
            sources
                .addresses(part)
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec![first, second],
            "{part:?}"
        );
        assert_eq!(
            sources.remove_address(part, first).as_deref(),
            Some(first),
            "{part:?}"
        );
        assert_eq!(
            sources.remove_address(part, second).as_deref(),
            Some(second),
            "{part:?}"
        );
        assert_eq!(sources.remove_address(part, first), None, "{part:?}");
        assert_eq!(sources.addresses(part), &[] as &[String], "{part:?}");
        for (other, kept) in &before {
            if *other != part {
                assert_eq!(sources.addresses(*other), kept.as_slice(), "{part:?}");
            }
        }
    }

    assert_eq!(sources.remove_host("https://absent.example/list/"), None);
    assert_eq!(
        sources
            .hosts()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec![
            "https://host-one.example/list/",
            "https://host-two.example/list/"
        ]
    );
    assert_eq!(
        sources
            .remove_host("https://host-two.example/list/")
            .as_deref(),
        Some("https://host-two.example/list/")
    );
    assert_eq!(
        sources
            .remove_host("https://host-one.example/list/")
            .as_deref(),
        Some("https://host-one.example/list/")
    );
    assert_eq!(sources.remove_host("https://host-one.example/list/"), None);
    assert_eq!(sources.hosts(), &[] as &[String]);
}

#[test]
fn older_settings_load_with_empty_sources() {
    let root = scratch("sources-older");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    fs::write(
        config.join("settings.json"),
        r#"{"version": 1, "sound": false}"#,
    )
    .expect("write the older settings");

    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert!(!loaded.settings.sound);
    assert_eq!(loaded.settings.sources, Sources::default());
    assert!(loaded.settings.sources.is_recommended());
}

#[test]
fn a_newer_source_field_inside_the_sources_survives_a_save() {
    let root = scratch("sources-newer");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let newer = serde_json::json!({
        "version": 2,
        "sound": false,
        "sources": {
            "larp": ["https://one.example/larp.zip"],
            "future_source": {"deep": [1, "kept"]}
        },
        "future_setting": "kept"
    });
    fs::write(config.join("settings.json"), newer.to_string()).expect("write the newer settings");

    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert!(!loaded.settings.sound);
    assert_eq!(
        loaded
            .settings
            .sources
            .addresses(SourcePart::Larp)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["https://one.example/larp.zip"]
    );
    loaded
        .settings
        .save(&config)
        .expect("save over the newer file");

    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(
        saved["sources"]["future_source"],
        serde_json::json!({"deep": [1, "kept"]})
    );
    assert_eq!(saved["future_setting"], "kept");
    assert_eq!(
        saved["sources"]["larp"],
        serde_json::json!(["https://one.example/larp.zip"])
    );
}

#[test]
fn a_bad_source_value_is_refused_with_its_reason_and_changes_nothing() {
    let mut sources = Sources::default();
    sources
        .add_address(SourcePart::Larp, "https://first.example/larp.zip")
        .expect("an address");
    let before = sources.clone();
    for bad in [
        "http://first.example/larp.zip",
        "https://user@first.example/larp.zip",
        "https://first.example:8443/larp.zip",
    ] {
        let error = sources
            .add_address(SourcePart::Proton, bad)
            .expect_err("a bad address");
        assert_eq!(error, SourceError::Address(bad.to_owned()), "{bad}");
        assert_eq!(sources, before, "{bad}");
    }
    for bad in [
        "http://host.example/list/",
        "https://host.example/list",
        "https://user@host.example/list/",
        "https://host.example:8443/list/",
        "https://host.example/list/?x=/",
    ] {
        let error = sources.add_host(bad).expect_err("a bad host");
        assert_eq!(error, SourceError::Host(bad.to_owned()), "{bad}");
        assert_eq!(sources, before, "{bad}");
    }
    for bad in [
        "http://host.example/maker/repo",
        "https://host.example/maker",
        "https://host.example/maker/repo?x=1",
        "https://user@host.example/maker/repo",
        "https://host.example:8443/maker/repo",
    ] {
        let mut settings = Settings::default();
        assert!(settings.own_builds.add(bad, true).is_none(), "{bad}");
        assert!(settings.own_builds.is_empty(), "{bad}");
    }

    sources
        .add_address(SourcePart::Larp, "https://second.example/larp.zip")
        .expect("a good address after refusals");
    sources
        .add_host("https://host.example/list/")
        .expect("a good host after refusals");
    assert_eq!(
        sources
            .addresses(SourcePart::Larp)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec![
            "https://first.example/larp.zip",
            "https://second.example/larp.zip"
        ]
    );
    assert_eq!(
        sources
            .hosts()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["https://host.example/list/"]
    );
    let mut settings = Settings::default();
    assert_eq!(
        settings
            .own_builds
            .add("https://host.example/maker/repo", true),
        Some("https://host.example/maker/repo".to_owned())
    );
    for good in [
        "https://HOST.example/maker/repo.git",
        "https://host.example/maker/repo/",
    ] {
        assert_eq!(
            settings.own_builds.add(good, false),
            Some("https://host.example/maker/repo".to_owned()),
            "{good}"
        );
        assert!(
            settings
                .own_builds
                .find_repository("https://host.example/maker/repo")
                .expect("the entry")
                .confirmed
        );
    }
}

/// Tangled's and GitFlic's query shapes are list hosts in Sources too; every other query address
/// is refused, and a stored one that is not a list address is skipped.
#[test]
fn the_two_query_shapes_are_list_hosts_in_sources_and_every_near_miss_is_refused() {
    let tangled = "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=";
    let gitflic = "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=";
    let mut sources = Sources::default();
    sources.add_host(tangled).expect("Tangled's query shape");
    sources.add_host(gitflic).expect("GitFlic's query shape");
    assert_eq!(
        sources.hosts().to_vec(),
        vec![tangled.to_owned(), gitflic.to_owned()]
    );
    assert_eq!(
        sources.valid_hosts().collect::<Vec<_>>(),
        vec![tangled, gitflic]
    );
    let before = sources.clone();
    for bad in [
        "https://gitflic.ru.example/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://user@gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://GitFlic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://gitflic.ru/project/uwu%2Fclxdy/sixstar-list/blob/raw?file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=sixstar.json&file=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=#",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=&ref=list",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?ref=list&repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=x",
        "https://one.example/list/?path=file=",
    ] {
        assert_eq!(
            sources.add_host(bad),
            Err(SourceError::Host(bad.to_owned())),
            "{bad}"
        );
        assert_eq!(sources, before, "{bad}");
    }
    let value = serde_json::json!({
        "hosts": [tangled, "https://one.example/?file=", gitflic],
    });
    let stored: Sources = serde_json::from_value(value).expect("stored sources");
    assert_eq!(
        stored.valid_hosts().collect::<Vec<_>>(),
        vec![tangled, gitflic]
    );
}

#[test]
fn refused_sources_cannot_hide_or_reorder_the_displayed_address() {
    let mut sources = Sources::default();
    for code in [
        0x0a, 0x1b, 0x061c, 0x200b, 0x200f, 0x2028, 0x202e, 0x2060, 0x206f, 0xfeff,
    ] {
        let hidden = char::from_u32(code).expect("a Unicode scalar value");
        let bad = format!("https://aa{hidden}bb.example/");
        let safe = "https://aa\u{fffd}bb.example/";
        assert_eq!(
            sources.add_address(SourcePart::Proton, &bad),
            Err(SourceError::Address(safe.to_owned()))
        );
        assert_eq!(
            sources.add_host(&bad),
            Err(SourceError::Host(safe.to_owned()))
        );
        assert_eq!(sources, Sources::default());
    }
}

#[test]
fn a_loopback_http_source_is_refused_and_filtered_in_the_shipped_build() {
    let mut sources = Sources::default();
    let bad_address = "http://127.0.0.1:8080/larp.zip";
    let bad_host = "http://127.0.0.1:8080/";
    let mut settings = Settings::default();
    assert!(
        settings
            .own_builds
            .add("http://127.0.0.1:8080/maker/repo", true)
            .is_none()
    );
    assert_eq!(
        sources.add_address(SourcePart::Larp, bad_address),
        Err(SourceError::Address(bad_address.to_owned()))
    );
    assert_eq!(
        sources.add_host(bad_host),
        Err(SourceError::Host(bad_host.to_owned()))
    );
    assert_eq!(sources, Sources::default());

    let root = scratch("sources-loopback");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let stored = serde_json::json!({
        "version": 2,
        "sources": {
            "larp": [bad_address, "https://good.example/larp.zip"],
            "hosts": [bad_host, "https://good.example/list/"],
            "larp_repository": "http://127.0.0.1:8080/maker/repo"
        }
    });
    fs::write(config.join("settings.json"), stored.to_string())
        .expect("write the stored source settings");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(
        loaded
            .settings
            .sources
            .valid_addresses(SourcePart::Larp)
            .collect::<Vec<_>>(),
        vec!["https://good.example/larp.zip"]
    );
    assert_eq!(
        loaded.settings.sources.valid_hosts().collect::<Vec<_>>(),
        vec!["https://good.example/list/"]
    );
}

#[test]
fn a_local_or_private_repository_link_is_refused_by_the_own_build_entry() {
    for bad in [
        "https://localhost/maker/repo",
        "https://127.0.0.1/maker/repo",
        "https://127.1/maker/repo",
        "https://2130706433/maker/repo",
        "https://0x7f000001/maker/repo",
        "https://10.0.0.5/maker/repo",
        "https://172.16.0.1/maker/repo",
        "https://192.168.1.1/maker/repo",
        "https://169.254.169.254/maker/repo",
        "https://0.0.0.0/maker/repo",
        "https://[::1]/maker/repo",
    ] {
        let mut settings = Settings::default();
        assert_eq!(settings.own_builds.add(bad, true), None, "{bad}");
        assert!(settings.own_builds.is_empty(), "{bad}");
    }
    // An old file's local link is dropped at the first start, and no card is made.
    let root = scratch("sources-local-link");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let stored = serde_json::json!({
        "version": 2,
        "sources": {"larp_repository": "https://192.168.1.1/maker/repo"}
    });
    fs::write(config.join("settings.json"), stored.to_string()).expect("write the stored link");
    let state = State::open(Folders {
        config,
        data: root.join("data"),
    })
    .expect("open");
    assert!(state.settings().own_builds.is_empty());
    assert_eq!(state.settings().build, None);
}

#[test]
fn a_refused_source_is_bounded_sanitized_and_keeps_ordinary_text() {
    let mut settings = Settings::default();
    settings
        .sources
        .add_address(SourcePart::Larp, "https://good.example/larp.zip")
        .expect("an address");
    settings
        .sources
        .add_host("https://good.example/list/")
        .expect("a host");
    let before = settings.clone();

    let length_120 = format!("http://{}", "a".repeat(113));
    let length_121 = format!("http://{}", "a".repeat(114));
    assert_eq!(length_120.chars().count(), 120);
    assert_eq!(length_121.chars().count(), 121);
    let cut = format!("{length_120}...");
    for (bad, safe) in [(&length_120, &length_120), (&length_121, &cut)] {
        assert_eq!(
            settings.sources.add_address(SourcePart::Larp, bad),
            Err(SourceError::Address(safe.clone())),
            "{bad}"
        );
        assert_eq!(
            settings.sources.add_host(bad),
            Err(SourceError::Host(safe.clone())),
            "{bad}"
        );
    }
    assert_eq!(settings, before);

    let wide_120 = format!("http://{}", "\u{e9}".repeat(113));
    let wide_121 = format!("http://{}\u{e9}", "\u{e9}".repeat(113));
    assert_eq!(wide_120.chars().count(), 120);
    assert_eq!(wide_121.chars().count(), 121);
    assert_eq!(
        settings.sources.add_address(SourcePart::Larp, &wide_120),
        Err(SourceError::Address(wide_120.clone()))
    );
    assert_eq!(
        settings.sources.add_address(SourcePart::Larp, &wide_121),
        Err(SourceError::Address(format!("{wide_120}...")))
    );
    assert_eq!(settings, before);

    let near_misses: String = [
        '\u{061b}', '\u{061d}', '\u{200a}', '\u{2010}', '\u{2027}', '\u{202f}', '\u{205f}',
        '\u{2070}', '\u{fefe}', '\u{ff00}', '\u{00a0}',
    ]
    .into_iter()
    .collect();
    let ordinary = format!("http://ca\u{e9}.\u{4e2d}\u{1f680}/{near_misses}");
    assert_eq!(
        settings.sources.add_address(SourcePart::Larp, &ordinary),
        Err(SourceError::Address(ordinary.clone()))
    );
    assert_eq!(
        settings.sources.add_host(&ordinary),
        Err(SourceError::Host(ordinary.clone()))
    );
    assert_eq!(settings, before);

    let hidden_at_120 = format!("http://{}\u{202e}", "b".repeat(112));
    let hidden_at_121 = format!("http://{}\u{202e}\u{200e}", "b".repeat(112));
    assert_eq!(hidden_at_120.chars().count(), 120);
    assert_eq!(hidden_at_121.chars().count(), 121);
    assert_eq!(
        settings
            .sources
            .add_address(SourcePart::Larp, &hidden_at_120),
        Err(SourceError::Address(format!(
            "http://{}\u{fffd}",
            "b".repeat(112)
        )))
    );
    assert_eq!(
        settings
            .sources
            .add_address(SourcePart::Larp, &hidden_at_121),
        Err(SourceError::Address(format!(
            "http://{}\u{fffd}...",
            "b".repeat(112)
        )))
    );
    assert_eq!(settings, before);
}

#[test]
fn a_malformed_stored_source_is_ignored_at_use_and_kept_through_an_unrelated_save() {
    let root = scratch("sources-malformed");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let malformed = serde_json::json!({
        "version": 2,
        "sound": false,
        "sources": {
            "larp": [
                "http://bad.example/larp.zip",
                "https://good.example/larp.zip",
                "https://user@bad.example/larp.zip"
            ],
            "proton": ["ftp://bad.example/proton"],
            "hosts": [
                "http://bad.example/list/",
                "https://good.example/list/",
                "https://bad.example/list"
            ],
            "larp_repository": "not a repository",
            "future_source": 7
        }
    });
    fs::write(config.join("settings.json"), malformed.to_string())
        .expect("write the malformed settings");

    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert!(!loaded.settings.sound);
    assert_eq!(loaded.settings.sources.addresses(SourcePart::Larp).len(), 3);
    assert_eq!(
        loaded
            .settings
            .sources
            .valid_addresses(SourcePart::Larp)
            .collect::<Vec<_>>(),
        vec!["https://good.example/larp.zip"]
    );
    assert_eq!(
        loaded
            .settings
            .sources
            .valid_addresses(SourcePart::Proton)
            .count(),
        0
    );
    assert_eq!(
        loaded.settings.sources.valid_hosts().collect::<Vec<_>>(),
        vec!["https://good.example/list/"]
    );

    let mut settings = loaded.settings;
    settings.network = true;
    settings.save(&config).expect("save an unrelated change");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(
        saved["sources"]["hosts"],
        serde_json::json!([
            "http://bad.example/list/",
            "https://good.example/list/",
            "https://bad.example/list"
        ])
    );
    assert_eq!(
        saved["sources"]["larp"],
        serde_json::json!([
            "http://bad.example/larp.zip",
            "https://good.example/larp.zip",
            "https://user@bad.example/larp.zip"
        ])
    );
    assert_eq!(saved["sources"]["future_source"], 7);
    assert_eq!(saved["network"], true);
}

/// F8: a row shows the usable addresses alone, and removing one removes that address from the
/// stored list however many unusable ones lie before it.
#[test]
fn a_removed_address_is_chosen_by_its_text_not_its_place_among_the_shown_ones() {
    let root = scratch("sources-remove-address");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let stored = serde_json::json!({
        "version": 2,
        "sources": {
            "larp": [
                "http://bad.example/first.zip",
                "https://good.example/one.zip",
                "https://good.example/two.zip"
            ],
            "hosts": [
                "https://bad.example/list",
                "https://good.example/list/",
                "https://other.example/list/"
            ]
        }
    });
    fs::write(config.join("settings.json"), stored.to_string()).expect("write the stored settings");
    let mut sources = Settings::load(&config).settings.sources;
    assert_eq!(
        sources
            .valid_addresses(SourcePart::Larp)
            .collect::<Vec<_>>(),
        vec![
            "https://good.example/one.zip",
            "https://good.example/two.zip"
        ]
    );
    assert_eq!(
        sources
            .remove_address(SourcePart::Larp, "https://good.example/two.zip")
            .as_deref(),
        Some("https://good.example/two.zip")
    );
    assert_eq!(
        sources.addresses(SourcePart::Larp),
        [
            "http://bad.example/first.zip",
            "https://good.example/one.zip"
        ]
    );
    assert_eq!(
        sources
            .remove_host("https://other.example/list/")
            .as_deref(),
        Some("https://other.example/list/")
    );
    assert_eq!(
        sources.hosts(),
        ["https://bad.example/list", "https://good.example/list/"]
    );
}

#[test]
fn a_source_setting_that_cannot_be_saved_leaves_the_stored_settings_as_they_were() {
    let root = scratch("sources-save-fails");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let mut settings = Settings::default();
    settings
        .sources
        .add_address(SourcePart::Larp, "https://one.example/larp.zip")
        .expect("an address");
    settings.save(&config).expect("save the first source");
    let before = fs::read(config.join("settings.json")).expect("read the saved settings");
    settings
        .sources
        .add_host("https://two.example/list/")
        .expect("a host");
    fs::create_dir_all(config.join("settings.json.tmp")).expect("take the temporary name");

    let error = settings.save(&config).expect_err("the save fails");
    assert!(matches!(error, SaveError::Io { .. }), "{error:?}");
    assert_eq!(
        fs::read(config.join("settings.json")).expect("the stored settings"),
        before
    );
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(
        loaded
            .settings
            .sources
            .addresses(SourcePart::Larp)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["https://one.example/larp.zip"]
    );
    assert_eq!(loaded.settings.sources.hosts(), &[] as &[String]);
}

#[test]
fn a_competing_launcher_writes_nothing_with_source_settings_present() {
    let root = scratch("sources-instance");
    let mut settings = Settings::default();
    settings
        .sources
        .add_address(SourcePart::Larp, "https://one.example/larp.zip")
        .expect("an address");
    settings
        .sources
        .add_host("https://one.example/list/")
        .expect("a host");
    let folders = folders_with_game(&root, settings);
    let first = open_judged(&folders).expect("the first launcher opens");
    let before = fs::read(folders.config.join("settings.json")).expect("the settings");

    // A refused open waits out the bounded wait for a closing launcher (2 s).
    let error = State::open(folders.clone()).expect_err("the second launcher is refused");
    assert!(matches!(error, StartError::ConfigInUse { .. }), "{error:?}");
    assert_eq!(
        fs::read(folders.config.join("settings.json")).expect("the settings"),
        before
    );
    let loaded = Settings::load(&folders.config);
    assert!(loaded.unreadable.is_none());
    assert_eq!(loaded.settings.sources.addresses(SourcePart::Larp).len(), 1);
    drop(first);
}

#[test]
fn a_second_launcher_is_told_and_a_killed_one_lets_go() {
    let root = scratch("instance");
    let folders = folders_with_game(&root, Settings::default());
    let first = open_judged(&folders).expect("the first launcher opens");
    let data_before = entries(&folders.data);
    let settings_before = fs::read(folders.config.join("settings.json")).expect("the settings");

    // Each refused open here waits out the bounded wait for a closing launcher (2 s).
    let error = State::open(folders.clone()).expect_err("the second launcher is refused");
    let StartError::ConfigInUse { path } = &error else {
        panic!("not refused as the config folder in use: {error:?}");
    };
    assert_eq!(path, &folders.config);
    assert!(
        error
            .to_string()
            .contains(&folders.config.display().to_string()),
        "{error}"
    );
    assert_eq!(
        entries(&folders.data),
        data_before,
        "the second launcher wrote in the data folder"
    );
    assert_eq!(
        fs::read(folders.config.join("settings.json")).expect("the settings"),
        settings_before,
        "the second launcher wrote the config folder"
    );
    #[cfg(not(target_os = "linux"))]
    assert_eq!(
        entries(&folders.config),
        ["instance.lock", "settings.json"],
        "the second launcher wrote in the config folder beyond its lock"
    );

    // Another config folder shares this data folder; the data claim still refuses it.
    let elsewhere_config = root.join("other-config");
    let elsewhere = Folders {
        config: elsewhere_config.clone(),
        data: folders.data.clone(),
    };
    let error = State::open(elsewhere).expect_err("the shared data folder is refused");
    let StartError::DataInUse { path } = &error else {
        panic!("not refused as the data folder in use: {error:?}");
    };
    assert_eq!(path, &folders.data);
    assert_eq!(
        entries(&folders.data),
        data_before,
        "the launcher with another config folder wrote in the data folder"
    );
    #[cfg(target_os = "linux")]
    assert!(
        !elsewhere_config.exists(),
        "the refused launcher wrote its config folder"
    );
    #[cfg(not(target_os = "linux"))]
    assert_eq!(
        entries(&elsewhere_config),
        ["instance.lock"],
        "the refused launcher wrote in its config folder beyond the claim's lock"
    );

    // The same config folder with another data folder is refused by the config claim.
    let other_data = root.join("data-two");
    let same_config = Folders {
        config: folders.config.clone(),
        data: other_data.clone(),
    };
    let error = State::open(same_config).expect_err("the config folder is in use");
    assert!(matches!(error, StartError::ConfigInUse { .. }), "{error:?}");
    assert!(
        !other_data.exists(),
        "the refused launcher created its data folder"
    );

    drop(first);
    drop(open_judged(&folders).expect("the data folder is free again"));

    let marker = root.join("marker");
    let (child_folders, environment) = environment_of(&root);
    // The child judges its data folder against the stand-in game: on Windows and macOS its folders
    // are not these, so its settings are a copy.
    Settings::load(&folders.config)
        .settings
        .save(&child_folders.config)
        .expect("write the child's settings");
    let mut child = Command::new(env::current_exe().expect("path of this test binary"))
        .args(["--exact", "--ignored", "child_holds_the_data_folder"])
        .envs(environment)
        .env("STATE_MARKER", &marker)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the launcher child");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the child never opened the data folder"
        );
        thread::sleep(Duration::from_millis(10));
    }
    child.kill().expect("kill the launcher child");
    let output = child.wait_with_output().expect("wait for the child");
    #[cfg(unix)]
    assert_eq!(
        output.status.signal(),
        Some(9),
        "the child ended by itself: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    #[cfg(windows)]
    assert!(
        !output.status.success(),
        "the child ended by itself: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    drop(open_judged(&folders).expect("the killed launcher let go"));
}

/// A launcher started while another is closing waits a short, bounded time for the config claim:
/// the new window after Relaunch opens at once instead of on "in use". The refused opens of the
/// other tests here each wait that same bound out (2 s), which is why they take that long.
#[test]
fn a_new_launcher_waits_a_moment_for_the_closing_one_to_let_go() {
    let root = scratch("relaunch-claim");
    let folders = folders(&root);
    let first = State::open(folders.clone()).expect("the first launcher opens");
    let closing = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        drop(first);
    });
    let second = State::open(folders).expect("the new launcher waits for the old one");
    closing.join().expect("the closing launcher");
    assert!(second.settings().game_folder.is_none());
    drop(second);
}

#[test]
fn the_config_claim_survives_the_folder_appearing_mid_run() {
    let root = scratch("claim-stability");
    let folders = folders(&root);
    let first = State::open(folders.clone()).expect("the first launcher opens");
    fs::create_dir_all(&folders.config).expect("create the config folder");

    // A refused open waits out the bounded wait for a closing launcher (2 s).
    let error = State::open(folders).expect_err("the second launcher is refused");
    assert!(matches!(error, StartError::ConfigInUse { .. }), "{error:?}");
    drop(first);
}

#[test]
fn a_second_launcher_leaves_an_unreadable_settings_file_alone() {
    let root = scratch("instance-unreadable");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let first = State::open(folders.clone()).expect("the first launcher opens");
    let path = folders.config.join("settings.json");
    let broken = "{\"sandbox_off\": true, ";
    fs::write(&path, broken).expect("break the settings while the launcher runs");

    // A refused open waits out the bounded wait for a closing launcher (2 s).
    let error = State::open(folders.clone()).expect_err("the second launcher is refused");
    assert!(matches!(error, StartError::ConfigInUse { .. }), "{error:?}");
    assert_eq!(
        fs::read(&path).expect("read the settings"),
        broken.as_bytes(),
        "the refused launcher rewrote the settings"
    );
    assert!(
        !folders.config.join("settings.json.unreadable").exists(),
        "the refused launcher moved the settings aside"
    );
    drop(first);
}

#[test]
fn a_start_refused_by_the_data_claim_leaves_the_unreadable_settings_alone() {
    let root = scratch("data-claim-unreadable");
    let folders = folders_with_game(&root, Settings::default());
    let data = folders.data.clone();
    let first = open_judged(&folders).expect("the first launcher opens");

    let other_config = root.join("other-config");
    fs::create_dir_all(&other_config).expect("create the other config folder");
    let path = other_config.join("settings.json");
    let broken = "{\"sound\": ";
    fs::write(&path, broken).expect("break the other settings");
    let other = Folders {
        config: other_config.clone(),
        data,
    };
    let error = State::open(other).expect_err("the shared data folder is refused");
    assert!(matches!(error, StartError::DataInUse { .. }), "{error:?}");
    assert_eq!(
        fs::read(&path).expect("read the settings"),
        broken.as_bytes(),
        "the refused launcher rewrote the settings"
    );
    assert!(
        !other_config.join("settings.json.unreadable").exists(),
        "the refused launcher moved the settings aside"
    );
    drop(first);
}

#[test]
fn a_second_process_sharing_the_config_folder_is_refused() {
    let root = scratch("claim-process");
    let marker = root.join("marker");
    let (child_folders, environment) = environment_of(&root);
    let mut child = Command::new(env::current_exe().expect("path of this test binary"))
        .args(["--exact", "--ignored", "child_holds_the_config_folder"])
        .envs(environment)
        .env("STATE_MARKER", &marker)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the launcher child");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the child never opened the config folder"
        );
        thread::sleep(Duration::from_millis(10));
    }

    let folders = Folders {
        config: child_folders.config,
        data: root.join("parent-data"),
    };
    // A refused open waits out the bounded wait for a closing launcher (2 s); the child is running.
    let error = State::open(folders.clone()).expect_err("the config folder is in use");
    assert!(matches!(error, StartError::ConfigInUse { .. }), "{error:?}");
    assert!(
        !folders.data.exists(),
        "the refused launcher created its data folder"
    );

    child.kill().expect("kill the launcher child");
    let output = child.wait_with_output().expect("wait for the child");
    #[cfg(unix)]
    assert_eq!(
        output.status.signal(),
        Some(9),
        "the child ended by itself: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    #[cfg(windows)]
    assert!(
        !output.status.success(),
        "the child ended by itself: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "started by another test, which kills it"]
fn child_holds_the_data_folder() {
    let folders = Folders::from_environment().expect("the test set the folders");
    let state = open_judged(&folders).expect("open the data folder");
    let marker = PathBuf::from(env::var_os("STATE_MARKER").expect("started by another test"));
    fs::write(&marker, "held").expect("write the marker");
    thread::sleep(Duration::from_secs(60));
    drop(state);
}

#[test]
#[ignore = "started by another test, which kills it"]
fn child_holds_the_config_folder() {
    let folders = Folders::from_environment().expect("the test set the folders");
    let state = State::open(folders).expect("open the folders");
    let marker = PathBuf::from(env::var_os("STATE_MARKER").expect("started by another test"));
    fs::write(&marker, "held").expect("write the marker");
    thread::sleep(Duration::from_secs(60));
    drop(state);
}

#[test]
fn a_data_folder_inside_the_game_folder_is_refused() {
    let root = scratch("inside-game");
    let game = root.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let inside = game.join("launcher-data");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.data_folder = Some(inside.clone());
    let folders = folders_holding(&root, &settings);

    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::InsideGameFolder { data, game: named })) => {
            assert_eq!(data, inside);
            assert_eq!(named, game);
        }
        other => panic!("not refused as inside the game folder: {other:?}"),
    }
    assert!(!inside.exists(), "the refused data folder was created");

    let spelled = game.join("missing/../launcher-data");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.data_folder = Some(spelled);
    settings
        .save(&folders.config)
        .expect("save the spelled settings");
    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::InsideGameFolder { .. })) => {}
        other => panic!("a `..` into the game folder was not refused: {other:?}"),
    }
    assert!(!game.join("launcher-data").exists());
}

/// While the game folder is not chosen, nothing is judged, so nothing is claimed or made.
#[test]
fn a_data_folder_beside_the_exe_without_a_game_folder_is_never_made() {
    let root = scratch("exe-only");
    let game = root.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let exe = game.join("game.exe");
    fs::write(&exe, "MZ").expect("write the exe");
    let inside = game.join("launcher-data");
    let mut settings = Settings::default();
    settings.game_exe = Some(exe);
    settings.data_folder = Some(inside.clone());
    let folders = folders_holding(&root, &settings);

    match open_judged(&folders) {
        Err(StartError::GameNotChosen) => {}
        other => panic!("a data folder was judged without a game folder: {other:?}"),
    }
    assert!(!inside.exists(), "the data folder was created");
}

#[test]
fn a_data_folder_inside_a_game_folder_with_a_relative_name_is_refused() {
    let root = scratch("relative-game");
    let game = root.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let here = env::current_dir().expect("the current folder");
    let up: PathBuf = here.components().skip(1).map(|_| "..").collect();
    let relative = up.join(
        game.strip_prefix(game.ancestors().last().expect("an absolute test folder"))
            .expect("an absolute test folder"),
    );
    let mut settings = Settings::default();
    settings.game_exe = Some(relative.join("game.exe"));
    settings.game_folder = Some(relative);
    settings.data_folder = Some(game.join("launcher-data"));
    let folders = folders_holding(&root, &settings);

    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::InsideGameFolder { .. })) => {}
        other => panic!("not refused as inside the game folder: {other:?}"),
    }
    assert!(!game.join("launcher-data").exists());
}

#[test]
fn a_data_folder_spelled_out_of_the_game_folder_writes_nothing_in_it() {
    let root = scratch("spelled-game");
    let game = root.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.data_folder = Some(game.join("missing/../../data-out"));
    let folders = folders_holding(&root, &settings);

    let (state, _data) =
        open_judged(&folders).expect("the data folder resolves outside the game folder");
    assert_eq!(state.data_folder(), root.join("data-out"));
    assert!(
        !game.join("missing").exists(),
        "the launcher wrote inside the game folder"
    );
}

// A link needs a privilege Windows gives no normal program, so the case cannot be built there.
#[cfg(unix)]
#[test]
fn a_data_folder_linked_into_the_game_folder_is_refused() {
    let root = scratch("linked-game");
    let game = root.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let link = root.join("link");
    symlink(&game, &link).expect("link the game folder");
    let linked = link.join("launcher-data");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.data_folder = Some(linked);
    let folders = folders_holding(&root, &settings);

    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::InsideGameFolder { .. })) => {}
        other => panic!("a link into the game folder was not refused: {other:?}"),
    }
    assert!(!game.join("launcher-data").exists());
}

#[test]
fn a_data_folder_that_contains_the_game_folder_is_refused() {
    let root = scratch("contains-game");
    let data = root.join("data");
    let game = data.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.data_folder = Some(data.clone());
    let folders = folders_holding(&root, &settings);

    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::ContainsGameFolder {
            data: named,
            game: named_game,
        })) => {
            assert_eq!(named, data);
            assert_eq!(named_game, game);
        }
        other => panic!("not refused as containing the game folder: {other:?}"),
    }
    assert!(
        !data.join("instance.lock").exists(),
        "the refused data folder got a lock file"
    );
}

#[test]
fn the_game_folder_as_the_data_folder_is_refused() {
    let root = scratch("same-game");
    let game = root.join("game");
    fs::create_dir_all(&game).expect("create the game folder");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.data_folder = Some(game.clone());
    let folders = folders_holding(&root, &settings);

    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::IsGameFolder { path })) => {
            assert_eq!(path, game);
        }
        other => panic!("not refused as the game folder: {other:?}"),
    }
    assert!(!game.join("instance.lock").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_data_folder_with_a_colon_in_its_path_is_refused() {
    let root = scratch("colon-data");
    let data = root.join("disk/a:b");
    fs::create_dir_all(&data).expect("create the data folder");
    let mut settings = Settings::default();
    settings.data_folder = Some(data.clone());
    let folders = folders_with_game(&root, settings);

    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::Colon { path })) => {
            assert_eq!(path, data);
        }
        other => panic!("a data folder with a colon was not refused: {other:?}"),
    }
    assert!(
        entries(&data).is_empty(),
        "the refused data folder was written in"
    );

    // A link whose target holds the colon is refused too, naming the target.
    let link = root.join("shots");
    symlink(&data, &link).expect("link the data folder");
    let mut settings = Settings::default();
    settings.data_folder = Some(link);
    let folders = folders_with_game(&root, settings);
    match open_judged(&folders) {
        Err(StartError::DataFolder(DataFolderError::Colon { path })) => {
            assert_eq!(path, data);
        }
        other => panic!("a linked data folder with a colon was not refused: {other:?}"),
    }
}

// A read-only folder is made with Unix modes; Windows gives a folder no mode that stops writes.
#[cfg(unix)]
#[test]
fn a_data_folder_that_cannot_be_written_is_refused() {
    let root = scratch("read-only-data");
    let data = root.join("data");
    fs::create_dir_all(&data).expect("create the data folder");
    fs::set_permissions(&data, fs::Permissions::from_mode(0o555)).expect("take the write bit");
    let mut settings = Settings::default();
    settings.data_folder = Some(data.clone());
    let folders = folders_with_game(&root, settings);

    let result = open_judged(&folders);
    fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).expect("give the write bit back");
    match result {
        Err(StartError::DataFolder(DataFolderError::NotWritable { path })) => {
            assert_eq!(path, data);
        }
        other => panic!("a read-only data folder was not refused: {other:?}"),
    }
    assert!(
        entries(&data).is_empty(),
        "the refused data folder was written in"
    );
}

// A read-only folder is made with Unix modes; Windows gives a folder no mode that stops writes.
#[cfg(unix)]
#[test]
fn a_data_folder_made_read_only_after_a_run_is_refused() {
    let root = scratch("read-only-after-a-run");
    let folders = folders_with_game(&root, Settings::default());
    drop(open_judged(&folders).expect("the first run opens"));
    let data = folders.data.clone();
    fs::set_permissions(&data, fs::Permissions::from_mode(0o555)).expect("take the write bit");

    let result = open_judged(&folders);
    fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).expect("give the write bit back");
    match result {
        Err(StartError::DataFolder(DataFolderError::NotWritable { path })) => {
            assert_eq!(path, data);
        }
        other => panic!("a claimed data folder without its write bit was not refused: {other:?}"),
    }
    drop(open_judged(&folders).expect("the data folder takes files again"));
    assert_eq!(entries(&data), ["instance.lock"]);
}

// A read-only folder is made with Unix modes; Windows gives a folder no mode that stops writes.
#[cfg(unix)]
#[test]
fn a_log_folder_that_takes_no_new_file_is_refused() {
    let root = scratch("read-only-logs");
    let folders = folders_with_game(&root, Settings::default());
    let logs = folders.data.join("logs");
    fs::create_dir_all(&logs).expect("create the log folder");
    fs::set_permissions(&logs, fs::Permissions::from_mode(0o555)).expect("take the write bit");

    let unclaimed = open_judged(&folders).map(drop);
    let left_behind = entries(&folders.data);
    fs::write(folders.data.join("instance.lock"), "").expect("leave an earlier run's lock file");
    let claimed = open_judged(&folders).map(drop);
    fs::set_permissions(&logs, fs::Permissions::from_mode(0o755)).expect("give the write bit back");

    for result in [unclaimed, claimed] {
        match result {
            Err(StartError::DataFolder(DataFolderError::NotWritable { path })) => {
                assert_eq!(path, logs);
            }
            other => panic!("a read-only log folder was not refused: {other:?}"),
        }
    }
    assert_eq!(
        left_behind,
        ["logs"],
        "the refused data folder was written in"
    );
    drop(open_judged(&folders).expect("the log folder takes files again"));
    assert_eq!(entries(&logs), [""; 0], "the check left a file behind");
}

#[test]
fn something_else_in_the_place_of_the_log_folder_is_refused() {
    let root = scratch("no-log-folder");
    let folders = folders_with_game(&root, Settings::default());
    fs::create_dir_all(&folders.data).expect("create the data folder");
    let logs = folders.data.join("logs");

    fs::write(&logs, "not a folder").expect("write a file where the log folder should be");
    let file = open_judged(&folders).map(drop);
    let match_refused = |result: Result<(), StartError>| match result {
        Err(StartError::DataFolder(DataFolderError::Io { path, .. })) => {
            assert_eq!(path, logs);
        }
        other => panic!("a start without a log folder was not refused: {other:?}"),
    };
    match_refused(file);

    // A link needs a privilege Windows gives no normal program, so the dangling form is Unix's.
    #[cfg(unix)]
    {
        fs::remove_file(&logs).expect("remove the file");
        symlink(root.join("missing"), &logs).expect("link to a missing folder");
        let dangling = open_judged(&folders).map(drop);
        match_refused(dangling);
    }
}

/// C3-q: a data folder whose claim failed was never used: its record is put back, so once what
/// stood in its way is gone, the same folder is judged and claimed anew.
#[test]
fn a_data_folder_whose_claim_failed_is_not_recorded_as_used() {
    let root = scratch("failed-claim");
    let chosen = root.join("chosen");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    fs::create_dir_all(&chosen).expect("create the chosen data folder");
    let logs = chosen.join("logs");
    fs::write(&logs, "not a folder").expect("write a file where the log folder goes");

    match open_judged(&folders).map(drop) {
        Err(StartError::DataFolder(DataFolderError::Io { path, .. })) => assert_eq!(path, logs),
        other => panic!("the claim should have failed at the log folder: {other:?}"),
    }
    fs::remove_file(&logs).expect("take the file away");
    let (state, data) = open_judged(&folders).expect("judge the folder again");
    assert_eq!(data.path(), chosen);
    assert_eq!(state.data_folder(), chosen);
    drop(data);
    drop(state);
    assert_eq!(entries(&chosen), ["instance.lock"]);
}

#[test]
fn the_write_check_steps_around_names_that_are_taken() {
    let root = scratch("write-check");
    let folders = folders_with_game(&root, Settings::default());
    let logs = folders.data.join("logs");
    fs::create_dir_all(&logs).expect("create the log folder");
    let precious = root.join("precious");
    fs::write(&precious, "a person's file").expect("write the person's file");
    // The link that would be followed if the name were opened needs a privilege Windows gives no
    // normal program; a folder takes the name there all the same.
    #[cfg(unix)]
    symlink(&precious, logs.join(".write-check-0")).expect("link to the person's file");
    #[cfg(windows)]
    fs::create_dir_all(logs.join(".write-check-0")).expect("take the first name");
    fs::create_dir_all(logs.join(".write-check-1")).expect("create a folder with the next name");
    fs::write(folders.data.join(".write-check-0"), "kept").expect("write a file with the name");

    drop(open_judged(&folders).expect("open beside the taken names"));
    #[cfg(unix)]
    assert_eq!(
        fs::read_to_string(&precious).expect("read the person's file"),
        "a person's file"
    );
    assert_eq!(entries(&logs), [".write-check-0", ".write-check-1"]);
    assert_eq!(
        fs::read_to_string(folders.data.join(".write-check-0")).expect("read the taken name"),
        "kept"
    );
    assert_eq!(
        entries(&folders.data),
        [".write-check-0", "instance.lock", "logs"]
    );
}

#[test]
fn a_data_folder_that_overlaps_the_config_folder_is_refused() {
    let root = scratch("overlaps-config");
    let config = root.join("config-home/sixstar");
    #[cfg(unix)]
    let link = root.join("link");
    #[cfg(unix)]
    symlink(root.join("config-home"), &link).expect("link the config home");

    for data in [
        config.clone(),
        config.join("data"),
        config.join("missing/../data"),
        root.join("config-home"),
        root.clone(),
        #[cfg(unix)]
        link.join("sixstar"),
    ] {
        let folders = Folders {
            config: config.clone(),
            data: data.clone(),
        };
        // On Windows and macOS the config claim is a lock file in the folder, so the folder comes
        // into being with the claim and the absent case cannot be observed.
        #[cfg(target_os = "linux")]
        let exists_cases = [false, true];
        #[cfg(not(target_os = "linux"))]
        let exists_cases = [true];
        for config_exists in exists_cases {
            if config_exists {
                fs::create_dir_all(&config).expect("create the config folder");
            } else if config.exists() {
                fs::remove_dir(&config).expect("remove the empty config folder");
            }
            match open_retrying(&folders) {
                Err(StartError::DataFolder(DataFolderError::OverlapsConfigFolder {
                    config: named,
                    ..
                })) => assert_eq!(named, config),
                other => panic!(
                    "the data folder {} was not refused: {other:?}",
                    data.display()
                ),
            }
            #[cfg(target_os = "linux")]
            {
                assert_eq!(config.exists(), config_exists, "{}", data.display());
                if config_exists {
                    assert_eq!(entries(&config), [""; 0], "{}", data.display());
                }
            }
            #[cfg(not(target_os = "linux"))]
            assert_eq!(entries(&config), ["instance.lock"], "{}", data.display());
            // On Windows and macOS the config claim's own lock is `instance.lock` in the config
            // folder; the entries check above covers that same path, also through a link.
            let same_folder = data == config
                || fs::canonicalize(&data)
                    .ok()
                    .zip(fs::canonicalize(&config).ok())
                    .is_some_and(|(data, config)| data == config);
            if !same_folder {
                assert!(!data.join("instance.lock").exists(), "{}", data.display());
            }
        }
    }

    let beside = Folders {
        config,
        data: root.join("config-home/sixstar-data"),
    };
    drop(open_when_free(&beside));
}

// A link needs a privilege Windows gives no normal program, so the case cannot be built there.
#[cfg(unix)]
#[test]
fn a_config_folder_that_links_into_the_data_folder_is_refused() {
    let root = scratch("linked-config");
    let folders = folders(&root);
    let real = folders.data.join("settings");
    fs::create_dir_all(&real).expect("create a folder in the data folder");
    fs::create_dir_all(root.join("config-home")).expect("create the config home");
    symlink(&real, &folders.config).expect("link the config folder");

    match State::open(folders.clone()) {
        Err(StartError::DataFolder(DataFolderError::OverlapsConfigFolder { .. })) => {}
        other => panic!("a config folder inside the data folder was not refused: {other:?}"),
    }
    assert_eq!(entries(&folders.data), ["settings"]);
}

#[test]
fn a_chosen_data_folder_around_the_config_folder_is_refused() {
    let root = scratch("chosen-around-config");
    let mut settings = Settings::default();
    settings.data_folder = Some(root.join("config-home"));
    let folders = folders_holding(&root, &settings);

    match State::open(folders.clone()) {
        Err(StartError::DataFolder(DataFolderError::OverlapsConfigFolder { data, config })) => {
            assert_eq!(data, root.join("config-home"));
            assert_eq!(config, folders.config);
        }
        other => panic!("a data folder around the config folder was not refused: {other:?}"),
    }
    assert_eq!(entries(&root.join("config-home")), ["sixstar"]);
}

#[test]
fn a_relative_data_folder_is_refused() {
    let root = scratch("relative-data");
    let mut settings = Settings::default();
    settings.data_folder = Some(PathBuf::from("relative/data"));
    let folders = folders_holding(&root, &settings);

    match State::open(folders) {
        Err(StartError::DataFolder(DataFolderError::NotAbsolute { path })) => {
            assert_eq!(path, Path::new("relative/data"));
        }
        other => panic!("a relative data folder was not refused: {other:?}"),
    }
}

#[test]
fn a_relative_data_folder_that_exists_is_still_refused() {
    let root = scratch("relative-existing");
    let config = root.join("config");
    let cwd = root.join("cwd");
    fs::create_dir_all(cwd.join("relative-data")).expect("create the relative data folder");
    let mut settings = Settings::default();
    settings.data_folder = Some(PathBuf::from("relative-data"));
    settings.save(&config).expect("save the settings");

    let child = Command::new(env::current_exe().expect("path of this test binary"))
        .args(["--exact", "--ignored", "child_opens_a_relative_data_folder"])
        .current_dir(&cwd)
        .env("STATE_CONFIG", &config)
        .env("STATE_DEFAULT_DATA", root.join("default-data"))
        .output()
        .expect("start the child");
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(
        !cwd.join("relative-data/instance.lock").exists(),
        "the relative data folder was used"
    );
}

#[test]
#[ignore = "started by another test with its own cwd"]
fn child_opens_a_relative_data_folder() {
    let config = PathBuf::from(env::var_os("STATE_CONFIG").expect("the test set the config"));
    let data = PathBuf::from(env::var_os("STATE_DEFAULT_DATA").expect("the test set the data"));
    let error = State::open(Folders { config, data })
        .expect_err("a relative data folder that exists must be refused");
    assert!(
        matches!(
            error,
            StartError::DataFolder(DataFolderError::NotAbsolute { .. })
        ),
        "{error:?}"
    );
}

#[test]
fn a_data_folder_that_is_a_file_is_refused() {
    let root = scratch("file-data");
    let data = root.join("data");
    fs::write(&data, "not a folder").expect("write a file where the folder should be");
    let mut settings = Settings::default();
    settings.data_folder = Some(data.clone());
    let folders = folders_holding(&root, &settings);

    match State::open(folders) {
        Err(StartError::DataFolder(DataFolderError::NotAFolder { path })) => {
            assert_eq!(path, data);
        }
        other => panic!("a file as the data folder was not refused: {other:?}"),
    }
}

#[test]
fn a_usable_data_folder_is_created_and_claimed() {
    let root = scratch("usable-data");
    let data = root.join("data");
    let mut settings = Settings::default();
    settings.data_folder = Some(data.clone());
    let folders = folders_with_game(&root, settings);

    let (state, _data) = open_judged(&folders).expect("open a usable data folder");
    assert_eq!(state.data_folder(), data);
    assert_eq!(entries(&data), ["instance.lock"]);
}

#[test]
fn a_chosen_data_folder_is_used_at_the_next_start() {
    let root = scratch("chosen-data");
    let chosen = root.join("chosen");
    let mut settings = Settings::default();
    settings.data_folder = Some(chosen.clone());
    let folders = folders_with_game(&root, settings);

    let (state, _data) = open_judged(&folders).expect("open the chosen data folder");
    assert_eq!(state.data_folder(), chosen);
    assert!(chosen.join("instance.lock").exists());
    assert!(
        !folders.data.exists(),
        "the default data folder was created anyway"
    );
}

/// Every entry below `root`, with its kind and size, so that any change in the tree shows.
fn tree(root: &Path) -> Vec<(PathBuf, &'static str, u64)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let entry = entry.expect("an entry");
            let metadata = fs::symlink_metadata(entry.path()).expect("the entry's metadata");
            let kind = if metadata.is_dir() {
                folders.push(entry.path());
                "folder"
            } else if metadata.is_symlink() {
                "link"
            } else {
                "file"
            };
            let size = if metadata.is_dir() { 0 } else { metadata.len() };
            found.push((entry.path(), kind, size));
        }
    }
    found.sort();
    found
}

/// Where a data folder can lie against the two game paths, `game/` with `game/game.exe` in it and
/// `loose.exe` beside it, each with the error its judgement gives.
fn places_around_the_game(root: &Path) -> Vec<(&'static str, PathBuf, PathBuf, PathBuf)> {
    let game = root.join("disk/game");
    let exe = game.join("game.exe");
    let loose = root.join("disk/loose/loose.exe");
    fs::create_dir_all(&game).expect("make the game folder");
    fs::create_dir_all(loose.parent().expect("its folder")).expect("make the loose exe's folder");
    fs::write(&exe, b"MZ").expect("write the exe");
    fs::write(&loose, b"MZ").expect("write the loose exe");
    vec![
        (
            "at the game folder",
            game.clone(),
            game.clone(),
            exe.clone(),
        ),
        (
            "inside the game folder",
            game.join("data"),
            game.clone(),
            exe,
        ),
        (
            "around the game folder",
            root.join("disk"),
            game.clone(),
            loose.clone(),
        ),
        ("at the exe", loose.clone(), game.clone(), loose.clone()),
        (
            "inside the exe's place",
            loose.join("data"),
            game.clone(),
            loose.clone(),
        ),
        (
            "around the exe alone",
            root.join("disk/loose"),
            game.clone(),
            loose.clone(),
        ),
    ]
}

/// Before both game paths are chosen, a data folder at, in or around the one that is chosen gets
/// nothing written, and one that lies apart is not even made: only the judgement of both claims.
#[test]
fn no_data_folder_is_written_before_both_game_paths_are_chosen() {
    let root = scratch("gate-slots");
    for (place, data, game, exe) in places_around_the_game(&root) {
        for (slots, folder, chosen_exe) in [
            ("none", None, None),
            ("the folder alone", Some(game), None),
            ("the exe alone", None, Some(exe)),
        ] {
            let config = root.join("config");
            let mut settings = Settings::default();
            settings.data_folder = Some(data.clone());
            settings.game_folder = folder;
            settings.game_exe = chosen_exe;
            settings.save(&config).expect("keep the settings");
            let before = tree(&root.join("disk"));
            let folders = Folders {
                config,
                data: root.join("default"),
            };
            let result = State::open(folders).and_then(|mut state| state.judge().map(drop));
            assert!(result.is_err(), "{place} with {slots}: judged {result:?}");
            assert_eq!(tree(&root.join("disk")), before, "{place} with {slots}");
        }
    }
    // Apart from both paths, with one of them missing, the folder is not made either.
    let apart = root.join("apart");
    let mut settings = with_game(&root, Settings::default());
    settings.game_exe = None;
    settings.data_folder = Some(apart.clone());
    let folders = folders_holding(&root, &settings);
    let mut state = State::open(folders).expect("open with the folder alone");
    assert!(matches!(state.judge(), Err(StartError::GameNotChosen)));
    state.save().expect("save before the claim");
    assert!(
        !apart.exists(),
        "the data folder was made before the judgement"
    );
}

/// With both paths chosen, a data folder at, in or around either one, each judged on its own, is
/// refused and left as it was; an exe inside the data folder is refused while the game folder lies
/// elsewhere.
#[test]
fn a_data_folder_at_in_or_around_either_game_path_is_refused_untouched() {
    let root = scratch("gate-places");
    let refused = |error: &StartError| match error {
        StartError::DataFolder(error) => Some(match error {
            DataFolderError::IsGameFolder { .. } => "is the game folder",
            DataFolderError::InsideGameFolder { .. } => "inside the game folder",
            DataFolderError::ContainsGameFolder { .. } => "contains the game folder",
            DataFolderError::InsideGameExe { .. } => "in the exe's place",
            DataFolderError::ContainsGameExe { .. } => "contains the exe",
            DataFolderError::NotAFolder { .. } => "a file",
            _ => return None,
        }),
        _ => None,
    };
    let expected = [
        "is the game folder",
        "inside the game folder",
        "contains the game folder",
        "in the exe's place",
        "in the exe's place",
        "contains the exe",
    ];
    for ((place, data, game, exe), expected) in
        places_around_the_game(&root).into_iter().zip(expected)
    {
        let config = root.join("config");
        let mut settings = Settings::default();
        settings.data_folder = Some(data);
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        settings.save(&config).expect("keep the settings");
        let before = tree(&root.join("disk"));
        let folders = Folders {
            config,
            data: root.join("default"),
        };
        let error = State::open(folders)
            .and_then(|mut state| state.judge().map(drop))
            .expect_err(place);
        assert_eq!(refused(&error), Some(expected), "{place}: {error:?}");
        assert_eq!(tree(&root.join("disk")), before, "{place}");
    }

    // The same exe in a data folder that lies apart from the game folder.
    let data = root.join("disk/loose");
    let mut settings = Settings::default();
    settings.data_folder = Some(data.clone());
    settings.game_folder = Some(root.join("disk/game"));
    settings.game_exe = Some(data.join("loose.exe"));
    let config = root.join("config");
    settings.save(&config).expect("keep the settings");
    let before = tree(&data);
    let error = State::open(Folders {
        config,
        data: root.join("default"),
    })
    .and_then(|mut state| state.judge().map(drop))
    .expect_err("the exe lies in the data folder");
    assert_eq!(refused(&error), Some("contains the exe"), "{error:?}");
    assert_eq!(tree(&data), before);
}

/// The positive control of the two tests above: apart from both paths, the judgement claims.
#[test]
fn a_data_folder_apart_from_both_game_paths_is_claimed_once_judged() {
    let root = scratch("gate-apart");
    let (state, data) = judged_data(&root);
    assert_eq!(data.path(), root.join("data"));
    assert_eq!(entries(&root.join("data")), ["instance.lock"]);
    assert!(state.is_claimed());
}

/// What the settings file holds on disk is what the launcher holds, and every data folder a
/// launcher claimed stays recorded through a change and a return: none that is gone is made anew.
#[test]
fn the_record_of_used_data_folders_stays_right_through_claim_change_and_return() {
    let root = scratch("used-record");
    let first = root.join("drive/first");
    let second = root.join("second");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(first.clone());
    let folders = folders_holding(&root, &settings);

    let (mut state, data) = open_judged(&folders).expect("claim the first");
    assert_eq!(*state.settings(), Settings::load(&folders.config).settings);
    drop(data);
    state.settings_mut().data_folder = Some(second.clone());
    state.save().expect("save the change");
    assert_eq!(*state.settings(), Settings::load(&folders.config).settings);
    drop(state);

    let (state, data) = open_judged(&folders).expect("claim the second");
    assert_eq!(*state.settings(), Settings::load(&folders.config).settings);
    drop((state, data));

    // Back to the first, whose drive is gone now: it is refused, not made anew.
    let mut back = Settings::load(&folders.config).settings;
    back.data_folder = Some(first.clone());
    back.save(&folders.config).expect("choose the first again");
    fs::remove_dir_all(root.join("drive")).expect("unplug the drive");
    refused_as_gone(State::open(folders.clone()), &first);
    assert!(
        !root.join("drive").exists(),
        "the first data folder was made anew"
    );

    // The second is still known as used too.
    let mut again = Settings::load(&folders.config).settings;
    again.data_folder = Some(second.clone());
    again
        .save(&folders.config)
        .expect("choose the second again");
    fs::remove_dir_all(&second).expect("remove the second");
    refused_as_gone(State::open(folders), &second);
    assert!(!second.exists(), "the second data folder was made anew");
}

/// A judgement that keeps the settings claims the folder and leaves the settings file byte for
/// byte as it was, as a bench run's does.
#[test]
fn a_judgement_that_keeps_the_settings_claims_the_folder_and_leaves_its_bytes() {
    let root = scratch("keeping-settings");
    let chosen = root.join("chosen");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    drop(open_judged(&folders).expect("record the chosen folder on a normal start"));
    let file = folders.config.join("settings.json");
    let before = fs::read(&file).expect("read the settings file");
    let mut state = open_retrying(&folders).expect("open");
    let data = state
        .judge_keeping_settings()
        .expect("judge keeping the settings");
    assert_eq!(data.path(), chosen);
    assert!(state.is_claimed());
    assert_eq!(entries(&chosen), ["instance.lock"]);
    drop(data);
    drop(state);
    assert_eq!(
        fs::read(&file).expect("read the settings file again"),
        before
    );
}

/// A bench judgement refuses a chosen folder normal play never recorded, before claiming or
/// writing into it: a new, an empty and a populated folder, one holding a lock file too, stay as
/// they were and the settings file stays byte for byte.
#[test]
fn a_bench_judgement_refuses_a_chosen_folder_normal_play_never_used() {
    type Files = Option<Vec<(&'static str, &'static str)>>;
    let cases: [(&str, Files); 3] = [
        ("new", None),
        ("empty", Some(Vec::new())),
        (
            "populated",
            Some(vec![
                ("notes.txt", "a person's file"),
                ("instance.lock", ""),
            ]),
        ),
    ];
    for (name, files) in cases {
        let root = scratch(&format!("keeping-refused-{name}"));
        let chosen = root.join("chosen");
        if let Some(files) = files {
            fs::create_dir_all(&chosen).expect("make the chosen folder");
            for (file, content) in files {
                fs::write(chosen.join(file), content).expect("write a file in the chosen folder");
            }
        }
        let mut settings = with_game(&root, Settings::default());
        settings.data_folder = Some(chosen.clone());
        let folders = folders_holding(&root, &settings);
        let file = folders.config.join("settings.json");
        let before = fs::read(&file).expect("read the settings file");
        let before_tree = chosen.exists().then(|| tree(&chosen));
        let mut state = open_retrying(&folders).expect("open");
        let error = state
            .judge_keeping_settings()
            .expect_err("an unrecorded chosen folder is refused");
        assert!(
            matches!(&error, StartError::NotUsed { path } if path == &chosen),
            "{name}: {error:?}"
        );
        assert!(!state.is_claimed(), "{name}");
        assert_eq!(
            chosen.exists().then(|| tree(&chosen)),
            before_tree,
            "{name}"
        );
        assert_eq!(
            fs::read(&file).expect("read the settings file again"),
            before,
            "{name}"
        );
    }
}

/// A bench judgement claims a chosen folder normal play recorded, one recorded before a switch
/// and back, and the default folder without a record, leaving the settings file byte for byte.
#[test]
fn a_bench_judgement_accepts_a_recorded_or_default_folder() {
    let root = scratch("keeping-recorded");
    let first = root.join("first");
    let second = root.join("second");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(first.clone());
    let folders = folders_holding(&root, &settings);
    drop(open_judged(&folders).expect("record the first folder on a normal start"));
    let mut settings = Settings::load(&folders.config).settings;
    settings.data_folder = Some(second);
    settings
        .save(&folders.config)
        .expect("choose the second folder");
    drop(open_judged(&folders).expect("record the second folder on a normal start"));
    let mut settings = Settings::load(&folders.config).settings;
    settings.data_folder = Some(first.clone());
    settings
        .save(&folders.config)
        .expect("choose the first folder again");
    let file = folders.config.join("settings.json");
    let before = fs::read(&file).expect("read the settings file");
    let mut state = open_retrying(&folders).expect("open");
    let data = state
        .judge_keeping_settings()
        .expect("a folder used before a switch back is recorded");
    assert_eq!(data.path(), first);
    assert!(state.is_claimed());
    assert_eq!(entries(&first), ["instance.lock"]);
    drop(data);
    drop(state);
    assert_eq!(
        fs::read(&file).expect("read the settings file again"),
        before
    );

    let root = scratch("keeping-default");
    let folders = folders_with_game(&root, Settings::default());
    let file = folders.config.join("settings.json");
    let before = fs::read(&file).expect("read the settings file");
    let mut state = open_retrying(&folders).expect("open");
    let data = state
        .judge_keeping_settings()
        .expect("the default folder needs no record");
    assert_eq!(data.path(), folders.data);
    assert!(state.is_claimed());
    assert_eq!(entries(&folders.data), ["instance.lock"]);
    drop(data);
    drop(state);
    assert_eq!(
        fs::read(&file).expect("read the settings file again"),
        before
    );
}

/// A bench judgement of a chosen folder normal play recorded, once it is gone, keeps the existing
/// missing-drive refusal instead of the prior-use refusal and makes nothing anew.
#[test]
fn a_bench_judgement_of_a_recorded_folder_that_is_gone_keeps_the_missing_drive_refusal() {
    let root = scratch("keeping-gone");
    let chosen = root.join("chosen");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    drop(open_judged(&folders).expect("record the chosen folder"));
    let mut state = open_retrying(&folders).expect("open");
    fs::remove_dir_all(&chosen).expect("take the folder away");
    let error = state
        .judge_keeping_settings()
        .expect_err("a recorded folder that is gone is refused");
    match error {
        StartError::DataFolder(DataFolderError::Io { path, source }) => {
            assert_eq!(path, chosen);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("expected the missing-drive refusal, got {other:?}"),
    }
    assert!(!chosen.exists(), "the data folder was made anew");
}

/// A Folders reset in memory does not make the chosen folder opened at start the default: a
/// direct bench claim still refuses it as never used by normal play, writes nothing and claims
/// nothing.
#[test]
fn a_pending_reset_does_not_make_the_open_folder_the_default() {
    let root = scratch("keeping-reset");
    let chosen = root.join("chosen");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    let file = folders.config.join("settings.json");
    let before = fs::read(&file).expect("read the settings file");
    let mut state = open_retrying(&folders).expect("open");
    assert!(matches!(
        state.check_bench_folder(),
        Err(StartError::NotUsed { path }) if path == chosen
    ));
    state.settings_mut().reset(Section::Folders);
    assert_eq!(state.data_folder(), chosen);
    assert!(matches!(
        state.check_bench_folder(),
        Err(StartError::NotUsed { path }) if path == chosen
    ));
    let error = state
        .judge_keeping_settings()
        .expect_err("a never-used chosen folder stays refused after a reset");
    assert!(
        matches!(&error, StartError::NotUsed { path } if path == &chosen),
        "{error:?}"
    );
    assert!(!state.is_claimed());
    assert!(!chosen.exists(), "the data folder was made anew");
    assert_eq!(
        fs::read(&file).expect("read the settings file again"),
        before
    );
}

/// A Folders reset after a recorded folder was opened keeps the missing-drive refusal for a
/// folder that vanished, makes nothing anew and saves nothing.
#[test]
fn a_folders_reset_after_recording_keeps_the_gone_folder_refusal() {
    let root = scratch("keeping-reset-gone");
    let chosen = root.join("chosen");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    drop(open_judged(&folders).expect("record the chosen folder"));
    let file = folders.config.join("settings.json");
    let before = fs::read(&file).expect("read the settings file");
    let mut state = open_retrying(&folders).expect("open");
    state.settings_mut().reset(Section::Folders);
    fs::remove_dir_all(&chosen).expect("take the folder away");
    let error = state
        .judge_keeping_settings()
        .expect_err("a recorded folder that is gone stays refused after a reset");
    match error {
        StartError::DataFolder(DataFolderError::Io { path, source }) => {
            assert_eq!(path, chosen);
            assert_eq!(source.kind(), ErrorKind::NotFound);
        }
        other => panic!("expected the missing-drive refusal, got {other:?}"),
    }
    assert!(!state.is_claimed());
    assert!(!chosen.exists(), "the data folder was made anew");
    assert_eq!(
        fs::read(&file).expect("read the settings file again"),
        before
    );
}

/// A default folder opened as the default stays usable by a direct bench claim after a choice
/// change in memory: the claim follows the folder opened, not the edited setting, and writes
/// nothing there or in the new choice.
#[test]
fn a_default_folder_opened_as_default_stays_usable_after_a_choice_change() {
    let root = scratch("keeping-default-changed");
    let folders = folders_with_game(&root, Settings::default());
    let chosen = root.join("chosen");
    let file = folders.config.join("settings.json");
    let before = fs::read(&file).expect("read the settings file");
    let mut state = open_retrying(&folders).expect("open");
    state.settings_mut().data_folder = Some(chosen.clone());
    let data = state
        .judge_keeping_settings()
        .expect("the opened default folder needs no record");
    assert_eq!(data.path(), folders.data);
    assert!(state.is_claimed());
    assert_eq!(entries(&folders.data), ["instance.lock"]);
    assert!(!chosen.exists(), "the changed choice was made");
    drop(data);
    drop(state);
    assert_eq!(
        fs::read(&file).expect("read the settings file again"),
        before
    );
}

/// Changing the remembered folder in memory does not redirect a direct bench claim from the
/// folder opened: a recorded opened folder is still claimed, its new choice untouched; after a
/// save and reopen the new unrecorded choice is refused as never used.
#[test]
fn a_choice_change_and_reopen_keep_the_bench_claim_on_the_opened_folder() {
    let root = scratch("keeping-change-reopen");
    let opened = root.join("opened");
    let next = root.join("next");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(opened.clone());
    let folders = folders_holding(&root, &settings);
    drop(open_judged(&folders).expect("record the opened folder"));
    let mut state = open_retrying(&folders).expect("open the recorded folder");
    state.settings_mut().data_folder = Some(next.clone());
    let data = state
        .judge_keeping_settings()
        .expect("the recorded folder opened is still claimed");
    assert_eq!(data.path(), opened);
    assert!(state.is_claimed());
    assert!(!next.exists(), "the changed choice was made");
    drop(data);
    state.save().expect("save the changed choice");
    drop(state);

    let mut state = open_retrying(&folders).expect("reopen the changed choice");
    let error = state
        .judge_keeping_settings()
        .expect_err("a never-used chosen folder is refused after reopen");
    assert!(
        matches!(&error, StartError::NotUsed { path } if path == &next),
        "{error:?}"
    );
    assert!(!state.is_claimed());
    assert!(!next.exists(), "the changed choice was made");
}

/// A saved Folders reset reopens on the default folder, which a direct bench claim takes without
/// a record and without making the old chosen folder.
#[test]
fn a_saved_reset_reopens_on_the_default_folder_for_a_bench_claim() {
    let root = scratch("keeping-reset-reopen");
    let chosen = root.join("chosen");
    let mut settings = with_game(&root, Settings::default());
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    let mut state = open_retrying(&folders).expect("open the chosen folder");
    state.settings_mut().reset(Section::Folders);
    state.save().expect("save the reset");
    drop(state);
    let mut state = open_retrying(&folders).expect("reopen the default folder");
    let data = state
        .judge_keeping_settings()
        .expect("the default folder opened after the reset needs no record");
    assert_eq!(data.path(), folders.data);
    assert!(state.is_claimed());
    assert!(!chosen.exists(), "the old chosen folder was made");
}

/// A save before the claim records no data folder as used: one never claimed may be made later.
#[test]
fn a_save_before_the_claim_records_no_data_folder() {
    let root = scratch("unused-record");
    let chosen = root.join("chosen");
    let mut settings = Settings::default();
    settings.data_folder = Some(chosen.clone());
    let folders = folders_holding(&root, &settings);
    let mut state = State::open(folders.clone()).expect("open without game paths");
    state.settings_mut().sound = false;
    state.save().expect("save before the claim");
    assert_eq!(*state.settings(), Settings::load(&folders.config).settings);
    drop(state);
    assert!(!chosen.exists());

    let with = with_game(&root, Settings::load(&folders.config).settings);
    with.save(&folders.config).expect("choose the game");
    let (_state, data) = open_judged(&folders).expect("a folder never used is made");
    assert_eq!(data.path(), chosen);
}

/// Chooses `chosen` as the data folder, with a game to judge it against, and uses it once.
fn used_once(root: &Path, folders: &Folders, chosen: &Path) {
    let mut settings = with_game(root, Settings::default());
    settings.data_folder = Some(chosen.to_owned());
    settings.save(&folders.config).expect("save the choice");
    drop(open_judged(folders).expect("use the chosen data folder"));
}

fn refused_as_gone(result: Result<State, StartError>, chosen: &Path) {
    match result {
        Err(StartError::DataFolder(DataFolderError::Io { path, source })) => {
            assert_eq!(path, chosen);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("expected the gone data folder to be refused, got {other:?}"),
    }
}

#[test]
fn a_used_data_folder_on_a_drive_that_is_gone_is_not_made_anew() {
    let root = scratch("gone-drive");
    let folders = folders(&root);
    let drive = root.join("drive");
    let chosen = drive.join("sixstar");
    used_once(&root, &folders, &chosen);
    fs::remove_dir_all(&drive).expect("unplug the drive");

    refused_as_gone(State::open(folders), &chosen);
    assert!(!drive.exists(), "the data folder was made anew");
}

#[test]
fn a_used_data_folder_that_is_an_empty_mount_point_now_is_left_empty() {
    let root = scratch("empty-mount-point");
    let folders = folders(&root);
    let chosen = root.join("mount-point");
    used_once(&root, &folders, &chosen);
    fs::remove_dir_all(&chosen).expect("unplug the drive");
    fs::create_dir_all(&chosen).expect("leave the empty mount point");

    refused_as_gone(State::open(folders), &chosen);
    assert!(entries(&chosen).is_empty(), "{:?}", entries(&chosen));
}

#[test]
fn the_default_data_folder_is_made_anew_when_it_is_gone() {
    let root = scratch("default-gone");
    let folders = folders_with_game(&root, Settings::default());
    drop(open_judged(&folders).expect("use the default data folder"));
    fs::remove_dir_all(&folders.data).expect("remove the data folder");
    let (state, _data) = open_judged(&folders).expect("make the default data folder again");
    assert_eq!(state.data_folder(), folders.data);
    assert!(folders.data.join("instance.lock").exists());
}

#[test]
fn a_change_saved_through_the_state_survives_a_restart() {
    let root = scratch("state-save");
    let folders = folders(&root);
    {
        let mut state = State::open(folders.clone()).expect("open the data folder");
        state.settings_mut().network = true;
        state.save().expect("save the change");
    }
    let loaded = Settings::load(&folders.config);
    assert!(loaded.unreadable.is_none());
    assert!(loaded.settings.network);
}

#[test]
fn two_threads_can_save_one_state_at_once() {
    let root = scratch("two-writers");
    let folders = folders(&root);
    let mut state = State::open(folders.clone()).expect("open the state");
    state.settings_mut().network = true;
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..200 {
                    state.save().expect("save the settings");
                }
            });
        }
    });
    let loaded = Settings::load(&folders.config);
    assert!(loaded.unreadable.is_none());
    assert!(loaded.settings.network);
}

#[test]
fn every_game_start_gets_a_log_and_the_newest_twenty_stay() {
    let root = scratch("logs");
    let logs = root.join("data/logs");
    fs::create_dir_all(&logs).expect("create the log folder");
    fs::write(logs.join("notes.txt"), "not a log").expect("write a stray file");
    let (_state, data) = judged_data(&root);

    let mut last = None;
    for _ in 0..25 {
        last = Some(RunLog::create(&data).expect("start a log"));
    }
    let mut log = last.expect("the last log");
    assert_eq!(
        log.path().file_name().and_then(OsStr::to_str),
        Some("sixstar-run-000025.log")
    );
    writeln!(log, "the game says hi").expect("write into the current log");
    log.flush().expect("flush the current log");
    assert_eq!(
        fs::read_to_string(log.path()).expect("read the current log"),
        "the game says hi\n"
    );

    let mut names = entries(&logs);
    names.retain(|name| name != "notes.txt");
    assert_eq!(names.len(), 20);
    assert_eq!(
        names.first().map(String::as_str),
        Some("sixstar-run-000006.log")
    );
    assert_eq!(
        names.last().map(String::as_str),
        Some("sixstar-run-000025.log")
    );
    assert!(logs.join("notes.txt").exists(), "a stray file was deleted");
}

#[test]
fn a_log_of_another_program_is_never_deleted() {
    let root = scratch("logs-foreign");
    let logs = root.join("data/logs");
    fs::create_dir_all(&logs).expect("create the log folder");
    let foreign: Vec<String> = (1..=25)
        .map(|day| format!("run-202511{day:02}.log"))
        .collect();
    for name in &foreign {
        fs::write(logs.join(name), "a person's file").expect("write another program's log");
    }
    let (_state, data) = judged_data(&root);

    for _ in 0..21 {
        RunLog::create(&data).expect("start a log");
    }
    let mut names = entries(&logs);
    names.retain(|name| foreign.contains(name));
    assert_eq!(names, foreign);
}

#[test]
fn fewer_than_twenty_logs_all_stay() {
    let root = scratch("logs-few");
    let (_state, data) = judged_data(&root);
    for _ in 0..3 {
        RunLog::create(&data).expect("start a log");
    }
    assert_eq!(
        entries(&data.path().join("logs")),
        [
            "sixstar-run-000001.log",
            "sixstar-run-000002.log",
            "sixstar-run-000003.log"
        ]
    );
}

#[test]
fn past_runs_are_listed_newest_first() {
    let root = scratch("past-runs");
    let (_state, data) = judged_data(&root);
    for _ in 0..3 {
        RunLog::create(&data).expect("start a log");
    }
    let runs = past_runs(data.path()).expect("list the runs");
    let names: Vec<String> = runs
        .iter()
        .map(|run| {
            run.path
                .file_name()
                .expect("a log name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        [
            "sixstar-run-000003.log",
            "sixstar-run-000002.log",
            "sixstar-run-000001.log"
        ]
    );
}

#[test]
fn a_log_steps_around_names_that_are_taken() {
    let root = scratch("logs-taken");
    let logs = root.join("data/logs");
    fs::create_dir_all(logs.join("sixstar-run-000001.log"))
        .expect("create a folder named like a log");
    // The links that would be followed if a name were opened need a privilege Windows gives no
    // normal program; without them the numbers go on from the folder above.
    #[cfg(unix)]
    let expected = ["sixstar-run-000004.log", "sixstar-run-000005.log"];
    #[cfg(windows)]
    let expected = ["sixstar-run-000002.log", "sixstar-run-000003.log"];
    #[cfg(unix)]
    {
        let precious = root.join("precious");
        fs::write(&precious, "a person's file").expect("write the person's file");
        symlink(&precious, logs.join("sixstar-run-000002.log")).expect("link to the person's file");
        symlink(root.join("missing"), logs.join("sixstar-run-000003.log"))
            .expect("link to nothing");
    }
    let (_state, data) = judged_data(&root);

    for expected in expected {
        let mut log = RunLog::create(&data).expect("start a log beside the taken names");
        writeln!(log, "the game says hi").expect("write into the log");
        assert_eq!(
            log.path().file_name().and_then(OsStr::to_str),
            Some(expected)
        );
    }
    #[cfg(unix)]
    {
        assert_eq!(
            fs::read_to_string(root.join("precious")).expect("read the person's file"),
            "a person's file"
        );
        assert!(!root.join("missing").exists(), "a log followed a link");
    }
}

#[test]
fn the_highest_log_number_starts_the_numbers_again_and_keeps_the_newest_twenty() {
    let root = scratch("logs-highest");
    let logs = root.join("data/logs");
    fs::create_dir_all(&logs).expect("create the log folder");
    let highest = "sixstar-run-18446744073709551615.log";
    for number in 1..=20 {
        fs::write(logs.join(format!("sixstar-run-{number:06}.log")), "")
            .expect("write an older log");
    }
    fs::write(logs.join(highest), "").expect("write the log with the highest number");
    let (_state, data) = judged_data(&root);

    let log = RunLog::create(&data).expect("start the log after the highest number");
    assert_eq!(log.path(), logs.join("sixstar-run-000000.log"));
    let mut expected = vec!["sixstar-run-000000.log".to_owned()];
    expected.extend((3..=20).map(|number| format!("sixstar-run-{number:06}.log")));
    expected.push(highest.to_owned());
    assert_eq!(entries(&logs), expected);

    for _ in 0..24 {
        RunLog::create(&data).expect("start a log");
    }
    let expected: Vec<String> = (5..=24)
        .map(|number| format!("sixstar-run-{number:06}.log"))
        .collect();
    assert_eq!(entries(&logs), expected);
}

#[test]
fn every_log_starts_while_something_else_changes_the_log_folder() {
    let root = scratch("logs-race");
    let (_state, data) = judged_data(&root);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..50 {
                    RunLog::create(&data).expect("start a log");
                }
            });
        }
    });
}

#[test]
fn the_config_folder_and_its_files_are_private() {
    let root = scratch("private");
    let config = root.join("config");
    Settings::default()
        .save(&config)
        .expect("save the settings");

    // The modes exist on Unix alone; a Windows profile folder is already the person's alone.
    #[cfg(unix)]
    {
        let folder = fs::metadata(&config).expect("stat the config folder");
        assert_eq!(folder.permissions().mode() & 0o777, 0o700);
        let file = fs::metadata(config.join("settings.json")).expect("stat the settings file");
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(entries(&config), ["settings.json"]);
}

// The subject is the folder's Unix mode; Windows gives a folder no such mode.
#[cfg(unix)]
#[test]
fn a_start_closes_the_config_folder_to_others_and_still_reads_it() {
    let root = scratch("private-start");
    let mut settings = Settings::default();
    settings.sound = false;
    let folders = folders_holding(&root, &settings);

    for mode in [0o755, 0o777, 0o750, 0o500, 0o000] {
        fs::set_permissions(&folders.config, fs::Permissions::from_mode(mode))
            .expect("set the mode");
        let state = open_retrying(&folders).expect("open the config folder");
        assert_eq!(mode_of(&folders.config), 0o700, "from {mode:o}");
        assert!(state.recovered().is_none(), "from {mode:o}");
        assert_eq!(state.settings(), &settings, "from {mode:o}");
    }
}

// The subject is the folder's Unix mode; Windows gives a folder no such mode.
#[cfg(unix)]
#[test]
fn a_save_closes_an_open_config_folder_to_others() {
    let root = scratch("private-save");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    fs::set_permissions(&config, fs::Permissions::from_mode(0o777)).expect("open the folder");

    Settings::default()
        .save(&config)
        .expect("save the settings");
    assert_eq!(mode_of(&config), 0o700);
}

// The subject is the kept file's Unix mode; Windows gives a file no such mode.
#[cfg(unix)]
#[test]
fn the_kept_copy_of_an_unreadable_settings_file_is_private() {
    let root = scratch("private-kept");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let path = folders.config.join("settings.json");

    for (name, mode) in [
        ("settings.json.unreadable", 0o644),
        ("settings.json.unreadable.1", 0o000),
    ] {
        fs::write(&path, "{").expect("write the broken settings");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("set the mode");
        let state = open_retrying(&folders).expect("open with the defaults");
        let kept = folders.config.join(name);
        assert_eq!(
            state.recovered().map(|recovered| &recovered.kept_as),
            Some(&kept)
        );
        assert_eq!(mode_of(&kept), 0o600, "from {mode:o}");
        assert_eq!(fs::read_to_string(&kept).expect("read the kept copy"), "{");
    }

    fs::create_dir_all(&path).expect("create a folder where the settings file should be");
    let state = open_retrying(&folders).expect("open with the defaults");
    let kept = folders.config.join("settings.json.unreadable.2");
    assert!(state.recovered().is_some());
    assert_eq!(mode_of(&kept), 0o700);
}

#[test]
fn a_save_never_opens_what_has_the_temporary_name() {
    let root = scratch("temporary-link");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let precious = root.join("precious");
    fs::write(&precious, "a person's file").expect("write the person's file");
    let temporary = config.join("settings.json.tmp");

    // A symlink needs a privilege Windows gives no normal program; the hard link is its part.
    #[cfg(unix)]
    save_beside(|from, to| symlink(from, to), &precious, &temporary, &config);
    save_beside(
        |from, to| fs::hard_link(from, to),
        &precious,
        &temporary,
        &config,
    );
}

/// Saves once beside `link` holding the temporary name: what it leads to is never opened.
fn save_beside(
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
    precious: &Path,
    temporary: &Path,
    config: &Path,
) {
    link(precious, temporary).expect("link to the person's file");
    Settings::default().save(config).expect("save the settings");
    assert_eq!(
        fs::read_to_string(precious).expect("read the person's file"),
        "a person's file"
    );
    assert_eq!(entries(config), ["settings.json"]);
    let saved = fs::symlink_metadata(config.join("settings.json")).expect("stat the settings");
    assert!(!saved.is_symlink(), "the settings became the link");
}

// A link needs a privilege Windows gives no normal program, and the subject is the target's Unix
// mode.
#[cfg(unix)]
#[test]
fn a_linked_unreadable_settings_file_keeps_its_targets_mode() {
    let root = scratch("linked-unreadable");
    let folders = folders(&root);
    fs::create_dir_all(&folders.config).expect("create the config folder");
    let target = root.join("dotfiles-settings.json");
    fs::write(&target, "{").expect("write the broken settings");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o664)).expect("set the mode");
    symlink(&target, folders.config.join("settings.json")).expect("link the settings file");

    let state = State::open(folders.clone()).expect("open with the defaults");
    let kept = folders.config.join("settings.json.unreadable");
    assert_eq!(
        state.recovered().map(|recovered| &recovered.kept_as),
        Some(&kept)
    );
    assert_eq!(mode_of(&target), 0o664);
    assert_eq!(fs::read_to_string(&kept).expect("read the kept link"), "{");
}

#[test]
fn a_save_keeps_an_unreadable_file_that_is_still_in_place() {
    let root = scratch("unkept");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let broken = "{\"sound\": ";
    fs::write(config.join("settings.json"), broken).expect("write the broken settings");

    let settings = marked_settings("new");
    settings
        .save(&config)
        .expect("save over the broken settings");
    assert_eq!(
        fs::read_to_string(config.join("settings.json.unreadable")).expect("read the kept file"),
        broken
    );
    assert_eq!(Settings::load(&config).settings, settings);
    settings.save(&config).expect("save once more");
    assert_eq!(
        entries(&config),
        ["settings.json", "settings.json.unreadable"]
    );
}

#[test]
fn a_file_in_the_place_of_the_config_folder_is_refused() {
    let root = scratch("file-config");
    let folders = folders(&root);
    fs::create_dir_all(root.join("config-home")).expect("create the config home");
    fs::write(&folders.config, "not a folder").expect("write a file where the folder should be");

    match State::open(folders.clone()) {
        Err(StartError::ConfigFolder { path, source }) => {
            assert_eq!(path, folders.config);
            // On Linux the claim is an abstract socket and the file is found when the folder is
            // closed to others; on Windows and macOS the claim itself makes the folder and meets
            // the file.
            #[cfg(target_os = "linux")]
            assert_eq!(source.kind(), ErrorKind::NotADirectory);
            #[cfg(not(target_os = "linux"))]
            assert_eq!(source.kind(), ErrorKind::AlreadyExists);
        }
        other => panic!("a file as the config folder was not refused: {other:?}"),
    }
    assert_eq!(
        fs::read_to_string(&folders.config).expect("read the file"),
        "not a folder"
    );
}

#[cfg(windows)]
fn without_verbatim(path: PathBuf) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;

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
    if rest.get(1) == Some(&u16::from(b':')) {
        return PathBuf::from(OsString::from_wide(rest));
    }
    path
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_newer_private_choice_keeps_its_unknown_field_on_rechoose() {
    let root = scratch("newer-private");
    let game = with_game(&root, Settings::default());
    fs::write(root.join("disk/game/MicrosoftGame.config"), b"<Game/>").expect("config");
    let folders = folders(&root);
    fs::create_dir_all(&folders.data).expect("data folder");
    let data = fs::canonicalize(&folders.data).expect("resolve data");
    #[cfg(windows)]
    let data = without_verbatim(data);
    let newer = serde_json::json!({
        "version": 1,
        "game_folder": stored_path(game.game_folder.as_ref().unwrap().to_str().unwrap()),
        "game_exe": stored_path(game.game_exe.as_ref().unwrap().to_str().unwrap()),
        "private_saves": [{
            "folder": stored_path(data.to_str().unwrap()),
            "title": 0,
            "build": null,
            "future": true
        }]
    });
    fs::create_dir_all(&folders.config).expect("config folder");
    fs::write(folders.config.join("settings.json"), newer.to_string()).expect("newer settings");
    let shared = folders.data.join("game/data/00000000/saves");
    fs::create_dir_all(&shared).expect("shared saves");
    fs::write(shared.join("slot"), b"save").expect("slot");
    let mut state = State::open(folders.clone()).expect("open state");
    let saves =
        sixstar::engine::saves::Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let private = saves.separate().expect("separate");
    private.select(state.settings_mut()).expect("select");
    state.save().expect("save");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(folders.config.join("settings.json")).expect("saved settings"),
    )
    .expect("parse settings");
    assert_eq!(saved["private_saves"].as_array().unwrap().len(), 1);
    assert_eq!(saved["private_saves"][0]["future"], true);
    assert_eq!(saved["private_saves"][0]["build"], serde_json::Value::Null);

    let shared = private.shared();
    shared.select(state.settings_mut()).expect("select shared");
    state.save().expect("save shared");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(folders.config.join("settings.json")).expect("saved settings"),
    )
    .expect("parse settings");
    assert!(saved.get("private_saves").is_none());
    let again =
        sixstar::engine::saves::Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let private = again.separate().expect("reattach");
    private
        .select(state.settings_mut())
        .expect("select private");
    state.save().expect("save private");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(folders.config.join("settings.json")).expect("saved settings"),
    )
    .expect("parse settings");
    assert_eq!(saved["private_saves"].as_array().unwrap().len(), 1);
    assert_eq!(saved["private_saves"][0]["future"], true);
}

#[test]
fn own_presets_and_an_own_choice_come_back_equal_and_a_newer_files_fields_stay() {
    let root = scratch("own-roundtrip");
    let config = root.join("config");
    let mut settings = Settings::default();
    settings.profile = Profile::own("Mine".to_owned());
    settings.network = true;
    settings.own_presets = vec![
        OwnPreset::new(
            "Mine".to_owned(),
            BTreeMap::from([
                ("gamma".to_owned(), "15".to_owned()),
                ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
            ]),
        ),
        OwnPreset::new(
            "Second".to_owned(),
            BTreeMap::from([("style".to_owned(), "classic".to_owned())]),
        ),
    ];
    settings.save(&config).expect("save the settings");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(saved["profile"]["kind"], "own");
    assert_eq!(saved["profile"]["name"], "Mine");
    assert_eq!(saved["own_presets"][0]["name"], "Mine");
    assert_eq!(saved["own_presets"][1]["name"], "Second");
    assert_eq!(
        saved["own_presets"][0]["settings"],
        serde_json::json!({"gamma": "15", "LARP_FRAME_RATE": "60"})
    );
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert_eq!(loaded.settings, settings);
    assert_ne!(
        Profile::own("High".to_owned()),
        Profile::named("High".to_owned())
    );

    fs::write(
        config.join("settings.json"),
        r#"{"version": 1, "profile": {"kind": "named", "name": "high"}}"#,
    )
    .expect("write an older file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert_eq!(loaded.settings.own_presets, []);
    assert_eq!(loaded.settings.profile, Profile::named("high".to_owned()));

    let newer = serde_json::json!({
        "version": 2,
        "sound": false,
        "future_setting": {"deep": [1, true, "kept"]},
        "own_presets": [{
            "name": "Mine",
            "settings": {"gamma": "15", "future_option": "kept"},
            "future_entry": {"deep": [1, true]},
        }],
        "profile": {"kind": "own", "name": "Mine", "source": "measured"},
    });
    fs::write(config.join("settings.json"), newer.to_string()).expect("write the newer settings");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(matches!(
        &loaded.settings.profile,
        Profile::Named {
            name,
            kind: NamedKind::Own,
            ..
        } if name == "Mine"
    ));
    assert_eq!(loaded.settings.own_presets[0].name, "Mine");
    assert_eq!(
        loaded.settings.own_presets[0]
            .settings
            .get("future_option")
            .map(String::as_str),
        Some("kept")
    );
    loaded
        .settings
        .save(&config)
        .expect("save over the newer file");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(saved["future_setting"], newer["future_setting"]);
    assert_eq!(saved["profile"]["kind"], "own");
    assert_eq!(saved["profile"]["name"], "Mine");
    assert_eq!(saved["profile"]["source"], "measured");
    assert_eq!(saved["own_presets"][0]["settings"]["future_option"], "kept");
    assert_eq!(
        saved["own_presets"][0]["future_entry"],
        newer["own_presets"][0]["future_entry"]
    );
}

#[test]
fn an_older_launcher_keeps_own_presets_and_an_own_choice_through_a_save() {
    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum TodayProfile {
        Automatic {
            #[serde(flatten)]
            unknown: serde_json::Map<String, serde_json::Value>,
        },
        Named {
            name: String,
            #[serde(flatten)]
            unknown: serde_json::Map<String, serde_json::Value>,
        },
        #[serde(untagged)]
        Unknown {
            kind: String,
            #[serde(flatten)]
            unknown: serde_json::Map<String, serde_json::Value>,
        },
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    struct TodaySettings {
        version: u32,
        sound: bool,
        profile: TodayProfile,
        #[serde(flatten)]
        unknown: serde_json::Map<String, serde_json::Value>,
    }

    let root = scratch("own-older");
    let config = root.join("config");
    let mut settings = Settings::default();
    settings.profile = Profile::own("Mine".to_owned());
    settings.own_presets = vec![OwnPreset::new(
        "Mine".to_owned(),
        BTreeMap::from([("gamma".to_owned(), "15".to_owned())]),
    )];
    settings.save(&config).expect("save the settings");
    let original: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");

    let mut today: TodaySettings =
        serde_json::from_value(original.clone()).expect("an older launcher reads the file");
    assert!(
        matches!(
            &today.profile,
            TodayProfile::Unknown { kind, unknown }
                if kind == "own"
                    && unknown.get("name") == Some(&serde_json::json!("Mine"))
        ),
        "{:?}",
        today.profile
    );
    today.sound = false;
    let saved = serde_json::to_value(&today).expect("an older launcher writes the file");
    assert_eq!(saved["own_presets"], original["own_presets"]);
    assert_eq!(saved["profile"], original["profile"]);
    assert_eq!(saved["sound"], false);
}

/// An older launcher, which knows only the fields of 0.1.0, opens a settings file of this
/// version and saves it again: the own builds, their newer entries and fields stay as written,
/// and the chosen own build is an id its list does not name, so it starts nothing in its place.
#[test]
fn an_older_launcher_keeps_own_builds_and_their_fields_through_a_save() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct OlderSettings {
        version: u32,
        sound: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        build: Option<String>,
        #[serde(flatten)]
        unknown: serde_json::Map<String, serde_json::Value>,
    }

    let root = scratch("own-old-launcher");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    let link = "https://forge.example/maker/larp";
    let mut settings = Settings::default();
    settings.own_builds.add(link, true);
    let id = settings
        .own_builds
        .find_repository(link)
        .expect("the entry")
        .id();
    settings
        .own_builds
        .set_rule(&id, sixstar::engine::builds::FileRule::Larp);
    settings.own_builds.set_program(&id, "bin/larp.exe");
    settings.build = Some(id.clone());
    let mut raw = serde_json::to_value(&settings).expect("the settings as JSON");
    raw["own_builds"]
        .as_array_mut()
        .expect("the own builds")
        .push(serde_json::json!({"repository": link, "future": 1}));
    raw["future_setting"] = serde_json::json!({"kept": true});
    fs::write(config.join("settings.json"), raw.to_string()).expect("write the newer file");

    let mut older: OlderSettings =
        serde_json::from_value(raw.clone()).expect("an older launcher reads the file");
    assert_eq!(older.build.as_deref(), Some(id.as_str()));
    // The signed list 0.1.0 read names no id of an own build.
    let list: serde_json::Value =
        serde_json::from_str(include_str!("../src/engine/list/built-in.json"))
            .expect("the built-in list");
    assert!(
        list["builds"]
            .as_array()
            .is_none_or(|builds| builds.iter().all(|build| build["id"] != id.as_str())),
        "a list entry may not take an own build's id"
    );
    older.sound = false;
    let saved = serde_json::to_value(&older).expect("an older launcher writes the file");
    assert_eq!(saved["sound"], false);
    assert_eq!(saved["own_builds"], raw["own_builds"]);
    assert_eq!(saved["build"], id);
    assert_eq!(saved["future_setting"], raw["future_setting"]);
}

#[test]
fn back_to_recommended_of_graphics_clears_changes_and_keeps_own_presets() {
    let root = scratch("graphics-reset");
    let mut settings = all_changed(&root);
    settings.profile = Profile::own("Mine".to_owned());
    let mut expected = settings.clone();
    expected.profile = Profile::automatic();
    expected.profile_switches.clear();
    expected.decided("*");
    assert!(settings.reset(Section::Graphics));
    assert_eq!(settings, expected);
    assert_eq!(settings.own_presets, expected.own_presets);
    assert!(!settings.reset(Section::Graphics));
    assert_eq!(settings, expected);

    // A newer launcher's field inside an already automatic choice stays and is no change.
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    fs::write(
        config.join("settings.json"),
        r#"{"version": 2, "profile": {"kind": "automatic", "source": "hardware"}}"#,
    )
    .expect("write the newer settings");
    let mut loaded = Settings::load(&config).settings;
    assert!(!loaded.reset(Section::Graphics));
    loaded.save(&config).expect("save the settings");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(saved["profile"]["source"], "hardware");
}

// The play-time record.

/// The history record's file in `data_folder`.
fn history_file(data_folder: &Path) -> PathBuf {
    data_folder.join("logs/sixstar-history.json")
}

/// What a run played, for the record's tests.
fn played(build: &str, version: &str, preset: Option<(&str, &str)>) -> Played {
    Played {
        build: BuildInfo {
            id: None,
            name: build.to_owned(),
            version: version.to_owned(),
        },
        preset: preset.map(|(id, name)| PresetInfo {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        }),
        log: None,
    }
}

/// What larp counted in a run's world, with the given averages.
fn frames(average: f64, lowest: f64, video_memory: Option<u64>) -> Summary {
    Summary {
        seconds: 10.0,
        average,
        lowest,
        one_percent_low: None,
        frames: None,
        video_memory,
    }
}

/// Both lock files a running game of `data_folder` holds, released on drop.
fn hold_game(data_folder: &Path) -> (fs::File, fs::File) {
    fs::create_dir_all(data_folder).expect("make the data folder");
    let lock = |name: &str| {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data_folder.join(name))
            .expect("open a game's lock");
        file.try_lock().expect("hold a game's lock");
        file
    };
    (lock("game.lock"), lock("playing.lock"))
}

/// Blocks the record's temporary file with a folder, so every write of the record fails.
fn block_history_writes(data_folder: &Path) {
    let temporary = data_folder.join("logs/sixstar-history.json.tmp");
    fs::create_dir_all(&temporary).expect("block the temporary file");
}

/// Takes the block away so writes of the record succeed again.
fn unblock_history_writes(data_folder: &Path) {
    fs::remove_dir(data_folder.join("logs/sixstar-history.json.tmp")).expect("unblock the record");
}

/// One move of the clock in a test of the fallback clock.
#[derive(Clone, Copy)]
enum FakeStep {
    Advance(u64),
    Sleep(u64),
    Keep,
}

/// A case of the fallback clock: its steps and the length they must give.
struct ClockCase {
    label: &'static str,
    steps: &'static [FakeStep],
    expected: u64,
}

/// Sessions of one build and version with one preset, and their averages.
struct SessionCase {
    build: &'static str,
    version: &'static str,
    preset: Option<(&'static str, &'static str)>,
    averages: &'static [f64],
}

#[test]
fn the_record_keeps_each_run_what_was_played_and_how_it_ended() {
    let root = scratch("history-record");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(1_000_000, true);
    let build = BuildInfo {
        id: Some("larp-abc".to_owned()),
        name: "larp".to_owned(),
        version: "v1.3.1".to_owned(),
    };
    // A larp from a person's own repository is named in one line and never keeps its link.
    #[cfg(any(target_os = "linux", windows))]
    {
        let repository_larp = Build {
            id: Some("larp-abc".to_owned()),
            name: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
            repository: Some("https://forge.example/owner/repo".to_owned()),
        };
        let info = BuildInfo::of(&repository_larp);
        assert_eq!(
            info,
            BuildInfo {
                id: Some("larp-abc".to_owned()),
                name: "repo (forge.example/owner)".to_owned(),
                version: "v1.3.1".to_owned(),
            }
        );
        let json = serde_json::to_string(&info).expect("the build as JSON");
        assert!(
            !json.contains("https://") && !json.contains("repository"),
            "{json}"
        );
        // A run recorded before the one-line name keeps showing what it holds.
        let old: BuildInfo =
            serde_json::from_str(r#"{"id":"larp-abc","name":"larp","version":"v1.3.1"}"#)
                .expect("an old record");
        assert_eq!(old.name, "larp");
    }
    let preset = Some(PresetInfo {
        id: Some("high".to_owned()),
        name: "High".to_owned(),
    });

    let (run, error) = history::begin(
        &data,
        Played {
            build: build.clone(),
            preset: preset.clone(),
            log: None,
        },
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(90);
    run.end(&Verdict::Ended, Some(&frames(50.0, 40.0, Some(4000))))
        .expect("end the first run");

    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.total(), 90);
    assert_eq!(record.runs().len(), 1);
    let first = record.last().expect("the first run");
    assert_eq!(first.started, 1_000_000);
    assert_eq!(first.length, 90);
    assert_eq!(first.ending, Ending::ByItself);
    assert_eq!(first.build, build);
    assert_eq!(first.preset, preset);
    assert_eq!(
        (first.average, first.lowest, first.video_memory),
        (Some(50.0), Some(40.0), Some(4000))
    );
    assert!(first.has_figures());
    assert_eq!(record.sessions().count(), 1);

    // A stopped run that never reached its world keeps its seconds and stays out of the sessions.
    let (run, error) = history::begin(
        &data,
        Played {
            build: build.clone(),
            preset: None,
            log: None,
        },
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(30);
    run.end(&Verdict::Stopped, None)
        .expect("end the stopped run");

    // A crashed run keeps its full length too.
    let (run, error) = history::begin(
        &data,
        Played {
            build: build.clone(),
            preset: preset.clone(),
            log: None,
        },
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(20);
    run.end(
        &Verdict::Crashed(Crash {
            code: Some(5),
            line: None,
            known: None,
        }),
        None,
    )
    .expect("end the crashed run");

    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.total(), 140);
    let endings: Vec<Ending> = record.runs().iter().map(|run| run.ending).collect();
    assert_eq!(
        endings,
        [Ending::ByItself, Ending::Stopped, Ending::Crashed]
    );
    let lengths: Vec<u64> = record.runs().iter().map(|run| run.length).collect();
    assert_eq!(lengths, [90, 30, 20]);
    let starts: Vec<u64> = record.runs().iter().map(|run| run.started).collect();
    assert_eq!(starts, [1_000_000, 1_000_090, 1_000_120]);
    assert_eq!(
        record.sessions().map(|run| run.started).collect::<Vec<_>>(),
        [1_000_000],
        "a run without larp's figures is left out of the sessions"
    );

    // A second session comes before the first when sessions are listed newest first.
    let (run, error) = history::begin(
        &data,
        Played {
            build,
            preset,
            log: Some("sixstar-run-000004.log".to_owned()),
        },
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(10);
    run.end(&Verdict::Ended, Some(&frames(60.0, 55.0, None)))
        .expect("end the second session");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(
        record.sessions().map(|run| run.started).collect::<Vec<_>>(),
        [1_000_140, 1_000_000],
        "the newest session comes first"
    );

    // The file holds the format number, the total and the runs, and none of the person's paths.
    let bytes = fs::read(history_file(data.path())).expect("read the record file");
    let file: serde_json::Value = serde_json::from_slice(&bytes).expect("the record as JSON");
    assert_eq!(file["version"].as_u64(), Some(1));
    assert_eq!(file["total"].as_u64(), Some(150));
    assert_eq!(file["runs"].as_array().map(Vec::len), Some(4));
    let last = &file["runs"][3];
    assert_eq!(last["started"].as_u64(), Some(1_000_140));
    assert_eq!(last["length"].as_u64(), Some(10));
    assert_eq!(last["ending"].as_str(), Some("by_itself"));
    assert_eq!(last["build"]["name"].as_str(), Some("larp"));
    assert_eq!(last["build"]["version"].as_str(), Some("v1.3.1"));
    assert_eq!(last["preset"]["id"].as_str(), Some("high"));
    assert_eq!(last["preset"]["name"].as_str(), Some("High"));
    assert_eq!(last["average"].as_f64(), Some(60.0));
    assert_eq!(last["lowest"].as_f64(), Some(55.0));
    assert!(last.get("video_memory").is_none());
    assert_eq!(last["log"].as_str(), Some("sixstar-run-000004.log"));
    assert!(
        file["runs"][0].get("log").is_none(),
        "a run without a log keeps no such key"
    );
    let text = String::from_utf8(bytes).expect("UTF-8");
    let folder = root.to_str().expect("the test's plain path");
    assert!(!text.contains(folder), "the record names a path");
    assert!(
        !text.contains("repository"),
        "the record names a repository"
    );
}

/// A run as an older program reads the record, without the end the newer one wrote.
#[derive(serde::Deserialize)]
struct OldRun {
    started: u64,
    length: u64,
    ending: Ending,
    build: BuildInfo,
    #[serde(default)]
    preset: Option<PresetInfo>,
}

/// A run keeps when it ended beside its start: an older record without an end counts from its
/// start, and an older program still reads a record that holds one.
#[test]
fn a_run_keeps_its_end_and_both_older_and_newer_programs_read_it() {
    let root = scratch("history-end");
    let data = claimed_data(&root, &root.join("data"));
    let logs = data.path().join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    let old = serde_json::json!({
        "version": 1,
        "total": 90,
        "runs": [{
            "started": 1_000_000,
            "length": 90,
            "ending": "stopped",
            "build": {"name": "larp", "version": "v1.3.1"},
        }],
    });
    fs::write(history_file(data.path()), old.to_string()).expect("write the old record");
    let record = Record::open(&data).expect("open the old record");
    let run = record.last().expect("the old run");
    assert_eq!(run.ended, None);
    assert_eq!(
        run.ended_at(),
        1_000_000,
        "an old record counts from its start"
    );

    let clock = FakeClock::new(1_100_000, true);
    let (run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(45);
    run.end(&Verdict::Stopped, None).expect("end the run");
    let record = Record::open(&data).expect("open the new record");
    let last = record.last().expect("the new run");
    assert_eq!(last.started, 1_100_000);
    assert_eq!(last.ended, Some(1_100_045));
    assert_eq!(last.ended_at(), 1_100_045);

    let bytes = fs::read(history_file(data.path())).expect("read the record file");
    let file: serde_json::Value = serde_json::from_slice(&bytes).expect("the record as JSON");
    let written = file["runs"][1].clone();
    assert_eq!(written["ended"].as_u64(), Some(1_100_045));
    let older: OldRun = serde_json::from_value(written).expect("an older program reads it");
    assert_eq!((older.started, older.length), (1_100_000, 45));
    assert_eq!(older.ending, Ending::Stopped);
    assert_eq!(older.build.name, "larp");
    assert!(older.preset.is_none());
}

#[test]
fn the_record_holds_five_hundred_runs_newest_last_and_keeps_dropped_seconds_in_the_total() {
    let root = scratch("history-cap");
    let data = claimed_data(&root, &root.join("data"));
    let logs = data.path().join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    let runs: Vec<serde_json::Value> = (0..500)
        .map(|index| {
            serde_json::json!({
                "started": 1000 + index,
                "length": 1,
                "ending": "by_itself",
                "build": {"name": "larp", "version": "v1.3.1"},
                "preset": {"id": "high", "name": "High"},
                "average": 50.0,
                "lowest": 40.0,
            })
        })
        .collect();
    let file = serde_json::json!({
        "version": 1,
        "total": 500,
        "runs": runs,
    });
    fs::write(
        history_file(data.path()),
        serde_json::to_vec(&file).expect("the record as JSON"),
    )
    .expect("write a full record");

    let clock = FakeClock::new(1_000_000, true);
    let (run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("very-high", "Very High"))),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(7);
    run.end(&Verdict::Ended, None).expect("end the 501st run");

    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.runs().len(), 500);
    assert_eq!(record.runs().first().map(|run| run.started), Some(1001));
    let newest = record.last().expect("the 501st run");
    assert_eq!((newest.started, newest.length), (1_000_000, 7));
    assert_eq!(newest.ending, Ending::ByItself);
    assert_eq!(
        record.total(),
        507,
        "the dropped run's second stays in the total"
    );
}

#[test]
fn each_data_folder_keeps_its_own_history_record() {
    let root = scratch("history-folders");
    let one = claimed_data(&root, &root.join("data-one"));
    let two = claimed_data(&root, &root.join("data-two"));
    let clock = FakeClock::new(2_000_000, true);
    let (run, error) = history::begin(
        &one,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(10);
    run.end(&Verdict::Ended, Some(&frames(50.0, 40.0, None)))
        .expect("end in the first folder");
    let (run, error) = history::begin(
        &two,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(20);
    run.end(&Verdict::Stopped, None)
        .expect("end in the second folder");

    let first = Record::open(&one).expect("open the first folder");
    assert_eq!(first.total(), 10);
    assert_eq!(first.runs().len(), 1);
    assert_eq!(
        first.last().map(|run| (run.started, run.length)),
        Some((2_000_000, 10))
    );
    let second = Record::open(&two).expect("open the second folder");
    assert_eq!(second.total(), 20);
    assert_eq!(second.runs().len(), 1);
    assert_eq!(
        second.last().map(|run| (run.started, run.length)),
        Some((2_000_010, 20))
    );
    assert_eq!(second.last().map(|run| run.ending), Some(Ending::Stopped));

    let empty = claimed_data(&root, &root.join("data-empty"));
    let record = Record::open(&empty).expect("open a folder without a record");
    assert_eq!(record.total(), 0);
    assert_eq!(record.runs(), []);
    assert!(
        !history_file(empty.path()).exists(),
        "opening wrote a record"
    );
}

#[test]
fn the_length_runs_only_while_awake_and_a_wall_clock_change_does_not_move_it() {
    let root = scratch("history-awake");
    // An hour asleep is not counted.
    let sleepy = claimed_data(&root, &root.join("sleepy"));
    let clock = FakeClock::new(3_000_000, true);
    let (run, error) = history::begin(
        &sleepy,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(100);
    clock.sleep(3600);
    clock.advance(100);
    run.end(&Verdict::Ended, None).expect("end after sleeping");
    let record = Record::open(&sleepy).expect("open the sleepy run");
    let run = record.last().expect("the run");
    assert_eq!(run.length, 200, "the hour asleep was counted");
    assert_eq!(run.started, 3_000_000);

    // Setting the wall clock back a day neither shortens the length nor moves the start.
    let backwards = claimed_data(&root, &root.join("backwards"));
    let clock = FakeClock::new(3_100_000, true);
    let (run, error) = history::begin(
        &backwards,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(50);
    clock.set_wall(3_013_650);
    clock.advance(25);
    run.end(&Verdict::Stopped, None)
        .expect("end after the clock was set back");
    let record = Record::open(&backwards).expect("open the run");
    let run = record.last().expect("the run");
    assert_eq!(run.length, 75);
    assert_eq!(run.started, 3_100_000);
    assert_eq!(record.total(), 75);
}

#[test]
fn without_a_clock_that_stops_while_asleep_a_sleep_gap_counts_as_two_minutes() {
    let root = scratch("history-fallback");
    let cases = [
        ClockCase {
            label: "a wait",
            steps: &[FakeStep::Advance(100)],
            expected: 100,
        },
        ClockCase {
            label: "a two minute gap",
            steps: &[FakeStep::Sleep(120)],
            expected: 120,
        },
        ClockCase {
            label: "an hour asleep",
            steps: &[FakeStep::Sleep(3600)],
            expected: 120,
        },
        ClockCase {
            label: "two looks around an hour asleep",
            steps: &[
                FakeStep::Advance(30),
                FakeStep::Keep,
                FakeStep::Sleep(3600),
                FakeStep::Keep,
                FakeStep::Advance(10),
            ],
            expected: 160,
        },
    ];
    for (index, case) in cases.into_iter().enumerate() {
        let label = case.label;
        let data = claimed_data(&root, &root.join(format!("case-{index}")));
        let clock = FakeClock::new(4_000_000, false);
        let (mut run, error) = history::begin(
            &data,
            played("larp", "v1.3.1", None),
            Box::new(clock.clone()),
        );
        assert!(error.is_none(), "{label}: {error:?}");
        for step in case.steps {
            match step {
                FakeStep::Advance(seconds) => clock.advance(*seconds),
                FakeStep::Sleep(seconds) => clock.sleep(*seconds),
                FakeStep::Keep => run.keep().expect("keep the run"),
            }
        }
        run.end(&Verdict::Ended, None).expect("end the run");
        let record = Record::open(&data).expect("open the record");
        let run = record.last().expect("the run");
        assert_eq!(run.length, case.expected, "{label}");
        assert_eq!(record.total(), case.expected, "{label}");
    }

    // Setting the wall clock back adds no time and loses none.
    let backwards = claimed_data(&root, &root.join("backwards"));
    let clock = FakeClock::new(5_000_000, false);
    let (mut run, error) = history::begin(
        &backwards,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(50);
    run.keep().expect("keep before the clock is set back");
    clock.set_wall(5_000_050 - 86_400);
    run.keep().expect("keep after the clock is set back");
    clock.advance(20);
    run.end(&Verdict::Ended, None)
        .expect("end after the clock was set back");
    let record = Record::open(&backwards).expect("open the record");
    let run = record.last().expect("the run");
    assert_eq!(run.length, 70);
    assert_eq!(record.total(), 70);
}

#[test]
fn a_running_entry_is_written_at_the_start_and_once_a_minute() {
    let root = scratch("history-running");
    let data = claimed_data(&root, &root.join("data"));
    let _locks = hold_game(data.path());
    let clock = FakeClock::new(6_000_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("high", "High"))),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");

    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.runs().len(), 1);
    let entry = record.last().expect("the running entry");
    assert_eq!((entry.length, entry.ending), (0, Ending::Running));
    assert_eq!(record.total(), 0);

    clock.advance(59);
    run.keep().expect("keep before the minute");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(
        record.last().map(|run| run.length),
        Some(0),
        "written before a minute"
    );

    clock.advance(2);
    run.keep().expect("keep at the minute");
    let record = Record::open(&data).expect("open the record");
    let entry = record.last().expect("the running entry");
    assert_eq!((entry.length, entry.ending), (61, Ending::Running));
    assert_eq!(record.total(), 61);

    clock.advance(60);
    run.keep().expect("keep at the next minute");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.last().map(|run| run.length), Some(121));
    assert_eq!(record.total(), 121);

    clock.advance(4);
    run.end(&Verdict::Stopped, Some(&frames(60.0, 55.0, None)))
        .expect("end the run");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.runs().len(), 1);
    let entry = record.last().expect("the ended entry");
    assert_eq!((entry.length, entry.ending), (125, Ending::Stopped));
    assert_eq!((entry.average, entry.lowest), (Some(60.0), Some(55.0)));
    assert_eq!(record.total(), 125);
}

#[test]
fn a_running_entry_without_its_game_lock_is_closed_as_cut_off_once() {
    let root = scratch("history-cutoff");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(7_000_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("high", "High"))),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(65);
    run.keep().expect("keep the run");
    drop(run); // The launcher dies before the game ends.

    // The game still holds the lock: its entry stays running.
    let locks = hold_game(data.path());
    let record = Record::open(&data).expect("open while the game runs");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, Ending::Running))
    );
    assert_eq!(record.total(), 65);
    drop(locks);

    // The game ended: the next opening closes the entry at the length it last had.
    let record = Record::open(&data).expect("open after the game ended");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, Ending::CutOff))
    );
    assert_eq!(record.total(), 65);
    let closed = fs::read(history_file(data.path())).expect("read the closed record");

    // Opening again leaves it as it is, and counts it once.
    let record = Record::open(&data).expect("open again");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, Ending::CutOff))
    );
    assert_eq!(record.total(), 65);
    assert_eq!(
        fs::read(history_file(data.path())).expect("read the record"),
        closed
    );
}

#[test]
fn a_new_run_closes_a_stale_running_entry_before_its_own() {
    let root = scratch("history-stale");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(8_000_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(70);
    run.keep().expect("keep the first run");
    drop(run); // The launcher dies.

    let _locks = hold_game(data.path());
    clock.advance(5);
    let (run, error) = history::begin(&data, played("larp", "v1.3.1", None), Box::new(clock));
    assert!(error.is_none(), "{error:?}");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.runs().len(), 2);
    assert_eq!(record.runs()[0].ending, Ending::CutOff);
    assert_eq!(record.runs()[0].length, 70);
    assert_eq!(
        (record.runs()[1].length, record.runs()[1].ending),
        (0, Ending::Running)
    );
    assert_eq!(record.total(), 70);
    drop(run);
}

#[test]
fn a_newer_history_format_is_neither_read_nor_written() {
    let root = scratch("history-newer");
    let data = claimed_data(&root, &root.join("data"));
    let logs = data.path().join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    let newer: &[u8] = br#"{"version": 2, "total": 50, "runs": [{"opaque": true}], "future": 1}"#;
    fs::write(history_file(data.path()), newer).expect("write a newer record");

    assert!(matches!(
        Record::open(&data),
        Err(HistoryError::Newer { version: 2 })
    ));
    let clock = FakeClock::new(9_000_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("high", "High"))),
        Box::new(clock.clone()),
    );
    assert!(
        matches!(error, Some(HistoryError::Newer { version: 2 })),
        "{error:?}"
    );
    clock.advance(61);
    run.keep()
        .expect("a newer record is left alone after the first refusal");
    clock.advance(10);
    run.end(&Verdict::Ended, Some(&frames(60.0, 50.0, Some(100))))
        .expect("the end leaves it alone");
    assert_eq!(
        fs::read(history_file(data.path())).expect("read the record"),
        newer
    );
    assert!(!logs.join("sixstar-history.damaged.json").exists());

    // A newer file that appears while a run goes on stops the writes and is left as it is.
    let mid = claimed_data(&root, &root.join("mid"));
    let (mut run, error) = history::begin(
        &mid,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    fs::write(history_file(mid.path()), newer).expect("replace the record with a newer one");
    clock.advance(61);
    assert!(matches!(
        run.keep(),
        Err(HistoryError::Newer { version: 2 })
    ));
    clock.advance(61);
    run.keep().expect("left alone after the first refusal");
    run.end(&Verdict::Ended, None)
        .expect("left alone at the end");
    assert_eq!(
        fs::read(history_file(mid.path())).expect("read the record"),
        newer
    );
    assert!(
        !mid.path()
            .join("logs/sixstar-history.damaged.json")
            .exists()
    );
}

#[test]
fn a_damaged_record_is_moved_aside_and_a_new_one_begins() {
    let root = scratch("history-damaged");
    let cases: [(&str, &[u8]); 3] = [
        ("not json", b"not json {"),
        ("truncated", br#"{"version": 1, "total": 5, "runs": [{"#),
        (
            "wrong type",
            br#"{"version": 1, "total": "many", "runs": []}"#,
        ),
    ];
    for (label, bytes) in cases {
        let data = claimed_data(
            &root,
            &root.join(format!("data-{}", label.replace(' ', "-"))),
        );
        let logs = data.path().join("logs");
        fs::create_dir_all(&logs).expect("make the logs folder");
        fs::write(history_file(data.path()), bytes).expect("write a damaged record");
        fs::write(logs.join("sixstar-history.damaged.json"), b"older").expect("older damaged");
        let record = Record::open(&data).expect("open a damaged record");
        assert_eq!(record.total(), 0, "{label}");
        assert!(record.runs().is_empty(), "{label}");
        assert_eq!(
            fs::read(logs.join("sixstar-history.damaged.json")).expect("the damaged file"),
            bytes,
            "{label}: the damaged file was not kept, replacing the older one"
        );
        assert!(
            !history_file(data.path()).exists(),
            "{label}: a new record before a run"
        );
        let clock = FakeClock::new(100, true);
        let (run, error) = history::begin(
            &data,
            played("larp", "v1.3.1", Some(("high", "High"))),
            Box::new(clock),
        );
        assert!(error.is_none(), "{label}: {error:?}");
        run.end(&Verdict::Ended, None).expect("end the new run");
        let record = Record::open(&data).expect("open the new record");
        assert_eq!(record.runs().len(), 1, "{label}");
        assert_eq!(record.last().map(|run| run.ending), Some(Ending::ByItself));
        assert!(!logs.join("sixstar-history.json.tmp").exists(), "{label}");
    }

    // An unreadable record: a folder in its place holds no file to read, and is moved aside too.
    let data = claimed_data(&root, &root.join("data-folder"));
    let logs = data.path().join("logs");
    fs::create_dir_all(logs.join("sixstar-history.json/inside"))
        .expect("a folder in place of the record");
    fs::write(logs.join("sixstar-history.damaged.json"), b"older").expect("older damaged");
    let record = Record::open(&data).expect("open an unreadable record");
    assert_eq!(record.total(), 0);
    assert_eq!(record.runs(), []);
    assert!(!history_file(data.path()).exists());
    assert!(
        logs.join("sixstar-history.damaged.json").is_dir(),
        "the unreadable record was not moved aside"
    );
    let (run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(FakeClock::new(100, true)),
    );
    assert!(error.is_none(), "{error:?}");
    run.end(&Verdict::Ended, None).expect("end the new run");
    let record = Record::open(&data).expect("open the new record");
    assert_eq!(record.runs().len(), 1);
}

/// A record that cannot be read for a moment is no damaged one: it stays, with the older damaged
/// copy beside it, and once it can be read again a run counts onto it. A link that leads to itself
/// stands in for the moment.
#[cfg(unix)]
#[test]
fn a_record_that_cannot_be_read_for_a_moment_is_left_alone() {
    let root = scratch("history-held");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(100, true);
    let (run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(50);
    run.end(&Verdict::Ended, None).expect("end the first run");
    let file = history_file(data.path());
    let whole = root.join("whole");
    let older = data.path().join("logs/sixstar-history.damaged.json");
    fs::write(&older, b"older").expect("older damaged");
    fs::rename(&file, &whole).expect("take the record away");
    std::os::unix::fs::symlink(&file, &file).expect("a link to itself");

    let refused = Record::open(&data);
    assert!(
        matches!(&refused, Err(HistoryError::File { path, .. }) if *path == file),
        "{refused:?}"
    );
    let (run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(
        matches!(error, Some(HistoryError::File { .. })),
        "{error:?}"
    );
    assert!(file.is_symlink(), "the record was moved");
    assert_eq!(fs::read(&older).expect("the older copy"), b"older");

    fs::rename(&whole, &file).expect("bring the record back");
    clock.advance(30);
    run.end(&Verdict::Ended, None).expect("end the second run");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.total(), 80);
    let lengths: Vec<u64> = record.runs().iter().map(|run| run.length).collect();
    assert_eq!(lengths, [50, 30]);
}

#[test]
fn a_history_write_that_fails_is_reported_and_changes_nothing() {
    let root = scratch("history-full");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(6_000_000, true);
    let (old, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(10);
    old.end(&Verdict::Ended, None).expect("end the old run");
    let before = fs::read(history_file(data.path())).expect("read the old record");

    block_history_writes(data.path());
    clock.advance(100);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(
        matches!(error, Some(HistoryError::File { .. })),
        "the start's write was not reported: {error:?}"
    );
    clock.advance(65);
    assert!(matches!(run.keep(), Err(HistoryError::File { .. })));
    clock.advance(5);
    assert!(matches!(
        run.end(&Verdict::Stopped, None),
        Err(HistoryError::File { .. })
    ));
    assert_eq!(
        fs::read(history_file(data.path())).expect("read the record"),
        before,
        "a failed write changed the record"
    );
    let record = Record::open(&data).expect("open the old record");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(record.total(), 10);
}

#[test]
fn a_failed_start_write_is_made_up_later_and_a_failed_end_leaves_a_cut_off_entry() {
    let root = scratch("history-retry");
    // A record that could not be written at the start is written at the next minute and the end.
    let data = claimed_data(&root, &root.join("start-fails"));
    let clock = FakeClock::new(7_000_000, true);
    block_history_writes(data.path());
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("high", "High"))),
        Box::new(clock.clone()),
    );
    assert!(
        matches!(error, Some(HistoryError::File { .. })),
        "{error:?}"
    );
    unblock_history_writes(data.path());
    clock.advance(70);
    run.keep().expect("the next minute writes the entry");
    let locks = hold_game(data.path());
    let record = Record::open(&data).expect("open the running record");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((70, Ending::Running))
    );
    assert_eq!(record.total(), 70);
    drop(locks);
    clock.advance(20);
    run.end(
        &Verdict::Crashed(Crash {
            code: None,
            line: None,
            known: None,
        }),
        Some(&frames(30.0, 20.0, None)),
    )
    .expect("the end writes the whole run");
    let record = Record::open(&data).expect("open the record");
    let run = record.last().expect("the run");
    assert_eq!((run.length, run.ending), (90, Ending::Crashed));
    assert_eq!((run.average, run.lowest), (Some(30.0), Some(20.0)));
    assert_eq!(record.total(), 90);

    // A record whose end cannot be written keeps the last entry, closed as cut off later.
    let data = claimed_data(&root, &root.join("end-fails"));
    let clock = FakeClock::new(8_000_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(70);
    run.keep().expect("keep the run");
    block_history_writes(data.path());
    clock.advance(30);
    assert!(matches!(
        run.end(&Verdict::Ended, Some(&frames(60.0, 50.0, Some(100)))),
        Err(HistoryError::File { .. })
    ));
    unblock_history_writes(data.path());
    let record = Record::open(&data).expect("open the record");
    let run = record.last().expect("the last entry");
    assert_eq!(run.length, 70, "the length last written");
    assert_eq!(run.ending, Ending::CutOff);
    assert_eq!(run.average, None);
    assert_eq!(record.total(), 70);
}

#[test]
fn the_comparison_groups_by_build_version_and_preset_and_compares_disjoint_ranges_of_three() {
    let root = scratch("history-comparison");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(9_000_000, true);
    let high = Some(("high", "High"));
    let very_high = Some(("very-high", "Very High"));
    let low = Some(("low", "Low"));
    let balanced = Some(("balanced", "Balanced"));
    let cases = [
        SessionCase {
            build: "larp",
            version: "v1.3.1",
            preset: high,
            averages: &[50.0, 52.0, 100.0],
        },
        SessionCase {
            build: "larp",
            version: "v1.3.1",
            preset: very_high,
            averages: &[120.0, 130.0, 140.0],
        },
        SessionCase {
            build: "larp",
            version: "v1.3.2",
            preset: high,
            averages: &[200.0, 210.0, 220.0],
        },
        SessionCase {
            build: "larp",
            version: "v1.3.1",
            preset: low,
            averages: &[300.0, 310.0],
        },
        SessionCase {
            build: "larp",
            version: "v1.3.1",
            preset: balanced,
            averages: &[100.0, 101.0, 102.0],
        },
    ];
    for case in cases {
        for &average in case.averages {
            let (run, error) = history::begin(
                &data,
                played(case.build, case.version, case.preset),
                Box::new(clock.clone()),
            );
            assert!(error.is_none(), "{error:?}");
            clock.advance(10);
            run.end(&Verdict::Ended, Some(&frames(average, average - 5.0, None)))
                .expect("end the session");
        }
    }
    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.runs().len(), 14);
    assert_eq!(record.total(), 140);
    let starts: Vec<u64> = record.sessions().map(|run| run.started).collect();
    assert!(
        starts.windows(2).all(|pair| pair[0] > pair[1]),
        "sessions are not newest first: {starts:?}"
    );
    let comparison = record.comparison();
    assert_eq!(comparison.groups.len(), 5);
    let index = |version: &str, choice: Option<(&str, &str)>| -> usize {
        let wanted = choice.map(|(id, name)| PresetInfo {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        });
        comparison
            .groups
            .iter()
            .position(|group| {
                group.build_name == "larp"
                    && group.build_version == version
                    && group.preset == wanted
            })
            .expect("the group")
    };
    let a = index("v1.3.1", high);
    let b = index("v1.3.1", very_high);
    let c = index("v1.3.2", high);
    let d = index("v1.3.1", low);
    let e = index("v1.3.1", balanced);
    let check = |at: usize, count: usize, lowest: f64, highest: f64, middle: f64| {
        let group = &comparison.groups[at];
        assert_eq!(group.count, count);
        assert_eq!(group.lowest, lowest);
        assert_eq!(group.highest, highest);
        assert_eq!(group.middle, middle);
    };
    check(a, 3, 50.0, 100.0, 52.0);
    check(b, 3, 120.0, 140.0, 130.0);
    check(c, 3, 200.0, 220.0, 210.0);
    check(d, 2, 300.0, 310.0, 305.0);
    check(e, 3, 100.0, 102.0, 101.0);

    // A vs E touches at 100; D has only two sessions; B and C share only the build name, and A
    // and C differ only in the build's version: none of those is compared.
    let mut differences: Vec<(usize, usize, f64)> = comparison
        .differences
        .iter()
        .map(|difference| (difference.faster, difference.slower, difference.gap))
        .collect();
    differences.sort_by_key(|&(faster, slower, _)| (faster, slower));
    let mut expected = vec![(b, a, 78.0), (c, a, 158.0), (b, e, 29.0)];
    expected.sort_by_key(|&(faster, slower, _)| (faster, slower));
    assert_eq!(differences, expected);
}

/// Runs of two own builds and the official larp with one name are not compared with each other.
#[test]
fn the_comparison_keeps_two_own_builds_of_one_name_apart() {
    let root = scratch("history-two-own");
    let data = claimed_data(&root, &root.join("data"));
    let clock = FakeClock::new(9_100_000, true);
    let builds = [
        (
            Some("larp-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            &[10.0, 11.0, 12.0][..],
        ),
        (
            Some("larp-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            &[50.0, 51.0, 52.0][..],
        ),
        (None, &[90.0, 91.0, 92.0][..]),
    ];
    for (id, averages) in builds {
        for &average in averages {
            let (run, error) = history::begin(
                &data,
                Played {
                    build: BuildInfo {
                        id: id.map(str::to_owned),
                        name: "larp".to_owned(),
                        version: "v1".to_owned(),
                    },
                    preset: None,
                    log: None,
                },
                Box::new(clock.clone()),
            );
            assert!(error.is_none(), "{error:?}");
            clock.advance(10);
            run.end(&Verdict::Ended, Some(&frames(average, average - 5.0, None)))
                .expect("end the session");
        }
    }
    let record = Record::open(&data).expect("open the record");
    let comparison = record.comparison();
    assert_eq!(comparison.groups.len(), 3, "{:?}", comparison.groups);
    assert!(
        comparison.differences.is_empty(),
        "{:?}",
        comparison.differences
    );
}

/// The record is renamed over the old one, never written through a link a person's file sits
/// behind; a valid record behind a link is read as it is.
#[cfg(unix)]
#[test]
fn the_history_record_is_never_written_through_a_link() {
    let root = scratch("history-link");
    let data = claimed_data(&root, &root.join("data"));
    let logs = data.path().join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    let precious = root.join("precious.json");
    let content = br#"{"version": 1, "total": 5, "runs": []}"#;
    fs::write(&precious, content).expect("write the person's file");
    symlink(&precious, logs.join("sixstar-history.json")).expect("link the record to it");

    let record = Record::open(&data).expect("open through the link");
    assert_eq!(
        record.total(),
        5,
        "a valid record behind a link is read as it is"
    );
    let clock = FakeClock::new(10, true);
    let (run, error) = history::begin(&data, played("larp", "v1.3.1", None), Box::new(clock));
    assert!(error.is_none(), "{error:?}");
    run.end(&Verdict::Ended, None).expect("end the run");
    assert_eq!(
        fs::read(&precious).expect("the person's file"),
        content,
        "the record was written through the link"
    );
    let meta = fs::symlink_metadata(logs.join("sixstar-history.json")).expect("the record");
    assert!(
        !meta.file_type().is_symlink(),
        "the link stayed in place of the record"
    );
    let record = Record::open(&data).expect("open the new record");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(record.total(), 5);
}

// Windows refuses to rename a folder while the claim's lock file is open in it.
/// The record writes only into the data folder it claims: a folder swapped at the same path or a
/// drive gone from it gets no `logs/`, no new record and no damaged file moved aside, and the real
/// folder's record stays as it was left.
#[cfg(unix)]
#[test]
fn the_record_writes_nothing_into_another_folder_at_the_path() {
    // Another folder lies at the path when the run ends, holding a damaged record of its own.
    let root = scratch("history-swapped");
    let data = claimed_data(&root, &root.join("data"));
    let old = root.join("original");
    let clock = FakeClock::new(1_200_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("high", "High"))),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    clock.advance(65);
    run.keep().expect("keep the run");
    fs::rename(data.path(), &old).expect("move the data folder away");
    let new_logs = data.path().join("logs");
    fs::create_dir_all(&new_logs).expect("the swapped-in folder's logs");
    let other_record: &[u8] = b"not a record {";
    let other_older: &[u8] = b"other older";
    fs::write(new_logs.join("sixstar-history.json"), other_record).expect("the other damaged file");
    fs::write(new_logs.join("sixstar-history.damaged.json"), other_older)
        .expect("the other older damaged file");
    let opened = Record::open(&data);
    assert!(
        matches!(opened, Err(HistoryError::Changed { .. })),
        "another folder was read: {opened:?}"
    );
    assert_eq!(
        fs::read(new_logs.join("sixstar-history.json")).expect("the other damaged file"),
        other_record,
        "another folder had its damaged record moved aside"
    );
    assert_eq!(
        fs::read(new_logs.join("sixstar-history.damaged.json")).expect("the other damaged file"),
        other_older,
        "another folder had its damaged record replaced"
    );
    assert!(!new_logs.join("sixstar-history.json.tmp").exists());
    clock.advance(60);
    let ended = run.end(&Verdict::Ended, Some(&frames(60.0, 50.0, None)));
    assert!(
        matches!(ended, Err(HistoryError::Changed { .. })),
        "the end wrote into another folder: {ended:?}"
    );
    assert_eq!(
        fs::read(new_logs.join("sixstar-history.json")).expect("the other damaged file"),
        other_record,
        "the end wrote a record into another folder"
    );
    assert!(!new_logs.join("sixstar-history.json.tmp").exists());
    drop(data);
    let moved = claimed_data(&root, &old);
    let record = Record::open(&moved).expect("open the moved folder");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, Ending::CutOff)),
        "the real folder's entry kept its last written length and was closed once"
    );
    assert_eq!(record.total(), 65);

    // Nothing lies at the path any more: neither the end nor an opening makes a folder there.
    let root = scratch("history-gone");
    let data = claimed_data(&root, &root.join("data"));
    let pulled = root.join("pulled");
    let clock = FakeClock::new(1_300_000, true);
    let (run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", None),
        Box::new(clock.clone()),
    );
    assert!(error.is_none(), "{error:?}");
    fs::rename(data.path(), &pulled).expect("the drive leaves");
    clock.advance(30);
    let ended = run.end(&Verdict::Stopped, None);
    assert!(
        matches!(ended, Err(HistoryError::Changed { .. })),
        "the end wrote where the drive had been: {ended:?}"
    );
    assert!(
        !data.path().exists(),
        "the end made a folder where the drive had been"
    );
    assert!(matches!(
        Record::open(&data),
        Err(HistoryError::Changed { .. })
    ));
    assert!(
        !data.path().exists(),
        "opening made a folder where the drive had been"
    );
}

/// A record renamed into place before its folder's own flush fails is still written: the run is
/// one entry brought up to date in place, never closed and added again with its whole length.
#[cfg(target_os = "linux")]
#[test]
fn a_record_renamed_before_its_folders_flush_fails_is_written_once() {
    let root = scratch("history-unflushed");
    let data_path = root.join("data");
    let logs = data_path.join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    // A folder its owner can write in but not open for a flush: the rename lands, the flush fails.
    fs::set_permissions(&logs, fs::Permissions::from_mode(0o300))
        .expect("a logs folder that cannot be opened for its flush");
    let data = claimed_data(&root, &data_path);
    let clock = FakeClock::new(1_400_000, true);
    let (mut run, error) = history::begin(
        &data,
        played("larp", "v1.3.1", Some(("high", "High"))),
        Box::new(clock.clone()),
    );
    let started = matches!(error, Some(HistoryError::File { .. }));
    clock.advance(60);
    let kept = matches!(run.keep(), Err(HistoryError::File { .. }));
    clock.advance(60);
    let kept_again = matches!(run.keep(), Err(HistoryError::File { .. }));
    clock.advance(30);
    let ended = matches!(
        run.end(&Verdict::Ended, Some(&frames(60.0, 50.0, Some(100)))),
        Err(HistoryError::File { .. })
    );
    fs::set_permissions(&logs, fs::Permissions::from_mode(0o700))
        .expect("let the folder be opened again");
    assert!(started, "the start's flush failure was not reported");
    assert!(kept, "the first minute's flush failure was not reported");
    assert!(
        kept_again,
        "the second minute's flush failure was not reported"
    );
    assert!(ended, "the end's flush failure was not reported");
    let record = Record::open(&data).expect("open the record");
    assert_eq!(record.runs().len(), 1, "the run was added more than once");
    let run = record.last().expect("the run");
    assert_eq!((run.length, run.ending), (150, Ending::ByItself));
    assert_eq!(
        (run.average, run.lowest, run.video_memory),
        (Some(60.0), Some(50.0), Some(100))
    );
    assert_eq!(record.total(), 150, "the length was counted more than once");
    assert_eq!(record.sessions().count(), 1);
}

#[test]
fn the_lists_switch_is_off_by_default_and_advanced_turns_it_off() {
    let mut settings = Settings::default();
    assert!(!settings.lists_off);
    let root = scratch("lists-off");
    let config = root.join("config");
    fs::create_dir_all(&config).expect("create the config folder");
    // An older settings file without the field loads with the lists on.
    fs::write(
        config.join("settings.json"),
        r#"{"version": 1, "sandbox_off": true}"#,
    )
    .expect("write an older settings file");
    let loaded = Settings::load(&config);
    assert!(loaded.unreadable.is_none());
    assert!(!loaded.settings.lists_off);
    assert!(loaded.settings.sandbox_off);

    settings.lists_off = true;
    settings.save(&config).expect("save the settings");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(config.join("settings.json")).expect("read the saved settings"),
    )
    .expect("parse the saved settings");
    assert_eq!(saved["lists_off"], true);
    assert!(Settings::load(&config).settings.lists_off);

    // A window that read the file before the switch turned on keeps the switch.
    let read = Settings::default();
    let merged = settings.clone().on_top_of(&read, read.clone());
    assert!(merged.lists_off);
    // Advanced's back to recommended turns the switch off again, with the sandbox.
    let mut reset = settings;
    reset.sandbox_off = true;
    assert!(reset.reset(Section::Advanced));
    assert!(!reset.lists_off);
    assert!(!reset.sandbox_off);
    assert!(!reset.reset(Section::Advanced));
}
