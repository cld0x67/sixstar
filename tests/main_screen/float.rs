use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use i_slint_core::graphics::{IntSize, image_to_rgba8_with_target_size};
use sixstar::ui::{AppWindow, Origin, Screen, Slot, Stage};
use slint::{BackendSelector, ComponentHandle, Image, LogicalSize, Rgba8Pixel, Timer, TimerMode};

use crate::common::Picture;
use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::opened::Opened;

/// A drawing from the program's own assets, read from disk.
fn drawing(name: &str) -> Image {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(name);
    Image::load_from_path(&path).unwrap_or_else(|_| panic!("load {}", path.display()))
}

/// A drawing at its own size.
fn pixels(image: &Image) -> Vec<Rgba8Pixel> {
    image
        .to_rgba8()
        .expect("a drawing with pixels")
        .as_slice()
        .to_vec()
}

/// The one picture the main screen draws, and where.
fn pool_float(opened: &Opened) -> (Edges, Image) {
    let mut images = tree::images(&opened.window);
    assert_eq!(images.len(), 1, "not exactly one float: {images:?}");
    images.remove(0)
}

#[test]
fn float_shows_how_much_air_it_holds() {
    let folder = || screens::filled("/mnt/games/my-game", Origin::Chosen);
    let exe = || screens::filled("/mnt/games/my-game/game.exe", Origin::FoundInside);
    let cases = [
        ("first start", Screen::default(), "float-half.svg"),
        ("nothing chosen", screens::empty(), "float-half.svg"),
        (
            "nothing chosen, blocked",
            Screen {
                stage: Stage::Blocked("Install bubblewrap.".into()),
                ..screens::empty()
            },
            "float-half.svg",
        ),
        ("both found", screens::found(), "float-full.svg"),
        (
            "folder alone",
            Screen {
                folder: folder(),
                ..screens::empty()
            },
            "float-full.svg",
        ),
        (
            "exe alone",
            Screen {
                exe: exe(),
                ..screens::empty()
            },
            "float-full.svg",
        ),
        ("exe not found", screens::stuck(), "float-full.svg"),
        (
            "folder not found",
            Screen {
                folder: Slot::NotFound,
                ..screens::found()
            },
            "float-full.svg",
        ),
        ("getting", screens::getting(), "float-full.svg"),
        ("running", screens::running(), "float-full.svg"),
        ("crash", screens::crash(), "float-flat.svg"),
        (
            "crash, nothing chosen",
            Screen {
                stage: Stage::Crashed(Vec::new()),
                ..screens::empty()
            },
            "float-flat.svg",
        ),
    ];
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (state, screen, expected) in cases {
        opened.display(&screen);
        let (_, shown) = pool_float(&opened);
        assert!(
            pixels(&shown) == pixels(&drawing(expected)),
            "{state}: not {expected}"
        );
    }
}

/// Where the float's drawing leaves ink in the window, at a scale of 1.
fn ink((edges, image): &(Edges, Image)) -> Edges {
    let [width, height] = [edges.right - edges.left, edges.bottom - edges.top];
    let [width, height] = [width, height].map(|length| length.round() as u32);
    let drawn = image_to_rgba8_with_target_size(image, IntSize::new(width, height))
        .expect("draw the float");
    let width = width as usize;
    let inked: Vec<(usize, usize)> = (drawn.as_slice().iter().enumerate())
        .filter(|(_, pixel)| pixel.a > 0)
        .map(|(index, _)| (index % width, index / width))
        .collect();
    let columns = inked.iter().map(|&(x, _)| x as f32);
    let rows = inked.iter().map(|&(_, y)| y as f32);
    Edges {
        left: edges.left + columns.clone().fold(f32::INFINITY, f32::min),
        right: edges.left + columns.fold(0.0, f32::max) + 1.0,
        top: edges.top + rows.clone().fold(f32::INFINITY, f32::min),
        bottom: edges.top + rows.fold(0.0, f32::max) + 1.0,
    }
}

#[test]
fn float_lies_where_the_sketch_has_it() {
    // The sketch's ink, measured on found.png and found-small.png: 433 and 338 wide, 17 from the
    // left edge, its ripples running off the bottom.
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for ((width, height), sketch_width) in SIZES.into_iter().zip([433.0_f32, 338.0]) {
        opened.headless.resize(width, height);
        let ink = ink(&pool_float(&opened));
        let height = f32::from(height);
        assert!(
            (14.0..=20.0).contains(&ink.left),
            "{width}x{height}: {ink:?}"
        );
        assert!(
            ink.bottom >= height && ink.top > height / 2.0,
            "{width}x{height}: {ink:?}"
        );
        let ink_width = ink.right - ink.left;
        assert!(
            (ink_width - sketch_width).abs() <= sketch_width * 0.05,
            "{width}x{height}: {ink_width} wide"
        );
    }
}

#[test]
fn float_holds_still_while_nothing_changes() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (state, screen) in screens::all() {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.picture(width, height);
            pool_float(&opened);
            assert!(
                !opened.window.window().has_active_animations(),
                "{state} at {width}x{height}: something moves"
            );
            assert_eq!(
                slint::platform::duration_until_next_timer_update(),
                None,
                "{state} at {width}x{height}: a timer runs"
            );
        }
    }
}

/// What the CPU draws of one state, with the places where the float is all there is, in screen
/// pixels.
struct Drawn {
    name: String,
    picture: Picture,
    float: Edges,
    covered: Vec<Edges>,
}

