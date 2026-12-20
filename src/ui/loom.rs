//! The opening uses the same pixels on both renderers. Only the contour fields are
//! baked; the lens samples the window itself, without the foreground stars.

use std::cell::OnceCell;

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
        opening.on_draw(move |frame, phase, width, height, page| {
            let art = maps.get_or_init(Contours::load);
            art.draw(frame, phase, width, height, page.to_rgba8().as_ref())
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

    fn draw(&self, frame: f32, t: f32, width: f32, height: f32, page: Option<&Page>) -> Image {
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
        canvas.pixels.fill(Rgb8Pixel::new(31, 31, 43));
        if (11.0..83.).contains(&t) {
            self.mark(&mut canvas, t);
        }
        if t > 155.
            && let Some(page) = page
        {
            canvas.reveal(page, t, &pose);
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

    fn reveal(&mut self, page: &Page, t: f32, pose: &Pose) {
        let (sin, cos) = pose.angle.to_radians().sin_cos();
        let blur = (1. - ease(t, 165., 186.)).powf(1.6);
        let zoom = (1. - ease(t, 158., 185.)).powf(1.25).mul_add(0.27, 1.);
        let exposure = blur.powf(1.4).mul_add(0.82, 1.);
        let feather = 2. + (0.04 * pose.radius).min(97.);
        let rim = ease(t, 158., 166.) * (1. - ease(t, 171., 177.));
        let opacity = ease(t, 155., 166.);
        let radius = 0.448 * pose.radius;
        let span = self.height as f32 * self.unit;
        let width = self.width as f32 * self.unit;
        let bounds = if t < 176. {
            feather.mul_add(3., radius)
        } else {
            width.max(span)
        };
        let w = page.width() as usize;
        let h = page.height() as usize;
        let source = page.as_slice();
        let samples: [_; 12] = std::array::from_fn(|i| {
            let u = i as f32 / 11.;
            let (dy, dx) = (i as f32 * 2.4).sin_cos();
            let scale = (0.52 * blur * u).mul_add(-u, 1.) / zoom;
            let sx = w as f32 / width;
            let sy = h as f32 / span;
            let ox = (dx * 9.6).mul_add(blur, width / 2.) * sx;
            let oy = (dy * 9.6).mul_add(blur, span / 2. - 50.) * sy;
            (scale * sx, scale * sy, ox, oy)
        });
        // The page is defocused here: its twelve rays run on a bounded lens grid
        // while the hexagon edge and ring keep the canvas's own resolution.
        let unit = self.unit;
        let canvas_w = self.width as f32;
        let canvas_h = self.height as f32;
        let lens_scale = (720. / canvas_w.max(canvas_h)).min(1.);
        let lens_w = (canvas_w * lens_scale).round().max(1.) as u32;
        let lens_h = (canvas_h * lens_scale).round().max(1.) as u32;
        let lens_width = lens_w as f32;
        let lens_height = lens_h as f32;
        let to_lens_x = |x: f32| (x / unit + canvas_w / 2.) * lens_width / canvas_w - 0.5;
        let to_lens_y = |y: f32| (y / unit + canvas_h / 2.) * lens_height / canvas_h - 0.5;
        let left = to_lens_x(pose.x - bounds)
            .floor()
            .clamp(0., lens_width - 1.) as usize;
        let right = to_lens_x(pose.x + bounds).ceil().clamp(0., lens_width - 1.) as usize;
        let top = to_lens_y(pose.y - bounds)
            .floor()
            .clamp(0., lens_height - 1.) as usize;
        let bottom = to_lens_y(pose.y + bounds)
            .ceil()
            .clamp(0., lens_height - 1.) as usize;
        let mut lens_pixels = Map::new(lens_w, lens_h);
        {
            let lens = lens_pixels.make_mut_slice();
            for row in top..=bottom {
                let y = ((row as f32 + 0.5) * canvas_h / lens_height - canvas_h / 2.) * unit;
                for column in left..=right {
                    let x = ((column as f32 + 0.5) * canvas_w / lens_width - canvas_w / 2.) * unit;
                    let mut channels = [0_u32; 3];
                    for &(sx, sy, ox, oy) in &samples {
                        let sample_column = (x.mul_add(sx, ox) as usize).min(w - 1);
                        let sample_row = ((y + 50.).mul_add(sy, oy) as usize).min(h - 1);
                        let p = source[sample_row * w + sample_column];
                        channels[0] += u32::from(p.r);
                        channels[1] += u32::from(p.g);
                        channels[2] += u32::from(p.b);
                    }
                    let measured = channels.map(|c| (c as f32 / 12.).round() as u8);
                    lens[row * lens_w as usize + column] =
                        Rgb8Pixel::new(measured[0], measured[1], measured[2]);
                }
            }
        }
        let lens = lens_pixels.as_slice();
        let lens_w = lens_w as usize;
        self.paint(pose.x, pose.y, bounds, |x, y, _| {
            let u = y.mul_add(sin, x * cos).abs();
            let v = x.mul_add(-sin, y * cos).abs();
            let d = radius.mul_add(-0.866_025_4, v.max(v.mul_add(0.5, 0.866_025_4 * u)));
            let edge = (d / feather).abs();
            let mask = if t >= 176. {
                1.
            } else {
                opacity * (1. - ease(d, -1.7 * feather, 1.7 * feather))
            };
            let result = if mask > 0. {
                let fx = to_lens_x(x + pose.x).clamp(left as f32, right as f32);
                let fy = to_lens_y(y + pose.y).clamp(top as f32, bottom as f32);
                let x0 = fx.floor() as usize;
                let y0 = fy.floor() as usize;
                let x1 = (x0 + 1).min(right);
                let y1 = (y0 + 1).min(bottom);
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let tl = lens[y0 * lens_w + x0];
                let tr = lens[y0 * lens_w + x1];
                let bl = lens[y1 * lens_w + x0];
                let br = lens[y1 * lens_w + x1];
                let mut channels = [0_f32; 3];
                for (index, value) in channels.iter_mut().enumerate() {
                    let pick = |p: Rgb8Pixel| match index {
                        0 => f32::from(p.r),
                        1 => f32::from(p.g),
                        _ => f32::from(p.b),
                    };
                    let upper = (pick(tr) - pick(tl)).mul_add(tx, pick(tl));
                    let lower = (pick(br) - pick(bl)).mul_add(tx, pick(bl));
                    *value = (lower - upper).mul_add(ty, upper);
                }
                mix(DARK, channels.map(|c| (c * exposure).min(255.)), mask)
            } else {
                DARK
            };
            light(result, [63., 155., 255.], rim * (1. - ease(edge, 0., 2.7)))
        });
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
