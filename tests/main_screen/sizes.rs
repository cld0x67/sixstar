//! The window at every size: the measures of its three measured windows and what lies between
//! them, the interface size a person sets, the ground behind the page, and a picture of every
//! place.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sixstar::ui::{Event, INTERFACE_SIZES, Page, Screen, Section, Spot};
use slint::ComponentHandle;

use crate::common::screens;
use crate::common::tree::{self, Edges};
use crate::common::{Picture, Rgb};
use crate::look::lowest_contrast_clear_of_others;
use crate::opened::Opened;

/// The sizes a window is checked at: the smallest one, the measured one, two between that and the
/// largest, and the largest, which is the full screen of such a display.
const WINDOWS: [(u16, u16); 5] = [
    (760, 560),
    (1000, 680),
    (1280, 800),
    (1920, 1080),
    (2560, 1440),
];
/// The three windows the design is measured at, with where the rail ends, the left column's
/// start and width, and the right column's start and end.
const MEASURED: [((u16, u16), [f32; 5]); 3] = [
    ((760, 560), [148.0, 168.0, 330.0, 520.0, 744.0]),
    ((1000, 680), [190.0, 216.0, 438.0, 684.0, 976.0]),
    ((2560, 1440), [248.0, 304.0, 900.0, 1260.0, 1800.0]),
];
const D11: &str = "Sixstar couldn't save this change, so it lasts only until you close Sixstar. \
                   Check that the drive isn't full.";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn on(page: Page, screen: Screen) -> Screen {
    Screen { page, ..screen }
}

/// Every place and part of the window, each in a state that fills it.
fn every_place() -> Vec<(String, Screen)> {
    let play = screens::all()
        .into_iter()
        .map(|(state, screen)| (format!("play-{state}"), screen));
    let places = [
        ("builds", Page::Builds),
        ("mods", Page::Mods),
        ("saves", Page::Saves),
    ]
    .map(|(name, page)| (name.to_owned(), on(page, screens::found())));
    let parts = Section::ALL.map(|section| {
        (
            format!("settings-{section:?}").to_lowercase(),
            screens::settings(section),
        )
    });
    play.chain(places)
        .chain(parts)
        .chain([("settings-logs".to_owned(), screens::logs(SystemTime::now()))])
        .collect()
}

fn is_near(one: f32, other: f32) -> bool {
    (one - other).abs() < 0.01
}

/// W13-e: at its three measured sizes the page fills the window as the measures say: the rail,
/// the two columns, and at the largest the room beside them.
#[test]
fn the_page_fills_the_window_as_the_measures_say() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (index, ((width, height), [rail, left, left_width, right, right_end])) in
        MEASURED.into_iter().enumerate()
    {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        let play = opened.control("Play").edges;
        assert!(
            is_near(play.left, left) && is_near(play.right - play.left, left_width),
            "{what}: the left column at {play:?}"
        );
        let sound = opened.control("Sound").edges;
        assert!(
            is_near(sound.left, right) && is_near(sound.right, right_end),
            "{what}: the right column at {sound:?}"
        );
        let stars = opened.stars().edges;
        let heights = [34.0, 50.0, 72.0];
        assert!(
            is_near(stars.bottom - stars.top, heights[index]) && is_near(stars.left, play.left),
            "{what}: the stars at {stars:?}"
        );
        // The rail is the dark band up to its width, and the page starts right of it.
        let picture = opened.headless.picture(width, height);
        let y = usize::from(height) - 6;
        assert_eq!(
            picture.pixel(rail as usize - 3, y),
            [0x15, 0x0B, 0x29],
            "{what}: the rail"
        );
        assert_ne!(
            picture.pixel(rail as usize + 2, y),
            [0x15, 0x0B, 0x29],
            "{what}: right of the rail"
        );
        for row in opened.places() {
            assert!(row.edges.right < rail, "{what}: {row:?} leaves the rail");
        }
    }
    // The largest window leaves 760 beside the columns; no box holds the page in its middle.
    let sound = opened.control("Sound").edges;
    assert!(is_near(2560.0 - sound.right, 760.0), "{sound:?}");
    // Its letters as measured there: the title of 50, and Play's word of 36, which stands right of
    // the rail's row of the same word.
    let title = opened.text("PLAY").size;
    assert!(is_near(title, 50.0), "the title's letters are {title}");
    let word = opened
        .texts()
        .into_iter()
        .filter(|text| text.text == "Play")
        .max_by(|one, other| one.edges.left.total_cmp(&other.edges.left))
        .expect("Play's word");
    assert!(is_near(word.size, 36.0), "Play's letters are {}", word.size);
}

