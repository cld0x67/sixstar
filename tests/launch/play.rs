//! `sixstar --play` and `sixstar print-start` as Lutris, Steam and a terminal call them, and the
//! hidden `sixstar bench`, with the folders of a person of the test's own.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use sixstar::engine::builds;
use sixstar::engine::launch;
use sixstar::engine::list::Lists;
use sixstar::engine::saves::Saves;
use sixstar::engine::setup::{self, Files};
use sixstar::engine::state::history;
use sixstar::engine::state::{Profile, Proton, Settings, Sources, State};
use sixstar::engine::update::Updates;

use crate::fixture::{BUILT_IN, Fixture, copy_into, environment, sandbox_off_settings, tree, win};
use crate::flatpak::is_flatpak;

const PROGRAM: &str = env!("CARGO_BIN_EXE_sixstar");

/// Exit code and what the program said on stderr, started outside any desktop session, with the
/// fixture's home and its data folder as the launcher's.
fn run(fixture: &Fixture, arguments: &[&str]) -> (Option<i32>, String) {
    let (code, _stdout, stderr) = run_with(fixture, arguments, &[]);
    (code, stderr)
}

/// As [`run`], with `environment` added to the launcher's own environment, and the program's
/// standard output too.
fn run_with(
    fixture: &Fixture,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> (Option<i32>, String, String) {
    let data_home = fixture.path("xdg-data");
    if !data_home.exists() {
        fs::create_dir_all(&data_home).expect("make the data home");
        symlink(fixture.data(), data_home.join("sixstar")).expect("link the data folder");
    }
    let output = Command::new(PROGRAM)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", fixture.path("home"))
        .env("XDG_CONFIG_HOME", fixture.path("home/.config"))
        .env("XDG_DATA_HOME", &data_home)
        .envs(environment.iter().copied())
        .output()
        .expect("start the program");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("UTF-8 on stdout"),
        String::from_utf8(output.stderr).expect("UTF-8 on stderr"),
    )
}

/// The launcher's environment for a Wayland desktop of the test's own, with three variables on no
/// list of SixStar's.
fn launcher_environment(fixture: &Fixture) -> Vec<(String, String)> {
    let home = fixture.path("home");
    let runtime = fixture.path("run");
    [
        ("USER", "person"),
        ("LOGNAME", "person"),
        ("LANG", "de_DE.UTF-8"),
        ("LC_TIME", "de_DE.UTF-8"),
        ("TZ", ":Europe/Berlin"),
        ("DISPLAY", ":77"),
        ("XAUTHORITY", "/run/user/1000/xauth"),
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("Unicode")),
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
        ("PULSE_SERVER", "unix:/opt/pulse/native"),
        ("HOME", home.to_str().expect("Unicode")),
        ("PROTON_ENABLE_HDR", "1"),
        (
            "VK_ICD_FILENAMES",
            "/usr/share/vulkan/icd.d/radeon_icd.json",
        ),
        ("LARP_INPUT_SCRIPT", "Z:\\route-from-the-shell.txt"),
        ("DXVK_HUD", "fps"),
        // What Lutris or Steam sets when they call `--play`.
        ("SteamPath", "/opt/steam"),
        ("SteamAppId", "1"),
        ("STEAM_COMPAT_DATA_PATH", "/opt/steam/prefix"),
        ("LD_LIBRARY_PATH", "/opt/steam/lib"),
        ("LD_PRELOAD", "/opt/steam/preload.so"),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .collect()
}

#[test]
fn play_while_a_game_runs_is_refused_with_that_reason() {
    let fixture = Fixture::new();
    fixture.umu("sleep 1000");
    let game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    let refused = run(&fixture, &["--play"]);
    game.stop().expect("the stop");
    drop(game.wait());
    assert_eq!(
        refused,
        (
            Some(2),
            "sixstar: the game is already running: stop it first\n".to_owned()
        )
    );
}

/// A window that only gets its game ready holds the same lock as a game that runs, but is named as
/// what it is.
#[test]
fn play_while_a_window_gets_a_game_ready_names_the_window() {
    let fixture = Fixture::new();
    let window = State::open(fixture.folders()).expect("the window's claim");
    let locks = ["game.lock", "setup.lock", "playing.lock"].map(|name| {
        fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(fixture.data().join(name))
            .expect("open a lock")
    });
    // The third is the game's own, which does not run yet.
    for lock in &locks[..2] {
        lock.lock().expect("hold a lock");
    }
    let (code, said) = run(&fixture, &["--play"]);
    drop((locks, window));
    assert_eq!(code, Some(2), "{said}");
    assert!(
        said.starts_with("sixstar: another launcher is already using the config folder "),
        "{said}"
    );
}

#[test]
fn play_and_print_start_name_what_is_missing_and_start_nothing() {
    let fixture = Fixture::new();
    for arguments in [["--play"].as_slice(), ["print-start"].as_slice()] {
        let (code, said) = run(&fixture, arguments);
        assert_eq!(code, Some(2), "{arguments:?}: {said}");
        let problems = said
            .strip_prefix("sixstar: the game cannot start here: ")
            .unwrap_or_else(|| panic!("{arguments:?}: {said}"));
        // Inside Flatpak the check names that sandbox in place of what its own would need.
        let named = if is_flatpak(Path::new("/")) {
            problems.starts_with("run sixstar outside ") && problems.contains("Flatpak")
        } else {
            problems.contains("no Wayland session")
        };
        assert!(named, "{arguments:?}: {said}");
    }
    assert!(!launch::is_running(&fixture.data()).expect("ask the lock"));
    assert_eq!(fixture.log_text(), "");
}

