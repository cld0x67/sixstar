//! What larp is started with, as one value: the variables, the arguments, the batch file and what
//! the sandbox shows, for each kind of card.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use sixstar::engine::builds;
use sixstar::engine::find::Character;
use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker};
use sixstar::engine::launch::{Fence, Isolation, PlanError, Start, Switch};
use sixstar::engine::list::{Destination, Fault, Overrides, Setting};
use sixstar::engine::sandbox::{Devices, ExtraFolder, RawNodes};
use sixstar::engine::setup::Ready;
use sixstar::engine::state::{ExtraFolder as PickedFolder, Proton, Settings};

use crate::fixture::{Fixture, win};

const UUID: [u8; 16] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10,
];

pub(crate) fn card(maker: Maker, driver: DriverId) -> Card {
    Card {
        name: "A card".to_owned(),
        maker,
        kind: Kind::Own,
        video_memory: 16 << 30,
        driver: Driver {
            id: driver,
            name: "a driver".to_owned(),
            version: "1.2.3".to_owned(),
            number: [1, 2, 3],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: Some(UUID),
    }
}

fn setting(name: &str, value: &str) -> Setting {
    Setting::new(name, value).expect("on the table")
}

fn sound_off() -> Settings {
    let mut settings = Settings::default();
    settings.sound = false;
    settings
}

/// The variables a start adds over [`common`], in name and value.
type Added = &'static [(&'static str, &'static str)];
/// The larp arguments of a start.
type Arguments = &'static [&'static str];
/// The three files' expected entries a captured start gives.
type CapturedFiles = Vec<(String, BTreeMap<String, String>)>;

/// What every start holds, with the fixture's paths.
fn common(fixture: &Fixture) -> BTreeMap<String, String> {
    let path = |path: &str| fixture.path(path).to_str().expect("Unicode").to_owned();
    let windows = |path: &str| win(&fixture.path(path));
    [
        ("GAMEID", "umu-default".to_owned()),
        ("PROTONPATH", path("data/tools/proton/P")),
        ("WINEPREFIX", path("data/game/prefix")),
        ("UMU_FOLDERS_PATH", path("data/game/umu")),
        ("UMU_RUNTIME_UPDATE", "0".to_owned()),
        ("LARP_CACHE_DIR", windows("data/game/cache/larp")),
        ("LARP_DATA_DIR", windows("data/game/data")),
        (
            "LARP_CONTROLS_INI",
            windows("data/game/data/00000000/controls.ini"),
        ),
        (
            "LARP_SHADER_REPLACE",
            windows("data/tools/.setup/larp/1/bin/shader-replace"),
        ),
        ("LARP_SAFE_MODE", "0".to_owned()),
        ("LARP_DSTORAGE_WORKERS", "16".to_owned()),
        ("LARP_DSTORAGE_STAGING_MB", "128".to_owned()),
        ("LARP_DSTORAGE_CACHE_GB", "64".to_owned()),
        ("VKD3D_CONFIG", "pipeline_library_app_cache".to_owned()),
        (
            "PRESSURE_VESSEL_FILESYSTEMS_RW",
            format!(
                "{}:{}",
                path("data/game"),
                path("data/logs/sixstar-run-000001.log")
            ),
        ),
        (
            "PRESSURE_VESSEL_FILESYSTEMS_RO",
            format!("{}:{}", path("data/tools"), path("disk/Game Folder")),
        ),
        ("PROTON_ENABLE_WAYLAND", "1".to_owned()),
        (
            "SIXSTAR_LARP",
            windows("data/tools/.setup/larp/1/bin/larp.exe"),
        ),
        ("SIXSTAR_GAME", windows("data/game/joined/game.exe")),
        ("SIXSTAR_LOG", windows("data/logs/sixstar-run-000001.log")),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

fn variables(start: &Start) -> BTreeMap<String, String> {
    start
        .variables
        .iter()
        .map(|(name, value)| {
            (
                name.to_str().expect("a Unicode name").to_owned(),
                value.to_str().expect("a Unicode value").to_owned(),
            )
        })
        .collect()
}

/// The entries one of the start's planned files gives larp: `key = value`, by key.
fn file_values(start: &Start, name: &str) -> BTreeMap<String, String> {
    let Some(file) = start.graphics.files.iter().find(|file| file.name == name) else {
        return BTreeMap::new();
    };
    let text = String::from_utf8_lossy(&file.bytes);
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with(';')
            || line.starts_with('#')
            || line.starts_with('[')
        {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let value = value.split([';', '#']).next().unwrap_or("").trim();
            values.insert(key.trim().to_owned(), value.to_owned());
        }
    }
    values
}

fn with(mut base: BTreeMap<String, String>, more: &[(&str, &str)]) -> BTreeMap<String, String> {
    for (name, value) in more {
        base.insert((*name).to_owned(), (*value).to_owned());
    }
    base
}

const BATCH_WITHOUT_ARGUMENTS: &str = "@echo off\r\n\
\"%SIXSTAR_LARP%\" run \"%SIXSTAR_GAME%\" --execute >> \"%SIXSTAR_LOG%\" 2>&1\r\n\
set LARP_RC=%ERRORLEVEL%\r\n\
echo [larp exited with code %LARP_RC%] >> \"%SIXSTAR_LOG%\"\r\n\
exit /b %LARP_RC%\r\n";

/// Every start turns larp's recovery prompt off, and a typed variable of that name never
/// replaces it.
#[test]
fn every_start_sets_larp_safe_mode_and_a_typed_one_does_not_replace_it() {
    let fixture = Fixture::new();
    let start = fixture.plan(&sound_off(), None, &[]).expect("a start");
    assert_eq!(
        variables(&start).get("LARP_SAFE_MODE").map(String::as_str),
        Some("0")
    );
    let mut settings = sound_off();
    settings.lists_off = true;
    for name in ["LARP_SAFE_MODE", "larp_safe_mode"] {
        settings
            .extra_variables
            .insert(name.to_owned(), "1".to_owned());
    }
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let vars = variables(&start);
    assert_eq!(vars.get("LARP_SAFE_MODE").map(String::as_str), Some("0"));
    assert!(!vars.contains_key("larp_safe_mode"));
    for name in ["LARP_SAFE_MODE", "larp_safe_mode"] {
        assert!(
            start.let_through.taken.iter().any(|taken| taken == name),
            "{name}: {:?}",
            start.let_through.taken
        );
    }
    assert!(Overrides::of(&settings).taken_by_sixstar(std::ffi::OsStr::new("larp_safe_mode")));
}

#[test]
fn amd_card_gets_larps_amd_settings_and_its_pin() {
    let fixture = Fixture::new();
    let card = card(Maker::Amd, DriverId::Radv);
    let start = fixture
        .plan(
            &sound_off(),
            Some(&card),
            &[setting("LARP_UPSCALER_SCALE", "performance")],
        )
        .expect("a start");
    let fsr = win(&fixture.path("data/tools/.setup/larp/1/bin/fsr"));
    let expected = with(
        common(&fixture),
        &[
            ("AMD_VULKAN_ICD", "RADV"),
            ("LARP_AMD_GLASS_PREPASS", "1"),
            ("PROTON_FSR4_UPGRADE", "1"),
            ("LARP_FSR_PATH", &fsr),
            (
                "DXVK_FILTER_DEVICE_UUID",
                "0102030405060708090a0b0c0d0e0f10",
            ),
        ],
    );
    assert_eq!(variables(&start), expected);
    assert_eq!(start.larp_arguments, Vec::<String>::new());
    assert_eq!(start.batch_text, BATCH_WITHOUT_ARGUMENTS);
    // SixStar's own AMD upscaler and the preset's upscaler mode go by file.
    assert_eq!(
        file_values(&start, "settings.ini")
            .get("upscaler")
            .map(String::as_str),
        Some("fsr")
    );
    assert_eq!(
        file_values(&start, "settings.ini")
            .get("upscaler_mode")
            .map(String::as_str),
        Some("performance")
    );
}

#[test]
fn nvidia_card_gets_larps_nvidia_settings_and_its_pin() {
    let fixture = Fixture::new();
    let card = card(Maker::Nvidia, DriverId::Nvidia);
    let preset = [
        setting("--console", "series-s"),
        setting("LARP_FRAME_RATE", "30"),
        setting("--stream-budget", "2400"),
        // Of two with one name, the later one counts, in the place of the first.
        setting("--console", "series-x"),
    ];
    let start = fixture
        .plan(&sound_off(), Some(&card), &preset)
        .expect("a start");
    let cache = fixture.path("data/game/cache/gl-shader-cache");
    let expected = with(
        common(&fixture),
        &[
            ("PROTON_FORCE_NVAPI", "1"),
            ("__GL_SHADER_DISK_CACHE", "1"),
            ("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "0"),
            ("__GL_SHADER_DISK_CACHE_SIZE", "4026531840"),
            (
                "__GL_SHADER_DISK_CACHE_PATH",
                cache.to_str().expect("Unicode"),
            ),
            (
                "DXVK_FILTER_DEVICE_UUID",
                "0102030405060708090a0b0c0d0e0f10",
            ),
        ],
    );
    assert_eq!(variables(&start), expected);
    assert_eq!(start.larp_arguments, ["--stream-budget", "2400"]);
    assert_eq!(
        start.batch_text,
        "@echo off\r\n\
         \"%SIXSTAR_LARP%\" run \"%SIXSTAR_GAME%\" --execute \"--stream-budget\" \"2400\" >> \
         \"%SIXSTAR_LOG%\" 2>&1\r\n\
         set LARP_RC=%ERRORLEVEL%\r\n\
         echo [larp exited with code %LARP_RC%] >> \"%SIXSTAR_LOG%\"\r\n\
         exit /b %LARP_RC%\r\n"
    );
    // The console and the frame rate cap are larp's own F10 choices, so they go by file.
    assert_eq!(
        file_values(&start, "menu_style.ini")
            .get("console")
            .map(String::as_str),
        Some("series-x")
    );
    assert_eq!(
        file_values(&start, "settings.ini")
            .get("frame_rate")
            .map(String::as_str),
        Some("30")
    );
}

#[test]
fn unknown_card_gets_no_makers_settings_and_a_card_of_another_maker_only_its_pin() {
    let fixture = Fixture::new();
    let start = fixture.plan(&sound_off(), None, &[]).expect("a start");
    assert_eq!(variables(&start), common(&fixture));

    // A card of another maker is pinned, and gets nothing else.
    let other = card(Maker::Intel, DriverId::Anv);
    let start = fixture
        .plan(&sound_off(), Some(&other), &[])
        .expect("a start");
    let expected = with(
        common(&fixture),
        &[(
            "DXVK_FILTER_DEVICE_UUID",
            "0102030405060708090a0b0c0d0e0f10",
        )],
    );
    assert_eq!(variables(&start), expected);
}

#[test]
fn start_runs_umu_with_the_batch_file_and_the_sandbox_as_set() {
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    settings.extra_folders = vec![
        PickedFolder::new(fixture.path("disk/mods"), false),
        PickedFolder::new(fixture.path("disk/shots"), true),
    ];
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.program, fixture.path("data/tools/umu/1/umu-run"));
    assert_eq!(start.arguments, ["cmd", "/c", "sixstar-start.cmd"]);
    assert_eq!(start.batch, fixture.path("data/game/sixstar-start.cmd"));
    assert_eq!(start.log, fixture.path("data/logs/sixstar-run-000001.log"));
    assert_eq!(
        start.isolation,
        Isolation::Sandbox(Fence {
            sound: true,
            microphone: false,
            controllers: Some(Devices {
                dev: PathBuf::from("/dev"),
                udev: PathBuf::from("/run/udev/data"),
                sys: PathBuf::from("/sys"),
            }),
            raw_nodes: RawNodes::Withheld,
            wayland: fixture.path("run/wayland-0"),
            game: fixture.path("data/game"),
            saves: Box::default(),
            read_only: vec![fixture.path("data/tools"), fixture.path("disk/Game Folder")],
            extra: vec![
                ExtraFolder {
                    path: fixture.path("disk/mods"),
                    writable: false,
                },
                ExtraFolder {
                    path: fixture.path("disk/shots"),
                    writable: true,
                },
                ExtraFolder {
                    path: fixture.path("data/logs/sixstar-run-000001.log"),
                    writable: true,
                },
            ],
        })
    );
    let path = |path: &str| fixture.path(path).to_str().expect("Unicode").to_owned();
    let variables = variables(&start);
    assert_eq!(
        variables.get("PRESSURE_VESSEL_FILESYSTEMS_RW"),
        Some(&format!(
            "{}:{}:{}",
            path("data/game"),
            path("disk/shots"),
            path("data/logs/sixstar-run-000001.log")
        ))
    );
    assert_eq!(
        variables.get("PRESSURE_VESSEL_FILESYSTEMS_RO"),
        Some(&format!(
            "{}:{}:{}",
            path("data/tools"),
            path("disk/Game Folder"),
            path("disk/mods")
        ))
    );
    // Controllers are on by default and reach the sandbox; nothing is withheld.
    assert_eq!(start.withheld, []);
    assert!(!format!("{start}").contains("not given yet"));
}

#[test]
fn switches_the_sandbox_cannot_give_yet_are_named_and_never_given() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.network = true;
    settings.microphone = true;
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.withheld, [Switch::Network]);
    assert_eq!(microphone(&start), Some(true));
    assert_eq!(controllers(&start), Some(true));
    let shown = format!("{start}");
    assert!(!shown.contains("not given yet: controllers"), "{shown}");
    assert!(shown.contains("not given yet: network"), "{shown}");

    settings.controllers = false;
    settings.network = false;
    settings.microphone = false;
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.withheld, []);
    assert_eq!(microphone(&start), Some(false));
    assert_eq!(controllers(&start), Some(false));
}

