//! The opening uses the same drawing on both renderers. Only the contour fields are
//! baked; the lens samples the window itself, without the foreground stars.

use std::cell::{Cell, OnceCell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, Timer};

use crate::markup::{AppWindow, Opening};

type Map = SharedPixelBuffer<Rgb8Pixel>;
type Page = SharedPixelBuffer<Rgba8Pixel>;
type Ink = [f32; 3];
const DARK: Ink = [31., 31., 43.];
const PEARL: Ink = [249., 248., 255.];
const BLUE: Ink = [51., 113., 255.];
// The light of the push, from the ribbons' halo and outline to the aperture's glow and core.
const HALO: Ink = [24., 74., 225.];
const OUTLINE: Ink = [186., 214., 255.];
const GLOW: Ink = [92., 160., 255.];
const CORE: Ink = [240., 247., 255.];
// In radii of the star: the corner of its central hexagon, and how far that edge's glow falls.
const APERTURE: f32 = 0.448;
const GLOW_REACH: f32 = 0.14;
// Largest surface the lens snapshots: covers 8K (8192 by 4320), about 137 MiB RGBA.
const SNAPSHOT_PIXELS: u64 = 36_000_000;
// While the zoom is this fast, its shutter and its focus soften every edge by more than a
// drawn pixel, so a larger window draws no more pixels than one of the launcher's own size.
const PUSH: Range<f32> = 164.0..180.0;
// The clock's first frame, as `entrance` in `ui/app.slint`: the frame of the mark begins at 11.
const ENTRANCE: f32 = -24.;
const PUSH_PIXELS: f32 = 1000. * 680.;
const LONGEST_SIDE: f32 = 3840.;
const GRID: u32 = 720;
const MAX_RAYS: usize = 64;
const AXIS_Y: f32 = 0.5 - 50. / 1080.;

pub(super) fn display(window: &AppWindow) {
    let opening = window.global::<Opening<'_>>();
    if opening.get_finished() {
        // Slint evaluates animation parameters lazily. A readiness change during
        // a missed draw belongs to the landing, not to the next transition.
        if !opening.get_animate_readiness() {
            opening.set_animate_readiness(true);
        }
        return;
    }
    if !opening.get_attached() {
        opening.set_attached(true);
        let weak = window.as_weak();
        opening.on_can_open(move || {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let inner = window.window();
            let size = inner.size();
            let mut width = u64::from(size.width);
            let mut height = u64::from(size.height);
            if inner.is_maximized() || inner.is_fullscreen() {
                // The desktop applies maximize after showing the window: judge the surface
                // it will fill, not the preferred size it starts at.
                let monitor = inner
                    .with_winit_window(|shown| {
                        shown.current_monitor().map(|monitor| monitor.size())
                    })
                    .flatten();
                if let Some(monitor) = monitor {
                    width = u64::from(monitor.width);
                    height = u64::from(monitor.height);
                }
            }
            width * height <= SNAPSHOT_PIXELS
        });
        // Whether the renderer enlarges an image smoothly. The one that draws on the graphics
        // card does, and it alone takes a notifier; the other repeats the nearest pixel.
        let smooths = Rc::new(OnceCell::new());
        let weak = window.as_weak();
        let known = Rc::clone(&smooths);
        opening.on_capture(move || {
            let Some(window) = weak.upgrade() else {
                return Image::default();
            };
            // The window has its final renderer only once it has been drawn.
            known.get_or_init(|| window.window().set_rendering_notifier(|_, _| {}).is_ok());
            // A minimized window has no surface. If the renderer can't supply a
            // snapshot, hand control to the actual page instead of a blank image.
            let size = window.window().size();
            if size.width == 0
                || size.height == 0
                || u64::from(size.width) * u64::from(size.height) > SNAPSHOT_PIXELS
            {
                return Image::default();
            }
            window
                .window()
                .take_snapshot()
                .map_or_else(|_| Image::default(), Image::from_rgba8)
        });
        let weak = window.as_weak();
        opening.on_release_art(move || {
            if let Some(window) = weak.upgrade() {
                // Dropping the drawing callback also drops the decoded contour maps.
                window
                    .global::<Opening<'_>>()
                    .on_draw(|_, _, _, _, _, _, _| Image::default());
            }
        });
        let maps = OnceCell::new();
        let lens = RefCell::new(Lens::default());
        let weak = window.as_weak();
        let drawn = Cell::new(false);
        opening.on_draw(move |frame, phase, width, height, left, top, page| {
            if !drawn.replace(true) {
                // The timer runs once this frame is on the screen.
                let weak = weak.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(window) = weak.upgrade() {
                        window.global::<Opening<'_>>().set_drawn(true);
                    }
                });
            }
            if phase >= 186. {
                return page;
            }
            let art = maps.get_or_init(Contours::load);
            let mut lens = lens.borrow_mut();
            if phase > 155. {
                lens.focus_on(page.to_rgba8());
            }
            let stage = Stage {
                size: [width, height],
                inset: [left, top],
            };
            let smooths = smooths.get().copied().unwrap_or(false);
            Image::from_rgb8(art.draw(frame, phase, stage, &lens, smooths))
        });
    }
    opening.set_needs_page(true);
}

fn ease(t: f32, start: f32, end: f32) -> f32 {
    let u = ((t - start) / (end - start)).clamp(0., 1.);
    u * u * (-2.0_f32).mul_add(u, 3.)
}

fn mix(a: Ink, b: Ink, t: f32) -> Ink {
    std::array::from_fn(|i| (b[i] - a[i]).mul_add(t, a[i]))
}

fn light(ink: Ink, glow: Ink, power: f32) -> Ink {
    std::array::from_fn(|i| glow[i].mul_add(power, ink[i]).min(255.))
}

fn colour(x: f32, y: f32) -> Ink {
    let gold = [255., 154., 48.];
    let rose = [255., 41., 121.];
    let violet = [122., 56., 255.];
    let left = mix(gold, rose, ease(y, -0.7, 0.45));
    mix(left, violet, ease(y.mul_add(0.28, x), -0.1, 0.95))
}

fn cubic(u: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    let v = 1. - u;
    let first = (3. * v * v * u).mul_add(b, v.powi(3) * a);
    let second = (3. * v * u * u).mul_add(c, u.powi(3) * d);
    first + second
}

