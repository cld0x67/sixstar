//! The Windows start: what `larp.exe` is started with, and starts of the probe, a stand-in for it,
//! in the job that holds the game. No test starts larp or a game.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::builds;
use sixstar::engine::hardware;
use sixstar::engine::launch::graphics::Planned;
use sixstar::engine::launch::graphics::Target;
use sixstar::engine::launch::{self, Game, Inputs, Outcome, PlanError, Start, StartError};
use sixstar::engine::list::{CardMaker, Fault, Larp, Lists, Setting, System};
use sixstar::engine::setup::Ready;
use sixstar::engine::state::Settings;
use sixstar::engine::state::history;
use sixstar::engine::state::{DataFolder, Folders, State};
use sixstar::engine::watch::{Crash, Verdict};
use tempfile::TempDir;

use crate::clock::FakeClock;
use crate::stand_in;

/// The folder of a fixture that a launcher started by a test reads.
const ROOT: &str = "SIXSTAR_TEST_ROOT";

fn probe() -> PathBuf {
    stand_in::built("tests/launch/windows_probe.rs", "probe", &[])
}

/// A data folder with a finished setup whose `larp.exe` is the probe, and a game folder.
struct Fixture {
    root: PathBuf,
    ready: Ready,
    data: PathBuf,
    log: PathBuf,
    _folder: Option<TempDir>,
}

impl Fixture {
    fn new(larp_name: &str) -> Self {
        let folder = TempDir::with_prefix("person-").expect("a folder for the test");
        let root = fs::canonicalize(folder.path()).expect("the folder exists");
        let fixture = Self {
            _folder: Some(folder),
            ..Self::at(root, larp_name)
        };
        fs::create_dir_all(fixture.ready.larp.join("bin")).expect("make bin");
        for part in ["shader-replace", "dlss", "fsr"] {
            fs::create_dir_all(fixture.ready.larp.join("bin").join(part)).expect("make a part");
        }
        fs::copy(probe(), &fixture.ready.larp_exe).expect("place the probe");
        fs::create_dir_all(fixture.log.parent().expect("the logs' folder")).expect("make logs");
        fs::create_dir_all(fixture.root.join("Game")).expect("make the game's folder");
        fixture
    }

    /// The fixture another process of the test made, which that process removes.
    fn at(root: PathBuf, larp_name: &str) -> Self {
        let larp = root.join(larp_name);
        let data = root.join("data");
        Self {
            ready: Ready {
                larp_exe: larp.join("bin").join("larp.exe"),
                larp,
                maker: Some(CardMaker::Nvidia),
                saves: data.join("game").join("data"),
                caches: data.join("game").join("cache").join("larp-windows"),
                official: true,
                set_aside: BTreeSet::new(),
                put_back: BTreeSet::new(),
            },
            log: data.join("logs").join("run.log"),
            data,
            root,
            _folder: None,
        }
    }

    /// The game's exe, whose name says how the probe ends.
    fn game(&self, name: &str) -> PathBuf {
        let exe = self.root.join("Game").join(name);
        fs::write(&exe, "MZ").expect("write the game's exe");
        exe
    }

    fn plan(
        &self,
        settings: &Settings,
        preset: &[Setting],
        exe: &Path,
    ) -> Result<Start, PlanError> {
        launch::plan(&Inputs {
            settings,
            preset,
            ready: &self.ready,
            exe,
            data_folder: &self.data,
            log: &self.log,
            build: None,
        })
    }

    fn start(&self, name: &str) -> Game {
        let start = self
            .plan(&Settings::default(), &[], &self.game(name))
            .expect("the start");
        launch::start(&start).expect("the game starts")
    }

    /// The fixture's data folder claimed as normal play claims it, judged against a stand-in game.
    fn data_folder(&self) -> DataFolder {
        let config = self.root.join("config");
        fs::create_dir_all(&config).expect("make the config folder");
        let mut settings = Settings::default();
        settings.game_folder = Some(self.root.join("Game"));
        settings.game_exe = Some(self.root.join("Game").join("game.exe"));
        settings.save(&config).expect("save the settings");
        let folders = Folders {
            config,
            data: self.data.clone(),
        };
        let mut state = State::open(folders).expect("open the folders");
        let data = state.judge().expect("judge the data folder");
        drop(state);
        data
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// The ids the probes printed, in order.
    fn ids(&self) -> Vec<String> {
        self.log()
            .lines()
            .filter_map(|line| line.strip_prefix("probe pid "))
            .map(str::to_owned)
            .collect()
    }
}

fn text(path: &Path) -> String {
    path.to_str().expect("a Unicode path").to_owned()
}

/// The start larp's Windows package gets for this fixture, with `more` set besides.
fn expected(fixture: &Fixture, exe: &Path, more: &[(&str, &str)]) -> Start {
    let bin = fixture.ready.larp.join("bin");
    let mut variables: BTreeMap<OsString, OsString> = [
        ("LARP_CACHE_DIR", text(&fixture.ready.caches)),
        (
            "LARP_CONTROLS_INI",
            text(&fixture.ready.saves.join("00000000").join("controls.ini")),
        ),
        ("LARP_DATA_DIR", text(&fixture.ready.saves)),
        ("LARP_DLSS_PATH", text(&bin.join("dlss"))),
        ("LARP_FSR_PATH", text(&bin.join("fsr"))),
        ("LARP_SAFE_MODE", "0".to_owned()),
        ("LARP_SHADER_REPLACE", text(&bin.join("shader-replace"))),
        ("LARP_TRAINER", "1".to_owned()),
    ]
    .into_iter()
    .map(|(name, value)| (name.into(), value.into()))
    .collect();
    for (name, value) in more {
        variables.insert((*name).into(), (*value).into());
    }
    Start {
        program: bin.join("larp.exe"),
        arguments: vec!["run".into(), exe.into(), "--execute".into()],
        folder: fixture.ready.larp.clone(),
        variables,
        log: fixture.log.clone(),
        data_folder: fixture.data.clone(),
        graphics: Planned::default(),
        overrides: sixstar::engine::list::Overrides::strict(),
        let_through: sixstar::engine::list::LetThrough::default(),
        left_out: Vec::new(),
        set_aside: BTreeSet::new(),
        put_back: BTreeSet::new(),
        build: None,
    }
}

/// Compares the start's fields the old expectations name; the planned files have their own
/// tests.
fn assert_start_eq(start: &Start, expected: &Start) {
    assert_eq!(start.program, expected.program);
    assert_eq!(start.arguments, expected.arguments);
    assert_eq!(start.folder, expected.folder);
    assert_eq!(start.variables, expected.variables);
    assert_eq!(start.log, expected.log);
    assert_eq!(start.data_folder, expected.data_folder);
}

fn preset() -> Vec<Setting> {
    vec![
        Setting::new("--console", "series-s").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "30").expect("on the table"),
    ]
}

