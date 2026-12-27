//! Draws a window into memory: real fonts and real pixels, with no display and no compositor.

#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test file uses its own share"
)]

pub(crate) mod screens;
pub(crate) mod tree;

use std::cell::{Cell, RefCell};
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{
    self, Clipboard, Key, Platform, PointerEventButton, Renderer, WindowAdapter, WindowEvent,
    WindowProperties,
};
use slint::{
    LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, PlatformError, Rgba8Pixel,
    SharedString, Window, WindowPosition, WindowSize,
};

use tree::Edges;

pub(crate) type Rgb = [u8; 3];

#[derive(PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pixels: Vec<Rgb>,
}

impl Picture {
    /// A picture from a renderer's own pixels, row by row.
    pub(crate) fn from_rgba(width: usize, height: usize, pixels: &[Rgba8Pixel]) -> Self {
        assert_eq!(pixels.len(), width * height);
        Self {
            width,
            height,
            pixels: pixels
                .iter()
                .map(|&Rgba8Pixel { r, g, b, .. }| [r, g, b])
                .collect(),
        }
    }

    /// A picture whose every point `pixel` chooses.
    pub(crate) fn from_pixel(
        width: usize,
        height: usize,
        pixel: impl Fn(usize, usize) -> Rgb,
    ) -> Self {
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                pixels.push(pixel(x, y));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub(crate) fn pixel(&self, x: usize, y: usize) -> Rgb {
        self.pixels[y * self.width + x]
    }

    /// Writes one point of the picture, inside its bounds.
    pub(crate) fn set(&mut self, x: usize, y: usize, color: Rgb) {
        self.pixels[y * self.width + x] = color;
    }

    /// Whether every point of this row in `from..to` equals the other picture's.
    pub(crate) fn same_span(&self, other: &Self, y: usize, from: usize, to: usize) -> bool {
        if self.width != other.width || y >= self.height || y >= other.height {
            return false;
        }
        let from = from.min(self.width);
        let to = to.min(self.width);
        let start = y * self.width + from;
        let end = y * self.width + to;
        self.pixels.get(start..end) == other.pixels.get(start..end)
    }

    /// Whether the whole row equals the other picture's.
    pub(crate) fn same_row(&self, other: &Self, y: usize) -> bool {
        self.same_span(other, y, 0, self.width)
    }

    /// The part of the picture inside `area`, clamped to it.
    pub(crate) fn crop(&self, area: Edges) -> Self {
        let left = (area.left.floor().max(0.0) as usize).min(self.width);
        let top = (area.top.floor().max(0.0) as usize).min(self.height);
        let right = (area.right.ceil().max(0.0) as usize)
            .min(self.width)
            .max(left + 1);
        let bottom = (area.bottom.ceil().max(0.0) as usize)
            .min(self.height)
            .max(top + 1);
        Self::from_pixel(right - left, bottom - top, |x, y| {
            self.pixel(
                (x + left).min(self.width - 1),
                (y + top).min(self.height - 1),
            )
        })
    }

    /// Copies `other` onto this picture with its top left corner at `x` and `y`.
    pub(crate) fn blit(&mut self, other: &Self, x: usize, y: usize) {
        for row in 0..other.height {
            for column in 0..other.width {
                let (at_x, at_y) = (x + column, y + row);
                if at_x < self.width && at_y < self.height {
                    self.set(at_x, at_y, other.pixel(column, row));
                }
            }
        }
    }

    /// First column, last column, first row and last row that hold a near-white pixel, among the
    /// given columns and rows.
    pub(crate) fn white_box(
        &self,
        columns: Range<usize>,
        rows: Range<usize>,
    ) -> Option<[usize; 4]> {
        let white = |x, y| self.pixel(x, y).into_iter().all(|channel| channel > 190);
        let column = |&x: &usize| rows.clone().any(|y| white(x, y));
        let row = |&y: &usize| columns.clone().any(|x| white(x, y));
        Some([
            columns.clone().find(column)?,
            columns.clone().rfind(column)?,
            rows.clone().find(row)?,
            rows.clone().rfind(row)?,
        ])
    }

    /// The area outside which both pictures are equal.
    pub(crate) fn difference(&self, other: &Self) -> Option<Edges> {
        self.difference_beside(other, None)
    }

    /// The same without what `tip` covers: a control the keyboard comes to shows its tip at once,
    /// which is no part of its ring.
    pub(crate) fn difference_beside(&self, other: &Self, tip: Option<Edges>) -> Option<Edges> {
        assert_eq!((self.width, self.height), (other.width, other.height));
        let covered = |x: usize, y: usize| {
            tip.is_some_and(|tip| {
                tip.left < x as f32 + 1.0
                    && (x as f32) < tip.right
                    && tip.top < y as f32 + 1.0
                    && (y as f32) < tip.bottom
            })
        };
        let differs = |x, y| !covered(x, y) && self.pixel(x, y) != other.pixel(x, y);
        let column = |&x: &usize| (0..self.height).any(|y| differs(x, y));
        let row = |&y: &usize| (0..self.width).any(|x| differs(x, y));
        Some(Edges {
            left: (0..self.width).find(column)? as f32,
            top: (0..self.height).find(row)? as f32,
            right: (0..self.width).rfind(column)? as f32 + 1.0,
            bottom: (0..self.height).rfind(row)? as f32 + 1.0,
        })
    }

    /// Writes a binary PPM, which image viewers open.
    pub(crate) fn write(&self, path: &Path) {
        let mut file = ppm_header(self.width, self.height).into_bytes();
        file.extend(self.pixels.as_flattened());
        fs::write(path, file).expect("write the picture");
    }

    pub(crate) fn read(path: &Path, width: usize, height: usize) -> Self {
        let file = fs::read(path).expect("read the picture");
        let pixels = file
            .strip_prefix(ppm_header(width, height).as_bytes())
            .expect("a PPM of the asked size");
        Self {
            width,
            height,
            pixels: pixels.as_chunks().0.to_vec(),
        }
    }
}

fn ppm_header(width: usize, height: usize) -> String {
    format!("P6\n{width} {height}\n255\n")
}

/// What a window asks the desktop for.
#[derive(Debug, PartialEq)]
pub(crate) struct Request {
    pub(crate) title: String,
    pub(crate) preferred: LogicalSize,
    pub(crate) minimum: Option<LogicalSize>,
}

pub(crate) struct HeadlessWindow {
    window: Window,
    renderer: SoftwareRenderer,
    size: Cell<PhysicalSize>,
    position: Cell<PhysicalPosition>,
    request: RefCell<Option<Request>>,
    clock: Cell<Duration>,
    clipboard: RefCell<Option<String>>,
}

impl HeadlessWindow {
    /// Makes the next component of this thread draw into the returned window.
    pub(crate) fn install() -> Rc<Self> {
        let window = Rc::new_cyclic(|weak: &Weak<Self>| Self {
            window: Window::new(Weak::<Self>::clone(weak)),
            renderer: SoftwareRenderer::new(),
            size: Cell::default(),
            position: Cell::default(),
            request: RefCell::default(),
            clock: Cell::default(),
            clipboard: RefCell::default(),
        });
        platform::set_platform(Box::new(HeadlessPlatform(Rc::clone(&window))))
            .expect("one headless window per thread");
        window
    }

