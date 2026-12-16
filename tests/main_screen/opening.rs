//! How the window opens: over a flat dark ground the mark stands as thin lines, a light runs
//! along each and leaves it glowing, the glow cools while the stars fill white, the mark holds
//! still, and the big star grows into a window onto the launcher.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use i_slint_core::items::AccessibleRole;
use i_slint_core::{MotionPreference, context};
use sixstar::ui::{AppWindow, Event, Screen};
use slint::ComponentHandle;
use slint::platform::Key;

use crate::common::screens;
use crate::common::tree;
use crate::common::{HeadlessWindow, Picture, Rgb};
use crate::opened::Opened;
use crate::stars::{pictures, settled};

/// The ground the mark stands on, and its lines at rest.
const GROUND: Rgb = [0x20, 0x20, 0x2C];
const WHITE: Rgb = [0xF9, 0xF9, 0xF9];

/// The film's beats in milliseconds from its start. Each is a frame of the design's film at 60 a
/// second: 36, 66, 85, 139 and 173.
const FIRST_LIGHT: u64 = 600;
const MARK_FORMING: u64 = 1100;
const BLOOM_PEAK: u64 = 1417;
const CLEAN_MARK: u64 = 2317;
const DIVE_HALFWAY: u64 = 2883;
/// The mark is built 2117 ms in and holds for 417; the dive takes 633, and the launcher rests
/// from then on.
const BUILT: u64 = 2117;
const DIVE_STARTS: u64 = 2534;
const AT_REST: u64 = 3167;

const SIZES: [(u16, u16); 3] = [(1000, 680), (760, 560), (2560, 1440)];

/// A window whose opening plays, with the clock in hand.
struct Film {
    opened: Opened,
    size: (u16, u16),
    now: Cell<u64>,
}

impl Film {
    fn starts(screen: &Screen, size: (u16, u16)) -> Self {
        Self {
            opened: Opened::filming(screen, size),
            size,
            now: Cell::new(0),
        }
    }

    /// Lets the film run until `millis` after its start.
    fn runs_to(&self, millis: u64) {
        self.opened.run(millis.saturating_sub(self.now.get()));
        self.now.set(millis.max(self.now.get()));
    }

    fn picture(&self) -> Picture {
        self.opened.headless.picture(self.size.0, self.size.1)
    }

    /// The film's picture `millis` after its start.
    fn at(&self, millis: u64) -> Picture {
        self.runs_to(millis);
        self.picture()
    }
}

/// Where the design puts the mark in a window: the picked icon at 1.2 times its own size in a
/// window 1080 high, its box in the window's middle. The icon's big star reaches 168 from 256,
/// 216; its small ones reach 29 from 441 down and from 120 to 392 across in steps of 68; and its
/// box stands 256.23 high around its middle.
struct Mark {
    /// The window's pixels to one of the design's.
    unit: f32,
    /// The big star's middle, and how far its points reach.
    middle: (f32, f32),
    reach: f32,
    /// The small stars' middles from the left, and how far their points reach.
    row: [(f32, f32); 5],
    small: f32,
}

impl Mark {
    fn in_window((width, height): (u16, u16)) -> Self {
        let (width, height) = (f32::from(width), f32::from(height));
        let unit = (height / 1080.0).min(width / 1200.0);
        let (across, down) = (width / 2.0, height / 2.0);
        Self {
            unit,
            middle: (across, 48.276_f32.mul_add(-unit, down)),
            reach: 201.6 * unit,
            row: [-2.0_f32, -1.0, 0.0, 1.0, 2.0].map(|place| {
                (
                    (81.6 * unit).mul_add(place, across),
                    221.724_f32.mul_add(unit, down),
                )
            }),
            small: 34.8 * unit,
        }
    }

    /// The pixel `away` of the design's pixels straight out from the middle of the big star's
    /// edge `edge`, which runs from corner `edge` to the next one.
    fn beside(&self, edge: u8, away: f32) -> (usize, usize) {
        let from = corner(self.middle, self.reach, edge);
        let to = corner(self.middle, self.reach, edge + 1);
        let (along, down) = (to.0 - from.0, to.1 - from.1);
        // The outline runs clockwise on the screen, so its outside lies to the left of its way.
        let out = away * self.unit / along.hypot(down);
        (
            down.mul_add(out, f32::midpoint(from.0, to.0)) as usize,
            along.mul_add(-out, f32::midpoint(from.1, to.1)) as usize,
        )
    }

    /// The pixel 5 of the design's pixels above the level edge right of the top point of small
    /// star `star`.
    fn above_small(&self, star: usize) -> (usize, usize) {
        let (across, down) = self.row[star];
        let edge = 0.309_017_f32.mul_add(-self.small, down);
        (
            0.588_f32.mul_add(self.small, across) as usize,
            5.0_f32.mul_add(-self.unit, edge) as usize,
        )
    }
}