struct Pose {
    x: f32,
    y: f32,
    radius: f32,
    angle: f32,
}

impl Pose {
    fn at(t: f32) -> Self {
        // The star hangs large and turning before it rushes to its seat.
        let gather = ease(t, -9., 21.);
        let u = ((t - ENTRANCE) / (21. - ENTRANCE)).clamp(0., 1.);
        let rush = ease(u.powf(1.5), 0., 1.);
        let drift = (1. - u).mul_add(u - 1., 1.);
        let v = 0.1_f32.mul_add(-drift, 0.9_f32.mul_add(-rush, 1.));
        let leave = ease(t, 83., 108.);
        let x = (t - 83.).clamp(0., 65.);
        let turn = if x <= 12. {
            x * x / 24.
        } else if x <= 53. {
            x - 6.
        } else {
            53. - (65. - x).powi(2) / 24.
        };
        let pull = ease(t, 140., 154.);
        let u = ((t - 154.) / 23.).clamp(0., 1.);
        let push = (4.16 * u.powf(1.58) * u.mul_add(-0.22, 1.22)).exp();
        let seat_x = cubic(gather, 0., 0., 8.2547, 80.51);
        let seat_y = cubic(gather, 0., 2., 30.9818, 65.96);
        let centre_y = cubic(leave, seat_y, 69.96, -51., -57.);
        let radius = 78.57 * (500.0_f32 / 78.57).powf(v);
        let angle = (60. * v).mul_add(-v, -30.) + 510. * turn / 53.;
        Self {
            x: cubic(leave, seat_x, 95.51, 20., 0.),
            y: ease(t, 154., 172.).mul_add(36., pull.mul_add(21., centre_y)),
            radius: ease(t, 83., 113.).mul_add(27.43, radius) * pull.mul_add(-0.31, 1.) * push,
            angle: ease(t, 154., 175.).mul_add(9., angle),
        }
    }

    /// Maps an offset from the star's centre onto its upright contours, in radii.
    fn upright(&self) -> impl Fn(f32, f32) -> (f32, f32) + use<> {
        let (sin, cos) = (self.angle + 30.).to_radians().sin_cos();
        let radius = self.radius;
        move |x, y| {
            (
                sin.mul_add(y, cos * x) / radius,
                sin.mul_add(-x, cos * y) / radius,
            )
        }
    }
}

/// Signed distance from the aperture's edge in the upright star, negative inside.
fn hexagon(u: f32, v: f32) -> f32 {
    let (u, v) = (u.abs(), v.abs());
    APERTURE.mul_add(-0.866_025_4, u.max(u.mul_add(0.5, 0.866_025_4 * v)))
}

/// The part of the window that one drawing covers, in the window's pixels: all of `size` but
/// `inset` pixels of bare ground at the left and right, and at the top and bottom.
#[derive(Clone, Copy)]
struct Stage {
    size: [f32; 2],
    inset: [f32; 2],
}

impl Stage {
    /// How many of the window's pixels one pixel of the picture stands for, along each side:
    /// more than one only on a display too large to fill.
    fn shown_step(self) -> f32 {
        let [width, height] = [0, 1].map(|i| 2.0_f32.mul_add(-self.inset[i], self.size[i]));
        (width.max(height) / LONGEST_SIDE).max(1.)
    }

    /// The same for one drawn pixel.
    fn drawn_step(self, t: f32) -> f32 {
        let [width, height] = self.size;
        let push = if PUSH.contains(&t) {
            (width * height / PUSH_PIXELS).sqrt()
        } else {
            1.
        };
        push.max(self.shown_step())
    }

    fn axes(self, step: f32) -> [Axis; 2] {
        [0, 1].map(|i| Axis::new(self.size[i], self.inset[i], step))
    }
}

/// One side of a [`Stage`], covered by `length` pixels that each span `step` of the window's.
#[derive(Clone, Copy)]
struct Axis {
    size: f32,
    inset: f32,
    step: f32,
    length: u32,
}

impl Axis {
    fn new(size: f32, inset: f32, step: f32) -> Self {
        let size = size.round().max(1.);
        let inset = inset.round();
        let covered = 2.0_f32.mul_add(-inset, size).max(1.);
        let length = (covered / step).round().max(1.);
        Self {
            size,
            inset,
            step: covered / length,
            length: length as u32,
        }
    }

    /// Where the centre of a pixel lies in the window, whose first pixel is centred on 0.
    fn place(self, index: usize) -> f32 {
        self.inset + (index as f32 + 0.5).mul_add(self.step, -0.5)
    }

    /// The pixel centred on a place in the window, between two pixels as a fraction.
    fn index(self, place: f32) -> f32 {
        (place - self.inset) / self.step - (0.5 - 0.5 / self.step)
    }
}

struct Contours {
    frame: Map,
    letter: Map,
    weave: Map,
}

impl Contours {
    fn load() -> Self {
        let map = |bytes: &[u8]| {
            Image::load_from_data(bytes, Some("png"))
                .expect("embedded contour PNG")
                .to_rgb8()
                .expect("opaque RGB contour")
        };
        Self {
            frame: map(include_bytes!("../../ui/frame.png")),
            letter: map(include_bytes!("../../ui/letter.png")),
            weave: map(include_bytes!("../../ui/weave.png")),
        }
    }

    /// The picture of one frame. `smooths` says that whoever shows it enlarges it smoothly, so
    /// that it may come out smaller than its stage.
    fn draw(&self, frame: f32, t: f32, stage: Stage, lens: &Lens, smooths: bool) -> Map {
        let pose = Pose::at(t);
        // Outside the push the contours and paths keep the window's own resolution up to 4K;
        // the defocused page lens samples on a bounded grid inside `reveal`.
        let step = stage.drawn_step(t);
        let [across, down] = stage.axes(step);
        let mut pixels = Map::new(across.length, down.length);
        let mut canvas = Canvas::new(across, down, pixels.make_mut_slice());
        if t > 155. && !lens.levels.is_empty() {
            canvas.reveal(lens, t, &pose);
        } else {
            canvas.pixels.fill(Rgb8Pixel::new(31, 31, 43));
            if (11.0..83.).contains(&t) {
                self.mark(&mut canvas, t);
            }
        }
        if t < 176. {
            self.ribbons(&mut canvas, frame, t, &pose);
        }
        let shown = stage.shown_step();
        if smooths || step <= shown {
            return pixels;
        }
        let [across, down] = stage.axes(shown);
        enlarge(&pixels, across.length, down.length)
    }

