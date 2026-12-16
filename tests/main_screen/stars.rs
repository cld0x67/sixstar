//! The six stars at the bottom left of Play: how the window opens with them, what they show, and
//! that they keep clear of the page.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use i_slint_core::{MotionPreference, context};
use sixstar::ui::{AppWindow, Event, Readiness, Screen, Slot};
use slint::ComponentHandle;
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::common::{HeadlessWindow, Picture, Rgb};
use crate::opened::Opened;

/// How long the stars pop in and rest in the middle, how long they glide, and both together.
const UNTIL_THE_GLIDE: Duration = Duration::from_millis(5 * 50 + 360 + 260);
const GLIDE: Duration = Duration::from_millis(640);
/// A fill is this far from its picture's reading at most: a pixel of the smallest star, and the
/// rounded tip of the star's own outline.
const NEAR: f32 = 0.06;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stars");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// `screen` with the system check's verdict and the bytes of the first Play's parts.
fn with_readiness(screen: Screen, checked: bool, have: u64, total: u64) -> Screen {
    Screen {
        ready: Readiness {
            checked,
            have,
            total,
        },
        ..screen
    }
}

/// The pink of a filled star, or the lighter one of the last star while all six are full.
fn is_filled([red, green, blue]: Rgb) -> bool {
    red >= 235 && (110..=215).contains(&green) && blue >= 150
}

/// The box of the star at `index` in the row at `row`: a square as high as the row, the next one
/// 1.22 of that further right.
fn star_box(row: Edges, index: usize) -> Edges {
    let star = row.bottom - row.top;
    let left = (index as f32 * 1.22).mul_add(star, row.left);
    Edges {
        left,
        top: row.top,
        right: left + star,
        bottom: row.bottom,
    }
}

/// How much of each star is filled, read off the picture along the line where a star is widest
/// without a gap: from a tenth to nine tenths of its box. A fill that reaches the star's right
/// end there, a pixel or two of its soft edge aside, reads as the whole star.
fn fills(opened: &Opened, picture: &Picture) -> [f32; 6] {
    let row = opened.stars().edges;
    let star = row.bottom - row.top;
    let y = 0.45_f32.mul_add(star, row.top) as usize;
    std::array::from_fn(|index| {
        let at = star_box(row, index);
        let mut columns = at.left.ceil() as usize..at.right.floor() as usize;
        let last = columns
            .rfind(|&x| is_filled(picture.pixel(x, y)))
            .map_or(0.0, |x| (x as f32 + 1.0 - at.left) / star);
        if last >= 0.84 { 1.0 } else { last }
    })
}

fn assert_fills(opened: &Opened, picture: &Picture, expected: [f32; 6], what: &str) {
    let shown = fills(opened, picture);
    for (index, (shown, expected)) in shown.into_iter().zip(expected).enumerate() {
        // A fill that ends left of the star's first inked column on that line shows nothing.
        let near = (shown - expected).abs() <= NEAR || expected <= 0.1 && shown <= 0.1;
        assert!(near, "{what}: star {}: {shown}, not {expected}", index + 1);
    }
}

fn differs_inside(one: &Picture, other: &Picture, area: Edges) -> bool {
    let columns = area.left.ceil() as usize..area.right.floor() as usize;
    let rows = area.top.ceil() as usize..area.bottom.floor() as usize;
    rows.flat_map(|y| columns.clone().map(move |x| (x, y)))
        .any(|(x, y)| one.pixel(x, y) != other.pixel(x, y))
}

/// The window opened and settled in a thread of its own, drawn with the pointer out of the way.
fn settled(screen: &Screen, (width, height): (u16, u16)) -> Picture {
    let screen = screen.clone();
    thread::spawn(move || {
        let opened = Opened::new(&screen, (width, height));
        opened.headless.picture(width, height)
    })
    .join()
    .expect("draw the settled window")
}

