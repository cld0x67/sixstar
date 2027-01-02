//! The engine interface the window asks about the save set the next start uses: its open changes,
//! Keep and Restore.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::builds;
use sixstar::engine::launch::{self, graphics::Target};
use sixstar::engine::list::{self, Destination, Overrides, Rules, Setting, export};
use sixstar::engine::preset;
use sixstar::engine::state::Settings;
use sixstar::engine::watch::Verdict;

use crate::fixture::Fixture;

fn quiet_settings() -> Settings {
    let mut settings = Settings::default();
    settings.sound = false;
    settings.sandbox_off = true;
    settings
}

fn plan_with_build(
    fixture: &Fixture,
    saves_root: &Path,
    settings: &Settings,
    preset: &[Setting],
    build: Option<&builds::Installed>,
) -> launch::Start {
    let mut ready = fixture.ready();
    ready.saves = saves_root.to_owned();
    let joined = fixture.joined();
    let log = fixture.log();
    launch::plan(&launch::Inputs {
        settings,
        card: None,
        preset,
        ready: &ready,
        game: &joined,
        data_folder: &fixture.data(),
        log: &log,
        wayland: None,
        processors: crate::fixture::PROCESSORS,
        build,
    })
    .expect("a start")
}

fn plan_for(
    fixture: &Fixture,
    saves_root: &Path,
    settings: &Settings,
    preset: &[Setting],
) -> launch::Start {
    plan_with_build(fixture, saves_root, settings, preset, None)
}

/// The rules a build's list entry names: `unread` rows and `swaps` in the table's spelling.
fn rules(unread: &[&str], swaps: &serde_json::Value) -> Rules {
    let unread = serde_json::json!(unread);
    Rules::read(Some(&unread), Some(swaps)).0
}

/// The installed build `vodka-continued` with `rules` and no installation of its own on disk.
fn build_with(rules: Rules) -> builds::Installed {
    builds::Installed {
        source: [0; 32].into(),
        sha256: [0; 32].into(),
        id: "vodka-continued".to_owned(),
        version: "1.1.5".to_owned(),
        published: 1,
        fraction: String::new(),
        root: PathBuf::new(),
        executable: PathBuf::from("larp.exe"),
        damaged: false,
        rules,
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    }
}

fn plan_from(fixture: &Fixture, saves_root: &Path, preset: &[Setting]) -> launch::Start {
    plan_for(fixture, saves_root, &quiet_settings(), preset)
}

fn run_to_end(mut game: launch::Game) -> launch::Outcome {
    let started = Instant::now();
    while !game.has_ended() {
        assert!(started.elapsed() < Duration::from_secs(60), "no end");
        game.status();
        thread::sleep(Duration::from_millis(20));
    }
    game.wait()
}

/// G-private: a build with saves of its own has files and changes of its own; Keep and Restore on
/// one set leave the other alone.
#[test]
fn g_private_a_build_with_saves_of_its_own_has_files_and_changes_of_its_own() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let data = fixture.data();
    let shared = fixture.path("data/game/data");
    let private = fixture.path("data/save-store/00000000/sets/larp");
    let shared_preset = [Setting::new("gamma", "10").expect("on the table")];
    let private_preset = [Setting::new("gamma", "15").expect("on the table")];
    for (root, preset) in [(&shared, &shared_preset), (&private, &private_preset)] {
        let start = plan_from(&fixture, root, preset);
        let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
    }
    let shared_file = shared.join("00000000/settings.ini");
    let private_file = private.join("00000000/settings.ini");
    assert!(
        fs::read_to_string(&shared_file)
            .expect("read the shared file")
            .contains("gamma = 10\n")
    );
    assert!(
        fs::read_to_string(&private_file)
            .expect("read the private file")
            .contains("gamma = 15\n")
    );

    // The game changes each set's file; each set reports only its own change.
    for (file, value) in [(&shared_file, "20"), (&private_file, "25")] {
        let mut text = fs::read_to_string(file).expect("read the file");
        text.push_str("gamma = ");
        text.push_str(value);
        text.push('\n');
        fs::write(file, &text).expect("write the game's change");
    }
    let settings = quiet_settings();
    let shared_target = Target::new(&data, &shared, 0, &settings, &shared_preset);
    let private_target = Target::new(&data, &private, 0, &settings, &private_preset);
    let listed = |target: &Target<'_>| -> Vec<(&'static str, String)> {
        target
            .open_changes()
            .expect("the open changes")
            .into_iter()
            .map(|change| (change.name, change.file))
            .collect()
    };
    assert_eq!(listed(&shared_target), [("gamma", "20".to_owned())]);
    assert_eq!(listed(&private_target), [("gamma", "25".to_owned())]);

    let changes = shared_target.keep().expect("keep the shared set");
    assert_eq!(
        changes,
        BTreeMap::from([("gamma".to_owned(), "20".to_owned())])
    );
    assert_eq!(listed(&private_target), [("gamma", "25".to_owned())]);
    assert!(
        fs::read_to_string(&private_file)
            .expect("read the private file")
            .trim_end()
            .ends_with("gamma = 25")
    );

    let shared_kept = fs::read_to_string(&shared_file).expect("read the shared file");
    private_target.restore().expect("restore the private set");
    assert_eq!(
        fs::read_to_string(&shared_file).expect("read the shared file"),
        shared_kept
    );
    assert_eq!(listed(&private_target), Vec::new());
    let restored = fs::read_to_string(&private_file).expect("read the private file");
    assert!(restored.trim_end().ends_with("gamma = 15"), "{restored}");
}

/// Keep and Restore need the game lock and say so while a game runs.
#[test]
fn keep_and_restore_say_when_a_game_runs() {
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let preset = [Setting::new("gamma", "10").expect("on the table")];
    let data_folder = fixture.data();
    let saves_root = fixture.path("data/game/data");
    let start = plan_from(&fixture, &saves_root, &preset);
    let game = launch::start(&start, &fixture.desktop(), |_| {}).expect("the start");
    let settings = quiet_settings();
    let target = Target::new(&data_folder, &saves_root, 0, &settings, &preset);
    assert!(matches!(target.keep(), Err(launch::graphics::Error::Busy)));
    assert!(matches!(
        target.restore(),
        Err(launch::graphics::Error::Busy)
    ));
    game.stop().expect("stop the game");
    drop(game.wait());
}

/// U18-a: larp's own spellings read as the table's values, and a file that holds them is no
/// change.
#[test]
fn larp_file_spellings_mean_the_tables_values_and_are_no_change() {
    let fixture = Fixture::new();
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(
        title.join("settings.ini"),
        "resolution = 4k\nframe_rate = 60.0\n",
    )
    .expect("write settings.ini");
    fs::write(
        title.join("controls.ini"),
        "enabled = 1\nsensitivity = 1.50\n",
    )
    .expect("write controls.ini");
    fs::write(title.join("menu_style.ini"), "style = new\n").expect("write menu_style.ini");
    let preset = [
        Setting::new("LARP_RESOLUTION", "3840x2160").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "60").expect("on the table"),
        Setting::new("enabled", "on").expect("on the table"),
        Setting::new("sensitivity", "1.5").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
    ];
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let target = Target::new(&data, &saves, 0, &settings, &preset).with_own(&own);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
    assert_eq!(target.keep().expect("keep"), BTreeMap::new());
    assert_eq!(
        fs::read_to_string(title.join("settings.ini")).expect("read settings.ini"),
        "resolution = 4k\nframe_rate = 60.0\n"
    );
    assert_eq!(
        fs::read_to_string(title.join("controls.ini")).expect("read controls.ini"),
        "enabled = 1\nsensitivity = 1.50\n"
    );
}

/// A person's settings file from before SixStar asks about each value that differs, leaves every
/// asked line as it was, and the next start after Keep asks nothing; a value larp's reader does
/// not take is a change with its raw text, stays in the file and is recorded.
#[test]
fn a_pre_sixstar_file_asks_its_different_values_and_is_silent_after_keep() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(
        title.join("settings.ini"),
        "[picture]\nresolution = 4k\nframe_rate = 60.0\ngamma = 7\n",
    )
    .expect("write settings.ini");
    fs::write(
        title.join("controls.ini"),
        "profile = classic\nenabled = 1\nsensitivity = 1.50\nkeyboard_driving = 1\n",
    )
    .expect("write controls.ini");
    fs::write(title.join("menu_style.ini"), "style = classic\n").expect("write menu_style.ini");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
    let open = target.open_changes().expect("the open changes");
    let listed: Vec<(&str, &str)> = open
        .iter()
        .map(|change| (change.name, change.file.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("LARP_RESOLUTION", "3840x2160"),
            ("gamma", "7"),
            ("sensitivity", "1.5"),
        ]
    );
    let start = plan_from(&fixture, &saves, &[]);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_text = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert!(
        settings_text.contains("resolution = 4k\n")
            && settings_text.contains("gamma = 7\n")
            && settings_text.contains("frame_rate = 60\n"),
        "{settings_text}"
    );
    assert_eq!(
        fs::read_to_string(title.join("controls.ini")).expect("controls.ini"),
        "profile = classic\nenabled = 1\nsensitivity = 1.50\nkeyboard_driving = 1\n"
    );
    assert_eq!(
        fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini"),
        "style = classic\n"
    );
    let changes = target.keep().expect("keep");
    assert_eq!(
        changes,
        BTreeMap::from([
            ("LARP_RESOLUTION".to_owned(), "3840x2160".to_owned()),
            ("gamma".to_owned(), "7".to_owned()),
            ("sensitivity".to_owned(), "1.5".to_owned()),
        ])
    );
    let mut kept = settings.clone();
    kept.profile_switches.extend(changes);
    let preset: Vec<Setting> = sixstar::engine::preset::Launch::new(
        Overrides::strict(),
        None,
        &sixstar::engine::preset::Computer::default(),
        &kept.profile_switches,
    )
    .settings
    .into_iter()
    .map(|applied| applied.setting)
    .collect();
    let next = Target::new(&data, &saves, 0, &kept, &preset).with_own(&own);
    assert_eq!(
        next.open_changes().expect("the next open changes"),
        Vec::new()
    );

    // A value larp's reader does not take stays its raw text and is kept by record alone.
    let other = Fixture::new();
    let title = other.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(title.join("settings.ini"), "gamma = ditto\n").expect("write settings.ini");
    let data = other.data();
    let saves = other.path("data/game/data");
    let ready = other.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
    let open = target.open_changes().expect("the open changes");
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].name, open[0].file.as_str()), ("gamma", "ditto"));
    assert_eq!(target.keep().expect("keep"), BTreeMap::new());
    let start = plan_from(&other, &saves, &[]);
    let outcome = run_to_end(launch::start(&start, &other.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_text = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert!(settings_text.contains("gamma = ditto\n"), "{settings_text}");
    let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
    assert_eq!(
        target.open_changes().expect("the next open changes"),
        Vec::new()
    );
}

/// U18-a: `keyboard_driving` written by larp itself asks nothing for its profile, `profile` is
/// never written, compared or asked about, and a missing line in `menu_style.ini` or
/// `controls.ini` means the option's default choice.
#[test]
fn keyboard_driving_profile_and_a_missing_line_follow_larps_files() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let preset = [
        Setting::new("profile", "classic").expect("on the table"),
        Setting::new("style", "classic").expect("on the table"),
    ];
    for controls in [
        "keyboard_driving = 1\n",
        "profile = classic\nkeyboard_driving = 1\n",
        "profile = modern\nkeyboard_driving = 0\n",
        "profile = classic\n",
    ] {
        fs::write(title.join("controls.ini"), controls).expect("write controls.ini");
        let target = Target::new(&data, &saves, 0, &settings, &preset).with_own(&own);
        assert_eq!(
            target.open_changes().expect("the open changes"),
            Vec::new(),
            "{controls:?}"
        );
    }
    fs::write(
        title.join("controls.ini"),
        "profile = modern\nkeyboard_driving = 0\n",
    )
    .expect("write controls.ini");
    let start = plan_from(&fixture, &saves, &preset);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read_to_string(title.join("controls.ini")).expect("controls.ini"),
        "profile = modern\nkeyboard_driving = 0\n"
    );
    fs::write(
        title.join("controls.ini"),
        "profile = modern\nkeyboard_driving = 1\n",
    )
    .expect("write the changed keyboard driving");
    let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
    let open = target.open_changes().expect("the open changes");
    let listed: Vec<(&str, &str)> = open
        .iter()
        .map(|change| (change.name, change.file.as_str()))
        .collect();
    assert_eq!(listed, [("keyboard_driving", "on")]);
}