    fn mark(&self, canvas: &mut Canvas<'_>, t: f32) {
        let u = ((t - 11.) / 26.).clamp(0., 1.);
        let trace = u
            .mul_add(0.68, 0.32 * ease(u, 0., 1.))
            .mul_add(0.902, 0.098);
        let frame = ease(t, 11., 18.) * (1. - ease(t, 71., 83.));
        let heat = ease(t, 11., 24.) * (1. - ease(t, 48., 77.)).powf(1.12);
        let letter = 1. - ease(t, 70., 82.);
        let burn = 0.89 * (1. - ease(t, 40., 73.));
        let wipe = ((t - 18.) / 21.).clamp(0., 1.).mul_add(1.71, -0.35);
        canvas.paint(0., 0., 318., |x, y, mut ink| {
            let [core, bloom, arc] = sample(&self.frame, 2. * x, 2. * y);
            if core + bloom > 0. {
                let tint = colour(x / 195., y / 176.);
                let tip = trace - arc;
                let glow = ease(tip, -0.07, 0.01) * heat * frame;
                ink = light(ink, tint, bloom * glow);
                let white = mix(PEARL, light(PEARL, tint, 0.15), heat);
                ink = mix(ink, white, core * frame * ease(tip, -0.005, 0.));
            }
            if x.abs() < 158. && y.abs() < 158. && t > 18. {
                let [core, halo, edge] = sample(&self.letter, x * 2., y * 2.);
                let gate = (x.mul_add(0.15, y) + 129.) / 225.;
                let front = (wipe - gate).mul_add(2.8, 0.35);
                let alpha = ease(front, 0., 1.) * letter;
                let tint = colour(x / 113., y / 110.);
                ink = light(ink, tint, edge.mul_add(0.26, halo) * burn * alpha);
                let ivory = mix(tint, [255., 254., 253.], ease(front, 0.33, 1.05));
                ink = mix(ink, ivory, core * alpha);
            }
            ink
        });
    }

    fn ribbons(&self, canvas: &mut Canvas<'_>, frame: f32, t: f32, pose: &Pose) {
        let blue = ease(frame, 83., 95.);
        let gather = 1. - ease(t, 1., 19.);
        let push = ease(t, 147., 161.);
        let heat = (0.9 * ease(t, 27., 42.)).mul_add(1. - ease(t, 51., 79.), 1.11 * gather);
        let fade = 1. - ease(t, 165., 176.);
        let cool = mix([174., 156., 226.], PEARL, ease(t, 19., 42.));
        let halo = mix([52., 72., 220.], HALO, push);
        let trace = mix([255., 250., 240.], OUTLINE, blue);
        let angle = pose.angle.to_radians();
        let upright = pose.upright();
        // What the star grows while a shutter is open softens its edges, in texels.
        let growth = 1. - Pose::at(t - 0.42).radius / pose.radius;
        let smear = 90. * growth.max(0.);
        let pitch = canvas.pitch();
        let texel = pitch * 512. / pose.radius;
        let aa = texel.max(1.).max(smear);
        let thin = (1.4 * texel).max(9.);
        let outline = thin + smear;
        let lit = (0.55 * gather).max(push) * fade * (thin / outline).sqrt();
        // The baked light still holds 11 of 255 where its map ends.
        let floor = 0.045 * gather.max(push);
        let shutter = 0.24 * ease(t, 83., 95.) * (1. - ease(t, 140., 154.));
        let rim = ease(t, 158., 166.) * (1. - ease(t, 171., 176.));
        let core = (2. * pitch / pose.radius).max(0.025);
        let core_ink = mix(GLOW, CORE, rim);
        canvas.paint(pose.x, pose.y, pose.radius * 1.12, |x, y, ink| {
            let (u, v) = upright(x, y);
            let [distance, glow, soft] = sample(&self.weave, u * 512., v * 512.);
            let distance = distance.mul_add(255., -128.) * 0.5;
            let edge = hexagon(u, v).abs();
            let on_rim = rim > 0. && edge < GLOW_REACH;
            if glow <= 0. && distance < -aa && !on_rim {
                return ink;
            }
            let glow = (glow - floor).max(0.);
            let face = (distance / aa + 0.5).clamp(0., 1.);
            let coverage = (soft - face).mul_add(shutter, face);
            let (mut ink, mut ribbon) = if heat > 0. {
                let tint = colour(x / pose.radius, y / pose.radius);
                let edge = 1. - ease(distance, 0., 5.);
                let hot = mix(light(tint, PEARL, 0.29), [255., 238., 212.], edge);
                let [r, g, b] = tint;
                let peach = [
                    r.mul_add(0.19, 199.),
                    g.mul_add(0.576, 96.),
                    b.mul_add(0.456, 127.),
                ];
                (
                    light(ink, tint, heat * glow * fade),
                    mix(cool, mix(hot, peach, gather), heat.min(1.)),
                )
            } else {
                let power = push.mul_add(0.69, 0.31);
                (light(ink, halo, blue * glow * fade * power), cool)
            };
            if blue > 0. && coverage > 0. {
                let slope = u.mul_add(-0.39, v.mul_add(-0.42, 0.54));
                let wave = (u.mul_add(3., 2. * angle) - v).sin();
                let highlight = ease(wave.mul_add(0.21, slope), 0., 1.);
                let cobalt = light(BLUE, [47., 39., 0.], ease(highlight, 0.68, 1.));
                ribbon = mix(ribbon, cobalt, blue);
            }
            ink = mix(ink, ribbon, coverage * fade);
            // The outline runs four texels inside the edge, which leaves the crossings open.
            let aside = (distance - 4.).abs();
            if lit > 0. && aside < outline {
                ink = mix(ink, trace, lit * (1. - ease(aside, 0., outline)));
            }
            if on_rim {
                let fall = 1. - ease(edge, 0., GLOW_REACH);
                let glowing = mix(ink, GLOW, rim * fall * fall);
                // Raise only the darker channels: white beneath the glow stays white.
                ink = std::array::from_fn(|i| ink[i].max(glowing[i]));
                ink = mix(ink, core_ink, rim * (1. - ease(edge, 0., core)));
            }
            ink
        });
    }
}