/// The last line of `file` whose key is `key`.
fn last_value(file: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    text.lines().rev().find_map(|line| {
        let (name, _) = line.split_once('=')?;
        (name.trim() == key).then(|| line.trim().to_owned())
    })
}

/// Whether Windows lists a process of this id.
fn is_alive(id: &str) -> bool {
    let output = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {id}"), "/NH", "/FO", "CSV"])
        .output()
        .expect("start tasklist");
    String::from_utf8_lossy(&output.stdout).contains(&format!("\"{id}\""))
}

/// Looks again and again, for `within` at the most.
fn wait_until(what: &str, within: Duration, mut holds: impl FnMut() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < within, "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The game's end, within `within`; a game still running then is stopped and the test fails.
fn end_of(game: Game, within: Duration) -> Outcome {
    let start = Instant::now();
    while !game.has_ended() {
        if start.elapsed() > within {
            drop(game.stop());
            panic!("the game still runs after {within:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    game.wait()
}

#[test]
fn the_start_is_larps_own_for_each_maker() {
    let fixture = Fixture::new("larp");
    let exe = fixture.game("game.exe");
    let mut ready = fixture.ready.clone();
    for (maker, more) in [
        (CardMaker::Nvidia, [].as_slice()),
        (CardMaker::Amd, [].as_slice()),
        // The Arc package's launcher asks the driver for its crash reports.
        (CardMaker::Intel, [("LARP_D3D12_DRED", "1")].as_slice()),
    ] {
        ready.maker = Some(maker);
        let start = launch::plan(&Inputs {
            settings: &Settings::default(),
            preset: &preset(),
            ready: &ready,
            exe: &exe,
            data_folder: &fixture.data,
            log: &fixture.log,
            build: None,
        })
        .expect("the start");
        assert_start_eq(&start, &expected(&fixture, &exe, more));
    }

    // A card of a maker no list names, on a list that gives every maker on Windows one file: the
    // release is that list's first, and its start is that maker's.
    let config = fixture.root.join("config");
    fs::create_dir_all(&config).expect("make the config folder");
    let mut list = Lists::open(&config).current().clone();
    let shared = list
        .larp
        .iter()
        .find(|larp| larp.system == System::Windows)
        .map(|larp| larp.file.clone())
        .expect("a Windows larp");
    for larp in list
        .larp
        .iter_mut()
        .filter(|larp| larp.system == System::Windows)
    {
        larp.file = shared.clone();
    }
    let chosen = Larp::for_card(&list.larp, System::Windows, None).expect("the shared release");
    ready.maker = Some(chosen.maker);
    let start = launch::plan(&Inputs {
        settings: &Settings::default(),
        preset: &preset(),
        ready: &ready,
        exe: &exe,
        data_folder: &fixture.data,
        log: &fixture.log,
        build: None,
    })
    .expect("the start");
    assert_start_eq(&start, &expected(&fixture, &exe, &[]));
}

#[test]
fn a_package_without_its_model_folders_names_none_of_them() {
    let fixture = Fixture::new("larp");
    for part in ["shader-replace", "dlss", "fsr"] {
        fs::remove_dir(fixture.ready.larp.join("bin").join(part)).expect("take a part away");
    }
    let exe = fixture.game("game.exe");
    let start = fixture
        .plan(&Settings::default(), &preset(), &exe)
        .expect("the start");
    let mut expected = expected(&fixture, &exe, &[]);
    for name in ["LARP_DLSS_PATH", "LARP_FSR_PATH", "LARP_SHADER_REPLACE"] {
        expected.variables.remove(&OsString::from(name));
    }
    assert_start_eq(&start, &expected);
}

/// larp's own launcher reads these; the start never does.
#[test]
fn the_start_reads_none_of_larps_own_launcher_files() {
    let fixture = Fixture::new("larp");
    let exe = fixture.game("game.exe");
    let before = fixture
        .plan(&Settings::default(), &preset(), &exe)
        .expect("the start");
    let larp = &fixture.ready.larp;
    for (file, text) in [
        ("options.ini", "frame_rate = 40\nstream_budget = 2500\n"),
        ("user.env", "LARP_FSR_FG_VERSION=4\n"),
        ("user.ps1", "$env:LARP_UPSCALER = 'off'\n"),
        ("game-dir.txt", "D:\\Elsewhere\n"),
        ("bin\\launch.ps1", "Write-Host launch\n"),
    ] {
        fs::write(larp.join(file), text).expect("write a file of larp's launcher");
    }
    let after = fixture
        .plan(&Settings::default(), &preset(), &exe)
        .expect("the start");
    assert_eq!(after, before);
}

#[test]
fn windows_refuses_an_invalid_extra_resolution_but_ignores_wayland() {
    let folder = tempfile::tempdir().expect("the test folder");
    let fixture = Fixture::at(folder.path().to_owned(), "larp");
    let exe = folder.path().join("game.exe");
    let mut settings = Settings::default();
    let preset = [Setting::new("LARP_RESOLUTION", "2560x1440").expect("a preset size")];
    let before = fixture.plan(&settings, &preset, &exe).expect("the preset");
    settings
        .wayland_driver_options
        .insert("LARP_RESOLUTION".to_owned(), "1x1".to_owned());
    assert_eq!(fixture.plan(&settings, &preset, &exe).unwrap(), before);
    settings
        .extra_variables
        .insert("LARP_RESOLUTION".to_owned(), "1x1".to_owned());
    let start = fixture
        .plan(&settings, &preset, &exe)
        .expect("the refused entry is left out");
    assert!(
        !start
            .variables
            .contains_key(&OsString::from("LARP_RESOLUTION"))
    );
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, "LARP_RESOLUTION");
    assert_eq!(
        start.left_out[0].why,
        Fault::Value {
            name: "LARP_RESOLUTION",
            value: "1x1".to_owned(),
        }
        .to_string()
    );
}

#[test]
fn a_variable_the_table_refuses_and_a_relative_exe_are_refused() {
    let fixture = Fixture::new("larp");
    let mut settings = Settings::default();
    settings
        .extra_variables
        .insert("LARP_ALLOW_NO_RT".to_owned(), "1".to_owned());
    let start = fixture
        .plan(&settings, &[], &fixture.game("game.exe"))
        .expect("the refused entry is left out");
    assert!(
        !start
            .variables
            .contains_key(&OsString::from("LARP_ALLOW_NO_RT"))
    );
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, "LARP_ALLOW_NO_RT");
    assert_eq!(
        start.left_out[0].why,
        Fault::UnknownSetting("LARP_ALLOW_NO_RT".to_owned()).to_string()
    );
    // A variable of the person's that the table allows wins over the preset's.
    let mut settings = Settings::default();
    settings
        .extra_variables
        .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
    let exe = fixture.game("game.exe");
    let start = fixture.plan(&settings, &preset(), &exe).expect("the start");
    let mut expected = expected(&fixture, &exe, &[]);
    expected
        .variables
        .insert("LARP_FRAME_RATE".into(), "40".into());
    assert_start_eq(&start, &expected);
    let relative = fixture.plan(&Settings::default(), &[], Path::new("Game\\game.exe"));
    assert!(
        matches!(&relative, Err(PlanError::NotAbsolute { path }) if path == Path::new("Game\\game.exe")),
        "{relative:?}"
    );
}

#[test]
fn on_windows_a_typed_name_is_compared_without_letter_case() {
    let fixture = Fixture::new("larp");
    let mut settings = Settings::default();
    settings.lists_off = true;
    for (name, value) in [
        ("larp_data_dir", "Z:\\evil"),
        ("wineprefix", "Z:\\prefix"),
        ("larp_safe_mode", "1"),
        ("--card-budget", "4096"),
        ("card_budget", "8192"),
    ] {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let exe = fixture.game("game.exe");
    let start = fixture.plan(&settings, &[], &exe).expect("the start");
    let expected = expected(&fixture, &exe, &[]);
    assert_eq!(
        start
            .variables
            .get(&OsString::from("LARP_DATA_DIR"))
            .and_then(|value| value.to_str()),
        expected
            .variables
            .get(&OsString::from("LARP_DATA_DIR"))
            .and_then(|value| value.to_str())
    );
    assert!(
        !start
            .variables
            .contains_key(&OsString::from("larp_data_dir")),
        "a case variant was given beside LARP_DATA_DIR"
    );
    assert_eq!(
        start
            .variables
            .get(&OsString::from("LARP_SAFE_MODE"))
            .and_then(|value| value.to_str()),
        Some("0")
    );
    assert!(
        !start
            .variables
            .contains_key(&OsString::from("larp_safe_mode")),
        "a case variant was given beside LARP_SAFE_MODE"
    );
    for name in ["larp_data_dir", "larp_safe_mode", "wineprefix"] {
        assert!(
            start
                .let_through
                .taken
                .iter()
                .any(|taken| taken.eq_ignore_ascii_case(name)),
            "{name} was not named taken: {:?}",
            start.let_through.taken
        );
    }
    assert!(
        start.arguments.windows(2).any(|pair| {
            pair[0].to_str() == Some("--card-budget") && pair[1].to_str() == Some("8192")
        }),
        "{:?}",
        start.arguments
    );
    let shown = start.to_string();
    assert!(shown.contains("taken by SixStar"), "{shown}");
}

#[test]
fn file_only_settings_and_default_sentinels_stay_off_the_windows_start() {
    let fixture = Fixture::new("larp");
    let mut settings = Settings::default();
    for (name, value) in [
        ("gamma", "15"),
        ("style", "new"),
        ("LARP_RESOLUTION", "default"),
        ("LARP_FRAME_GENERATION", "default"),
        ("PROTON_LOG", "1"),
    ] {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let preset = [
        Setting::new("gamma", "15").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "default").expect("on the table"),
        Setting::new("LARP_FRAME_GENERATION", "default").expect("on the table"),
        Setting::new("--console", "series-x").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "75").expect("on the table"),
    ];
    let exe = fixture.game("game.exe");
    let start = fixture.plan(&settings, &preset, &exe).expect("the start");
    assert_eq!(
        start.arguments,
        [
            OsString::from("run"),
            exe.into_os_string(),
            OsString::from("--execute"),
        ]
    );
    for (name, value) in [("PROTON_LOG", "1"), ("LARP_FRAME_RATE", "75")] {
        assert_eq!(
            start
                .variables
                .get(&OsString::from(name))
                .and_then(|value| value.to_str()),
            Some(value),
            "{name}"
        );
    }
    assert!(
        start
            .variables
            .contains_key(&OsString::from("LARP_DATA_DIR"))
    );
    assert!(
        start
            .variables
            .values()
            .all(|value| value.to_str() != Some("default"))
    );
    for hidden in ["gamma", "style", "LARP_RESOLUTION", "LARP_FRAME_GENERATION"] {
        assert!(
            !start.variables.contains_key(&OsString::from(hidden)),
            "{hidden}"
        );
    }
    let settings_file = start
        .graphics
        .files
        .iter()
        .find(|file| file.name == "settings.ini")
        .expect("settings.ini");
    assert_eq!(
        String::from_utf8_lossy(&settings_file.bytes),
        "[picture]\nresolution = default\ngamma = 15\nframe_generation = default\n"
    );
    let menu = start
        .graphics
        .files
        .iter()
        .find(|file| file.name == "menu_style.ini")
        .expect("menu_style.ini");
    assert_eq!(
        String::from_utf8_lossy(&menu.bytes),
        "console = series-x\nstyle = new\nprompts = auto\nds_triggers = 1\n"
    );
}

#[test]
fn literal_default_on_debug_variables_reaches_the_windows_start() {
    let fixture = Fixture::new("larp");
    let mut settings = Settings::default();
    settings
        .extra_variables
        .insert("DXVK_HUD".to_owned(), "default".to_owned());
    settings
        .extra_variables
        .insert("WINEDEBUG".to_owned(), "default".to_owned());
    let preset = [
        Setting::new("PROTON_LOG", "default").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "default").expect("on the table"),
    ];
    let exe = fixture.game("game.exe");
    let start = fixture.plan(&settings, &preset, &exe).expect("the start");
    for name in ["PROTON_LOG", "DXVK_HUD", "WINEDEBUG"] {
        assert_eq!(
            start
                .variables
                .get(&OsString::from(name))
                .and_then(|value| value.to_str()),
            Some("default"),
            "{name}"
        );
    }
    assert!(
        !start
            .variables
            .contains_key(&OsString::from("LARP_RESOLUTION"))
    );
    assert!(start.arguments.iter().all(|argument| argument != "default"));
}

#[test]
fn print_start_shows_the_windows_start() {
    let fixture = Fixture::new("larp");
    let exe = fixture.game("game.exe");
    let start = fixture
        .plan(&Settings::default(), &preset(), &exe)
        .expect("the start");
    let larp = text(&fixture.ready.larp);
    let expected = format!(
        "program: {larp}\\bin\\larp.exe\n\
         arguments:\n  run\n  {exe}\n  --execute\n\
         folder: {larp}\n\
         variables, over the launcher's own without its LARP_*:\n\
         \x20 LARP_CACHE_DIR={caches}\n\
         \x20 LARP_CONTROLS_INI={controls}\n\
         \x20 LARP_DATA_DIR={saves}\n\
         \x20 LARP_DLSS_PATH={larp}\\bin\\dlss\n\
         \x20 LARP_FSR_PATH={larp}\\bin\\fsr\n\
         \x20 LARP_SAFE_MODE=0\n\
         \x20 LARP_SHADER_REPLACE={larp}\\bin\\shader-replace\n\
         \x20 LARP_TRAINER=1\n\
         log: {log}\n\
         sandbox: none on Windows\n\
         graphics files:\n\
         \x20 settings.ini: frame_rate = 30\n\
         \x20 menu_style.ini: console = series-s, prompts = auto, ds_triggers = 1\n\
         \x20 controls.ini: (none)\n",
        exe = text(&exe),
        caches = text(&fixture.ready.caches),
        controls = text(&fixture.ready.saves.join("00000000").join("controls.ini")),
        saves = text(&fixture.ready.saves),
        log = text(&fixture.log),
    );
    assert_eq!(start.to_string(), expected);
}

/// Paths with spaces, letters beyond ASCII and the characters `cmd` would read reach larp exactly,
/// and no `LARP_*` of the launcher's own does.
#[test]
#[ignore = "the launcher with variables of its own that the next test starts"]
fn launcher_with_larp_variables_of_its_own() {
    let fixture = Fixture::at(
        PathBuf::from(env::var_os(ROOT).expect("only a test starts this")),
        "Größe & (Test) ^!%",
    );
    let exe = fixture.root.join("Game").join("My Game & Co (x) ^!%.exe");
    let start = fixture
        .plan(&Settings::default(), &[], &exe)
        .expect("the start");
    let game = launch::start(&start).expect("the game starts");
    assert_eq!(
        end_of(game, Duration::from_secs(30)).ending.verdict,
        Verdict::Ended
    );
}

#[test]
fn paths_reach_larp_exactly_and_the_launchers_own_larp_variables_do_not() {
    let fixture = Fixture::new("Größe & (Test) ^!%");
    let exe = fixture.game("My Game & Co (x) ^!%.exe");
    let status = Command::new(env::current_exe().expect("the test knows its own file"))
        .args([
            "--exact",
            "windows::launcher_with_larp_variables_of_its_own",
            "--ignored",
        ])
        .env(ROOT, &fixture.root)
        .env("LARP_LEFTOVER", "1")
        .env("larp_frame_rate", "144")
        .status()
        .expect("start the launcher");
    assert!(status.success(), "{status}");
    let larp = text(&fixture.ready.larp);
    let said: Vec<String> = fixture
        .log()
        .lines()
        .take_while(|line| *line != "probe started")
        .map(str::to_owned)
        .collect();
    let expected = [
        "argument run".to_owned(),
        format!("argument {}", text(&exe)),
        "argument --execute".to_owned(),
        format!("variable LARP_CACHE_DIR={}", text(&fixture.ready.caches)),
        format!(
            "variable LARP_CONTROLS_INI={}",
            text(&fixture.ready.saves.join("00000000").join("controls.ini"))
        ),
        format!("variable LARP_DATA_DIR={}", text(&fixture.ready.saves)),
        format!("variable LARP_DLSS_PATH={larp}\\bin\\dlss"),
        format!("variable LARP_FSR_PATH={larp}\\bin\\fsr"),
        "variable LARP_SAFE_MODE=0".to_owned(),
        format!("variable LARP_SHADER_REPLACE={larp}\\bin\\shader-replace"),
        "variable LARP_TRAINER=1".to_owned(),
    ];
    assert_eq!(said, expected);
}

/// The installed release of VIctory in this fixture, whose first program is the probe.
fn victorys_build(fixture: &Fixture) -> builds::Installed {
    let root = fixture.data.join("tools").join("maker-1").join("files");
    let program = fs::read(probe()).expect("the probe");
    let sum = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &program);
    let sum: String = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let info = format!("{{\"sha256\": \"{sum}\"}}").into_bytes();
    for (name, bytes) in [
        ("engine.exe", program),
        ("build-info.json", info),
        ("dlss/nvngx_dlss.dll", b"dlss".to_vec()),
        ("mods/menu.asi", b"the maker's menu".to_vec()),
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
        fs::write(path, bytes).expect("write the release");
    }
    builds::Installed {
        source: [1; 32].into(),
        sha256: [2; 32].into(),
        id: "victory".to_owned(),
        version: "v1".to_owned(),
        published: 1,
        fraction: String::new(),
        root,
        executable: PathBuf::from("engine.exe"),
        damaged: false,
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Victory,
    }
}