/// R2 G2: a profile change or key rebind in larp's F10 menu leaves `keyboard_driving` as larp
/// wrote it; SixStar records it and never removes or flips the line.
#[test]
fn a_profile_switch_in_larp_keeps_its_keyboard_driving_line() {
    for (first, second, line) in [
        (
            "profile = classic\nkeyboard_driving = 1\n",
            "profile = modern\nkeyboard_driving = 1\njump = E\n",
            "keyboard_driving = 1",
        ),
        (
            "profile = modern\nkeyboard_driving = 0\n",
            "profile = classic\nkeyboard_driving = 0\njump = E\n",
            "keyboard_driving = 0",
        ),
    ] {
        let fixture = Fixture::new();
        fixture.umu("exit 0");
        let title = fixture.path("data/game/data/00000000");
        fs::create_dir_all(&title).expect("make the title's folder");
        fs::write(title.join("controls.ini"), first).expect("write controls.ini");
        let data = fixture.data();
        let saves = fixture.path("data/game/data");
        let settings = quiet_settings();
        let ready = fixture.ready();
        let own = launch::graphics::own_defaults(None, &ready.larp_exe);
        Target::new(&data, &saves, 0, &settings, &[])
            .with_own(&own)
            .record_files(&BTreeSet::new())
            .expect("record the files");
        fs::write(title.join("controls.ini"), second).expect("write the profile change");
        let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
        assert_eq!(
            target.open_changes().expect("the open changes"),
            Vec::new(),
            "{second:?}"
        );
        let start = plan_from(&fixture, &saves, &[]);
        let outcome =
            run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
        let text = fs::read_to_string(title.join("controls.ini")).expect("controls.ini");
        assert!(text.contains(line), "{second:?} -> {text:?}");
    }
}

/// graphics.md: a single change removed on the page writes the preset's value, or larp's default
/// where nobody sets one, over the line the change left and records it: SixStar's `keyboard_driving`
/// line goes back to larp's default (no line, profile classic), and a value larp's menu wrote that
/// the table cannot take gives way to the preset's upscaler once the change over it is removed.
#[test]
fn a_removed_change_writes_the_presets_value_or_larps_default_and_records_it() {
    for via_keep in [false, true] {
        let fixture = Fixture::new();
        fixture.umu("exit 0");
        let data = fixture.data();
        let saves = fixture.path("data/game/data");
        let title = saves.join("00000000");
        let controls = title.join("controls.ini");
        let ready = fixture.ready();
        let own = launch::graphics::own_defaults(None, &ready.larp_exe);
        let mut settings = quiet_settings();
        if via_keep {
            // The game's menu turned keyboard driving off; Keep makes it the person's change.
            let start = plan_for(&fixture, &saves, &settings, &[]);
            let outcome =
                run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
            assert_eq!(outcome.ending.verdict, Verdict::Ended);
            fs::create_dir_all(&title).expect("make the title's folder");
            fs::write(&controls, "keyboard_driving = 0\n").expect("write the game's change");
            let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
            let open = target.open_changes().expect("the open changes");
            assert_eq!(
                open.iter()
                    .map(|change| (change.name, change.file.as_str()))
                    .collect::<Vec<_>>(),
                [("keyboard_driving", "off")],
                "the menu's change is open"
            );
            let changes = target.keep().expect("keep the game's change");
            assert_eq!(
                changes.get("keyboard_driving").map(String::as_str),
                Some("off")
            );
            let answered: BTreeSet<String> = changes.keys().cloned().collect();
            settings.profile_switches.extend(changes);
            let preset = [Setting::new("keyboard_driving", "off").expect("on the table")];
            Target::new(&data, &saves, 0, &settings, &preset)
                .with_own(&own)
                .record_files(&answered)
                .expect("record the kept files");
        } else {
            settings
                .profile_switches
                .insert("keyboard_driving".to_owned(), "off".to_owned());
            let preset = [Setting::new("keyboard_driving", "off").expect("on the table")];
            let start = plan_for(&fixture, &saves, &settings, &preset);
            let outcome =
                run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
            assert_eq!(outcome.ending.verdict, Verdict::Ended);
            assert_eq!(
                last_value(&controls, "keyboard_driving").as_deref(),
                Some("keyboard_driving = 0"),
                "SixStar wrote the person's change"
            );
        }
        // Undo: the person's change goes; the next start puts back larp's default and records it.
        settings.profile_switches.clear();
        let target = Target::new(&data, &saves, 0, &settings, &[]).with_own(&own);
        assert_eq!(
            target.open_changes().expect("the open changes after undo"),
            Vec::new()
        );
        let start = plan_for(&fixture, &saves, &settings, &[]);
        let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
        let text = fs::read_to_string(&controls).unwrap_or_default();
        assert!(
            !text
                .lines()
                .any(|line| line.trim_start().starts_with("keyboard_driving")),
            "{via_keep}: larp's line stayed: {text}"
        );
        let record =
            fs::read_to_string(data.join("save-store/00000000/graphics.json")).expect("the record");
        assert!(
            record.contains("\"keyboard_driving\":\"on\""),
            "{via_keep}: the default was not recorded: {record}"
        );
    }

    // A value larp's menu wrote that the table cannot take is recorded by Keep while the person's
    // change over it stays; undoing the change writes the preset's upscaler and records it.
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    let settings_file = title.join("settings.ini");
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let mut settings = quiet_settings();
    settings
        .profile_switches
        .insert("LARP_UPSCALER".to_owned(), "off".to_owned());
    let off = [Setting::new("LARP_UPSCALER", "off").expect("on the table")];
    let start = plan_for(&fixture, &saves, &settings, &off);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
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
    // Undo over the kept value: the preset's upscaler goes in and is recorded.
    settings.profile_switches.clear();
    settings.decided("LARP_UPSCALER");
    let fsr = [Setting::new("LARP_UPSCALER", "fsr").expect("on the table")];
    let target = Target::new(&data, &saves, 0, &settings, &fsr).with_own(&own);
    assert_eq!(
        target.open_changes().expect("the open changes after undo"),
        Vec::new()
    );
    let start = plan_for(&fixture, &saves, &settings, &fsr);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        last_value(&settings_file, "upscaler").as_deref(),
        Some("upscaler = fsr")
    );
    let record =
        fs::read_to_string(data.join("save-store/00000000/graphics.json")).expect("the record");
    assert!(
        record.contains("\"LARP_UPSCALER\":\"fsr\""),
        "the preset's value was not recorded: {record}"
    );
}

/// An older launcher that records a value the person kept there leaves this launcher's `decisions`
/// as they were. The entry is about the value before that one, so the kept value stays, though the
/// person had taken a change back.
#[test]
fn a_value_an_older_launcher_kept_is_judged_by_no_older_decision() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings_file = saves.join("00000000/settings.ini");
    let record_file = data.join("save-store/00000000/graphics.json");
    let mut settings = quiet_settings();
    settings
        .profile_switches
        .insert("LARP_UPSCALER".to_owned(), "off".to_owned());
    settings.decided("LARP_UPSCALER");
    start_with(&fixture, &saves, &settings);
    assert_eq!(
        last_value(&settings_file, "upscaler").as_deref(),
        Some("upscaler = off")
    );
    settings.profile_switches.clear();
    settings.decided("LARP_UPSCALER");

    // The older launcher: the menu's DittoSR, kept.
    let changed = fs::read_to_string(&settings_file)
        .expect("settings.ini")
        .replace("upscaler = off", "upscaler = dittosr");
    fs::write(&settings_file, changed).expect("write the menu's value");
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(&record_file).expect("the record")).expect("JSON");
    assert_eq!(
        record["decisions"]["game/data/00000000"]["LARP_UPSCALER"]["value"], "off",
        "no decision stands beside the recorded value: {record}"
    );
    record["folders"]["game/data/00000000"]["LARP_UPSCALER"] = "dittosr".into();
    fs::write(&record_file, record.to_string()).expect("write the older launcher's record");

    for start in ["first", "second"] {
        start_with(&fixture, &saves, &settings);
        assert_eq!(
            last_value(&settings_file, "upscaler").as_deref(),
            Some("upscaler = dittosr"),
            "the {start} start wrote over the value kept in the older launcher"
        );
    }
}