/// Corner `corner` of a star around `middle` whose points reach `reach`, clockwise from its top
/// point: the even corners are its points, the odd ones its dents.
fn corner(middle: (f32, f32), reach: f32, corner: u8) -> (f32, f32) {
    let reach = if corner.is_multiple_of(2) {
        reach
    } else {
        0.381_966 * reach
    };
    let (sin, cos) = (f32::from(corner) * 36.0).to_radians().sin_cos();
    (reach.mul_add(sin, middle.0), reach.mul_add(-cos, middle.1))
}

/// How far `point` lies from the straight line between `from` and `to`.
fn distance(point: (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
    let line = (to.0 - from.0, to.1 - from.1);
    let offset = (point.0 - from.0, point.1 - from.1);
    let along = (offset.0.mul_add(line.0, offset.1 * line.1)
        / line.0.mul_add(line.0, line.1 * line.1))
    .clamp(0.0, 1.0);
    line.0
        .mul_add(-along, offset.0)
        .hypot(line.1.mul_add(-along, offset.1))
}

/// Whether each pixel of a window lies within the glow's reach of a line of the mark: 100 of the
/// design's pixels from the big star's outline, as many at a small star's own measure, which is
/// 34.8 to 56.7, and two of the window's pixels for a line's soft edge.
fn near_the_mark(mark: &Mark, (width, height): (u16, u16)) -> Vec<bool> {
    let stars = [(mark.middle, mark.reach, 100.0)].into_iter().chain(
        mark.row
            .map(|middle| (middle, mark.small, 100.0 * 34.8 / 56.7)),
    );
    let lines: Vec<_> = stars
        .flat_map(|(middle, reach, glow): ((f32, f32), f32, f32)| {
            (0..10).map(move |edge| {
                (
                    corner(middle, reach, edge),
                    corner(middle, reach, edge + 1),
                    glow.mul_add(mark.unit, 2.0),
                )
            })
        })
        .collect();
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (f32::from(x) + 0.5, f32::from(y) + 0.5)))
        .map(|point| {
            lines
                .iter()
                .any(|&(from, to, glow)| distance(point, from, to) <= glow)
        })
        .collect()
}

fn every_pixel(picture: &Picture) -> impl Iterator<Item = ((usize, usize), Rgb)> {
    (0..picture.height)
        .flat_map(move |y| (0..picture.width).map(move |x| ((x, y), picture.pixel(x, y))))
}

/// How far a pixel is from the ground: the sum over its three colours.
fn light(pixel: Rgb) -> u32 {
    pixel
        .into_iter()
        .zip(GROUND)
        .map(|(drawn, ground)| u32::from(drawn.abs_diff(ground)))
        .sum()
}

/// A colour and not a grey: the ground, the white of the lines, their white-hot and every blend
/// of these are greys.
fn is_coloured([red, green, blue]: Rgb) -> bool {
    red.max(green).max(blue) - red.min(green).min(blue) > 40
}

/// The white of the mark at rest, give or take one step of 255.
fn is_white(pixel: Rgb) -> bool {
    pixel
        .into_iter()
        .zip(WHITE)
        .all(|(drawn, white)| drawn.abs_diff(white) <= 1)
}

/// The lines of the film's markup that draw time as it passes instead of handing it to a curve.
/// Time enters the markup as the share of a span of frames that has passed: each such share is
/// to be the argument of a curve, and the film's two clocks are to be read nowhere else.
fn drawn_without_a_curve(markup: &str) -> Vec<&str> {
    const CURVES: [&str; 6] = [
        "quart-out(",
        "cubic-out(",
        "sine-out(",
        "sine-in-out(",
        "dying(",
        "pow(",
    ];
    const CLOCKS: [&str; 4] = [
        "root.frame",
        "self.frame",
        "root.dive-frame",
        "self.dive-frame",
    ];
    markup
        .lines()
        .filter(|line| {
            let code = line.split("//").next().unwrap_or_default();
            let bare_span = code
                .match_indices("Opening.span(")
                .any(|(at, _)| !CURVES.into_iter().any(|curve| code[..at].ends_with(curve)));
            let bare_clock = CLOCKS
                .into_iter()
                .flat_map(|clock| code.match_indices(clock))
                .any(|(at, _)| !code[..at].ends_with("Opening.span("));
            bare_span || bare_clock
        })
        .collect()
}

