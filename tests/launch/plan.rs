//! What larp is started with, as one value: the variables, the arguments, the batch file and what
//! the sandbox shows, for each kind of card.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use sixstar::engine::find::Character;
use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker};
use sixstar::engine::launch::{Fence, Isolation, PlanError, Start, Switch};
use sixstar::engine::list::{Fault, Setting};
use sixstar::engine::sandbox::ExtraFolder;
use sixstar::engine::state::{ExtraFolder as PickedFolder, Settings};

use crate::fixture::{Fixture, win};

const UUID: [u8; 16] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10,
];

fn card(maker: Maker, driver: DriverId) -> Card {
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
        ("LARP_CACHE_DIR", windows("data/game/cache")),
        ("LARP_DATA_DIR", windows("data/game/data")),
        (
            "LARP_SHADER_REPLACE",
            windows("data/tools/.setup/larp/1/bin/shader-replace"),
        ),
        ("LARP_FRAME_RATE", "60".to_owned()),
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
            ("LARP_UPSCALER", "fsr"),
            ("LARP_UPSCALER_SCALE", "performance"),
            (
                "DXVK_FILTER_DEVICE_UUID",
                "0102030405060708090a0b0c0d0e0f10",
            ),
        ],
    );
    assert_eq!(variables(&start), expected);
    assert_eq!(start.larp_arguments, Vec::<String>::new());
    assert_eq!(start.batch_text, BATCH_WITHOUT_ARGUMENTS);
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
            ("LARP_FRAME_RATE", "30"),
        ],
    );
    assert_eq!(variables(&start), expected);
    assert_eq!(
        start.larp_arguments,
        ["--console", "series-x", "--stream-budget", "2400"]
    );
    assert_eq!(
        start.batch_text,
        "@echo off\r\n\
         \"%SIXSTAR_LARP%\" run \"%SIXSTAR_GAME%\" --execute \"--console\" \"series-x\" \
         \"--stream-budget\" \"2400\" >> \"%SIXSTAR_LOG%\" 2>&1\r\n\
         set LARP_RC=%ERRORLEVEL%\r\n\
         echo [larp exited with code %LARP_RC%] >> \"%SIXSTAR_LOG%\"\r\n\
         exit /b %LARP_RC%\r\n"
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
            controllers: true,
            wayland: fixture.path("run/wayland-0"),
            game: fixture.path("data/game"),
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
        Isolation::Sandbox(fence) => Some(fence.controllers),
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
    });
    assert!(
        matches!(refused, Err(PlanError::NoWaylandSession)),
        "{refused:?}"
    );
}

#[test]
fn proton_page_settings_reach_the_game_and_unknown_ones_are_refused() {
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
        match fixture.plan(&settings, None, &[]) {
            Err(PlanError::Setting(found)) => assert_eq!(found, fault, "{name}"),
            other => panic!("{name}: {other:?}"),
        }
    }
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
