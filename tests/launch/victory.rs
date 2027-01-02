//! A start of VIctory: what it gives the engine, and the folders it makes ready, with shell scripts
//! in place of umu and of the engine's first program.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use aws_lc_rs::digest;
use sixstar::engine::builds::Installed;
use sixstar::engine::hardware::{Card, DriverId, Maker};
use sixstar::engine::launch::{self, Inputs, LeftOut, Start};
use sixstar::engine::list::{Engine, Rules};
use sixstar::engine::state::Settings;

use crate::fixture::{Fixture, environment, tree, win};
use crate::plan::card;

/// Runs the first program the batch file names, as umu and `cmd` do.
const UMU: &str = r#"exec sh "$(printf '%s' "$SIXSTAR_LARP" | sed 's/^Z://; s/\\/\//g')""#;

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
    fs::write(path, content).expect("write the file");
}

/// An installed version of the engine, whose first program is the shell script `program`.
fn installed(fixture: &Fixture, version: u8, program: &str) -> Installed {
    let root = fixture.path(&format!("data/tools/maker-1/v{version}/files"));
    let sum = digest::digest(&digest::SHA256, program.as_bytes());
    let sum: String = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    for (name, content) in [
        ("engine.exe", program),
        ("build-info.json", &format!("{{\"sha256\": \"{sum}\"}}")),
        ("fsr/loader.dll", "fsr"),
        ("mods/menu.asi", "the maker's menu"),
    ] {
        write(&root.join(name), content);
    }
    Installed {
        source: [1; 32].into(),
        sha256: [version; 32].into(),
        id: "victory".to_owned(),
        version: format!("v{version}"),
        published: 1,
        fraction: String::new(),
        root,
        executable: PathBuf::from("engine.exe"),
        damaged: false,
        rules: Rules::default(),
        direct3d: None,
        engine: Engine::Victory,
    }
}

/// The settings of a person whose game has the title `0000A1B2`.
fn settings(fixture: &Fixture) -> Settings {
    write(
        &fixture.path("disk/Game Folder/MicrosoftGame.Config"),
        "<Game><TitleId>A1B2</TitleId></Game>",
    );
    let mut settings = Settings::default();
    settings.sound = false;
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings
}

fn plan(fixture: &Fixture, build: &Installed, settings: &Settings, card: Option<&Card>) -> Start {
    let mut ready = fixture.ready();
    ready.larp_exe = fixture.path("data/game/victory/victory/program/engine.exe");
    ready.caches = fixture.path("data/game/victory/victory/cache");
    launch::plan(&Inputs {
        settings,
        card,
        preset: &[],
        ready: &ready,
        game: &fixture.joined(),
        data_folder: &fixture.data(),
        log: &fixture.log(),
        wayland: Some(&fixture.wayland()),
        processors: 8,
        build: Some(build),
    })
    .expect("a start")
}

fn run(fixture: &Fixture, start: &Start) -> String {
    drop(fs::remove_file(fixture.log()));
    let mut desktop = fixture.desktop();
    for name in ["BOGDY_STALE", "VICTORY_STALE", "LARP_STALE"] {
        desktop.environment.insert(name.into(), "1".into());
    }
    drop(
        launch::start(start, &desktop, |_| {})
            .expect("the engine starts")
            .wait(),
    );
    fixture.log_text()
}