#[test]
#[ignore = "the launcher with variables of its own that the next test starts"]
fn launcher_of_victory_with_variables_of_its_own() {
    let fixture = Fixture::at(
        PathBuf::from(env::var_os(ROOT).expect("only a test starts this")),
        "larp",
    );
    let build = victorys_build(&fixture);
    let program = fixture
        .data
        .join("game")
        .join("victory")
        .join("victory")
        .join("program");
    let ready = Ready {
        larp_exe: program.join("engine.exe"),
        larp: program.clone(),
        official: false,
        ..fixture.ready.clone()
    };
    let mut settings = Settings::default();
    settings.hdr = env::var_os("SIXSTAR_TEST_HDR").is_some();
    settings.lists_off = true;
    for (name, value) in [
        ("--console", "series-s"),
        ("gamma", "15"),
        ("LARP_NEW", "1"),
    ] {
        settings.extra_variables.insert(name.into(), value.into());
    }
    let exe = fixture.root.join("Game").join("game.exe");
    let start = launch::plan(&Inputs {
        settings: &settings,
        preset: &[],
        ready: &ready,
        exe: &exe,
        data_folder: &fixture.data,
        log: &fixture.log,
        build: Some(&build),
    })
    .expect("the start");
    let left_out: Vec<&str> = start.left_out.iter().map(|out| out.name.as_str()).collect();
    assert_eq!(left_out, ["--console", "LARP_NEW", "gamma"]);
    let game = launch::start(&start).expect("the engine starts");
    assert_eq!(
        end_of(game, Duration::from_secs(30)).ending.verdict,
        Verdict::Ended
    );
    // A copy of its own, without the maker's mods and without larp's copy of the log.
    assert!(!program.join("mods").exists());
    assert!(!program.join("logs").exists());
    assert!(program.join("dlss").join("nvngx_dlss.dll").is_file());
}