/// With the sandbox on and no session, the system check must refuse even before the missing
/// build. The command tests with a supplied check reach the build choice on any graphics card.
#[test]
fn play_and_print_start_refuse_a_chosen_build_they_cannot_start_and_start_no_other() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let mut settings = sandbox_off_settings(&fixture);
    settings.sandbox_off = false;
    settings.build = Some("fast".to_owned());
    fixture.write_settings(&settings);
    let before = tree(&fixture.data());
    for argument in ["--play", "print-start"] {
        let (code, printed, said) = run_with(&fixture, &[argument], &[]);
        assert_eq!(
            (code, printed.as_str()),
            (Some(2), ""),
            "{argument}: {said}"
        );
        let problems = said
            .strip_prefix("sixstar: the game cannot start here: ")
            .and_then(|line| line.strip_suffix('\n'))
            .expect("the system check refused the start");
        assert!(!problems.contains('\n'), "{argument}: {said}");
        assert!(!problems.split_whitespace().any(|word| word == "fast"));
        if is_flatpak(Path::new("/")) {
            assert!(
                problems.starts_with("run sixstar outside ") && problems.contains("Flatpak"),
                "{argument}: {said}"
            );
        } else {
            assert!(
                problems.split("; ").any(|why| why == "no Wayland session"),
                "{argument}: {said}"
            );
        }
        assert_eq!(tree(&fixture.data()), before, "{argument}");
        fixture.assert_no_start();
    }
}

/// A data folder without the files of the signed list: all of them, 919963378 bytes, are still to
/// download, and neither command downloads.
#[test]
fn play_and_print_start_say_how_much_is_still_to_download_and_download_nothing() {
    let fixture = Fixture::new();
    fs::write(
        fixture.path("home/.config/sixstar/settings.json"),
        "{\"sandbox_off\": true}\n",
    )
    .expect("write the settings");
    for arguments in [["--play"].as_slice(), ["print-start"].as_slice()] {
        let (code, said) = run(&fixture, arguments);
        assert_eq!(
            (code, said.as_str()),
            (
                Some(2),
                "sixstar: the game is not set up: 920 MB are still to download; press Play once \
                 in SixStar's window\n"
            ),
            "{arguments:?}"
        );
    }
    for version in [
        "larp/v1.3.1",
        "proton/GE-Proton11-19",
        "umu/1.4.4",
        "sdl3/3.4.22",
        "d3dcompiler/47",
        "runtime/1.4.4",
    ] {
        let files = fixture.path(&format!("data/tools/{version}/files"));
        assert!(!files.exists(), "{version} was fetched");
    }
    assert!(!launch::is_running(&fixture.data()).expect("ask the lock"));
    assert_eq!(fixture.log_text(), "");
}

/// Installs a larp from the repository `link` names as the window's install leaves it in the
/// fixture's data folder, and gives the settings that name and confirm it.
fn install_linked_larp(fixture: &Fixture, link: &str, version: &str) -> Settings {
    let build = builds::larp_build(link).expect("a repository link");
    let source = builds::Source::of(&build);
    let tool = format!("maker-{}", source.key());
    let package = json!({"sha256": "0".repeat(64)});
    let folder = fixture.version(&tool, version, &package, &json!("Zip"));
    let bin = folder.join("files/bin");
    fs::create_dir_all(&bin).expect("the fork's bin folder");
    fs::write(bin.join("larp.exe"), b"MZ").expect("the fork's larp.exe");
    let record = json!({
        "source": source,
        "version": version,
        "published": 1,
        "fraction": "",
        "alternate": false,
        "sha256": "0".repeat(64),
    });
    fs::write(folder.with_file_name(".installed.json"), record.to_string())
        .expect("the fork's record");
    let mut settings = sandbox_off_settings(fixture);
    settings
        .sources
        .set_larp_repository(link)
        .expect("a repository link");
    settings.confirmed_larp = Some(source);
    settings
}

/// A repository link the fixture's installed larp comes from, its version, and where its start
/// folder holds the program.
const LINKED: &str = "https://forge.example/maker/larp";
const LINKED_VERSION: &str = "v2.0.0";

fn linked_program(fixture: &Fixture) -> PathBuf {
    let build = builds::larp_build(LINKED).expect("a repository link");
    let key = builds::Source::of(&build).key();
    fixture.path(&format!(
        "data/tools/.setup/makers/{key}/{LINKED_VERSION}/bin/larp.exe"
    ))
}

/// The value of a variable in `print-start`'s output.
fn start_variable(printed: &str, name: &str) -> String {
    let prefix = format!("  {name}=");
    printed
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {name} in {printed}"))
        .to_owned()
}