/// R1 F2, R3 F4: larp's numbers name choices whose text is no number; the file holds the option's
/// value and asks nothing.
#[test]
fn larp_numbers_name_choices_whose_text_is_no_number() {
    let fixture = Fixture::new();
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(
        title.join("settings.ini"),
        "vignette = 1\nlanguage = 3\nupscaler_mode = 0.58\nresolution = 251660400\n",
    )
    .expect("write settings.ini");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let preset = [
        Setting::new("vignette", "on").expect("on the table"),
        Setting::new("language", "pl").expect("on the table"),
        Setting::new("LARP_UPSCALER_SCALE", "balanced").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "3840x2160").expect("on the table"),
    ];
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
    assert_eq!(target.keep().expect("keep"), BTreeMap::new());
    let target = Target::new(&data, &saves, 0, &settings, &[]);
    fs::write(title.join("settings.ini"), "vignette = 1\n").expect("write the switch");
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
}

/// The v1.4.0 rows and choices go into larp's own files under larp's keys with larp's choice
/// text, and larp's own numbers for them read back as the same choices.
#[test]
fn a_changed_new_row_reaches_larps_file_and_reads_back_as_larp_reads_it() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let preset = [
        Setting::new("LARP_RESOLUTION", "2880x1800").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "15").expect("on the table"),
        Setting::new("heat_haze", "0").expect("on the table"),
        Setting::new("game_language", "de-DE").expect("on the table"),
        Setting::new("weather_rain_sky", "on").expect("on the table"),
        Setting::new("native_kbm", "1").expect("on the table"),
        Setting::new("first_person_on_foot", "off").expect("on the table"),
        Setting::new("first_person_vehicle", "off").expect("on the table"),
        Setting::new("controls", "direct").expect("on the table"),
        Setting::new("prompts", "nintendo").expect("on the table"),
        Setting::new("perf_overlay", "full").expect("on the table"),
        Setting::new("upscaler_stabilise", "strong").expect("on the table"),
        Setting::new("ray_reconstruction", "on").expect("on the table"),
        Setting::new("antilag2", "on").expect("on the table"),
        Setting::new("draw_scale", "80%").expect("on the table"),
        Setting::new("shadow_sharpness", "50%").expect("on the table"),
        Setting::new("lamp_contact_shadows", "auto").expect("on the table"),
    ];
    let start = plan_from(&fixture, &saves, &preset);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_file = title.join("settings.ini");
    let settings_text = fs::read_to_string(&settings_file).expect("settings.ini");
    for line in [
        "resolution = 2880x1800",
        "frame_rate = 15",
        "weather_rain_sky = on",
        "first_person_on_foot = off",
        "first_person_vehicle = off",
        "upscaler_stabilise = strong",
        "ray_reconstruction = on",
        "antilag2 = on",
        "draw_scale = 80%",
        "shadow_sharpness = 50%",
    ] {
        assert!(
            settings_text.lines().any(|own| own == line),
            "{line:?} is not in {settings_text}"
        );
    }
    let menu_text = fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini");
    for line in [
        "heat_haze = 0",
        "game_language = de-DE",
        "native_kbm = 1",
        "controls = direct",
        "prompts = nintendo",
        "perf_overlay = full",
        "lamp_contact_shadows = auto",
    ] {
        assert!(
            menu_text.lines().any(|own| own == line),
            "{line:?} is not in {menu_text}"
        );
    }
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());

    // larp's own numbers for its choices (its `Choice::value`): the file it reads them from is no
    // change and no different choice.
    let numbered = settings_text
        .replace("resolution = 2880x1800", "resolution = 188745480")
        .replace("upscaler_stabilise = strong", "upscaler_stabilise = 4")
        .replace("draw_scale = 80%", "draw_scale = 0.8")
        .replace("shadow_sharpness = 50%", "shadow_sharpness = 50");
    assert_ne!(
        numbered, settings_text,
        "a number of larp's was not written"
    );
    fs::write(&settings_file, numbered).expect("write larp's numbers");
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
}

/// The v1.4.2 rows and choices go into larp's own files under larp's keys with larp's choice
/// text, and larp's own numbers for them read back as the same choices.
#[test]
fn a_changed_v142_row_reaches_larps_file_and_reads_back_as_larp_reads_it() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let preset = [
        Setting::new("background_fps", "30").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "35").expect("on the table"),
        Setting::new("color_filter", "off").expect("on the table"),
        Setting::new("LARP_SHARPENING", "0.05").expect("on the table"),
        Setting::new("shadow_sharpness", "5%").expect("on the table"),
        Setting::new("draw_scale", "25%").expect("on the table"),
        Setting::new("LARP_HDR_MAX_NITS", "500").expect("on the table"),
        Setting::new("texture_upgrades_a_frame", "3").expect("on the table"),
        Setting::new("texture_level_bias", "-1.9").expect("on the table"),
        Setting::new("depth_of_field", "0").expect("on the table"),
        Setting::new("lamp_shadow_reach", "2.5").expect("on the table"),
        Setting::new("tearing", "0").expect("on the table"),
        Setting::new("panel_opacity", "5").expect("on the table"),
        Setting::new("haptics_gain", "1").expect("on the table"),
        Setting::new("fg_backend", "auto").expect("on the table"),
        Setting::new("mfg_unlocker", "auto").expect("on the table"),
        Setting::new("LARP_UPSCALER", "xess").expect("on the table"),
        Setting::new("LARP_FRAME_GENERATOR", "xess").expect("on the table"),
    ];
    let start = plan_from(&fixture, &saves, &preset);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_file = title.join("settings.ini");
    let settings_text = fs::read_to_string(&settings_file).expect("settings.ini");
    for line in [
        "background_fps = 30",
        "color_filter = off",
        "shadow_sharpness = 5%",
        "draw_scale = 25%",
        "texture_upgrades_a_frame = 3",
        "texture_level_bias = -1.9",
    ] {
        assert!(
            settings_text.lines().any(|own| own == line),
            "{line:?} is not in {settings_text}"
        );
    }
    let menu_text = fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini");
    for line in [
        "depth_of_field = 0",
        "lamp_shadow_reach = 2.5",
        "tearing = 0",
        "panel_opacity = 5",
        "haptics_gain = 1",
    ] {
        assert!(
            menu_text.lines().any(|own| own == line),
            "{line:?} is not in {menu_text}"
        );
    }
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
    let numbered = settings_text
        .replace("color_filter = off", "color_filter = 0")
        .replace("shadow_sharpness = 5%", "shadow_sharpness = 5")
        .replace("draw_scale = 25%", "draw_scale = 0.25");
    assert_ne!(
        numbered, settings_text,
        "a number of larp's was not written"
    );
    fs::write(&settings_file, numbered).expect("write larp's numbers");
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
}

/// R1 F6: each key of `controls.ini` reads its truth words as larp's source reads them, so a kept
/// value does not flip larp's effective value.
#[test]
fn larp_controls_truth_words_are_read_as_larp_reads_them() {
    let fixture = Fixture::new();
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(
        title.join("controls.ini"),
        "profile = classic\ninvert_y = yes\nwheel_invert = yes\nenabled = no\nkeyboard_driving = \
         yes\nvehicle_auto_center = 2\nsensitivity = nan\n",
    )
    .expect("write controls.ini");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let preset = [
        Setting::new("invert_y", "0").expect("on the table"),
        Setting::new("wheel_invert", "0").expect("on the table"),
        Setting::new("enabled", "on").expect("on the table"),
        Setting::new("keyboard_driving", "off").expect("on the table"),
        Setting::new("vehicle_auto_center", "on").expect("on the table"),
        Setting::new("sensitivity", "1").expect("on the table"),
    ];
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
}

/// R1 F5: larp's renamed old keys are the option larp reads: asked about, kept, and edited in
/// place rather than overwritten by a second line.
#[test]
fn a_renamed_old_key_is_the_option_larp_reads() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    let original = "[untested]\ntex_lod_scale_buildings = 0.75\n";
    fs::write(title.join("settings.ini"), original).expect("write settings.ini");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let preset = [Setting::new("texture_distance_buildings", "1").expect("on the table")];
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    let open = target.open_changes().expect("the open changes");
    let listed: Vec<(&str, &str)> = open
        .iter()
        .map(|change| (change.name, change.file.as_str()))
        .collect();
    assert_eq!(listed, [("texture_distance_buildings", "0.75")]);
    let start = plan_from(&fixture, &saves, &preset);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    // The start writes the rest: SixStar's own frame-rate cap, in a section of its own.
    assert_eq!(
        fs::read_to_string(title.join("settings.ini")).expect("settings.ini"),
        format!("{original}[picture]\nframe_rate = 60\n"),
        "a start leaves the person's old-key line alone while the change is open"
    );
    let changes = target.keep().expect("keep");
    assert_eq!(
        changes,
        BTreeMap::from([("texture_distance_buildings".to_owned(), "0.75".to_owned())])
    );
    target
        .record_files(&BTreeSet::new())
        .expect("record the kept files");
    let later = [Setting::new("texture_distance_buildings", "2").expect("on the table")];
    let start = plan_from(&fixture, &saves, &later);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read_to_string(title.join("settings.ini")).expect("settings.ini"),
        "[untested]\ntex_lod_scale_buildings = 2\n[picture]\nframe_rate = 60\n"
    );
}

/// R1 F3: larp matches keys in `settings.ini` and `menu_style.ini` exactly: a key in another case
/// is no option of larp's, stays untouched, and the option's own line is added.
#[test]
fn a_key_in_the_wrong_case_is_no_option_of_larps() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(title.join("settings.ini"), "GAMMA = 7\n").expect("write settings.ini");
    fs::write(title.join("menu_style.ini"), "STYLE = new\n").expect("write menu_style.ini");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let preset = [
        Setting::new("gamma", "15").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
    ];
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
    let start = plan_from(&fixture, &saves, &preset);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let text = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert!(
        text.lines().any(|line| line.trim() == "GAMMA = 7"),
        "{text:?}"
    );
    assert!(
        text.lines().any(|line| line.trim() == "gamma = 15"),
        "{text:?}"
    );
    let menu = fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini");
    assert!(
        menu.lines().any(|line| line.trim() == "STYLE = new"),
        "{menu:?}"
    );
    assert!(
        menu.lines().any(|line| line.trim() == "style = new"),
        "{menu:?}"
    );
}

