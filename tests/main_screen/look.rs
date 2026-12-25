#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::rc::Rc;
use std::thread;

#[cfg(target_os = "linux")]
use i_slint_core::{MotionPreference, context};
use sixstar::ui::{Access, Screen, Section, Stage};
use slint::ComponentHandle;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, DrawnText, Edges};
use crate::common::{HeadlessWindow, Picture, Rgb};
use crate::opened::Opened;

/// Contrast as WCAG 2 defines it.
pub(crate) fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |color: Rgb| {
        let linear = color.map(|channel| {
            let channel = f64::from(channel) / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        let weighted = linear.into_iter().zip([0.2126, 0.7152, 0.0722]);
        weighted
            .map(|(channel, weight)| channel * weight)
            .sum::<f64>()
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn contrast_knows_the_published_values() {
    let rounded = |a, b| (contrast(a, b) * 100.0).round() / 100.0;
    assert_eq!(rounded([0; 3], [255; 3]), 21.0);
    assert_eq!(rounded([0x77; 3], [255; 3]), 4.48);
}

/// The lowest contrast of `texts[index]` against the pixels around it: no letter reaches those,
/// and the page and the bars run on evenly behind the text, so the brightest of them is among
/// these. The rows above and below stand one pixel clear of the box, which round letters and
/// their smoothed edges reach past where the box hugs their line. A text on a fill of its own,
/// such as a button's bar or a chip, is read against that fill alone: where the fill ends closer
/// than the ring, the ring keeps to its edge, as what lies around the fill is not behind the text.
/// A ring pixel is left out when another text's letters stand on it, or when a shape that reaches
/// none of this text's letters paints it, as a bar, a line or a ring beside the text does:
/// neither is what lies behind it.
///
/// Where the window cuts a text off, as on Play's bar, whose words change their colour where its
/// filled part ends, the ring has no side: the pixels there are a cut letter's own.
pub(crate) fn lowest_contrast(
    opened: &Opened,
    picture: &Picture,
    texts: &[DrawnText],
    index: usize,
) -> f64 {
    lowest_contrast_in(&opened.window, picture, texts, index)
}

fn lowest_contrast_in(
    window: &impl ComponentHandle,
    picture: &Picture,
    texts: &[DrawnText],
    index: usize,
) -> f64 {
    let text = &texts[index];
    let line = text.line;
    let (left, right) = (line.left.floor() as usize - 1, line.right.ceil() as usize);
    let (top, bottom) = (
        (line.top.floor() as usize).saturating_sub(2),
        (line.bottom.ceil() as usize + 1).min(picture.height - 1),
    );
    let (left, top, right, bottom) =
        tree::backing(window, text).map_or((left, top, right, bottom), |fill| {
            (
                left.max(fill.left.ceil() as usize),
                top.max(fill.top.ceil() as usize),
                right.min(fill.right.floor() as usize - 1),
                bottom.min(fill.bottom.floor() as usize - 1),
            )
        });
    let ring = Edges {
        left: left as f32,
        top: top as f32,
        right: right as f32 + 1.0,
        bottom: bottom as f32 + 1.0,
    };
    let beside = tree::painted_beside(window, text, ring);
    let sides = [
        (left as f32 + 1.0 <= line.left).then_some(left),
        (line.right <= right as f32).then_some(right),
    ];
    let columns = sides
        .into_iter()
        .flatten()
        .flat_map(move |x| (top..=bottom).map(move |y| (x, y)));
    let rows = (left..=right).flat_map(move |x| [(x, top), (x, bottom)]);
    let inside = |&(x, y): &(usize, usize)| {
        let (x, y) = (x as f32, y as f32);
        texts.iter().enumerate().any(|(other, drawn)| {
            other != index
                && drawn.line.left <= x
                && x < drawn.line.right
                && drawn.line.top <= y
                && y < drawn.line.bottom
        })
    };
    let covered =
        |&(x, y): &(usize, usize)| beside.iter().any(|shape| shape.covers(x as f32, y as f32));
    let mut lowest = f64::INFINITY;
    for pixel in rows.chain(columns) {
        if inside(&pixel) || covered(&pixel) {
            continue;
        }
        lowest = lowest.min(contrast(text.color, picture.pixel(pixel.0, pixel.1)));
    }
    assert!(
        lowest.is_finite(),
        "{}: every pixel around the text is covered by other things",
        text.text
    );
    lowest
}

/// Three texts on grounds of any colour: one on the page, one in a button as high as the button,
/// and one across the end of a bar's filled part.
#[allow(
    clippy::allow_attributes,
    clippy::clone_on_ref_ptr,
    clippy::unwrap_used,
    let_underscore_drop,
    missing_debug_implementations,
    unreachable_pub,
    reason = "generated code"
)]
mod grounds {
    slint::slint! {
        #[edition = "1.19"]
        import "../../ui/fonts/barlow/Barlow-Regular.ttf";

        component Words inherits Rectangle {
            in property <color> tint;
            in property <length> bar-x;

            clip: true;

            Text {
                x: root.bar-x + 20px;
                text: "Across the end";
                color: root.tint;
                font-size: 25px;
            }
        }

        export component Grounds inherits Window {
            in property <color> page;
            in property <color> page-words;
            in property <color> button;
            in property <color> button-words;
            in property <color> button-border;
            in property <color> filled;
            in property <color> filled-words;
            in property <color> rest;
            in property <color> rest-words;

            default-font-family: "Barlow";
            background: root.page;

            Text {
                x: 20px;
                y: 20px;
                text: "On the page";
                color: root.page-words;
                font-size: 14px;
            }

            Rectangle {
                x: 20px;
                y: 60px;
                width: 160px;
                height: 32px;
                background: root.button;
                border-width: 1px;
                border-color: root.button-border;

                Text {
                    x: 12px;
                    height: parent.height;
                    text: "In a button";
                    color: root.button-words;
                    font-size: 14px;
                    vertical-alignment: center;
                }
            }

            Rectangle {
                property <length> end: 90.088px;

                x: 20px;
                y: 110px;
                width: 300px;
                height: 60px;

                Words {
                    x: parent.end;
                    width: parent.width - self.x;
                    background: root.rest;
                    tint: root.rest-words;
                    bar-x: -self.x;
                }

                Words {
                    x: 0;
                    width: parent.end;
                    background: root.filled;
                    tint: root.filled-words;
                    bar-x: 0px;
                }
            }
        }
    }
}

/// What the helper reads for each text of [`grounds::Grounds`] and what its two colours make: the
/// words on the page, in the button, on the bar's rest and on its filled part, all readable but
/// the `unreadable` one.
fn read_on_grounds(
    headless: &HeadlessWindow,
    window: &grounds::Grounds,
    unreadable: Option<usize>,
) -> [(f64, f64); 4] {
    const DARK: Rgb = [0x24, 0x24, 0x30];
    const BRIGHT: Rgb = [0xF9, 0xF9, 0xF9];
    const FAINT_ON_DARK: Rgb = [0x50, 0x50, 0x58];
    const FAINT_ON_BRIGHT: Rgb = [0xD0, 0xD0, 0xD0];

    let grounds = [DARK, DARK, DARK, BRIGHT];
    let mut words = [BRIGHT, BRIGHT, BRIGHT, DARK];
    if let Some(at) = unreadable {
        words[at] = [FAINT_ON_DARK, FAINT_ON_DARK, FAINT_ON_DARK, FAINT_ON_BRIGHT][at];
    }
    let color = |[red, green, blue]: Rgb| slint::Color::from_rgb_u8(red, green, blue);
    let [page, button, rest, filled] = grounds.map(color);
    window.set_page(page);
    window.set_button(button);
    window.set_button_border(color(BRIGHT));
    window.set_rest(rest);
    window.set_filled(filled);
    let [on_page, in_button, on_rest, on_filled] = words.map(color);
    window.set_page_words(on_page);
    window.set_button_words(in_button);
    window.set_rest_words(on_rest);
    window.set_filled_words(on_filled);

    let picture = headless.picture(340, 190);
    let texts = tree::texts(window);
    let shown: Vec<&str> = texts.iter().map(|text| text.text.as_str()).collect();
    assert_eq!(
        shown,
        [
            "On the page",
            "In a button",
            "Across the end",
            "Across the end"
        ]
    );
    std::array::from_fn(|at| {
        (
            lowest_contrast_in(window, &picture, &texts, at),
            contrast(words[at], grounds[at]),
        )
    })
}

fn open_grounds() -> (Rc<HeadlessWindow>, grounds::Grounds) {
    let headless = HeadlessWindow::install();
    let window = grounds::Grounds::new().expect("create the window");
    window.show().expect("show the window");
    (headless, window)
}

/// The contrast of a text that nobody can read shows as what it is, wherever it stands: on the
/// page, in a button as high as the text's own box whose bright border is no part of its ground,
/// and on either side of the end of a bar's filled part. The texts beside it keep theirs.
#[test]
fn an_unreadable_text_is_found_on_the_page_in_a_button_and_across_a_bars_end() {
    let (headless, window) = open_grounds();
    for unreadable in [None, Some(0), Some(1), Some(2), Some(3)] {
        let read = read_on_grounds(&headless, &window, unreadable);
        for (at, (measured, real)) in read.into_iter().enumerate() {
            assert!(
                (measured - real).abs() < 0.01,
                "{unreadable:?}, text {at}: {measured:.2} instead of {real:.2}"
            );
            assert_eq!(
                measured < 4.5,
                unreadable == Some(at),
                "{unreadable:?}, text {at}: {measured:.2}"
            );
        }
    }
}

// PLANTED for one run, to show the helper red on what nobody can read. Delete after it.
fn planted(unreadable: usize) {
    let (headless, window) = open_grounds();
    let (measured, _) = read_on_grounds(&headless, &window, Some(unreadable))[unreadable];
    assert!(measured >= 4.5, "planted {unreadable}: {measured:.2}");
}
#[test]
fn planted_red_1_on_the_page() {
    planted(0);
}
#[test]
fn planted_red_2_in_a_button() {
    planted(1);
}
#[test]
fn planted_red_3a_on_the_rest_of_a_bar() {
    planted(2);
}
#[test]
fn planted_red_3b_on_the_filled_part_of_a_bar() {
    planted(3);
}

#[test]
fn every_text_stands_out_from_what_is_behind_it() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (state, screen) in screens::all() {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.point_at((1.0, 1.0));
            let picture = opened.headless.picture(width, height);
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(
                    contrast >= 4.5,
                    "{state} at {width}x{height}: {contrast:.2} for {text:?}"
                );
            }

            // Under the pointer a button's text turns pink.
            for control in opened.controls() {
                opened.headless.point_at(control.edges.centre());
                opened.settle();
                let picture = opened.headless.picture(width, height);
                let texts = opened.texts();
                for (index, text) in texts.iter().enumerate() {
                    let contrast = lowest_contrast(&opened, &picture, &texts, index);
                    assert!(
                        contrast >= 4.5 || !control.edges.contains(text.edges),
                        "{state} at {width}x{height}, pointer on {}: {contrast:.2} for {text:?}",
                        control.name
                    );
                }
            }
        }
    }
}

