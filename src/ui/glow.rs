//! Paints the glow of the mark the window opens with: light that hugs a line and fades with the
//! distance from it. The markup draws the lines themselves and lays these pictures behind them.

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// A place on one of the mark's stars: right of the star's middle and below it, where the star's
/// points reach 1.
type Point = (f32, f32);

/// A star's dents lie this far from its middle, and the five lines its edges lie on pass it this
/// far. From the middle, each of those lines lies straight this way, the first one up.
const DENT: f32 = 0.381_966;
const EDGE_FROM_MIDDLE: f32 = 0.309_017;
const TOWARDS_LINES: [Point; 5] = [
    (0.0, -1.0),
    (0.951_057, -0.309_017),
    (0.587_785, 0.809_017),
    (-0.587_785, 0.809_017),
    (-0.951_057, -0.309_017),
];

/// The design's pixels, of which a window 1080 high shows one as one of its own: the big star's
/// points reach 201.6 of them and a small star's 34.8, the lines are 5 wide, and a small star
/// glows as wide as a star of 56.7 would at the big one's measure.
const BIG: f32 = 201.6;
const SMALL: f32 = 34.8;
const SMALL_GLOW: f32 = 56.7;
const LINE: f32 = 5.0;
/// The glow ends this many of those pixels from its line, and is this strong beside it, of 1.
const END: f32 = 100.0;
const PEAK: f32 = 0.96;
/// Inside a star the glow thins out between these distances, so that the star's middle stays
/// dark.
const DARK_FROM: f32 = 14.0;
const DARK_BY: f32 = 70.0;

/// Half a picture's side in star radii: around one edge of the big star, and around a small star.
/// Each leaves the glow room to end inside the picture.
const EDGE_HALF: f32 = 0.87;
const STAR_HALF: f32 = 2.75;
/// A picture is at most this many pixels wide; a larger one is drawn from this size.
const LARGEST: i32 = 1024;

/// The big star's glow goes around these hues: amber at its top left, rose at its lower left,
/// magenta at its bottom and violet at its right. Each is red, green and blue of 255.
const AMBER: [f32; 3] = [249.0, 158.0, 53.0];
const ROSE: [f32; 3] = [255.0, 135.0, 161.0];
const MAGENTA: [f32; 3] = [222.0, 85.0, 194.0];
const VIOLET: [f32; 3] = [169.0, 58.0, 165.0];
/// The five small stars' glow, from the left one's plum to the right one's pink.
const ROW: [[f32; 3]; 5] = [
    [157.0, 65.0, 145.0],
    [172.0, 44.0, 158.0],
    [200.0, 67.0, 168.0],
    [234.0, 113.0, 176.0],
    [253.0, 138.0, 180.0],
];

/// The glow of line `line` of the mark as a square picture `side` pixels wide, see-through where
/// nothing glows: lines 0 to 9 are the big star's edges, clockwise from its top point, each with
/// its edge's middle at the picture's own; lines 10 to 14 are the small stars from the left, each
/// star's middle at the picture's. No picture for any other line or for no pixels.
pub(crate) fn paint(line: i32, side: i32) -> Image {
    let (Some(glow), Ok(side)) = (Glow::of(line), u16::try_from(side.min(LARGEST))) else {
        return Image::default();
    };
    if side == 0 {
        return Image::default();
    }
    Image::from_rgba8_premultiplied(glow.picture(side))
}

/// What one picture shows.
struct Glow {
    /// The picture's middle, and half its side.
    middle: Point,
    half: f32,
    /// The middles of the lines that glow in it, each from one corner of its star to the next.
    lines: Vec<[Point; 2]>,
    /// How many of the design's pixels a star radius is, for the glow's width.
    scale: f32,
    /// The lines' width in those pixels.
    width: f32,
    /// One colour for the whole picture, or the big star's hues by place.
    colour: Option<[f32; 3]>,
}

impl Glow {
    fn of(line: i32) -> Option<Self> {
        let line = u8::try_from(line).ok()?;
        match line {
            0..=9 => {
                let (from, to) = (corner(line), corner(line + 1));
                Some(Self {
                    middle: (f32::midpoint(from.0, to.0), f32::midpoint(from.1, to.1)),
                    half: EDGE_HALF,
                    lines: vec![middle_of_line(line, BIG, LINE)],
                    scale: BIG,
                    width: LINE,
                    colour: None,
                })
            }
            10..=14 => {
                let width = LINE * SMALL_GLOW / SMALL;
                Some(Self {
                    middle: (0.0, 0.0),
                    half: STAR_HALF,
                    lines: (0..10)
                        .map(|edge| middle_of_line(edge, SMALL_GLOW, width))
                        .collect(),
                    scale: SMALL_GLOW,
                    width,
                    colour: Some(ROW[usize::from(line - 10)]),
                })
            }
            _ => None,
        }
    }

