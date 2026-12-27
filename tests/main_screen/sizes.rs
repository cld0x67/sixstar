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
use crate::look::lowest_contrast;
use crate::opened::Opened;

const WINDOWS: [(u16, u16); 6] = [
    (760, 560),
    (1000, 680),
    (1280, 800),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];
/// The three windows the design is measured at, with where the rail ends, the left column's
/// start and width, and the right column's start and end.
const MEASURED: [((u16, u16), [f32; 5]); 3] = [
    ((760, 560), [148.0, 168.0, 330.0, 520.0, 744.0]),
    ((1000, 680), [190.0, 216.0, 438.0, 684.0, 976.0]),
    ((2560, 1440), [248.0, 304.0, 1300.0, 1660.0, 2420.0]),
];
/// The card of the played build, which is as wide as the right column.
const RIGHT_COLUMN: &str = "Build: larp (official)";
const D11: &str = "Couldn't save changes.";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn on(page: Page, screen: Screen) -> Screen {
    Screen { page, ..screen }
}

/// Every place and part of the window, each in a state that fills it.
pub(crate) fn every_place() -> Vec<(String, Screen)> {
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
        let field = opened.control("Change game exe").edges;
        assert!(
            is_near(play.left, left)
                && is_near(field.left, left)
                && is_near(field.right - field.left, left_width),
            "{what}: the left column at {field:?}, Play at {play:?}"
        );
        let build = opened.control(RIGHT_COLUMN).edges;
        assert!(
            is_near(build.left, right) && is_near(build.right, right_end),
            "{what}: the right column at {build:?}"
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
    // The largest window's letters as measured there: the title of 50, and Play's word of 66, which
    // stands right of the rail's row of the same word.
    let title = opened.text("PLAY").size;
    assert!(is_near(title, 50.0), "the title's letters are {title}");
    let word = opened
        .texts()
        .into_iter()
        .filter(|text| text.text == "Play")
        .max_by(|one, other| one.edges.left.total_cmp(&other.edges.left))
        .expect("Play's word");
    assert!(is_near(word.size, 66.0), "Play's letters are {}", word.size);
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
        let field = opened.control("Change game exe").edges;
        let build = opened.control(RIGHT_COLUMN).edges;
        let stars = opened.stars().edges;
        [
            field.left,
            field.right - field.left,
            build.left,
            build.right - build.left,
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
    // left column's width of 438 and 1300, the title of 34 and 50.
    let halfway = read(1780, 1060);
    assert!(is_near(halfway[1], 869.0), "{halfway:?}");
    assert!(is_near(halfway[6], 42.0), "{halfway:?}");
    // A window wider than the largest measured one leaves the rest beside the columns.
    let wider = read(3840, 1440);
    let largest = read(2560, 1440);
    assert_eq!(wider, largest);
}

#[test]
fn the_whole_page_grows_with_the_shorter_ratio_and_tracks_the_pointer() {
    let opened = Opened::new(&screens::found(), (2560, 1440));
    // Screen pixels, desktop scale and the expected multiple of the 2560 by 1440 layout.
    for (width, height, desktop, multiple) in [
        (2560, 1440, 1.0, 1.0),
        (3840, 1440, 1.0, 1.0),
        (2576, 1449, 1.0, 1.00625),
        (3840, 2160, 1.0, 1.5),
        (3840, 2160, 1.25, 1.2),
        (3840, 2160, 1.5, 1.0),
        (7680, 4320, 2.0, 1.5),
        (5120, 1800, 1.0, 1.25),
        (3200, 2880, 1.0, 1.25),
        (2560, 2880, 1.0, 1.0),
        (5120, 2880, 1.0, 2.0),
        (2560, 1440, 1.0, 1.0),
    ] {
        opened.headless.set_scale(desktop);
        opened.headless.resize(width, height);
        opened.settle();
        let play = opened.control("Play").edges;
        let sound = opened.control("Sound").edges;
        let rail = opened.place("Settings").edges;
        let stars = opened.stars().edges;
        for (actual, expected) in [
            (rail.left, 15.36),
            (rail.right, 230.08),
            (play.left, 304.0),
            // The bar of 1300 less the 48 its chevron stands in from the end, and room for its step.
            (play.right, 1563.68),
            (play.bottom - play.top, 208.0),
            (sound.left, 1660.0),
            (sound.right, 1904.0),
            (opened.text("PLAY").size, 50.0),
            (opened.text("Balanced").size, 40.0),
            (stars.left, 304.0),
            (stars.bottom - stars.top, 72.0),
            (f32::from(height) / desktop - stars.bottom, 58.0),
        ] {
            assert!(
                is_near(actual / multiple, expected),
                "{width}x{height} at {desktop}: {actual} instead of {expected} x {multiple}"
            );
        }
        let exe = opened.control("Change game exe").edges;
        assert!(is_near(exe.right / multiple, 1604.0));
        opened.headless.click((1600.0 * multiple, exe.centre().1));
        assert_eq!(opened.events(), [Event::ChooseExe]);
        opened.headless.click((1560.0 * multiple, play.centre().1));
        assert_eq!(opened.events(), [Event::Play]);
        // Right of the bar's white.
        opened.headless.click((1600.0 * multiple, play.centre().1));
        assert_eq!(opened.events(), []);
        opened.headless.click((1900.0 * multiple, sound.centre().1));
        assert_eq!(
            opened.events(),
            [Event::Allow(sixstar::ui::Access::Sound, false)]
        );
        // Between two tiles.
        opened.headless.click((1911.0 * multiple, sound.centre().1));
        assert_eq!(opened.events(), []);
    }
}

#[test]
fn a_keyboard_ring_stays_on_play_across_display_moves() {
    let opened = Opened::new(&screens::found(), (2560, 1440));
    opened.tab_to("Play");
    for (desktop, width, height, reach, border) in [
        (1.0, 3840, 2160, 9.6, 3.84),
        (1.25, 3840, 2160, 7.68, 3.072),
        (2.0, 5120, 2880, 6.4, 2.56),
        (1.0, 2560, 1440, 6.4, 2.56),
    ] {
        opened.headless.set_scale(desktop);
        opened.headless.resize(width, height);
        opened.settle();
        let play = opened.control("Play").edges;
        assert_eq!(opened.focused_node().expect("keyboard focus").edges, play);
        let ring = Edges {
            left: play.left - reach,
            top: play.top - reach,
            right: play.right + reach,
            bottom: play.bottom + reach,
        };
        assert!(
            tree::borders(&opened.window)
                .into_iter()
                .any(|(area, line)| area.is_near(ring) && is_near(line, border))
        );
        assert_eq!(opened.events(), []);
        opened.headless.press(slint::platform::Key::Return);
        assert_eq!(opened.events(), [Event::Play]);
    }
}

#[test]
fn moving_a_maximized_window_preserves_the_manual_size_at_each_scale() {
    let opened = Opened::new(&screens::found(), (2560, 1440));
    opened.window.window().set_maximized(true);
    for (index, percent) in INTERFACE_SIZES.into_iter().enumerate() {
        let mut screen = screens::found();
        screen.more.window.interface_size = index;
        let measures = || {
            let play = opened.control("Play").edges;
            let sound = opened.control("Sound").edges;
            let stars = opened.stars().edges;
            [
                play.left,
                play.right,
                play.bottom - play.top,
                sound.left,
                sound.right,
                stars.bottom - stars.top,
                opened.text("PLAY").size,
                opened.text("Balanced").size,
            ]
        };
        opened.headless.set_scale(1.0);
        opened.headless.resize(2560, 1440);
        on_display(&opened, (2560.0, 1440.0));
        opened.display(&screen);
        let reference = measures();
        for (desktop, multiple) in [(1.0, 1.5), (1.5, 1.0), (1.25, 1.2), (1.0, 1.5)] {
            opened.headless.set_scale(desktop);
            opened.headless.resize(3840, 2160);
            on_display(&opened, (3840.0 / desktop, 2160.0 / desktop));
            opened.settle();
            for (shown, base) in measures().into_iter().zip(reference) {
                assert!(
                    is_near(shown / multiple, base),
                    "{percent}% at {desktop}: {shown} vs {base}"
                );
            }
            assert_eq!(window_size(&opened), (3840, 2160));
            assert_eq!(opened.events(), []);
        }
        opened.display(&keeping(index));
        opened.text(&format!("{percent}%"));
    }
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
            // The Graphics page's list draws only the rows in view, so how many it holds at its
            // bottom edge can differ by one between scales; what stands above that edge is the
            // page's layout.
            let settled = |items: Vec<(String, Edges)>| -> Vec<(String, Edges)> {
                if place == "settings-graphics" {
                    items
                        .into_iter()
                        .filter(|(_, edges)| edges.top < f32::from(height) * 0.6)
                        .collect()
                } else {
                    items
                }
            };
            let unscaled = settled(laid_out(&opened));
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
                let scaled = settled(laid_out(&opened));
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
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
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
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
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

pub(crate) fn assert_only_rail_mark(opened: &Opened, place: &str) {
    let images = tree::images(&opened.window);
    let [(area, image)] = images.as_slice() else {
        panic!("{place}: expected one picture in the rail: {images:?}");
    };
    let name = opened.text("SIXSTAR").edges;
    assert!(area.right < name.left && area.top < name.bottom && name.top < area.bottom);
    let icon = slint::Image::load_from_path(Path::new("assets/icon.svg")).expect("icon");
    let bitmap = image.to_rgba8().expect("rail mark");
    assert_eq!(
        bitmap.as_bytes(),
        icon.to_rgba8().expect("icon pixels").as_bytes()
    );
    opened.headless.click(area.centre());
    assert_eq!(opened.events(), [], "{place}: the mark is a button");
}

#[test]
fn the_skyline_and_palms_span_the_whole_page_at_every_size() {
    let dir = pictures();
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (place, screen) in every_place() {
        opened.display(&screen);
        assert_only_rail_mark(&opened, &place);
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
        let page = play.left as usize..picture.width;
        assert_eq!(count(&picture, 0..picture.width, is_sun), 0, "{what}");
        assert_eq!(count(&picture, 0..picture.width, is_rim), 0, "{what}");
        assert!(
            count(&picture, page.clone(), |rgb| rgb == [47, 29, 60]) > 100,
            "{what}: palms"
        );
        let quarter = page.len() / 4;
        for part in 0..4 {
            let left = page.start + quarter * part;
            let roofs = count(&picture, left..left + quarter, |rgb| rgb == [57, 37, 72]);
            assert!(roofs > 100, "{what}: no skyline in quarter {part}");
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

/// The window's own size on the desktop.
fn window_size(opened: &Opened) -> (u32, u32) {
    let size = opened.window.window().size();
    (size.width, size.height)
}

/// Tells the window the display it is on, as the window system does; 0 by 0 stands for one
/// nobody knows.
fn on_display(opened: &Opened, (width, height): (f32, f32)) {
    opened.window.set_display_width(width);
    opened.window.set_display_height(height);
}

/// The Launcher tab of Settings, keeping the interface size at `index` of [`INTERFACE_SIZES`].
fn keeping(index: usize) -> Screen {
    let mut screen = screens::settings(Section::Launcher);
    screen.more.window.interface_size = index;
    screen.more.window.changed = index != 2;
    screen
}

/// W13-k: the interface size draws the whole interface larger or smaller, and the window follows
/// by itself: as much larger or smaller, with everything at the same place of it.
#[test]
fn interface_size_draws_the_same_layout_larger_or_smaller() {
    let dir = pictures();
    assert_eq!(INTERFACE_SIZES, [75, 90, 100, 110, 125, 150]);
    // The measured window of 1000 by 680 at each of these sizes.
    let windows: [(u16, u16); 6] = [
        (750, 510),
        (900, 612),
        (1000, 680),
        (1100, 748),
        (1250, 850),
        (1500, 1020),
    ];
    let opened = Opened::new(&screens::found(), (1000, 680));
    for (name, screen) in [
        ("play", screens::found()),
        ("settings", screens::settings(Section::Proton)),
    ] {
        // As designed, in the measured window, whatever size was drawn before.
        let measured = || {
            opened.display(&screen);
            opened.headless.resize(1000, 680);
            opened.settle();
        };
        measured();
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let designed = laid_out(&opened);
        for (index, (percent, (width, height))) in
            INTERFACE_SIZES.into_iter().zip(windows).enumerate()
        {
            let what = format!("{name} at {percent}%");
            let factor = f32::from(percent) / 100.0;
            let mut sized = screen.clone();
            sized.more.window.interface_size = index;
            measured();
            // Nobody but the window itself gives it its new size.
            opened.display(&sized);
            assert_eq!(
                window_size(&opened),
                (u32::from(width), u32::from(height)),
                "{what}: the window"
            );
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("interface-{name}-{percent}.ppm")));
            let shown = laid_out(&opened);
            assert_eq!(shown.len(), designed.len(), "{what}");
            // Within the two pixels that lengths rounded to whole ones move apart: whole pixels
            // of the design, which a size above 100% draws larger than the window's own, and
            // whole pixels of the window, which a text's height is rounded up to.
            let near = 2.0f32.mul_add(factor.max(1.0), 0.01);
            for ((text, edges), (designed_text, designed_edges)) in shown.iter().zip(&designed) {
                assert_eq!(text, designed_text, "{what}");
                let scaled = [
                    (edges.left, designed_edges.left),
                    (edges.top, designed_edges.top),
                    (edges.right, designed_edges.right),
                    (edges.bottom, designed_edges.bottom),
                ];
                assert!(
                    scaled
                        .iter()
                        .all(|(shown, designed)| (shown - designed * factor).abs() <= near),
                    "{what}: {text} at {edges:?}, designed at {designed_edges:?}"
                );
            }
            // Every border stays a screen pixel wide, so the off switch keeps its outline and a
            // field its edge at the smaller sizes too.
            for (edges, width) in tree::borders(&opened.window) {
                assert!(width >= 1.0, "{what}: a border of {width} at {edges:?}");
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

/// W13-k: the Launcher tab shows the kept values, reports a change, and its reset button shows
/// only while they differ from the recommended ones.
#[test]
fn interface_size_and_start_maximized_show_their_values_and_report_changes() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    opened.text("LAUNCHER");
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
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "Reset to recommended"),
        "a reset with the recommended values"
    );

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
        // The window follows its interface, so the controls stand where the pointer looks for them.
        let mut screen = keeping(index);
        opened.display(&screen);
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
            .click(opened.control("Reset to recommended").edges.centre());
        assert_eq!(
            opened.events(),
            [Event::Recommended(Section::Launcher)],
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

    // The measured window again, once its interface is back at 100%.
    let mut screen = screens::settings(Section::Launcher);
    opened.display(&screen);
    opened.headless.resize(1000, 680);
    opened.settle();
    opened.text("LAUNCHER");
    // The switch of the Start maximized row reports its change.
    let switch = opened.control("Start maximized");
    assert_eq!(switch.checked, Some(false));
    opened.headless.click(switch.edges.centre());
    assert_eq!(opened.events(), [Event::StartMaximized(true)]);
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "Reset to recommended"),
        "a reset with the recommended values"
    );
    screen.more.window.start_maximized = true;
    screen.more.window.changed = true;
    screen.more.unsaved = Some(Spot::StartMaximized);
    opened.display(&screen);
    let switch = opened.control("Start maximized");
    assert_eq!(switch.checked, Some(true));
    opened.headless.click(switch.edges.centre());
    assert_eq!(opened.events(), [Event::StartMaximized(false)]);
    opened.invoke("Reset to recommended");
    assert_eq!(opened.events(), [Event::Recommended(Section::Launcher)]);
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

/// W13-k: the picker offers the sizes whose smallest window the display has room for, and a
/// larger one kept from another display is drawn at the largest of them.
#[test]
fn interface_size_offers_only_the_sizes_the_display_has_room_for() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    // The display, the place of the size kept, the size drawn, and whether a larger one is on
    // offer. The smallest window of 125% is 950 by 700, and that of 150% is 1140 by 840.
    for ((width, height), kept, drawn, larger) in [
        ((1366.0, 768.0), 4, "125%", false),
        ((1366.0, 768.0), 5, "125%", false),
        ((1366.0, 768.0), 3, "110%", true),
        ((1140.0, 840.0), 5, "150%", false),
        ((1139.0, 840.0), 5, "125%", false),
        ((1140.0, 839.0), 5, "125%", false),
        ((1920.0, 1080.0), 4, "125%", true),
        // Nobody knows the display: every size is on offer.
        ((0.0, 0.0), 4, "125%", true),
        ((0.0, 0.0), 5, "150%", false),
        // A place the window has no size for draws the largest one.
        ((0.0, 0.0), 9, "150%", false),
    ] {
        let what = format!("place {kept} kept on {width}x{height}");
        on_display(&opened, (width, height));
        opened.display(&keeping(kept));
        let sizes: Vec<String> = opened
            .words()
            .into_iter()
            .filter(|word| word.ends_with('%'))
            .collect();
        assert_eq!(sizes, [drawn], "{what}");
        assert_eq!(opened.control("Larger interface").enabled, larger, "{what}");
        assert!(opened.control("Smaller interface").enabled, "{what}");
    }
    // The place past the list is drawn as the largest size is, as well as named so.
    let past = opened.text("SETTINGS").size;
    opened.display(&keeping(5));
    let largest = opened.text("SETTINGS").size;
    assert!(
        is_near(past, largest),
        "the title's letters are {past} past the list and {largest} at 150%"
    );

    // A display with room for no size still draws the smallest, the only one the picker holds.
    on_display(&opened, (500.0, 400.0));
    opened.display(&keeping(2));
    opened.text("75%");
    let arrows = opened
        .controls()
        .iter()
        .filter(|control| control.name.ends_with(" interface"))
        .count();
    assert_eq!(arrows, 0, "arrows beside the only size");
}

/// W13-k: a larger interface grows the window no further than its display, a smaller one shrinks
/// it by as much, and no further than the size's smallest window.
#[test]
fn interface_size_keeps_the_window_on_its_display() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    // A window that took no size from its interface stays as it is, also on a smaller display.
    on_display(&opened, (800.0, 600.0));
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));

    // 1250 by 850 is as much larger as the interface; the display is 768 high.
    on_display(&opened, (1366.0, 768.0));
    opened.display(&keeping(4));
    assert_eq!(window_size(&opened), (1250, 768));
    // The size kept from a larger display is drawn at 125% too: nothing changes.
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1250, 768));
    // A fifth smaller: the window is the size it had at 100% again, not the held one scaled down.
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (1000, 680));
    // On a display with room for no size, the smallest window of 75%: 570 by 420.
    on_display(&opened, (500.0, 400.0));
    opened.display(&keeping(2));
    assert_eq!(window_size(&opened), (570, 420));
}