/// A pad's raw node lets its reader write to the pad, so only the builds that read one get it.
#[test]
fn only_the_named_vodka_builds_get_the_pads_raw_nodes() {
    let fixture = Fixture::new();
    let of = |settings: &Settings| match fixture
        .plan(settings, None, &[])
        .expect("a start")
        .isolation
    {
        Isolation::Sandbox(fence) => fence.raw_nodes,
        Isolation::None => panic!("a sandbox"),
    };
    for (build, raw_nodes) in [
        (None, RawNodes::Withheld),
        (Some("vodka"), RawNodes::Passed),
        (Some("vodka-rdna"), RawNodes::Passed),
        (Some("vodka-continued"), RawNodes::Passed),
        (Some("vodka-continued-2"), RawNodes::Withheld),
        (Some("gimzzy"), RawNodes::Withheld),
        (Some("vodka-other"), RawNodes::Withheld),
    ] {
        let mut settings = sound_off();
        settings.build = build.map(str::to_owned);
        assert_eq!(of(&settings), raw_nodes, "{build:?}");
    }

    let mut settings = sound_off();
    let link = "https://forge.example/maker/vodka";
    settings.own_builds.add(link, true);
    settings.build = builds::OwnBuild::new(link, true).map(|entry| entry.id());
    assert_eq!(of(&settings), RawNodes::Withheld, "a person's repository");
}

/// Whether the sandbox lets the game hear the desktop's microphone.
fn microphone(start: &Start) -> Option<bool> {
    match &start.isolation {
        Isolation::Sandbox(fence) => Some(fence.microphone),
        Isolation::None => None,
    }
}

/// Whether the sandbox shows the game the input nodes udev marks as a gamepad.
fn controllers(start: &Start) -> Option<bool> {
    match &start.isolation {
        Isolation::Sandbox(fence) => Some(fence.controllers.is_some()),
        Isolation::None => None,
    }
}

#[test]
fn sandbox_off_starts_without_one_and_asks_wayland_only_where_there_is_a_session() {
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    settings.network = true;
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.isolation, Isolation::None);
    // Without the sandbox the game reaches all of it anyway.
    assert_eq!(start.withheld, []);
    assert_eq!(variables(&start), common(&fixture));

    // An X11 desktop: Wine draws through X11.
    let ready = fixture.ready();
    let joined = fixture.joined();
    let log = fixture.log();
    let start = sixstar::engine::launch::plan(&sixstar::engine::launch::Inputs {
        settings: &settings,
        card: None,
        preset: &[],
        ready: &ready,
        game: &joined,
        data_folder: &fixture.data(),
        log: &log,
        wayland: None,
        processors: crate::fixture::PROCESSORS,
        build: None,
    })
    .expect("a start");
    let mut expected = common(&fixture);
    expected.remove("PROTON_ENABLE_WAYLAND");
    assert_eq!(variables(&start), expected);
}

#[test]
fn sandbox_without_a_wayland_session_is_refused() {
    let fixture = Fixture::new();
    let ready = fixture.ready();
    let joined = fixture.joined();
    let log = fixture.log();
    let refused = sixstar::engine::launch::plan(&sixstar::engine::launch::Inputs {
        settings: &Settings::default(),
        card: None,
        preset: &[],
        ready: &ready,
        game: &joined,
        data_folder: &fixture.data(),
        log: &log,
        wayland: None,
        processors: crate::fixture::PROCESSORS,
        build: None,
    });
    assert!(
        matches!(refused, Err(PlanError::NoWaylandSession)),
        "{refused:?}"
    );
}