/// W5-a: the stars pop in over the bare page, rest in its middle, glide to their corner while the
/// page comes up, and then everything takes clicks.
#[test]
fn stars_pop_in_at_the_middle_of_the_bare_page_and_glide_to_their_corner() {
    // Where the row rests: the left column's edge, the page's bottom edge, a star's height; and a
    // star's height in the middle.
    for ((width, height), (left, bottom, resting, middle)) in SIZES
        .into_iter()
        .zip([(216.0, 652.0, 50.0, 72.0), (168.0, 548.0, 34.0, 49.0)])
    {
        thread::spawn(move || {
            let dir = pictures();
            let what = format!("{width}x{height}");
            let opened = Opened::opening(&screens::found(), (width, height));
            let bare = opened.headless.picture(width, height);
            assert_eq!(opened.words(), Vec::<String>::new(), "{what}: at first");
            assert!(
                opened.controls().is_empty() && opened.places().is_empty(),
                "{what}: a control at first"
            );
            // The rail is not there yet: its place shows the page.
            let [red, ..] = bare.pixel(60, usize::from(height) - 40);
            assert!(red > 0x30, "{what}: the rail at first");

            // The first star comes at once, each next one 50 ms later.
            opened.headless.advance(Duration::from_millis(40));
            let first = opened.headless.picture(width, height);
            first.write(&dir.join(format!("opening-first-{what}.ppm")));
            let row = opened.stars().edges;
            assert!(
                differs_inside(&bare, &first, star_box(row, 0)),
                "{what}: no first star after 40 ms"
            );
            assert!(
                !differs_inside(&bare, &first, star_box(row, 1)),
                "{what}: the second star after 40 ms"
            );

            // All six stand in the middle, and nothing else is drawn.
            opened.headless.advance(Duration::from_millis(660));
            let standing = opened.headless.picture(width, height);
            standing.write(&dir.join(format!("opening-middle-{what}.ppm")));
            let row = opened.stars().edges;
            let (across, down) = row.centre();
            assert!(
                (across - f32::from(width) / 2.0).abs() < 1.0
                    && (down - f32::from(height) / 2.0).abs() < 1.0,
                "{what}: in the middle: {row:?}"
            );
            assert!(
                (row.bottom - row.top - middle).abs() < 0.01,
                "{what}: {row:?} in the middle"
            );
            for index in 0..6 {
                assert!(
                    differs_inside(&bare, &standing, star_box(row, index)),
                    "{what}: star {} is not drawn in the middle",
                    index + 1
                );
            }
            let drawn = bare.difference(&standing).expect("the stars");
            let room = Edges {
                left: row.left - 1.0,
                top: row.top - 1.0,
                right: row.right + 1.0,
                bottom: row.bottom + 1.0,
            };
            assert!(
                room.contains(drawn),
                "{what}: drawn outside the stars: {drawn:?}"
            );
            assert_eq!(
                opened.words(),
                Vec::<String>::new(),
                "{what}: in the middle"
            );
            assert!(
                opened.controls().is_empty() && opened.places().is_empty(),
                "{what}: a control while the stars stand in the middle"
            );
            assert_fills(
                &opened,
                &standing,
                [0.0; 6],
                &format!("{what}, in the middle"),
            );

            // Halfway through the glide: on their way down and left, smaller, and the page is
            // coming up behind them. The clock stands at 700 ms: the 40 and the 660 above.
            let to_the_middle = (UNTIL_THE_GLIDE + GLIDE / 2)
                .checked_sub(Duration::from_millis(700))
                .expect("the glide's middle comes after the 700 ms the clock stands at");
            opened.headless.advance(to_the_middle);
            let gliding = opened.headless.picture(width, height);
            gliding.write(&dir.join(format!("opening-glide-{what}.ppm")));
            let on_the_way = opened.stars().edges;
            let size = on_the_way.bottom - on_the_way.top;
            assert!(
                left < on_the_way.left
                    && on_the_way.left < row.left
                    && row.top < on_the_way.top
                    && on_the_way.bottom < bottom
                    && resting < size
                    && size < middle,
                "{what}: {on_the_way:?} halfway from {row:?}"
            );
            assert!(
                !opened.controls().is_empty() && !opened.places().is_empty(),
                "{what}: no page behind the gliding stars"
            );

            // At rest: in the corner, and every control takes clicks.
            opened.headless.advance(GLIDE);
            opened.settle();
            let rested = opened.headless.picture(width, height);
            rested.write(&dir.join(format!("opening-rest-{what}.ppm")));
            let row = opened.stars().edges;
            assert!(
                (row.left - left).abs() < 0.01
                    && (row.bottom - bottom).abs() < 0.01
                    && (row.bottom - row.top - resting).abs() < 0.01,
                "{what}: at rest: {row:?}"
            );
            opened.headless.press(Key::Tab);
            assert!(opened.focus_is_in_rail(), "{what}: Tab after the opening");
            opened.headless.click(opened.control("Play").edges.centre());
            assert_eq!(
                opened.events(),
                [Event::Play],
                "{what}: Play after the opening"
            );
        })
        .join()
        .expect("the window at this size");
    }
}