/// R1 F4: a repeated key reads the last line larp's reader takes; a line larp skips (no value, or
/// no value of the option) does not hide the earlier one.
#[test]
fn a_repeated_key_reads_the_last_line_larp_takes() {
    let fixture = Fixture::new();
    let title = fixture.path("data/game/data/00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(
        title.join("settings.ini"),
        "gamma = 10\ngamma = banana\nframe_rate = 60\nframe_rate = \n",
    )
    .expect("write settings.ini");
    fs::write(title.join("menu_style.ini"), "style = new\nstyle =\n")
        .expect("write menu_style.ini");
    fs::write(title.join("controls.ini"), "enabled = 0\nenabled =\n").expect("write controls.ini");
    let settings = quiet_settings();
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let preset = [
        Setting::new("gamma", "10").expect("on the table"),
        Setting::new("style", "new").expect("on the table"),
        Setting::new("enabled", "off").expect("on the table"),
    ];
    let target = Target::new(&data, &saves, 0, &settings, &preset);
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
}

fn last_value(file: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    text.lines()
        .rfind(|line| line.trim_start().starts_with(key))
        .map(|line| line.trim().to_owned())
}

fn files_target<'a>(
    data: &'a Path,
    saves: &'a Path,
    settings: &'a Settings,
    preset: &'a [Setting],
    own: &'a [(&'static str, &'static str)],
) -> Target<'a> {
    Target::new(data, saves, 0, settings, preset).with_own(own)
}

/// F1: the crash panel's fix settles the one option's record so the next start writes SixStar's
/// value over a value changed in larp's menu: by file, and by variable for a value outside the
/// menu's choices. Another open change still asks afterwards.
#[test]
fn settle_writes_the_fix_over_an_open_change_and_leaves_another_open() {
    // By file: Balanced writes upscaler_mode = balanced; the menu changes it to native and gamma
    // to 14. The fix is LARP_UPSCALER_SCALE = quality.
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let balanced = [Setting::new("LARP_UPSCALER_SCALE", "balanced").expect("on the table")];
    let start = plan_from(&fixture, &saves, &balanced);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_file = title.join("settings.ini");
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("upscaler_mode = native\ngamma = 14\n");
    fs::write(&settings_file, &text).expect("write the menu's changes");

    let fix = [Setting::new("LARP_UPSCALER_SCALE", "quality").expect("on the table")];
    let fix_target = files_target(&data, &saves, &settings, &fix, &own);
    let changes = fix_target.open_changes().expect("the open changes");
    let open: Vec<(&str, &str)> = changes
        .iter()
        .map(|change| (change.name, change.file.as_str()))
        .collect();
    assert_eq!(open, [("gamma", "14"), ("LARP_UPSCALER_SCALE", "native")]);
    fix_target
        .settle("LARP_UPSCALER_SCALE")
        .expect("settle the fix's option");
    let changes = fix_target.open_changes().expect("the open changes");
    let open: Vec<(&str, &str)> = changes
        .iter()
        .map(|change| (change.name, change.file.as_str()))
        .collect();
    assert_eq!(
        open,
        [("gamma", "14")],
        "settling answered one option alone"
    );

    let start = plan_from(&fixture, &saves, &fix);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        last_value(&settings_file, "upscaler_mode").as_deref(),
        Some("upscaler_mode = quality"),
        "the fix was not written over the menu's value"
    );
    assert!(
        fs::read_to_string(&settings_file)
            .expect("settings.ini")
            .lines()
            .any(|line| line.trim() == "gamma = 14"),
        "the other change was overwritten"
    );
    let after = Target::new(&data, &saves, 0, &settings, &fix).with_own(&own);
    let open: Vec<&str> = after
        .open_changes()
        .expect("the open changes")
        .iter()
        .map(|change| change.name)
        .collect();
    assert_eq!(open, ["gamma"], "the other change still asks");

    // By variable: the fix's value 75 is outside larp's menu choices, so the option goes by
    // LARP_FRAME_RATE while the menu's line stays in the file.
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let slow = [Setting::new("LARP_FRAME_RATE", "30").expect("on the table")];
    let start = plan_from(&fixture, &saves, &slow);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let settings_file = title.join("settings.ini");
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("frame_rate = 60\n");
    fs::write(&settings_file, &text).expect("write the menu's change");
    let fix = [Setting::new("LARP_FRAME_RATE", "75").expect("on the table")];
    let target = Target::new(&data, &saves, 0, &settings, &fix).with_own(&own);
    let open = target.open_changes().expect("the open changes");
    assert_eq!(open.len(), 1, "{open:?}");
    target
        .settle("LARP_FRAME_RATE")
        .expect("settle the fix's option");
    assert_eq!(target.open_changes().expect("the open changes"), Vec::new());
    let start = plan_from(&fixture, &saves, &fix);
    let rate = start
        .variables
        .iter()
        .find(|(name, _)| name.as_os_str() == "LARP_FRAME_RATE")
        .map(|(_, value)| value.to_string_lossy().into_owned());
    assert_eq!(
        rate.as_deref(),
        Some("75"),
        "the fix did not go by variable"
    );
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        last_value(&settings_file, "frame_rate").as_deref(),
        Some("frame_rate = 60"),
        "the menu's line changed on a variable route"
    );
}

/// F2: a value changed in larp's menu stays a change when the next start's preset wants the same
/// value. The starts walk the review's four, then a person's page value, with Keep and Go back
/// answering for good so no start asks twice for one answered change.
#[test]
fn a_preset_that_wants_the_games_value_leaves_the_record_alone() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let balanced = [Setting::new("LARP_UPSCALER_SCALE", "balanced").expect("on the table")];
    let high = [Setting::new("LARP_UPSCALER_SCALE", "quality").expect("on the table")];
    let start = |preset: &[Setting]| {
        let start = plan_from(&fixture, &saves, preset);
        let outcome =
            run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
    };
    let recorded = || -> Option<String> {
        let bytes = fs::read(data.join("save-store/00000000/graphics.json")).ok()?;
        let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        value["folders"]["game/data/00000000"]["LARP_UPSCALER_SCALE"]
            .as_str()
            .map(str::to_owned)
    };
    // Start 1: Balanced writes balanced and records it; the menu changes it to quality.
    start(&balanced);
    let settings_file = title.join("settings.ini");
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("upscaler_mode = quality\n");
    fs::write(&settings_file, &text).expect("write the menu's change");
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open")
            .len(),
        1
    );

    // Start 2: High wants the value the file holds. It asks nothing and settles nothing.
    start(&high);
    assert_eq!(
        files_target(&data, &saves, &settings, &high, &own)
            .open_changes()
            .expect("open"),
        Vec::new()
    );
    assert_eq!(recorded().as_deref(), Some("(unanswered)"));

    // Start 3: back on Balanced the change is still open, and the start leaves the line.
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open")
            .len(),
        1
    );
    start(&balanced);
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open")
            .len(),
        1
    );
    assert_eq!(
        last_value(&settings_file, "upscaler_mode").as_deref(),
        Some("upscaler_mode = quality")
    );

    // Start 4: Keep answers the change. The record takes the kept files, and clearing the page
    // value then asks nothing more.
    let changes = files_target(&data, &saves, &settings, &balanced, &own)
        .keep()
        .expect("keep the change");
    assert_eq!(
        changes.get("LARP_UPSCALER_SCALE").map(String::as_str),
        Some("quality")
    );
    let answered: BTreeSet<String> = changes.keys().cloned().collect();
    let mut with_change = settings.clone();
    with_change.profile_switches.extend(changes);
    let kept_preset: Vec<Setting> = sixstar::engine::preset::Launch::new(
        Overrides::strict(),
        None,
        &sixstar::engine::preset::Computer::default(),
        &with_change.profile_switches,
    )
    .settings
    .into_iter()
    .map(|applied| applied.setting)
    .collect();
    Target::new(&data, &saves, 0, &with_change, &kept_preset)
        .with_own(&own)
        .record_files(&answered)
        .expect("record the kept files");
    assert_eq!(recorded().as_deref(), Some("quality"));
    let cleared = files_target(&data, &saves, &settings, &balanced, &own);
    assert_eq!(cleared.open_changes().expect("open"), Vec::new());
    start(&balanced);
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open"),
        Vec::new()
    );
    assert_eq!(
        last_value(&settings_file, "upscaler_mode").as_deref(),
        Some("upscaler_mode = balanced")
    );

    // Go back in between: the restored files are recorded, the later preset writes its own value
    // and going back asks nothing.
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let start = |preset: &[Setting]| {
        let start = plan_from(&fixture, &saves, preset);
        let outcome =
            run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
    };
    start(&balanced);
    let settings_file = title.join("settings.ini");
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("upscaler_mode = quality\n");
    fs::write(&settings_file, &text).expect("write the menu's change");
    files_target(&data, &saves, &settings, &balanced, &own)
        .restore()
        .expect("go back to Balanced");
    assert_eq!(
        last_value(&settings_file, "upscaler_mode").as_deref(),
        Some("upscaler_mode = balanced")
    );
    start(&high);
    assert_eq!(
        files_target(&data, &saves, &settings, &high, &own)
            .open_changes()
            .expect("open"),
        Vec::new()
    );
    start(&balanced);
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open"),
        Vec::new()
    );
    assert_eq!(
        last_value(&settings_file, "upscaler_mode").as_deref(),
        Some("upscaler_mode = balanced")
    );

    // A person's page value asking for the same value: the start settles nothing, and
    // clearing the page value asks once more.
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let title = fixture.path("data/game/data/00000000");
    let data = fixture.data();
    let saves = fixture.path("data/game/data");
    let settings = quiet_settings();
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let start = |preset: &[Setting]| {
        let start = plan_from(&fixture, &saves, preset);
        let outcome =
            run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
        assert_eq!(outcome.ending.verdict, Verdict::Ended);
    };
    let recorded = || -> Option<String> {
        let bytes = fs::read(data.join("save-store/00000000/graphics.json")).ok()?;
        let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        value["folders"]["game/data/00000000"]["LARP_UPSCALER_SCALE"]
            .as_str()
            .map(str::to_owned)
    };
    start(&balanced);
    let settings_file = title.join("settings.ini");
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("upscaler_mode = quality\n");
    fs::write(&settings_file, &text).expect("write the menu's change");
    let mut page = settings.clone();
    page.profile_switches
        .insert("LARP_UPSCALER_SCALE".to_owned(), "quality".to_owned());
    let page_target = Target::new(&data, &saves, 0, &page, &high).with_own(&own);
    assert_eq!(page_target.open_changes().expect("open"), Vec::new());
    start(&high);
    assert_eq!(recorded().as_deref(), Some("(unanswered)"));
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open")
            .len(),
        1,
        "clearing the page value lost the menu's change"
    );
    files_target(&data, &saves, &settings, &balanced, &own)
        .restore()
        .expect("go back to Balanced");
    assert_eq!(
        files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open"),
        Vec::new()
    );
}