#[derive(Default)]
struct Lens {
    levels: Vec<Page>,
}

impl Lens {
    fn focus_on(&mut self, page: Option<Page>) {
        let Some(page) = page.filter(|p| !p.as_slice().is_empty()) else {
            self.levels.clear();
            return;
        };
        // The shared snapshot, not its dimensions, identifies the page. A new
        // warning or a move to a different display can keep the same size.
        if self.levels.first().is_some_and(|previous| {
            previous.size() == page.size() && std::ptr::eq(previous.as_slice(), page.as_slice())
        }) {
            return;
        }
        self.levels.clear();
        self.levels.push(page);
        while let Some(last) = self.levels.last()
            && (last.width() > 1 || last.height() > 1)
        {
            self.levels.push(halve(last));
        }
    }
}

// Four overlapping taps on each axis keep a thin stroke between sample centres.
// Reuse the two shared columns of adjacent boxes, replicating the outermost pixel.
fn halve(source: &Page) -> Page {
    let mut next = Page::new(source.width().div_ceil(2), source.height().div_ceil(2));
    let width = next.width() as usize;
    let stride = source.width() as usize;
    let last_row = source.height() as usize - 1;
    let pixels = source.as_slice();
    share_rows(next.make_mut_slice(), width, |y, row| {
        let y = 2 * y;
        let rows = [y.saturating_sub(1), y, y + 1, y + 2]
            .map(|i| &pixels[i.min(last_row) * stride..][..stride]);
        let column = |x: usize| {
            let x = x.min(stride - 1);
            rows.iter().map(|line| line[x].packed()).sum::<u64>()
        };
        let mut pair = column(0) * 2;
        for (x, pixel) in row.iter_mut().enumerate() {
            let right = column(2 * x + 1) + column(2 * x + 2);
            *pixel = unpacked((pair + right + CHANNELS * 8) >> 4);
            pair = right;
        }
    });
    next
}

/// Fills in between the pixels of `small`, as a graphics card does for an image it enlarges.
fn enlarge(small: &Map, width: u32, height: u32) -> Map {
    let taps = |length: u32, samples: u32| -> Vec<Tap> {
        let step = samples as f32 / length as f32;
        (0..length)
            .map(|i| Tap::at((i as f32 + 0.5).mul_add(step, -0.5), samples as usize))
            .collect()
    };
    let columns = taps(width, small.width());
    let rows = taps(height, small.height());
    let mut large = Map::new(width, height);
    share_rows(large.make_mut_slice(), width as usize, |y, line| {
        let source = Rows::new(small, rows[y]);
        for (pixel, &x) in line.iter_mut().zip(&columns) {
            let Rgba8Pixel { r, g, b, .. } = unpacked(source.sample(x));
            *pixel = Rgb8Pixel::new(r, g, b);
        }
    });
    large
}

// Three independent lanes. Two six-bit interpolation weights applied to an
// eight-bit channel, including rounding, fit in twenty bits.
const CHANNELS: u64 = 1 | (1 << 21) | (1 << 42);
const MASK: u64 = CHANNELS * 255;

trait Packed: Copy + Sync {
    fn packed(self) -> u64;
}

impl Packed for Rgb8Pixel {
    fn packed(self) -> u64 {
        u64::from(self.r) | (u64::from(self.g) << 21) | (u64::from(self.b) << 42)
    }
}

impl Packed for Rgba8Pixel {
    fn packed(self) -> u64 {
        Rgb8Pixel::new(self.r, self.g, self.b).packed()
    }
}

fn unpacked(value: u64) -> Rgba8Pixel {
    let [r, g, b] = [0_u32, 21, 42].map(|shift| (value >> shift).to_le_bytes()[0]);
    Rgba8Pixel::new(r, g, b, 255)
}

#[derive(Clone, Copy)]
struct Tap {
    low: usize,
    high: usize,
    weight: u64,
}

impl Tap {
    fn at(position: f32, length: usize) -> Self {
        // The last index of a very wide surface can round up as a float.
        let position = position.max(0.);
        let low = (position as usize).min(length - 1);
        Self {
            low,
            high: (low + 1).min(length - 1),
            weight: (position.fract() * 64.).round() as u64,
        }
    }

    fn blend(self, a: u64, b: u64) -> u64 {
        (64 - self.weight) * a + self.weight * b
    }
}

struct Rows<'a, P> {
    top: &'a [P],
    bottom: &'a [P],
    y: Tap,
}

impl<'a, P: Packed> Rows<'a, P> {
    fn new(page: &'a SharedPixelBuffer<P>, y: Tap) -> Self {
        let stride = page.width() as usize;
        let row = |i: usize| &page.as_slice()[i * stride..][..stride];
        Self {
            top: row(y.low),
            bottom: row(y.high),
            y,
        }
    }

    fn sample(&self, x: Tap) -> u64 {
        let line = |row: &[P]| x.blend(row[x.low].packed(), row[x.high].packed());
        ((self.y.blend(line(self.top), line(self.bottom)) + CHANNELS * 2048) >> 12) & MASK
    }
}

/// How the page is swept toward the optical axis in one frame.
struct Sweep {
    shutter: f32,
    zoom: f32,
    // The longest path a page pixel takes to a visible one.
    extent: f32,
}

struct Projection {
    pixels: Page,
    columns: Vec<Tap>,
    rows: Vec<Tap>,
}