/// VIctory gets its own folders and switches and none of larp's or of the computer's.
#[test]
fn victory_gets_exactly_its_own_variables_and_arguments() {
    for hdr in [true, false] {
        let fixture = Fixture::new("larp");
        let exe = fixture.game("game.exe");
        let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"));
        launcher
            .args([
                "--exact",
                "windows::launcher_of_victory_with_variables_of_its_own",
                "--ignored",
            ])
            .env(ROOT, &fixture.root)
            .env("LARP_LEFTOVER", "1")
            .env("BOGDY_LEFTOVER", "1")
            .env("victory_leftover", "1");
        if hdr {
            launcher.env("SIXSTAR_TEST_HDR", "1");
        }
        let status = launcher.status().expect("start the launcher");
        assert!(status.success(), "{status}");
        let edition = text(&fixture.data.join("game").join("victory").join("victory"));
        let mut expected = vec![
            "argument run".to_owned(),
            format!("argument {}", text(&exe)),
            "argument --execute".to_owned(),
            format!("variable BOGDY_CACHE_DIR={edition}\\cache"),
            format!("variable BOGDY_DATA_DIR={edition}\\data"),
            format!("variable BOGDY_DLSS_PATH={edition}\\program\\dlss"),
            format!("variable BOGDY_FSR_PATH={edition}\\program\\fsr"),
            format!(
                "variable BOGDY_GAME_DIR={}",
                text(&fixture.root.join("Game"))
            ),
        ];
        if hdr {
            expected.push("variable BOGDY_HDR=1".to_owned());
        }
        expected.extend([
            format!("variable BOGDY_HOME={edition}\\home"),
            "variable BOGDY_NO_MODS=1".to_owned(),
            "variable BOGDY_UPDATE_CHECK=0".to_owned(),
            format!("variable BOGDY_XESS_PATH={edition}\\program\\xess"),
        ]);
        let said: Vec<String> = fixture
            .log()
            .lines()
            .filter(|line| !line.starts_with("sixstar: "))
            .take_while(|line| *line != "probe started")
            .map(str::to_owned)
            .collect();
        assert_eq!(said, expected);
    }
}