/// F2: answering Keep or Go back for another changed option leaves an option whose file already
/// held the preset's value unanswered, so going back still asks about it.
#[test]
fn keep_or_go_back_for_another_change_keeps_the_games_value_open() {
    for keep_answer in [true, false] {
        let fixture = Fixture::new();
        fixture.umu("exit 0");
        let title = fixture.path("data/game/data/00000000");
        let data = fixture.data();
        let saves = fixture.path("data/game/data");
        let settings = quiet_settings();
        let ready = fixture.ready();
        let own = launch::graphics::own_defaults(None, &ready.larp_exe);
        let balanced = [Setting::new("LARP_UPSCALER_SCALE", "balanced").expect("on the table")];
        let high = [Setting::new("LARP_UPSCALER_SCALE", "quality").expect("on the table")];
        let start = |preset: &[Setting]| {
            let start = plan_from(&fixture, &saves, preset);
            let outcome =
                run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
            assert_eq!(outcome.ending.verdict, Verdict::Ended);
        };
        let recorded = || -> Option<String> {
            let bytes = fs::read(data.join("save-store/00000000/graphics.json")).ok()?;
            let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            value["folders"]["game/data/00000000"]["LARP_UPSCALER_SCALE"]
                .as_str()
                .map(str::to_owned)
        };
        start(&balanced);
        let settings_file = title.join("settings.ini");
        let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
        text.push_str("upscaler_mode = quality\ngamma = 12\n");
        fs::write(&settings_file, &text).expect("write the menu's changes");
        // High wants quality: only gamma is open, and the upscaler stays unanswered.
        start(&high);
        let open: Vec<&str> = files_target(&data, &saves, &settings, &high, &own)
            .open_changes()
            .expect("open")
            .iter()
            .map(|change| change.name)
            .collect();
        assert_eq!(open, ["gamma"]);
        if keep_answer {
            let changes = files_target(&data, &saves, &settings, &high, &own)
                .keep()
                .expect("keep gamma");
            assert_eq!(changes.get("gamma").map(String::as_str), Some("12"));
            let answered: BTreeSet<String> = changes.keys().cloned().collect();
            let mut kept = settings.clone();
            kept.profile_switches.extend(changes);
            let mut preset = high.to_vec();
            preset.push(Setting::new("gamma", "12").expect("on the table"));
            Target::new(&data, &saves, 0, &kept, &preset)
                .with_own(&own)
                .record_files(&answered)
                .expect("record the kept files");
            assert_eq!(recorded().as_deref(), Some("(unanswered)"));
        } else {
            files_target(&data, &saves, &settings, &high, &own)
                .restore()
                .expect("go back on gamma");
            assert_eq!(recorded().as_deref(), Some("(unanswered)"));
            let text = fs::read_to_string(&settings_file).expect("settings.ini");
            assert!(
                text.lines().any(|line| line.trim() == "gamma = default"),
                "{text}"
            );
        }
        // Back on Balanced, the upscaler's menu change is still one.
        let open: Vec<&str> = files_target(&data, &saves, &settings, &balanced, &own)
            .open_changes()
            .expect("open")
            .iter()
            .map(|change| change.name)
            .collect();
        assert_eq!(open, ["LARP_UPSCALER_SCALE"]);
    }
}

/// A value the game goes back to is a change too: no later start takes it for SixStar's own,
/// whichever of larp's files holds it.
#[test]
fn a_second_change_in_the_game_back_to_an_older_value_is_asked_about() {
    for (name, file, key, first, second) in [
        (
            "LARP_UPSCALER_SCALE",
            "settings.ini",
            "upscaler_mode",
            "balanced",
            "quality",
        ),
        (
            "--console",
            "menu_style.ini",
            "console",
            "series-s",
            "series-x",
        ),
        ("invert_y", "controls.ini", "invert_y", "0", "1"),
    ] {
        let fixture = Fixture::new();
        fixture.umu("exit 0");
        let title = fixture.path("data/game/data/00000000");
        let data = fixture.data();
        let saves = fixture.path("data/game/data");
        let settings = quiet_settings();
        let ready = fixture.ready();
        let own = launch::graphics::own_defaults(None, &ready.larp_exe);
        let one = [Setting::new(name, first).expect("on the table")];
        let other = [Setting::new(name, second).expect("on the table")];
        let start = |preset: &[Setting]| {
            let start = plan_from(&fixture, &saves, preset);
            let outcome =
                run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the start"));
            assert_eq!(outcome.ending.verdict, Verdict::Ended);
        };
        let in_the_game = |value: &str| {
            let path = title.join(file);
            let text = fs::read_to_string(&path).unwrap_or_default();
            let mut lines: Vec<&str> = text
                .lines()
                .filter(|line| line.split('=').next().map(str::trim) != Some(key))
                .collect();
            let changed = format!("{key} = {value}");
            lines.push(&changed);
            fs::write(&path, lines.join("\n") + "\n").expect("write the menu's change");
        };
        let open = |preset: &[Setting]| -> Vec<&'static str> {
            files_target(&data, &saves, &settings, preset, &own)
                .open_changes()
                .expect("open")
                .iter()
                .map(|change| change.name)
                .collect()
        };
        start(&one);
        in_the_game(second);
        start(&other);
        assert_eq!(open(&other), Vec::<&str>::new(), "{name}");
        in_the_game(first);
        assert_eq!(open(&other), [name]);
        start(&other);
        assert_eq!(open(&other), [name], "{name}: the start took it back");
    }
}

/// A custom line lives under the section it was given: the same key in the other section is
/// another line, and with the switch off the person's line comes back.
#[test]
fn a_custom_line_lives_in_its_section_and_comes_back_out_when_the_switch_is_off() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(
        title.join("settings.ini"),
        "[picture]\nfoo = old\n[untested]\nfoo = other\n",
    )
    .expect("write the person's settings");
    fs::write(title.join("menu_style.ini"), "; kept\n").expect("write a comment");
    let preset = [overrides
        .setting("foo", "new", Some(Destination::Picture))
        .expect("a custom picture key")];
    let start = plan_for(&fixture, &saves, &settings, &preset);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    let text = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert_eq!(
        text, "[picture]\nfoo = new\nframe_rate = 60\n[untested]\nfoo = other\n",
        "the custom line changed another section"
    );
    let mut off = settings;
    off.lists_off = false;
    let start = plan_for(&fixture, &saves, &off, &[]);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert_eq!(
        fs::read_to_string(title.join("settings.ini")).expect("settings.ini"),
        "[picture]\nfoo = old\nframe_rate = 60\n[untested]\nfoo = other\n",
        "the person's line was not put back"
    );
}

/// A custom line for one section is created there even when the same key holds a line in the
/// other section, and taking it back leaves the other section alone.
#[test]
fn a_custom_line_in_another_section_is_another_line() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(title.join("settings.ini"), "[untested]\nfoo = old\n")
        .expect("write the person's settings");
    let preset = [overrides
        .setting("foo", "new", Some(Destination::Picture))
        .expect("a custom picture key")];
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let text = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert_eq!(
        text, "[untested]\nfoo = old\n[picture]\nframe_rate = 60\nfoo = new\n",
        "the picture line was not written under its own section"
    );
    let mut off = settings;
    off.lists_off = false;
    let start = plan_for(&fixture, &saves, &off, &[]);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let text = fs::read_to_string(title.join("settings.ini")).expect("settings.ini");
    assert!(
        text.lines().any(|line| line == "foo = old"),
        "the untested line was lost: {text}"
    );
    assert!(
        text.starts_with("[untested]\nfoo = old\n[picture]\n"),
        "the untested section changed: {text}"
    );
    assert!(!text.lines().any(|line| line == "foo = new"), "{text}");
}

/// A custom line the person or larp's menu changed since the last start is theirs: it is left
/// and reported as an open change; Restore writes SixStar's value back and Keep keeps theirs.
#[test]
fn a_custom_line_changed_since_the_last_start_is_left_and_asked_about() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let saves = fixture.path("data/game/data");
    let data = fixture.data();
    let title = saves.join("00000000");
    let file = title.join("settings.ini");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(&file, "[picture]\nfoo = old\n").expect("write the person's settings");
    let preset = [overrides
        .setting("foo", "bar", Some(Destination::Picture))
        .expect("a custom picture key")];
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert!(
        fs::read_to_string(&file)
            .expect("settings.ini")
            .lines()
            .any(|line| line == "foo = bar")
    );
    let edit = |from: &str, to: &str| {
        let text = fs::read_to_string(&file).expect("settings.ini");
        assert!(text.contains(from), "{text}");
        fs::write(&file, text.replacen(from, to, 1)).expect("the person's edit");
    };
    edit("foo = bar", "foo = hello");
    let ready = fixture.ready();
    let own = launch::graphics::own_defaults(None, &ready.larp_exe);
    let target = Target::new(&data, &saves, 0, &settings, &preset).with_own(&own);
    let open = target.open_changes().expect("the open changes");
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        open[0].custom,
        Some((Destination::Picture, "foo".to_owned()))
    );
    assert_eq!(open[0].sixstar, "bar");
    assert_eq!(open[0].file, "hello");

    // The next start leaves the person's line and still asks.
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert!(
        fs::read_to_string(&file)
            .expect("settings.ini")
            .lines()
            .any(|line| line == "foo = hello"),
        "the start overwrote the person's edit"
    );
    assert_eq!(
        target.open_changes().expect("the open changes").len(),
        1,
        "the start took the person's edit for its own"
    );

    // Restore writes SixStar's value back over the person's edit.
    target.restore().expect("restore");
    assert!(
        fs::read_to_string(&file)
            .expect("settings.ini")
            .lines()
            .any(|line| line == "foo = bar"),
        "restore did not write SixStar's value"
    );
    assert_eq!(target.open_changes().expect("open"), Vec::new());

    // Keep turns the person's edit into their single change.
    edit("foo = bar", "foo = hello");
    let changes = target.keep().expect("keep");
    assert_eq!(
        changes.get("picture/foo").map(String::as_str),
        Some("hello")
    );
    let answered: BTreeSet<String> = changes.keys().cloned().collect();
    let mut with = settings.clone();
    with.profile_switches.extend(changes);
    Target::new(&data, &saves, 0, &with, &preset)
        .with_own(&own)
        .record_files(&answered)
        .expect("record the kept files");
    let kept_preset: Vec<Setting> = sixstar::engine::preset::Launch::new(
        Overrides::of(&with),
        None,
        &sixstar::engine::preset::Computer::default(),
        &with.profile_switches,
    )
    .settings
    .into_iter()
    .map(|applied| applied.setting)
    .collect();
    assert_eq!(
        Target::new(&data, &saves, 0, &with, &kept_preset)
            .with_own(&own)
            .open_changes()
            .expect("open"),
        Vec::new()
    );
    let mut off = with;
    off.lists_off = false;
    let start = plan_for(&fixture, &saves, &off, &[]);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    // Keep made the person's edited line their own: with the switch off, it is the line that
    // stays.
    assert!(
        fs::read_to_string(&file)
            .expect("settings.ini")
            .lines()
            .any(|line| line == "foo = hello"),
        "the switch-off start lost the kept edit"
    );
}

