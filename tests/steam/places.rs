//! This program's own file for a Steam shortcut: the AppImage it really runs out of, else its own
//! executable; refused when that file was replaced or deleted while SixStar runs.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use sixstar::engine::steam::Places;

use crate::fixture::{Home, wait_for};

const CHILD: &str = "SIXSTAR_STEAM_PLACES_CHILD";
const READY: &str = "SIXSTAR_STEAM_PLACES_READY";
const GO: &str = "SIXSTAR_STEAM_PLACES_GO";

#[test]
#[ignore = "run as a child by the places tests"]
fn places_child() {
    let Some(config) = env::var_os(CHILD) else {
        return;
    };
    if let Some(ready) = env::var_os(READY) {
        fs::write(ready, b"ready").expect("ready marker");
    }
    if let Some(go) = env::var_os(GO) {
        assert!(
            wait_for(Duration::from_secs(10), || Path::new(&go).exists()),
            "the go marker"
        );
    }
    let answer = match Places::this(PathBuf::from(config)) {
        Some(places) => places.launcher.display().to_string(),
        None => "none".to_owned(),
    };
    println!("<<<{answer}>>>");
}

fn child(home: &Home, program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .args([
            "places::places_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env_clear()
        .env(CHILD, &home.config)
        .env("HOME", &home.home);
    command
}

fn reported(output: &Output) -> Option<PathBuf> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    let start = stdout.find("<<<").expect("the child's answer") + 3;
    let end = stdout[start..]
        .find(">>>")
        .expect("the child's answer's end")
        + start;
    let answer = &stdout[start..end];
    (answer != "none").then(|| PathBuf::from(answer))
}

fn run(command: &mut Command) -> Option<PathBuf> {
    reported(&command.output().expect("the child"))
}

#[test]
fn the_appimage_variable_names_sixstars_file_only_when_sixstar_runs_out_of_it() {
    let home = Home::new();
    let exe = env::current_exe().expect("the test binary");
    let resolved_exe = fs::canonicalize(&exe).expect("the test binary's path");
    let appimage = home.base.join("SixStar-0.1.0-x86_64.AppImage");
    fs::write(&appimage, b"an AppImage").expect("fixture AppImage");
    let terminal_dir = home.base.join("terminal-appdir");
    fs::create_dir_all(&terminal_dir).expect("terminal folder");

    let answer = |extra: &[(&str, &str)]| {
        let mut command = child(&home, &exe);
        for &(name, value) in extra {
            command.env(name, value);
        }
        run(&mut command)
    };
    let image_text = appimage.to_str().expect("a UTF-8 fixture path");
    let terminal_text = terminal_dir.to_str().expect("a UTF-8 fixture path");

    // No AppImage variable at all: the program's own file.
    assert_eq!(answer(&[]), Some(resolved_exe.clone()));
    // Another program's AppImage (a terminal or file manager) leaves its own path in the
    // environment: SixStar is not inside the folder it unpacked into.
    assert_eq!(
        answer(&[("APPIMAGE", image_text), ("APPDIR", terminal_text)]),
        Some(resolved_exe.clone())
    );
    // An AppImage variable with no unpacked folder, one that is not absolute, and one whose
    // folder is the disk's root name no AppImage of SixStar's.
    assert_eq!(
        answer(&[("APPIMAGE", image_text)]),
        Some(resolved_exe.clone())
    );
    assert_eq!(
        answer(&[("APPIMAGE", "SixStar.AppImage")]),
        Some(resolved_exe.clone())
    );
    assert_eq!(
        answer(&[("APPIMAGE", image_text), ("APPDIR", "/")]),
        Some(resolved_exe.clone())
    );
    let appdir_text = exe
        .parent()
        .and_then(Path::to_str)
        .expect("the test binary's folder");
    assert_eq!(
        answer(&[("APPIMAGE", "SixStar.AppImage"), ("APPDIR", appdir_text)]),
        Some(resolved_exe)
    );
    // A program running inside the folder the AppImage unpacked into names the AppImage.
    assert_eq!(
        answer(&[("APPIMAGE", image_text), ("APPDIR", appdir_text)]),
        Some(appimage.clone())
    );
}

#[test]
fn a_launcher_file_deleted_or_replaced_while_sixstar_runs_is_refused() {
    let test_binary = env::current_exe().expect("the test binary");
    // Each case copies the test binary to a fixture file, which is why this test can take a
    // moment, so that a process can run from a file this test deletes or replaces mid-run.
    for mode in ["deleted", "replaced", "appimage deleted"] {
        let home = Home::new();
        let (exe, appimage) = if mode == "appimage deleted" {
            let appdir = home.base.join("appdir");
            fs::create_dir_all(&appdir).expect("appdir folder");
            let exe = appdir.join("sixstar");
            fs::copy(&test_binary, &exe).expect("fixture copy");
            let appimage = home.base.join("SixStar.AppImage");
            fs::write(&appimage, b"an AppImage").expect("fixture AppImage");
            (exe, Some(appimage))
        } else {
            let exe = home.base.join("sixstar");
            fs::copy(&test_binary, &exe).expect("fixture copy");
            (exe, None)
        };
        let ready = home.base.join("ready");
        let go = home.base.join("go");
        let mut command = child(&home, &exe);
        command.env(READY, &ready).env(GO, &go);
        if let Some(appimage) = &appimage {
            let appdir = appimage
                .parent()
                .expect("the fixture folder")
                .join("appdir");
            command.env("APPIMAGE", appimage).env("APPDIR", appdir);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let running = command.spawn().expect("start the child");
        assert!(
            wait_for(Duration::from_secs(10), || ready.exists()),
            "{mode}: the child started"
        );
        match mode {
            "deleted" => fs::remove_file(&exe).expect("delete the launcher file"),
            "replaced" => {
                let other = home.base.join("another");
                fs::write(&other, b"another file").expect("replacement file");
                fs::rename(&other, &exe).expect("replace the launcher file");
            }
            "appimage deleted" => {
                let appimage = appimage.as_ref().expect("the AppImage fixture");
                fs::remove_file(appimage).expect("delete the AppImage");
            }
            _ => unreachable!("every mode is handled above"),
        }
        fs::write(&go, b"go").expect("go marker");
        let output = running.wait_with_output().expect("the child's answer");
        assert_eq!(reported(&output), None, "{mode}");
    }
}