#[test]
fn print_start_names_the_linked_larps_program_and_play_starts_it_without_downloading() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    fixture.write_settings(&sandbox_off_settings(&fixture));
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    let official_program = start_variable(&printed, "SIXSTAR_LARP");
    let official_files = tree(&fixture.path("data/tools/larp"));
    let official_prepared = tree(&fixture.path("data/tools/.setup/larp"));

    // print-start names the fork's program, keeps its terminal lines as they are, and starts no
    // download of the signed list's larp.
    let settings = install_linked_larp(&fixture, LINKED, LINKED_VERSION);
    fixture.write_settings(&settings);
    let before = tree(&fixture.path("data/tools"));
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    let program = linked_program(&fixture);
    assert_eq!(
        start_variable(&printed, "SIXSTAR_LARP"),
        win(&program),
        "{printed}"
    );
    assert!(!printed.contains(&official_program), "{printed}");
    assert!(!printed.contains("larp from"), "{printed}");
    assert_eq!(tree(&fixture.path("data/tools/larp")), official_files);
    assert_eq!(
        tree(&fixture.path("data/tools/.setup/larp")),
        official_prepared
    );
    let after = tree(&fixture.path("data/tools"));
    let added: Vec<&(PathBuf, bool, u64)> = after
        .iter()
        .filter(|entry| !before.contains(entry))
        .collect();
    let makers = fixture.path("data/tools/.setup/makers");
    assert!(
        added.iter().all(|(path, _, _)| path.starts_with(&makers)),
        "{added:?}"
    );

    // Without the link, the official larp's program is named and the fork is not.
    fixture.write_settings(&sandbox_off_settings(&fixture));
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(start_variable(&printed, "SIXSTAR_LARP"), official_program);
    assert!(!printed.contains(&win(&program)), "{printed}");

    // --play, called as Steam calls it, starts the fork's program, writes the link and version
    // into the run log, gives it a shader cache of its own, and leaves the official larp's
    // version record as it was.
    fixture.write_settings(&settings);
    let steam = [
        ("SteamAppId", "1"),
        ("STEAM_COMPAT_DATA_PATH", "/opt/steam/prefix"),
        ("SteamPath", "/opt/steam"),
    ];
    let (code, _stdout, said) = run_with(&fixture, &["--play"], &steam);
    assert_eq!(code, Some(0), "{said}");
    let log = fixture.latest_log_text();
    assert!(
        log.starts_with("sixstar: larp from https://forge.example/maker/larp, version v2.0.0\n"),
        "{log}"
    );
    let game = environment(&log);
    assert_eq!(game.get("SIXSTAR_LARP"), Some(&win(&program)), "{log}");
    assert_eq!(
        game.get("LARP_CACHE_DIR"),
        Some(&win(&fixture.path(
            "data/game/cache/build-6c6172702d3634626539376533313363626163393030356139623730353461366462346231"
        ))),
        "{log}"
    );
    assert_eq!(
        game.get("LARP_DATA_DIR"),
        Some(&win(&fixture.path("data/game/data"))),
        "{log}"
    );
    let record: Value = serde_json::from_slice(
        &fs::read(fixture.path("home/.config/sixstar/updates.json")).expect("the versions kept"),
    )
    .expect("the record as JSON");
    assert!(record["larp"]["in_use"].is_null(), "{record}");
    assert!(record["proton"]["in_use"].is_object(), "{record}");
    assert_eq!(tree(&fixture.path("data/tools/larp")), official_files);
    assert_eq!(
        tree(&fixture.path("data/tools/.setup/larp")),
        official_prepared
    );

    // The signed list's larp is not needed at all: with its files gone, the fork still starts
    // and its files are not downloaded again.
    fs::remove_dir_all(fixture.path("data/tools/larp")).expect("remove the official larp");
    fs::remove_dir_all(fixture.path("data/tools/.setup/larp")).expect("remove its links");
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(start_variable(&printed, "SIXSTAR_LARP"), win(&program));
    let (code, _stdout, said) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert!(
        fixture
            .latest_log_text()
            .starts_with("sixstar: larp from https://forge.example/maker/larp, version v2.0.0\n")
    );
    assert!(!fixture.path("data/tools/larp").exists());

    // The official larp starts as it did, with nothing added to its run log.
    let official = Fixture::new();
    official.set_up(PLAY_GAME);
    official.write_settings(&sandbox_off_settings(&official));
    let (code, printed, said) = run_with(&official, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    let official_start = start_variable(&printed, "SIXSTAR_LARP");
    let (code, _stdout, said) = run_with(&official, &["--play"], &[]);
    assert_eq!(code, Some(0), "{said}");
    let log = official.latest_log_text();
    assert!(!log.contains("larp from"), "{log}");
    let game = environment(&log);
    assert_eq!(game.get("SIXSTAR_LARP"), Some(&official_start), "{log}");
    assert_eq!(
        game.get("LARP_CACHE_DIR"),
        Some(&win(&official.path("data/game/cache/larp"))),
        "{log}"
    );
}

#[test]
fn a_linked_larp_that_is_not_installed_refuses_and_a_bad_link_starts_the_official_larp() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    fixture.write_settings(&sandbox_off_settings(&fixture));
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    let official_program = start_variable(&printed, "SIXSTAR_LARP");

    let mut settings = sandbox_off_settings(&fixture);
    settings
        .sources
        .set_larp_repository(LINKED)
        .expect("a repository link");
    fixture.write_settings(&settings);
    let before = tree(&fixture.data());
    let expected = "sixstar: the game is not set up: the larp from https://forge.example/maker/larp \
                    is not installed yet; get it in SixStar's window\n";
    for argument in ["--play", "print-start"] {
        let (code, printed, said) = run_with(&fixture, &[argument], &[]);
        assert_eq!((code, printed.as_str()), (Some(2), ""), "{argument}");
        assert_eq!(said, expected, "{argument}");
        assert_eq!(tree(&fixture.data()), before, "{argument}");
    }

    // A link typed with `/releases` at its end names no repository: the official larp starts and
    // nothing is asked of the link.
    let link = sandbox_off_settings(&fixture);
    let mut stored = serde_json::to_value(&link).expect("the settings as JSON");
    stored["sources"] = json!({"larp_repository": "https://forge.example/maker/larp/releases"});
    fs::write(
        fixture.path("home/.config/sixstar/settings.json"),
        stored.to_string(),
    )
    .expect("write the stored link");
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(start_variable(&printed, "SIXSTAR_LARP"), official_program);

    // A settings file from before the sources setting starts the official larp too.
    let old = sandbox_off_settings(&fixture);
    let mut stored = serde_json::to_value(&old).expect("the settings as JSON");
    stored["version"] = json!(1);
    stored
        .as_object_mut()
        .expect("the settings by name")
        .remove("sources");
    assert!(stored.get("sources").is_none());
    fs::write(
        fixture.path("home/.config/sixstar/settings.json"),
        stored.to_string(),
    )
    .expect("write the older settings");
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(start_variable(&printed, "SIXSTAR_LARP"), official_program);
}

/// The start's files and the save set name the linked larp's build the same way, so `--play` can
/// protect the saves and record what was played; no graphics card is needed for it.
#[test]
fn the_linked_larp_and_its_saves_name_the_same_build() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let settings = install_linked_larp(&fixture, LINKED, LINKED_VERSION);
    fixture.write_settings(&settings);
    let config = fixture.path("home/.config/sixstar");
    let updates = Updates::start(Lists::open(&config), &config, None, false, |_| {})
        .expect("the update thread");
    let files = builds::start_files(&updates, None, &settings, &fixture.data())
        .expect("the link's larp in larp's place");
    let mut state = State::open(fixture.folders()).expect("open the state");
    let data = state.judge().expect("the data folder");
    let saves = Saves::open(data, state.settings()).expect("the saves");
    let build = sixstar::engine::saves::Build::chosen(&files, &updates);
    assert_eq!(
        build,
        sixstar::engine::saves::Build {
            id: Some("larp-64be97e313cbac9005a9b7054a6db4b1".to_owned()),
            name: "larp".to_owned(),
            version: LINKED_VERSION.to_owned(),
            repository: None,
        }
    );
    assert!(!saves.is_private());
    assert_eq!(saves.root(), fixture.path("data/game/data"));
    saves.check().expect("the saves are open");
    let session = saves
        .before(&build, false)
        .expect("the start's build and its saves agree");
    session.started().expect("the version played is recorded");
    drop(session);
    let played = fixture.path("data/save-store/00000000/played/shared");
    let record = played
        .join("build-6c6172702d3634626539376533313363626163393030356139623730353461366462346231");
    assert!(record.is_file());
    assert!(!played.join("larp").exists());
}