/// How far a series bends away from the straight line between its ends, as a share of the way
/// between them: nothing for a ramp.
fn bend(series: &[f32]) -> f32 {
    let (first, last) = (series[0], series[series.len() - 1]);
    let steps = (series.len() - 1) as f32;
    let furthest = series
        .iter()
        .enumerate()
        .map(|(step, value)| ((last - first).mul_add(step as f32 / steps, first) - value).abs())
        .fold(0.0, f32::max);
    furthest / (last - first).abs()
}

fn assert_curve(series: &[f32], what: &str) {
    let rises = series.windows(2).all(|pair| pair[0] <= pair[1]);
    let falls = series.windows(2).all(|pair| pair[0] >= pair[1]);
    assert!(rises || falls, "{what} turns back: {series:?}");
    assert!(
        bend(series) >= 0.1,
        "{what} is a ramp, or stands: {series:?}"
    );
}

/// W14-a: the film plays on a flat dark ground, and until the dive nothing of the launcher is in
/// the window: no word, no control, no place of the rail and no star.
#[test]
fn opening_plays_on_a_flat_dark_ground_before_the_launcher_is_drawn() {
    for size in SIZES {
        thread::spawn(move || {
            let what = format!("{}x{}", size.0, size.1);
            let film = Film::starts(&screens::found(), size);
            // The lines come out of the dark from frame 7 on, 117 ms in.
            for millis in [0, 100] {
                let odd = every_pixel(&film.at(millis)).find(|&(_, pixel)| pixel != GROUND);
                assert_eq!(odd, None, "{what}: not the flat ground {millis} ms in");
            }
            for millis in [FIRST_LIGHT, BLOOM_PEAK, CLEAN_MARK, DIVE_STARTS - 2] {
                film.at(millis);
                assert_eq!(
                    film.opened.words(),
                    Vec::<String>::new(),
                    "{what}: {millis} ms in"
                );
                let launcher: Vec<_> = film
                    .opened
                    .nodes()
                    .into_iter()
                    .filter(|node| {
                        node.is_control()
                            || node.is_place()
                            || node.role == AccessibleRole::ProgressIndicator
                    })
                    .collect();
                assert_eq!(launcher, [], "{what}: {millis} ms in");
            }
        })
        .join()
        .expect("the film at this size");
    }
}

/// W14-a: the film's clock starts with the window's first frame, however late that frame comes:
/// a window that takes a second to draw itself still shows the film from its dark start.
#[test]
fn film_starts_with_the_windows_first_frame_however_late() {
    let (width, height) = SIZES[0];
    let opened = Opened::opening(&screens::found(), SIZES[0]);
    opened.run(1000);
    let picture = || opened.headless.picture(width, height);
    let is_flat = |picture: &Picture| every_pixel(picture).all(|(_, pixel)| pixel == GROUND);
    assert!(
        is_flat(&picture()),
        "the first frame is not the flat ground"
    );
    // Two ticks after that frame, in which the glow is painted and the clock starts, and 98 ms
    // more: the film is 98 ms old and still dark. 400 more, and its lines stand.
    opened.run(100);
    assert!(
        is_flat(&picture()),
        "the film is past its dark start 100 ms after its first frame"
    );
    opened.run(400);
    assert!(!is_flat(&picture()), "no line 500 ms after the first frame");
}

/// W14-a: the mark first stands as thin white lines with dark insides: no colour anywhere, and
/// each line 5 of the design's pixels wide, on the small stars as on the big one.
#[test]
fn mark_first_stands_as_thin_white_lines_with_dark_insides() {
    for size in SIZES {
        thread::spawn(move || {
            let what = format!("{}x{}", size.0, size.1);
            let mark = Mark::in_window(size);
            let film = Film::starts(&screens::found(), size);
            // The lines have come out of the dark by frame 25, and the first light starts at 33.
            let lines = film.at(500);
            let coloured = every_pixel(&lines).find(|&(_, pixel)| is_coloured(pixel));
            assert_eq!(coloured, None, "{what}: a colour among the lines");
            for (across, down) in [mark.middle].into_iter().chain(mark.row) {
                assert_eq!(
                    lines.pixel(across as usize, down as usize),
                    GROUND,
                    "{what}: the inside of the star around {across}, {down}"
                );
            }

            // Down across the level edge beside a star's top point, on either side of it, a
            // line's ink adds up to the line's width, and its middle is all white. The rows end
            // a pixel and a half under the line, above the next line down.
            let width = 5.0 * mark.unit;
            for ((across, down), reach, share) in [
                (mark.middle, mark.reach, 0.45_f32),
                (mark.middle, mark.reach, -0.45),
                (mark.row[0], mark.small, 0.37),
                (mark.row[4], mark.small, -0.37),
            ] {
                let x = share.mul_add(reach, across) as usize;
                let top = 0.309_017_f32.mul_add(-reach, down);
                let rows = (top - 3.0) as usize..(top + width + 1.5) as usize;
                let ink: f32 = rows
                    .clone()
                    .map(|y| f32::from(lines.pixel(x, y)[0].saturating_sub(GROUND[0])) / 217.0)
                    .sum();
                assert!(
                    (ink - width).abs() <= 0.3,
                    "{what}: the line at {x} is {ink} pixels wide, not {width}"
                );
                let whitest = rows
                    .map(|y| lines.pixel(x, y))
                    .max()
                    .expect("rows across the line");
                assert!(
                    whitest.into_iter().all(|colour| colour >= 245),
                    "{what}: the line at {x} is {whitest:?} at its whitest"
                );
            }
        })
        .join()
        .expect("the film at this size");
    }
}