/// W13-e: between the measured sizes each measure grows with the window, never in a step back.
#[test]
fn the_measures_grow_evenly_between_the_measured_windows() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    // What is read at each size: the left column's start and width, the right column's start and
    // width, Play's height, a star's height and the size of the title's letters.
    let read = |width: u16, height: u16| {
        opened.headless.resize(width, height);
        opened.settle();
        let play = opened.control("Play").edges;
        let sound = opened.control("Sound").edges;
        let stars = opened.stars().edges;
        [
            play.left,
            play.right - play.left,
            sound.left,
            sound.right - sound.left,
            play.bottom - play.top,
            stars.bottom - stars.top,
            opened.text("PLAY").size,
        ]
    };
    let steps = [
        (760, 560),
        (820, 590),
        (880, 620),
        (940, 650),
        (1000, 680),
        (1280, 800),
        (1600, 960),
        (1920, 1080),
        (2240, 1260),
        (2560, 1440),
    ];
    let mut before = read(steps[0].0, steps[0].1);
    for (width, height) in &steps[1..] {
        let now = read(*width, *height);
        for (index, (now, before)) in now.iter().zip(before).enumerate() {
            assert!(
                *now > before,
                "{width}x{height}: measure {index} went from {before} to {now}"
            );
        }
        before = now;
    }
    // Halfway between two measured windows a measure stands halfway between its two values: the
    // left column's width of 438 and 900, the title of 34 and 50.
    let halfway = read(1780, 1060);
    assert!(is_near(halfway[1], 669.0), "{halfway:?}");
    assert!(is_near(halfway[6], 42.0), "{halfway:?}");
    // A window wider than the largest measured one leaves the rest beside the columns.
    let wider = read(3840, 1440);
    let largest = read(2560, 1440);
    assert_eq!(wider, largest);
}

/// W13-e: at each size, in every place, nothing is cut, overlaps or leaves the window, and no
/// letter is smaller than 11.
#[test]
fn nothing_is_cut_overlaps_or_leaves_the_window_at_any_of_the_sizes() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (place, screen) in every_place() {
        opened.display(&screen);
        for (width, height) in WINDOWS {
            let what = format!("{place} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            opened.assert_tidy_in_view(&what);
            for text in opened.texts() {
                // A text that sets no size takes the window's own, which is 12.
                assert!(
                    text.size <= 0.0 || text.size >= 10.999,
                    "{what}: letters of {} in {text:?}",
                    text.size
                );
            }
        }
    }
}

