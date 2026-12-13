use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;

use sixstar::engine::host_environment::{cleaned, current};

fn variables(pairs: &[(&str, &str)]) -> BTreeMap<OsString, OsString> {
    pairs
        .iter()
        .map(|&(name, value)| (name.into(), value.into()))
        .collect()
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
    let inside = variables(&[
        ("APPDIR", "/tmp/image"),
        ("PATH", "/tmp/image/usr/bin:/usr/local/bin::/usr/bin"),
        (
            "XDG_DATA_DIRS",
            "/usr/share:/tmp/image/usr/share:/tmp/image",
        ),
        ("LD_LIBRARY_PATH", "/tmp/image/usr/lib"),
        ("OTHER", "/tmp/image-2/lib:/srv/tmp/image"),
        ("EMPTY", ""),
    ]);
    let outside = variables(&[
        ("PATH", "/usr/local/bin::/usr/bin"),
        ("XDG_DATA_DIRS", "/usr/share"),
        ("OTHER", "/tmp/image-2/lib:/srv/tmp/image"),
        ("EMPTY", ""),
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
    let inside = [
        ("APPDIR", "/tmp/.mount_sixstaAbCdEf"),
        ("APPIMAGE", "/downloads/Sixstar.AppImage"),
        ("ARGV0", "./Sixstar.AppImage"),
        ("OWD", "/downloads"),
        ("PATH", "/tmp/.mount_sixstaAbCdEf/usr/bin:/usr/bin"),
        ("HOME", "/person"),
    ];
    if env::var_os(STARTED_INSIDE).is_some() {
        let outside = variables(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/person"),
            (STARTED_INSIDE, "1"),
        ]);
        assert_eq!(current(), outside);
        return;
    }

    let test = "current_environment_leaves_the_appimage_out";
    let output = std::process::Command::new(env::current_exe().expect("the test binary"))
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env_clear()
        .envs(inside)
        .env(STARTED_INSIDE, "1")
        .output()
        .expect("start the test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("1 passed"), "{stdout}");
}