impl Projection {
    fn new(page: &Page, full: (f32, f32), pitch: f32, sweep: &Sweep, canvas: &Canvas<'_>) -> Self {
        let (w, h) = (full.0 / pitch, full.1 / pitch);
        let cx = w / 2.;
        let cy = h * AXIS_Y;
        let &Sweep { shutter, zoom, .. } = sweep;
        let extent = sweep.extent / pitch;
        // Integrate only on the bounded grid. Finer detail follows the same
        // shutter centre (the integral of .8u + .2u^2), never the resting page.
        let (pixels, scale) = if page.width().max(page.height()) > GRID || extent <= 1. {
            (page.clone(), shutter.mul_add(-(7. / 15.), 1.) / zoom)
        } else {
            let count = (extent.ceil() as usize).clamp(2, MAX_RAYS);
            let scales = (0..count).map(|i| {
                let u = (i as f32 + 0.5) / count as f32;
                (shutter * u).mul_add(-u.mul_add(0.2, 0.8), 1.) / zoom
            });
            (Self::integrate(page, cx, cy, scales), 1.)
        };
        let taps = |axis: Axis, span: f32, centre: f32, samples: u32| {
            let step = span / axis.size;
            (0..axis.length as usize)
                .map(|i| {
                    let d = (axis.place(i) + 0.5).mul_add(step, -centre);
                    Tap::at(d.mul_add(scale, centre - 0.5), samples as usize)
                })
                .collect()
        };
        Self {
            columns: taps(canvas.across, w, cx, page.width()),
            rows: taps(canvas.down, h, cy, page.height()),
            pixels,
        }
    }

    fn integrate(page: &Page, cx: f32, cy: f32, scales: impl Iterator<Item = f32>) -> Page {
        let mut result = Page::new(page.width(), page.height());
        let w = page.width() as usize;
        let h = page.height() as usize;
        let rays: Vec<_> = scales
            .map(|scale| {
                let columns: Vec<_> = (0..w)
                    .map(|x| Tap::at((x as f32 + 0.5 - cx).mul_add(scale, cx - 0.5), w))
                    .collect();
                (scale, columns)
            })
            .collect();
        let count = rays.len() as u64;
        share_rows(result.make_mut_slice(), w, |y, row| {
            let mut sums = [0_u64; GRID as usize];
            for (scale, columns) in &rays {
                let v = (y as f32 + 0.5 - cy).mul_add(*scale, cy - 0.5);
                let rows = Rows::new(page, Tap::at(v, h));
                for (sum, &x) in sums.iter_mut().zip(columns) {
                    *sum += rows.sample(x);
                }
            }
            for (pixel, &sum) in row.iter_mut().zip(&sums) {
                let [r, g, b] = [0, 21, 42].map(|shift| {
                    let total = (sum >> shift) & 0xffff;
                    u8::try_from((total + count / 2) / count).expect("mean of byte channels")
                });
                *pixel = Rgba8Pixel::new(r, g, b, 255);
            }
        });
        result
    }
}

/// Draws each row of `pixels` once, on the calling thread and as many workers as the system
/// grants; the rows of a thread it refuses stay here.
fn share_rows<P: Send>(pixels: &mut [P], width: usize, draw: impl Fn(usize, &mut [P]) + Sync) {
    let workers = thread::available_parallelism().map_or(1, usize::from);
    let share = (pixels.len() / width).div_ceil(workers).max(32);
    let draw = &draw;
    let bands: Vec<_> = pixels.chunks_mut(share * width).enumerate().collect();
    let count = bands.len();
    let queue = Mutex::new(bands);
    let work = || loop {
        let next = queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop();
        let Some((band, lines)) = next else {
            break;
        };
        for (row, line) in lines.chunks_exact_mut(width).enumerate() {
            draw(band * share + row, line);
        }
    };
    thread::scope(|scope| {
        for _ in 1..workers.min(count) {
            if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                break;
            }
        }
        work();
    });
}

struct Canvas<'a> {
    across: Axis,
    down: Axis,
    // The height of one of the window's pixels in the score's 1080 lines.
    unit: f32,
    pixels: &'a mut [Rgb8Pixel],
}

/// The pixels a square around a pose can touch, with its centre as a place in the window.
struct Area {
    x: f32,
    y: f32,
    rows: Range<usize>,
    columns: Range<usize>,
}

impl<'a> Canvas<'a> {
    fn new(across: Axis, down: Axis, pixels: &'a mut [Rgb8Pixel]) -> Self {
        Self {
            across,
            down,
            unit: 1080. / down.size,
            pixels,
        }
    }

    /// The height of a drawn pixel in the score's 1080 lines.
    fn pitch(&self) -> f32 {
        self.unit * self.down.step
    }

    fn area(&self, cx: f32, cy: f32, radius: f32) -> Area {
        let &Self { across, down, .. } = self;
        let x = (across.size - 1.).mul_add(0.5, cx / self.unit);
        let y = (down.size - 1.).mul_add(0.5, cy / self.unit);
        let reach = radius / self.unit;
        let within = |pixel: f32, axis: Axis| (pixel as usize).min(axis.length as usize);
        Area {
            x,
            y,
            rows: within(down.index(y - reach).ceil(), down)
                ..within(down.index(y + reach) + 1., down),
            columns: within(across.index(x - reach), across)
                ..within(across.index(x + reach).ceil(), across),
        }
    }

    fn draw_rows(&mut self, rows: Range<usize>, draw: impl Fn(usize, &mut [Rgb8Pixel]) + Sync) {
        let width = self.across.length as usize;
        let pixels = &mut self.pixels[rows.start * width..rows.end * width];
        share_rows(pixels, width, |row, line| draw(rows.start + row, line));
    }

    fn paint(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        shade: impl Fn(f32, f32, Ink) -> Ink + Sync,
    ) {
        let (across, down, unit) = (self.across, self.down, self.unit);
        let Area {
            x: origin_x,
            y: origin_y,
            rows,
            columns,
        } = self.area(cx, cy, radius);
        self.draw_rows(rows, |row, line| {
            let y = (down.place(row) - origin_y) * unit;
            for (column, pixel) in line[columns.clone()].iter_mut().enumerate() {
                let x = (across.place(columns.start + column) - origin_x) * unit;
                *pixel = opaque(shade(x, y, rgb(*pixel)));
            }
        });
    }

