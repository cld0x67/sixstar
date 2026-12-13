mod common;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

use common::screens::{self, SIZES};
use common::{HeadlessWindow, Picture, Request, Rgb};
use sixstar::ui::AppWindow;
use slint::{ComponentHandle, LogicalSize};

const DESKTOP_VARIABLES: [&str; 3] = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"];
const PICTURE_DIR: &str = "SIXSTAR_PICTURE_DIR";
const PICTURE_STATE: &str = "SIXSTAR_PICTURE_STATE";

/// Draws the window at each of `SIZES` in a process of its own, because this one's environment
/// can hold a display and fontconfig reads its setup once per process.
fn draw_without_display(name: &str, state: &str, fontconfig_file: Option<&OsStr>) -> [Picture; 2] {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", process::id()));
    fs::create_dir_all(&dir).expect("create the picture directory");

    let mut child = Command::new(env::current_exe().expect("path of this test binary"));
    child
        .args(["--exact", "--ignored", "child_draws_the_window"])
        .env(PICTURE_DIR, &dir)
        .env(PICTURE_STATE, state);
    for variable in DESKTOP_VARIABLES {
        child.env_remove(variable);
    }
    if let Some(file) = fontconfig_file {
        child.env("FONTCONFIG_FILE", file);
    }
    let output = child.output().expect("start the child");
    assert!(
        output.status.success(),
        "the child failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    SIZES.map(|(width, height)| {
        Picture::read(
            &picture_path(&dir, width, height),
            width.into(),
            height.into(),
        )
    })
}

fn picture_path(dir: &Path, width: u16, height: u16) -> PathBuf {
    dir.join(format!("{width}x{height}.ppm"))
}

fn assert_word_mark_at(picture: &Picture, designed: [usize; 4]) {
    let drawn = picture.white_box(0..400, 0..80).expect("a word mark");
    assert!(
        drawn
            .iter()
            .zip(designed)
            .all(|(drawn, designed)| drawn.abs_diff(designed) <= 1),
        "{}x{}: word mark at {drawn:?}, designed at {designed:?}",
        picture.width,
        picture.height
    );
}

#[test]
#[ignore = "the other tests start it in a process of its own"]
fn child_draws_the_window() {
    let dir = PathBuf::from(env::var_os(PICTURE_DIR).expect("started by another test"));
    for variable in DESKTOP_VARIABLES {
        assert_eq!(env::var_os(variable), None, "{variable} must not be set");
    }

    let state = env::var(PICTURE_STATE).expect("started by another test");
    let (_, screen) = screens::all()
        .into_iter()
        .find(|(name, _)| *name == state)
        .expect("a state with a screen");

    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    window.display(&screen);
    window.show().expect("show the window");
    for (width, height) in SIZES {
        headless
            .picture(width, height)
            .write(&picture_path(&dir, width, height));
    }
}

#[test]
fn page_carries_the_measured_gradient_at_both_sizes() {
    // Measured on a 1920x1080 page.
    let stops: [((usize, usize), Rgb); 4] = [
        ((1860, 40), [0x91, 0x51, 0x87]),
        ((1410, 290), [0x83, 0x4B, 0x7E]),
        ((510, 790), [0x4D, 0x31, 0x57]),
        ((100, 980), [0x43, 0x2B, 0x4F]),
    ];
    for picture in draw_without_display("gradient", "found", None) {
        for ((x, y), expected) in stops {
            let (x, y) = (x * picture.width / 1920, y * picture.height / 1080);
            let drawn = picture.pixel(x, y);
            assert!(
                drawn
                    .iter()
                    .zip(expected)
                    .all(|(drawn, expected)| drawn.abs_diff(expected) <= 6),
                "{}x{} at {x},{y}: {drawn:02X?}, expected {expected:02X?}",
                picture.width,
                picture.height
            );
        }
    }
}

// The designed places are where a browser draws the same word mark in Oswald SemiBold.

#[test]
fn window_is_the_same_without_installed_fonts() {
    let no_fonts =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("no-fonts-{}.conf", process::id()));
    fs::write(&no_fonts, "<fontconfig></fontconfig>\n").expect("write the empty font setup");

    // The log of a crash stands in the one font no other state shows.
    let installed = draw_without_display("installed-fonts", "crash", None);
    let bare = draw_without_display("no-fonts", "crash", Some(no_fonts.as_os_str()));

    assert_word_mark_at(&bare[0], [48, 158, 42, 69]);
    assert_word_mark_at(&bare[1], [29, 121, 27, 49]);
    assert!(installed == bare, "the installed fonts change the picture");
}

#[test]
fn word_mark_shrinks_where_the_window_gets_narrow_or_short() {
    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    window.show().expect("show the window");

    assert_word_mark_at(&headless.picture(881, 700), [48, 158, 42, 69]);
    assert_word_mark_at(&headless.picture(880, 700), [29, 128, 32, 55]);
    assert_word_mark_at(&headless.picture(1000, 601), [48, 158, 42, 69]);
    assert_word_mark_at(&headless.picture(1000, 600), [47, 139, 27, 49]);
}

#[test]
fn window_asks_for_its_title_and_sizes() {
    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    window.show().expect("show the window");

    let expected = Request {
        title: "Sixstar".into(),
        preferred: LogicalSize::new(1000.0, 680.0),
        minimum: Some(LogicalSize::new(760.0, 560.0)),
    };
    assert_eq!(headless.request(), Some(expected));
}