/// W13-e: on a display with 1.25, 1.5 or 2 screen pixels to a logical one, every place is laid out
/// as with one to one, at each of the three measured windows, and stays tidy.
#[test]
fn every_place_is_laid_out_the_same_at_every_display_scale() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (place, screen) in every_place() {
        opened.display(&screen);
        for ((width, height), _) in MEASURED {
            opened.headless.set_scale(1.0);
            opened.headless.resize(width, height);
            opened.settle();
            let unscaled = laid_out(&opened);
            // The same window in logical pixels, given the screen pixels its scale takes.
            for (scale, (scaled_width, scaled_height)) in [
                (1.25, (width / 4 * 5, height / 4 * 5)),
                (1.5, (width / 2 * 3, height / 2 * 3)),
                (2.0, (width * 2, height * 2)),
            ] {
                let what = format!("{place} at {width}x{height}, scale {scale}");
                opened.headless.set_scale(scale);
                opened.headless.resize(scaled_width, scaled_height);
                opened.settle();
                opened.assert_tidy_in_view(&what);
                let scaled = laid_out(&opened);
                assert_eq!(scaled.len(), unscaled.len(), "{what}");
                for ((name, edges), (unscaled_name, unscaled_edges)) in scaled.iter().zip(&unscaled)
                {
                    assert_eq!(name, unscaled_name, "{what}");
                    assert!(
                        edges.is_near(*unscaled_edges),
                        "{what}: {name} at {edges:?}, unscaled at {unscaled_edges:?}"
                    );
                }
            }
        }
    }
}

/// W13-g: a picture of every place at the smallest, the measured and the largest window, in which
/// every text stands out from what is behind it.
#[test]
fn pictures_of_every_place_at_three_sizes_with_every_text_readable() {
    let dir = pictures();
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (place, screen) in every_place() {
        opened.display(&screen);
        for (width, height) in [(760, 560), (1000, 680), (2560, 1440)] {
            let what = format!("{place} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{place}-{width}x{height}.ppm")));
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                let contrast = lowest_contrast_clear_of_others(&picture, &texts, index);
                assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
            }
        }
    }
}

/// W13-g, W13-e: Play with all six stars full and the sandbox off, at every size: the stars'
/// glow and the red line take no text's contrast.
#[test]
fn play_ready_with_the_sandbox_off_is_readable_at_every_size() {
    let dir = pictures();
    let mut screen = screens::found();
    screen.ready = sixstar::ui::Readiness {
        checked: true,
        have: 100,
        total: 100,
    };
    screen.more.advanced.sandbox_off = true;
    let opened = Opened::new(&screen, (1000, 680));
    for (width, height) in WINDOWS {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("play-ready-sandbox-off-{what}.ppm")));
        opened.assert_tidy(&what);
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast_clear_of_others(&picture, &texts, index);
            assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
        }
    }
}

/// The sun's own yellow, which nothing else in the window has.
fn is_sun([red, green, blue]: Rgb) -> bool {
    red >= 240 && green >= 200 && blue <= 150
}

/// The lit rim of the headland.
fn is_rim([red, green, blue]: Rgb) -> bool {
    red <= 110 && green >= 190 && blue >= 200
}

fn count(picture: &Picture, columns: std::ops::Range<usize>, wanted: fn(Rgb) -> bool) -> usize {
    (0..picture.height)
        .flat_map(|y| columns.clone().map(move |x| (x, y)))
        .filter(|&(x, y)| wanted(picture.pixel(x, y)))
        .count()
}

/// W13-j: the ground is drawn in the window's own shapes: the skyline along the bottom at every
/// size, and the sunset beside the columns once a large window leaves room there.
#[test]
fn the_ground_shows_the_skyline_and_at_full_screen_the_sunset_beside_the_columns() {
    let dir = pictures();
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (place, screen) in every_place() {
        opened.display(&screen);
        let images = tree::images(&opened.window);
        assert!(
            images.is_empty(),
            "{place}: a picture file in the window: {images:?}"
        );
    }
    opened.display(&screens::found());
    for (width, height) in WINDOWS {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("ground-{what}.ppm")));
        let play = opened.control("Play").edges;
        let sound = opened.control("Sound").edges;
        // The street along the bottom edge, in the gap between the columns: the darkest of the
        // skyline's tones, and darker than the page over the roofs.
        let gap = f32::midpoint(play.right, sound.left) as usize;
        let street = picture.pixel(gap, usize::from(height) - 3);
        assert_eq!(street, [0x2B, 0x1A, 0x37], "{what}: the street");
        let sky = picture.pixel(gap, usize::from(height) / 4);
        assert!(
            u32::from(sky[0]) > u32::from(street[0]) + 30,
            "{what}: the page at {sky:?} over the street"
        );
        // The sunset stands beside the columns, where a window is large enough to leave room.
        let columns_end = sound.right as usize;
        let beside = columns_end..usize::from(width);
        assert_eq!(
            count(&picture, 0..columns_end, is_sun) + count(&picture, 0..columns_end, is_rim),
            0,
            "{what}: the sunset behind the columns"
        );
        let (sun, rim) = (
            count(&picture, beside.clone(), is_sun),
            count(&picture, beside, is_rim),
        );
        if width >= 1920 {
            assert!(
                sun > 2000 && rim > 100,
                "{what}: {sun} of the sun, {rim} of the rim"
            );
        } else {
            assert_eq!((sun, rim), (0, 0), "{what}: a sunset in the window");
        }
    }
}

