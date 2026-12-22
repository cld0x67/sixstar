//! The opening uses the same pixels on both renderers. Only the contour fields are
//! baked; the lens samples the window itself, without the foreground stars.

use std::cell::{OnceCell, RefCell};

use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};

use crate::markup::{AppWindow, Opening};

type Map = SharedPixelBuffer<Rgb8Pixel>;
type Page = SharedPixelBuffer<Rgba8Pixel>;
type Ink = [f32; 3];
const DARK: Ink = [31., 31., 43.];
const PEARL: Ink = [249., 248., 255.];
const BLUE: Ink = [51., 113., 255.];
// Largest surface the lens snapshots: covers 8K (8192 by 4320), about 137 MiB RGBA.
const SNAPSHOT_PIXELS: u64 = 36_000_000;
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
        let weak = window.as_weak();
        opening.on_capture(move || {
            let Some(window) = weak.upgrade() else {
                return Image::default();
            };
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
                    .on_draw(|_, _, _, _, _| Image::default());
            }
        });
        let maps = OnceCell::new();
        let lens = RefCell::new(Lens::default());
        opening.on_draw(move |frame, phase, width, height, page| {
            if phase >= 186. {
                return page;
            }
            let art = maps.get_or_init(Contours::load);
            let mut lens = lens.borrow_mut();
            if phase > 155. {
                lens.focus_on(page.to_rgba8());
            }
            art.draw(frame, phase, width, height, &lens)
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
        let gather = ease(t, 3., 21.);
        let v = 1. - ((t + 1.3) / 22.3).clamp(0., 1.);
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
        let radius = 78.57 * (566.0_f32 / 78.57).powf(v.powf(1.85));
        let angle = (32. * v).mul_add(-v, -30.) + 510. * turn / 53.;
        Self {
            x: cubic(leave, seat_x, 95.51, 20., 0.),
            y: ease(t, 154., 172.).mul_add(36., pull.mul_add(21., centre_y)),
            radius: ease(t, 83., 113.).mul_add(27.43, radius) * pull.mul_add(-0.31, 1.) * push,
            angle: ease(t, 154., 175.).mul_add(9., angle),
        }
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

    fn draw(&self, frame: f32, t: f32, width: f32, height: f32, lens: &Lens) -> Image {
        let pose = Pose::at(t);
        // The contours and paths keep the window's own resolution up to 4K; the
        // defocused page lens samples on a bounded grid inside `reveal`.
        let limit = 3840.;
        let scale = (limit / width.max(height).max(1.)).min(1.);
        let w = (width * scale).round().max(1.) as u32;
        let h = (height * scale).round().max(1.) as u32;
        let unit = 1080. / h as f32;
        let mut pixels = Map::new(w, h);
        let mut canvas = Canvas {
            width: w as usize,
            height: h as usize,
            unit,
            pixels: pixels.make_mut_slice(),
        };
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
        Image::from_rgb8(pixels)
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
        let approach = 1.11 * (1. - ease(t, 1., 19.));
        let heat = (0.9 * ease(t, 27., 42.)).mul_add(1. - ease(t, 51., 79.), approach);
        let fade = 1. - ease(t, 165., 176.);
        let cool = mix([174., 156., 226.], PEARL, ease(t, 19., 42.));
        let angle = pose.angle.to_radians();
        let (sin, cos) = (pose.angle + 30.).to_radians().sin_cos();
        let aa = (canvas.unit * 512. / pose.radius).max(1.);
        let shutter = 0.24 * ease(t, 83., 95.) * (1. - ease(t, 140., 154.));
        canvas.paint(pose.x, pose.y, pose.radius * 1.12, |x, y, ink| {
            let u = sin.mul_add(y, cos * x) / pose.radius;
            let v = sin.mul_add(-x, cos * y) / pose.radius;
            let [distance, glow, soft] = sample(&self.weave, u * 512., v * 512.);
            let distance = distance.mul_add(255., -128.) * 0.5;
            if glow <= 0. && distance < -aa {
                return ink;
            }
            let face = (distance / aa + 0.5).clamp(0., 1.);
            let coverage = (soft - face).mul_add(shutter, face);
            let (halo, pearl) = if heat > 0. {
                let tint = colour(x / pose.radius, y / pose.radius);
                let edge = 1. - ease(distance, 0., 5.);
                let hot = mix(light(tint, PEARL, 0.29), [255., 238., 212.], edge);
                (
                    light(ink, tint, heat * glow * fade),
                    mix(cool, hot, heat.min(1.)),
                )
            } else {
                (
                    light(ink, [52., 72., 220.], blue * glow * fade * 0.31),
                    cool,
                )
            };
            if blue <= 0. || coverage <= 0. {
                return mix(halo, pearl, coverage * fade);
            }
            let slope = u.mul_add(-0.39, v.mul_add(-0.42, 0.54));
            let wave = (u.mul_add(3., 2. * angle) - v).sin();
            let highlight = ease(wave.mul_add(0.21, slope), 0., 1.);
            let cobalt = light(BLUE, [47., 39., 0.], ease(highlight, 0.68, 1.));
            mix(halo, mix(pearl, cobalt, blue), coverage * fade)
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
    for (y, row) in next.make_mut_slice().chunks_exact_mut(width).enumerate() {
        let y = 2 * y;
        let rows = [y.saturating_sub(1), y, y + 1, y + 2]
            .map(|i| &pixels[i.min(last_row) * stride..][..stride]);
        let column = |x: usize| {
            let x = x.min(stride - 1);
            rows.iter().map(|line| packed(line[x])).sum::<u64>()
        };
        let mut pair = column(0) * 2;
        for (x, pixel) in row.iter_mut().enumerate() {
            let right = column(2 * x + 1) + column(2 * x + 2);
            *pixel = unpacked((pair + right + CHANNELS * 8) >> 4);
            pair = right;
        }
    }
    next
}

// Three independent lanes. Two six-bit interpolation weights applied to an
// eight-bit channel, including rounding, fit in twenty bits.
const CHANNELS: u64 = 1 | (1 << 21) | (1 << 42);
const MASK: u64 = CHANNELS * 255;

fn packed(pixel: Rgba8Pixel) -> u64 {
    u64::from(pixel.r) | (u64::from(pixel.g) << 21) | (u64::from(pixel.b) << 42)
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

struct Rows<'a> {
    top: &'a [Rgba8Pixel],
    bottom: &'a [Rgba8Pixel],
    y: Tap,
}

impl<'a> Rows<'a> {
    fn new(page: &'a Page, y: Tap) -> Self {
        let stride = page.width() as usize;
        let row = |i: usize| &page.as_slice()[i * stride..][..stride];
        Self {
            top: row(y.low),
            bottom: row(y.high),
            y,
        }
    }

    fn sample(&self, x: Tap) -> u64 {
        let line = |row: &[Rgba8Pixel]| x.blend(packed(row[x.low]), packed(row[x.high]));
        ((self.y.blend(line(self.top), line(self.bottom)) + CHANNELS * 2048) >> 12) & MASK
    }
}

struct Projection {
    pixels: Page,
    columns: Vec<Tap>,
    rows: Vec<Tap>,
}

impl Projection {
    fn new(page: &Page, w: f32, h: f32, blur: f32, zoom: f32, canvas: &Canvas<'_>) -> Self {
        let cx = w / 2.;
        let cy = h * AXIS_Y;
        let shutter = 0.52 * blur;
        let extent = shutter * cx.hypot(h - cy) / zoom;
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
        let axis = |length: usize, span: f32, centre: f32, samples: u32| {
            let step = span / length as f32;
            (0..length)
                .map(|i| {
                    let d = (i as f32 + 0.5).mul_add(step, -centre);
                    Tap::at(d.mul_add(scale, centre - 0.5), samples as usize)
                })
                .collect()
        };
        Self {
            columns: axis(canvas.width, w, cx, page.width()),
            rows: axis(canvas.height, h, cy, page.height()),
            pixels,
        }
    }

    fn integrate(page: &Page, cx: f32, cy: f32, scales: impl Iterator<Item = f32>) -> Page {
        let mut result = Page::new(page.width(), page.height());
        let w = page.width() as usize;
        let h = page.height() as usize;
        let mut sums = vec![0_u64; w];
        let rays: Vec<_> = scales
            .map(|scale| {
                let columns: Vec<_> = (0..w)
                    .map(|x| Tap::at((x as f32 + 0.5 - cx).mul_add(scale, cx - 0.5), w))
                    .collect();
                (scale, columns)
            })
            .collect();
        let count = rays.len() as u64;
        for (y, row) in result.make_mut_slice().chunks_exact_mut(w).enumerate() {
            sums.fill(0);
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
        }
        result
    }
}

struct Canvas<'a> {
    width: usize,
    height: usize,
    unit: f32,
    pixels: &'a mut [Rgb8Pixel],
}

impl Canvas<'_> {
    fn paint(&mut self, cx: f32, cy: f32, radius: f32, shade: impl Fn(f32, f32, Ink) -> Ink) {
        let unit = self.unit;
        let origin_x = (self.width as f32 - 1.).mul_add(0.5, cx / unit);
        let origin_y = (self.height as f32 - 1.).mul_add(0.5, cy / unit);
        let left = ((origin_x - radius / unit) as usize).min(self.width);
        let end = ((origin_x + radius / unit).ceil() as usize).min(self.width);
        for (row, line) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            let y = (row as f32 - origin_y) * unit;
            if y.abs() > radius {
                continue;
            }
            for (column, pixel) in line[left..end].iter_mut().enumerate() {
                let x = ((left + column) as f32 - origin_x) * unit;
                let [r, g, b] = shade(x, y, rgb(*pixel));
                *pixel = Rgb8Pixel::new(r.round() as u8, g.round() as u8, b.round() as u8);
            }
        }
    }

    fn reveal(&mut self, lens: &Lens, t: f32, pose: &Pose) {
        let blur = (1. - ease(t, 165., 186.)).powf(1.6);
        let zoom = (1. - ease(t, 158., 185.)).powf(1.25).mul_add(0.27, 1.);
        let exposure = blur.powf(1.4).mul_add(0.82, 1.);
        let page = &lens.levels[0];
        // Each halving adds the variance of four adjacent pixels (5/4) at
        // the preceding pitch. The sum to pitch p is 5*(p*p - 1)/12.
        let sigma = 9.6 * page.height() as f32 / 1080.;
        let defocus = 0.5 * (2.4 * sigma * sigma).mul_add(blur, 1.).log2();
        // Above the integration budget, keep the footprint of the radial
        // sweep (variance length^2/12) until it fits the finer levels.
        let w = page.width() as f32;
        let h = page.height() as f32;
        let extent = 0.52 * blur * (w / 2.).hypot(h * (1. - AXIS_Y)) / zoom;
        let grid = (w.max(h) / GRID as f32).log2().ceil();
        let sweep = 0.5 * (extent / 5.).mul_add(extent, 1.).log2();
        // Keep even the finer footprint wide enough for adjacent samples
        // to overlap at the far corner of an ultrawide window.
        let spacing = (2. * extent / MAX_RAYS as f32).max(1.).log2();
        let last = lens.levels.len() - 1;
        let detail = defocus.max(sweep.min(grid)).max(spacing).min(last as f32);
        let level = detail.floor() as usize;
        let [fine, coarse] = [level, (level + 1).min(last)].map(|index| {
            let pitch = (1_u32 << index) as f32;
            let width = page.width() as f32 / pitch;
            let height = page.height() as f32 / pitch;
            Projection::new(&lens.levels[index], width, height, blur, zoom, self)
        });
        let weight = (detail.fract() * 4096.).round() as u64;
        let exposed: [_; 256] = std::array::from_fn(|c| (c as f32 * exposure).round() as u8);
        let (sin, cos) = pose.angle.to_radians().sin_cos();
        let feather = 2. + (0.04 * pose.radius).min(97.);
        let rim = ease(t, 158., 166.) * (1. - ease(t, 171., 177.));
        let opacity = ease(t, 155., 166.);
        let radius = 0.448 * pose.radius;
        let unit = self.unit;
        let bounds = if t < 176. {
            self.pixels.fill(Rgb8Pixel::new(31, 31, 43));
            feather.mul_add(3., radius)
        } else {
            self.width.max(self.height) as f32 * unit
        };
        let cx = (self.width as f32 - 1.).mul_add(0.5, pose.x / unit);
        let cy = (self.height as f32 - 1.).mul_add(0.5, pose.y / unit);
        let left = ((cx - bounds / unit) as usize).min(self.width);
        let end = ((cx + bounds / unit).ceil() as usize).min(self.width);
        for (row, line) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            let y = (row as f32 - cy) * unit;
            if y.abs() > bounds {
                continue;
            }
            let a = Rows::new(&fine.pixels, fine.rows[row]);
            let b = Rows::new(&coarse.pixels, coarse.rows[row]);
            for (column, pixel) in line.iter_mut().enumerate().take(end).skip(left) {
                let projected = || {
                    let p = a.sample(fine.columns[column]);
                    let q = b.sample(coarse.columns[column]);
                    let sum = p * (4096 - weight) + q * weight;
                    let colour = unpacked((sum + CHANNELS * 2048) >> 12);
                    let [r, g, b] = [colour.r, colour.g, colour.b].map(|c| exposed[usize::from(c)]);
                    Rgb8Pixel::new(r, g, b)
                };
                if t >= 177. {
                    *pixel = projected();
                    continue;
                }
                let x = (column as f32 - cx) * unit;
                let u = y.mul_add(sin, x * cos).abs();
                let v = x.mul_add(-sin, y * cos).abs();
                let d = radius.mul_add(-0.866_025_4, v.max(v.mul_add(0.5, 0.866_025_4 * u)));
                let mask = if t >= 176. {
                    1.
                } else {
                    opacity * (1. - ease(d, -1.7 * feather, 1.7 * feather))
                };
                let ink = if mask > 0. {
                    mix(DARK, rgb(projected()), mask)
                } else {
                    DARK
                };
                let edge = (d / feather).abs();
                let lit = light(ink, [63., 155., 255.], rim * (1. - ease(edge, 0., 2.7)));
                let [r, g, b] = lit.map(|c| c.round() as u8);
                *pixel = Rgb8Pixel::new(r, g, b);
            }
        }
    }
}

