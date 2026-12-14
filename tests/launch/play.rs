//! `sixstar --play` and `sixstar print-start` as Lutris, Steam and a terminal call them, with the
//! folders of a person of the test's own.

use std::fs;
use std::os::unix::fs::symlink;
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