/// A text on a fill of its own is read against that fill: the crash panel's first button has its
/// dark words on a pink bar that ends a pixel and a half above and below their line, and the panel
/// around the bar is as dark as the words.
#[test]
fn a_text_on_a_fill_of_its_own_is_read_against_that_fill() {
    let ink_on_pink = contrast([0x24, 0x24, 0x30], [0xFD, 0x8A, 0xB4]);
    // Without sentences over it, which could move the button out of the panel's view where a
    // system's permanent lines take their room.
    let mut screen = screens::known_crash();
    screen.crash.meaning = None;
    screen.crash.cause = None;
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in [(760, 560), (1000, 680), (2560, 1440)] {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        let texts = opened.texts();
        let index = texts
            .iter()
            .position(|text| text.text == "FIX AND PLAY")
            .expect("the crash panel's first button");
        let measured = lowest_contrast(&opened, &picture, &texts, index);
        assert!(
            (measured - ink_on_pink).abs() < 0.01,
            "{width}x{height}: {measured:.2}, where the ink on the pink is {ink_on_pink:.2}"
        );
    }
}

#[test]
fn button_under_the_pointer_turns_pink() {
    // A text button of Settings whose word no other one shares.
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    assert_eq!(opened.text("OPEN WINECFG").color, [0xF9, 0xF9, 0xF9]);
    opened
        .headless
        .point_at(opened.control("Open winecfg").edges.centre());
    opened.settle();
    assert_eq!(opened.text("OPEN WINECFG").color, [0xFE, 0xC4, 0xD7]);
}