/// W13-k: a window that grew before anybody knew its display is held to it once somebody does,
/// and only then: the person sizes the window as they like after.
#[test]
fn a_window_grown_before_its_display_is_known_is_held_to_it_once() {
    let opened = Opened::new(&keeping(2), (1000, 680));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 1020));
    // 1536 by 864 has room for the smallest window of 150%, 1140 by 840.
    on_display(&opened, (1536.0, 864.0));
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1500, 864));
    opened.headless.resize(1600, 900);
    opened.display(&keeping(5));
    assert_eq!(window_size(&opened), (1600, 900));
}

/// W13-k: a start that keeps a larger size opens its window as much larger, before anybody knows
/// the display: the window is held to it once somebody does.
#[test]
fn a_window_opened_at_a_kept_size_is_held_to_its_display() {
    let opened = Opened::new(&keeping(4), (1250, 850));
    on_display(&opened, (1366.0, 768.0));
    opened.display(&keeping(4));
    assert_eq!(window_size(&opened), (1250, 768));
}

/// W13-k: a maximized or full-screen window keeps its size and lays the page out at the new
/// interface size in it; a window about to be maximized takes its size first, to come back to.
#[test]
fn a_maximized_or_full_screen_window_keeps_its_size() {
    let play_at = |index: usize| {
        let mut screen = screens::found();
        screen.more.window.interface_size = index;
        screen
    };
    let opened = Opened::new(&play_at(2), (1000, 680));
    let window = opened.window.window();
    // A path's letters are 14 of the interface's pixels, which a larger size draws larger.
    for (maximized, index, letters) in [(true, 4, 17.5), (false, 5, 21.0)] {
        window.set_maximized(maximized);
        window.set_fullscreen(!maximized);
        opened.display(&play_at(index));
        assert_eq!(window_size(&opened), (1000, 680), "maximized: {maximized}");
        let path = opened.text("/mnt/games/my-game").size;
        assert!(
            is_near(path, letters),
            "maximized: {maximized}: the path's letters are {path}"
        );
    }

    // Free again: the 100% window is the 1000 by 680 it had before the sizes chosen while
    // maximized or full-screen.
    window.set_fullscreen(false);
    opened.display(&play_at(2));
    assert_eq!(window_size(&opened), (1000, 680));

    opened.display(&Screen {
        maximize: true,
        ..play_at(4)
    });
    assert_eq!(window_size(&opened), (1250, 850));
    assert!(window.is_maximized());
}