/// A table row written with an out-of-table value under the switch goes back to larp's default
/// when the switch is off; a line the person's file holds with another value is theirs, left and
/// asked about, and keeps its value when the switch is off.
#[test]
fn an_out_of_table_value_of_a_table_row_goes_back_when_the_switch_is_off() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    let file = title.join("settings.ini");
    let overrides = Overrides::of(&settings);
    let preset = [overrides
        .setting("gamma", "999", None)
        .expect("any value for a file row")];
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert!(
        fs::read_to_string(&file)
            .expect("settings.ini")
            .lines()
            .any(|line| line == "gamma = 999"),
        "the free value did not reach larp's file"
    );
    let mut off = settings.clone();
    off.lists_off = false;
    let start = plan_for(&fixture, &saves, &off, &[]);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let text = fs::read_to_string(&file).expect("settings.ini");
    assert!(
        text.lines().any(|line| line == "gamma = default"),
        "expected gamma = default: {text}"
    );
    assert!(
        !text.lines().any(|line| line == "gamma = 999"),
        "SixStar's out-of-table value was left behind: {text}"
    );

    // A line the person's file already holds with another value is their change: the start asks
    // about it, writes none of SixStar's out-of-table value, and with the switch off it stays.
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    let file = title.join("settings.ini");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(&file, "[picture]\ngamma = 15\n").expect("the person's file");
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let text = fs::read_to_string(&file).expect("settings.ini");
    assert!(text.lines().any(|line| line == "gamma = 15"), "{text}");
    assert!(!text.lines().any(|line| line == "gamma = 999"), "{text}");
    let start = plan_for(&fixture, &saves, &off, &[]);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let text = fs::read_to_string(&file).expect("settings.ini");
    assert!(
        text.lines().any(|line| line == "gamma = 15"),
        "the person's line was lost: {text}"
    );
    assert!(!text.lines().any(|line| line == "gamma = 999"), "{text}");
}

/// Starts the game with these settings, an extra preset, and what they alone give larp, to its
/// end.
fn start_with_preset(fixture: &Fixture, saves: &Path, settings: &Settings, preset: &[Setting]) {
    let (_, launch) = sixstar::engine::preset::for_start(
        None,
        &sixstar::engine::preset::Computer::default(),
        settings,
    );
    let mut given = preset.to_vec();
    given.extend(launch.settings.into_iter().map(|applied| applied.setting));
    let start = plan_for(fixture, saves, settings, &given);
    let outcome = run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
}

/// Starts the game with these settings and what they alone give larp, to its end.
fn start_with(fixture: &Fixture, saves: &Path, settings: &Settings) {
    start_with_preset(fixture, saves, settings, &[]);
}

/// A value of the person's own that the table does not take, settled by a Keep, is theirs whatever
/// the switch says: turning it on writes nothing over it, and one they type over it with the lists
/// off gives way to it again once the lists are back on, on every start after, also where larp
/// reads the typed value as its own default (`0`) or a preset asks for another value.
#[test]
fn a_kept_value_outside_the_table_outlives_the_switch() {
    let sensitivity_15 = Setting::new("sensitivity", "1.5").expect("on the table");
    for (preset, rounds) in [
        (&[][..], &["2.22", "0"][..]),
        (std::slice::from_ref(&sensitivity_15), &["2.22"][..]),
    ] {
        let fixture = Fixture::new();
        fixture.umu("exit 0");
        let saves = fixture.path("data/game/data");
        let data = fixture.data();
        let file = saves.join("00000000/controls.ini");
        fs::create_dir_all(saves.join("00000000")).expect("make the title's folder");
        let persons = "; mine\nsensitivity = 1.37 ; just right\n";
        fs::write(&file, persons).expect("write the person's controls");
        let read = || fs::read_to_string(&file).expect("controls.ini");
        let mut settings = quiet_settings();
        let own = launch::graphics::own_defaults(None, &fixture.ready().larp_exe);
        let changes = Target::new(&data, &saves, 0, &settings, &[])
            .with_own(&own)
            .keep()
            .expect("keep");
        assert_eq!(changes, BTreeMap::new());

        settings.lists_off = true;
        start_with_preset(&fixture, &saves, &settings, preset);
        assert_eq!(read(), persons, "turning the lists off took the line");

        for typed in rounds {
            settings
                .profile_switches
                .insert("sensitivity".to_owned(), (*typed).to_owned());
            start_with_preset(&fixture, &saves, &settings, preset);
            assert_eq!(
                read(),
                format!("; mine\nsensitivity = {typed} ; just right\n")
            );

            settings.lists_off = false;
            for start in ["first", "second"] {
                start_with_preset(&fixture, &saves, &settings, preset);
                assert_eq!(
                    read(),
                    persons,
                    "the {start} start with the lists on after typing {typed}"
                );
            }
            settings.lists_off = true;
        }
    }
}

/// A value larp's menu wrote over one typed with the lists off is unanswered, also where the preset
/// wants the same value as the lists go back on: no later start writes over it.
#[test]
fn a_menu_value_over_a_typed_one_stays_when_the_switch_goes_off() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let file = saves.join("00000000/controls.ini");
    fs::create_dir_all(saves.join("00000000")).expect("make the title's folder");
    fs::write(&file, "sensitivity = 1.37\n").expect("write the person's controls");
    let mut settings = quiet_settings();
    let own = launch::graphics::own_defaults(None, &fixture.ready().larp_exe);
    Target::new(&fixture.data(), &saves, 0, &settings, &[])
        .with_own(&own)
        .keep()
        .expect("keep");
    settings.lists_off = true;
    settings
        .profile_switches
        .insert("sensitivity".to_owned(), "2.22".to_owned());
    start_with(&fixture, &saves, &settings);
    assert_eq!(
        last_value(&file, "sensitivity").as_deref(),
        Some("sensitivity = 2.22")
    );

    fs::write(&file, "sensitivity = 1.50\n").expect("write the menu's value");
    settings.lists_off = false;
    let same = [Setting::new("sensitivity", "1.5").expect("on the table")];
    for preset in [&same[..], &[]] {
        start_with_preset(&fixture, &saves, &settings, preset);
        assert_eq!(
            last_value(&file, "sensitivity").as_deref(),
            Some("sensitivity = 1.50")
        );
    }
}

/// An old file of the person's holds a letter in a code page, which is no UTF-8. Their line comes
/// back with its own bytes, its quotes and its comment.
#[test]
fn a_line_that_is_no_text_comes_back_byte_for_byte() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let file = saves.join("00000000/settings.ini");
    fs::create_dir_all(saves.join("00000000")).expect("make the title's folder");
    let persons = b"[picture]\nframe_rate = 60\nmy_key = \"caf\xe9\" ; r\xe9gl\xe9\nother = a;b\n";
    fs::write(&file, persons).expect("write the person's settings");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    settings.profile_switches = BTreeMap::from([("picture/my_key".to_owned(), "7".to_owned())]);
    start_with(&fixture, &saves, &settings);
    assert_eq!(
        fs::read(&file).expect("settings.ini"),
        b"[picture]\nframe_rate = 60\nmy_key = 7 ; r\xe9gl\xe9\nother = a;b\n"
    );
    settings.lists_off = false;
    start_with(&fixture, &saves, &settings);
    assert_eq!(fs::read(&file).expect("settings.ini"), persons);
}

/// Once the person wrote into a line SixStar added, it is not SixStar's to take out: a comment
/// behind the value stays, and so does the line.
#[test]
fn a_line_the_person_added_to_is_not_taken_out() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let file = saves.join("00000000/settings.ini");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    settings.profile_switches = BTreeMap::from([
        ("layer/keep_graphics_pipelines".to_owned(), "on".to_owned()),
        ("picture/my_key".to_owned(), "7".to_owned()),
    ]);
    start_with(&fixture, &saves, &settings);
    let read = || fs::read_to_string(&file).expect("settings.ini");
    assert_eq!(
        read(),
        "[picture]\nframe_rate = 60\nmy_key = 7\n[layer]\nkeep_graphics_pipelines = on\n"
    );

    let commented = read().replace("my_key = 7", "my_key = 7 ; found by trying");
    fs::write(&file, commented).expect("the person's comment");
    settings.lists_off = false;
    start_with(&fixture, &saves, &settings);
    assert_eq!(
        read(),
        "[picture]\nframe_rate = 60\nmy_key = 7 ; found by trying\n[layer]\n"
    );
}

/// A custom value that reads back as itself is written once and does not grow or duplicate on
/// later starts; other bytes of the file stay.
#[test]
fn a_custom_value_that_reads_back_is_not_doubled_and_keeps_other_bytes() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    let file = title.join("settings.ini");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(&file, "[picture]\n; keep me\n").expect("write the person's comment");
    let preset = [
        overrides
            .setting("foo", "a\"b", Some(Destination::Picture))
            .expect("a raw value with a quote"),
        overrides
            .setting("spaced", " two ", Some(Destination::Picture))
            .expect("a quoted value with edge spaces"),
        overrides
            .setting("m", "dark", Some(Destination::MenuStyle))
            .expect("a menu value"),
        overrides
            .setting("c", "5", Some(Destination::Controls))
            .expect("a controls value"),
    ];
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let first = fs::read_to_string(&file).expect("settings.ini");
    let menu_first = fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini");
    let controls_first = fs::read_to_string(title.join("controls.ini")).expect("controls.ini");
    assert_eq!(
        first,
        "[picture]\nframe_rate = 60\nfoo = a\"b\nspaced = \" two \"\n; keep me\n"
    );
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("second start"));
    assert_eq!(
        fs::read_to_string(&file).expect("settings.ini"),
        first,
        "the second start changed settings.ini"
    );
    assert_eq!(
        fs::read_to_string(title.join("menu_style.ini")).expect("menu_style.ini"),
        menu_first,
        "the second start changed menu_style.ini"
    );
    assert_eq!(
        fs::read_to_string(title.join("controls.ini")).expect("controls.ini"),
        controls_first,
        "the second start changed controls.ini"
    );
    let mut off = settings;
    off.lists_off = false;
    let start = plan_for(&fixture, &saves, &off, &[]);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("switch off"));
    assert_eq!(
        fs::read_to_string(&file).expect("settings.ini"),
        "[picture]\nframe_rate = 60\n; keep me\n",
        "the custom lines were not taken back and the comment kept"
    );
}