/// W14-a: one light runs along every line, the big star's from its top point and then the five
/// small stars' from the left, and leaves each glowing: amber at the big star's top left, coral
/// at its left, magenta at its bottom and violet at its right. The glow hugs its line and leaves
/// the star's inside dark, and as it cools the star fills from its middle.
#[test]
fn light_runs_every_line_and_leaves_it_glowing_in_the_hues_of_the_tour() {
    let size = SIZES[0];
    let mark = Mark::in_window(size);
    let film = Film::starts(&screens::found(), size);
    let at = |picture: &Picture, (x, y): (usize, usize)| picture.pixel(x, y);
    let middle = (mark.middle.0 as usize, mark.middle.1 as usize);

    // Frame 36. The light has run a fifth of the big star's outline, clockwise from its top
    // point, and stands on the level edge right of that point, 95 hundredths of the way to the
    // right point: on the line's middle, 0.9154 times 121.84 right of 500 and 0.3090 times
    // 121.84 above 309.60. The edge behind it glows; the star's bottom and left do not yet, and
    // no small star does.
    let first = film.at(FIRST_LIGHT);
    let behind = light(at(&first, mark.beside(0, 8.0)));
    assert!(
        behind >= 150,
        "{behind} beside the first edge at first light"
    );
    for edge in 4..=7 {
        assert_eq!(
            at(&first, mark.beside(edge, 8.0)),
            GROUND,
            "edge {edge} glows at first light"
        );
    }
    for star in 0..5 {
        assert_eq!(
            at(&first, mark.above_small(star)),
            GROUND,
            "small star {star} glows at first light"
        );
    }
    let [red, green, blue] = first.pixel(611, 271);
    assert!(
        red >= 250 && (240..=250).contains(&green) && (228..=242).contains(&blue),
        "no white-hot light at 611, 271: {red}, {green}, {blue}"
    );

    // Frame 65. Every edge of the big star glows, and so do the first three small stars; the
    // fourth starts at frame 66 and the fifth at 70.
    let forming = film.at(1090);
    for edge in 0..10 {
        let glow = light(at(&forming, mark.beside(edge, 8.0)));
        assert!(glow >= 150, "{glow} beside edge {edge} of the lit big star");
    }
    for star in 0..3 {
        let glow = light(at(&forming, mark.above_small(star)));
        assert!(glow >= 100, "{glow} above small star {star}");
    }
    for star in 3..5 {
        assert_eq!(
            at(&forming, mark.above_small(star)),
            GROUND,
            "small star {star} glows before its turn"
        );
    }

    // Frame 85, the bloom's peak: the hues, 8 of the design's pixels beside each edge's middle.
    let peak = film.at(BLOOM_PEAK);
    let hue = |edge: u8| at(&peak, mark.beside(edge, 8.0)).map(i32::from);
    for edge in [7, 8, 9] {
        let [red, green, blue] = hue(edge);
        assert!(
            red >= 150 && red - green >= 40 && green - blue >= 30,
            "edge {edge} at the top left is not amber: {red}, {green}, {blue}"
        );
    }
    let [red, green, blue] = hue(6);
    assert!(
        red >= 150 && red - blue >= 35 && blue - green >= 8,
        "edge 6 at the left is not coral: {red}, {green}, {blue}"
    );
    let [red, green, blue] = hue(5);
    assert!(
        red >= 130 && (0..=35).contains(&(red - blue)) && blue - green >= 50,
        "edge 5 at the bottom is not magenta: {red}, {green}, {blue}"
    );
    for edge in [2, 3, 4] {
        let [red, green, blue] = hue(edge);
        assert!(
            (red - blue).abs() <= 14 && blue - green >= 50,
            "edge {edge} at the right is not violet: {red}, {green}, {blue}"
        );
    }

    // The glow hugs its line. Beside the level edge right of the top point it is down to half
    // of what it is 2.5 pixels out somewhere between 12 and 30 pixels: the painter's own test
    // holds it to 18. And the big star's inside stays dark.
    let out = |away: f32| light(at(&peak, mark.beside(1, away)));
    assert!(
        out(12.0) * 2 >= out(2.5) && out(30.0) * 2 <= out(2.5),
        "{} beside the line, {} at 12 pixels and {} at 30",
        out(2.5),
        out(12.0),
        out(30.0)
    );
    let inside = light(at(&peak, middle));
    assert!(
        inside <= 30,
        "{inside} in the big star's middle at the peak"
    );

    // Frame 105. The glow is dying, and the big star has filled white-hot from its middle.
    let cooling = film.at(1750);
    let (now, before) = (
        light(at(&cooling, mark.beside(3, 8.0))),
        light(at(&peak, mark.beside(3, 8.0))),
    );
    assert!(
        now * 5 >= before && now * 3 <= before * 2,
        "{now} of the peak's {before} beside edge 3"
    );
    let [red, green, blue] = at(&cooling, middle);
    assert!(
        red >= 245 && green >= 240 && blue >= 230,
        "the big star's middle is not filled: {red}, {green}, {blue}"
    );
}