    /// What the window put on the clipboard since the last call.
    pub(crate) fn copied(&self) -> Option<String> {
        self.clipboard.take()
    }

    /// Gives the window this many screen pixels without drawing it.
    pub(crate) fn resize(&self, width: u16, height: u16) {
        self.window
            .set_size(PhysicalSize::new(width.into(), height.into()));
        platform::update_timers_and_animations();
    }

    /// Puts the window at `(x, y)` logical pixels on the desktop.
    pub(crate) fn move_to(&self, (x, y): (f32, f32)) {
        self.position.set(PhysicalPosition::from_logical(
            LogicalPosition::new(x, y),
            self.window.scale_factor(),
        ));
    }

    pub(crate) fn picture(&self, width: u16, height: u16) -> Picture {
        self.resize(width, height);
        let snapshot = self.window.take_snapshot().expect("draw the window");
        Picture::from_rgba(width.into(), height.into(), snapshot.as_slice())
    }

    /// Moves the clock that timers and animations read.
    pub(crate) fn advance(&self, time: Duration) {
        self.clock.set(self.clock.get() + time);
        platform::update_timers_and_animations();
    }

    /// The desktop asks the window to close, as its close button does.
    pub(crate) fn close(&self) {
        self.window.dispatch_event(WindowEvent::CloseRequested);
        platform::update_timers_and_animations();
    }