/// A custom value at the 4096-character limit is written and read back; the next start does not
/// grow it.
#[test]
fn a_custom_value_at_its_size_limit_writes_and_reads_back() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let saves = fixture.path("data/game/data");
    let file = saves.join("00000000/settings.ini");
    let value = "v".repeat(4096);
    let preset = [overrides
        .setting("long", &value, Some(Destination::Picture))
        .expect("a value at the limit")];
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("start"));
    let first = fs::read_to_string(&file).expect("settings.ini");
    assert_eq!(
        first,
        format!("[picture]\nframe_rate = 60\nlong = {value}\n")
    );
    let start = plan_for(&fixture, &saves, &settings, &preset);
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("second start"));
    assert_eq!(fs::read_to_string(&file).expect("settings.ini"), first);
}

/// A custom line the person changed is theirs when the switch is turned off too, and once it is on
/// again: no start writes over it before they answered for it.
#[test]
fn a_persons_custom_edit_stays_when_the_switch_goes_off_and_on() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let mut settings = quiet_settings();
    settings.lists_off = true;
    settings
        .profile_switches
        .insert("picture/foo".to_owned(), "bar".to_owned());
    let saves = fixture.path("data/game/data");
    let title = saves.join("00000000");
    let file = title.join("settings.ini");
    fs::create_dir_all(&title).expect("make the title's folder");
    fs::write(&file, "[picture]\nfoo = old\n").expect("write the person's settings");
    start_with(&fixture, &saves, &settings);
    assert_eq!(last_value(&file, "foo").as_deref(), Some("foo = bar"));
    fs::write(&file, "[picture]\nfoo = hello\n").expect("the person's edit");
    for (lists_off, start) in [(false, "off"), (true, "on again"), (true, "on, once more")] {
        settings.lists_off = lists_off;
        start_with(&fixture, &saves, &settings);
        assert_eq!(
            last_value(&file, "foo").as_deref(),
            Some("foo = hello"),
            "the start with the switch {start} overwrote the person's edit"
        );
    }
}

/// K-4: a build whose entry lists rows in `unread` gets every one of them with a variable or an
/// argument by that way, and its start leaves larp's lines, the record and an open question for
/// them as they were; a budget at `default` passes no argument; larp's own start is as before.
#[test]
fn k4_unread_rows_go_by_variable_or_argument_and_leave_larps_files_and_questions_alone() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let data = fixture.data();
    let title = saves.join("00000000");
    let settings = quiet_settings();
    let preset = [
        Setting::new("--console", "series-s").expect("on the table"),
        Setting::new("LARP_DISPLAY_MODE", "borderless").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "1280x720").expect("on the table"),
        Setting::new("--stream-budget", "2400").expect("on the table"),
        Setting::new("LARP_HDR_MAX_NITS", "1000").expect("on the table"),
        Setting::new("--card-budget", "6144").expect("on the table"),
        Setting::new("LARP_FRAME_RATE", "30").expect("on the table"),
        Setting::new("exposure", "0.0").expect("on the table"),
        Setting::new("stretch", "1").expect("on the table"),
    ];
    // Larp's own start with these choices writes its files and passes the one budget outside its
    // menu's choices as an argument, as a start without a build does.
    let larp = plan_with_build(&fixture, &saves, &settings, &preset, None);
    assert_eq!(larp.larp_arguments, ["--stream-budget", "2400"]);
    assert!(
        !larp
            .variables
            .contains_key(std::ffi::OsStr::new("LARP_RESOLUTION"))
    );
    run_to_end(launch::start(&larp, &fixture.desktop(), |_| {}).expect("larp's start"));
    let settings_file = title.join("settings.ini");
    let menu_file = title.join("menu_style.ini");
    let controls_file = title.join("controls.ini");
    let record_file = data.join("save-store/00000000/graphics.json");
    for (file, key, value) in [
        (&settings_file, "resolution", "resolution = 1280x720"),
        (&settings_file, "hdr_peak_nits", "hdr_peak_nits = 1000"),
        (&settings_file, "frame_rate", "frame_rate = 30"),
        (&settings_file, "exposure", "exposure = 0.0"),
        (&menu_file, "console", "console = series-s"),
        (&menu_file, "display_mode", "display_mode = borderless"),
        (&menu_file, "stretch", "stretch = 1"),
        (&menu_file, "card_budget", "card_budget = 6144"),
    ] {
        assert_eq!(last_value(file, key).as_deref(), Some(value), "{key}");
    }

    // The game's menu changes an unread row with and one without a variable of its own.
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("exposure = -0.5\n");
    fs::write(&settings_file, &text).expect("the game's change");
    let mut menu = fs::read_to_string(&menu_file).expect("menu_style.ini");
    menu.push_str("stretch = 0\n");
    fs::write(&menu_file, &menu).expect("the game's change");
    let before_files = [
        fs::read(&settings_file).ok(),
        fs::read(&menu_file).ok(),
        fs::read(&controls_file).ok(),
    ];
    let before_record = fs::read(&record_file).expect("graphics.json");

    let unread = [
        "--console",
        "LARP_DISPLAY_MODE",
        "LARP_RESOLUTION",
        "--stream-budget",
        "--card-budget",
        "LARP_HDR_MAX_NITS",
        "exposure",
        "stretch",
    ];
    let rules = rules(&unread, &serde_json::json!({}));
    let build = build_with(rules.clone());
    let mut chosen = settings.clone();
    chosen.build = Some("vodka-continued".to_owned());
    let start = plan_with_build(&fixture, &saves, &chosen, &preset, Some(&build));
    let var = |name: &str| {
        start
            .variables
            .get(std::ffi::OsStr::new(name))
            .map(|value| value.to_string_lossy().into_owned())
    };
    assert_eq!(var("LARP_RESOLUTION").as_deref(), Some("1280x720"));
    assert_eq!(var("LARP_DISPLAY_MODE").as_deref(), Some("borderless"));
    assert_eq!(var("LARP_HDR_MAX_NITS").as_deref(), Some("1000"));
    assert_eq!(var("--console"), None);
    assert_eq!(
        start.larp_arguments,
        [
            "--console",
            "series-s",
            "--stream-budget",
            "2400",
            "--card-budget",
            "6144"
        ]
    );
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the build's start"));
    assert_eq!(fs::read(&settings_file).ok(), before_files[0]);
    assert_eq!(fs::read(&menu_file).ok(), before_files[1]);
    assert_eq!(fs::read(&controls_file).ok(), before_files[2]);
    assert_eq!(
        fs::read(&record_file).expect("graphics.json"),
        before_record
    );

    // The build asks nothing about the two changes; larp's next start asks about both.
    let own = launch::graphics::own_defaults(None, &fixture.ready().larp_exe);
    let asked = |rules: Rules| -> Vec<(String, String)> {
        Target::new(&data, &saves, 0, &settings, &preset)
            .with_own(&own)
            .with_rules(rules)
            .open_changes()
            .expect("the open changes")
            .into_iter()
            .map(|change| (change.name.to_owned(), change.file))
            .collect()
    };
    assert_eq!(asked(rules), Vec::new());
    assert_eq!(
        asked(Rules::default()),
        [
            ("stretch".to_owned(), "0".to_owned()),
            ("exposure".to_owned(), "-0.5".to_owned()),
        ]
    );

    // The two budgets at `default` pass no argument on Linux either.
    let budget = [
        Setting::new("--stream-budget", "default").expect("on the table"),
        Setting::new("--card-budget", "default").expect("on the table"),
    ];
    let start = plan_with_build(&fixture, &saves, &chosen, &budget, Some(&build));
    for argument in ["--stream-budget", "--card-budget"] {
        assert!(
            !start.larp_arguments.iter().any(|given| given == argument),
            "{argument} in {:?}",
            start.larp_arguments
        );
        assert!(
            !start.batch_text.contains(argument),
            "{argument} in {}",
            start.batch_text
        );
    }
}

