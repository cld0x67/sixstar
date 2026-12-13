//! The program itself, with the Vulkan loader of this computer and drivers of our own making.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::{CWD, FileType, Mode, OFlags, mknodat};
use tempfile::TempDir;

use crate::asking::wait_until;

const PROGRAM: &str = env!("CARGO_BIN_EXE_sixstar");

/// `sixstar check` for a person called Zebra, who has nothing but the driver in `manifest`.
fn check(home: &Path, manifest: &Path) -> Command {
    let mut command = Command::new(PROGRAM);
    command
        .arg("check")
        .env("HOME", home)
        .env("USER", "zebra")
        .env("LOGNAME", "zebra")
        .env("HOSTNAME", "zebra-desk")
        .env("VK_DRIVER_FILES", manifest)
        .env_remove("XDG_CACHE_HOME");
    command
}

fn home() -> (TempDir, PathBuf) {
    let folder = TempDir::with_prefix("check").unwrap();
    let home = folder.path().join("home/zebra");
    fs::create_dir_all(&home).unwrap();
    (folder, home)
}

/// Describes a driver whose library is a pipe: opening it waits until somebody writes into it.
fn hanging_driver(folder: &Path) -> (PathBuf, PathBuf) {
    let pipe = folder.join("libdriver.so");
    mknodat(CWD, &pipe, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
    let manifest = folder.join("driver.json");
    let text = format!(
        r#"{{"file_format_version":"1.0.1","ICD":{{"library_path":"{}","api_version":"1.3.0"}}}}"#,
        pipe.display()
    );
    fs::write(&manifest, text).unwrap();
    (manifest, pipe)
}

#[test]
fn the_text_names_no_person_and_the_home_stays_empty() {
    let (_folder, home) = home();
    for drivers in [None, Some("/no/driver.json")] {
        let mut command = check(&home, Path::new(drivers.unwrap_or_default()));
        if drivers.is_none() {
            command.env_remove("VK_DRIVER_FILES");
        }
        let output = command.output().expect("start the program");
        let text = String::from_utf8(output.stdout).expect("UTF-8 on stdout");
        assert_eq!(
            (output.status.code(), output.stderr),
            (Some(0), Vec::new()),
            "{text}"
        );
        assert!(
            text.starts_with(&format!(
                "sixstar {}\ngraphics cards:\n",
                env!("CARGO_PKG_VERSION")
            )),
            "{text}"
        );
        assert!(text.contains("\nstops the game:\n"), "{text}");
        assert!(text.contains("\nadvice:\n"), "{text}");
        assert!(!text.contains("zebra"), "{text}");
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0, "files in the home");
        if drivers.is_some() {
            assert!(text.contains("graphics cards:\n  none\n"), "{text}");
        }
    }
}

#[test]
fn a_driver_that_hangs_takes_only_the_asking_process_with_it() {
    let (folder, home) = home();
    let (manifest, _) = hanging_driver(folder.path());
    let start = Instant::now();
    let output = check(&home, &manifest).output().expect("start the program");
    let took = start.elapsed();
    let text = String::from_utf8(output.stdout).expect("UTF-8 on stdout");
    assert!(
        text.contains("a graphics driver did not answer within 8 s"),
        "{text}"
    );
    assert!(took < Duration::from_secs(10), "{took:?}");
}

#[test]
fn a_hanging_driver_does_not_outlive_the_launcher() {
    let (folder, home) = home();
    let (manifest, pipe) = hanging_driver(folder.path());
    let mut launcher = check(&home, &manifest)
        .stdout(Stdio::null())
        .spawn()
        .expect("start the program");
    let mut driver = None;
    wait_until("the driver is being loaded", || {
        // Works only once somebody has the other end open, and keeps the driver waiting.
        driver = OpenOptions::new()
            .write(true)
            .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
            .open(&pipe)
            .ok();
        driver.is_some()
    });
    launcher.kill().unwrap();
    launcher.wait().unwrap();
    drop(driver.take());
    wait_until("nobody loads the driver any more", || {
        let loading = OpenOptions::new()
            .write(true)
            .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
            .open(&pipe);
        loading.is_err()
    });
}
