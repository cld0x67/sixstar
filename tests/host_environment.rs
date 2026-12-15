use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

use sixstar::engine::host_environment::{cleaned, current};

fn variables(pairs: &[(&str, &str)]) -> BTreeMap<OsString, OsString> {
    pairs
        .iter()
        .map(|&(name, value)| (name.into(), value.into()))
        .collect()
}

fn os_variables(pairs: Vec<(&str, OsString)>) -> BTreeMap<OsString, OsString> {
    pairs
        .into_iter()
        .map(|(name, value)| (OsString::from(name), value))
        .collect()
}

/// An absolute path under the root of this system's disk.
fn at(parts: &[&str]) -> PathBuf {
    let mut path = PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" });
    for part in parts {
        path.push(part);
    }
    path
}

fn at_os(parts: &[&str]) -> OsString {
    at(parts).into_os_string()
}

fn list(paths: &[OsString]) -> OsString {
    env::join_paths(paths.iter().map(OsString::as_os_str)).expect("a path list")
}

#[test]
fn what_the_runtime_sets_is_gone() {
    let inside = variables(&[
        ("APPDIR", "/tmp/appimage_extracted_1"),
        ("APPIMAGE", "/downloads/Sixstar.AppImage"),
        ("APPOFFSET", "1218688"),
        ("ARGV0", "./Sixstar.AppImage"),
        ("DESKTOPINTEGRATION", "AppImageLauncher"),
        ("OWD", "/downloads"),
        ("REDIRECT_APPIMAGE", "/downloads/Sixstar.AppImage"),
        ("TARGET_APPIMAGE", "/downloads/Sixstar.AppImage"),
        ("URUNTIME", "/downloads/Sixstar.AppImage"),
        ("URUNTIME_DIR", "/downloads"),
        ("HOME", "/person"),
        ("LANG", "C"),
    ]);
    let outside = variables(&[("HOME", "/person"), ("LANG", "C")]);
    assert_eq!(cleaned(inside), outside);
}

#[test]
fn path_lists_keep_what_lies_outside_the_appimage() {
    let appdir = at_os(&["tmp", "image"]);
    let usr_bin = at_os(&["usr", "bin"]);
    let usr_local_bin = at_os(&["usr", "local", "bin"]);
    let usr_share = at_os(&["usr", "share"]);
    let other_inside_named = at_os(&["tmp", "image-2", "lib"]);
    let other_foreign = at_os(&["srv", "tmp", "image"]);
    let inside = os_variables(vec![
        ("APPDIR", appdir.clone()),
        (
            "PATH",
            list(&[
                at_os(&["tmp", "image", "usr", "bin"]),
                usr_local_bin.clone(),
                OsString::new(),
                usr_bin.clone(),
            ]),
        ),
        (
            "XDG_DATA_DIRS",
            list(&[
                usr_share.clone(),
                at_os(&["tmp", "image", "usr", "share"]),
                appdir,
            ]),
        ),
        ("LD_LIBRARY_PATH", at_os(&["tmp", "image", "usr", "lib"])),
        (
            "OTHER",
            list(&[other_inside_named.clone(), other_foreign.clone()]),
        ),
        ("EMPTY", OsString::new()),
    ]);
    let outside = os_variables(vec![
        ("PATH", list(&[usr_local_bin, OsString::new(), usr_bin])),
        ("XDG_DATA_DIRS", list(&[usr_share])),
        ("OTHER", list(&[other_inside_named, other_foreign])),
        ("EMPTY", OsString::new()),
    ]);
    assert_eq!(cleaned(inside), outside);
}

#[test]
fn library_preloaded_by_appimagelauncher_is_gone() {
    let inside = variables(&[
        (
            "LD_PRELOAD",
            "/usr/lib/appimagelauncher/libbinfmt-bypass-preload.so",
        ),
        ("HOME", "/person"),
    ]);
    assert_eq!(cleaned(inside), variables(&[("HOME", "/person")]));

    for other in [
        "/usr/lib/libgamemodeauto.so.0",
        "/usr/lib/libbinfmt-bypass-preload.so.1",
    ] {
        let theirs = variables(&[("LD_PRELOAD", other)]);
        assert_eq!(cleaned(theirs.clone()), theirs, "{other}");
    }
}