    fn picture(&self, side: u16) -> SharedPixelBuffer<Rgba8Pixel> {
        let mut picture = SharedPixelBuffer::<Rgba8Pixel>::new(side.into(), side.into());
        let pixel = 2.0 * self.half / f32::from(side);
        let (left, top) = (self.middle.0 - self.half, self.middle.1 - self.half);
        let rows = picture.make_mut_slice().chunks_exact_mut(side.into());
        for (row, pixels) in (0..side).zip(rows) {
            for (column, drawn) in (0..side).zip(pixels) {
                let point = (
                    (f32::from(column) + 0.5).mul_add(pixel, left),
                    (f32::from(row) + 0.5).mul_add(pixel, top),
                );
                let strength = self.strength(point);
                if strength <= 0.0 {
                    continue;
                }
                let colour = self.colour.unwrap_or_else(|| hue(point));
                let noise = Noise::at(column, row);
                // The colours are kept multiplied by the alpha, so none may pass it.
                let alpha = noise.step(255.0 * strength, 3);
                let [r, g, b] = [0_u8, 1, 2].map(|channel| {
                    noise
                        .step(colour[usize::from(channel)] * strength, channel)
                        .min(alpha)
                });
                *drawn = Rgba8Pixel { r, g, b, a: alpha };
            }
        }
        picture
    }

    /// How strong the glow is at `point`, of 1: that of the nearest of its lines.
    fn strength(&self, point: Point) -> f32 {
        let nearest = self
            .lines
            .iter()
            .map(|&[from, to]| distance(point, from, to))
            .fold(f32::INFINITY, f32::min);
        let beside = nearest.mul_add(self.scale, -(self.width / 2.0)).max(0.0);
        if beside >= END {
            return 0.0;
        }
        let dark = if beside > DARK_FROM && is_inside(point) {
            smooth(DARK_FROM, DARK_BY, beside)
        } else {
            0.0
        };
        PEAK * fall(beside) * (1.0 - dark)
    }
}

/// The glow this many of the design's pixels beside its line, of 1 on the line: half within
/// about 18, and nothing from `END` on.
fn fall(beside: f32) -> f32 {
    let wide = 0.83 * (-beside / 28.5).exp();
    let tight = 0.17 * (-beside / 9.0).exp();
    (wide + tight) * (1.0 - smooth(8.5, END, beside))
}

/// 0 up to `from`, 1 from `to` on, and a soft step between the two.
fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let share = ((value - from) / (to - from)).clamp(0.0, 1.0);
    share * share * 2.0_f32.mul_add(-share, 3.0)
}

/// Corner `corner` of a star, clockwise from its top point: the even ones are its points, the
/// odd ones its dents.
fn corner(corner: u8) -> Point {
    let reach = if corner.is_multiple_of(2) { 1.0 } else { DENT };
    let (sin, cos) = (f32::from(corner) * 36.0).to_radians().sin_cos();
    (reach * sin, -reach * cos)
}

/// The middle of the line on edge `edge` of a star: the line lies inside the star's outline, so
/// its middle runs half its width in from the edge. `scale` and `width` are a [`Glow`]'s.
fn middle_of_line(edge: u8, scale: f32, width: f32) -> [Point; 2] {
    let inset = 1.0 - width / 2.0 / (EDGE_FROM_MIDDLE * scale);
    [corner(edge), corner(edge + 1)].map(|(across, down)| (across * inset, down * inset))
}

/// How far `point` lies from the straight line between `from` and `to`.
fn distance(point: Point, from: Point, to: Point) -> f32 {
    let line = (to.0 - from.0, to.1 - from.1);
    let offset = (point.0 - from.0, point.1 - from.1);
    let along = (offset.0.mul_add(line.0, offset.1 * line.1)
        / line.0.mul_add(line.0, line.1 * line.1))
    .clamp(0.0, 1.0);
    line.0
        .mul_add(-along, offset.0)
        .hypot(line.1.mul_add(-along, offset.1))
}

/// Whether `point` lies inside a star's outline. The star's ten edges lie on five straight lines:
/// its middle part lies on the middle's side of all five, and each of its points on the middle's
/// side of all but one.
fn is_inside(point: Point) -> bool {
    let sides = TOWARDS_LINES
        .iter()
        .filter(|&&(across, down)| across.mul_add(point.0, down * point.1) <= EDGE_FROM_MIDDLE)
        .count();
    sides >= 4
}