/// K-4b: `swaps` turns what a build refuses into what it takes: a file value, a variable, or its
/// own default for a null target, even over a line larp left; the swapped value is the record's,
/// the question's and "Go back"'s; a value without a swap goes as it is; Export and larp's own
/// start keep the person's value.
#[test]
fn k4b_swaps_change_what_a_build_gets_in_files_variables_record_and_restore() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let data = fixture.data();
    let title = saves.join("00000000");
    let settings = quiet_settings();
    let settings_file = title.join("settings.ini");
    let swaps = serde_json::json!({
        "LARP_SHARPENING": {"0.15": "0.1"},
        "LARP_FRAME_GENERATION": {"6x": "4x"},
        "LARP_FRAME_GENERATOR": {"mvfg": null},
        "LARP_RESOLUTION": {"3840x1200": "3440x1440"},
    });
    let rules = rules(&["LARP_RESOLUTION"], &swaps);

    // Larp's start leaves frame_generator = fsr.
    let larp = plan_with_build(
        &fixture,
        &saves,
        &settings,
        &[Setting::new("LARP_FRAME_GENERATOR", "fsr").expect("on the table")],
        None,
    );
    run_to_end(launch::start(&larp, &fixture.desktop(), |_| {}).expect("larp's start"));
    assert_eq!(
        last_value(&settings_file, "frame_generator").as_deref(),
        Some("frame_generator = fsr")
    );

    let preset = [
        Setting::new("LARP_SHARPENING", "0.15").expect("on the table"),
        Setting::new("LARP_FRAME_GENERATION", "6x").expect("on the table"),
        Setting::new("LARP_FRAME_GENERATOR", "mvfg").expect("on the table"),
        Setting::new("LARP_RESOLUTION", "3840x1200").expect("on the table"),
    ];
    let build = build_with(rules.clone());
    let mut chosen = settings.clone();
    chosen.build = Some("vodka-continued".to_owned());
    let start = plan_with_build(&fixture, &saves, &chosen, &preset, Some(&build));
    let var = |name: &str| {
        start
            .variables
            .get(std::ffi::OsStr::new(name))
            .map(|value| value.to_string_lossy().into_owned())
    };
    assert_eq!(var("LARP_RESOLUTION").as_deref(), Some("3440x1440"));
    assert_eq!(var("LARP_SHARPENING"), None);
    assert!(
        start.larp_arguments.is_empty(),
        "{:?}",
        start.larp_arguments
    );
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the build's start"));
    for (key, value) in [
        ("upscaler_sharpening", "upscaler_sharpening = 0.1"),
        ("frame_generation", "frame_generation = 4x"),
        ("frame_generator", "frame_generator = default"),
    ] {
        assert_eq!(
            last_value(&settings_file, key).as_deref(),
            Some(value),
            "{key}"
        );
    }
    let text = fs::read_to_string(&settings_file).expect("settings.ini");
    assert!(
        !text
            .lines()
            .any(|line| line.trim_start().starts_with("resolution")),
        "{text}"
    );
    assert!(
        !text
            .lines()
            .rev()
            .any(|line| line.trim() == "frame_generator = fsr"),
        "{text}"
    );

    let own = launch::graphics::own_defaults(None, &fixture.ready().larp_exe);
    let asked = |rules: &Rules| -> Vec<(String, String, String)> {
        Target::new(&data, &saves, 0, &settings, &preset)
            .with_own(&own)
            .with_rules(rules.clone())
            .open_changes()
            .expect("the open changes")
            .into_iter()
            .map(|change| (change.name.to_owned(), change.sixstar, change.file))
            .collect()
    };
    assert_eq!(asked(&rules), Vec::new());
    // The second start asks nothing and leaves the files as they are.
    let before = fs::read(&settings_file).expect("settings.ini");
    let again = plan_with_build(&fixture, &saves, &chosen, &preset, Some(&build));
    run_to_end(launch::start(&again, &fixture.desktop(), |_| {}).expect("the second start"));
    assert_eq!(asked(&rules), Vec::new());
    assert_eq!(fs::read(&settings_file).expect("settings.ini"), before);

    // The game changes sharpening to 0.3: the question names 0.1 and "Go back" writes 0.1.
    let mut text = fs::read_to_string(&settings_file).expect("settings.ini");
    text.push_str("upscaler_sharpening = 0.3\n");
    fs::write(&settings_file, &text).expect("the game's change");
    assert_eq!(
        asked(&rules),
        [(
            "LARP_SHARPENING".to_owned(),
            "0.1".to_owned(),
            "0.3".to_owned()
        )]
    );
    Target::new(&data, &saves, 0, &settings, &preset)
        .with_own(&own)
        .with_rules(rules.clone())
        .restore()
        .expect("go back");
    assert_eq!(
        last_value(&settings_file, "upscaler_sharpening").as_deref(),
        Some("upscaler_sharpening = 0.1")
    );
    assert_eq!(asked(&rules), Vec::new());

    // A value without a swap goes as it is.
    let plain = [Setting::new("LARP_SHARPENING", "0.2").expect("on the table")];
    let start = plan_with_build(&fixture, &saves, &chosen, &plain, Some(&build));
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("a start without a swap"));
    assert_eq!(
        last_value(&settings_file, "upscaler_sharpening").as_deref(),
        Some("upscaler_sharpening = 0.2")
    );

    // Export holds the person's own 0.15.
    let mut person = settings.clone();
    person
        .profile_switches
        .insert("LARP_SHARPENING".to_owned(), "0.15".to_owned());
    let (_, launch) = preset::for_start(None, &preset::Computer::default(), &person);
    let effective: Vec<Setting> = launch
        .settings
        .into_iter()
        .map(|applied| applied.setting)
        .collect();
    let exported = export::render(&effective);
    assert!(
        exported
            .lines()
            .any(|line| line.trim() == "upscaler_sharpening = 0.15"),
        "{exported}"
    );

    // Larp's own start with the same choices writes them all as they are, with no variable.
    let other = Fixture::new();
    other.umu("exit 0");
    let other_saves = other.path("data/game/data");
    let other_title = other_saves.join("00000000");
    let larp = plan_with_build(&other, &other_saves, &settings, &preset, None);
    assert_eq!(
        larp.variables.get(std::ffi::OsStr::new("LARP_RESOLUTION")),
        None
    );
    run_to_end(launch::start(&larp, &other.desktop(), |_| {}).expect("larp's start"));
    let other_file = other_title.join("settings.ini");
    for (key, value) in [
        ("upscaler_sharpening", "upscaler_sharpening = 0.15"),
        ("frame_generation", "frame_generation = 6x"),
        ("frame_generator", "frame_generator = mvfg"),
        ("resolution", "resolution = 3840x1200"),
    ] {
        assert_eq!(
            last_value(&other_file, key).as_deref(),
            Some(value),
            "{key}"
        );
    }
}

/// K-6: a build installed before the list named `unread` and `swaps` is started once with them
/// and then leaves the list: it keeps playing by the record's copy, and its folder and the yes to
/// its warning are the same as before the list named them.
#[test]
fn k6_an_installed_build_keeps_its_rows_and_swaps_after_it_leaves_the_list() {
    let fixture = Fixture::new();
    fixture.umu("exit 0");
    let saves = fixture.path("data/game/data");
    let data = fixture.data();
    let config = fixture.path("home/.config/sixstar");
    fs::create_dir_all(&config).expect("the launcher's config folder");
    let built_in: serde_json::Value =
        serde_json::from_str(crate::fixture::BUILT_IN).expect("the built-in list");
    let list_text = |with_build: Option<bool>| {
        let mut list = built_in.clone();
        list["builds"] = match with_build {
            None => serde_json::json!([]),
            Some(with_rules) => {
                let mut build = serde_json::json!({
                    "id": "vodka-continued",
                    "name": "Vodka Continued",
                    "line": "1.1.5.",
                    "repository": "https://github.com/maker/vodka",
                    "executable": "bin/larp.exe",
                    "systems": ["linux"],
                });
                if with_rules {
                    build["unread"] = serde_json::json!(["LARP_RESOLUTION"]);
                    build["swaps"] =
                        serde_json::json!({"LARP_RESOLUTION": {"3840x1200": "3440x1440"}});
                }
                serde_json::json!([build])
            }
        };
        list.to_string()
    };
    let open = |text: &str| {
        let builtin = list::Lists::open(&config);
        let key = builtin.trusted_key().to_owned();
        let lists = list::Lists::open_from(&config, &key, text).expect("the test list");
        sixstar::engine::update::Updates::start(lists, &config, None, false, |_| {})
            .expect("the update thread")
    };

    // Installed before the list had the two fields.
    let old = open(&list_text(Some(false)));
    let build = old.with_lists(|lists| lists.current().builds[0].clone());
    let source = builds::Source::of(&build);
    let key = source.key();
    let maker = data
        .join("tools")
        .join(format!("maker-{}", builds::Source::of(&build).key()));
    let slot = maker.join("v1.1.5");
    fs::create_dir_all(slot.join("files/bin")).expect("the build's folder");
    fs::write(slot.join("files/bin/larp.exe"), b"MZ").expect("the build's program");
    fs::write(
        slot.join("record.json"),
        serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [],
        })
        .to_string(),
    )
    .expect("the version's record");
    fs::write(
        maker.join(".installed.json"),
        serde_json::json!({
            "source": source,
            "name": "Vodka Continued",
            "version": "v1.1.5",
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        })
        .to_string(),
    )
    .expect("the installed record");
    let mut settings = quiet_settings();
    settings.build = Some("vodka-continued".to_owned());
    settings
        .warned_sources
        .insert("vodka-continued".to_owned(), source.clone());
    let before = builds::installed(&data, &build).expect("the installed build");

    // The list names the fields now: the start gets them and writes them into the record.
    let listed = open(&list_text(Some(true)));
    let listed_build = listed.with_lists(|lists| lists.current().builds[0].clone());
    assert_eq!(builds::Source::of(&listed_build), source);
    let files = builds::start_files(&listed, None, &settings, &data).expect("the chosen build");
    let expected = rules(
        &["LARP_RESOLUTION"],
        &serde_json::json!({"LARP_RESOLUTION": {"3840x1200": "3440x1440"}}),
    );
    let installed = files.build.as_ref().expect("the build");
    assert_eq!(installed.rules, expected, "the list's fields count");
    let preset = [Setting::new("LARP_RESOLUTION", "3840x1200").expect("on the table")];
    let start = plan_with_build(&fixture, &saves, &settings, &preset, files.build.as_ref());
    assert_eq!(
        start
            .variables
            .get(std::ffi::OsStr::new("LARP_RESOLUTION"))
            .map(|value| value.to_string_lossy().into_owned())
            .as_deref(),
        Some("3440x1440")
    );
    run_to_end(launch::start(&start, &fixture.desktop(), |_| {}).expect("the first start"));
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(maker.join(".installed.json")).expect("the record"))
            .expect("the record as JSON");
    assert_eq!(
        record["unread"],
        serde_json::json!(["LARP_RESOLUTION"]),
        "{record}"
    );
    assert_eq!(
        record["swaps"],
        serde_json::json!({"LARP_RESOLUTION": {"3840x1200": "3440x1440"}}),
        "{record}"
    );
    assert_eq!(
        record["source"],
        serde_json::to_value(&source).expect("the source")
    );
    assert_eq!(
        settings.warned_sources.get("vodka-continued"),
        Some(&source)
    );
    let after = builds::installed(&data, &build).expect("still installed");
    assert_eq!(
        (
            after.source,
            after.sha256,
            after.version,
            after.root,
            after.executable
        ),
        (
            before.source,
            before.sha256,
            before.version,
            before.root,
            before.executable
        ),
        "the installation and its folder stayed as they were"
    );
    assert_eq!(
        data.join("tools")
            .join(format!("maker-{}", builds::Source::of(&build).key())),
        maker,
        "{key}"
    );

    // The list drops the build: the record's fields count and the build goes on.
    let dropped = open(&list_text(None));
    let files = builds::start_files(&dropped, None, &settings, &data)
        .expect("the dropped build from its record");
    let kept = files.build.as_ref().expect("the build");
    assert_eq!(kept.rules, expected, "the record's fields count");
    let start = plan_with_build(&fixture, &saves, &settings, &preset, files.build.as_ref());
    assert_eq!(
        start
            .variables
            .get(std::ffi::OsStr::new("LARP_RESOLUTION"))
            .map(|value| value.to_string_lossy().into_owned())
            .as_deref(),
        Some("3440x1440")
    );
    run_to_end(
        launch::start(&start, &fixture.desktop(), |_| {}).expect("the start after the drop"),
    );
}
