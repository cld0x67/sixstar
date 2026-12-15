//! `sixstar --play` and `sixstar print-start` as Lutris, Steam and a terminal call them, and the
//! hidden `sixstar bench`, with the folders of a person of the test's own.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use sixstar::engine::launch;

use crate::fixture::Fixture;

const PROGRAM: &str = env!("CARGO_BIN_EXE_sixstar");

/// Exit code and what the program said on stderr, started outside any desktop session, with the
/// fixture's home and its data folder as the launcher's.
fn run(fixture: &Fixture, arguments: &[&str]) -> (Option<i32>, String) {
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
        .output()
        .expect("start the program");
    (
        output.status.code(),
        String::from_utf8(output.stderr).expect("UTF-8 on stderr"),
    )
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

#[test]
fn play_and_print_start_name_what_is_missing_and_start_nothing() {
    let fixture = Fixture::new();
    for arguments in [["--play"].as_slice(), ["print-start"].as_slice()] {
        let (code, said) = run(&fixture, arguments);
        assert_eq!(code, Some(2), "{arguments:?}: {said}");
        assert!(
            said.starts_with("sixstar: the game cannot start here: ")
                && said.contains("no Wayland session"),
            "{arguments:?}: {said}"
        );
    }
    assert!(!launch::is_running(&fixture.data()).expect("ask the lock"));
    assert_eq!(fixture.log_text(), "");
}

/// A data folder without the files of the signed list: all of them, 919731090 bytes, are still to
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
                 in Sixstar's window\n"
            ),
            "{arguments:?}"
        );
    }
    for version in [
        "larp/v1.3.1",
        "proton/GE-Proton11-17",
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
             Sixstar's window\n"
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
            && said.ends_with("; open Sixstar's window once first\n"),
        "{said}"
    );
    assert_eq!(config(&fixture), before);
    assert!(!launch::is_running(&fixture.data()).expect("ask the lock"));
    assert_eq!(fixture.log_text(), "");
}
