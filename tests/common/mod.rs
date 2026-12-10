//! Draws a window into memory: real fonts and real pixels, with no display and no compositor.

#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test file uses its own share"
)]

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{self, Platform, Renderer, WindowAdapter, WindowEvent, WindowProperties};
use slint::{LogicalSize, PhysicalSize, PlatformError, Rgba8Pixel, Window, WindowSize};

pub(crate) type Rgb = [u8; 3];

#[derive(PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pixels: Vec<Rgb>,
}

impl Picture {
    pub(crate) fn pixel(&self, x: usize, y: usize) -> Rgb {
        self.pixels[y * self.width + x]
    }

    /// First column, last column, first row and last row that hold a near-white pixel.
    pub(crate) fn white_box(&self) -> Option<[usize; 4]> {
        let white = |x, y| self.pixel(x, y).into_iter().all(|channel| channel > 190);
        let column = |&x: &usize| (0..self.height).any(|y| white(x, y));
        let row = |&y: &usize| (0..self.width).any(|x| white(x, y));
        Some([
            (0..self.width).find(column)?,
            (0..self.width).rfind(column)?,
            (0..self.height).find(row)?,
            (0..self.height).rfind(row)?,
        ])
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
    request: RefCell<Option<Request>>,
    clock: Cell<Duration>,
}

impl HeadlessWindow {
    /// Makes the next component of this thread draw into the returned window.
    pub(crate) fn install() -> Rc<Self> {
        let window = Rc::new_cyclic(|weak: &Weak<Self>| Self {
            window: Window::new(Weak::<Self>::clone(weak)),
            renderer: SoftwareRenderer::new(),
            size: Cell::default(),
            request: RefCell::default(),
            clock: Cell::default(),
        });
        platform::set_platform(Box::new(HeadlessPlatform(Rc::clone(&window))))
            .expect("one headless window per thread");
        window
    }

    pub(crate) fn picture(&self, width: u16, height: u16) -> Picture {
        self.window
            .set_size(PhysicalSize::new(width.into(), height.into()));
        platform::update_timers_and_animations();
        let snapshot = self.window.take_snapshot().expect("draw the window");
        let pixels = snapshot
            .as_slice()
            .iter()
            .map(|&Rgba8Pixel { r, g, b, .. }| [r, g, b]);
        Picture {
            width: width.into(),
            height: height.into(),
            pixels: pixels.collect(),
        }
    }

    /// Moves the clock that timers and animations read.
    pub(crate) fn advance(&self, time: Duration) {
        self.clock.set(self.clock.get() + time);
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
}