fn rgb(pixel: Rgb8Pixel) -> Ink {
    [pixel.r, pixel.g, pixel.b].map(f32::from)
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
            let mut canvas = Canvas {
                width: width as usize,
                height: height as usize,
                unit: 1080. / height as f32,
                pixels: output.make_mut_slice(),
            };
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
        let mut canvas = Canvas {
            width: 720,
            height: 540,
            unit: 2.,
            pixels: output.make_mut_slice(),
        };
        let mut lens = Lens::default();
        lens.focus_on(Some(page));
        canvas.reveal(&lens, 165., &Pose::at(165.));
        // A linear ramp at the focus is invariant under a centred blur and zoom.
        // Its green value is 44.5 before exposure and the aperture fade.
        let focus = canvas.pixels[245 * 720 + 360];
        assert!(focus.g.abs_diff(80) <= 3, "off axis: {focus:?}");
    }

    #[test]
    fn a_thin_stroke_has_one_unbroken_radial_trail_and_one_sharp_image() {
        let mut page = Page::new(720, 486);
        for row in page.make_mut_slice().as_chunks_mut::<720>().0 {
            row.fill(Rgba8Pixel::new(0, 0, 0, 255));
            row[444..447].fill(Rgba8Pixel::new(255, 255, 255, 255));
        }
        let mut output = Map::new(720, 486);
        let mut canvas = Canvas {
            width: 720,
            height: 486,
            unit: 1080. / 486.,
            pixels: output.make_mut_slice(),
        };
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
}