/// W5-b: a click while the window opens ends the opening in its end picture, and nothing gets it.
#[test]
fn a_click_during_the_opening_only_ends_it() {
    let (width, height) = SIZES[0];
    let ended = settled(&screens::found(), SIZES[0]);
    let opened = Opened::opening(&screens::found(), SIZES[0]);
    opened.headless.picture(width, height);
    opened.headless.advance(Duration::from_millis(300));
    opened.headless.picture(width, height);
    // Where Play stands once the page is there.
    let on_play = (300.0, 315.0);
    opened.headless.click(on_play);
    assert_eq!(opened.events(), [], "the click reached the page");
    let play = opened.control("Play").edges;
    assert!(
        play.left < on_play.0
            && on_play.0 < play.right
            && play.top < on_play.1
            && on_play.1 < play.bottom,
        "{on_play:?} is not on Play at {play:?}"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(
        opened.headless.picture(width, height).difference(&ended),
        None,
        "not the end picture"
    );
    // The next click is the page's.
    opened.headless.click(on_play);
    assert_eq!(opened.events(), [Event::Play]);
}

/// W5-b: so does a key, which no control gets.
#[test]
fn a_key_during_the_opening_only_ends_it() {
    let (width, height) = SIZES[0];
    let ended = Arc::new(settled(&screens::found(), SIZES[0]));
    for key in [Key::Return, Key::Space, Key::Tab] {
        let ended = Arc::clone(&ended);
        thread::spawn(move || {
            let opened = Opened::opening(&screens::found(), SIZES[0]);
            opened.headless.picture(width, height);
            opened.headless.advance(Duration::from_millis(900));
            opened.headless.picture(width, height);
            opened.headless.press(key);
            assert_eq!(opened.events(), [], "the key reached a control");
            // The page is there, and the keyboard on none of its controls or places.
            assert!(!opened.controls().is_empty(), "no page after the key");
            assert!(
                opened
                    .focused_node()
                    .is_none_or(|node| !node.is_control() && !node.is_place()),
                "the key moved the keyboard to {:?}",
                opened.focused()
            );
            opened.settle();
            assert_eq!(
                opened.headless.picture(width, height).difference(&ended),
                None,
                "not the end picture"
            );
            // The next keys are the page's: Tab starts in the rail, and Enter opens its row.
            opened.headless.press(Key::Tab);
            assert!(opened.focus_is_in_rail());
            opened.headless.press(Key::Return);
            assert_eq!(opened.events(), [Event::Back]);
        })
        .join()
        .expect("the window of this key");
    }
}

/// W5-c: with less motion the window opens on its end picture, the stars filled and the last one
/// glowing where all six are full.
#[test]
fn with_less_motion_the_window_opens_on_its_end_picture() {
    let (width, height) = SIZES[0];
    for (what, screen) in [
        ("two stars", screens::found()),
        ("all six", with_readiness(screens::found(), true, 100, 100)),
    ] {
        let ended = settled(&screen, SIZES[0]);
        thread::spawn(move || {
            let headless = HeadlessWindow::install();
            let window = AppWindow::new().expect("create the window");
            context::with_existing_context(|context| {
                context.set_motion_preference(MotionPreference::Reduced);
            })
            .expect("a window is open");
            window.display(&screen);
            window.show().expect("show the window");
            // The window gets its size, as it does from the desktop before it is drawn.
            headless.resize(width, height);
            let first = headless.picture(width, height);
            assert_eq!(first.difference(&ended), None, "{what}: the first picture");
            assert!(
                !window.window().has_active_animations(),
                "{what}: something moves"
            );
            // A fill change and the glow end at once too.
            let mut emptier = screen.clone();
            emptier.exe = Slot::Empty;
            let emptied = settled(&emptier, SIZES[0]);
            window.display(&emptier);
            assert_eq!(
                headless.picture(width, height).difference(&emptied),
                None,
                "{what}: a star emptied"
            );
        })
        .join()
        .expect("the window with less motion");
    }
}

/// W5-d: each star shows its part of the way to the first game.
#[test]
fn stars_show_readiness_star_by_star() {
    let dir = pictures();
    let found = screens::found;
    let folder_only = Screen {
        exe: Slot::Empty,
        ..found()
    };
    let exe_only = Screen {
        folder: Slot::Empty,
        ..found()
    };
    // The state, what it holds, and how full each star is.
    let examples: [(&str, Screen, [f32; 6]); 11] = [
        ("empty", Screen::default(), [0.0; 6]),
        (
            "both-found",
            with_readiness(found(), false, 0, 100),
            [1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        ),
        (
            "checked",
            with_readiness(found(), true, 0, 100),
            [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        ),
        (
            "half-the-bytes",
            with_readiness(found(), true, 50, 100),
            [1.0, 1.0, 1.0, 1.0, 0.5, 0.0],
        ),
        // 170 of 300 are 1.7 of the three stars the bytes fill.
        (
            "most-of-the-bytes",
            with_readiness(found(), true, 170, 300),
            [1.0, 1.0, 1.0, 1.0, 0.7, 0.0],
        ),
        (
            "back-without-wayland",
            with_readiness(found(), false, 100, 100),
            [1.0, 1.0, 0.0, 1.0, 1.0, 1.0],
        ),
        (
            "all-there",
            with_readiness(found(), true, 100, 100),
            [1.0; 6],
        ),
        (
            "folder-alone",
            with_readiness(folder_only, true, 100, 100),
            [1.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        ),
        (
            "exe-alone",
            with_readiness(exe_only, false, 0, 0),
            [0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        ),
        // The exe was not found: its slot holds no exe.
        (
            "exe-not-found",
            with_readiness(screens::stuck(), true, 0, 100),
            [1.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        ),
        // More bytes than the parts have, and bytes of parts nobody knows.
        (
            "more-than-all",
            with_readiness(found(), true, 300, 100),
            [1.0; 6],
        ),
    ];
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (name, screen, expected) in examples {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{name}-{width}x{height}.ppm")));
            assert_fills(
                &opened,
                &picture,
                expected,
                &format!("{name} at {width}x{height}"),
            );
        }
    }
    // Bytes of parts nobody knows fill nothing.
    opened.display(&with_readiness(found(), true, 5, 0));
    let (width, height) = SIZES[0];
    opened.headless.resize(width, height);
    opened.settle();
    assert_fills(
        &opened,
        &opened.headless.picture(width, height),
        [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        "bytes without a total",
    );
}

/// W5-e: a fill eases to its new place, forward and back; all six full make the last one warm and
/// glow, and one star less takes both away again.
#[test]
fn each_fill_change_eases_and_the_last_star_glows_while_all_are_full() {
    let (width, height) = SIZES[0];
    let checked = with_readiness(screens::found(), true, 0, 300);
    let opened = Opened::new(&checked, SIZES[0]);
    let read = || fills(&opened, &opened.headless.picture(width, height));

    // Forward: a third of the bytes fills the fourth star.
    assert_fills(
        &opened,
        &opened.headless.picture(width, height),
        [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        "before",
    );
    opened
        .window
        .display(&with_readiness(screens::found(), true, 100, 300));
    let [.., at_once, _, _] = read();
    assert!(at_once <= 0.12, "the fourth star jumps to {at_once}");
    opened.headless.advance(Duration::from_millis(45));
    let [.., on_the_way, _, _] = read();
    assert!(
        0.2 < on_the_way && on_the_way < 0.86,
        "the fourth star at {on_the_way} after a tenth of its time"
    );
    opened.headless.advance(Duration::from_millis(405));
    let [.., arrived, _, _] = read();
    assert!(
        (arrived - 1.0).abs() <= NEAR,
        "the fourth star ends at {arrived}"
    );

    // Back: the exe's slot emptied empties the second star.
    let mut emptied = with_readiness(screens::found(), true, 100, 300);
    emptied.exe = Slot::Empty;
    opened.window.display(&emptied);
    let [_, at_once, ..] = read();
    assert!(
        (at_once - 1.0).abs() <= NEAR,
        "the second star jumps to {at_once}"
    );
    opened.headless.advance(Duration::from_millis(45));
    let [_, on_the_way, ..] = read();
    assert!(
        0.14 < on_the_way && on_the_way < 0.8,
        "the second star at {on_the_way} after a tenth of its time"
    );
    opened.settle();
    let [_, arrived, ..] = read();
    assert!(arrived <= 0.1, "the second star ends at {arrived}");

    // All six full: the last one turns lighter, and its glow lights the page beside it.
    let almost = with_readiness(screens::found(), true, 250, 300);
    let all = with_readiness(screens::found(), true, 300, 300);
    opened.display(&almost);
    let before = opened.headless.picture(width, height);
    opened.display(&all);
    let glowing = opened.headless.picture(width, height);
    glowing.write(&pictures().join(format!("ready-{width}x{height}.ppm")));
    let last = star_box(opened.stars().edges, 5);
    let star = last.right - last.left;
    let (across, down) = last.centre();
    let inside = glowing.pixel(across as usize, down as usize);
    assert!(
        inside[1] >= 180 && is_filled(inside),
        "the last star is not the lighter pink: {inside:?}"
    );
    let beside = (0.62_f32.mul_add(star, across) as usize, down as usize);
    let lit = |picture: &Picture| {
        let [red, green, blue] = picture.pixel(beside.0, beside.1);
        u32::from(red) + u32::from(green) + u32::from(blue)
    };
    assert!(
        lit(&glowing) >= lit(&before) + 15,
        "no glow beside the last star: {} from {}",
        lit(&glowing),
        lit(&before)
    );
    // One star less: back as it was.
    opened.display(&almost);
    assert_eq!(
        opened.headless.picture(width, height).difference(&before),
        None,
        "the glow stays"
    );

    // With less motion each of these changes ends at once.
    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    opened.window.display(&all);
    assert_eq!(
        opened.headless.picture(width, height).difference(&glowing),
        None,
        "the glow rises slowly with less motion"
    );
    opened.window.display(&almost);
    assert_eq!(
        opened.headless.picture(width, height).difference(&before),
        None,
        "the glow goes slowly with less motion"
    );
}

/// W5-f: at rest the stars and the last one's glow lie on nothing of the page, in every state at
/// both sizes, and nothing moves or ticks while the screen stays as it is.
#[test]
fn stars_at_rest_lie_on_nothing_and_hold_still() {
    let full = |screen: Screen| with_readiness(screen, true, 100, 100);
    let states: Vec<(String, Screen)> = screens::all()
        .into_iter()
        .flat_map(|(state, screen)| {
            [
                (state.to_owned(), screen.clone()),
                (format!("{state}, all six full"), full(screen)),
            ]
        })
        .collect();
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (state, screen) in states {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{state} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            opened.headless.picture(width, height);
            let row = opened.stars().edges;
            let window = Edges {
                left: 0.0,
                top: 0.0,
                right: f32::from(width),
                bottom: f32::from(height),
            };
            assert!(window.contains(row), "{what}: {row:?} leaves the window");
            // The glow reaches three quarters of a star past the last one, all around.
            let last = star_box(row, 5);
            let reach = 0.75 * (row.bottom - row.top);
            let glow = Edges {
                left: last.left - reach,
                top: last.top - reach,
                right: last.right + reach,
                bottom: last.bottom + reach,
            };
            for text in opened.texts() {
                assert!(
                    !row.overlaps(text.edges) && !glow.overlaps(text.edges),
                    "{what}: the stars on {text:?}"
                );
            }
            for control in opened.controls().into_iter().chain(opened.places()) {
                assert!(
                    !row.overlaps(control.edges) && !glow.overlaps(control.edges),
                    "{what}: the stars on {control:?}"
                );
            }
            assert!(
                !opened.window.window().has_active_animations(),
                "{what}: something moves"
            );
            assert_eq!(
                slint::platform::duration_until_next_timer_update(),
                None,
                "{what}: a timer runs"
            );
        }
    }
}

/// W5-g: the pool float has left the window, the markup and the drawings.
#[test]
fn the_pool_float_has_left_the_window_and_the_tree() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (state, screen) in screens::all() {
        opened.display(&screen);
        let images = tree::images(&opened.window);
        assert!(
            images.is_empty(),
            "{state}: a picture in the window: {images:?}"
        );
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for entry in fs::read_dir(root.join("assets")).expect("list the drawings") {
        let name = entry.expect("a drawing").file_name();
        assert!(
            !name.to_string_lossy().starts_with("float"),
            "{} is still there",
            name.to_string_lossy()
        );
    }
    // The float's own names; `float` alone is a type of the markup.
    let names_the_float = |markup: &str| {
        let markup = markup.to_lowercase();
        ["pool", "float-"].iter().any(|word| markup.contains(word))
    };
    assert!(names_the_float(
        "import { PoolFloat } from \"pool-float.slint\";"
    ));
    assert!(names_the_float(
        "source: @image-url(\"../assets/float-full.svg\");"
    ));
    assert!(!names_the_float("in property <float> share;"));
    let mut files = 0;
    for entry in fs::read_dir(root.join("ui")).expect("list the markup") {
        let file = entry.expect("a file of the markup").path();
        if file
            .extension()
            .is_none_or(|extension| extension != "slint")
        {
            continue;
        }
        files += 1;
        let markup = fs::read_to_string(&file).expect("read the markup");
        assert!(
            !names_the_float(&markup),
            "{}: still names the float",
            file.display()
        );
    }
    assert!(files >= 5, "{files} files of markup");
}

/// W5-h: a screen reader reads the row as one progress indicator that says how many are full.
#[test]
fn a_screen_reader_reads_the_stars_as_one_thing_with_how_many_are_full() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (screen, value) in [
        (Screen::default(), "0 of 6"),
        (screens::found(), "2 of 6"),
        (with_readiness(screens::found(), true, 0, 100), "3 of 6"),
        (with_readiness(screens::found(), true, 50, 100), "4.5 of 6"),
        (with_readiness(screens::found(), true, 60, 100), "4.8 of 6"),
        (with_readiness(screens::found(), false, 100, 100), "5 of 6"),
        (with_readiness(screens::found(), true, 100, 100), "6 of 6"),
    ] {
        opened.display(&screen);
        let stars = opened.stars();
        assert_eq!(
            (stars.name.as_str(), stars.value.as_str()),
            ("Readiness", value)
        );
        // One node for all six: no star is a thing of its own.
        let inside: Vec<_> = opened
            .nodes()
            .into_iter()
            .filter(|node| stars.edges.contains(node.edges) && node.edges != stars.edges)
            .collect();
        assert_eq!(inside, [], "{value}");
    }
}