#[test]
fn proton_page_settings_reach_the_game_and_unknown_ones_are_left_out() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.hdr = true;
    settings
        .wayland_driver_options
        .insert("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned());
    settings
        .extra_variables
        .insert("LARP_PIPELINE_BLOBS".to_owned(), "0".to_owned());
    let debug = [
        ("PROTON_LOG", "1"),
        ("PROTON_FSR4_INDICATOR", "1"),
        ("PROTON_DLSS_INDICATOR", "1"),
        ("DXVK_HUD", "fps,gpuload"),
        ("DXVK_LOG_LEVEL", "debug"),
        ("DXVK_DEBUG", "markers"),
        ("VKD3D_DEBUG", "warn"),
        ("VKD3D_SHADER_DEBUG", "fixme"),
        ("WINEDEBUG", "+seh,+tid"),
    ];
    for (name, value) in debug {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let mut expected = with(
        common(&fixture),
        &[
            ("PROTON_ENABLE_HDR", "1"),
            ("DXVK_HDR", "1"),
            ("LARP_HDR", "1"),
            ("WAYLANDDRV_RAWINPUT", "1"),
            ("LARP_PIPELINE_BLOBS", "0"),
        ],
    );
    for (name, value) in debug {
        expected.insert(name.to_owned(), value.to_owned());
    }
    // With larp's own cache off, vkd3d-proton keeps its own.
    expected.remove("VKD3D_CONFIG");
    assert_eq!(variables(&start), expected);

    for (name, value, fault) in [
        (
            "LD_PRELOAD",
            "/tmp/x.so",
            Fault::UnknownSetting("LD_PRELOAD".to_owned()),
        ),
        (
            "LARP_WINE_NO_SPARSE",
            "1",
            Fault::UnknownSetting("LARP_WINE_NO_SPARSE".to_owned()),
        ),
        (
            "LARP_LOOP_EXIT",
            "1",
            Fault::UnknownSetting("LARP_LOOP_EXIT".to_owned()),
        ),
        (
            "LARP_INPUT_SCRIPT",
            "Z:\\route.txt",
            Fault::UnknownSetting("LARP_INPUT_SCRIPT".to_owned()),
        ),
        (
            "LARP_FRAME_RATE",
            "0",
            Fault::Value {
                name: "LARP_FRAME_RATE",
                value: "0".to_owned(),
            },
        ),
        (
            "VK_ICD_FILENAMES",
            "/usr/share/vulkan/icd.d/radeon_icd.json",
            Fault::UnknownSetting("VK_ICD_FILENAMES".to_owned()),
        ),
        (
            "DXVK_LOG_PATH",
            "/tmp/dxvk",
            Fault::UnknownSetting("DXVK_LOG_PATH".to_owned()),
        ),
        (
            "VKD3D_LOG_FILE",
            "/tmp/vkd3d.log",
            Fault::UnknownSetting("VKD3D_LOG_FILE".to_owned()),
        ),
        (
            "PROTON_LOG_DIR",
            "/tmp/proton",
            Fault::UnknownSetting("PROTON_LOG_DIR".to_owned()),
        ),
        (
            "DXVK_CONFIG_FILE",
            "/tmp/dxvk.conf",
            Fault::UnknownSetting("DXVK_CONFIG_FILE".to_owned()),
        ),
        (
            "DXVK_HUD",
            "../hud",
            Fault::Value {
                name: "DXVK_HUD",
                value: "../hud".to_owned(),
            },
        ),
        (
            "WINEDEBUG",
            "+seh/../x",
            Fault::Value {
                name: "WINEDEBUG",
                value: "+seh/../x".to_owned(),
            },
        ),
    ] {
        let mut settings = sound_off();
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
        let start = fixture
            .plan(&settings, None, &[])
            .expect("the refused entry is left out and the start goes on");
        let vars = variables(&start);
        assert!(!vars.contains_key(name), "{name} reached the game");
        assert_eq!(start.left_out.len(), 1, "{name}: {:?}", start.left_out);
        assert_eq!(start.left_out[0].name, name);
        assert_eq!(start.left_out[0].why, fault.to_string(), "{name}");
        assert!(
            start.to_string().contains(&format!("left out: {name}:")),
            "{name}: {start}"
        );
    }
}

#[test]
fn an_invalid_resolution_is_left_out_and_a_valid_override_still_counts() {
    let fixture = Fixture::new();
    for (wayland, extra, reached) in [
        ("1x1", "3840x2160", "3840x2160"),
        ("1920x1080", "1x1", "1920x1080"),
    ] {
        let mut settings = sound_off();
        settings
            .wayland_driver_options
            .insert("LARP_RESOLUTION".to_owned(), wayland.to_owned());
        settings
            .extra_variables
            .insert("LARP_RESOLUTION".to_owned(), extra.to_owned());
        let preset = [setting("LARP_RESOLUTION", "2560x1440")];
        let start = fixture
            .plan(&settings, None, &preset)
            .expect("the invalid resolution is left out and the start goes on");
        let vars = variables(&start);
        assert_eq!(
            vars.get("LARP_RESOLUTION").map(String::as_str),
            Some(reached)
        );
        assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
        assert_eq!(start.left_out[0].name, "LARP_RESOLUTION");
        assert_eq!(
            start.left_out[0].why,
            Fault::Value {
                name: "LARP_RESOLUTION",
                value: "1x1".to_owned()
            }
            .to_string()
        );
        assert!(
            !vars.values().any(|value| value == "1x1"),
            "the refused resolution reached the game: {vars:?}"
        );
        assert!(
            start.to_string().contains("left out: LARP_RESOLUTION:"),
            "{start}"
        );
    }
}

#[test]
fn file_only_settings_and_default_sentinels_stay_off_the_variables_and_arguments() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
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
        setting("gamma", "15"),
        setting("style", "new"),
        setting("LARP_RESOLUTION", "default"),
        setting("LARP_FRAME_RATE", "75"),
        setting("LARP_FRAME_GENERATION", "default"),
        setting("LARP_UPSCALER_SCALE", "quality"),
        setting("--console", "series-s"),
        setting("--stream-budget", "2400"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let expected = with(
        common(&fixture),
        &[("LARP_FRAME_RATE", "75"), ("PROTON_LOG", "1")],
    );
    assert_eq!(variables(&start), expected);
    // What the person typed and the start does not take is named, as the page names it.
    let left_out: Vec<&str> = start.left_out.iter().map(|entry| &*entry.name).collect();
    assert_eq!(
        left_out,
        ["LARP_FRAME_GENERATION", "LARP_RESOLUTION", "gamma", "style"]
    );
    assert_eq!(start.larp_arguments, ["--stream-budget", "2400"]);
    assert!(start.batch_text.contains("--execute"));
    assert!(start.batch_text.contains("\"--stream-budget\" \"2400\""));
    assert!(!start.batch_text.contains("--console"));
    assert!(!start.batch_text.contains("default"));
    for (name, value) in &start.variables {
        for hidden in ["gamma", "style", "LARP_RESOLUTION", "LARP_FRAME_GENERATION"] {
            assert_ne!(name.to_str(), Some(hidden), "{name:?}");
        }
        assert_ne!(value.to_str(), Some("default"), "{name:?}");
    }
    // The file-route options and the frame rate cap's default marker go by file.
    let settings_file = file_values(&start, "settings.ini");
    assert_eq!(settings_file.get("gamma").map(String::as_str), Some("15"));
    assert_eq!(
        settings_file.get("resolution").map(String::as_str),
        Some("default")
    );
    assert_eq!(
        settings_file.get("frame_generation").map(String::as_str),
        Some("default")
    );
    assert_eq!(
        settings_file.get("upscaler_mode").map(String::as_str),
        Some("quality")
    );
    assert!(!settings_file.contains_key("frame_rate"));
    let menu = file_values(&start, "menu_style.ini");
    assert_eq!(menu.get("style").map(String::as_str), Some("new"));
    assert_eq!(menu.get("console").map(String::as_str), Some("series-s"));
}

#[test]
fn literal_default_on_debug_variables_reaches_larp_as_a_value() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings
        .extra_variables
        .insert("DXVK_HUD".to_owned(), "default".to_owned());
    settings
        .extra_variables
        .insert("WINEDEBUG".to_owned(), "default".to_owned());
    let preset = [
        setting("PROTON_LOG", "default"),
        setting("LARP_RESOLUTION", "default"),
        setting("gamma", "15"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let expected = with(
        common(&fixture),
        &[
            ("PROTON_LOG", "default"),
            ("DXVK_HUD", "default"),
            ("WINEDEBUG", "default"),
        ],
    );
    assert_eq!(variables(&start), expected);
    assert_eq!(start.larp_arguments, Vec::<String>::new());
    assert!(!start.batch_text.contains("default"));
}

#[test]
fn ntsync_switch_reaches_proton_and_a_variable_of_the_person_comes_after_it() {
    let fixture = Fixture::new();
    let ntsync = |settings: &Settings| {
        let start = fixture.plan(settings, None, &[]).expect("a start");
        variables(&start).remove("PROTON_NO_NTSYNC")
    };
    // On, as recommended: Proton uses ntsync wherever the computer has `/dev/ntsync`.
    assert_eq!(ntsync(&sound_off()), None);
    // Off: Proton leaves ntsync alone even where the computer has it.
    let mut off = sound_off();
    off.ntsync = false;
    assert_eq!(ntsync(&off).as_deref(), Some("1"));
    // A variable of the Proton page names the value itself, as it does for HDR.
    let mut off_by_hand = sound_off();
    off_by_hand
        .extra_variables
        .insert("PROTON_NO_NTSYNC".to_owned(), "1".to_owned());
    assert_eq!(ntsync(&off_by_hand).as_deref(), Some("1"));
    let mut on_by_hand = off;
    on_by_hand
        .extra_variables
        .insert("PROTON_NO_NTSYNC".to_owned(), "0".to_owned());
    assert_eq!(ntsync(&on_by_hand).as_deref(), Some("0"));
}

#[test]
fn storage_workers_are_two_thirds_of_the_processors_from_4_to_16() {
    let fixture = Fixture::new();
    let ready = fixture.ready();
    let joined = fixture.joined();
    for (processors, workers) in [
        (1, "4"),
        (6, "4"),
        (7, "4"),
        (8, "5"),
        (12, "8"),
        (24, "16"),
        (25, "16"),
        (26, "16"),
        (64, "16"),
    ] {
        let start = fixture
            .plan_with(&sound_off(), None, &[], &ready, &joined, processors)
            .expect("a start");
        assert_eq!(
            variables(&start)
                .get("LARP_DSTORAGE_WORKERS")
                .map(String::as_str),
            Some(workers),
            "{processors} processors"
        );
    }
}

#[test]
fn paths_larp_cannot_take_are_refused_with_their_reason() {
    let fixture = Fixture::new();
    let ready = fixture.ready();
    let plan = |joined| fixture.plan_with(&sound_off(), None, &[], &ready, &joined, 8);
    let mut joined = fixture.joined();
    for (name, character) in [
        ("100%.exe", Character::Percent),
        ("say \"hi\".exe", Character::Quote),
        ("two\nlines.exe", Character::LineBreak),
    ] {
        joined.exe = fixture.path("data/game/joined").join(name);
        match plan(joined.clone()) {
            Err(PlanError::Refused(refused)) => {
                assert_eq!(refused.character, character, "{name:?}");
                assert_eq!(refused.path, joined.exe);
            }
            other => panic!("{name:?}: {other:?}"),
        }
    }
    joined.exe = fixture
        .path("data/game/joined")
        .join(PathBuf::from(OsString::from_vec(b"\xff.exe".to_vec())));
    let refused = plan(joined.clone());
    assert!(
        matches!(&refused, Err(PlanError::NotUnicode { path }) if *path == joined.exe),
        "{refused:?}"
    );
    let mut joined = fixture.joined();
    joined.read_only = vec![fixture.path("disk/a:b")];
    let refused = plan(joined);
    assert!(
        matches!(&refused, Err(PlanError::Colon { path }) if *path == fixture.path("disk/a:b")),
        "{refused:?}"
    );
}

/// A preset or known fix's ntsync and HDR names never decide over the Proton page's switches,
/// and the rest of the preset still reaches the start.
#[test]
fn preset_ntsync_and_hdr_names_follow_the_switches_and_the_rest_reaches_the_start() {
    let fixture = Fixture::new();
    let names = ["PROTON_NO_NTSYNC", "PROTON_ENABLE_HDR", "LARP_HDR"];
    let rest = [
        setting("LARP_FRAME_RATE", "30"),
        setting("--console", "series-x"),
    ];
    for ntsync in [true, false] {
        for hdr in [true, false] {
            for value in ["0", "1"] {
                let mut preset: Vec<Setting> =
                    names.iter().map(|name| setting(name, value)).collect();
                preset.extend(rest.iter().cloned());
                let mut settings = sound_off();
                settings.ntsync = ntsync;
                settings.hdr = hdr;
                let start = fixture.plan(&settings, None, &preset).expect("a start");
                let mut expected = common(&fixture);
                if ntsync {
                    expected.remove("PROTON_NO_NTSYNC");
                } else {
                    expected.insert("PROTON_NO_NTSYNC".to_owned(), "1".to_owned());
                }
                if hdr {
                    for name in ["PROTON_ENABLE_HDR", "DXVK_HDR", "LARP_HDR"] {
                        expected.insert(name.to_owned(), "1".to_owned());
                    }
                }
                assert_eq!(
                    variables(&start),
                    expected,
                    "ntsync={ntsync} hdr={hdr} value={value}"
                );
                assert_eq!(
                    start.larp_arguments,
                    Vec::<String>::new(),
                    "ntsync={ntsync} hdr={hdr} value={value}"
                );
                assert_eq!(
                    file_values(&start, "menu_style.ini")
                        .get("console")
                        .map(String::as_str),
                    Some("series-x")
                );
                assert_eq!(
                    file_values(&start, "settings.ini")
                        .get("frame_rate")
                        .map(String::as_str),
                    Some("30")
                );
            }
        }
    }
}

/// A person's own extra variable on the Proton page stays after the HDR switch, as today: the
/// page shows what they typed.
#[test]
fn a_variable_of_the_person_comes_after_the_hdr_switch() {
    let fixture = Fixture::new();
    let cases: [(&str, &str, bool, Added); 4] = [
        (
            "LARP_HDR",
            "0",
            true,
            &[
                ("PROTON_ENABLE_HDR", "1"),
                ("DXVK_HDR", "1"),
                ("LARP_HDR", "0"),
            ],
        ),
        (
            "PROTON_ENABLE_HDR",
            "0",
            true,
            &[
                ("PROTON_ENABLE_HDR", "0"),
                ("DXVK_HDR", "1"),
                ("LARP_HDR", "1"),
            ],
        ),
        ("LARP_HDR", "1", false, &[("LARP_HDR", "1")]),
        (
            "PROTON_ENABLE_HDR",
            "1",
            false,
            &[("PROTON_ENABLE_HDR", "1")],
        ),
    ];
    for (name, value, hdr, expected) in cases {
        let mut settings = sound_off();
        settings.hdr = hdr;
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        assert_eq!(
            variables(&start),
            with(common(&fixture), expected),
            "{name}={value} hdr={hdr}"
        );
    }
}

/// A preset or known fix's HDR and Wayland driver names never decide over the Proton page's
/// switches, and the rest of the preset still reaches the start.
#[test]
fn preset_hdr_and_wayland_driver_names_follow_the_switches_and_the_rest_reaches_the_start() {
    let fixture = Fixture::new();
    let names = [
        "PROTON_FORCE_HDR",
        "WAYLANDDRV_RAWINPUT",
        "PROTON_NO_WM_DECORATION",
    ];
    let rest = [
        setting("LARP_FRAME_RATE", "30"),
        setting("--console", "series-x"),
    ];
    for hdr in [true, false] {
        for raw_input in [true, false] {
            for no_frame in [true, false] {
                for value in ["0", "1"] {
                    let mut preset: Vec<Setting> =
                        names.iter().map(|name| setting(name, value)).collect();
                    preset.extend(rest.iter().cloned());
                    let mut settings = sound_off();
                    settings.hdr = hdr;
                    if raw_input {
                        settings
                            .wayland_driver_options
                            .insert("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned());
                    }
                    if no_frame {
                        settings
                            .wayland_driver_options
                            .insert("PROTON_NO_WM_DECORATION".to_owned(), "1".to_owned());
                    }
                    let start = fixture.plan(&settings, None, &preset).expect("a start");
                    let mut expected = common(&fixture);
                    if hdr {
                        for name in ["PROTON_ENABLE_HDR", "DXVK_HDR", "LARP_HDR"] {
                            expected.insert(name.to_owned(), "1".to_owned());
                        }
                    }
                    if raw_input {
                        expected.insert("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned());
                    }
                    if no_frame {
                        expected.insert("PROTON_NO_WM_DECORATION".to_owned(), "1".to_owned());
                    }
                    assert_eq!(
                        variables(&start),
                        expected,
                        "hdr={hdr} raw_input={raw_input} no_frame={no_frame} value={value}"
                    );
                    assert_eq!(
                        start.larp_arguments,
                        Vec::<String>::new(),
                        "hdr={hdr} raw_input={raw_input} no_frame={no_frame} value={value}"
                    );
                    assert_eq!(
                        file_values(&start, "settings.ini")
                            .get("frame_rate")
                            .map(String::as_str),
                        Some("30")
                    );
                    assert_eq!(
                        file_values(&start, "menu_style.ini")
                            .get("console")
                            .map(String::as_str),
                        Some("series-x")
                    );
                }
            }
        }
    }
}

/// A person's own extra variable on the Proton page comes after the HDR and Wayland driver
/// switches: the page shows what they typed.
#[test]
fn a_variable_of_the_person_comes_after_the_hdr_and_wayland_driver_switches() {
    let fixture = Fixture::new();
    let cases: [(bool, &str, Added); 2] = [
        (false, "1", &[("PROTON_FORCE_HDR", "1")]),
        (
            true,
            "0",
            &[
                ("PROTON_ENABLE_HDR", "1"),
                ("DXVK_HDR", "1"),
                ("LARP_HDR", "1"),
                ("PROTON_FORCE_HDR", "0"),
            ],
        ),
    ];
    for (hdr, value, expected) in cases {
        let mut settings = sound_off();
        settings.hdr = hdr;
        settings
            .extra_variables
            .insert("PROTON_FORCE_HDR".to_owned(), value.to_owned());
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        assert_eq!(
            variables(&start),
            with(common(&fixture), expected),
            "PROTON_FORCE_HDR={value} hdr={hdr}"
        );
    }
    for name in ["WAYLANDDRV_RAWINPUT", "PROTON_NO_WM_DECORATION"] {
        for on in [true, false] {
            let mut settings = sound_off();
            if on {
                settings
                    .wayland_driver_options
                    .insert(name.to_owned(), "1".to_owned());
            }
            settings
                .extra_variables
                .insert(name.to_owned(), "0".to_owned());
            let start = fixture.plan(&settings, None, &[]).expect("a start");
            assert_eq!(
                variables(&start),
                with(common(&fixture), &[(name, "0")]),
                "{name}=0 with its switch on={on}"
            );
        }
    }
}

/// The built-in list's presets and fixes start with the same variables as before the switches
/// decided over their ntsync and HDR names: captured on `6cd8e70` before that change.
#[test]
fn built_in_presets_and_fixes_start_with_the_same_variables_as_before() {
    use sixstar::engine::list::{CardMaker, Lists, Remedy, Size};
    use sixstar::engine::preset::{Card as PresetCard, Computer, Launch};

    const STARTS: &[(&str, &str, Added, Arguments)] = &[
        (
            "very-low",
            "none",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1280x720"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "very-low",
            "amd",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1280x720"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER", "fsr"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "very-low",
            "rtx40",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "1280x720"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "very-low",
            "rtx50",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "1280x720"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "very-low",
            "intel",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1280x720"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "low",
            "none",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "low",
            "amd",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER", "fsr"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "low",
            "rtx40",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "low",
            "rtx50",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "low",
            "intel",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "2 levels down"),
                ("LARP_UPSCALER_SCALE", "performance"),
            ],
            &["--console", "series-s", "--stream-budget", "2400"],
        ),
        (
            "balanced",
            "none",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "1 level down"),
                ("LARP_UPSCALER_SCALE", "balanced"),
            ],
            &["--console", "series-s"],
        ),
        (
            "balanced",
            "amd",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "1 level down"),
                ("LARP_UPSCALER", "fsr"),
                ("LARP_UPSCALER_SCALE", "balanced"),
            ],
            &["--console", "series-s"],
        ),
        (
            "balanced",
            "rtx40",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "1 level down"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "balanced"),
            ],
            &["--console", "series-s"],
        ),
        (
            "balanced",
            "rtx50",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "1 level down"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "balanced"),
            ],
            &["--console", "series-s"],
        ),
        (
            "balanced",
            "intel",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_RATE", "30"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "1 level down"),
                ("LARP_UPSCALER_SCALE", "balanced"),
            ],
            &["--console", "series-s"],
        ),
        (
            "high",
            "none",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-s"],
        ),
        (
            "high",
            "amd",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_GENERATOR", "fsr"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER", "fsr"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-s"],
        ),
        (
            "high",
            "rtx40",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "2x"),
                ("LARP_FRAME_GENERATOR", "dlss"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "2560x1440"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-s"],
        ),
        (
            "high",
            "rtx50",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "2x"),
                ("LARP_FRAME_GENERATOR", "dlss"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "2560x1440"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-s"],
        ),
        (
            "high",
            "intel",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_RESOLUTION", "2560x1440"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-s"],
        ),
        (
            "very-high",
            "none",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-x"],
        ),
        (
            "very-high",
            "amd",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_FRAME_GENERATOR", "fsr"),
                ("LARP_RESOLUTION", "1920x1080"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER", "fsr"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-x"],
        ),
        (
            "very-high",
            "rtx40",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "2x"),
                ("LARP_FRAME_GENERATOR", "dlss"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "2560x1440"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-x"],
        ),
        (
            "very-high",
            "rtx50",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "2x"),
                ("LARP_FRAME_GENERATOR", "dlss"),
                ("LARP_REFLEX", "boost"),
                ("LARP_RESOLUTION", "3840x2160"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER", "dlss"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-x"],
        ),
        (
            "very-high",
            "intel",
            &[
                ("LARP_DISPLAY_MODE", "borderless"),
                ("LARP_FRAME_GENERATION", "off"),
                ("LARP_RESOLUTION", "2560x1440"),
                ("LARP_TEXTURE_DETAIL", "full"),
                ("LARP_UPSCALER_SCALE", "quality"),
            ],
            &["--console", "series-x"],
        ),
    ];
    const FIXES: &[(&str, Added, Arguments)] = &[
        (
            "series-s-native",
            &[("LARP_UPSCALER_SCALE", "quality")],
            &[],
        ),
        (
            "render-target-pool",
            &[("LARP_UPSCALER_SCALE", "quality")],
            &[],
        ),
        ("stream-budget", &[], &["--stream-budget", "2400"]),
    ];

    let fixture = Fixture::new();
    let lists = Lists::open(&fixture.path("home/.config/sixstar"));
    let list = lists.current();
    let computer = |card: Option<PresetCard>, display| Computer {
        card,
        ram: Some(32 << 30),
        threads: Some(16),
        display,
    };
    let profiles: Vec<(&str, Computer)> = vec![
        ("none", computer(None, None)),
        (
            "amd",
            computer(
                Some(PresetCard {
                    name: "AMD Radeon RX 7900 XTX (RADV NAVI31)".into(),
                    maker: Some(CardMaker::Amd),
                    video_memory: Some(24 << 30),
                }),
                Some(Size {
                    width: 1920,
                    height: 1080,
                }),
            ),
        ),
        (
            "rtx40",
            computer(
                Some(PresetCard {
                    name: "NVIDIA GeForce RTX 4070".into(),
                    maker: Some(CardMaker::Nvidia),
                    video_memory: Some(12 << 30),
                }),
                Some(Size {
                    width: 2560,
                    height: 1440,
                }),
            ),
        ),
        (
            "rtx50",
            computer(
                Some(PresetCard {
                    name: "NVIDIA GeForce RTX 5090".into(),
                    maker: Some(CardMaker::Nvidia),
                    video_memory: Some(32 << 30),
                }),
                Some(Size {
                    width: 3840,
                    height: 2160,
                }),
            ),
        ),
        (
            "intel",
            computer(
                Some(PresetCard {
                    name: "Intel(R) Arc(TM) B580 Graphics".into(),
                    maker: Some(CardMaker::Intel),
                    video_memory: Some(12 << 30),
                }),
                Some(Size {
                    width: 3840,
                    height: 2160,
                }),
            ),
        ),
    ];
    assert_eq!(STARTS.len(), list.presets.len() * profiles.len());
    for (id, profile, vars, args) in STARTS {
        let preset = list
            .presets
            .iter()
            .find(|preset| preset.id == *id)
            .unwrap_or_else(|| panic!("the built-in list has the preset {id}"));
        let (_, computer) = profiles
            .iter()
            .find(|(name, _)| name == profile)
            .unwrap_or_else(|| panic!("the profile {profile}"));
        let launch = Launch::new(
            Overrides::strict(),
            Some(preset),
            computer,
            &BTreeMap::new(),
        );
        assert_eq!(launch.unusable, [], "{id} {profile}");
        let settings: Vec<Setting> = launch.settings.into_iter().map(|a| a.setting).collect();
        let start = fixture
            .plan(&sound_off(), None, &settings)
            .expect("a start");
        let (files, args) = captured_files(vars, args);
        assert_eq!(variables(&start), common(&fixture), "{id} {profile}");
        assert_eq!(start.larp_arguments, args, "{id} {profile}");
        for (name, expected) in files {
            assert_eq!(
                file_values(&start, &name),
                expected,
                "{id} {profile}: {name}"
            );
        }
    }
    let settings: Vec<_> = list
        .fixes
        .iter()
        .filter_map(|fix| match &fix.remedy {
            Remedy::Setting(setting) => Some((fix.id.as_str(), setting)),
            Remedy::Step(_) => None,
        })
        .collect();
    assert_eq!(FIXES.len(), settings.len());
    for (id, fixing) in settings {
        let (_, vars, args) = FIXES
            .iter()
            .find(|(known, ..)| *known == id)
            .unwrap_or_else(|| panic!("the fix {id}"));
        let start = fixture
            .plan(&sound_off(), None, std::slice::from_ref(fixing))
            .expect("a start");
        let (files, args) = captured_files(vars, args);
        assert_eq!(variables(&start), common(&fixture), "{id}");
        assert_eq!(start.larp_arguments, args, "{id}");
        for (name, expected) in files {
            assert_eq!(file_values(&start, &name), expected, "{id}: {name}");
        }
    }
}