#[test]
fn the_game_lasts_until_its_job_is_empty_and_the_last_code_counts() {
    for (name, verdict) in [
        ("game exit-0.exe", Verdict::Ended),
        (
            "game exit-3.exe",
            Verdict::Crashed(Crash {
                code: Some(3),
                line: None,
                known: None,
            }),
        ),
        // The first probe starts a second one and ends with 0, as larp's restart does.
        ("game child-exit-0.exe", Verdict::Ended),
        (
            "game child-exit-7.exe",
            Verdict::Crashed(Crash {
                code: Some(7),
                line: None,
                known: None,
            }),
        ),
    ] {
        let fixture = Fixture::new("larp");
        let game = fixture.start(name);
        let outcome = end_of(game, Duration::from_secs(30));
        assert_eq!(outcome.ending.verdict, verdict, "{name}");
        let probes = if name.contains("child-") { 2 } else { 1 };
        assert_eq!(fixture.ids().len(), probes, "{name}: {}", fixture.log());
    }
}

/// Stop ends the game and the larp it started within 5 s: the promise is measured in the kernel's
/// own clock, from the stop to when Windows ended the last larp process of the game (the game
/// probe and the probe it started), not in the time the runner takes to schedule the threads
/// that ask and check.
#[test]
fn stop_ends_the_game_and_the_larp_it_started_within_5_s() {
    let fixture = Fixture::new("larp");
    let game = fixture.start("game child-sleep.exe");
    wait_until("both probes run", Duration::from_mins(1), || {
        fixture.ids().len() == 2
    });
    let ids = fixture.ids();
    wait_until("the first probe has ended", Duration::from_mins(1), || {
        !is_alive(&ids[0])
    });
    assert!(!game.has_ended(), "the game ended with its first probe");
    game.stop().expect("stop the game");
    let deadline = Instant::now() + Duration::from_mins(1);
    while !game.has_ended() {
        assert!(
            Instant::now() < deadline,
            "the game still runs after the stop"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let stopped_after = game
        .stopped_after()
        .expect("Windows counted when the game's last process ended");
    let outcome = game.wait();
    assert!(
        stopped_after <= Duration::from_secs(5),
        "Windows ended the game {stopped_after:?} after the stop"
    );
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    wait_until("the second probe is gone", Duration::from_mins(1), || {
        !is_alive(&ids[1])
    });
}

#[test]
#[ignore = "the launcher that the next test starts and kills"]
fn launcher_playing_until_killed() {
    let fixture = Fixture::at(
        PathBuf::from(env::var_os(ROOT).expect("only a test starts this")),
        "larp",
    );
    let exe = fixture.root.join("Game").join("game sleep.exe");
    let start = fixture
        .plan(&Settings::default(), &[], &exe)
        .expect("the start");
    let game = launch::start(&start).expect("the game starts");
    // The test that started this kills it long before.
    drop(end_of(game, Duration::from_secs(120)));
}

#[test]
fn a_killed_launcher_ends_its_game() {
    let fixture = Fixture::new("larp");
    fixture.game("game sleep.exe");
    let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"))
        .args([
            "--exact",
            "windows::launcher_playing_until_killed",
            "--ignored",
        ])
        .env(ROOT, &fixture.root)
        .spawn()
        .expect("start the launcher");
    wait_until("the game runs", Duration::from_secs(10), || {
        fixture.ids().len() == 1
    });
    let id = fixture.ids().remove(0);
    launcher.kill().expect("kill the launcher");
    launcher.wait().expect("the launcher ends");
    wait_until("the game is gone", Duration::from_secs(5), || {
        !is_alive(&id)
    });
}

#[test]
fn a_second_start_is_refused_and_the_lock_holds_while_the_game_runs() {
    let fixture = Fixture::new("larp");
    let game = fixture.start("game sleep.exe");
    assert!(launch::is_running(&fixture.data).expect("read the lock"));
    let second = fixture
        .plan(&Settings::default(), &[], &fixture.game("game.exe"))
        .expect("the start");
    assert!(matches!(
        launch::start(&second),
        Err(StartError::AlreadyRunning)
    ));
    game.stop().expect("stop the game");
    assert_eq!(
        end_of(game, Duration::from_secs(5)).ending.verdict,
        Verdict::Stopped
    );
    assert!(!launch::is_running(&fixture.data).expect("read the lock"));
}

#[test]
fn play_while_a_game_runs_is_refused_with_that_reason() {
    let folder = TempDir::with_prefix("person-").expect("a folder for the test");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let mut fixture = Fixture::new("larp");
    // The data folder `--play` finds without settings.
    fixture.data = root.join("Local").join("sixstar");
    fs::create_dir_all(&fixture.data).expect("make the data folder");
    fixture.ready.saves = fixture.data.join("game/data");
    fixture.ready.caches = fixture.data.join("game/cache/larp-windows");
    let game = fixture.start("game sleep.exe");
    let output = Command::new(env!("CARGO_BIN_EXE_sixstar"))
        .arg("--play")
        .env("APPDATA", root.join("Roaming"))
        .env("LOCALAPPDATA", root.join("Local"))
        .env("USERPROFILE", root.join("zebra"))
        .output()
        .expect("start the program");
    game.stop().expect("stop the game");
    drop(end_of(game, Duration::from_secs(5)));
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned()
        ),
        (
            Some(2),
            "sixstar: the game is already running: stop it first\n".to_owned()
        )
    );
}

