mod common;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::Duration;

use common::screens::{self, SIZES};
use common::{HeadlessWindow, Picture, Request, Rgb};
use i_slint_core::graphics::{IntSize, image_to_rgba8_with_target_size};
use i_slint_core::window::WindowInner;
use sixstar::ui::AppWindow;
use slint::{ComponentHandle, Image, LogicalSize, Rgba8Pixel};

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

/// The word mark stands in the rail, above the launcher's version; the title beside the rail
/// and that version are as light as it is, so the search stays clear of both.
fn assert_word_mark_at(picture: &Picture, designed: [usize; 4]) {
    let rows = if picture.height > 600 { 0..56 } else { 0..46 };
    let start = if picture.height > 600 { 48 } else { 36 };
    let drawn = picture.white_box(start..140, rows).expect("a word mark");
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
    opened(&headless);
    for (width, height) in SIZES {
        headless
            .picture(width, height)
            .write(&picture_path(&dir, width, height));
    }
}

/// The opening consumes the click. Draw once on each side to create and retire its input layer.
fn opened(headless: &HeadlessWindow) {
    let (width, height) = SIZES[0];
    headless.picture(width, height);
    headless.click((1.0, 1.0));
    headless.picture(width, height);
    headless.advance(Duration::from_secs(1));
}

#[test]
fn page_carries_the_measured_gradient_at_both_sizes() {
    // Measured on a 1920x1080 page, each at a place that Play leaves bare at both sizes on every
    // system: its upper right corner above the permanent lines, the gap between its columns, and
    // its left column under the status. A colour holds along every line that runs as the page's
    // top-left to bottom-right diagonal does. The darkest one lies under the rail. The two stops
    // at the bright end are darker than the measure, so the pink hover text keeps its 4.5 to 1 on
    // the page, its brightest corner included.
    const RAIL: Rgb = [0x15, 0x0B, 0x29];
    let stops: [((usize, usize), Rgb); 3] = [
        ((1800, 10), [0x7C, 0x43, 0x73]),
        ((1285, 220), [0x70, 0x3E, 0x6B]),
        ((461, 762), [0x4D, 0x31, 0x57]),
    ];
    for picture in draw_without_display("gradient", "found", None) {
        for ((x, y), expected) in stops {
            let (x, y) = (x * picture.width / 1920, y * picture.height / 1080);
            let drawn = picture.pixel(x, y);
            assert!(
                drawn
                    .into_iter()
                    .zip(expected)
                    .all(|(drawn, expected)| drawn.abs_diff(expected) <= 6),
                "{}x{} at {x},{y}: {drawn:02X?}, expected {expected:02X?}",
                picture.width,
                picture.height
            );
        }
        let (x, y) = (60, picture.height - 40);
        assert_eq!(
            picture.pixel(x, y),
            RAIL,
            "{}x{}: the rail at {x},{y}",
            picture.width,
            picture.height
        );
    }
}

// The designed places are the render's: the word mark in the rail as the final design's picture
// draws its ink, and the same mark one step smaller in the smallest window.

#[test]
fn window_is_the_same_without_installed_fonts() {
    let no_fonts =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("no-fonts-{}.conf", process::id()));
    fs::write(&no_fonts, "<fontconfig></fontconfig>\n").expect("write the empty font setup");

    // The log of a crash stands in the one font no other state shows.
    let installed = draw_without_display("installed-fonts", "crash", None);
    let bare = draw_without_display("no-fonts", "crash", Some(no_fonts.as_os_str()));

    // In the rail: 24 high from 51 with its middle at 40, its ink rows 32 to 50 in the render;
    // and 20 high from 38 with its middle at 31 in the smallest window.
    assert_word_mark_at(&bare[0], [52, 130, 32, 50]);
    assert_word_mark_at(&bare[1], [38, 104, 23, 38]);
    assert!(installed == bare, "the installed fonts change the picture");
}

/// Where the window draws its word mark, as its own tree says: left edge and height.
fn word_mark(window: &AppWindow) -> (f32, f32) {
    let texts = common::tree::texts(window);
    let marks: Vec<_> = texts.iter().filter(|text| text.text == "SIXSTAR").collect();
    let [mark] = marks[..] else {
        panic!("not exactly one word mark: {marks:?}");
    };
    (mark.edges.left, mark.edges.bottom - mark.edges.top)
}

