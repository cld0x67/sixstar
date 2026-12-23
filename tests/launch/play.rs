//! `sixstar --play` and `sixstar print-start` as Lutris, Steam and a terminal call them, and the
//! hidden `sixstar bench`, with the folders of a person of the test's own.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use sixstar::engine::launch;
use sixstar::engine::list::Lists;
use sixstar::engine::setup::{self, Files};
use sixstar::engine::state::{Profile, Proton, Sources, State};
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

/// G-keep: a game's change to `gamma` and `frame_rate` is left alone by a second start through
/// `--play`; Keep returns the person's changes to save and asks nothing after they are saved;
/// Restore writes SixStar's values back; an unchanged run finds nothing to ask.
#[test]
fn g_keep_a_games_changes_survive_play_and_keep_and_restore_settle_them() {
    use sixstar::engine::list::{Lists, Setting};
    use sixstar::engine::preset::{Card as PresetCard, Computer, Launch};

    const CHANGING: &str = "printf 'gamma = 10\\nframe_rate = 60\\n' >> data/00000000/settings.ini; \
                             echo '[larp exited with code 0]'";
    let fixture = Fixture::new();
    fixture.set_up(CHANGING);
    let mut settings = sandbox_off_settings(&fixture);
    settings.profile = Profile::named("balanced".to_owned());
    fixture.write_settings(&settings);
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let settings_file = fixture.path("data/game/data/00000000/settings.ini");
    let changed = fs::read_to_string(&settings_file).expect("read settings.ini");
    assert!(changed.contains("frame_rate = 30\n"), "{changed}");
    assert!(
        changed.trim_end().ends_with("gamma = 10\nframe_rate = 60"),
        "{changed}"
    );

    // A second start through --play leaves both lines alone and gives larp no variable for them.
    fixture.set_up(PLAY_GAME);
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert_eq!(
        fs::read_to_string(&settings_file).expect("read settings.ini"),
        changed
    );
    let game = environment(&fixture.latest_log_text());
    assert_eq!(game.get("LARP_FRAME_RATE"), None);

    let lists = Lists::open(&fixture.path("home/.config/sixstar"));
    let balanced = lists
        .current()
        .presets
        .iter()
        .find(|preset| preset.id == "balanced")
        .expect("the built-in list has Balanced");
    let computer = Computer {
        card: Some(PresetCard {
            name: "a card".into(),
            maker: None,
            video_memory: None,
        }),
        ram: Some(16 << 30),
        threads: Some(8),
        display: None,
    };
    let preset = |changes: &BTreeMap<String, String>| -> Vec<Setting> {
        Launch::new(Some(balanced), &computer, changes)
            .settings
            .into_iter()
            .map(|applied| applied.setting)
            .collect()
    };
    let before = preset(&settings.profile_switches);
    let data_folder = fixture.data();
    let saves_root = fixture.path("data/game/data");
    let target = launch::graphics::Target::new(&data_folder, &saves_root, 0, &settings, &before);
    let open = target.open_changes().expect("the open changes");
    let listed: Vec<(&str, &str, &str)> = open
        .iter()
        .map(|change| (change.name, change.sixstar.as_str(), change.file.as_str()))
        .collect();
    assert_eq!(
        listed,
        [("LARP_FRAME_RATE", "30", "60"), ("gamma", "default", "10"),]
    );
    assert_eq!(open[0].key, "frame_rate");
    assert_eq!(open[0].label, "Frame-rate cap");
    assert_eq!(open[1].key, "gamma");
    assert_eq!(open[1].label, "Gamma");

    let changes = target.keep().expect("keep");
    assert_eq!(
        changes,
        BTreeMap::from([
            ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
            ("gamma".to_owned(), "10".to_owned()),
        ])
    );
    let mut saved = settings.clone();
    saved.profile_switches.extend(changes);
    fixture.write_settings(&saved);
    let after = preset(&saved.profile_switches);
    let settled = launch::graphics::Target::new(&data_folder, &saves_root, 0, &saved, &after);
    assert_eq!(settled.open_changes().expect("open"), Vec::new());
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert_eq!(settled.open_changes().expect("open"), Vec::new());

    // Restore brings SixStar's values back over the changes and asks nothing after.
    let restoring = Fixture::new();
    restoring.set_up(CHANGING);
    let mut settings = sandbox_off_settings(&restoring);
    settings.profile = Profile::named("balanced".to_owned());
    restoring.write_settings(&settings);
    let (code, stdout, stderr) = run_with(&restoring, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let preset_before = preset(&settings.profile_switches);
    let restoring_data = restoring.data();
    let restoring_saves = restoring.path("data/game/data");
    let target = launch::graphics::Target::new(
        &restoring_data,
        &restoring_saves,
        0,
        &settings,
        &preset_before,
    );
    assert_eq!(target.open_changes().expect("open").len(), 2);
    target.restore().expect("restore");
    let restored = fs::read_to_string(restoring.path("data/game/data/00000000/settings.ini"))
        .expect("read settings.ini");
    assert!(
        restored
            .trim_end()
            .ends_with("gamma = default\nframe_rate = 30"),
        "{restored}"
    );
    assert_eq!(target.open_changes().expect("open"), Vec::new());
    restoring.set_up(PLAY_GAME);
    let (code, stdout, stderr) = run_with(&restoring, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert_eq!(target.open_changes().expect("open"), Vec::new());
}

/// The bench refuses while the files hold changes from the game, because it would measure the
/// wrong picture, and changes nothing.
#[test]
fn bench_refuses_while_the_files_hold_changes_from_the_game() {
    let fixture = Fixture::new();
    fixture.set_up(PLAY_GAME);
    let mut settings = sandbox_off_settings(&fixture);
    settings.profile = Profile::named("balanced".to_owned());
    fixture.write_settings(&settings);
    let (code, stdout, stderr) = run_with(&fixture, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let settings_file = fixture.path("data/game/data/00000000/settings.ini");
    let before = fs::read_to_string(&settings_file).expect("read settings.ini");
    assert!(before.contains("frame_rate = 30\n"), "{before}");
    let changed = format!("{before}gamma = 10\n");
    fs::write(&settings_file, &changed).expect("the game's change");
    fixture.set_up(WORLD);
    let route = fixture.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let (code, stdout, stderr) = run_with(
        &fixture,
        &["bench", "--route", route, "--sandbox-off", "--seconds", "1"],
        &[],
    );
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert_eq!(
        stderr,
        "sixstar: the game's settings hold changes from the last game: keep or restore them in \
         SixStar's window first\n"
    );
    assert_eq!(fs::read_to_string(&settings_file).expect("read"), changed);
}

/// U19-b with U18: `print-start`, `--play`, `bench` and an own preset chosen in the settings give
/// the same values by the same routes.
#[test]
fn print_start_play_bench_and_an_own_preset_give_the_same_routes() {
    use sixstar::engine::state::OwnPreset;

    const LOCAL_PLAY: &str =
        "env | sort\ncat sixstar-start.cmd\necho '[larp exited with code 0]'\n";
    let own = BTreeMap::from([
        ("gamma".to_owned(), "20".to_owned()),
        ("style".to_owned(), "new".to_owned()),
        ("sensitivity".to_owned(), "1.5".to_owned()),
        ("LARP_FRAME_RATE".to_owned(), "75".to_owned()),
        ("--stream-budget".to_owned(), "2400".to_owned()),
        ("profile".to_owned(), "modern".to_owned()),
    ]);
    let configure = |fixture: &Fixture| {
        let mut settings = sandbox_off_settings(fixture);
        settings.own_presets = vec![OwnPreset::new("Mine".to_owned(), own.clone())];
        settings.profile = Profile::own("Mine".to_owned());
        fixture.write_settings(&settings);
    };

    let printing = Fixture::new();
    printing.set_up(LOCAL_PLAY);
    configure(&printing);
    let (code, printed, stderr) = run_with(&printing, &["print-start"], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(printed.contains("LARP_FRAME_RATE=75"), "{printed}");
    assert!(
        printed.contains("\"--stream-budget\" \"2400\""),
        "{printed}"
    );
    assert!(
        printed.contains("settings.ini:") && printed.contains("gamma = 20"),
        "{printed}"
    );
    assert!(
        printed.contains("menu_style.ini:") && printed.contains("style = new"),
        "{printed}"
    );
    assert!(
        printed.contains("controls.ini:") && printed.contains("sensitivity = 1.50"),
        "{printed}"
    );
    assert!(!printed.contains("profile ="), "{printed}");
    for hidden in ["gamma", "style", "sensitivity", "profile"] {
        assert!(
            !printed.contains(&format!("  {hidden}=")),
            "{hidden}: {printed}"
        );
    }

    let playing = Fixture::new();
    playing.set_up(LOCAL_PLAY);
    configure(&playing);
    let (code, stdout, stderr) = run_with(&playing, &["--play"], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let play_title = playing.path("data/game/data/00000000");
    let settings_text =
        fs::read_to_string(play_title.join("settings.ini")).expect("read settings.ini");
    assert!(settings_text.contains("gamma = 20\n"), "{settings_text}");
    assert!(!settings_text.contains("frame_rate"), "{settings_text}");
    assert_eq!(
        fs::read_to_string(play_title.join("menu_style.ini")).expect("read menu_style.ini"),
        "style = new\n"
    );
    assert_eq!(
        fs::read_to_string(play_title.join("controls.ini")).expect("read controls.ini"),
        "sensitivity = 1.50\n"
    );
    let play_log = playing.latest_log_text();
    assert_eq!(
        environment(&play_log)
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("75")
    );
    assert!(
        play_log.contains("\"--stream-budget\" \"2400\""),
        "{play_log}"
    );
    for hidden in ["gamma", "style", "sensitivity", "profile"] {
        assert_eq!(environment(&play_log).get(hidden), None, "{hidden}");
    }

    let benching = Fixture::new();
    benching.set_up(&format!("env | sort\n{}", world_with_batch()));
    configure(&benching);
    let route = benching.path("route.txt");
    fs::write(&route, "# idle\n20s press A\n").expect("write the route");
    let route = route.to_str().expect("Unicode");
    let (code, stdout, stderr) = run_with(
        &benching,
        &["bench", "--route", route, "--sandbox-off", "--seconds", "1"],
        &[],
    );
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let bench_title = benching.path("data/game/data/00000000");
    for name in ["settings.ini", "menu_style.ini", "controls.ini"] {
        assert_eq!(
            fs::read(bench_title.join(name)).expect("read the bench's file"),
            fs::read(play_title.join(name)).expect("read the play's file"),
            "{name}"
        );
    }
    let bench_log = benching.latest_log_text();
    assert_eq!(
        environment(&bench_log)
            .get("LARP_FRAME_RATE")
            .map(String::as_str),
        Some("75")
    );
    assert!(
        bench_log.contains("\"--stream-budget\" \"2400\""),
        "{bench_log}"
    );
    for hidden in ["gamma", "style", "sensitivity", "profile"] {
        assert_eq!(environment(&bench_log).get(hidden), None, "{hidden}");
    }
}