/// Every text and control of the window with where it stands.
fn laid_out(opened: &Opened) -> Vec<(String, Edges)> {
    let texts = opened
        .texts()
        .into_iter()
        .map(|text| (text.text, text.edges));
    let controls = opened
        .controls()
        .into_iter()
        .chain(opened.places())
        .map(|node| (node.name, node.edges));
    texts.chain(controls).collect()
}

/// W13-k: the interface size draws the whole interface larger or smaller: in a window as much
/// larger or smaller, everything stands at the same place of it.
#[test]
fn interface_size_draws_the_same_layout_larger_or_smaller() {
    let dir = pictures();
    assert_eq!(INTERFACE_SIZES, [75, 90, 100, 110, 125, 150]);
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (name, screen) in [
        ("play", screens::found()),
        ("settings", screens::settings(Section::Proton)),
    ] {
        opened.headless.resize(1000, 680);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let designed = laid_out(&opened);
        for (index, percent) in INTERFACE_SIZES.into_iter().enumerate() {
            let what = format!("{name} at {percent}%");
            let factor = f32::from(percent) / 100.0;
            let mut sized = screen.clone();
            sized.more.window.interface_size = index;
            // The measured window of 1000 by 680, as much larger or smaller.
            let (width, height) = (10 * percent, percent * 34 / 5);
            opened.headless.resize(width, height);
            opened.display(&sized);
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("interface-{name}-{percent}.ppm")));
            let shown = laid_out(&opened);
            assert_eq!(shown.len(), designed.len(), "{what}");
            for ((text, edges), (designed_text, designed_edges)) in shown.iter().zip(&designed) {
                assert_eq!(text, designed_text, "{what}");
                let scaled = [
                    (edges.left, designed_edges.left),
                    (edges.top, designed_edges.top),
                    (edges.right, designed_edges.right),
                    (edges.bottom, designed_edges.bottom),
                ];
                // Within the two pixels that lengths rounded to whole ones move apart.
                assert!(
                    scaled
                        .iter()
                        .all(|(shown, designed)| (shown - designed * factor).abs() <= 2.0),
                    "{what}: {text} at {edges:?}, designed at {designed_edges:?}"
                );
            }
            // Larger means larger: the title's letters grow with the factor.
            let title = if name == "play" { "PLAY" } else { "SETTINGS" };
            let (letters, designed) = (opened.text(title).size, 34.0 * factor);
            assert!(
                (letters - designed).abs() < 0.01,
                "{what}: the title's letters are {letters}"
            );
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// W13-k: the two parts of Settings show the kept values, report a change, and their Back to
/// recommended is off while they hold the recommended ones.
#[test]
fn interface_size_and_start_maximized_show_their_values_and_report_changes() {
    let at = |index: usize, changed: bool| {
        let mut screen = screens::settings(Section::InterfaceSize);
        screen.more.window.interface_size = index;
        screen.more.window.size_changed = changed;
        screen
    };
    let opened = Opened::new(&at(2, false), (1000, 680));
    opened.text("INTERFACE SIZE");
    opened.text("100%");
    for (name, event) in [
        ("Smaller interface", Event::InterfaceSize(1)),
        ("Larger interface", Event::InterfaceSize(3)),
    ] {
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(
            opened.events(),
            std::slice::from_ref(&event),
            "click {name}"
        );
        opened.clear_focus();
        opened.tab_to(name);
        opened.headless.press(slint::platform::Key::Return);
        assert_eq!(opened.events(), [event], "Enter on {name}");
    }
    let recommended = opened.control("Back to recommended");
    assert!(!recommended.enabled);
    opened.headless.click(recommended.edges.centre());
    assert_eq!(opened.events(), []);

    // At either end the arrow that leads further is off.
    for (index, shown, off, on, event) in [
        (
            0,
            "75%",
            "Smaller interface",
            "Larger interface",
            Event::InterfaceSize(1),
        ),
        (
            5,
            "150%",
            "Larger interface",
            "Smaller interface",
            Event::InterfaceSize(4),
        ),
    ] {
        // Drawn as designed, so that the controls stand where the pointer looks for them.
        let mut screen = at(index, true);
        opened.display(&screen);
        opened
            .headless
            .resize(10 * INTERFACE_SIZES[index], INTERFACE_SIZES[index] * 34 / 5);
        opened.settle();
        opened.text(shown);
        let end = opened.control(off);
        assert!(!end.enabled, "{shown}: {off}");
        opened.headless.click(end.edges.centre());
        opened.invoke(off);
        assert_eq!(opened.events(), [], "{shown}: {off}");
        opened.headless.click(opened.control(on).edges.centre());
        assert_eq!(opened.events(), [event], "{shown}: {on}");
        opened
            .headless
            .click(opened.control("Back to recommended").edges.centre());
        assert_eq!(
            opened.events(),
            [Event::Recommended(Section::InterfaceSize)],
            "{shown}"
        );
        // A change that could not be saved says so under its row.
        screen.more.unsaved = Some(Spot::InterfaceSize);
        opened.display(&screen);
        let words = opened.words();
        let said = words.iter().position(|word| word == D11);
        assert_eq!(
            said.map(|said| words[said - 1].as_str()),
            Some("Interface size"),
            "{shown}: {words:?}"
        );
    }

    opened.headless.resize(1000, 680);
    let mut screen = screens::settings(Section::StartMaximized);
    opened.display(&screen);
    opened.text("START MAXIMIZED");
    // The part's row in the list of Settings has the name its switch would have.
    let switch = opened.control("Start the window maximized");
    assert_eq!(switch.checked, Some(false));
    opened.headless.click(switch.edges.centre());
    assert_eq!(opened.events(), [Event::StartMaximized(true)]);
    assert!(!opened.control("Back to recommended").enabled);
    screen.more.window.start_maximized = true;
    screen.more.window.maximized_changed = true;
    screen.more.unsaved = Some(Spot::StartMaximized);
    opened.display(&screen);
    let switch = opened.control("Start the window maximized");
    assert_eq!(switch.checked, Some(true));
    opened.headless.click(switch.edges.centre());
    assert_eq!(opened.events(), [Event::StartMaximized(false)]);
    opened.invoke("Back to recommended");
    assert_eq!(
        opened.events(),
        [Event::Recommended(Section::StartMaximized)]
    );
    opened.text(D11);
}

/// W13-k: a screen that asks for it maximizes the window, and no other one does.
#[test]
fn the_first_screen_of_a_start_that_asks_for_it_maximizes_the_window() {
    let opened = Opened::new(&screens::found(), (1000, 680));
    assert!(!opened.window.window().is_maximized());
    let mut kept = screens::found();
    kept.more.window.start_maximized = true;
    opened.display(&kept);
    assert!(
        !opened.window.window().is_maximized(),
        "the kept setting alone maximized the window"
    );
    opened.display(&Screen {
        maximize: true,
        ..kept
    });
    assert!(opened.window.window().is_maximized());
}