/// The files of the built-in list as `--play` reads them.
fn start_files(fixture: &Fixture) -> Files {
    let config = fixture.path("home/.config/sixstar");
    let updates = Updates::start(Lists::open(&config), &config, None, false, |_| {})
        .expect("the update thread");
    Files::for_start(&updates, None, &Proton::tested(), &Sources::default())
        .expect("the files of the list")
}

/// `--play`, `print-start` and `bench` with each choice of game paths and a data folder at, in or
/// around each chosen path: none of them writes anything there, until both paths are chosen and the
/// data folder is judged apart from both.
#[test]
fn no_command_writes_into_a_data_folder_before_it_is_judged_against_both_game_paths() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let game = fixture.path("disk/Game Folder");
    let exe = game.join("game.exe");
    let loose = fixture.path("disk/loose/game.exe");
    fs::create_dir_all(fixture.path("disk/loose")).expect("make the loose exe's folder");
    fs::write(&loose, b"MZ").expect("write the loose exe");
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let commands: [&[&str]; 3] = [
        &["--play"],
        &["print-start"],
        &["bench", "--route", route, "--sandbox-off", "--seconds", "1"],
    ];
    let places = [
        ("at the game folder", game.clone(), Some(&exe)),
        ("inside the game folder", game.join("data"), Some(&exe)),
        ("around the game folder", fixture.path("disk"), Some(&exe)),
        ("at the exe", loose.clone(), Some(&loose)),
        ("inside the exe's place", loose.join("data"), Some(&loose)),
        ("around the exe", fixture.path("disk/loose"), Some(&loose)),
    ];
    for arguments in commands {
        for (place, data, place_exe) in &places {
            for (slots, folder, chosen_exe) in [
                ("none", None, None),
                ("the folder alone", Some(&game), None),
                ("the exe alone", None, *place_exe),
                ("both", Some(&game), *place_exe),
            ] {
                let mut settings = sandbox_off_settings(&fixture);
                settings.data_folder = Some(data.clone());
                settings.game_folder = folder.cloned();
                settings.game_exe = chosen_exe.cloned();
                fixture.write_settings(&settings);
                let before = tree(&fixture.path("disk"));
                let (code, said) = run(&fixture, arguments);
                let case = format!("{arguments:?} with {slots}, the data folder {place}");
                assert_eq!(code, Some(2), "{case}: {said}");
                assert!(
                    said.contains("choose the game's folder and exe")
                        || said.contains("the game is not set up")
                        || said.contains("the data folder"),
                    "{case}: {said}"
                );
                assert_eq!(tree(&fixture.path("disk")), before, "{case}: {said}");
            }
        }
    }

    // Both chosen and the data folder apart from both: it is judged and claimed.
    fixture.write_settings(&sandbox_off_settings(&fixture));
    let (code, printed, said) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert!(printed.starts_with("program: "), "{printed}");
    assert!(fixture.data().join("instance.lock").exists());
}

/// C3-p: with a set-up data folder at, in or around a game path, no command writes into it and
/// each reaches the judgement of the data folder, not just the space check, before starting.
#[test]
fn no_command_writes_into_a_set_up_data_folder_before_it_is_judged() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let game = fixture.path("disk/Game Folder");
    let exe = game.join("game.exe");
    let loose = fixture.path("disk/loose/game.exe");
    fs::create_dir_all(fixture.path("disk/loose")).expect("make the loose exe's folder");
    fs::write(&loose, b"MZ").expect("write the loose exe");
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let commands: [&[&str]; 3] = [
        &["--play"],
        &["print-start"],
        &["bench", "--route", route, "--sandbox-off", "--seconds", "1"],
    ];
    let places = [
        ("at the game folder", game.clone(), Some(&exe)),
        ("inside the game folder", game.join("data"), Some(&exe)),
        ("around the game folder", fixture.path("disk"), Some(&exe)),
        ("at the exe", loose.clone(), Some(&loose)),
        ("inside the exe's place", loose.join("data"), Some(&loose)),
        ("around the exe", fixture.path("disk/loose"), Some(&loose)),
    ];
    for arguments in commands {
        for (place, data, place_exe) in &places {
            for (slots, folder, chosen_exe) in [
                ("none", None, None),
                ("the folder alone", Some(&game), None),
                ("the exe alone", None, *place_exe),
                ("both", Some(&game), *place_exe),
            ] {
                let copied = data != &loose && !data.starts_with(&loose);
                let made = copied && !data.exists();
                if copied {
                    copy_into(&fixture.data(), data);
                }
                let mut settings = sandbox_off_settings(&fixture);
                settings.data_folder = Some(data.clone());
                settings.game_folder = folder.cloned();
                settings.game_exe = chosen_exe.cloned();
                fixture.write_settings(&settings);
                let before = tree(&fixture.path("disk"));
                let (code, said) = run(&fixture, arguments);
                let case = format!("{arguments:?} with {slots}, the data folder {place}");
                assert_eq!(code, Some(2), "{case}: {said}");
                assert!(
                    said.contains("the data folder")
                        || said.contains("choose the game's folder and exe"),
                    "{case}: {said}"
                );
                assert!(!said.contains("not set up"), "{case}: {said}");
                assert_eq!(tree(&fixture.path("disk")), before, "{case}: {said}");
                if copied {
                    for name in ["game", "logs", "tools"] {
                        let copied = data.join(name);
                        if copied.exists() {
                            fs::remove_dir_all(&copied).expect("take the copied folder away");
                        }
                    }
                    if made {
                        let _removed = fs::remove_dir(data);
                    }
                }
            }
        }
    }
}

/// C3-a, C24: a partly complete data folder counts only the packages still missing.
#[test]
fn a_partly_complete_data_folder_counts_only_what_is_missing() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let files = start_files(&fixture);
    assert_eq!(setup::space_needed(&fixture.data(), &files), 0);
    assert_eq!(setup::still_to_download(&fixture.data(), &files), 0);
    let partial = fixture.path("partial");
    let sdl3 = partial.join("tools/sdl3/3.4.22");
    fs::create_dir_all(&sdl3).expect("make the version's folder");
    fs::copy(
        fixture.data().join("tools/sdl3/3.4.22/record.json"),
        sdl3.join("record.json"),
    )
    .expect("copy the record");
    assert_eq!(
        setup::space_needed(&partial, &files),
        5_477_055_997 - 6 * 1_168_379
    );
    assert_eq!(
        setup::still_to_download(&partial, &files),
        919_963_378 - 1_168_379
    );
}