#[test]
fn word_mark_shrinks_where_the_window_gets_narrow_or_short() {
    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    window.show().expect("show the window");
    opened(&headless);

    // From the measured window down to the smallest one it gets smaller little by little, and
    // as much for a window that is only narrow as for one that is only short.
    headless.resize(1000, 680);
    let (left, height) = word_mark(&window);
    assert_eq!(left, 51.0);
    for (width, height_of_window) in [(760, 560), (760, 680), (1000, 560)] {
        headless.resize(width, height_of_window);
        let (small_left, small_height) = word_mark(&window);
        assert_eq!(small_left, 38.0, "{width}x{height_of_window}");
        assert!(
            (small_height / height - 20.0 / 24.0).abs() < 0.01,
            "{width}x{height_of_window}: {small_height} high, {height} in the measured window"
        );
    }
    headless.resize(880, 620);
    let (between_left, between_height) = word_mark(&window);
    assert!(
        38.0 < between_left && between_left < 51.0,
        "880x620: at {between_left}"
    );
    assert!(
        between_height < height && between_height > height * 20.0 / 24.0,
        "880x620: {between_height} high"
    );
    // A larger window leaves it as measured, drawn larger with everything else.
    headless.resize(2560, 1440);
    let (large_left, large_height) = word_mark(&window);
    assert!(
        (large_left / left - 1.28).abs() < 0.01 && (large_height / height - 1.28).abs() < 0.01,
        "2560x1440: at {large_left}, {large_height} high"
    );
}

#[test]
fn window_asks_for_its_title_and_sizes() {
    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    window.show().expect("show the window");

    let expected = Request {
        title: "SixStar".into(),
        preferred: LogicalSize::new(1000.0, 680.0),
        minimum: Some(LogicalSize::new(760.0, 560.0)),
    };
    assert_eq!(headless.request(), Some(expected));
}

fn asset(name: &str) -> Image {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(name);
    Image::load_from_path(&path).unwrap_or_else(|_| panic!("load {}", path.display()))
}

fn pixels(image: &Image) -> Vec<Rgba8Pixel> {
    image
        .to_rgba8()
        .expect("an image with pixels")
        .as_slice()
        .to_vec()
}

#[test]
fn window_carries_the_icon() {
    let _headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    let icon = WindowInner::from_pub(window.window())
        .window_item()
        .expect("a window")
        .as_pin_ref()
        .icon();
    assert_eq!(pixels(&icon), pixels(&asset("icon.svg")));
}

#[test]
fn icon_comes_in_every_size_drawn_from_its_svg() {
    let svg = asset("icon.svg");
    for size in [16_u32, 32, 48, 64, 128, 256, 512] {
        let png = asset(&format!("icon-{size}.png"))
            .to_rgba8()
            .expect("a picture");
        assert_eq!((png.width(), png.height()), (size, size));
        let drawn = image_to_rgba8_with_target_size(&svg, IntSize::new(size, size))
            .expect("the icon drawn at this size");
        assert!(png.as_slice() == drawn.as_slice(), "{size}: not the SVG");
    }
}

#[test]
fn icon_at_32_has_an_open_bowl_two_feet_and_a_separate_blue_weave() {
    let icon = asset("icon-32.png").to_rgba8().expect("a picture");
    let at = |x: usize, y: usize| icon.as_slice()[y * 32 + x];
    for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
        assert_eq!(at(x, y).a, 0);
    }
    let light = |x, y| {
        let p = at(x, y);
        p.a == 255 && p.r.min(p.g).min(p.b) > 192
    };
    for (x, y) in [(11, 9), (10, 12), (19, 12), (13, 16), (8, 20), (15, 18)] {
        assert!(light(x, y), "missing letter at {x},{y}");
    }
    for (x, y) in [(15, 12), (12, 20), (22, 21)] {
        let p = at(x, y);
        assert!(
            p.r.max(p.g).max(p.b) < 80 && p.a == 255,
            "closed space at {x},{y}"
        );
    }
    for (x, y) in [(22, 17), (17, 21), (26, 21), (22, 24)] {
        let p = at(x, y);
        assert!(
            p.b > 145 && p.b > p.r.saturating_add(80),
            "no weave at {x},{y}"
        );
    }
}

#[test]
fn icon_exports_on_light_and_dark() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let svg = asset("icon.svg");
    for size in [16_u32, 32, 48, 64, 128, 256, 512] {
        let drawn = image_to_rgba8_with_target_size(&svg, IntSize::new(size, size)).expect("icon");
        fs::write(dir.join(format!("icon-{size}.rgba")), drawn.as_bytes()).expect("export pixels");
        for ground in [24_u32, 245] {
            let opaque: Vec<_> = drawn
                .as_slice()
                .iter()
                .map(|p| {
                    let over = |c| {
                        let a = u32::from(p.a);
                        u8::try_from((u32::from(c) * a + ground * (255 - a) + 127) / 255)
                            .expect("channel")
                    };
                    Rgba8Pixel::new(over(p.r), over(p.g), over(p.b), 255)
                })
                .collect();
            Picture::from_rgba(size as usize, size as usize, &opaque)
                .write(&dir.join(format!("icon-{size}-on-{ground}.ppm")));
        }
    }
}