/// W14-a: the mark goes clean, lit, clean and no more, and at no frame does light leave its
/// lines: whatever the film draws before the dive lies within the glow's reach of a line of the
/// mark. A shape inside that reach, where the glow itself lies, is not told from the glow here.
#[test]
fn mark_goes_clean_lit_clean_and_no_light_leaves_its_lines() {
    let size = SIZES[0];
    let near = near_the_mark(&Mark::in_window(size), size);
    let film = Film::starts(&screens::found(), size);
    let mut states = Vec::new();
    for millis in (0..DIVE_STARTS).step_by(33) {
        let picture = film.at(millis);
        let mut state = "dark";
        for ((x, y), pixel) in every_pixel(&picture) {
            if pixel == GROUND {
                continue;
            }
            assert!(
                near[y * picture.width + x],
                "{millis} ms in: {pixel:?} at {x}, {y}, away from every line"
            );
            if is_coloured(pixel) {
                state = "lit";
            } else if state == "dark" {
                state = "clean";
            }
        }
        if states.last() != Some(&state) {
            states.push(state);
        }
    }
    assert_eq!(states, ["dark", "clean", "lit", "clean"]);
}

/// W14-a: what the film draws moves on curves, never on a straight ramp. Read off its pictures
/// frame by frame: the lines' coming, the glow's dying, the big star's filling, its growing in
/// the dive and the launcher's coming to rest.
#[test]
fn what_the_film_draws_moves_on_curves() {
    let size = SIZES[0];
    let mark = Mark::in_window(size);
    let film = Film::starts(&screens::found(), size);
    let frame = |frame: u64| frame * 1000 / 60;
    let (across, down) = (mark.middle.0 as usize, mark.middle.1 as usize);

    // The lines come out of the dark from frame 7 to 25: the middle of the line on the level
    // edge right of the big star's top point.
    let on_the_line = (
        0.45_f32.mul_add(mark.reach, mark.middle.0) as usize,
        2.5_f32.mul_add(mark.unit, 0.309_017_f32.mul_add(-mark.reach, mark.middle.1)) as usize,
    );
    let coming: Vec<f32> = (7..=25)
        .map(|at| f32::from(film.at(frame(at)).pixel(on_the_line.0, on_the_line.1)[0]))
        .collect();
    assert_curve(&coming, "the lines' coming");

    // From frame 91 to 127 the glow dies, here at the big star's right, and until frame 121 the
    // star fills: the white across its middle, between the insides of its lines.
    let beside = mark.beside(3, 8.0);
    let reach = (0.42 * mark.reach) as usize;
    let cooling: Vec<Picture> = (91..=127).map(|at| film.at(frame(at))).collect();
    let dying: Vec<f32> = cooling
        .iter()
        .map(|picture| light(picture.pixel(beside.0, beside.1)) as f32)
        .collect();
    assert_curve(&dying, "the glow's dying");
    let filling: Vec<f32> = cooling[..=30]
        .iter()
        .map(|picture| {
            (across - reach..=across + reach)
                .filter(|&x| picture.pixel(x, down)[0] >= 200)
                .count() as f32
        })
        .collect();
    assert_curve(&filling, "the big star's filling");

    // The dive takes 38 frames. For the first 14 the big star's top point is still in the
    // window, and how far it stands above the star's middle is how far the star reaches. The
    // launcher is drawn 1.12 times as large as it rests at first, where Play is 438 wide.
    let mut growing = Vec::new();
    let mut resting = Vec::new();
    for at in 0..=38 {
        let picture = film.at(DIVE_STARTS + frame(at));
        if at <= 14 {
            let top = (0..picture.height)
                .find(|&y| picture.pixel(across, y) != GROUND)
                .expect("the big star's top point");
            growing.push(mark.middle.1 - top as f32);
        }
        let play = film.opened.control("Play").edges;
        resting.push(play.right - play.left);
    }
    assert_curve(&growing, "the big star's growing");
    assert_curve(&resting, "the launcher's coming to rest");
    assert!(
        (resting[0] - 490.56).abs() <= 0.5 && (resting[38] - 438.0).abs() <= 0.01,
        "Play is {} wide as the dive starts and {} as it ends",
        resting[0],
        resting[38]
    );
}