/// Every file of the person's config folder, with its bytes.
fn config(fixture: &Fixture) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(fixture.path("home/.config/sixstar"))
        .expect("read the config folder")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let bytes = fs::read(entry.path()).unwrap_or_default();
            (entry.file_name().to_string_lossy().into_owned(), bytes)
        })
        .collect();
    files.sort();
    files
}

/// The benchmark uses a custom data folder only after normal play has recorded it: a new, an
/// empty and an unrecorded populated folder (one with a lock file too) are refused for lack of
/// prior use before a graphics or missing-download refusal, before anything is claimed or written
/// there, and the settings file stays byte for byte.
#[test]
fn bench_refuses_a_chosen_data_folder_normal_play_never_used() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let new = fixture.path("custom-new");
    let empty = fixture.path("custom-empty");
    let populated = fixture.path("custom-populated");
    let mut settings = sandbox_off_settings(&fixture);
    let not_used = |path: &Path| {
        format!(
            "sixstar: the data folder {} has not been used for normal play: use the folder for \
             normal play first\n",
            path.display()
        )
    };

    settings.data_folder = Some(new.clone());
    fixture.write_settings(&settings);
    let before = config(&fixture);
    let (code, stdout, said) =
        run_with(&fixture, &["bench", "--route", route, "--sandbox-off"], &[]);
    assert_eq!((code, stdout), (Some(2), String::new()), "{said}");
    assert_eq!(said, not_used(&new));
    assert_eq!(config(&fixture), before);
    assert!(!new.exists(), "the benchmark made a new chosen data folder");

    fs::create_dir_all(&empty).expect("make the empty folder");
    settings.data_folder = Some(empty.clone());
    fixture.write_settings(&settings);
    let before = config(&fixture);
    let (code, stdout, said) =
        run_with(&fixture, &["bench", "--route", route, "--sandbox-off"], &[]);
    assert_eq!((code, stdout), (Some(2), String::new()), "{said}");
    assert_eq!(said, not_used(&empty));
    assert_eq!(config(&fixture), before);
    assert!(
        fs::read_dir(&empty)
            .expect("list the empty folder")
            .next()
            .is_none(),
        "{:?}",
        tree(&empty)
    );

    copy_into(&fixture.data(), &populated);
    fs::write(populated.join("instance.lock"), "").expect("leave a lock file in the copy");
    settings.data_folder = Some(populated.clone());
    fixture.write_settings(&settings);
    let before = config(&fixture);
    let before_tree = tree(&populated);
    let (code, stdout, said) =
        run_with(&fixture, &["bench", "--route", route, "--sandbox-off"], &[]);
    assert_eq!((code, stdout), (Some(2), String::new()), "{said}");
    assert_eq!(said, not_used(&populated));
    assert_eq!(config(&fixture), before);
    assert_eq!(tree(&populated), before_tree);
}

/// A chosen folder normal play recorded: once it is gone, the benchmark keeps the existing
/// missing-drive refusal before the prior-use refusal and the graphics or missing-download checks,
/// prints nothing and makes nothing anew; the settings file stays as it was.
#[test]
fn bench_refuses_a_recorded_data_folder_that_is_gone_with_the_missing_drive_reason() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let chosen = fixture.path("custom-used");
    copy_into(&fixture.data(), &chosen);
    let mut settings = sandbox_off_settings(&fixture);
    settings.data_folder = Some(chosen.clone());
    fixture.record_used_folder(&settings);
    fs::remove_dir_all(&chosen).expect("take the folder away");
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let before = config(&fixture);
    let (code, stdout, said) =
        run_with(&fixture, &["bench", "--route", route, "--sandbox-off"], &[]);
    assert_eq!((code, stdout), (Some(2), String::new()), "{said}");
    assert_eq!(
        said,
        format!(
            "sixstar: cannot use the data folder {}: the data folder used before is empty or \
             gone: its drive may not be there\n",
            chosen.display()
        )
    );
    assert_eq!(config(&fixture), before);
    assert!(!chosen.exists(), "the benchmark made the gone folder anew");
}

/// The bench's own changes stay in memory: the preset and the sandbox switch reach the start that
/// a data folder without its files refuses, an unreadable settings file stays where it is, and a
/// route or preset the bench cannot use starts nothing.
#[test]
fn bench_changes_none_of_the_persons_settings_and_refuses_what_it_cannot_use() {
    let fixture = Fixture::new();
    let settings = fixture.path("home/.config/sixstar/settings.json");
    fs::write(&settings, "{\"hdr\": true}\n").expect("write the settings");
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let empty = fixture.path("empty.txt");
    fs::write(&empty, "# nothing\n\n").expect("write the empty route");
    let missing = fixture.path("missing.txt");
    let path = |path: &Path| path.to_str().expect("Unicode").to_owned();
    let (route, empty, missing) = (path(&route), path(&empty), path(&missing));
    let before = config(&fixture);
    for (command, said) in [
        (
            vec![
                "bench",
                "--route",
                &route,
                "--sandbox-off",
                "--preset",
                "high",
                "--seconds",
                "120",
            ],
            "sixstar: the game is not set up: 920 MB are still to download; press Play once in \
             SixStar's window\n"
                .to_owned(),
        ),
        (
            vec!["bench", "--route", &route, "--preset", "ultra"],
            "sixstar: the signed list offers no preset \"ultra\"; it offers very-low, low, \
             balanced, high, very-high\n"
                .to_owned(),
        ),
        (
            vec!["bench", "--route", &missing],
            format!(
                "sixstar: the route {missing} cannot be used: No such file or directory (os error \
                 2)\n"
            ),
        ),
        (
            vec!["bench", "--route", &empty],
            format!("sixstar: the route {empty} cannot be used: it holds no step\n"),
        ),
    ] {
        assert_eq!(run(&fixture, &command), (Some(2), said), "{command:?}");
        assert_eq!(config(&fixture), before, "{command:?}");
    }

    fs::write(&settings, "{not settings").expect("spoil the settings");
    let before = config(&fixture);
    let (code, said) = run(&fixture, &["bench", "--route", &route, "--sandbox-off"]);
    assert_eq!(code, Some(2), "{said}");
    assert!(
        said.starts_with("sixstar: the settings file does not hold settings: ")
            && said.ends_with("; open SixStar's window once first\n"),
        "{said}"
    );
    assert_eq!(config(&fixture), before);
    assert!(!launch::is_running(&fixture.data()).expect("ask the lock"));
    assert_eq!(fixture.log_text(), "");
}

