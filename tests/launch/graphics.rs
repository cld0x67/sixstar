//! The engine interface the window asks about the save set the next start uses: its open changes,
//! Keep and Restore.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::launch::{self, graphics::Target};
use sixstar::engine::list::Setting;
use sixstar::engine::state::Settings;
use sixstar::engine::watch::Verdict;

use crate::fixture::Fixture;

fn quiet_settings() -> Settings {
    let mut settings = Settings::default();
    settings.sound = false;
    settings.sandbox_off = true;
    settings
}

fn plan_from(fixture: &Fixture, saves_root: &Path, preset: &[Setting]) -> launch::Start {
    let settings = quiet_settings();
    let mut ready = fixture.ready();
    ready.saves = saves_root.to_owned();
    let joined = fixture.joined();
    let log = fixture.log();
    launch::plan(&launch::Inputs {
        settings: &settings,
        card: None,
        preset,
        ready: &ready,
        game: &joined,
        data_folder: &fixture.data(),
        log: &log,
        wayland: None,
        processors: crate::fixture::PROCESSORS,
    })
    .expect("a start")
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