/// `--play` and `print-start` meet good settings that another program holds: both say so, start
/// nothing and leave the file where it is, as it is.
#[test]
fn a_command_start_leaves_settings_another_program_holds() {
    use std::os::windows::fs::OpenOptionsExt;

    let folder = TempDir::with_prefix("person-").expect("a folder for the test");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let config = root.join("Roaming").join("sixstar");
    let mut settings = Settings::default();
    settings.sound = false;
    settings.save(&config).expect("save the settings");
    let file = config.join("settings.json");
    let before = fs::read(&file).expect("read the settings");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .expect("hold the settings");
    let refusal = sixstar::engine::state::StartError::SettingsHeld { path: file.clone() };
    for command in ["--play", "print-start"] {
        let output = Command::new(env!("CARGO_BIN_EXE_sixstar"))
            .arg(command)
            .env("APPDATA", root.join("Roaming"))
            .env("LOCALAPPDATA", root.join("Local"))
            .env("USERPROFILE", root.join("zebra"))
            .output()
            .expect("start the program");
        assert_eq!(
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).into_owned()
            ),
            (Some(2), format!("sixstar: {refusal}\n")),
            "{command}"
        );
        assert_eq!(output.stdout, b"", "{command}");
        assert!(!root.join("Local").exists(), "{command} made a data folder");
    }
    drop(held);
    assert_eq!(fs::read(&file).expect("read the settings"), before);
    assert!(!config.join("settings.json.unreadable").exists());
}

/// A check whose asking process ends while the game runs is not held open by the game: it answers
/// with no cards while the game still runs. How long the runner takes to schedule the check thread
/// and start the game, and the asker's own patience, are not bounded here.
#[test]
fn a_check_that_ends_while_the_game_runs_is_not_held_open() {
    let fixture = Fixture::new("larp");
    let asker = fixture.ready.larp_exe.clone();
    let check = thread::spawn(move || hardware::cards(&asker));
    thread::sleep(Duration::from_millis(500));
    let game = fixture.start("game sleep.exe");
    let cards = check.join().expect("the check's thread");
    assert!(!game.has_ended(), "the game ended");
    game.stop().expect("stop the game");
    drop(end_of(game, Duration::from_mins(1)));
    assert_eq!(cards.expect("the cards"), Vec::new());
}

#[test]
fn the_run_log_is_copied_where_larps_tools_look_without_writing_the_release() {
    let fixture = Fixture::new("larp");
    let logs = fixture.ready.larp.join("logs");
    fs::create_dir_all(&logs).expect("make larp's logs");
    let release = fixture.root.join("release play.log");
    fs::write(&release, "the release's own").expect("write the release's file");
    fs::hard_link(&release, logs.join("play.log")).expect("link it into larp's folder");
    let game = fixture.start("game.exe");
    let outcome = end_of(game, Duration::from_secs(30));
    let copy = logs.join("play.log");
    assert_eq!(outcome.larp_log.as_deref(), Some(copy.as_path()));
    let run = fs::read_to_string(&fixture.log).expect("read the run log");
    assert!(run.contains("probe started\n"), "{run}");
    assert_eq!(fs::read_to_string(&copy).expect("read the copy"), run);
    assert_eq!(
        fs::read_to_string(&release).expect("read the release's file"),
        "the release's own"
    );
}

/// The run log says in one line where a changed program or `SDL3.dll` of a build went, and in one
/// which files of it were gone: what a scanner took would else go unnoticed.
#[test]
fn the_run_log_names_what_a_start_set_aside_and_put_back() {
    let mut fixture = Fixture::new("larp");
    let folders = ["changed first", "changed next"].map(|name| fixture.root.join(name));
    let files = [r"bin\first.dll", r"bin\next.dll"].map(PathBuf::from);
    fixture.ready.set_aside = folders.iter().cloned().collect();
    fixture.ready.put_back = files.iter().cloned().collect();
    drop(end_of(fixture.start("game.exe"), Duration::from_secs(30)));
    let run = fixture.log();
    for named in [folders, files] {
        let naming = |line: &&str| named.iter().all(|path| line.contains(&text(path)));
        assert_eq!(run.lines().filter(naming).count(), 1, "{named:?} in {run}");
    }
}

/// The end of a game deletes and writes nothing in a folder of the person's that a link in the
/// place of larp's `logs` leads to.
#[test]
fn the_run_log_is_not_copied_into_a_folder_behind_a_link() {
    let fixture = Fixture::new("larp");
    let own = fixture.root.join("my logs");
    fs::create_dir_all(&own).expect("make the person's logs");
    fs::write(own.join("play.log"), "mine").expect("write the person's log");
    junction::create(&own, fixture.ready.larp.join("logs")).expect("link the logs");
    let outcome = end_of(fixture.start("game.exe"), Duration::from_secs(30));
    assert_eq!(outcome.larp_log, None);
    assert_eq!(
        fs::read_to_string(own.join("play.log")).expect("read the person's log"),
        "mine"
    );
}