/// Turns the routes captured before larp's files took the F10 choices into what the start gives:
/// each F10 choice in its file under larp's key, a table value larp's file does not take as its
/// argument, and the frame rate cap 60 where the preset sets none.
fn captured_files(vars: Added, args: Arguments) -> (CapturedFiles, Vec<String>) {
    use sixstar::engine::list::{ALLOWED, Destination};
    let mut settings = BTreeMap::new();
    let mut menu = BTreeMap::new();
    let mut controls = BTreeMap::new();
    let mut place = |name: &str, value: &str| {
        let allowed = ALLOWED
            .iter()
            .find(|allowed| allowed.name == name)
            .unwrap_or_else(|| panic!("the table has {name}"));
        let f10 = allowed
            .f10
            .as_ref()
            .unwrap_or_else(|| panic!("{name} is an F10 option"));
        let map = match f10.saved {
            Destination::Picture | Destination::Untested | Destination::Layer => &mut settings,
            Destination::MenuStyle => &mut menu,
            Destination::Controls => &mut controls,
        };
        map.insert(f10.key.to_owned(), value.to_owned());
    };
    for (name, value) in vars {
        place(name, value);
    }
    let mut expected_args = Vec::new();
    let (pairs, remainder) = args.as_chunks::<2>();
    match remainder {
        [] => {}
        other => panic!("an argument without its value: {other:?}"),
    }
    for pair in pairs {
        let allowed = ALLOWED
            .iter()
            .find(|allowed| allowed.name == pair[0])
            .unwrap_or_else(|| panic!("the table has {}", pair[0]));
        let choice = allowed
            .f10
            .as_ref()
            .is_some_and(|f10| f10.choices.contains(&pair[1]));
        if choice {
            place(pair[0], pair[1]);
        } else {
            expected_args.push(pair[0].to_owned());
            expected_args.push(pair[1].to_owned());
        }
    }
    settings
        .entry("frame_rate".to_owned())
        .or_insert_with(|| "60".to_owned());
    (
        vec![
            ("settings.ini".to_owned(), settings),
            ("menu_style.ini".to_owned(), menu),
            ("controls.ini".to_owned(), controls),
        ],
        expected_args,
    )
}

