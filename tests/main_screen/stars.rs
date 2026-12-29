//! The six stars at the bottom left of Play: how the window opens with them, what they show, and
//! that they keep clear of the page.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use i_slint_core::{MotionPreference, context};
use sixstar::ui::{AppWindow, CrashNews, Event, Match, Origin, Readiness, Screen, Slot};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::common::{HeadlessWindow, Picture, Rgb};
use crate::opened::Opened;

const DARK: Rgb = [31, 31, 43];
/// A fill is this far from its picture's reading at most: a pixel of the smallest star, and the
/// rounded tip of the star's own outline.
const NEAR: f32 = 0.06;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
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

/// The pink of a filled star, or the amber to pink of the last star while all six are full.
fn is_filled([red, green, blue]: Rgb) -> bool {
    red >= 235 && (80..=190).contains(&green) && blue >= 70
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

/// When `frame` of the opening is drawn: its clock starts 24 frames before frame 0.
fn at(frame: u64) -> Duration {
    Duration::from_millis(((frame + 24) * 1000 + 30) / 60)
}

#[test]
fn play_takes_the_terminal_path_without_a_display_or_game() {
    // With no config root both commands stop at folder resolution, before any hardware check.
    let invoke = |argument: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_sixstar"))
            .env_clear()
            .arg(argument)
            .output()
            .expect("start without a desktop");
        assert_eq!(output.status.code(), Some(2), "{argument}: {output:?}");
        assert_eq!(output.stdout, [] as [u8; 0]);
        String::from_utf8(output.stderr).expect("UTF-8 diagnostic")
    };
    let planned = invoke("print-start");
    assert!(planned.contains("XDG_CONFIG_HOME"));
    assert_eq!(invoke("--play"), planned);
}