/// G-windows: the Windows start gives the same routes and writes the same three files as Linux,
/// with the launcher's own Windows defaults by file too.
#[test]
fn g_windows_the_start_writes_the_same_routes_to_the_three_files() {
    let fixture = Fixture::new("larp");
    let exe = fixture.game("game.exe");
    let mut settings = Settings::default();
    settings
        .extra_variables
        .insert("LARP_SHARPENING".to_owned(), "0.5".to_owned());
    let preset = [
        Setting::new("LARP_FRAME_RATE", "75").expect("on the table"),
        Setting::new("--stream-budget", "2400").expect("on the table"),
        Setting::new("gamma", "12").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
        Setting::new("sensitivity", "1.5").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "1920x1080").expect("on the table"),
    ];
    let start = fixture.plan(&settings, &preset, &exe).expect("the start");
    assert_eq!(
        start.arguments,
        [
            OsString::from("run"),
            exe.into_os_string(),
            OsString::from("--execute"),
            OsString::from("--stream-budget"),
            OsString::from("2400"),
        ]
    );
    for (name, value) in [("LARP_FRAME_RATE", "75"), ("LARP_SHARPENING", "0.5")] {
        assert_eq!(
            start
                .variables
                .get(&OsString::from(name))
                .and_then(|value| value.to_str()),
            Some(value),
            "{name}"
        );
    }
    for name in ["LARP_RESOLUTION", "LARP_DS_TRIGGERS", "LARP_PROMPTS"] {
        assert!(
            !start.variables.contains_key(&OsString::from(name)),
            "{name}"
        );
    }
    let controls = text(&fixture.ready.saves.join("00000000").join("controls.ini"));
    assert_eq!(
        start
            .variables
            .get(&OsString::from("LARP_CONTROLS_INI"))
            .and_then(|value| value.to_str()),
        Some(controls.as_str())
    );
    let game = launch::start(&start).expect("the game starts");
    assert_eq!(
        end_of(game, Duration::from_secs(30)).ending.verdict,
        Verdict::Ended
    );
    let title = fixture.ready.saves.join("00000000");
    assert_eq!(
        fs::read_to_string(title.join("settings.ini")).expect("read settings.ini"),
        "[picture]\nresolution = 1920x1080\ngamma = 12\n"
    );
    assert_eq!(
        fs::read_to_string(title.join("menu_style.ini")).expect("read menu_style.ini"),
        "style = new\nprompts = auto\nds_triggers = 1\n"
    );
    assert_eq!(
        fs::read_to_string(title.join("controls.ini")).expect("read controls.ini"),
        "sensitivity = 1.50\n"
    );
    assert!(
        fixture
            .data
            .join("save-store")
            .join("00000000")
            .join("graphics.json")
            .is_file()
    );
}

/// A build's start runs the program its list entry names at the top or in `bin\`, with the model
/// folders beside that program, no official package variable, Stop ending it and a second start
/// refused.
#[test]
fn a_build_starts_from_its_named_program_with_the_folders_beside_it() {
    for (folder, executable) in [("builds/root", "run.exe"), ("builds/in-bin", "bin/run.exe")] {
        let fixture = Fixture::new("larp");
        let build_root = fixture.root.join(folder);
        let larp_exe = build_root.join(executable);
        fs::create_dir_all(larp_exe.parent().expect("the program's folder"))
            .expect("make the build's folder");
        fs::copy(probe(), &larp_exe).expect("place the probe");
        let beside = larp_exe.parent().expect("the program's folder");
        for part in ["shader-replace", "dlss", "fsr"] {
            fs::create_dir_all(beside.join(part)).expect("make a part");
        }
        let ready = Ready {
            larp_exe: larp_exe.clone(),
            larp: build_root.clone(),
            maker: Some(CardMaker::Intel),
            saves: fixture.ready.saves.clone(),
            caches: fixture
                .ready
                .caches
                .parent()
                .expect("the cache folder")
                .join("build-fast"),
            official: false,
            set_aside: BTreeSet::new(),
            put_back: BTreeSet::new(),
        };
        let exe = fixture.game("game.exe");
        let start = launch::plan(&Inputs {
            settings: &Settings::default(),
            preset: &preset(),
            ready: &ready,
            exe: &exe,
            data_folder: &fixture.data,
            log: &fixture.log,
            build: None,
        })
        .expect("the start");
        assert_eq!(start.program, larp_exe, "{folder}");
        assert_eq!(start.folder, build_root, "{folder}");
        assert_eq!(
            start.arguments,
            [
                OsString::from("run"),
                exe.clone().into_os_string(),
                OsString::from("--execute"),
            ],
            "{folder}"
        );
        let var = |name: &str| {
            start
                .variables
                .get(&OsString::from(name))
                .and_then(|value| value.to_str())
                .map(str::to_owned)
        };
        assert_eq!(var("LARP_DATA_DIR"), Some(text(&ready.saves)), "{folder}");
        assert_eq!(var("LARP_CACHE_DIR"), Some(text(&ready.caches)), "{folder}");
        for (name, path) in [
            ("LARP_SHADER_REPLACE", "shader-replace"),
            ("LARP_DLSS_PATH", "dlss"),
            ("LARP_FSR_PATH", "fsr"),
        ] {
            assert_eq!(
                var(name),
                Some(text(&beside.join(path))),
                "{folder}: {name}"
            );
        }
        // A build gets none of the official package's variables, the Intel package's included.
        assert_eq!(var("LARP_D3D12_DRED"), None, "{folder}");
        assert_eq!(var("LARP_TRAINER"), Some("1".to_owned()), "{folder}");
        assert_eq!(var("LARP_SAFE_MODE"), Some("0".to_owned()), "{folder}");

        let game = launch::start(&start).expect("the probe starts");
        let outcome = end_of(game, Duration::from_secs(30));
        assert_eq!(outcome.ending.verdict, Verdict::Ended, "{folder}");
        // The run log holds what the probe printed, and the official larp's folder kept its
        // files untouched.
        let said = fs::read_to_string(&fixture.log).expect("the run log");
        assert!(
            said.contains(&format!("argument {}", text(&exe))),
            "{folder}: {said}"
        );
        assert!(said.contains("probe started"), "{folder}: {said}");
        assert_eq!(
            fs::read(fixture.ready.larp_exe).expect("the official program"),
            fs::read(probe()).expect("the probe's bytes"),
            "{folder}"
        );
    }

    // Stop ends a build's probe and the lock refuses a second start while it runs.
    let fixture = Fixture::new("larp");
    let build_root = fixture.root.join("builds/stop");
    let larp_exe = build_root.join("run.exe");
    fs::create_dir_all(&build_root).expect("make the build's folder");
    fs::copy(probe(), &larp_exe).expect("place the probe");
    let ready = Ready {
        larp_exe,
        larp: build_root,
        maker: Some(CardMaker::Nvidia),
        saves: fixture.ready.saves.clone(),
        caches: fixture.ready.caches.clone(),
        official: false,
        set_aside: BTreeSet::new(),
        put_back: BTreeSet::new(),
    };
    let sleep = fixture.game("game sleep.exe");
    let start = launch::plan(&Inputs {
        settings: &Settings::default(),
        preset: &[],
        ready: &ready,
        exe: &sleep,
        data_folder: &fixture.data,
        log: &fixture.log,
        build: None,
    })
    .expect("the start");
    let game = launch::start(&start).expect("the probe starts");
    wait_until("the probe started", Duration::from_secs(20), || {
        fixture.log().contains("probe started")
    });
    assert!(launch::is_running(&fixture.data).expect("the game lock"));
    assert!(matches!(
        launch::start(&start),
        Err(StartError::AlreadyRunning)
    ));
    game.stop().expect("stop the build");
    let outcome = end_of(game, Duration::from_secs(5));
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    let copied = outcome.larp_log.expect("the copy of the log");
    assert!(copied.starts_with(&ready.larp), "{}", copied.display());
}