/// G-odd: a person's frame rate cap of 75 is a value larp's file does not take, so it reaches
/// larp by the variable, and the file's line stays as it is.
#[test]
fn a_persons_frame_rate_goes_by_variable_and_the_file_line_stays() {
    let fixture = Fixture::new();
    let preset = [setting("LARP_FRAME_RATE", "75")];
    let fresh = fixture.plan(&sound_off(), None, &preset).expect("a start");
    assert_eq!(
        variables(&fresh).get("LARP_FRAME_RATE").map(String::as_str),
        Some("75")
    );
    assert!(!file_values(&fresh, "settings.ini").contains_key("frame_rate"));

    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    let original = b"frame_rate = 30\n";
    fs::write(title.join("settings.ini"), original).expect("write the settings file");
    let record = fixture.path("data/save-store/00000000/graphics.json");
    fs::create_dir_all(record.parent().expect("a folder")).expect("make the record's folder");
    fs::write(
        &record,
        r#"{"version":1,"folders":{"game/data/00000000":{"LARP_FRAME_RATE":"30"}}}"#,
    )
    .expect("write the record");
    let kept = fixture.plan(&sound_off(), None, &preset).expect("a start");
    assert_eq!(
        variables(&kept).get("LARP_FRAME_RATE").map(String::as_str),
        Some("75")
    );
    let settings = kept
        .graphics
        .files
        .iter()
        .find(|file| file.name == "settings.ini")
        .expect("the settings file");
    assert_eq!(settings.bytes, original, "the file's line stays as it is");

    // A person's extra variable on the Proton page wins over the preset and the file line stays
    // as it is.
    let mut overridden = sound_off();
    overridden
        .extra_variables
        .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
    let start = fixture
        .plan(&overridden, None, &[setting("LARP_FRAME_RATE", "30")])
        .expect("a start");
    assert_eq!(
        variables(&start).get("LARP_FRAME_RATE").map(String::as_str),
        Some("40")
    );
    let settings = start
        .graphics
        .files
        .iter()
        .find(|file| file.name == "settings.ini")
        .expect("the settings file");
    assert_eq!(settings.bytes, original, "the file's line stays as it is");

    // While the game's change is open, a launch-route option gets no variable and no line write.
    let changed = b"frame_rate = 30\nframe_rate = 60\n";
    fs::write(title.join("settings.ini"), changed).expect("write the game's change");
    let open = fixture.plan(&sound_off(), None, &preset).expect("a start");
    assert!(!variables(&open).contains_key("LARP_FRAME_RATE"));
    let settings = open
        .graphics
        .files
        .iter()
        .find(|file| file.name == "settings.ini")
        .expect("the settings file");
    assert_eq!(settings.bytes, changed, "the open line stays as it is");
    let record_written = open.graphics.record.as_ref().expect("the record");
    assert!(
        String::from_utf8_lossy(&record_written.bytes).contains("\"LARP_FRAME_RATE\":\"30\""),
        "the record keeps what it held"
    );
}