    fn reveal(&mut self, lens: &Lens, t: f32, pose: &Pose) {
        let blur = (1. - ease(t, 165., 186.)).powf(1.6);
        let close = (1. - ease(t, 158., 185.)).powf(1.25).mul_add(0.27, 1.);
        let exposure = blur.powf(1.4).mul_add(0.82, 1.);
        let page = &lens.levels[0];
        let w = page.width() as f32;
        let h = page.height() as f32;
        let corner = (w / 2.).hypot(h * (1. - AXIS_Y));
        let whole = t >= 176.;
        let aperture = APERTURE * pose.radius;
        let (zoom, reach) = if whole {
            (close, corner)
        } else {
            // The page's own middle can be one flat button or bare ground. It opens so far
            // away that the aperture frames most of its width, then nears until the lens
            // takes over.
            let axis = 1080. * (AXIS_Y - 0.5);
            let lowest = aperture + (pose.y - axis).abs();
            let far = lowest * h / (540. * w);
            let near = ease(t, 162., 171.);
            (
                far.powf(1. - near) * close.powf(near),
                corner.min(lowest * h / 1080.),
            )
        };
        // A distant page streaks as much less as it is smaller.
        let shutter = 0.52 * blur * zoom / close;
        let extent = shutter * reach / zoom;
        // Each halving adds the variance of four adjacent pixels (5/4) at
        // the preceding pitch. The sum to pitch p is 5*(p*p - 1)/12.
        let sigma = 9.6 * h / 1080.;
        let defocus = 0.5 * (2.4 * sigma * sigma).mul_add(blur, 1.).log2();
        // Above the integration budget, keep the footprint of the radial
        // sweep (variance length^2/12) until it fits the finer levels.
        let grid = (w.max(h) / GRID as f32).log2().ceil();
        let sweep = 0.5 * (extent / 5.).mul_add(extent, 1.).log2();
        // Keep even the finer footprint wide enough for adjacent samples
        // to overlap at the far corner of an ultrawide window, and for
        // adjacent pixels to overlap on a distant page.
        let pitch = self.down.step * h / self.down.size;
        let spacing = (2. * extent / MAX_RAYS as f32).max(pitch / zoom).max(1.);
        let last = lens.levels.len() - 1;
        let detail = defocus
            .max(sweep.min(grid))
            .max(spacing.log2())
            .min(last as f32);
        let level = detail.floor() as usize;
        let sweep = Sweep {
            shutter,
            zoom,
            extent,
        };
        let [fine, coarse] = [level, (level + 1).min(last)].map(|index| {
            let pitch = (1_u32 << index) as f32;
            Projection::new(&lens.levels[index], (w, h), pitch, &sweep, self)
        });
        let weight = (detail.fract() * 4096.).round() as u64;
        let exposed: [_; 256] = std::array::from_fn(|c| (c as f32 * exposure).round() as u8);
        let projected = |a: &Rows<'_, _>, b: &Rows<'_, _>, column: usize| {
            let p = a.sample(fine.columns[column]);
            let q = b.sample(coarse.columns[column]);
            let sum = p * (4096 - weight) + q * weight;
            let colour = unpacked((sum + CHANNELS * 2048) >> 12);
            let [r, g, b] = [colour.r, colour.g, colour.b].map(|c| exposed[usize::from(c)]);
            Rgb8Pixel::new(r, g, b)
        };
        let sources = |row: usize| {
            (
                Rows::new(&fine.pixels, fine.rows[row]),
                Rows::new(&coarse.pixels, coarse.rows[row]),
            )
        };
        if whole {
            self.draw_rows(0..self.down.length as usize, |row, line| {
                let (a, b) = sources(row);
                for (column, pixel) in line.iter_mut().enumerate() {
                    *pixel = projected(&a, &b, column);
                }
            });
            return;
        }
        self.pixels.fill(opaque(DARK));
        let (across, down, unit) = (self.across, self.down, self.unit);
        let opacity = ease(t, 155., 166.);
        let feather = (1.5 * self.pitch() / pose.radius).max(0.012);
        let upright = pose.upright();
        let area = self.area(pose.x, pose.y, aperture);
        self.draw_rows(area.rows, |row, line| {
            let (a, b) = sources(row);
            let y = (down.place(row) - area.y) * unit;
            for (column, pixel) in line[area.columns.clone()].iter_mut().enumerate() {
                let column = area.columns.start + column;
                let (u, v) = upright((across.place(column) - area.x) * unit, y);
                let edge = hexagon(u, v);
                if edge < 0. {
                    let mask = opacity * (1. - ease(edge, -feather, 0.));
                    *pixel = opaque(mix(DARK, rgb(projected(&a, &b, column)), mask));
                }
            }
        });
    }
}

fn rgb(pixel: Rgb8Pixel) -> Ink {
    [pixel.r, pixel.g, pixel.b].map(f32::from)
}

fn opaque(ink: Ink) -> Rgb8Pixel {
    let [r, g, b] = ink.map(|channel| channel.round() as u8);
    Rgb8Pixel::new(r, g, b)
}