/// graphics.md: a single change removed on the page writes the preset's value, or larp's default
/// where nobody sets one, over the line it left and records it; the Windows start writes and
/// records the same.
#[test]
fn a_removed_change_writes_the_presets_value_or_larps_default_on_windows() {
    let fixture = Fixture::new("larp");
    let exe = fixture.game("game.exe");
    let data = fixture.data.clone();
    let saves = fixture.ready.saves.clone();
    let title = saves.join("00000000");
    let controls = title.join("controls.ini");
    let settings_file = title.join("settings.ini");
    let record_file = data.join("save-store/00000000/graphics.json");
    let own = launch::graphics::own_defaults(None, &fixture.ready.larp_exe);
    let start = |settings: &Settings, preset: &[Setting]| {
        let planned = fixture.plan(settings, preset, &exe).expect("the start");
        let game = launch::start(&planned).expect("the game starts");
        assert_eq!(
            end_of(game, Duration::from_secs(30)).ending.verdict,
            Verdict::Ended
        );
    };

    // SixStar wrote `keyboard_driving = 0` for the person's change; removing it takes the line out
    // and records larp's classic default (`on`).
    let mut settings = Settings::default();
    settings
        .profile_switches
        .insert("keyboard_driving".to_owned(), "off".to_owned());
    let off = [Setting::new("keyboard_driving", "off").expect("on the table")];
    start(&settings, &off);
    assert_eq!(
        last_value(&controls, "keyboard_driving").as_deref(),
        Some("keyboard_driving = 0")
    );
    settings.profile_switches.clear();
    start(&settings, &[]);
    let text = fs::read_to_string(&controls).unwrap_or_default();
    assert!(
        !text
            .lines()
            .any(|line| line.trim_start().starts_with("keyboard_driving")),
        "larp's line stayed: {text}"
    );
    let record = fs::read_to_string(&record_file).expect("the record");
    assert!(
        record.contains("\"keyboard_driving\":\"on\""),
        "the default was not recorded: {record}"
    );

    // A value larp's menu wrote that the table cannot take is kept and recorded while the person's
    // change over it stays; removing the change writes the preset's upscaler and records it.
    let mut settings = Settings::default();
    settings
        .profile_switches
        .insert("LARP_UPSCALER".to_owned(), "off".to_owned());
    let off = [Setting::new("LARP_UPSCALER", "off").expect("on the table")];
    start(&settings, &off);
    assert_eq!(
        last_value(&settings_file, "upscaler").as_deref(),
        Some("upscaler = off")
    );
    let changed = fs::read_to_string(&settings_file)
        .expect("settings.ini")
        .replace("upscaler = off", "upscaler = dittosr");
    fs::write(&settings_file, changed).expect("write the game's change");
    let target = Target::new(&data, &saves, 0, &settings, &off).with_own(&own);
    let open = target.open_changes().expect("the open changes");
    assert_eq!(
        open.iter()
            .map(|change| (change.name, change.file.as_str()))
            .collect::<Vec<_>>(),
        [("LARP_UPSCALER", "dittosr")]
    );
    assert_eq!(
        target.keep().expect("keep the game's value"),
        BTreeMap::new()
    );
    target
        .record_files(&BTreeSet::new())
        .expect("record the kept file");
    settings.profile_switches.clear();
    settings.decided("LARP_UPSCALER");
    let fsr = [Setting::new("LARP_UPSCALER", "fsr").expect("on the table")];
    let target = Target::new(&data, &saves, 0, &settings, &fsr).with_own(&own);
    assert_eq!(
        target.open_changes().expect("the open changes after undo"),
        Vec::new()
    );
    start(&settings, &fsr);
    assert_eq!(
        last_value(&settings_file, "upscaler").as_deref(),
        Some("upscaler = fsr")
    );
    let record = fs::read_to_string(&record_file).expect("the record");
    assert!(
        record.contains("\"LARP_UPSCALER\":\"fsr\""),
        "the preset's value was not recorded: {record}"
    );
}

/// The Windows start records its run in the data folder's history: written at the start and once
/// a minute by the clock handed in, and ended with Stop.
#[test]
fn a_windows_start_records_its_run_in_the_history() {
    let fixture = Fixture::new("larp");
    let data = fixture.data_folder();
    let clock = FakeClock::new(1_700_300_000, true);
    let played = history::Played {
        build: history::BuildInfo {
            id: None,
            name: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
        },
        preset: Some(history::PresetInfo {
            id: Some("high".to_owned()),
            name: "High".to_owned(),
        }),
        log: None,
    };
    let mut game = fixture.start("game sleep.exe");
    let (run, error) = history::begin(&data, played, Box::new(clock.clone()));
    assert!(error.is_none(), "{error:?}");
    game.record(run);
    clock.advance(65);
    game.status();
    let record = history::Record::open(&data).expect("open while the game runs");
    assert_eq!(record.runs().len(), 1);
    assert_eq!(
        record.last().map(|run| (run.length, run.ending)),
        Some((65, history::Ending::Running))
    );
    assert_eq!(record.total(), 65);
    game.stop().expect("the stop");
    let outcome = game.wait();
    assert_eq!(outcome.ending.verdict, Verdict::Stopped);
    let record = history::Record::open(&data).expect("open after the stop");
    assert_eq!(record.runs().len(), 1);
    let run = record.last().expect("the run");
    assert_eq!((run.length, run.ending), (65, history::Ending::Stopped));
    assert_eq!(record.total(), 65);
}