/// U18-b: the three files lie in the title's folder of the save set `LARP_DATA_DIR` names.
#[test]
fn the_files_lie_in_the_titles_folder_of_the_save_set() {
    let fixture = Fixture::new();
    let config = fixture.path("disk/Game Folder/MicrosoftGame.Config");
    for (text, folder) in [
        ("<Game><TitleId>1A2B3C4D</TitleId></Game>", "1A2B3C4D"),
        ("<Game><TitleId>1a2b</TitleId></Game>", "00001A2B"),
        ("<config/>", "00000000"),
        ("<Game></Game>", "00000000"),
    ] {
        fs::write(&config, text).expect("write the config");
        let mut settings = sound_off();
        settings.game_folder = Some(fixture.path("disk/Game Folder"));
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        let title = fixture.path(&format!("data/game/data/{folder}"));
        for file in &start.graphics.files {
            assert_eq!(file.path.parent(), Some(title.as_path()), "{text}");
        }
        let controls = win(&title.join("controls.ini"));
        assert_eq!(
            variables(&start)
                .get("LARP_CONTROLS_INI")
                .map(String::as_str),
            Some(controls.as_str()),
            "{text}"
        );
        let record = start.graphics.record.as_ref().expect("a record");
        assert_eq!(
            record.path,
            fixture.path(&format!("data/save-store/{folder}/graphics.json")),
            "{text}"
        );
    }
    // An exe joined from elsewhere names the same title folder.
    fs::write(&config, "<Game><TitleId>1A2B3C4D</TitleId></Game>").expect("write the config");
    let mut settings = sound_off();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    let ready = fixture.ready();
    let mut joined = fixture.joined();
    let first = fixture
        .plan_with(
            &settings,
            None,
            &[],
            &ready,
            &joined,
            crate::fixture::PROCESSORS,
        )
        .expect("a start");
    joined.exe = fixture.path("elsewhere/game.exe");
    let second = fixture
        .plan_with(
            &settings,
            None,
            &[],
            &ready,
            &joined,
            crate::fixture::PROCESSORS,
        )
        .expect("a start");
    assert_eq!(first.graphics.files, second.graphics.files);
    assert!(first.graphics.files.iter().all(|file| {
        file.path
            .starts_with(fixture.path("data/game/data/1A2B3C4D"))
    }));
}

/// U18-f: the variables and arguments stay identical when a file-route option changes, and only
/// the changed variable moves when a launch-route option changes; no file-route key is ever a
/// variable or an argument.
#[test]
fn the_variables_and_arguments_change_only_with_a_launch_route_option() {
    let fixture = Fixture::new();
    let base = [
        setting("gamma", "10"),
        setting("LARP_RESOLUTION", "1920x1080"),
        setting("--stream-budget", "2400"),
        setting("LARP_FRAME_RATE", "75"),
    ];
    let mut other_file = base.clone();
    other_file[0] = setting("gamma", "15");
    let mut other_launch = base.clone();
    other_launch[3] = setting("LARP_FRAME_RATE", "80");
    let one = fixture.plan(&sound_off(), None, &base).expect("a start");
    let two = fixture
        .plan(&sound_off(), None, &other_file)
        .expect("a start");
    let three = fixture
        .plan(&sound_off(), None, &other_launch)
        .expect("a start");
    assert_eq!(variables(&one), variables(&two));
    assert_eq!(one.larp_arguments, two.larp_arguments);
    assert_eq!(one.batch_text, two.batch_text);
    assert_eq!(one.larp_arguments, ["--stream-budget", "2400"]);
    assert_eq!(one.larp_arguments, three.larp_arguments);
    let mut expected = variables(&one);
    expected.insert("LARP_FRAME_RATE".to_owned(), "80".to_owned());
    assert_eq!(variables(&three), expected);
    let seen = variables(&one);
    for allowed in sixstar::engine::list::ALLOWED {
        if let Some(f10) = &allowed.f10
            && allowed.place == sixstar::engine::list::Place::File
        {
            assert!(!seen.contains_key(allowed.name), "{}", allowed.name);
            assert!(!one.larp_arguments.iter().any(|arg| arg.as_str() == f10.key));
        }
    }
    assert!(!seen.contains_key("LARP_RESOLUTION"));
    assert_eq!(
        file_values(&one, "settings.ini")
            .get("resolution")
            .map(String::as_str),
        Some("1920x1080")
    );
    assert_eq!(
        file_values(&one, "settings.ini")
            .get("gamma")
            .map(String::as_str),
        Some("10")
    );
}

/// What an NVIDIA start adds over [`common`] with no preset, in the fixture's paths.
fn nvidia(fixture: &Fixture) -> BTreeMap<String, String> {
    let cache = fixture.path("data/game/cache/gl-shader-cache");
    with(
        common(fixture),
        &[
            ("PROTON_FORCE_NVAPI", "1"),
            ("__GL_SHADER_DISK_CACHE", "1"),
            ("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "0"),
            ("__GL_SHADER_DISK_CACHE_SIZE", "4026531840"),
            (
                "__GL_SHADER_DISK_CACHE_PATH",
                cache.to_str().expect("Unicode"),
            ),
            (
                "DXVK_FILTER_DEVICE_UUID",
                "0102030405060708090a0b0c0d0e0f10",
            ),
        ],
    )
}

/// Lays out larp's release with DLSS's three files, and links its `bin/dlss` into the prepared
/// larp folder, as the setup does.
fn release_dlss(fixture: &Fixture) {
    let release = fixture.path("data/tools/larp/1/files/Larp/bin/dlss");
    fs::create_dir_all(&release).expect("make the release's folder");
    for name in ["nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll"] {
        fs::write(release.join(name), "MZ").expect("write a DLL");
    }
    symlink(&release, fixture.path("data/tools/.setup/larp/1/bin/dlss")).expect("link bin/dlss");
}

#[test]
fn nvidia_start_names_the_release_s_dlss_folder_only_where_its_upscaler_is() {
    let fixture = Fixture::new();
    let nvidia_card = card(Maker::Nvidia, DriverId::Nvidia);
    let preset = [
        setting("LARP_UPSCALER", "dlss"),
        setting("--console", "series-s"),
    ];
    let without = fixture
        .plan(&sound_off(), Some(&nvidia_card), &preset)
        .expect("a start");
    let expected_without = nvidia(&fixture);
    assert_eq!(variables(&without), expected_without);
    assert!(!without.to_string().contains("LARP_DLSS_PATH"), "{without}");
    assert_eq!(
        file_values(&without, "settings.ini")
            .get("upscaler")
            .map(String::as_str),
        Some("dlss")
    );

    release_dlss(&fixture);
    let dlss = fixture.path("data/tools/.setup/larp/1/bin/dlss");
    let start = fixture
        .plan(&sound_off(), Some(&nvidia_card), &preset)
        .expect("a start");
    let expected = with(expected_without, &[("LARP_DLSS_PATH", &win(&dlss))]);
    assert_eq!(variables(&start), expected);
    assert_eq!(start.larp_arguments, without.larp_arguments);
    assert!(
        start
            .to_string()
            .contains(&format!("\n  LARP_DLSS_PATH={}\n", win(&dlss))),
        "{start}"
    );
    // The game reads it from the tools, which it may never write.
    let Isolation::Sandbox(fence) = &start.isolation else {
        panic!("the sandbox is on: {:?}", start.isolation);
    };
    assert_eq!(fence.read_only[0], fixture.path("data/tools"));
    assert!(dlss.starts_with(&fence.read_only[0]));
    assert!(!dlss.starts_with(&fence.game));
    assert!(
        fence
            .extra
            .iter()
            .all(|folder| !dlss.starts_with(&folder.path))
    );

    // Other cards, and a start without a known card, are as they were.
    let amd = fixture
        .plan(&sound_off(), Some(&card(Maker::Amd, DriverId::Radv)), &[])
        .expect("a start");
    assert_eq!(variables(&amd).get("LARP_DLSS_PATH"), None);
    let intel = fixture
        .plan(&sound_off(), Some(&card(Maker::Intel, DriverId::Anv)), &[])
        .expect("a start");
    assert_eq!(variables(&intel).get("LARP_DLSS_PATH"), None);
    let unknown = fixture.plan(&sound_off(), None, &[]).expect("a start");
    assert_eq!(variables(&unknown), common(&fixture));
}

/// larp would not read a link out of the sandbox's tools, nor a file it may not open: the start
/// names no DLSS folder for either, and is made all the same.
#[test]
fn a_dlss_upscaler_that_is_a_link_or_cannot_be_read_names_no_dlss_folder() {
    let fixture = Fixture::new();
    let nvidia_card = card(Maker::Nvidia, DriverId::Nvidia);
    let dlss = fixture.path("data/tools/.setup/larp/1/bin/dlss");
    fs::create_dir_all(&dlss).expect("make bin/dlss");
    let upscaler = dlss.join("nvngx_dlss.dll");
    fs::write(fixture.path("home/nvngx_dlss.dll"), "MZ").expect("write a DLL elsewhere");
    symlink(fixture.path("home/nvngx_dlss.dll"), &upscaler).expect("link the DLL");
    let linked = fixture
        .plan(&sound_off(), Some(&nvidia_card), &[])
        .expect("a start");
    assert_eq!(variables(&linked), nvidia(&fixture));

    fs::remove_file(&upscaler).expect("take the link away");
    fs::create_dir_all(&upscaler).expect("make a folder of its name");
    let folder = fixture
        .plan(&sound_off(), Some(&nvidia_card), &[])
        .expect("a start");
    assert_eq!(variables(&folder), nvidia(&fixture));

    fs::remove_dir(&upscaler).expect("take the folder away");
    fs::write(&upscaler, "MZ").expect("write the DLL");
    let opens = fixture
        .plan(&sound_off(), Some(&nvidia_card), &[])
        .expect("a start");
    assert_eq!(
        variables(&opens).get("LARP_DLSS_PATH"),
        Some(&win(&dlss)),
        "the control: a file of its own that opens"
    );
    if rustix::process::geteuid().is_root() {
        eprintln!("skipped: a root user cannot be refused a permission");
        return;
    }
    fs::set_permissions(&upscaler, fs::Permissions::from_mode(0o000)).expect("lock the DLL");
    let locked = fixture
        .plan(&sound_off(), Some(&nvidia_card), &[])
        .expect("a start");
    assert_eq!(variables(&locked), nvidia(&fixture));
}

#[test]
fn hdr_reaches_an_nvidia_start() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.hdr = true;
    let start = fixture
        .plan(&settings, Some(&card(Maker::Nvidia, DriverId::Nvidia)), &[])
        .expect("a start");
    let expected = with(
        nvidia(&fixture),
        &[
            ("PROTON_ENABLE_HDR", "1"),
            ("DXVK_HDR", "1"),
            ("LARP_HDR", "1"),
        ],
    );
    assert_eq!(variables(&start), expected);
}