impl Drawn {
    fn inside_float(&self, x: usize, y: usize) -> bool {
        inside(self.float, x, y)
    }

    fn shows_float_at(&self, x: usize, y: usize) -> bool {
        self.inside_float(x, y) && !self.covered.iter().any(|&edges| inside(edges, x, y))
    }
}

/// The pixel's middle lies within the edges.
fn inside(edges: Edges, x: usize, y: usize) -> bool {
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    edges.left <= x && x <= edges.right && edges.top <= y && y <= edges.bottom
}

/// Logical edges grown by `margin`, in screen pixels.
fn on_screen(edges: Edges, margin: f32, scale: f32) -> Edges {
    Edges {
        left: (edges.left - margin) * scale,
        top: (edges.top - margin) * scale,
        right: (edges.right + margin) * scale,
        bottom: (edges.bottom + margin) * scale,
    }
}

/// Each state of the float at each window size.
fn float_jobs() -> Vec<(String, Screen, (u16, u16))> {
    let states = screens::all().into_iter();
    let states = states.filter(|(state, _)| ["empty", "found", "crash"].contains(state));
    states
        .flat_map(|(state, screen)| {
            SIZES.map(|(width, height)| {
                let name = format!("{state}-{width}x{height}");
                (name, screen.clone(), (width, height))
            })
        })
        .collect()
}

fn drawn_by_the_cpu(scale: f32) -> Vec<Drawn> {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    opened.headless.set_scale(scale);
    let mut drawn = Vec::new();
    for (name, screen, (width, height)) in float_jobs() {
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        let [width, height] = [width, height].map(|length| (f32::from(length) * scale) as u16);
        let picture = opened.headless.picture(width, height);
        let covered = opened.texts().into_iter().map(|text| text.edges);
        let covered = covered.chain(opened.controls().into_iter().map(|node| node.edges));
        let covered = covered.chain(tree::painted(&opened.window));
        drawn.push(Drawn {
            name,
            picture,
            float: on_screen(pool_float(&opened).0, 0.0, scale),
            covered: covered.map(|edges| on_screen(edges, 3.0, scale)).collect(),
        });
    }
    drawn
}

/// Run by hand in a Wayland session, once for each scale the screen asks for through
/// `SLINT_SCALE_FACTOR`.
#[test]
#[ignore = "draws with the GPU: needs a Wayland session, started by hand"]
fn gpu_draws_the_float_like_the_cpu() {
    BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .select()
        .expect("the GPU renderer");
    let window = AppWindow::new().expect("create the window");
    let jobs = float_jobs();
    let gpu = Rc::new(RefCell::new(Vec::new()));
    let timer = Timer::default();
    let mut next = 0;
    timer.start(TimerMode::Repeated, Duration::from_millis(500), {
        let window = window.as_weak();
        let gpu = Rc::clone(&gpu);
        move || {
            let window = window.upgrade().expect("the window is open");
            if next > 0 {
                let snapshot = window.window().take_snapshot().expect("a snapshot");
                gpu.borrow_mut().push(snapshot);
            }
            let Some((_, screen, (width, height))) = jobs.get(next) else {
                slint::quit_event_loop().expect("an event loop");
                return;
            };
            window.display(screen);
            let size = LogicalSize::new(f32::from(*width), f32::from(*height));
            window.window().set_size(size);
            next += 1;
        }
    });
    window.show().expect("show the window");
    slint::run_event_loop().expect("run the window");
    let scale = window.window().scale_factor();
    println!("scale {scale}");

    let cpu = thread::spawn(move || drawn_by_the_cpu(scale))
        .join()
        .expect("draw with the CPU");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("main-screen");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let gpu = gpu.take();
    assert_eq!(gpu.len(), cpu.len());
    for (drawn, snapshot) in cpu.iter().zip(&gpu) {
        let name = format!("{}-at-{scale}", drawn.name);
        let (width, height) = (drawn.picture.width, drawn.picture.height);
        let size = [snapshot.width(), snapshot.height()].map(|length| length as usize);
        assert_eq!(size, [width, height], "{name}");
        let picture = Picture::from_rgba(width, height, snapshot.as_slice());
        picture.write(&dir.join(format!("gpu-{name}.ppm")));
        drawn.picture.write(&dir.join(format!("cpu-{name}.ppm")));

        let mut largest = (0, 0, 0);
        let mut compared = 0_usize;
        let mut float_area = 0_usize;
        for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
            float_area += usize::from(drawn.inside_float(x, y));
            if !drawn.shows_float_at(x, y) {
                continue;
            }
            compared += 1;
            let difference = picture
                .pixel(x, y)
                .into_iter()
                .zip(drawn.picture.pixel(x, y))
                .map(|(gpu, cpu)| gpu.abs_diff(cpu))
                .max()
                .unwrap_or(0);
            if difference > largest.0 {
                largest = (difference, x, y);
            }
        }
        println!(
            "{name}: {compared} of {float_area} pixels, largest difference {} at {},{}",
            largest.0, largest.1, largest.2
        );
        // The most that lies over it is the log of a crash at 760x560: 54 percent.
        assert!(
            compared * 4 > float_area,
            "{name}: {compared} of {float_area} pixels"
        );
        assert!(largest.0 <= 8, "{name}: {largest:?}");
    }
}