    /// Draws with this many screen pixels to a logical one from now on.
    pub(crate) fn set_scale(&self, scale_factor: f32) {
        self.window
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
    }

    pub(crate) fn point_at(&self, (x, y): (f32, f32)) {
        self.window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
    }

    pub(crate) fn click(&self, (x, y): (f32, f32)) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.point_at((x, y));
        self.window
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        self.window
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    /// Turns the wheel under the pointer: a negative `delta_y` moves what is below into view.
    pub(crate) fn scroll(&self, (x, y): (f32, f32), delta_y: f32) {
        self.point_at((x, y));
        self.window.dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(x, y),
            delta_x: 0.0,
            delta_y,
        });
        self.advance(Duration::from_secs(1));
    }

    /// Holds the button down at `from`, moves to `to` in ten steps of 20 ms, and lets go there.
    pub(crate) fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        let button = PointerEventButton::Left;
        self.point_at(from);
        self.window.dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(from.0, from.1),
            button,
        });
        for step in 1..=10_u8 {
            let share = f32::from(step) / 10.0;
            self.advance(Duration::from_millis(20));
            self.point_at((
                (to.0 - from.0).mul_add(share, from.0),
                (to.1 - from.1).mul_add(share, from.1),
            ));
        }
        self.window.dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(to.0, to.1),
            button,
        });
        self.advance(Duration::from_secs(1));
    }

    pub(crate) fn press(&self, key: Key) {
        let text = SharedString::from(key);
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Types each letter as its own key press.
    pub(crate) fn type_text(&self, text: &str) {
        for letter in text.chars() {
            let text = SharedString::from(letter.to_string());
            self.window
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            self.window
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
    }

    /// What a key sends while it is held down.
    pub(crate) fn repeat(&self, key: Key) {
        self.window
            .dispatch_event(WindowEvent::KeyPressRepeated { text: key.into() });
    }

    pub(crate) fn request(&self) -> Option<Request> {
        self.request.take()
    }
}

impl WindowAdapter for HeadlessWindow {
    fn window(&self) -> &Window {
        &self.window
    }

    fn size(&self) -> PhysicalSize {
        self.size.get()
    }

    fn position(&self) -> Option<PhysicalPosition> {
        Some(self.position.get())
    }

    fn set_position(&self, position: WindowPosition) {
        self.position
            .set(position.to_physical(self.window.scale_factor()));
    }

    fn set_size(&self, size: WindowSize) {
        let scale = self.window.scale_factor();
        self.size.set(size.to_physical(scale));
        self.window.dispatch_event(WindowEvent::Resized {
            size: size.to_logical(scale),
        });
    }

    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }

    fn update_window_properties(&self, properties: WindowProperties<'_>) {
        let constraints = properties.layout_constraints();
        self.request.replace(Some(Request {
            title: properties.title().into(),
            preferred: constraints.preferred,
            minimum: constraints.min,
        }));
    }
}

struct HeadlessPlatform(Rc<HeadlessWindow>);

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<HeadlessWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.0.clock.get()
    }

    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if clipboard == Clipboard::DefaultClipboard {
            self.0.clipboard.replace(Some(text.to_owned()));
        }
    }
}