/// NVIDIA's clothing workaround is off until the person, a preset or a fix sets it.
#[test]
fn clothing_workaround_reaches_the_start_only_when_set() {
    let fixture = Fixture::new();
    let nvidia_card = card(Maker::Nvidia, DriverId::Nvidia);
    let plain = fixture
        .plan(&sound_off(), Some(&nvidia_card), &[])
        .expect("a start");
    assert_eq!(variables(&plain), nvidia(&fixture));

    let workaround = [("VKD3D_DISABLE_EXTENSIONS", "VK_NV_raw_access_chains")];
    let preset = [setting(
        "VKD3D_DISABLE_EXTENSIONS",
        "VK_NV_raw_access_chains",
    )];
    let by_preset = fixture
        .plan(&sound_off(), Some(&nvidia_card), &preset)
        .expect("a start");
    assert_eq!(variables(&by_preset), with(nvidia(&fixture), &workaround));

    let mut settings = sound_off();
    settings.extra_variables.insert(
        "VKD3D_DISABLE_EXTENSIONS".to_owned(),
        "VK_NV_raw_access_chains".to_owned(),
    );
    let by_person = fixture
        .plan(&settings, Some(&nvidia_card), &[])
        .expect("a start");
    assert_eq!(variables(&by_person), with(nvidia(&fixture), &workaround));
}

#[test]
fn a_private_start_passes_the_actual_set_through_both_containers() {
    let fixture = Fixture::new();
    let mut ready = fixture.ready();
    ready.saves = fixture.path("data/save-store/0000A1B2/sets/larp");
    let start = fixture
        .plan_with(
            &sound_off(),
            None,
            &[],
            &ready,
            &fixture.joined(),
            crate::fixture::PROCESSORS,
        )
        .unwrap();
    let vars = variables(&start);
    assert_eq!(vars["LARP_DATA_DIR"], win(&ready.saves));
    assert_eq!(
        vars["PRESSURE_VESSEL_FILESYSTEMS_RW"],
        format!(
            "{}:{}:{}",
            ready.game.display(),
            ready.saves.display(),
            fixture.log().display()
        )
    );
    let Isolation::Sandbox(fence) = start.isolation else {
        panic!("the sandbox must be on");
    };
    assert_eq!(fence.saves.private, Some(ready.saves));
}

/// A build from its maker's release starts as larp's official release does, with its own
/// executable and the shader replacements beside it: an executable at the top of the build's
/// folder, and one in a `bin` folder. Everything else of the start stays larp's: the same
/// arguments, batch file, variables, shared game data and sandbox.
#[test]
fn a_build_at_each_layout_starts_with_larps_arguments_and_variables() {
    let fixture = Fixture::new();
    let official = fixture.plan(&sound_off(), None, &[]).expect("larp's start");
    assert_eq!(variables(&official), common(&fixture));
    assert_eq!(official.batch_text, BATCH_WITHOUT_ARGUMENTS);
    for (executable, shaders) in [
        (
            "data/tools/.setup/builds/fast/v1/fast.exe",
            "data/tools/.setup/builds/fast/v1/shader-replace",
        ),
        (
            "data/tools/.setup/builds/wide/v2/bin/run.exe",
            "data/tools/.setup/builds/wide/v2/bin/shader-replace",
        ),
    ] {
        fs::create_dir_all(fixture.path(shaders)).expect("make the build's shaders");
        fs::write(fixture.path(executable), "MZ").expect("write the build's executable");
        let ready = Ready {
            larp_exe: fixture.path(executable),
            ..fixture.ready()
        };
        let start = fixture
            .plan_with(
                &sound_off(),
                None,
                &[],
                &ready,
                &fixture.joined(),
                crate::fixture::PROCESSORS,
            )
            .expect("the build's start");
        let (larp, replaced) = (win(&fixture.path(executable)), win(&fixture.path(shaders)));
        assert_eq!(
            variables(&start),
            with(
                common(&fixture),
                &[
                    ("SIXSTAR_LARP", larp.as_str()),
                    ("LARP_SHADER_REPLACE", replaced.as_str()),
                ]
            ),
            "{executable}"
        );
        assert_eq!(start.batch_text, BATCH_WITHOUT_ARGUMENTS, "{executable}");
        assert_eq!(
            start.arguments,
            ["cmd", "/c", "sixstar-start.cmd"],
            "{executable}"
        );
        assert_eq!(start.program, official.program, "{executable}");
        assert_eq!(
            start.larp_arguments, official.larp_arguments,
            "{executable}"
        );
        assert_eq!(start.isolation, official.isolation, "{executable}");
    }
}

/// The run log names a larp from the person's repository only when the program this start
/// prepared is that larp's own prepared program.
#[test]
fn the_run_log_names_a_repository_larp_only_when_its_program_starts() {
    let fixture = Fixture::new();
    let link = "https://forge.example/maker/larp";
    let build = builds::larp_build(link).expect("a repository link");
    let source = builds::Source::of(&build);
    let key = source.key();
    let folder = fixture.path(&format!("data/tools/maker-{key}/v2.0.0"));
    fs::create_dir_all(folder.join("files/bin")).expect("the fork's files");
    fs::write(folder.join("files/bin/larp.exe"), b"MZ").expect("the fork's program");
    fs::write(
        folder.join("record.json"),
        r#"{"sha256":"0000000000000000000000000000000000000000000000000000000000000000","kind":"Zip","entries":[]}"#,
    )
    .expect("the version's record");
    fs::write(
        fixture.path(&format!("data/tools/maker-{key}/.installed.json")),
        serde_json::json!({
            "source": source,
            "version": "v2.0.0",
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        })
        .to_string(),
    )
    .expect("the installed record");
    let mut settings = sound_off();
    settings.own_builds.add(link, true);
    settings
        .own_builds
        .set_rule(&build.id, builds::FileRule::Larp);
    settings.own_builds.set_program(&build.id, "bin/larp.exe");
    settings.build = Some(build.id.clone());

    // The fixture's prepared program is the official larp's: nothing claims the repository larp.
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.larp_log, None);

    // The repository larp's prepared program: the run log starts with its link and version.
    let ready = Ready {
        larp_exe: fixture.path(&format!(
            "data/tools/.setup/makers/{key}/v2.0.0/bin/larp.exe"
        )),
        ..fixture.ready()
    };
    let joined = fixture.joined();
    let start = fixture
        .plan_with(
            &settings,
            None,
            &[],
            &ready,
            &joined,
            crate::fixture::PROCESSORS,
        )
        .expect("a start");
    assert_eq!(
        start.larp_log.as_deref(),
        Some("sixstar: larp from https://forge.example/maker/larp, version v2.0.0")
    );
}

#[test]
fn with_the_lists_off_typed_variables_cross_and_sixstars_own_stand() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.lists_off = true;
    settings
        .extra_variables
        .insert("LARP_FRAME_RATE".to_owned(), "2000".to_owned());
    settings
        .extra_variables
        .insert("MANGOHUD".to_owned(), "1".to_owned());
    settings
        .extra_variables
        .insert("VK_ICD_FILENAMES".to_owned(), "/tmp/icd.json".to_owned());
    for (name, value) in [
        ("HOME", "/tmp/fake-home"),
        ("WAYLAND_DISPLAY", "wayland-99"),
        ("XDG_RUNTIME_DIR", "/tmp/run"),
        ("WINEPREFIX", "/tmp/prefix"),
        ("LARP_DATA_DIR", "Z:\\tmp\\data"),
        // Wine takes the first variable of a name in any letter case.
        ("LARP_DATA_dir", "Z:\\tmp\\data"),
        ("Path", "/tmp/bin"),
        ("PRESSURE_VESSEL_FILESYSTEMS_RW", "/"),
        ("SIXSTAR_LARP", "Z:\\other.exe"),
    ] {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let preset = [setting("LARP_FRAME_RATE", "30")];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let vars = variables(&start);
    assert_eq!(
        vars.get("LARP_FRAME_RATE").map(String::as_str),
        Some("2000")
    );
    assert_eq!(vars.get("MANGOHUD").map(String::as_str), Some("1"));
    assert_eq!(
        vars.get("VK_ICD_FILENAMES").map(String::as_str),
        Some("/tmp/icd.json")
    );
    let common = common(&fixture);
    for name in [
        "WINEPREFIX",
        "LARP_DATA_DIR",
        "PRESSURE_VESSEL_FILESYSTEMS_RW",
        "SIXSTAR_LARP",
        "PROTONPATH",
        "PROTON_ENABLE_WAYLAND",
    ] {
        assert_eq!(vars.get(name), common.get(name), "{name}");
    }
    for name in [
        "HOME",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "LARP_DATA_dir",
        "Path",
    ] {
        assert!(!vars.contains_key(name), "{name} was given by the start");
    }
    assert_eq!(
        start.let_through.variables,
        ["LARP_FRAME_RATE", "MANGOHUD", "VK_ICD_FILENAMES"]
    );
    assert_eq!(
        start.let_through.taken,
        [
            "HOME",
            "LARP_DATA_DIR",
            "LARP_DATA_dir",
            "PRESSURE_VESSEL_FILESYSTEMS_RW",
            "Path",
            "SIXSTAR_LARP",
            "WAYLAND_DISPLAY",
            "WINEPREFIX",
            "XDG_RUNTIME_DIR",
        ]
    );
    assert_eq!(start.let_through.settings, Vec::<String>::new());
    let shown = start.to_string();
    assert!(
        shown.contains(
            "lists: off, let through: variables LARP_FRAME_RATE, MANGOHUD, VK_ICD_FILENAMES; \
             taken by SixStar HOME, LARP_DATA_DIR, LARP_DATA_dir, PRESSURE_VESSEL_FILESYSTEMS_RW, \
             Path, SIXSTAR_LARP, WAYLAND_DISPLAY, WINEPREFIX, XDG_RUNTIME_DIR"
        ),
        "{shown}"
    );
}