/// W14-a: every value the film draws passes through a curve. Time enters the film's markup as
/// the share of a span of frames that has passed; each such share is handed straight to a curve,
/// and the film's two clocks are read nowhere else.
#[test]
fn time_reaches_what_the_film_draws_only_through_a_curve() {
    // A share of time drawn as it is, one beside a curve's, and a clock read outside a span.
    let ramps = [
        "width: 100px * Opening.span(root.frame, 0, 10);",
        "opacity: Opening.quart-out(Opening.span(root.frame, 7, 18)) * Opening.span(self.frame, 0, 9);",
        "x: root.frame * 1px;",
        "height: Opening.sine-out(self.dive-frame / 38) * 1px;",
    ];
    assert_eq!(drawn_without_a_curve(&ramps.join("\n")), ramps);
    let curves = [
        "opacity: Opening.quart-out(Opening.span(root.frame, 7, 18));",
        "// width: 100px * Opening.span(root.frame, 0, 10);",
        "private property <float> grown: pow(Opening.span(self.dive-frame, 0, 26.6), 2.2);",
        "lit: Opening.dying(Opening.span(root.frame, 91, 36), Opening.edge-rates[edge]);",
        "public pure function span(frame: float, start: float, frames: float) -> float {",
    ];
    assert_eq!(
        drawn_without_a_curve(&curves.join("\n")),
        Vec::<&str>::new()
    );

    let markup = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/opening.slint"))
        .expect("read the film's markup");
    assert_eq!(drawn_without_a_curve(&markup), Vec::<&str>::new());
    // It is the film that was read: its lines come out of the dark on a curve.
    assert!(markup.contains("appear: Opening.quart-out(Opening.span(self.frame, 7, 18));"));
    // The clocks come in as shares of the film's two parts, each read once to count its frames.
    let read: Vec<&str> = markup
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("self.build") || line.contains("self.dive "))
        .collect();
    assert_eq!(
        read,
        [
            "private property <float> frame: self.build * Opening.build-frames;",
            "private property <float> dive-frame: self.dive * Opening.dive-frames;",
        ]
    );
}

/// W14-a: the clean mark holds, then the big star grows from its own middle into a window with
/// the launcher inside and a thin white rim, until the launcher fills the window at rest, 3167
/// ms in: under the 3.5 s the whole opening may take.
#[test]
fn big_star_grows_into_a_window_onto_the_launcher_which_comes_to_rest() {
    let size = SIZES[0];
    let ended = settled(&screens::found(), size);
    let film = Film::starts(&screens::found(), size);

    // The dive starts 2534 ms in. A millisecond before that the mark is still only the mark.
    let held = film.at(DIVE_STARTS - 1);
    let coloured = every_pixel(&held).find(|&(_, pixel)| is_coloured(pixel));
    assert_eq!(coloured, None, "a colour in the held mark");
    let star = held.pixel(500, 309);
    assert!(is_white(star), "the big star's middle is {star:?}");

    // Frame 173, the dive halfway. The star's points reach 620 from its middle at 500, 309.6,
    // so its level edges stand at 117.9 and the rim under them is 4.6 wide: ground above, four
    // rows of white, the launcher below. Looked at where the launcher is bare page: between
    // its rail and its left column, and between its two columns.
    let halfway = film.at(DIVE_HALFWAY);
    for x in [200, 673] {
        assert_eq!(halfway.pixel(x, 106), GROUND, "above the star at {x}");
        let rim = (108..=130)
            .filter(|&y| is_white(halfway.pixel(x, y)))
            .count();
        assert!(
            (3..=6).contains(&rim),
            "the rim at {x} is {rim} rows of white"
        );
        assert_ne!(
            halfway.pixel(x, 136),
            GROUND,
            "no launcher under the rim at {x}"
        );
    }
    // In the star's middle the launcher shows, and the window's corners are still ground.
    let star = halfway.pixel(500, 309);
    assert!(
        star != GROUND && !is_white(star),
        "no launcher in the star's middle: {star:?}"
    );
    for (x, y) in [(2, 2), (997, 2), (2, 677), (997, 677)] {
        assert_eq!(halfway.pixel(x, y), GROUND, "the corner at {x}, {y}");
    }
    // The launcher is in the window now, drawn 1.024 times as large as it rests around the
    // star's middle: Play, 438 wide from 216 at rest, is 448.6 wide from 209.1. It takes no
    // click yet.
    let play = film.opened.control("Play").edges;
    assert!(
        (play.left - 209.14).abs() <= 0.5 && (play.right - play.left - 448.58).abs() <= 0.5,
        "Play at {play:?} halfway through the dive"
    );
    assert!(!film.opened.places().is_empty(), "no rail in the dive");
    film.opened.headless.point_at((1.0, 1.0));

    // 3167 ms in the launcher rests, its stars still empty: once they have filled, the window
    // is the one that a click opened at once, and takes clicks.
    film.runs_to(AT_REST);
    let play = film.opened.control("Play").edges;
    assert!(
        (play.left - 216.0).abs() <= 0.01 && (play.right - play.left - 438.0).abs() <= 0.01,
        "Play at {play:?} at rest"
    );
    film.opened.settle();
    assert_eq!(
        film.picture().difference(&ended),
        None,
        "not the launcher at rest"
    );
    film.opened.headless.click(play.centre());
    assert_eq!(film.opened.events(), [Event::Play]);
}