/// Linux's window alone: Windows and macOS stand their permanent lines above the title.
#[cfg(target_os = "linux")]
#[test]
fn line_under_the_title_shrinks_with_it() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    // The title stands 24 under the window's top at 34, and 20 under it at 28: its line is the last
    // two rows of 1.37 times its size, from the column's left edge.
    for ((width, height), line, left, length) in
        [(SIZES[0], 69, 216, 340), (SIZES[1], 56, 168, 280)]
    {
        let picture = opened.headless.picture(width, height);
        let above_page = |x: usize| {
            let [on_line, below] = [line, line + 4].map(|y| picture.pixel(x, y)[0]);
            on_line.saturating_sub(below)
        };
        assert!(above_page(left) > 100, "{width}x{height}");
        // It fades to nothing at its end.
        assert!(above_page(left + length * 4 / 5) > 12, "{width}x{height}");
        assert!(above_page(left + length + 2) <= 2, "{width}x{height}");
    }
}

#[test]
fn text_without_room_ends_in_dots_and_never_in_half_a_letter() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), (width, height));
    let log = |line: String| {
        opened.display(&Screen {
            stage: Stage::Crashed(vec![line]),
            ..screens::found()
        });
        opened.headless.picture(width, height)
    };
    let digits = "0123456789".repeat(20);
    let cut = log(digits.clone());
    let fits = |count: usize| {
        let dotted = log(format!("{}\u{2026}", &digits[..count]));
        cut.difference(&dotted).is_none()
    };
    // The longest run of whole letters that fits before the dots.
    let (mut low, mut high) = (20_usize, 80_usize);
    assert!(fits(low), "even twenty letters do not fit");
    assert!(!fits(high), "eighty letters fit in the box");
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    assert!(fits(low), "{low} letters do not fit before the dots");
}