#[test]
fn the_weave_cools_then_stays_blue_above_six_white_stars_and_through_the_push() {
    for ((width, height), (left, bottom, resting)) in SIZES
        .into_iter()
        .zip([(216.0, 652.0, 50.0), (168.0, 548.0, 34.0)])
    {
        thread::spawn(move || {
            let what = format!("{width}x{height}");
            let opened = Opened::opening(&screens::found(), (width, height));
            let bare = opened.headless.picture(width, height);
            let mut elapsed = Duration::ZERO;
            let mut frame = |number| {
                opened
                    .headless
                    .advance(at(number).checked_sub(elapsed).unwrap());
                elapsed = at(number);
                opened.headless.picture(width, height)
            };
            assert_eq!(opened.words(), Vec::<String>::new(), "{what}: at first");
            assert!(opened.controls().is_empty() && opened.places().is_empty());
            assert_eq!(bare.pixel(60, 40), DARK);
            let x = usize::from(width) / 2;
            let y = usize::from(height) / 2;
            assert_eq!(bare.pixel(x, y), DARK);
            let warm = |[r, g, b]: Rgb| r > 215 && g > 85 && b < 235;
            assert!((0..y).any(|row| warm(bare.pixel(x, row))), "first light");
            let gather = frame(5);
            let top = Edges {
                left: 0.0,
                top: 0.0,
                right: f32::from(width),
                bottom: f32::from(height) / 4.0,
            };
            assert!(differs_inside(&bare, &gather, top));
            let k = f32::from(height) / 1080.0;
            let mark = |image: &Picture, u: f32, v: f32| {
                image.pixel(
                    u.mul_add(k, x as f32) as usize,
                    v.mul_add(k, y as f32) as usize,
                )
            };
            let trace = frame(19);
            assert!(mark(&trace, 0.0, -176.0)[0] > 200);
            assert_eq!(mark(&trace, 0.0, 176.0), DARK);
            let peak = frame(43);
            let cool = frame(70);
            for (u, v) in [(-76.0, -66.0), (0.0, 176.0)] {
                assert!(mark(&peak, u, v)[0] > 210);
                assert!(mark(&cool, u, v).into_iter().all(|c| c > 210));
            }
            assert!(mark(&peak, -203.0, -60.0)[0] > mark(&cool, -203.0, -60.0)[0] + 10);
            assert!(mark(&cool, -15.0, -50.0)[0] < 80, "closed counter");
            let blue = |picture: &Picture| {
                (0..=y).any(|row| {
                    (0..x * 2).any(|column| {
                        let [r, g, b] = picture.pixel(column, row);
                        r < 85 && (85..=151).contains(&g) && b > 220
                    })
                })
            };
            assert!(!blue(&cool));
            for number in [95, 111, 120, 130, 137, 148] {
                let image = frame(number);
                assert!(blue(&image), "{what}: no blue ribbons at {number}");
                if number == 130 {
                    for u in [-225.0, -135.0, -45.0, 45.0, 135.0, 225.0] {
                        assert!(mark(&image, u, 158.0).into_iter().all(|c| c > 240));
                        assert!(mark(&image, u + 43.0, 158.0)[0] < 130);
                    }
                    assert!(opened.controls().is_empty() && opened.places().is_empty());
                    assert_eq!(opened.words(), Vec::<String>::new());
                }
            }
            let push = frame(154);
            // Beside the left side of the expanding hexagon, in the glow of its white edge
            // over the dark ground and away from the row and the tips.
            let [red, green, blue] = mark(&push, -496.0, -8.0);
            assert!(
                blue.saturating_sub(red) > 90 && green > red,
                "{what}: warm or missing rim: {red} {green} {blue}"
            );
            let _rested = frame(180);
            assert!(!opened.window.window().has_active_animations());
            assert_eq!(slint::platform::duration_until_next_timer_update(), None);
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

#[test]
fn a_slow_first_draw_loses_none_of_the_opening() {
    let first = |wait| {
        thread::spawn(move || {
            let headless = HeadlessWindow::install();
            let window = AppWindow::new().expect("create the window");
            window.display(&screens::found());
            window.show().expect("show the window");
            headless.resize(1000, 680);
            headless.advance(Duration::from_millis(wait));
            headless.picture(1000, 680)
        })
        .join()
        .expect("draw the first frame")
    };
    assert_eq!(first(400).difference(&first(0)), None);
}

#[test]
fn six_successive_bottom_tips_release_a_star_every_seventy_milliseconds() {
    let opened = Opened::opening(&screens::empty(), SIZES[0]);
    let mut previous = 0;
    // Positions 30 ms into each flight on the 680-high stage, away from the weave.
    for (millis, x, y) in [
        (2024, 472, 408),
        (2094, 475, 397),
        (2164, 491, 400),
        (2234, 514, 379),
        (2304, 538, 378),
        (2374, 560, 378),
    ] {
        opened
            .headless
            .advance(Duration::from_millis(millis - previous));
        previous = millis;
        let picture = opened.headless.picture(1000, 680);
        let [r, g, b] = picture.pixel(x, y);
        assert!(r > 125 && g > 95 && b > 85, "{millis}: {r} {g} {b}");
    }
}

#[test]
fn the_white_row_holds_until_the_glide_then_leaves_as_the_weave_contracts() {
    let opened = Opened::opening(&screens::found(), (1000, 680));
    let mut elapsed = Duration::ZERO;
    let mut row = |frame| {
        opened
            .headless
            .advance(at(frame).checked_sub(elapsed).unwrap());
        elapsed = at(frame);
        opened
            .headless
            .picture(1000, 680)
            .white_box(200..720, 390..550)
            .expect("a white row below the weave")
    };
    let held = row(130);
    assert_eq!(row(131), held);
    let moving = row(134);
    assert!(moving[2] >= held[2] + 4 && moving[2] <= held[2] + 8);
    assert!(moving[1] < held[1]);
}

#[test]
fn opening_beats_at_window_and_display_sizes() {
    let dir = pictures();
    for (width, height) in [(760, 560), (1000, 680), (2560, 1440)] {
        for (name, screen, frames) in [
            ("empty", screens::empty(), &[165, 171, 173, 180][..]),
            (
                "partial",
                with_readiness(screens::found(), true, 50, 100),
                &[165, 171, 173, 180],
            ),
            (
                "ready",
                with_readiness(screens::found(), true, 100, 100),
                &[
                    0, 5, 19, 29, 43, 70, 82, 92, 98, 104, 111, 120, 130, 137, 141, 143, 148, 151,
                    154, 157, 159, 165, 171, 173, 180,
                ],
            ),
        ] {
            let dir = dir.clone();
            thread::spawn(move || {
                let opened = Opened::opening(&screen, (width, height));
                let mut elapsed = Duration::ZERO;
                for &frame in frames {
                    opened
                        .headless
                        .advance(at(frame).checked_sub(elapsed).unwrap());
                    elapsed = at(frame);
                    opened
                        .headless
                        .picture(width, height)
                        .write(&dir.join(format!("loom-{name}-{width}x{height}-{frame:03}.ppm")));
                }
            })
            .join()
            .expect("draw the opening");
        }
    }
}

/// The fast part of the push, its return to full resolution at 163 with the frames beside it, and
/// the page it lands on, for a look by eye.
#[test]
fn the_zoom_moves_in_every_frame_and_lands_on_the_reduced_motion_page() {
    let dir = pictures();
    let screen = with_readiness(screens::found(), true, 100, 100);
    for (width, height) in [(1000, 680), (2560, 1440)] {
        let shown = screen.clone();
        let reduced = thread::spawn(move || {
            let headless = HeadlessWindow::install();
            let window = AppWindow::new().expect("create the window");
            context::with_existing_context(|context| {
                context.set_motion_preference(MotionPreference::Reduced);
            })
            .expect("a window is open");
            window.display(&shown);
            window.show().expect("show the window");
            headless.picture(width, height)
        })
        .join()
        .expect("draw the page without motion");
        let shown = screen.clone();
        let dir = dir.clone();
        thread::spawn(move || {
            let opened = Opened::opening(&shown, (width, height));
            let mut elapsed = Duration::ZERO;
            let mut draw = |frame, name: &str| {
                opened
                    .headless
                    .advance(at(frame).checked_sub(elapsed).unwrap());
                elapsed = at(frame);
                let picture = opened.headless.picture(width, height);
                picture.write(&dir.join(format!("zoom-{width}x{height}-{name}.ppm")));
                picture
            };
            let mut previous = draw(149, "149");
            for frame in [150, 154, 157, 162, 163, 164] {
                let picture = draw(frame, &frame.to_string());
                assert!(
                    picture.difference(&previous).is_some(),
                    "{width}x{height}: {frame} stands still"
                );
                previous = picture;
            }
            assert_eq!(draw(174, "settled").difference(&reduced), None);
        })
        .join()
        .expect("draw the zoom");
    }
}

#[test]
fn a_page_that_changes_during_the_opening_shows_its_new_look_at_once() {
    // At 130 the page has been drawn once already, while the mark stood still, and is about to
    // be drawn again; at 149 the hexagon shows it.
    for changed in [130, 149] {
        let zoom = |screen: Screen, change: Option<u64>| {
            thread::spawn(move || {
                let opened = Opened::opening(&screen, (1000, 680));
                let mut elapsed = Duration::ZERO;
                let mut go = |frame| {
                    opened
                        .headless
                        .advance(at(frame).checked_sub(elapsed).unwrap());
                    elapsed = at(frame);
                };
                if let Some(frame) = change {
                    go(43);
                    opened.headless.picture(1000, 680);
                    go(frame);
                    opened.headless.picture(1000, 680);
                    opened.window.display(&screens::found());
                    go(frame + 1);
                }
                go(154);
                opened.headless.picture(1000, 680)
            })
            .join()
            .expect("draw the zoom")
        };
        let late = zoom(screens::empty(), Some(changed));
        let fresh = zoom(screens::found(), None);
        assert_eq!(late.difference(&fresh), None, "changed at {changed}");
    }
}

#[test]
fn a_window_without_a_surface_while_the_mark_stands_still_opens_all_the_same() {
    let opened = Opened::opening(&screens::found(), (1000, 680));
    opened.headless.resize(0, 0);
    opened.headless.advance(at(43));
    opened.headless.resize(1000, 680);
    opened
        .headless
        .advance(at(100).checked_sub(at(43)).unwrap());
    assert_eq!(opened.controls(), [], "the opening ended early");
    opened
        .headless
        .advance(at(154).checked_sub(at(100)).unwrap());
    let shown = opened.headless.picture(1000, 680);
    let straight = pushed(screens::found(), 1000, 680);
    let expected = straight.last().expect("the picture at 154");
    assert_eq!(shown.difference(expected), None);
}

/// The woven star at one frame of the push, from the motion score: how far its centre lies below
/// the window's, its radius and its turn. Lengths are in 1/1080 of the window's height.
struct Woven {
    frame: u64,
    below: f32,
    radius: f32,
    degrees: f32,
}

const PUSH: [Woven; 4] = [
    Woven {
        frame: 141,
        below: -31.42,
        radius: 99.91,
        degrees: 30.862,
    },
    Woven {
        frame: 143,
        below: -26.68,
        radius: 130.4,
        degrees: 31.782,
    },
    Woven {
        frame: 148,
        below: -11.99,
        radius: 312.81,
        degrees: 34.845,
    },
    Woven {
        frame: 154,
        below: -0.3,
        radius: 1129.39,
        degrees: 38.16,
    },
];

impl Woven {
    /// The pixel at a place on one of the star's six equal arms, in radii from its centre with
    /// the arm's outer edge upright at -0.516 and at 0.516.
    fn pixel(&self, picture: &Picture, arm: u16, (across, along): (f32, f32)) -> Rgb {
        let (sin, cos) = 60.0_f32
            .mul_add(f32::from(arm), self.degrees)
            .to_radians()
            .sin_cos();
        let k = picture.height as f32 / 1080.0;
        let x = self.radius * cos.mul_add(across, -sin * along);
        let y = self
            .radius
            .mul_add(sin.mul_add(across, cos * along), self.below);
        picture.pixel(
            x.mul_add(k, picture.width as f32 / 2.0) as usize,
            y.mul_add(k, picture.height as f32 / 2.0) as usize,
        )
    }

    /// How far a pixel lies outside the star's central hexagon, negative inside. The hexagon's
    /// corners lie 0.448 radii from the centre and its sides 0.388.
    fn outside(&self, picture: &Picture, x: usize, y: usize) -> f32 {
        let unit = 1080.0 / picture.height as f32;
        let x = (picture.width as f32).mul_add(-0.5, x as f32 + 0.5) * unit;
        let y = (picture.height as f32)
            .mul_add(-0.5, y as f32 + 0.5)
            .mul_add(unit, -self.below);
        let furthest = (0..6_u16)
            .map(|side| {
                let (sin, cos) = 60.0_f32
                    .mul_add(f32::from(side), self.degrees)
                    .to_radians()
                    .sin_cos();
                cos.mul_add(x, sin * y)
            })
            .fold(f32::MIN, f32::max);
        0.388_f32.mul_add(-self.radius, furthest)
    }
}

/// The opening drawn at each frame of [`PUSH`].
fn pushed(screen: Screen, width: u16, height: u16) -> Vec<Picture> {
    thread::spawn(move || {
        let opened = Opened::opening(&screen, (width, height));
        let mut elapsed = Duration::ZERO;
        PUSH.iter()
            .map(|star| {
                opened
                    .headless
                    .advance(at(star.frame).checked_sub(elapsed).unwrap());
                elapsed = at(star.frame);
                opened.headless.picture(width, height)
            })
            .collect()
    })
    .join()
    .expect("draw the push")
}

#[test]
fn the_page_shows_only_inside_the_hexagon_and_keeps_its_light_and_dark() {
    let empty = pushed(screens::empty(), 1000, 680);
    let found = pushed(screens::found(), 1000, 680);
    for (star, (empty, found)) in PUSH.iter().zip(empty.iter().zip(&found)) {
        let frame = star.frame;
        let mut shown = 0;
        let mut greens = [u8::MAX, u8::MIN];
        for (x, y) in (0..680).flat_map(|y| (0..1000).map(move |x| (x, y))) {
            let outside = star.outside(found, x, y);
            let [red, green, blue] = found.pixel(x, y);
            if outside > 1.0 {
                assert_eq!(
                    found.pixel(x, y),
                    empty.pixel(x, y),
                    "{frame}: the page at {x},{y}"
                );
                assert!(red <= blue, "{frame}: warm light at {x},{y}");
            }
            shown += usize::from(found.pixel(x, y) != empty.pixel(x, y));
            if outside < -0.1 * star.radius {
                greens = [greens[0].min(green), greens[1].max(green)];
            }
        }
        assert!(shown > 100, "{frame}: {shown} pixels show the page");
        // Until 148 the hexagon shows only the page's middle, which is bare ground; from then on
        // it reaches Play's white bar above it.
        let [dark, bright] = greens;
        assert!(
            frame < 148 || bright - dark >= 100,
            "{frame}: a blank page, {dark} to {bright}"
        );
    }
}

#[test]
fn the_push_lights_the_ribbons_along_their_edges_and_the_ground_beside_them() {
    let [_, _, star, _] = &PUSH;
    for (width, height) in [(1000, 680), (2560, 1440)] {
        let pictures = pushed(screens::found(), width, height);
        let [_, _, picture, _] = pictures.as_slice() else {
            panic!("{} pictures", pictures.len());
        };
        for arm in 0..6 {
            let what = format!("{width}x{height}, arm {arm}");
            let pixel = |across, along| star.pixel(picture, arm, (across, along));
            let [red, green, blue] = pixel(0.45, -0.6);
            assert!(
                red < 105 && (110..=155).contains(&green) && blue == 255,
                "{what}: face {red} {green} {blue}"
            );
            let edge = (500..=515_u16)
                .map(|across| pixel(f32::from(across) / 1000.0, -0.6))
                .max()
                .expect("sixteen pixels across the edge");
            assert!(edge[0] >= 130 && edge[2] == 255, "{what}: edge {edge:?}");
            let ground = pixel(0.545, -0.6);
            assert!(
                ground[2] >= 95 && ground[0] < 60,
                "{what}: no glow {ground:?}"
            );
            assert_eq!(pixel(0.66, -0.6), DARK, "{what}: light far from the edge");
            // Along the middle of the ribbon to where it dives under the next one.
            let crossing = (0..=60_u8)
                .map(|along| pixel(0.4475, f32::from(along) / 100.0)[1])
                .min();
            assert!(
                crossing.is_some_and(|green| green < 108),
                "{what}: closed crossing {crossing:?}"
            );
        }
    }
}

#[test]
fn the_expanding_hexagon_has_a_thin_white_edge_between_two_blue_glows() {
    let [_, _, _, star] = &PUSH;
    for (width, height) in [(1000, 680), (2560, 1440)] {
        let pictures = pushed(screens::found(), width, height);
        let picture = pictures.last().expect("the picture halfway out");
        // The lower sides, clear of the white row and of the page's own white.
        for arm in [0, 2] {
            let what = format!("{width}x{height}, side {arm}");
            // In 1/1080 of the window's height from the side's middle.
            let across = |offset: i16| {
                let place = f32::from(offset).mul_add(star.radius.recip(), 0.388);
                star.pixel(picture, arm, (place, 0.0))
            };
            let line: Vec<_> = (-135..=135).map(across).collect();
            let peak = line.iter().map(|pixel| pixel[0]).max();
            assert!(peak >= Some(225), "{what}: no white core, {peak:?}");
            let wide = line.iter().filter(|pixel| pixel[0] >= 180).count();
            assert!(wide <= 40, "{what}: a core {wide} of 1080 wide");
            for (near, far, fall) in [(-45, -135, 50), (45, 135, 15)] {
                let [red, _, blue] = across(near);
                assert!(
                    blue >= 200 && blue - red >= 70,
                    "{what}: glow at {near}: {red} {blue}"
                );
                let far = across(far)[2];
                assert!(
                    far + fall <= blue,
                    "{what}: the glow holds from {blue} to {far}"
                );
            }
        }
    }
}

#[test]
fn the_push_softens_the_path_and_chevron_then_hands_over_a_sharp_page() {
    let screen = with_readiness(screens::found(), true, 100, 100);
    let opened = Opened::opening(&screen, (1000, 680));
    let dir = pictures().join("focus");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let mut elapsed = Duration::ZERO;
    let mut draw = |frame| {
        opened
            .headless
            .advance(at(frame).checked_sub(elapsed).unwrap());
        elapsed = at(frame);
        let picture = opened.headless.picture(1000, 680);
        picture.write(&dir.join(format!("ready-{frame:03}.ppm")));
        picture
    };
    let aperture = draw(148);
    assert_eq!(aperture.pixel(20, 100), DARK);
    // Play's bar, which stands above the middle of the page.
    assert!(aperture.pixel(450, 282)[1] > 220);
    let push = draw(154);
    // In the aperture the white bar and dark path field are distinct, but neither
    // the path's strokes nor the arrow's edges should repeat along the zoom.
    assert_eq!(push.pixel(400, 227), [255; 3]);
    assert!(push.pixel(500, 112)[1] < 85);
    for (name, columns, rows) in [("path", 372..416, 98..128), ("arrow", 646..692, 211..243)] {
        for y in rows {
            for x in columns.clone() {
                let step = push.pixel(x, y)[1].abs_diff(push.pixel(x + 2, y)[1]);
                assert!(step <= 8, "{name}: hard edge of {step} at {x},{y}");
            }
        }
    }
    let resting = settled(&screen, (1000, 680));
    let page = Edges {
        left: 0.0,
        top: 0.0,
        right: 1000.0,
        bottom: 520.0,
    };
    let mut previous = push;
    for frame in [157, 159, 161, 163, 165] {
        let picture = draw(frame);
        assert!(
            differs_inside(&picture, &resting, page),
            "early cut at {frame}"
        );
        assert!(
            differs_inside(&picture, &previous, page),
            "frozen at {frame}"
        );
        previous = picture;
    }
    let focused = draw(169);
    assert!(!differs_inside(&focused, &resting, page));
    assert_eq!(opened.controls(), []);
    assert_eq!(draw(173).difference(&resting), None);
    assert_eq!(slint::platform::duration_until_next_timer_update(), None);
}

#[test]
fn focus_projects_the_page_once_until_the_stars_land() {
    let screen = screens::found();
    let opened = Opened::opening(&screen, (1000, 680));
    let resting = settled(&screen, (1000, 680));
    let mut elapsed = Duration::ZERO;
    for frame in [154, 161, 162, 163, 164, 165, 166, 167, 168, 169, 172] {
        opened
            .headless
            .advance(at(frame).checked_sub(elapsed).unwrap());
        elapsed = at(frame);
        let picture = opened.headless.picture(1000, 680);
        let images = tree::images(&opened.window);
        let [(area, _)] = images.as_slice() else {
            panic!("{} page images at frame {frame}", images.len());
        };
        assert_eq!(
            *area,
            Edges {
                left: 0.,
                top: 0.,
                right: 1000.,
                bottom: 680.,
            }
        );
        // The zoom moves the rail left. Its old edge must not reappear behind it.
        if (162..=164).contains(&frame) {
            assert!(picture.pixel(190, 490)[0] > 60, "page missing at {frame}");
            assert!(picture.pixel(188, 490)[0] > 60, "rail ghost at {frame}");
        }
        if frame >= 169 {
            assert!(!differs_inside(
                &picture,
                &resting,
                Edges {
                    bottom: 520.,
                    ..*area
                }
            ));
        }
    }
}

#[test]
fn changing_displays_during_focus_replaces_the_snapshot_even_at_the_same_logical_size() {
    let screen = with_readiness(screens::found(), true, 100, 100);
    let opened = Opened::opening(&screen, (1000, 680));
    opened.headless.advance(at(154));
    let push = opened.headless.picture(1000, 680);
    assert_ne!(push.pixel(500, 340), DARK);
    let mut elapsed = at(154);
    for (frame, scale, width, height) in [
        (158, 1.25, 1250, 850),
        (165, 1.5, 1500, 1020),
        (170, 2.0, 2000, 1360),
    ] {
        opened.headless.set_scale(scale);
        opened.headless.resize(width, height);
        opened
            .headless
            .advance(at(frame).checked_sub(elapsed).unwrap());
        elapsed = at(frame);
        let moved = opened.headless.picture(width, height);
        let same = screen.clone();
        let fresh = thread::spawn(move || {
            let reference = Opened::opening(&same, (1000, 680));
            reference.headless.set_scale(scale);
            reference.headless.resize(width, height);
            reference.headless.advance(at(frame));
            reference.headless.picture(width, height)
        })
        .join()
        .expect("open on the destination display");
        assert_eq!(moved.difference(&fresh), None, "{scale} at {frame}");
    }
}

#[test]
fn the_desktop_push_lands_on_the_live_stars_at_the_resized_scale() {
    let dir = pictures().join("focus");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let screen = with_readiness(screens::found(), true, 100, 100);
    let opened = Opened::opening(&screen, (2560, 1440));
    opened.headless.advance(at(148));
    opened.headless.picture(2560, 1440);
    opened.headless.resize(3840, 2160);
    let mut elapsed = at(148);
    for frame in [154, 159, 165, 170, 173] {
        opened
            .headless
            .advance(at(frame).checked_sub(elapsed).unwrap());
        elapsed = at(frame);
        let picture = opened.headless.picture(3840, 2160);
        picture.write(&dir.join(format!("desktop-{frame:03}.ppm")));
        if frame >= 170 {
            let stars = opened.stars().edges;
            assert!(stars.is_near(Edges {
                left: 456.0,
                top: 1965.0,
                right: 1222.8,
                bottom: 2073.0
            }));
            for x in [510, 642, 774, 905, 1037, 1169] {
                assert!(picture.pixel(x, 2019)[0] > 230, "{frame}: no star at {x}");
            }
        }
        if frame == 173 {
            assert_eq!(picture.difference(&settled(&screen, (3840, 2160))), None);
            assert_fills(&opened, &picture, [1.0; 6], "desktop landing");
        }
    }
    assert_eq!(slint::platform::duration_until_next_timer_update(), None);
    opened.headless.click(opened.control("Play").edges.centre());
    assert_eq!(opened.events(), [Event::Play]);
}

#[test]
fn the_snapshot_limit_applies_at_start_and_on_a_display_move() {
    for (initial, resized, at_rest) in [
        ((6000, 6000), None, false),
        ((6000, 6001), None, true),
        ((1000, 680), Some((6000, 6001)), true),
    ] {
        thread::spawn(move || {
            let opened = Opened::opening(&screens::found(), initial);
            if let Some((width, height)) = resized {
                assert_eq!(opened.controls(), []);
                opened.headless.resize(width, height);
            }
            opened.headless.advance(at(10));
            assert_eq!(opened.controls().is_empty(), !at_rest);
            if at_rest {
                assert_eq!(slint::platform::duration_until_next_timer_update(), None);
                opened.headless.click(opened.control("Play").edges.centre());
                assert_eq!(opened.events(), [Event::Play]);
            } else {
                opened.headless.press(Key::Return);
                assert_eq!(opened.events(), []);
                assert!(opened.control("Play").enabled);
            }
        })
        .join()
        .expect("inspect the surface without taking a snapshot");
    }
}

#[test]
fn pressing_over_play_during_the_landing_only_skips_even_if_released_after_it() {
    for button in [PointerEventButton::Left, PointerEventButton::Right] {
        thread::spawn(move || {
            let opened = Opened::opening(&screens::found(), SIZES[0]);
            opened.headless.picture(1000, 680);
            opened.headless.advance(at(171));
            opened.headless.picture(1000, 680);
            assert!(opened.controls().is_empty() && opened.places().is_empty());
            let window = opened.window.window();
            let position = LogicalPosition::new(300.0, 246.0);
            window.dispatch_event(WindowEvent::PointerPressed { position, button });
            let play = opened.control("Play");
            assert!(play.enabled);
            assert!(
                play.edges.left < position.x
                    && position.x < play.edges.right
                    && play.edges.top < position.y
                    && position.y < play.edges.bottom,
                "{position:?} is not on Play at {:?}",
                play.edges
            );
            let resting = settled(&screens::found(), SIZES[0]);
            assert_eq!(
                opened.headless.picture(1000, 680).difference(&resting),
                None
            );
            opened.headless.advance(at(5));
            window.dispatch_event(WindowEvent::PointerReleased { position, button });
            assert_eq!(opened.events(), []);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            assert_eq!(
                opened.headless.picture(1000, 680).difference(&resting),
                None
            );
            assert!(!window.has_active_animations());
            assert_eq!(slint::platform::duration_until_next_timer_update(), None);
            opened.headless.click(play.edges.centre());
            assert_eq!(opened.events(), [Event::Play]);
        })
        .join()
        .expect("press over the landing");
    }
}

#[test]
fn the_hexagon_reveals_the_current_page_and_resizes_with_it() {
    let opened = Opened::opening(&screens::empty(), (760, 560));
    opened.headless.picture(760, 560);
    opened.headless.advance(at(149));
    opened.headless.resize(1000, 680);
    let empty = opened.headless.picture(1000, 680);
    assert_eq!(empty.pixel(20, 100), DARK);
    assert_ne!(empty.pixel(500, 340), DARK);
    let same_size = thread::spawn(|| {
        let shown = Opened::opening(&screens::empty(), SIZES[0]);
        shown.headless.advance(at(149));
        shown.headless.picture(1000, 680)
    })
    .join()
    .expect("the same instant without a resize");
    assert_eq!(empty.difference(&same_size), None);
    opened.window.display(&screens::found());
    opened.headless.advance(Duration::ZERO);
    let found = opened.headless.picture(1000, 680);
    let changed = found
        .difference(&empty)
        .expect("Play lights inside the opening");
    assert!(
        Edges {
            left: 340.0,
            top: 170.0,
            right: 660.0,
            bottom: 510.0
        }
        .contains(changed),
        "{changed:?}"
    );
    opened
        .headless
        .advance(at(165).checked_sub(at(149)).unwrap());
    let near = opened.headless.picture(1000, 680);
    let mut ready = with_readiness(screens::found(), true, 100, 100);
    ready.more.advanced.sandbox_off = true;
    opened.window.display(&ready);
    opened.headless.advance(Duration::ZERO);
    let warning = opened.headless.picture(1000, 680);
    assert!(differs_inside(
        &near,
        &warning,
        Edges {
            left: 250.0,
            top: 10.0,
            right: 860.0,
            bottom: 40.0
        }
    ));
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), []);
    assert_eq!(
        opened
            .headless
            .picture(1000, 680)
            .difference(&settled(&ready, (1000, 680))),
        None
    );
}

#[test]
fn skipped_draws_and_late_readiness_land_on_the_reduced_motion_page() {
    for screen in [
        screens::empty(),
        with_readiness(screens::found(), true, 50, 100),
        with_readiness(screens::found(), true, 100, 100),
    ] {
        let expected = screen.clone();
        let reduced = thread::spawn(move || {
            let headless = HeadlessWindow::install();
            let window = AppWindow::new().expect("create the window");
            context::with_existing_context(|ctx| {
                ctx.set_motion_preference(MotionPreference::Reduced)
            })
            .expect("context");
            window.display(&expected);
            window.show().expect("show the window");
            headless.picture(1000, 680)
        })
        .join()
        .expect("reduced motion");
        thread::spawn(move || {
            let opened = Opened::opening(&screens::empty(), (760, 560));
            opened.headless.picture(760, 560);
            opened.headless.advance(at(166));
            opened.headless.picture(1000, 680);
            opened.window.display(&screen);
            opened
                .headless
                .advance(at(174).checked_sub(at(166)).unwrap());
            let landed = opened.headless.picture(1000, 680);
            assert_eq!(landed.difference(&reduced), None);
            assert!(!opened.window.window().has_active_animations());
            assert_eq!(slint::platform::duration_until_next_timer_update(), None);
        })
        .join()
        .expect("late readiness");
    }
}

#[test]
fn the_first_resting_draw_needs_no_window_update() {
    for skip in [false, true] {
        thread::spawn(move || {
            let opened = Opened::opening(&screens::found(), SIZES[0]);
            opened.headless.picture(1000, 680);
            opened.headless.advance(at(148));
            let aperture = opened.headless.picture(1000, 680);
            assert_ne!(aperture.pixel(500, 340), DARK);
            assert_eq!(aperture.pixel(10, 10), DARK);
            opened.window.display(&screens::found());
            if skip {
                opened.headless.press(Key::Space);
            } else {
                opened
                    .headless
                    .advance(at(173).checked_sub(at(148)).unwrap());
            }
            let landed = opened.headless.picture(1000, 680);
            assert_eq!(slint::platform::duration_until_next_timer_update(), None);
            assert_eq!(
                landed.difference(&settled(&screens::found(), SIZES[0])),
                None
            );
            assert_eq!(opened.events(), []);
        })
        .join()
        .expect("land with a pending page change");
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
    let on_play = (300.0, 246.0);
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
/// in its own colours where all six are full.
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
            assert_eq!(slint::platform::duration_until_next_timer_update(), None);
            // A fill change and the last star's change end at once too.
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
    let examples: Vec<(&str, Screen, [f32; 6])> = vec![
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

/// W5-e: a fill eases to its new place, forward and back; all six full give the last one its own
/// colours, and one star less takes them away again.
#[test]
fn each_fill_change_eases_and_the_last_star_stands_out_while_all_are_full() {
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

    // All six full: the last one goes from amber down to pink.
    let almost = with_readiness(screens::found(), true, 250, 300);
    let all = with_readiness(screens::found(), true, 300, 300);
    opened.display(&almost);
    let before = opened.headless.picture(width, height);
    opened.window.display(&all);
    for (millis, step) in [(0, 0), (110, 110), (220, 110), (420, 200), (620, 200)] {
        opened.headless.advance(Duration::from_millis(step));
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("lights-up-{millis:03}.ppm")));
    }
    let ready = opened.headless.picture(width, height);
    ready.write(&pictures().join(format!("ready-{width}x{height}.ppm")));
    let last = star_box(opened.stars().edges, 5);
    let star = last.right - last.left;
    let (across, _) = last.centre();
    // On the star's middle line, a fifth and thirteen twentieths down its box.
    for (down, expected) in [(0.2_f32, [255, 155, 85]), (0.65, [255, 115, 107])] {
        let shown = ready.pixel(across as usize, down.mul_add(star, last.top) as usize);
        assert!(
            shown
                .iter()
                .zip(expected)
                .all(|(&is, to)| is.abs_diff(to) <= 6),
            "the last star is {shown:?} at {down}, not {expected:?}"
        );
    }
    // One star less: back as it was.
    opened.display(&almost);
    assert_eq!(
        opened.headless.picture(width, height).difference(&before),
        None,
        "the last star keeps its own look"
    );

    // With less motion each of these changes ends at once.
    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    opened.window.display(&all);
    assert_eq!(
        opened.headless.picture(width, height).difference(&ready),
        None,
        "the last star changes slowly with less motion"
    );
    opened.window.display(&almost);
    assert_eq!(
        opened.headless.picture(width, height).difference(&before),
        None,
        "the last star changes back slowly with less motion"
    );
    opened.window.display(&all);
    opened.headless.set_scale(2.0);
    opened
        .headless
        .picture(2 * width, 2 * height)
        .write(&pictures().join("ready-200-percent.ppm"));
}

/// W5-f: at rest the stars, the larger last one among them, lie on nothing of the page, in every
/// state at both sizes, and nothing moves or ticks while the screen stays as it is.
#[test]
fn stars_at_rest_lie_on_nothing_and_hold_still() {
    let full = |screen: Screen| with_readiness(screen, true, 100, 100);
    // All a crash panel can hold, which fills the room it has above the stars.
    let mut long_crash = screens::crash_with_a_step();
    long_crash.no_backup =
        Some("Not enough room for the backup. Free up space and try again.".into());
    long_crash.more.advanced.sandbox_off = true;
    let states: Vec<(String, Screen)> = screens::all()
        .into_iter()
        .chain([("long crash", long_crash)])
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
            let picture = opened.headless.picture(width, height);
            if state == "long crash, all six full" {
                picture.write(&pictures().join(format!("long-crash-{width}x{height}.ppm")));
            }
            let row = opened.stars().edges;
            let window = Edges {
                left: 0.0,
                top: 0.0,
                right: f32::from(width),
                bottom: f32::from(height),
            };
            assert!(window.contains(row), "{what}: {row:?} leaves the window");
            // The last star is a tenth larger than its place, about its middle.
            let place = star_box(row, 5);
            let reach = 0.05 * (row.bottom - row.top);
            let last = Edges {
                left: place.left - reach,
                top: place.top - reach,
                right: place.right + reach,
                bottom: place.bottom + reach,
            };
            // A clipped text ends with the box around it.
            for text in opened.texts().iter().filter(|text| !text.is_clipped) {
                assert!(
                    !row.overlaps(text.edges) && !last.overlaps(text.edges),
                    "{what}: the stars on {text:?}"
                );
            }
            for scrolling in tree::scroll_boxes(&opened.window) {
                assert!(
                    !row.overlaps(scrolling) && !last.overlaps(scrolling),
                    "{what}: the stars on a box at {scrolling:?}"
                );
            }
            for control in opened.controls().into_iter().chain(opened.places()) {
                assert!(
                    !row.overlaps(control.edges) && !last.overlaps(control.edges),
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

/// A crash whose one-sentence cause is `title`, a folder slot with `matches` game folders found
/// in it, and the sandbox off: the red line over the page, as in the reported case.
fn crash_with(title: &str, matches: usize) -> Screen {
    let mut screen = screens::crash();
    screen.crash = CrashNews {
        cause: Some(title.to_owned()),
        ..CrashNews::default()
    };
    screen.more.advanced.sandbox_off = true;
    if matches > 0 {
        screen.folder = Slot::Several {
            path: Some(PathBuf::from("/mnt/games/pack")),
            sentence: "Multiple game folders found.".to_owned(),
            matches: (0..matches)
                .map(|index| Match {
                    path: PathBuf::from(format!("/mnt/games/pack/game-{index}")),
                    origin: Some(Origin::FoundInside),
                })
                .collect(),
        };
    }
    screen
}

/// The card of the crash panel around its title: the smallest painted box that holds the title.
fn crash_card(opened: &Opened, title: &str) -> Edges {
    let title = opened.text(title).edges;
    tree::painted(&opened.window)
        .into_iter()
        .filter(|card| card.contains(title))
        .min_by(|one, other| (one.bottom - one.top).total_cmp(&(other.bottom - other.top)))
        .expect("a painted card around the crash panel's title")
}

/// F1, W5-f: at rest the crash panel never reaches into the row of stars: it stands only where
/// its room holds its head and 24 px of its body, and where it stands it ends above the stars.
/// With the room gone to a list of paths the list comes first, nothing of the panel is drawn or
/// takes the keyboard or a press, and the pick brings the panel back.
#[test]
fn the_crash_panel_stands_only_where_it_fits_above_the_stars() {
    // Titles that wrap to one, two and three lines at both sizes.
    let titles = [
        "The game crashed",
        "The Series S profile has no room for native 1080p upscaling",
        "The game quit before it could show its first picture because a file it needed could not be read",
    ];
    // With the sandbox off the page has this room above panel-bottom for none, three and four
    // matches found, and the panel takes this least height (its head and 24 px of its body) with
    // a title of one, two and three lines:
    //   size       room: none, three, four   least: 1, 2, 3 lines
    //   1000x680   251, 93, 57               111, 125, 143
    //   760x560    256, 114, 114             106, 118, 135
    let rooms = [[251.0, 93.0, 57.0], [256.0, 114.0, 114.0]];
    let least = [[111.0, 125.0, 143.0], [106.0, 118.0, 135.0]];
    let found = [0usize, 3, 4];
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (size, (width, height)) in SIZES.into_iter().enumerate() {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        for (column, matches) in found.into_iter().enumerate() {
            for (lines, title) in titles.into_iter().enumerate() {
                let case = format!("{what}, {matches} matches, a title of {} lines", lines + 1);
                opened.display(&crash_with(title, matches));
                let shown = opened
                    .controls()
                    .iter()
                    .any(|control| control.name == "Copy report");
                let row = opened.stars().edges;
                if shown {
                    let card = crash_card(&opened, title);
                    let place = star_box(row, 5);
                    let reach = 0.05 * (row.bottom - row.top);
                    let last = Edges {
                        left: place.left - reach,
                        top: place.top - reach,
                        right: place.right + reach,
                        bottom: place.bottom + reach,
                    };
                    assert!(
                        !card.overlaps(row) && !card.overlaps(last),
                        "{case}: the panel {card:?} reaches the stars at {row:?}"
                    );
                    let body = tree::scroll_boxes(&opened.window)
                        .into_iter()
                        .find(|box_| card.contains(*box_))
                        .expect("the panel's scrolling body");
                    assert!(
                        body.bottom - body.top >= 24.0 - 0.01,
                        "{case}: the panel shows {} px of its body",
                        body.bottom - body.top
                    );
                    if matches == 0 {
                        // Each title wraps to the lines it is named for at both sizes: one line
                        // of the title's letters is 1.2 of their size.
                        let drawn = opened.text(title);
                        let height = drawn.edges.bottom - drawn.edges.top;
                        let expected = ((lines + 1) as f32 * 1.2 * drawn.size).ceil();
                        assert!(
                            (height - expected).abs() <= 1.0,
                            "{case}: the title is {height} px high, not {expected} px"
                        );
                    }
                } else {
                    // Away: nothing of the panel is drawn or reachable, and the list is there.
                    assert!(
                        opened.words().iter().all(|word| word != title),
                        "{case}: the panel's title is drawn"
                    );
                    assert!(
                        opened
                            .controls()
                            .iter()
                            .all(|control| control.name != "Copy report"
                                && control.name != "Open full log"),
                        "{case}: the panel's control is reachable"
                    );
                    if matches > 0 {
                        opened.text("Multiple game folders found.");
                    }
                }
                let fits = rooms[size][column] >= least[size][lines];
                assert_eq!(
                    shown,
                    fits,
                    "{case}: the panel is {} where its room is {} px and it needs {} px",
                    if shown { "shown" } else { "away" },
                    rooms[size][column],
                    least[size][lines]
                );
            }
        }
    }

    // The reported case: 1000x680 with the sandbox off, a title of two lines and three game
    // folders found leave 93 px of room where the panel needs 125 px.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    opened.display(&crash_with(titles[0], 0));
    let play = opened.control("Play").edges;
    let card = crash_card(&opened, titles[0]);
    let copy = opened.control("Copy report").edges;
    let copy_in_card = (copy.centre().0 - card.left, copy.centre().1 - card.top);
    // The tip of the panel's button goes with the panel when a list takes its room.
    opened.headless.point_at(copy.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(opened.tip().is_some(), "no tip on the panel's button");
    let away = crash_with(titles[1], 3);
    opened.display(&away);
    assert!(
        opened
            .controls()
            .iter()
            .all(|control| control.name != "Copy report")
    );
    opened.headless.advance(Duration::from_millis(250));
    assert_eq!(
        opened.tip(),
        None,
        "the panel went and its button's tip stayed"
    );
    // Tab walks the page's controls and never enters the panel.
    opened.clear_focus();
    let mut reached = Vec::new();
    for _ in 0..30 {
        opened.headless.press(Key::Tab);
        if let Some(name) = opened.focused() {
            reached.push(name);
        }
    }
    assert!(reached.iter().any(|name| name == "Play"), "{reached:?}");
    assert!(
        reached
            .iter()
            .all(|name| name != "Copy report" && name != "Open full log" && name != "Fix and play"),
        "{reached:?}"
    );
    assert_eq!(opened.events(), [], "the keyboard walk reported something");
    // A press where the panel's COPY button would stand, the taller status line between Play and
    // the panel, copies nothing.
    let status = opened.text("Choose the game folder.").edges;
    let top = card.top
        + (opened.control("Play").edges.bottom - play.bottom)
        + (status.bottom - status.top);
    opened
        .headless
        .click((card.left + copy_in_card.0, top + copy_in_card.1));
    assert_eq!(opened.events(), [], "the away panel took a press");
    // Picking one of the folders gives the panel its room back.
    let picked = Screen {
        folder: screens::filled("/mnt/games/pack/game-0", Origin::Chosen),
        ..away
    };
    opened.display(&picked);
    opened.text(titles[1]);
    assert!(!crash_card(&opened, titles[1]).overlaps(opened.stars().edges));
}

/// W5-g: the pool float has left the window, the markup and the drawings.
#[test]
fn the_pool_float_has_left_the_window_and_the_tree() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (state, screen) in screens::all() {
        opened.display(&screen);
        crate::sizes::assert_only_rail_mark(&opened, state);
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