/// W14-b: a click or a key ends the opening at once on the launcher at rest, and does nothing
/// else, also while the mark holds still and while the view dives into it. `stars.rs` holds the
/// same for the time the mark builds.
#[test]
fn click_or_key_while_the_mark_holds_or_the_view_dives_only_ends_the_opening() {
    let size = SIZES[0];
    let ended = Arc::new(settled(&screens::found(), size));
    // Where Play stands once the launcher rests.
    let on_play = (300.0, 315.0);
    for millis in [2300, 2800] {
        for key in [None, Some(Key::Return), Some(Key::Tab)] {
            let ended = Arc::clone(&ended);
            thread::spawn(move || {
                let what = format!("{key:?} {millis} ms in");
                let film = Film::starts(&screens::found(), size);
                film.at(millis);
                match key {
                    Some(key) => film.opened.headless.press(key),
                    None => film.opened.headless.click(on_play),
                }
                assert_eq!(film.opened.events(), [], "{what}: the launcher got it");
                assert!(
                    film.opened
                        .focused_node()
                        .is_none_or(|node| !node.is_control() && !node.is_place()),
                    "{what}: the keyboard went to {:?}",
                    film.opened.focused()
                );
                film.opened.headless.point_at((1.0, 1.0));
                film.opened.settle();
                assert_eq!(
                    film.picture().difference(&ended),
                    None,
                    "{what}: not the launcher at rest"
                );
                // The next click is the launcher's.
                film.opened.headless.click(on_play);
                assert_eq!(
                    film.opened.events(),
                    [Event::Play],
                    "{what}: the next click"
                );
            })
            .join()
            .expect("the film of this input");
        }
    }
}

/// W14-c: with less motion no film plays. The window opens on the launcher, which takes a click
/// at once, the film's pictures are not in it, and nothing waits to move. `stars.rs` holds that
/// its first picture is the launcher at rest.
#[test]
fn with_less_motion_no_film_plays_and_nothing_waits() {
    let (width, height) = SIZES[0];
    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    let events = Rc::new(RefCell::new(Vec::new()));
    window.on_event({
        let events = Rc::clone(&events);
        move |event| events.borrow_mut().push(event)
    });
    window.display(&screens::found());
    window.show().expect("show the window");
    headless.resize(width, height);
    headless.picture(width, height);

    let images = tree::images(&window);
    assert!(images.is_empty(), "a picture of the film: {images:?}");
    assert!(!window.window().has_active_animations(), "something moves");
    assert_eq!(
        slint::platform::duration_until_next_timer_update(),
        None,
        "a timer waits"
    );
    headless.click((300.0, 315.0));
    assert_eq!(events.take(), [Event::Play]);
}