#[test]
fn an_app_folder_that_is_no_folder_takes_nothing_along() {
    for folder in ["", "/", "usr"] {
        let inside = variables(&[("APPDIR", folder), ("PATH", "/usr/bin:usr/bin")]);
        let outside = variables(&[("PATH", "/usr/bin:usr/bin")]);
        assert_eq!(cleaned(inside), outside, "APPDIR={folder}");
    }
}

#[test]
fn portable_folders_give_way_to_the_real_ones() {
    let image = "/downloads/Sixstar.AppImage";
    let inside = variables(&[
        ("APPIMAGE", image),
        ("HOME", "/downloads/Sixstar.AppImage.home"),
        ("REAL_HOME", "/person"),
        ("XDG_CACHE_HOME", "/downloads/Sixstar.AppImage.cache"),
        ("REAL_XDG_CACHE_HOME", "/person/.cache"),
        ("XDG_CONFIG_HOME", "/downloads/Sixstar.AppImage.config"),
        ("REAL_XDG_CONFIG_HOME", "/person/.config"),
        ("XDG_DATA_HOME", "/downloads/Sixstar.AppImage.share"),
        ("REAL_XDG_DATA_HOME", "/person/.local/share"),
    ]);
    let outside = variables(&[
        ("HOME", "/person"),
        ("XDG_CACHE_HOME", "/person/.cache"),
        ("XDG_CONFIG_HOME", "/person/.config"),
        ("XDG_DATA_HOME", "/person/.local/share"),
    ]);
    assert_eq!(cleaned(inside), outside);

    // Somebody else's `REAL_HOME` is not the runtime's.
    let foreign = [("HOME", "/person"), ("REAL_HOME", "/elsewhere")];
    let mut inside = variables(&foreign);
    inside.insert("APPIMAGE".into(), image.into());
    assert_eq!(cleaned(inside), variables(&foreign));
}

/// Set in the copy of this test binary that `current_environment_leaves_the_appimage_out` starts.
const STARTED_INSIDE: &str = "SIXSTAR_TEST_STARTED_INSIDE";

#[test]
fn current_environment_leaves_the_appimage_out() {
    let mount_bin = at(&["tmp", ".mount_sixstaAbCdEf", "usr", "bin"]).into_os_string();
    let system_bin = at_os(&["usr", "bin"]);
    let inside = vec![
        ("APPDIR", at_os(&["tmp", ".mount_sixstaAbCdEf"])),
        ("APPIMAGE", at_os(&["downloads", "Sixstar.AppImage"])),
        ("ARGV0", OsString::from("./Sixstar.AppImage")),
        ("OWD", at_os(&["downloads"])),
        ("PATH", list(&[mount_bin, system_bin.clone()])),
        ("HOME", OsString::from("/person")),
    ];
    if env::var_os(STARTED_INSIDE).is_some() {
        let outside = os_variables(vec![
            ("PATH", list(&[system_bin])),
            ("HOME", OsString::from("/person")),
            (STARTED_INSIDE, OsString::from("1")),
        ]);
        let found = current();
        // macOS adds this variable to every process; it is not the launcher's environment.
        #[cfg(target_os = "macos")]
        let found = {
            let mut found = found;
            let _ = found.remove(&OsString::from("__CF_USER_TEXT_ENCODING"));
            found
        };
        assert_eq!(found, outside);
        return;
    }

    let test = "current_environment_leaves_the_appimage_out";
    let mut command = std::process::Command::new(env::current_exe().expect("the test binary"));
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env_clear()
        .env(STARTED_INSIDE, "1");
    for (name, value) in &inside {
        command.env(name, value);
    }
    let output = command.output().expect("start the test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("1 passed"), "{stdout}");
}