fn with_other_switches(screen: Screen) -> Screen {
    Screen {
        allowed: [Access::Network, Access::Microphone].into(),
        ..screen
    }
}

#[test]
fn state_looks_the_same_whatever_was_shown_before() {
    let states: Vec<(&str, Screen)> = screens::all()
        .into_iter()
        .chain([
            ("other switches", with_other_switches(screens::found())),
            ("first start", Screen::default()),
        ])
        .collect();
    let fresh: Vec<Picture> = states
        .iter()
        .map(|(_, screen)| {
            let screen = screen.clone();
            let drawn = thread::spawn(move || {
                let (width, height) = SIZES[0];
                Opened::new(&screen, SIZES[0])
                    .headless
                    .picture(width, height)
            });
            drawn.join().expect("draw it alone")
        })
        .collect();

    let (width, height) = SIZES[0];
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (before, first) in &states {
        for ((after, second), alone) in states.iter().zip(&fresh) {
            opened.display(first);
            opened.headless.picture(width, height);
            opened.display(second);
            assert_eq!(
                opened.headless.picture(width, height).difference(alone),
                None,
                "{after} after {before}"
            );
        }
    }
}

/// Linux's window alone: it moves the sandbox's switches, which Windows and macOS leave out.
#[cfg(target_os = "linux")]
#[test]
fn less_motion_shows_the_end_at_once() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let (width, height) = SIZES[0];
    let other = with_other_switches(screens::found());
    opened.display(&other);
    let ended = opened.headless.picture(width, height);
    opened.display(&screens::found());
    opened.headless.picture(width, height);

    opened.window.display(&other);
    assert_ne!(
        opened.headless.picture(width, height).difference(&ended),
        None,
        "nothing moves here, so this test shows nothing"
    );

    opened.display(&screens::found());
    opened.headless.picture(width, height);
    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    opened.window.display(&other);
    assert_eq!(
        opened.headless.picture(width, height).difference(&ended),
        None
    );
}

/// Linux's window alone, whose measures it pins: Windows and macOS stand their permanent lines
/// above the title and leave the switches out.
#[cfg(target_os = "linux")]
#[test]
fn scaled_pictures_are_sharp_and_smooth() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("main-screen");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (scale, width, height) in [
        (1.0_f32, 1000_u16, 680_u16),
        (1.25, 1250, 850),
        (1.5, 1500, 1020),
        (2.0, 2000, 1360),
    ] {
        opened.headless.set_scale(scale);
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("found-scale-{scale}.ppm")));
        let at = |logical: f32| (logical * scale) as usize;

        // Through the upright of the title's first letter: one half-tone at most on each side.
        let letter: Vec<u8> = (at(214.0)..at(224.0))
            .map(|x| picture.pixel(x, at(36.0))[1])
            .collect();
        let white = letter.iter().filter(|&&green| green >= 0xF0).count();
        let half = letter
            .iter()
            .filter(|&&green| (0x70..0xF0).contains(&green))
            .count();
        assert!(white >= at(4.0) && half <= 2, "scale {scale}: {letter:?}");

        // Along the bar of Play, below its label: ever darker, never in a visible step.
        let play = opened.control("Play").edges;
        let bar: Vec<u8> = (at(play.left + 4.0)..at(play.right - 4.0))
            .map(|x| picture.pixel(x, at(play.bottom - 5.0))[1])
            .collect();
        assert!(
            bar.array_windows()
                .all(|[left, right]| left.abs_diff(*right) <= 3),
            "scale {scale}: {bar:?}"
        );

        // The pink line under the title is two design pixels thick.
        let x = at(226.0);
        let behind = picture.pixel(x, at(80.0))[0];
        let pink = (at(64.0)..at(78.0))
            .filter(|&y| picture.pixel(x, y)[0] > behind + 40)
            .count();
        assert!(
            2.0_f32.mul_add(-scale, pink as f32).abs() <= 1.0,
            "scale {scale}: the pink line is {pink} pixels"
        );
    }
}
