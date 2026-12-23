#![cfg(target_os = "linux")]
//! SW-5: `--play` and `print-start` call neither `window_started` nor `first_usable_state`, so a
//! backup and its record wait untouched for the window that can use them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sixstar::engine::state::{Folders, Settings};

const PROGRAM: &str = env!("CARGO_BIN_EXE_sixstar");

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("the folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn record_of(launcher: &Path) -> String {
    let zeros = "0".repeat(64);
    let path_bytes: Vec<u8> = launcher
        .to_str()
        .expect("a Unicode path")
        .as_bytes()
        .to_vec();
    let name_bytes = |name: &str| -> Vec<u8> { name.as_bytes().to_vec() };
    serde_json::json!({
        "format": 1,
        "path": path_bytes,
        "old_version": "0.1.0",
        "old_sha256": zeros,
        "backup": name_bytes("sixstar.old"),
        "temporary": name_bytes("sixstar.new"),
        "new_version": "0.2.0",
        "new_sha256": zeros,
    })
    .to_string()
}

/// Runs the program with the folders of a person of the test's own, outside any desktop session.
fn run(root: &Path, arguments: &[&str]) -> (Option<i32>, String) {
    let home = root.join("home");
    fs::create_dir_all(&home).expect("make the home");
    let output = Command::new(PROGRAM)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", root.join("config-home"))
        .env("XDG_DATA_HOME", root.join("data-home"))
        .env("XDG_CACHE_HOME", root.join("cache-home"))
        .output()
        .expect("start the program");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn play_and_print_start_leave_the_backup_and_its_record_untouched() {
    let root = tempfile::tempdir().expect("a test folder");
    let folders = Folders {
        config: root.path().join("config-home/sixstar"),
        data: root.path().join("data-home/sixstar"),
    };
    let app = root.path().join("app");
    fs::create_dir_all(&app).expect("make the launcher folder");
    let launcher: PathBuf = app.join("sixstar-0.1.0.AppImage");
    let old = b"#!/bin/sh\necho old\n";
    fs::write(&launcher, old).expect("write the old launcher");
    let backup = app.join("sixstar.old");
    fs::write(&backup, b"#!/bin/sh\necho older\n").expect("write the backup");
    Settings::default()
        .save(&folders.config)
        .expect("save the settings");
    let record = folders.config.join("self-update.json");
    fs::write(&record, record_of(&launcher)).expect("write the record");
    let before = fs::read(&record).expect("read the record");

    for arguments in [&["--play"][..], &["print-start"][..]] {
        let (_code, stderr) = run(root.path(), arguments);
        assert_eq!(
            fs::read(&record).expect("the record is still there"),
            before,
            "{arguments:?}: {stderr}"
        );
        assert_eq!(
            fs::read(&backup).expect("the backup is still there"),
            b"#!/bin/sh\necho older\n"
        );
        assert_eq!(
            fs::read(&launcher).expect("the launcher is still there"),
            old
        );
        assert!(
            !folders.config.join("self-update.lock").exists(),
            "{arguments:?}: the update lock was not taken"
        );
        assert!(
            !app.join("sixstar-0.1.0.AppImage.new").exists(),
            "{arguments:?}"
        );
        assert_eq!(
            names_in(&app),
            ["sixstar-0.1.0.AppImage", "sixstar.old"],
            "{arguments:?}"
        );
    }
}