fn sample(map: &Map, x: f32, y: f32) -> Ink {
    let side = map.width() as usize;
    let mid = side as f32 / 2.;
    let a = x + mid;
    let b = y + mid;
    let range = 0.0..(side - 1) as f32;
    if !range.contains(&a) || !range.contains(&b) {
        return [0.; 3];
    }
    let index = b as usize * side + a as usize;
    let pixels = map.as_slice();
    let line = |offset: usize| mix(rgb(pixels[offset]), rgb(pixels[offset + 1]), a.fract());
    mix(line(index), line(index + side), b.fract()).map(|v| v / 255.)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A canvas over every pixel of `output`.
    fn whole(output: &mut Map) -> Canvas<'_> {
        let [across, down] =
            [output.width(), output.height()].map(|length| Axis::new(length as f32, 0., 1.));
        Canvas::new(across, down, output.make_mut_slice())
    }

    /// A lens on a page of white and dark lines, three pixels thick.
    fn ruled(width: u32, height: u32) -> Lens {
        let mut page = Page::new(width, height);
        for (i, pixel) in (0_u32..).zip(page.make_mut_slice()) {
            *pixel = if i % width % 120 < 3 {
                Rgba8Pixel::new(20, 10, 30, 255)
            } else if i / width % 90 < 3 {
                Rgba8Pixel::new(255, 255, 255, 255)
            } else {
                Rgba8Pixel::new(96, 54, 104, 255)
            };
        }
        let mut lens = Lens::default();
        lens.focus_on(Some(page));
        lens
    }

    #[test]
    fn a_large_window_draws_the_push_with_the_pixels_of_a_small_one() {
        let drawn = |size, inset, t| {
            let stage = Stage { size, inset };
            stage.axes(stage.drawn_step(t)).map(|axis| axis.length)
        };
        for (size, push) in [
            ([760., 560.], [760, 560]),
            ([1000., 680.], [1000, 680]),
            ([1250., 850.], [1000, 680]),
            ([1920., 1080.], [1099, 618]),
            ([2560., 1440.], [1099, 618]),
            ([3840., 2160.], [1099, 618]),
        ] {
            let all = size.map(|side| side as u32);
            for (t, expected) in [
                (163.99, all),
                (164., push),
                (179.99, push),
                (180., all),
                (185., all),
            ] {
                assert_eq!(drawn(size, [0.; 2], t), expected, "{size:?} at {t}");
            }
        }
        assert_eq!(drawn([2160.; 2], [405.; 2], 148.), [1350; 2]);
        // An 8K window is never drawn whole.
        assert_eq!(drawn([7680., 4320.], [0.; 2], 180.), [3840, 2160]);
        assert_eq!(drawn([7680., 4320.], [0.; 2], 170.), [1099, 618]);
        // A width a hair under its pixels, as a fractional display scale gives it.
        assert_eq!(drawn([1249.9999, 850.], [0.; 2], 150.), [1250, 850]);
    }

    #[test]
    fn an_enlarged_picture_runs_evenly_between_its_pixels() {
        let mut small = Map::new(2, 2);
        for (pixel, level) in small.make_mut_slice().iter_mut().zip([0, 64, 128, 192]) {
            *pixel = Rgb8Pixel::new(level, 0, 255);
        }
        let large = enlarge(&small, 4, 4);
        let rows = [
            [0, 16, 48, 64],
            [32, 48, 80, 96],
            [96, 112, 144, 160],
            [128, 144, 176, 192],
        ];
        let expected: Vec<_> = rows
            .as_flattened()
            .iter()
            .map(|&level| Rgb8Pixel::new(level, 0, 255))
            .collect();
        assert_eq!(large.as_slice(), expected);
    }

    #[test]
    fn the_stage_around_the_weave_leaves_out_only_bare_ground() {
        let art = Contours::load();
        let ground = Rgb8Pixel::new(31, 31, 43);
        for (width, height, top) in [(760, 560, 105), (1000, 680, 127), (1250, 851, 159)] {
            let lens = ruled(width, height);
            for t in [83., 96., 115., 148., 153.9, 154., 156., 160., 163.99] {
                let stage_width = if t < 154. { height } else { width };
                let left = (stage_width - height) / 2 + top;
                let size = [stage_width, height].map(|side| side as f32);
                let draw = |inset| art.draw(120., t, Stage { size, inset }, &lens, false);
                let all = draw([0.; 2]);
                let middle = draw([left, top].map(|side| side as f32));
                assert_eq!(
                    [middle.width(), middle.height()],
                    [stage_width - 2 * left, height - 2 * top]
                );
                let mut kept = middle.as_slice().iter();
                for (i, pixel) in (0_u32..).zip(all.as_slice()) {
                    let (x, y) = (i % stage_width, i / stage_width);
                    let inside =
                        (left..stage_width - left).contains(&x) && (top..height - top).contains(&y);
                    let shown = if inside {
                        kept.next().unwrap()
                    } else {
                        &ground
                    };
                    assert_eq!(shown, pixel, "{width}x{height} at {t}: {x},{y}");
                }
            }
        }
    }

    #[test]
    fn the_push_looks_the_same_drawn_small_and_enlarged() {
        let art = Contours::load();
        let (width, height) = (1920, 1080);
        let lens = ruled(width, height);
        let stage = Stage {
            size: [1920., 1080.],
            inset: [0.; 2],
        };
        // Repeating the nearest pixel instead is off by 43, 14 and 11.
        for (t, most) in [(164., 20), (170., 8), (179.9, 8)] {
            let mut full = Map::new(width, height);
            let mut canvas = whole(&mut full);
            let pose = Pose::at(t);
            canvas.reveal(&lens, t, &pose);
            if t < 176. {
                art.ribbons(&mut canvas, 150., t, &pose);
            }
            let shown = art.draw(150., t, stage, &lens, false);
            assert_eq!([shown.width(), shown.height()], [width, height]);
            let furthest = (shown.as_slice().iter().zip(full.as_slice()))
                .map(|(a, b)| {
                    let channels = [(a.r, b.r), (a.g, b.g), (a.b, b.b)];
                    channels.map(|(a, b)| a.abs_diff(b)).into_iter().max()
                })
                .max()
                .flatten();
            assert!(furthest <= Some(most), "{t}: {furthest:?}");
            // A renderer that enlarges smoothly gets the small picture itself.
            let small = art.draw(150., t, stage, &lens, true);
            assert_eq!([small.width(), small.height()], [1099, 618]);
            assert_eq!(enlarge(&small, width, height).as_slice(), shown.as_slice());
        }
    }

    #[test]
    fn contraction_reverses_at_the_last_tip_before_the_push() {
        for (phase, radius) in [(153., 73.619), (154., 73.14), (155., 75.785)] {
            assert!((Pose::at(phase).radius - radius).abs() < 0.001);
        }
    }

    #[test]
    fn the_lens_preserves_each_channel_and_replaces_equal_sized_pages() {
        let mut lens = Lens::default();
        for (width, height) in [(1, 1), (1, 9), (9, 1), (719, 17), (720, 17), (721, 17)] {
            let mut page = Page::new(width, height);
            let mut output = Map::new(width, height);
            let mut canvas = whole(&mut output);
            for (r, g, b) in [(255, 0, 128), (0, 255, 1), (17, 53, 255)] {
                page.make_mut_slice().fill(Rgba8Pixel::new(r, g, b, 255));
                for phase in [185., 186.] {
                    lens.focus_on(Some(page.clone()));
                    canvas.reveal(&lens, phase, &Pose::at(phase));
                    assert_eq!(
                        canvas.pixels,
                        vec![Rgb8Pixel::new(r, g, b); width as usize * height as usize]
                    );
                }
            }
            for absent in [None, Some(Page::new(0, height)), Some(Page::new(width, 0))] {
                lens.focus_on(Some(page.clone()));
                lens.focus_on(absent);
                assert_eq!(lens.levels.len(), 0);
            }
        }
    }

    #[test]
    fn an_odd_edge_contributes_to_the_filtered_page_on_both_axes() {
        let mut page = Page::new(3, 3);
        page.make_mut_slice()[0] = Rgba8Pixel::new(255, 0, 0, 255);
        page.make_mut_slice()[2] = Rgba8Pixel::new(0, 255, 0, 255);
        page.make_mut_slice()[8] = Rgba8Pixel::new(0, 0, 255, 255);
        let reduced = halve(&page);
        assert_eq!(
            reduced.as_slice(),
            [
                Rgba8Pixel::new(64, 32, 16, 255),
                Rgba8Pixel::new(0, 96, 48, 255),
                Rgba8Pixel::new(0, 0, 48, 255),
                Rgba8Pixel::new(0, 0, 143, 255),
            ]
        );
    }

    #[test]
    fn the_aperture_moves_over_a_fixed_optical_axis() {
        let mut page = Page::new(720, 540);
        let (rows, _) = page.make_mut_slice().as_chunks_mut::<720>();
        for (y, row) in rows.iter_mut().enumerate() {
            let green = y.to_le_bytes()[0].wrapping_sub(200);
            row.fill(Rgba8Pixel::new(0, green, 0, 255));
        }
        let mut output = Map::new(720, 540);
        let mut canvas = whole(&mut output);
        let mut lens = Lens::default();
        lens.focus_on(Some(page));
        canvas.reveal(&lens, 165., &Pose::at(165.));
        // A linear ramp at the focus is invariant under a centred blur and zoom.
        // Its green value is 44.5 before exposure and the aperture fade.
        // The axis runs between rows 244 and 245: their mean holds at any zoom.
        let [above, below] = [244, 245].map(|row| u16::from(canvas.pixels[row * 720 + 360].g));
        let focus = u16::midpoint(above, below);
        assert!(focus.abs_diff(80) <= 3, "off axis: {above} and {below}");
    }

    #[test]
    fn the_opening_aperture_frames_a_lit_band_and_the_dark_page_around_it() {
        // A bright band across the page's middle, as deep as a button.
        let mut page = Page::new(720, 540);
        let (rows, _) = page.make_mut_slice().as_chunks_mut::<720>();
        for (y, row) in rows.iter_mut().enumerate() {
            let level = if (222..276).contains(&y) { 250 } else { 40 };
            row.fill(Rgba8Pixel::new(level, level, level, 255));
        }
        let mut lens = Lens::default();
        lens.focus_on(Some(page));
        let mut output = Map::new(720, 540);
        let mut canvas = whole(&mut output);
        let ground = Rgb8Pixel::new(31, 31, 43);
        // From the score: the star's centre and radius in units of two to a pixel, and
        // a floor for the contrast of a page 2, 9, 43 and 98 percent lit.
        for (phase, below, radius, contrast) in [
            (156., -34.77, 81.27, 3),
            (157., -33.33, 89.19, 12),
            (160., -26.67, 130.47, 60),
            (165., -12.10, 310.54, 150),
        ] {
            canvas.reveal(&lens, phase, &Pose::at(phase));
            let mut column = Vec::new();
            for (y, row) in canvas.pixels.as_chunks::<720>().0.iter().enumerate() {
                let v = (y as f32 - 269.5).mul_add(2., -below) / radius;
                for (x, &pixel) in row.iter().enumerate() {
                    let u = (x as f32 - 359.5) * 2. / radius;
                    assert!(
                        u.hypot(v) < 0.45 || pixel == ground,
                        "{phase}: page at {x},{y}"
                    );
                }
                if v.abs() < 0.3 {
                    column.push(row[360].g);
                }
            }
            let dark = column.iter().min().unwrap();
            let bright = column.iter().max().unwrap();
            assert!(bright - dark >= contrast, "{phase}: {dark} to {bright}");
            // The band ends inside the aperture on both sides.
            assert!(column[0] < *bright && column.last().unwrap() < bright);
        }
    }

    #[test]
    fn a_thin_stroke_has_one_unbroken_radial_trail_and_one_sharp_image() {
        let mut page = Page::new(720, 486);
        for row in page.make_mut_slice().as_chunks_mut::<720>().0 {
            row.fill(Rgba8Pixel::new(0, 0, 0, 255));
            row[444..447].fill(Rgba8Pixel::new(255, 255, 255, 255));
        }
        let mut output = Map::new(720, 486);
        let mut canvas = whole(&mut output);
        // At the horizontal focus line the stroke 85 px right of centre
        // projects from about 95 to 150 px at the height of the push.
        let mut lens = Lens::default();
        lens.focus_on(Some(page.clone()));
        canvas.reveal(&lens, 171., &Pose::at(171.));
        let trail = &canvas.pixels[220 * 720..221 * 720];
        let brightest = trail[450..475].iter().map(|p| p.g).max().unwrap();
        assert!((25..=160).contains(&brightest));
        for (x, pair) in trail[456..504].windows(2).enumerate() {
            assert!(pair[0].g > 2, "gap at {}", 456 + x);
            assert!(pair[1].g <= pair[0].g + 3, "second stroke at {}", 457 + x);
        }
        canvas.reveal(&lens, 186., &Pose::at(186.));
        for (actual, expected) in canvas.pixels.iter().zip(page.as_slice()) {
            assert_eq!(
                [actual.r, actual.g, actual.b],
                [expected.r, expected.g, expected.b]
            );
        }
    }

    #[test]
    fn share_rows_draws_every_row_once_across_bands() {
        let (width, height) = (97, 1000);
        let mut pixels = vec![0_u8; width * height];
        share_rows(&mut pixels, width, |row, line| {
            line.fill(u8::try_from(row % 251 + 1).unwrap());
        });
        for (row, line) in pixels.chunks_exact(width).enumerate() {
            let expected = u8::try_from(row % 251 + 1).unwrap();
            assert!(line.iter().all(|&value| value == expected), "row {row}");
        }
        let mut empty: [u8; 0] = [];
        share_rows(&mut empty, width, |_, _| unreachable!("no row to draw"));
    }
}