/// The colour of the big star's glow at `point`.
fn hue(point: Point) -> [f32; 3] {
    let place = 0.42_f32.mul_add(point.0, 0.33_f32.mul_add(point.1, 0.52));
    if place < 0.47 {
        blend(AMBER, ROSE, smooth(0.13, 0.47, place))
    } else if place < 0.57 {
        blend(ROSE, MAGENTA, smooth(0.47, 0.57, place))
    } else {
        blend(MAGENTA, VIOLET, smooth(0.57, 0.74, place))
    }
}

fn blend(from: [f32; 3], to: [f32; 3], share: f32) -> [f32; 3] {
    std::array::from_fn(|channel| (to[channel] - from[channel]).mul_add(share, from[channel]))
}

/// What moves each value of one pixel up or down by less than a step of 255 before it is rounded
/// to one: without it the glow's slow fade would show as bands. It is the same for the same pixel
/// each time, so a picture painted twice is the same picture.
struct Noise([u32; 2]);

impl Noise {
    fn at(column: u16, row: u16) -> Self {
        let place = u32::from(column) | (u32::from(row) << 16);
        Self([scramble(place), scramble(!place)])
    }

    /// `value` as a step of 255: the nearest one, or the one next to it, the likelier the nearer.
    /// Under one step the noise shrinks with the value, so that next to nothing stays nothing.
    fn step(&self, value: f32, channel: u8) -> u8 {
        let [up, down] = self
            .0
            .map(|bits| f32::from(bits.to_le_bytes()[usize::from(channel)]) / 256.0);
        (up - down)
            .mul_add(value.min(1.0), value)
            .round()
            .clamp(0.0, 255.0) as u8
    }
}