/// A card budget the settings table does not take refuses the bench before anything starts, as a
/// preset it does not offer does; the person's settings stay as they were.
#[test]
fn a_card_budget_larp_does_not_take_refuses_the_bench_before_anything_starts() {
    let fixture = Fixture::new();
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode").to_owned();
    let before = config(&fixture);
    for budget in ["0", "05", "abc", "1_048_577", "default"] {
        let (code, stdout, said) = run_with(
            &fixture,
            &["bench", "--route", &route, "--card-budget", budget],
            &[],
        );
        assert_eq!((code, stdout), (Some(2), String::new()), "{budget}: {said}");
        assert_eq!(
            said,
            format!(
                "sixstar: the card budget cannot be used: the setting --card-budget does not take \
                 the value \"{budget}\"\n"
            )
        );
    }
    assert_eq!(config(&fixture), before);
    assert!(!launch::is_running(&fixture.data()).expect("ask the lock"));
    assert_eq!(fixture.log_text(), "");
}

/// The bench prints the computer it ran on and the card budget it was given, after larp's figures
/// and the game's; the budget reaches larp for that run alone, and the settings file stays as it
/// was.
#[test]
#[ignore = "needs a graphics card the check finds: run it by name"]
fn bench_prints_its_machine_and_card_budget_and_the_budget_reaches_larp_for_that_run_alone() {
    let fixture = Fixture::new();
    fixture.set_up(&world_with_batch());
    fixture.write_settings(&sandbox_off_settings(&fixture));
    let before = config(&fixture);
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode").to_owned();
    let (code, stdout, stderr) = run_with(
        &fixture,
        &[
            "bench",
            "--route",
            &route,
            "--card-budget",
            "13500",
            "--seconds",
            "1",
        ],
        &[],
    );
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    let at = |start: &str| {
        lines
            .iter()
            .position(|line| line.starts_with(start))
            .unwrap_or_else(|| panic!("{start}: not in {stdout}"))
    };
    for (figure, after) in [
        ("video memory: ", "measured: "),
        ("ram: ", "video memory: "),
        ("processor load: ", "ram: "),
        ("machine: ", "processor load: "),
        ("card budget: 13500 MiB", "machine: "),
    ] {
        assert!(
            at(figure) > at(after),
            "{figure} comes before {after}:\n{stdout}"
        );
    }
    let machine = lines[at("machine: ")];
    assert!(
        machine.contains(" MiB of video memory")
            && machine.contains(" MiB of RAM")
            && machine.contains(" threads"),
        "{machine}"
    );
    let log = fixture.latest_log_text();
    assert!(log.contains("\"--card-budget\" \"13500\""), "{log}");
    assert_eq!(config(&fixture), before);
    // The next start without the bench names no budget.
    fixture.remove_latest_log();
    let (code, printed, stderr) = run_with(&fixture, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(!printed.contains("--card-budget"), "{printed}");
}

/// larp's lines of a game in the world, its environment first, left running for the bench to stop.
const WORLD: &str = "\
env | sort
cat <<'LINES'
2026-12-31T23:59:58.000000Z  INFO larp_gpu::host: 25.0 fps, 16.0 ms/frame (0.2 ms preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 500 draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions; the card about 50% busy
2027-01-01T00:00:03.000000Z  INFO larp_gpu::host: 60.0 fps, 16.0 ms/frame (0.2 ms preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 700 draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions; the card about 50% busy
LINES
sleep 1000
";

/// The game in the world, the batch umu was given in place of its environment.
fn world_with_batch() -> String {
    let lines = WORLD
        .strip_prefix("env | sort\n")
        .expect("the environment comes first");
    format!("cat sixstar-start.cmd\n{lines}")
}

/// The environment of a game that runs and ends normally, its own variables printed.
const PLAY_GAME: &str = "env | sort; echo '[larp exited with code 0]'";

/// The variables the sandbox itself sets in a game: its layout and its sound bridge.
const SANDBOX_OWN: [&str; 7] = [
    "HOME",
    "LOGNAME",
    "PATH",
    "PULSE_SERVER",
    "USER",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
];

/// The variables only a game without the sandbox has, for its window and session.
const DESKTOP_ONLY: [&str; 3] = ["DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS"];

fn pairs(environment: &[(String, String)]) -> Vec<(&str, &str)> {
    environment
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// `--play` keeps the versions it started once the game has started, and never before: a start
/// that is refused, and `print-start` and `bench`, leave no record.
#[test]
fn play_records_the_start_once_the_game_has_started_and_print_start_and_bench_never_do() {
    // A game that ends normally: --play records what it started.
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    fixture.write_settings(&sandbox_off_settings(&fixture));
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let record: Value = serde_json::from_slice(
        &fs::read(fixture.path("home/.config/sixstar/updates.json")).expect("the versions kept"),
    )
    .expect("the record as JSON");
    for part in ["larp", "proton"] {
        assert_eq!(
            record[part]["in_use"]["list"].as_str(),
            Some(BUILT_IN),
            "{part}"
        );
        assert_eq!(
            record[part]["in_use"]["signature"].as_str(),
            Some(""),
            "{part}"
        );
        assert!(record[part]["trying"].is_null(), "{part}");
    }
    assert!(record["checked_at"].is_null());

    // A game that dies in its first moment still started.
    let dies = Fixture::new();
    dies.set_up("exit 1");
    dies.write_settings(&sandbox_off_settings(&dies));
    let (code, _stdout, _stderr) = run_with(&dies, &["--play"], &[]);
    assert_eq!(code, Some(1));
    assert!(dies.path("home/.config/sixstar/updates.json").exists());

    // A refused start records nothing.
    let refused = Fixture::new();
    refused.set_up(PLAY_GAME);
    let mut settings = sandbox_off_settings(&refused);
    settings.game_folder = None;
    settings.game_exe = None;
    refused.write_settings(&settings);
    let (code, _stdout, said) = run_with(&refused, &["--play"], &[]);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("choose the game's folder and exe"), "{said}");
    assert!(!refused.path("home/.config/sixstar/updates.json").exists());

    // print-start and bench start nothing for the person.
    let printing = Fixture::new();
    printing.set_up(PLAY_GAME);
    printing.write_settings(&sandbox_off_settings(&printing));
    let (code, printed, said) = run_with(&printing, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{said}");
    assert!(printed.starts_with("program: "), "{printed}");
    assert!(!printing.path("home/.config/sixstar/updates.json").exists());

    let benching = Fixture::new();
    benching.set_up(WORLD);
    benching.write_settings(&sandbox_off_settings(&benching));
    let route = benching.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let (code, stdout, said) = run_with(
        &benching,
        &["bench", "--route", route, "--sandbox-off", "--seconds", "1"],
        &[],
    );
    assert_eq!(code, Some(0), "{stdout}{said}");
    assert!(!benching.path("home/.config/sixstar/updates.json").exists());
}

/// Without the sandbox the game gets the desktop's variables and SixStar's own settings, never
/// the launcher's other variables: a switch means the same with and without the sandbox.
#[test]
fn play_without_sandbox_gets_sixstars_variables_and_the_desktops_not_the_launchers() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let mut settings = sandbox_off_settings(&fixture);
    settings
        .extra_variables
        .insert("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned());
    settings
        .profile_switches
        .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
    settings.hdr = false;
    fixture.write_settings(&settings);
    let launcher = launcher_environment(&fixture);
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &pairs(&launcher));
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let game = environment(&fixture.latest_log_text());
    for name in [
        "PROTON_ENABLE_HDR",
        "VK_ICD_FILENAMES",
        "LARP_INPUT_SCRIPT",
        "DXVK_HUD",
        "SteamPath",
        "SteamAppId",
        "STEAM_COMPAT_DATA_PATH",
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
    ] {
        assert!(!game.contains_key(name), "{name} crossed");
    }
    let home = fixture.path("home");
    let runtime = fixture.path("run");
    for (name, value) in [
        ("WAYLANDDRV_RAWINPUT", "1".to_owned()),
        ("GAMEID", "umu-default".to_owned()),
        (
            "WINEPREFIX",
            fixture.path("data/game/prefix").display().to_string(),
        ),
        ("PROTON_ENABLE_WAYLAND", "1".to_owned()),
        ("HOME", home.display().to_string()),
        ("XDG_RUNTIME_DIR", runtime.display().to_string()),
        ("USER", "person".to_owned()),
        ("LOGNAME", "person".to_owned()),
        ("DISPLAY", ":77".to_owned()),
        ("XAUTHORITY", "/run/user/1000/xauth".to_owned()),
        ("WAYLAND_DISPLAY", "wayland-0".to_owned()),
        (
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/run/user/1000/bus".to_owned(),
        ),
        ("PULSE_SERVER", "unix:/opt/pulse/native".to_owned()),
        ("LANG", "de_DE.UTF-8".to_owned()),
        ("LC_TIME", "de_DE.UTF-8".to_owned()),
        ("TZ", ":Europe/Berlin".to_owned()),
    ] {
        assert_eq!(game.get(name), Some(&value), "{name}");
    }
    assert_eq!(game.get("LARP_FRAME_RATE"), None, "the cap goes by file");
    assert!(
        fs::read_to_string(fixture.path("data/game/data/00000000/settings.ini"))
            .expect("read settings.ini")
            .contains("frame_rate = 40\n")
    );

    // The HDR switch on gives the game HDR, though the launcher's own environment says nothing
    // about it.
    settings.hdr = true;
    fixture.write_settings(&settings);
    let without_launcher_hdr: Vec<(String, String)> = launcher
        .into_iter()
        .filter(|(name, _)| name != "PROTON_ENABLE_HDR")
        .collect();
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &pairs(&without_launcher_hdr));
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let game = environment(&fixture.latest_log_text());
    for name in ["PROTON_ENABLE_HDR", "DXVK_HDR", "LARP_HDR"] {
        assert_eq!(game.get(name).map(String::as_str), Some("1"), "{name}");
    }
}

/// The bench's two sides, with the sandbox and without it, get the same variables apart from the
/// sandbox's own and the desktop's, and neither gets a variable of the launcher's that is on no
/// list of SixStar's.
#[test]
fn bench_with_and_without_the_sandbox_differs_only_by_the_sandbox() {
    let fixture = Fixture::new();
    fixture.set_up(WORLD);
    let mut settings = sandbox_off_settings(&fixture);
    settings.sandbox_off = false;
    settings
        .extra_variables
        .insert("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned());
    settings
        .profile_switches
        .insert("LARP_FRAME_RATE".to_owned(), "40".to_owned());
    fixture.write_settings(&settings);
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode").to_owned();
    let launcher = launcher_environment(&fixture);
    let launcher_pairs = pairs(&launcher);
    let mut logs = Vec::new();
    for sandbox_off in [false, true] {
        let mut arguments = vec![
            "bench",
            "--route",
            route.as_str(),
            "--preset",
            "low",
            "--seconds",
            "1",
        ];
        if sandbox_off {
            arguments.push("--sandbox-off");
        }
        let (code, stdout, stderr) = run_with(&fixture, &arguments, &launcher_pairs);
        assert_eq!(
            code,
            Some(0),
            "sandbox off: {sandbox_off}\n{stdout}{stderr}"
        );
        logs.push(environment(&fixture.latest_log_text()));
        fixture.remove_latest_log();
    }
    let [on, off] = logs.as_slice() else {
        unreachable!("two logs")
    };
    assert!(
        !fixture.path("home/.config/sixstar/updates.json").exists(),
        "a bench recorded a start"
    );
    for name in [
        "VK_ICD_FILENAMES",
        "DXVK_HUD",
        "PROTON_ENABLE_HDR",
        "SteamPath",
        "SteamAppId",
        "STEAM_COMPAT_DATA_PATH",
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
    ] {
        assert!(!on.contains_key(name), "{name} crossed into the sandbox");
        assert!(
            !off.contains_key(name),
            "{name} crossed without the sandbox"
        );
    }
    let route_windows = win(&fixture.path("data/game/sixstar-route.txt"));
    assert_eq!(
        on.get("LARP_INPUT_SCRIPT"),
        Some(&route_windows),
        "the sandbox's route"
    );
    assert_eq!(
        off.get("LARP_INPUT_SCRIPT"),
        Some(&route_windows),
        "the route without the sandbox"
    );
    let shared = |variables: &BTreeMap<String, String>| {
        variables
            .iter()
            .filter(|(name, _)| {
                !SANDBOX_OWN.contains(&name.as_str())
                    && !DESKTOP_ONLY.contains(&name.as_str())
                    && name.as_str() != "SIXSTAR_RUN"
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(
        shared(off),
        shared(on),
        "the two sides differ beyond the sandbox"
    );
    for (name, value) in [
        ("WAYLANDDRV_RAWINPUT", "1"),
        ("GAMEID", "umu-default"),
        ("PROTON_ENABLE_WAYLAND", "1"),
        ("VKD3D_CONFIG", "pipeline_library_app_cache"),
        ("LANG", "de_DE.UTF-8"),
        ("LC_TIME", "de_DE.UTF-8"),
        ("TZ", ":Europe/Berlin"),
    ] {
        assert_eq!(on.get(name).map(String::as_str), Some(value), "on: {name}");
        assert_eq!(
            off.get(name).map(String::as_str),
            Some(value),
            "off: {name}"
        );
    }
    // The sandbox's own variables on its side.
    let user = rustix::process::getuid().as_raw();
    assert_eq!(
        on.get("HOME").map(String::as_str),
        fixture.path("data/game/home").to_str()
    );
    assert_eq!(
        on.get("PATH").map(String::as_str),
        Some("/usr/local/bin:/usr/bin:/bin")
    );
    assert_eq!(on.get("USER").map(String::as_str), Some("player"));
    assert_eq!(on.get("LOGNAME").map(String::as_str), Some("player"));
    assert_eq!(
        on.get("WAYLAND_DISPLAY").map(String::as_str),
        Some("wayland-0")
    );
    let sandbox_runtime = format!("/run/user/{user}");
    assert_eq!(
        on.get("XDG_RUNTIME_DIR").map(String::as_str),
        Some(sandbox_runtime.as_str())
    );
    let pulse = format!("unix:{sandbox_runtime}/pulse/native");
    assert_eq!(
        on.get("PULSE_SERVER").map(String::as_str),
        Some(pulse.as_str())
    );
    // The desktop's own on the side without the sandbox.
    let home = fixture.path("home");
    let runtime = fixture.path("run");
    for (name, value) in [
        ("HOME", home.display().to_string()),
        ("PATH", "/usr/bin:/bin".to_owned()),
        ("USER", "person".to_owned()),
        ("LOGNAME", "person".to_owned()),
        ("WAYLAND_DISPLAY", "wayland-0".to_owned()),
        ("XDG_RUNTIME_DIR", runtime.display().to_string()),
        ("DISPLAY", ":77".to_owned()),
        ("XAUTHORITY", "/run/user/1000/xauth".to_owned()),
        (
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/run/user/1000/bus".to_owned(),
        ),
        ("PULSE_SERVER", "unix:/opt/pulse/native".to_owned()),
    ] {
        assert_eq!(off.get(name), Some(&value), "off: {name}");
    }
    for name in DESKTOP_ONLY {
        assert!(!on.contains_key(name), "{name} crossed into the sandbox");
    }
    assert!(
        off.get("SIXSTAR_RUN")
            .is_some_and(|value| !value.is_empty())
    );
    let settings_file =
        fs::read_to_string(fixture.path("data/game/data/00000000/settings.ini")).expect("settings");
    assert!(
        settings_file.contains("resolution = 1920x1080\n"),
        "{settings_file}"
    );
    assert!(
        settings_file.contains("frame_rate = 40\n"),
        "{settings_file}"
    );
    let menu = fs::read_to_string(fixture.path("data/game/data/00000000/menu_style.ini"))
        .expect("menu_style.ini");
    assert!(menu.contains("display_mode = borderless\n"), "{menu}");
}

/// PA1-d: `--play` records each run with its build and preset; a run without larp's frames stays
/// out of the sessions, and a later opening counts it no second time.
#[test]
fn play_records_each_run_in_the_history_with_its_build_and_preset() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let mut settings = sandbox_off_settings(&fixture);
    settings.profile = Profile::named("high".to_owned());
    fixture.write_settings(&settings);
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let mut settings = sandbox_off_settings(&fixture);
    settings.profile = Profile::named("low".to_owned());
    fixture.write_settings(&settings);
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");

    let list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    let version = list["larp"]
        .as_array()
        .expect("larps")
        .iter()
        .find(|larp| larp["system"] == "linux")
        .and_then(|larp| larp["version"].as_str())
        .expect("a Linux larp version")
        .to_owned();
    let record = history::Record::open(&fixture.data()).expect("open the history");
    assert_eq!(record.runs().len(), 2);
    for (run, (id, name)) in record.runs().iter().zip([("high", "High"), ("low", "Low")]) {
        assert_eq!(run.build.name, "larp");
        assert_eq!(run.build.version, version, "the build's version");
        assert!(run.build.id.is_none());
        assert_eq!(
            run.preset,
            Some(history::PresetInfo {
                id: Some(id.to_owned()),
                name: name.to_owned(),
            })
        );
        assert_eq!(run.ending, history::Ending::ByItself);
        assert_eq!(run.average, None);
        assert_eq!(run.lowest, None);
        assert_eq!(run.video_memory, None);
    }
    let total: u64 = record.runs().iter().map(|run| run.length).sum();
    assert_eq!(record.total(), total);
    assert_eq!(
        record.sessions().count(),
        0,
        "no larp frames to make a session"
    );
    let again = history::Record::open(&fixture.data()).expect("open again");
    assert_eq!(again.runs().len(), 2);
    assert_eq!(again.total(), total);
}