/// The engine gets its own folders and switches and none of larp's, in the sandbox and without it:
/// a larp variable could turn its saves or its picture into something nobody asked for.
#[test]
fn the_engine_gets_exactly_its_own_variables_and_arguments() {
    for (hdr, sandbox_off, maker, driver) in [
        (true, false, Maker::Amd, DriverId::Radv),
        (false, true, Maker::Nvidia, DriverId::Nvidia),
    ] {
        let fixture = Fixture::new();
        fixture.umu("env | sort");
        let build = installed(&fixture, 1, "");
        if maker == Maker::Nvidia {
            write(&build.root.join("dlss/nvngx_dlss.dll"), "dlss");
        }
        let mut settings = settings(&fixture);
        settings.hdr = hdr;
        settings.sandbox_off = sandbox_off;
        settings.lists_off = true;
        for (name, value) in [
            ("--console", "series-s"),
            ("gamma", "15"),
            ("LARP_FRAME_RATE", "40"),
            ("LARP_NEW", "1"),
            ("LARP_DATA_DIR", "C:\\elsewhere"),
            ("BOGDY_HOME", "C:\\elsewhere"),
            ("BOGDY_SCENE", "3"),
            ("PROTON_LOG", "1"),
        ] {
            settings.extra_variables.insert(name.into(), value.into());
        }
        let start = plan(&fixture, &build, &settings, Some(&card(maker, driver)));

        let path = |path: &str| fixture.path(path).display().to_string();
        let windows = |path: &str| win(&fixture.path(path));
        let edition = |name: &str| windows(&format!("data/game/victory/victory/{name}"));
        let mut engines = BTreeMap::from([
            ("BOGDY_HOME", edition("home")),
            ("BOGDY_CACHE_DIR", edition("cache")),
            ("BOGDY_DATA_DIR", edition("data")),
            ("BOGDY_GAME_DIR", windows("data/game/joined")),
            ("BOGDY_FSR_PATH", edition("program/fsr")),
            ("BOGDY_XESS_PATH", edition("program/xess")),
            ("BOGDY_NO_MODS", "1".to_owned()),
            ("BOGDY_UPDATE_CHECK", "0".to_owned()),
            ("BOGDY_SCENE", "3".to_owned()),
        ]);
        let mut all = BTreeMap::from([
            ("GAMEID", "umu-default".to_owned()),
            ("PROTONPATH", path("data/tools/proton/P")),
            ("WINEPREFIX", path("data/game/prefix")),
            ("UMU_FOLDERS_PATH", path("data/game/umu")),
            ("UMU_RUNTIME_UPDATE", "0".to_owned()),
            (
                "DXVK_FILTER_DEVICE_UUID",
                "0102030405060708090a0b0c0d0e0f10".to_owned(),
            ),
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
            ("PROTON_LOG", "1".to_owned()),
            ("SIXSTAR_LARP", edition("program/engine.exe")),
            ("SIXSTAR_GAME", windows("data/game/joined/game.exe")),
            ("SIXSTAR_LOG", windows("data/logs/sixstar-run-000001.log")),
        ]);
        if maker == Maker::Nvidia {
            engines.insert("BOGDY_DLSS_PATH", edition("program/dlss"));
            all.extend([
                ("PROTON_FORCE_NVAPI", "1".to_owned()),
                ("__GL_SHADER_DISK_CACHE", "1".to_owned()),
                ("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "0".to_owned()),
                ("__GL_SHADER_DISK_CACHE_SIZE", "4026531840".to_owned()),
                (
                    "__GL_SHADER_DISK_CACHE_PATH",
                    path("data/game/victory/victory/cache/gl-shader-cache"),
                ),
            ]);
        } else {
            all.insert("AMD_VULKAN_ICD", "RADV".to_owned());
        }
        if hdr {
            engines.insert("BOGDY_HDR", "1".to_owned());
            all.extend([
                ("PROTON_ENABLE_HDR", "1".to_owned()),
                ("DXVK_HDR", "1".to_owned()),
            ]);
        }
        let engines: BTreeMap<String, String> = engines
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        let mut expected: BTreeMap<String, String> = all
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        expected.extend(engines.clone());
        let given: BTreeMap<String, String> = start
            .variables
            .iter()
            .map(|(name, value)| {
                let text = |text: &std::ffi::OsString| text.to_str().expect("Unicode").to_owned();
                (text(name), text(value))
            })
            .collect();
        assert_eq!(given, expected);
        assert!(
            start
                .batch_text
                .contains("\r\n\"%SIXSTAR_LARP%\" run \"%SIXSTAR_GAME%\" --execute >> "),
            "{}",
            start.batch_text
        );
        assert_eq!(start.graphics, launch::graphics::Planned::default());
        let left_out: Vec<&str> = start
            .left_out
            .iter()
            .map(|LeftOut { name, .. }| name.as_str())
            .collect();
        let larps = [
            "--console",
            "LARP_DATA_DIR",
            "LARP_FRAME_RATE",
            "LARP_NEW",
            "gamma",
        ];
        assert_eq!(left_out, larps);

        let log = run(&fixture, &start);
        for name in larps {
            assert!(
                log.contains(&format!("sixstar: left out: {name}: ")),
                "{log}"
            );
        }
        let mut reached = environment(&log);
        reached.retain(|name, _| {
            ["BOGDY_", "VICTORY_", "LARP_"]
                .iter()
                .any(|family| name.starts_with(family))
        });
        assert_eq!(reached, engines, "sandbox_off={sandbox_off}");
    }
}

/// Writes as the engine does: the made program beside itself, a save and a setting.
const FIRST: &str = r#"here=$(dirname "$0")
mkdir -p "$here/native"
echo made >> "$here/native/made"
data=$(printf '%s' "$BOGDY_DATA_DIR" | sed 's/^Z://; s/\\/\//g')/0000A1B2
mkdir -p "$data/saves"
echo a save > "$data/saves/slot"
echo 'vsync = on' >> "$data/settings.ini"
echo first"#;
const PROGRAM: &str = "data/game/victory/victory/program";

/// A fixture whose umu runs [`FIRST`] as the installed engine, and that engine's start.
fn first_version() -> (Fixture, Installed, Settings, Start) {
    let fixture = Fixture::new();
    fixture.umu(UMU);
    let mut settings = settings(&fixture);
    settings.sandbox_off = true;
    let build = installed(&fixture, 1, FIRST);
    let start = plan(&fixture, &build, &settings, None);
    (fixture, build, settings, start)
}

/// The engine writes into its own program folder and never into the installed release, and a
/// first program that something changed there does not run again.
#[test]
fn a_changed_program_is_replaced_before_it_runs_and_a_whole_one_stays() {
    let (fixture, build, _, start) = first_version();
    let release = tree(&build.root);
    let program = fixture.path(PROGRAM);
    let made = || fs::read_to_string(program.join("native/made")).expect("the made program");

    for made_by_now in ["made\n", "made\nmade\n"] {
        assert_eq!(run(&fixture, &start), "first\n");
        assert_eq!(made(), made_by_now);
    }
    assert!(!program.join("mods").exists());

    write(
        &program.join("engine.exe"),
        &FIRST.replace("echo first", "echo fIrst"),
    );
    assert_eq!(run(&fixture, &start), "first\n");
    assert_eq!(made(), "made\n");
    assert_eq!(tree(&build.root), release);
}

/// A program folder that a kill left half copied is copied anew.
#[test]
fn a_half_copied_program_folder_is_copied_anew() {
    let (fixture, _, _, start) = first_version();
    let program = fixture.path(PROGRAM);
    assert_eq!(run(&fixture, &start), "first\n");
    fs::remove_file(program.join(".sixstar-copy")).expect("no mark yet");
    fs::remove_dir_all(program.join("fsr")).expect("not copied yet");
    assert_eq!(run(&fixture, &start), "first\n");
    assert!(program.join("fsr/loader.dll").is_file());
}

/// A link in the program folder's place is replaced, and what it leads to stays as it was.
#[test]
fn a_link_in_the_program_folders_place_is_not_written_through() {
    let (fixture, _, _, start) = first_version();
    let program = fixture.path(PROGRAM);
    assert_eq!(run(&fixture, &start), "first\n");
    let elsewhere = fixture.path("disk/elsewhere");
    fs::rename(&program, &elsewhere).expect("move the folder");
    let moved = tree(&elsewhere);
    symlink(&elsewhere, &program).expect("plant a link");
    assert_eq!(run(&fixture, &start), "first\n");
    assert_eq!(tree(&elsewhere), moved);
}

/// A new version starts from its own files, and the saves and settings of the one before, which
/// nothing else holds, keep every byte.
#[test]
fn an_update_runs_the_new_program_and_keeps_the_saves_and_settings() {
    let (fixture, _, settings, start) = first_version();
    assert_eq!(run(&fixture, &start), "first\n");
    let title = fixture.path("data/game/victory/victory/data/0000A1B2");
    let kept = || {
        ["settings.ini", "saves/slot"]
            .map(|name| fs::read_to_string(title.join(name)).expect("the title's file"))
    };
    let before = kept();
    assert!(before[0].ends_with("vsync = on\n"), "{}", before[0]);

    let second = installed(&fixture, 2, "echo second");
    let start = plan(&fixture, &second, &settings, None);
    assert_eq!(run(&fixture, &start), "second\n");
    assert!(!fixture.path(PROGRAM).join("native").exists());
    assert_eq!(kept(), before);
}