/// W14-e: the held mark and the launcher at rest are still frames. Nothing moves, so nothing is
/// drawn again, and while the mark holds, all that waits is the timer that ends the hold.
#[test]
fn held_mark_and_the_launcher_at_rest_are_still_frames() {
    let film = Film::starts(&screens::found(), SIZES[0]);
    let window = film.opened.window.window();

    let held = film.at(BUILT + 83);
    assert!(
        !window.has_active_animations(),
        "something moves while the mark holds"
    );
    assert_eq!(
        slint::platform::duration_until_next_timer_update(),
        Some(Duration::from_millis(DIVE_STARTS - BUILT - 83)),
        "what waits while the mark holds"
    );
    for millis in [BUILT + 200, DIVE_STARTS - 1] {
        assert_eq!(
            film.at(millis).difference(&held),
            None,
            "the held mark changes by {millis} ms"
        );
        assert!(
            !window.has_active_animations(),
            "something moves {millis} ms in"
        );
    }

    film.runs_to(AT_REST);
    film.opened.settle();
    let rested = film.picture();
    assert!(!window.has_active_animations(), "something moves at rest");
    assert_eq!(
        slint::platform::duration_until_next_timer_update(),
        None,
        "a timer runs at rest"
    );
    film.opened.settle();
    assert_eq!(
        film.picture().difference(&rested),
        None,
        "the launcher at rest changes"
    );
}

/// W14-f: pictures of the film's six beats at three sizes, for the eye, beside the design's own
/// frames of the same beats. And what a number can say of them: the clean mark stands in the
/// window's middle, as large against it as the design draws it, and the glow shows no bands.
/// That the lines are evenly wide and soft-edged is held above, at the same three sizes.
#[test]
fn pictures_of_the_six_beats_at_three_sizes() {
    // The clean mark's box in each window: its first and last column, and its first and last
    // row. The design's own frame at 1000 by 680 has it from 376 to 623 and from 182 to 497.
    let boxes: [[usize; 4]; 3] = [
        [376, 623, 182, 497],
        [278, 481, 150, 409],
        [1018, 1541, 386, 1053],
    ];
    for (size, designed) in SIZES.into_iter().zip(boxes) {
        thread::spawn(move || {
            let (width, height) = size;
            let what = format!("{width}x{height}");
            let dir = pictures();
            let named = |beat: &str| dir.join(format!("w14-{beat}-{what}.ppm"));
            let mark = Mark::in_window(size);
            let film = Film::starts(&screens::found(), size);
            film.at(FIRST_LIGHT).write(&named("first-light"));
            film.at(MARK_FORMING).write(&named("mark-forming"));
            let peak = film.at(BLOOM_PEAK);
            peak.write(&named("bloom-peak"));
            let clean = film.at(CLEAN_MARK);
            clean.write(&named("clean-mark"));
            film.at(DIVE_HALFWAY).write(&named("dive-halfway"));
            film.runs_to(AT_REST);
            film.opened.settle();
            film.picture().write(&named("at-rest"));

            // The clean mark is white on the ground and nothing else, every star filled.
            let coloured = every_pixel(&clean).find(|&(_, pixel)| is_coloured(pixel));
            assert_eq!(coloured, None, "{what}: a colour in the clean mark");
            for (across, down) in [mark.middle].into_iter().chain(mark.row) {
                let star = clean.pixel(across as usize, down as usize);
                assert!(
                    is_white(star),
                    "{what}: the middle of the star around {across}, {down} is {star:?}"
                );
            }
            let mut drawn = [usize::MAX, 0, usize::MAX, 0];
            for ((x, y), pixel) in every_pixel(&clean) {
                if pixel != GROUND {
                    drawn = [
                        drawn[0].min(x),
                        drawn[1].max(x),
                        drawn[2].min(y),
                        drawn[3].max(y),
                    ];
                }
            }
            assert!(
                drawn
                    .into_iter()
                    .zip(designed)
                    .all(|(drawn, designed)| drawn.abs_diff(designed) <= 1),
                "{what}: the clean mark stands at {drawn:?}, designed at {designed:?}"
            );
            let [left, right, top, bottom] = drawn;
            assert!(
                (left + right + 1).abs_diff(usize::from(width)) <= 2
                    && (top + bottom + 1).abs_diff(usize::from(height)) <= 2,
                "{what}: the clean mark at {drawn:?} is not in the window's middle"
            );

            // Out from the level edge right of the big star's top point, where the peak's glow
            // falls from a third of its strength to a twentieth, no colour stands for more
            // than four pixels in a row.
            let (x, from) = mark.beside(1, 70.0);
            let (_, to) = mark.beside(1, 30.0);
            let mut longest = 0;
            let mut run = 0;
            let mut before = None;
            for y in from..to {
                let pixel = peak.pixel(x, y);
                run = if before == Some(pixel) { run + 1 } else { 1 };
                longest = longest.max(run);
                before = Some(pixel);
            }
            assert!(
                longest <= 4,
                "{what}: a band {longest} pixels wide in the glow"
            );
        })
        .join()
        .expect("the film at this size");
    }
}