/// Mixes the bits of `value` until each depends on all of them.
const fn scramble(value: u32) -> u32 {
    let value = (value ^ (value >> 16)).wrapping_mul(0x7FEB_352D);
    let value = (value ^ (value >> 15)).wrapping_mul(0x846C_A68B);
    value ^ (value >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A big edge's picture this wide shows one of the design's pixels as one of its own, to a
    /// thousandth: its half side is 0.87 of the 201.6 the big star reaches.
    const ONE_TO_ONE: u16 = 351;
    const MIDDLE: usize = 175;

    fn pixels(line: i32, side: u16) -> Vec<Rgba8Pixel> {
        Glow::of(line)
            .expect("a line of the mark")
            .picture(side)
            .as_slice()
            .to_vec()
    }

    fn at(pixels: &[Rgba8Pixel], side: u16, column: usize, row: usize) -> Rgba8Pixel {
        pixels[row * usize::from(side) + column]
    }

    /// Edge 1 runs level from the dent right of the top point to the right point, the star's
    /// inside below it: straight up from the picture's middle is straight away from the line.
    #[test]
    fn glow_is_strongest_beside_its_line_halves_within_18_pixels_and_ends_by_100() {
        let picture = pixels(1, ONE_TO_ONE);
        let alpha = |away: usize| i32::from(at(&picture, ONE_TO_ONE, MIDDLE, MIDDLE - away).a);
        // 0.96 of 255 on the line, and 0.450 and 0.150 of that at 18 and at 40 pixels, each give
        // or take the step the noise moves a value by at most.
        for (away, expected) in [(0, 245), (18, 110), (40, 37)] {
            assert!(
                (alpha(away) - expected).abs() <= 3,
                "{away} pixels away: {}, not {expected}",
                alpha(away)
            );
        }
        // 2.5 pixels beside the line the glow is 0.889 of its strength on it: 218 of 255.
        let beside = i32::midpoint(alpha(2), alpha(3));
        assert!(
            (alpha(18) * 2 - beside).abs() <= 12 && alpha(21) * 2 < beside,
            "half of {beside} beside the line is not near 18 pixels: {} there, {} at 21",
            alpha(18),
            alpha(21)
        );
        for away in 100..=MIDDLE {
            assert_eq!(alpha(away), 0, "{away} pixels away");
        }
        // The line itself is drawn over the glow, which is as strong under all of its width.
        let under = i32::from(at(&picture, ONE_TO_ONE, MIDDLE, MIDDLE + 4).a);
        assert!((alpha(0) - under).abs() <= 3, "{under} under the line");
    }

    #[test]
    fn glow_ends_inside_every_picture() {
        for line in 0..15 {
            let side = 96;
            let picture = pixels(line, side);
            let last = usize::from(side) - 1;
            for step in 0..=last {
                for (column, row) in [(step, 0), (step, last), (0, step), (last, step)] {
                    assert_eq!(
                        at(&picture, side, column, row),
                        Rgba8Pixel::default(),
                        "line {line} at {column},{row}"
                    );
                }
            }
            assert!(
                picture.iter().any(|pixel| pixel.a > 200),
                "line {line} glows nowhere"
            );
        }
    }

    /// A picture's colours are kept multiplied by its alpha: one above it would light the screen
    /// past white.
    #[test]
    fn no_colour_of_a_picture_passes_its_alpha() {
        for line in [0, 6, 12] {
            for pixel in pixels(line, 128) {
                assert!(
                    pixel.r <= pixel.a && pixel.g <= pixel.a && pixel.b <= pixel.a,
                    "line {line}: {pixel:?}"
                );
            }
        }
    }

    /// The colour of this pixel as it would show at full strength.
    fn colour_at(pixel: Rgba8Pixel) -> [i32; 3] {
        [pixel.r, pixel.g, pixel.b].map(|channel| i32::from(channel) * 255 / i32::from(pixel.a))
    }

    fn assert_near(colour: [i32; 3], expected: [i32; 3], what: &str) {
        assert!(
            colour
                .into_iter()
                .zip(expected)
                .all(|(channel, expected)| (channel - expected).abs() <= 6),
            "{what}: {colour:?}, not {expected:?}"
        );
    }

    /// The edges' middles lie at 0.171, 0.473, 0.593 and 0.873 of the hues' way. The first is
    /// amber with 4 parts in 100 of rose, the second rose, the third magenta with 5 parts in 100
    /// of violet, and the last violet.
    #[test]
    fn big_star_glows_amber_at_its_left_rose_below_magenta_at_its_bottom_and_violet_at_its_right() {
        for (line, expected, what) in [
            (8, [249, 157, 57], "the left point's upper edge"),
            (6, [255, 135, 161], "the lower left point's left edge"),
            (5, [219, 84, 192], "the bottom dent's left edge"),
            (3, [169, 58, 165], "the lower right point's right edge"),
        ] {
            let picture = pixels(line, ONE_TO_ONE);
            let on_the_line = at(&picture, ONE_TO_ONE, MIDDLE, MIDDLE);
            assert_near(colour_at(on_the_line), expected, what);
        }
    }

    /// In a small star's picture 192 wide, the pixel at 111 across and 84 down lies a pixel above
    /// the line of the level edge right of the star's top point, where the glow is 0.947 of its
    /// strength on the line: 232 of 255.
    #[test]
    fn each_small_star_glows_in_its_own_colour_the_same_on_both_sides() {
        let side = 192;
        for (line, expected) in [
            (10, [157, 65, 145]),
            (12, [200, 67, 168]),
            (14, [253, 138, 180]),
        ] {
            let picture = pixels(line, side);
            let beside = at(&picture, side, 111, 84);
            assert!(
                beside.a.abs_diff(232) <= 3,
                "star {line}: {} beside its line",
                beside.a
            );
            assert_near(colour_at(beside), expected, &format!("star {line}"));
            for row in 0..usize::from(side) {
                for column in 0..96 {
                    let (left, right) = (
                        at(&picture, side, column, row).a,
                        at(&picture, side, 191 - column, row).a,
                    );
                    assert!(
                        left.abs_diff(right) <= 4,
                        "star {line} at {column},{row}: {left} and {right}"
                    );
                }
            }
        }
    }

    /// A row of pixels that runs along a line lies at one distance from it: without the noise it
    /// would hold one step of 255 from end to end, a band.
    #[test]
    fn rows_along_a_line_mix_two_steps_and_form_no_band() {
        let picture = pixels(1, ONE_TO_ONE);
        for away in 30..=85 {
            let row = MIDDLE - away;
            let first = at(&picture, ONE_TO_ONE, MIDDLE - 20, row).a;
            assert!(
                (MIDDLE - 20..=MIDDLE + 20)
                    .any(|column| at(&picture, ONE_TO_ONE, column, row).a != first),
                "{away} pixels away: every pixel at {first}"
            );
        }
    }

    #[test]
    fn same_picture_is_painted_each_time() {
        assert_eq!(pixels(4, 64), pixels(4, 64));
    }

    #[test]
    fn no_picture_for_a_line_the_mark_lacks_or_for_no_pixels() {
        for (line, side) in [(-1, 64), (15, 64), (0, 0), (0, -5), (12, 0)] {
            let size = paint(line, side).size();
            assert_eq!(
                (size.width, size.height),
                (0, 0),
                "line {line}, {side} wide"
            );
        }
    }

    #[test]
    fn picture_is_as_wide_as_asked_up_to_the_largest() {
        for (asked, painted) in [
            (1, 1),
            (64, 64),
            (1024, 1024),
            (1025, 1024),
            (i32::MAX, 1024),
        ] {
            let size = paint(0, asked).size();
            assert_eq!(
                (size.width, size.height),
                (painted, painted),
                "{asked} wide"
            );
        }
    }
}