#[test]
fn with_the_lists_on_a_saved_refused_entry_is_left_out_and_named() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings
        .extra_variables
        .insert("MANGOHUD".to_owned(), "1".to_owned());
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let vars = variables(&start);
    assert!(!vars.contains_key("MANGOHUD"), "MANGOHUD was given");
    assert_eq!(
        start.let_through,
        sixstar::engine::list::LetThrough::default()
    );
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, "MANGOHUD");
    assert_eq!(
        start.left_out[0].why,
        Fault::UnknownSetting("MANGOHUD".to_owned()).to_string()
    );
    assert!(start.to_string().contains("left out: MANGOHUD:"), "{start}");

    settings.extra_variables.clear();
    settings
        .extra_variables
        .insert("LARP_FRAME_RATE".to_owned(), "2000".to_owned());
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    let vars = variables(&start);
    assert!(!vars.contains_key("LARP_FRAME_RATE"));
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, "LARP_FRAME_RATE");
    assert_eq!(
        start.left_out[0].why,
        Fault::Value {
            name: "LARP_FRAME_RATE",
            value: "2000".to_owned(),
        }
        .to_string()
    );

    let plain = fixture.plan(&sound_off(), None, &[]).expect("a start");
    assert_eq!(
        plain.let_through,
        sixstar::engine::list::LetThrough::default()
    );
    assert_eq!(plain.left_out, Vec::new());
    let shown = plain.to_string();
    assert!(!shown.contains("lists: off"));
    assert!(!shown.contains("left out:"));
}

#[test]
fn with_the_lists_off_a_custom_setting_and_an_out_of_table_value_reach_larps_files() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let preset = [
        overrides
            .setting("foo", "1", Some(Destination::Picture))
            .expect("custom"),
        overrides
            .setting("bar", "two words", Some(Destination::Untested))
            .expect("custom"),
        overrides.setting("gamma", "999", None).expect("any value"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    assert_eq!(
        start.let_through.settings,
        ["picture/foo", "untested/bar", "gamma"]
    );
    assert_eq!(start.let_through.variables, Vec::<String>::new());
    let files = file_values(&start, "settings.ini");
    assert_eq!(files.get("foo").map(String::as_str), Some("1"));
    assert_eq!(files.get("bar").map(String::as_str), Some("two words"));
    assert_eq!(files.get("gamma").map(String::as_str), Some("999"));
    let shown = start.to_string();
    assert!(
        shown.contains("settings picture/foo, untested/bar, gamma"),
        "{shown}"
    );

    // With the switch off, the same preset slice built under it is left out of the start.
    let mut off = settings;
    off.lists_off = false;
    let start = fixture.plan(&off, None, &preset).expect("a start");
    assert_eq!(
        start.let_through,
        sixstar::engine::list::LetThrough::default()
    );
    let files = file_values(&start, "settings.ini");
    assert!(!files.contains_key("foo"), "{files:?}");
    assert!(!files.contains_key("bar"), "{files:?}");
    assert!(!files.contains_key("gamma"), "{files:?}");
}

#[test]
fn with_the_lists_off_an_older_proton_is_let_through_and_named() {
    let fixture = Fixture::new();
    let proton = fixture.path("data/tools/proton/P");
    fs::write(
        proton.join("toolmanifest.vdf"),
        "\"manifest\"\n{\n  \"require_tool_appid\" \"1628350\"\n}\n",
    )
    .expect("write the manifest");
    let mut settings = sound_off();
    settings.lists_off = true;
    settings.proton = Proton::installed(proton.clone());
    let start = fixture.plan(&settings, None, &[]).expect("a start");
    assert_eq!(start.let_through.proton.as_deref(), Some(proton.as_path()));
    assert!(
        start
            .to_string()
            .contains(&format!("older Proton {}", proton.display())),
        "{start}"
    );

    let mut off = settings;
    off.lists_off = false;
    let start = fixture.plan(&off, None, &[]).expect("a start");
    assert_eq!(start.let_through.proton, None);
    assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
    assert_eq!(start.left_out[0].name, proton.display().to_string());
}

#[test]
fn with_the_lists_off_a_typed_entry_naming_a_table_row_uses_the_rows_place() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.lists_off = true;
    for (name, value) in [
        ("--card-budget", "4096"),
        ("card_budget", "8192"),
        ("--console", "series-s"),
        ("frame_rate", "120"),
    ] {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let preset = [
        setting("LARP_FRAME_RATE", "30"),
        setting("--stream-budget", "2400"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let vars = variables(&start);
    for name in ["--card-budget", "card_budget", "--console", "frame_rate"] {
        assert!(
            !vars.contains_key(name),
            "{name} became an environment variable"
        );
    }
    assert_eq!(vars.get("LARP_FRAME_RATE").map(String::as_str), Some("120"));
    let args = &start.larp_arguments;
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--card-budget", "8192"]),
        "{args:?}"
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--console", "series-s"]),
        "{args:?}"
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--stream-budget", "2400"]),
        "{args:?}"
    );
}

/// Turning the lists off takes nothing away: what the table lets a person type on the Proton page
/// with them on reaches the game with them off too, over the page's switches and the card's own.
#[test]
fn what_the_lists_allow_stays_allowed_with_them_off() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.ntsync = false;
    let typed = [
        ("LARP_AMD_GLASS_PREPASS", "0"),
        ("LARP_HDR", "1"),
        ("PROTON_ENABLE_HDR", "1"),
        ("PROTON_NO_NTSYNC", "0"),
    ];
    for (name, value) in typed {
        settings
            .extra_variables
            .insert(name.to_owned(), value.to_owned());
    }
    let amd = card(Maker::Amd, DriverId::Radv);
    for lists_off in [false, true] {
        settings.lists_off = lists_off;
        let start = fixture.plan(&settings, Some(&amd), &[]).expect("a start");
        let vars = variables(&start);
        for (name, value) in typed {
            assert_eq!(
                vars.get(name).map(String::as_str),
                Some(value),
                "{name}, lists off: {lists_off}"
            );
        }
        assert_eq!(start.let_through.taken, Vec::<String>::new());
    }
}

/// A value for larp's command line stands between quotes in the batch file that starts it: one that
/// would end them, or that `cmd` expands, is left out and named, and the game starts without it.
#[test]
fn a_value_that_breaks_out_of_the_batch_file_is_left_out_with_the_lists_off() {
    let fixture = Fixture::new();
    let plain = fixture.plan(&sound_off(), None, &[]).expect("a start");
    let mut settings = sound_off();
    settings.lists_off = true;
    for name in ["--console", "--stream-budget", "--card-budget"] {
        for value in [
            "8\" & set LARP_DATA_DIR=Z:\\x & \"",
            "%PATH%",
            "100%",
            "8\\",
            "8\r\nexit",
        ] {
            settings.extra_variables = BTreeMap::from([(name.to_owned(), value.to_owned())]);
            let start = fixture.plan(&settings, None, &[]).expect("a start");
            assert_eq!(start.batch_text, plain.batch_text, "{name}={value:?}");
            let left_out: Vec<&str> = start
                .left_out
                .iter()
                .map(|left_out| left_out.name.as_str())
                .collect();
            assert_eq!(left_out, [name], "{value:?}");
        }
        settings.extra_variables = BTreeMap::from([(name.to_owned(), "a value & more".to_owned())]);
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        assert_eq!(start.larp_arguments, [name, "a value & more"]);
        assert_eq!(start.left_out, Vec::new());
    }
}

#[test]
fn with_the_lists_off_a_control_character_or_overlong_typed_entry_is_left_out_with_its_reason() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.lists_off = true;
    for (name, value, fault) in [
        (
            "A\n[larp exited with code 78]".to_owned(),
            "x".to_owned(),
            Fault::Hidden {
                field: "variable name",
            },
        ),
        (
            "A".to_owned(),
            "x\ny".to_owned(),
            Fault::Hidden {
                field: "variable value",
            },
        ),
        (
            "A".repeat(257),
            "x".to_owned(),
            Fault::TooLong {
                field: "variable name",
                length: 257,
                limit: 256,
            },
        ),
        (
            "A".to_owned(),
            "v".repeat(4097),
            Fault::TooLong {
                field: "variable value",
                length: 4097,
                limit: 4096,
            },
        ),
    ] {
        settings.extra_variables.clear();
        settings.extra_variables.insert(name.clone(), value);
        let start = fixture.plan(&settings, None, &[]).expect("a start");
        assert!(!variables(&start).contains_key(&name), "{name:?}");
        assert_eq!(start.left_out.len(), 1, "{:?}", start.left_out);
        assert_eq!(start.left_out[0].name, name);
        assert_eq!(start.left_out[0].why, fault.to_string(), "{name:?}");
        // Whatever the name holds, it stays on its own line of the run log.
        assert_eq!(start.left_out[0].to_string().lines().count(), 1, "{name:?}");
    }
}

#[test]
fn with_the_lists_off_a_known_larp_key_routes_to_its_table_row_not_a_custom_line() {
    let fixture = Fixture::new();
    let mut settings = sound_off();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let preset = [
        overrides
            .setting("frame_rate", "120", Some(Destination::Picture))
            .expect("the row by larp's key"),
        overrides
            .setting("lod_scale", "1.5", Some(Destination::Picture))
            .expect("the row by its earlier key"),
    ];
    let start = fixture.plan(&settings, None, &preset).expect("a start");
    let vars = variables(&start);
    assert_eq!(vars.get("LARP_FRAME_RATE").map(String::as_str), Some("120"));
    let files = file_values(&start, "settings.ini");
    assert!(
        !files.contains_key("frame_rate"),
        "the known key was written as a custom line: {files:?}"
    );
    assert_eq!(
        files.get("object_detail_distance").map(String::as_str),
        Some("1.5")
    );
}
