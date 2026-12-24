//! The slots and More settings, finished: pictures of each state, and how their controls look and
//! move.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use i_slint_core::items::AccessibleRole;
use i_slint_core::{MotionPreference, context};
use sixstar::ui::{Access, Event, Origin, ProtonSwitch, Screen, Section, Slot, Which};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::common::screens::{self, SIZES, filled};
use crate::common::tree::{Edges, painted};
use crate::common::{Picture, Rgb};
use crate::opened::Opened;
use crate::paths::long_path;

/// How far the curve `ease-out`, `cubic-bezier(0, 0, 0.58, 1)`, has come at half its time: the
/// curve's `x(s) = 1.74 s² (1 - s) + s³` is one half at `s = 0.6255`, where `y(s) = 3 s² - 2 s³`
/// is 0.684.
const EASE_OUT_AT_HALF: f64 = 0.684;

/// The milliseconds in a markup duration of `<number>ms`.
fn milliseconds(duration: &str) -> u64 {
    duration
        .strip_suffix("ms")
        .and_then(|millis| millis.parse().ok())
        .unwrap_or_else(|| panic!("not a duration in ms: {duration}"))
}

/// The duration and the easing that the main screen's switches move with on the finished page,
/// as the markup states them.
fn motion() -> (Duration, String) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/controls.slint");
    let markup = fs::read_to_string(path).expect("read the markup of the controls");
    let (_, motion) = markup
        .split_once("export global Motion {")
        .expect("the main screen's motion in the markup");
    let (motion, _) = motion.split_once('}').expect("the end of the motion");
    let value = |kind: &str| {
        let start = format!("out property <{kind}> {kind}: ");
        motion
            .lines()
            .find_map(|line| line.trim().strip_prefix(start.as_str()))
            .and_then(|value| value.strip_suffix(';'))
            .unwrap_or_else(|| panic!("no {kind} in {motion}"))
            .to_owned()
    };
    let duration = value("duration");
    // The controls move at once while the opening shows its one picture of the page, and take
    // the main screen's time once the window is finished.
    let at_rest = match duration.split_once(" ? ") {
        None => duration.as_str(),
        Some(("Opening.finished", branches)) => {
            let (finished, moving) = branches
                .split_once(" : ")
                .unwrap_or_else(|| panic!("not a finished-window duration: {duration}"));
            assert_eq!(
                milliseconds(moving),
                0,
                "the controls move at once during the opening: {duration}"
            );
            finished
        }
        Some(_) => panic!("not a duration in ms: {duration}"),
    };
    (
        Duration::from_millis(milliseconds(at_rest)),
        value("easing"),
    )
}

/// Where the pictures of this file go.
fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("finished");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// A folder that holds no game, refused with the window's own sentence for it.
fn refused() -> Screen {
    Screen {
        folder: Slot::Refused {
            path: Some("/mnt/games/downloads".into()),
            sentence: "No game files found.".to_owned(),
            kept: None,
        },
        ..screens::empty()
    }
}

fn long() -> Screen {
    Screen {
        exe: filled(long_path(), Origin::FoundBeside),
        ..screens::found()
    }
}

/// A More settings page as it stands and after its switch flipped, with the menu row of another
/// page to put the pointer on.
struct Flip {
    page: &'static str,
    before: Screen,
    after: Screen,
    switch: &'static str,
    other_row: &'static str,
}

fn flipped_pages() -> [Flip; 4] {
    let proton = screens::settings(Section::Proton);
    let mut hdr = proton.clone();
    hdr.more.proton.on.insert(ProtonSwitch::Hdr);
    let folders = screens::settings(Section::Folders);
    let mut writable = folders.clone();
    writable.more.folders.extra[1].writable = true;
    let updates = screens::settings(Section::Updates);
    let mut daily = updates.clone();
    daily.more.updates.daily = true;
    let mut sandbox_off = screens::settings(Section::Advanced);
    sandbox_off.more.advanced.sandbox_off = true;
    let sandbox_on = screens::settings(Section::Advanced);
    [
        Flip {
            page: "proton",
            before: proton,
            after: hdr,
            switch: "HDR",
            other_row: "Folders",
        },
        Flip {
            page: "folders",
            before: folders,
            after: writable,
            switch: "Writable: /mnt/music",
            other_row: "Updates",
        },
        Flip {
            page: "updates",
            before: updates,
            after: daily,
            switch: "Check every day",
            other_row: "Advanced",
        },
        Flip {
            page: "advanced",
            before: sandbox_off,
            after: sandbox_on,
            switch: "Sandbox",
            other_row: "Proton",
        },
    ]
}

fn sum(rgb: Rgb) -> i32 {
    rgb.into_iter().map(i32::from).sum()
}

/// How far `now` has come from `from` toward `to`, from 0 to 1.
fn progress(from: Rgb, now: Rgb, to: Rgb) -> f64 {
    f64::from(sum(now) - sum(from)) / f64::from(sum(to) - sum(from))
}

fn pixel(picture: &Picture, (x, y): (f32, f32)) -> Rgb {
    picture.pixel(x as usize, y as usize)
}

/// The field a text stands in: the smallest shape a row high that paints all around it.
fn field_around(opened: &Opened, text: &str) -> Option<Edges> {
    let inner = opened.text(text).edges;
    painted(&opened.window)
        .into_iter()
        .filter(|shape| shape.contains(inner) && shape.bottom - shape.top < 50.0)
        .min_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
}

/// The square switch of 40 by 22 in the row or control of this name.
pub(crate) fn switch_box(opened: &Opened, name: &str) -> Edges {
    let control = opened.control(name).edges;
    painted(&opened.window)
        .into_iter()
        .find(|shape| {
            control.contains(*shape)
                && (shape.right - shape.left - 40.0).abs() < 0.5
                && (shape.bottom - shape.top - 22.0).abs() < 0.5
        })
        .unwrap_or_else(|| panic!("no switch in {name}"))
}

/// A point of the switch's own fill: between its edge and where its square stands while off.
fn switch_fill(opened: &Opened, name: &str) -> (f32, f32) {
    let edges = switch_box(opened, name);
    (edges.left + 2.0, edges.top + 11.0)
}

/// How far right of the switch's left edge its square is drawn: where its middle row first steps
/// from the fill to the square.
fn drawn_square(opened: &Opened, picture: &Picture, name: &str) -> f64 {
    let edges = switch_box(opened, name);
    let (left, y) = (edges.left as usize, (edges.top + 11.0) as usize);
    let at = |x| sum(picture.pixel(x, y));
    let square = (left + 3..edges.right as usize - 2)
        .find(|&x| at(x).abs_diff(at(x - 1)) > 30)
        .unwrap_or_else(|| panic!("{name}: no square drawn"));
    f64::from(u32::try_from(square - left).expect("inside the switch"))
}

/// A point of a menu row's own fill: at its start, above its words.
fn row_fill(edges: Edges) -> (f32, f32) {
    (edges.left + 6.0, edges.top + 4.0)
}

fn the_second_run(opened: &Opened) -> Edges {
    opened.starts()[1].edges
}

/// The field of the slot titled `title`: the first shape a row high under its title, starting
/// on the column with the title.
fn slot_field(opened: &Opened, title: &str) -> Edges {
    let label = opened.text(title).edges;
    painted(&opened.window)
        .into_iter()
        .filter(|shape| {
            let height = shape.bottom - shape.top;
            (20.0..50.0).contains(&height)
                && (shape.left - label.left).abs() <= 0.5
                && shape.top >= label.bottom
        })
        .min_by(|one, other| one.top.total_cmp(&other.top))
        .unwrap_or_else(|| panic!("the field under {title}"))
}

/// The game folder's field.
fn folder_field(opened: &Opened) -> Edges {
    slot_field(opened, "Game folder")
}

/// The field is the button, including when the slot has no path.
struct SlotFieldCase {
    what: &'static str,
    screen: Screen,
    title: &'static str,
    button: &'static str,
    event: Event,
    inside: Option<&'static str>,
}

fn slot_field_cases() -> Vec<SlotFieldCase> {
    let refused_exe = Screen {
        exe: Slot::Refused {
            path: Some("/mnt/games/my-game-exe/game.exe".into()),
            sentence: "This file is not the game's exe.".to_owned(),
            kept: None,
        },
        ..screens::empty()
    };
    let refused_without_path = Screen {
        folder: Slot::Refused {
            path: None,
            sentence: "This folder could not be read.".to_owned(),
            kept: None,
        },
        ..screens::empty()
    };
    let folder_not_found = Screen {
        folder: Slot::NotFound,
        ..screens::empty()
    };
    vec![
        SlotFieldCase {
            what: "empty folder",
            screen: screens::empty(),
            title: "Game folder",
            button: "Choose folder",
            event: Event::ChooseFolder,
            inside: Some("The folder with game files (~208GB)."),
        },
        SlotFieldCase {
            what: "empty exe",
            screen: screens::empty(),
            title: "Game exe",
            button: "Choose exe",
            event: Event::ChooseExe,
            inside: Some("The game executable (game_scarlett_master.exe)."),
        },
        SlotFieldCase {
            what: "filled folder",
            screen: screens::found(),
            title: "Game folder",
            button: "Change game folder",
            event: Event::ChooseFolder,
            inside: Some("/mnt/games/my-game"),
        },
        SlotFieldCase {
            what: "filled exe",
            screen: screens::found(),
            title: "Game exe",
            button: "Change game exe",
            event: Event::ChooseExe,
            inside: Some("/mnt/games/my-game-exe/game.exe"),
        },
        SlotFieldCase {
            what: "refused folder",
            screen: refused(),
            title: "Game folder",
            button: "Change game folder",
            event: Event::ChooseFolder,
            inside: Some("/mnt/games/downloads"),
        },
        SlotFieldCase {
            what: "refused exe",
            screen: refused_exe,
            title: "Game exe",
            button: "Change game exe",
            event: Event::ChooseExe,
            inside: Some("/mnt/games/my-game-exe/game.exe"),
        },
        SlotFieldCase {
            what: "refused folder without a path",
            screen: refused_without_path,
            title: "Game folder",
            button: "Choose folder",
            event: Event::ChooseFolder,
            inside: None,
        },
        SlotFieldCase {
            what: "not found folder",
            screen: folder_not_found,
            title: "Game folder",
            button: "Choose folder",
            event: Event::ChooseFolder,
            inside: None,
        },
        SlotFieldCase {
            what: "not found exe",
            screen: screens::stuck(),
            title: "Game exe",
            button: "Choose exe",
            event: Event::ChooseExe,
            inside: None,
        },
    ]
}

/// What happens to the window: a new screen shown, or the pointer moved.
type Act = Box<dyn Fn(&Opened)>;

/// What of the window shows how far a change came: a pixel of the picture, or a text's colour.
type Sample = Box<dyn Fn(&Opened, &Picture) -> Rgb>;

/// One control changing its look.
struct Change {
    what: &'static str,
    before: Screen,
    act: Act,
    sample: Sample,
    /// The switch whose square the change moves, where it flips one.
    switch: Option<&'static str>,
}

impl Change {
    fn new(
        what: &'static str,
        before: Screen,
        act: impl Fn(&Opened) + 'static,
        sample: impl Fn(&Opened, &Picture) -> Rgb + 'static,
    ) -> Self {
        Self {
            what,
            before,
            act: Box::new(act),
            sample: Box::new(sample),
            switch: None,
        }
    }

    /// The switch of this name flipped by showing `after`; the sample is its fill.
    fn flip(what: &'static str, before: Screen, after: Screen, switch: &'static str) -> Self {
        Self {
            switch: Some(switch),
            ..Self::new(what, before, show(after), fill_of_switch(switch))
        }
    }

    /// Where the switch draws its square right after the change, halfway through `duration`, and
    /// once everything has stopped.
    fn square_moved(&self, opened: &Opened, size: (u16, u16), duration: Duration) -> [f64; 3] {
        let (width, height) = size;
        let switch = self.switch.expect("a change that flips a switch");
        self.start(opened, size);
        (self.act)(opened);
        let read = || drawn_square(opened, &opened.headless.picture(width, height), switch);
        let start = read();
        opened.headless.advance(duration / 2);
        let halfway = read();
        opened.settle();
        [start, halfway, read()]
    }

    /// Shows the state before the change, drawn once as a person sees it first: what was never
    /// drawn has nothing to move from.
    fn start(&self, opened: &Opened, (width, height): (u16, u16)) {
        opened.headless.point_at((1.0, 1.0));
        opened.display(&self.before);
        opened.headless.picture(width, height);
    }

    /// What the sample reads before the change, right after it, halfway through `duration`, at its
    /// end, and once everything has stopped.
    fn moved(&self, opened: &Opened, size: (u16, u16), duration: Duration) -> [Rgb; 5] {
        let (width, height) = size;
        self.start(opened, size);
        let read = || (self.sample)(opened, &opened.headless.picture(width, height));
        let before = read();
        (self.act)(opened);
        let start = read();
        opened.headless.advance(duration / 2);
        let halfway = read();
        opened.headless.advance(duration / 2);
        let end = read();
        opened.settle();
        let stopped = read();
        [before, start, halfway, end, stopped]
    }
}

/// Panics where the change shows any of its new look at once, before its motion has begun.
fn assert_starts_where_it_was(what: &str, before: Rgb, start: Rgb) {
    assert!(
        before
            .into_iter()
            .zip(start)
            .all(|(before, start)| before.abs_diff(start) <= 1),
        "{what}: jumps at the change from {before:?} to {start:?}"
    );
}

fn show(screen: Screen) -> impl Fn(&Opened) {
    move |opened: &Opened| opened.window.display(&screen)
}

fn point_at(name: &'static str) -> impl Fn(&Opened) {
    move |opened: &Opened| {
        opened
            .headless
            .point_at(opened.control(name).edges.centre())
    }
}

fn text_colour(text: &'static str) -> impl Fn(&Opened, &Picture) -> Rgb {
    move |opened: &Opened, _: &Picture| opened.text(text).color
}

fn fill_of_row(name: &'static str) -> impl Fn(&Opened, &Picture) -> Rgb {
    move |opened: &Opened, picture: &Picture| pixel(picture, row_fill(opened.control(name).edges))
}

/// Inside the round button, clear of its arrow.
fn fill_of_arrow(name: &'static str) -> impl Fn(&Opened, &Picture) -> Rgb {
    move |opened: &Opened, picture: &Picture| {
        let arrow = opened.control(name).edges;
        pixel(picture, (arrow.left + 5.0, arrow.centre().1))
    }
}

fn button_edge(name: &'static str) -> impl Fn(&Opened, &Picture) -> Rgb {
    move |opened: &Opened, picture: &Picture| {
        let button = opened.control(name).edges;
        pixel(picture, (button.left + 4.0, button.bottom - 1.0))
    }
}

fn fill_of_switch(name: &'static str) -> impl Fn(&Opened, &Picture) -> Rgb {
    move |opened: &Opened, picture: &Picture| pixel(picture, switch_fill(opened, name))
}

/// Every change of look that this row animates: each kind of control on each page of More
/// settings and on Logs, and the slots' fields.
fn changes() -> Vec<Change> {
    let proton = screens::settings(Section::Proton);
    let folders = screens::settings(Section::Folders);
    let updates = screens::settings(Section::Updates);
    let advanced = screens::settings(Section::Advanced);
    let graphics = screens::settings(Section::Graphics);
    let logs = screens::logs_short_lines(SystemTime::now());
    let mut changes: Vec<Change> = flipped_pages()
        .into_iter()
        .map(|flip| Change::flip(flip.page, flip.before, flip.after, flip.switch))
        .collect();
    let mut raw_input_off = proton.clone();
    raw_input_off.more.proton.on.remove(&ProtonSwitch::RawInput);
    let mut refused_build = proton.clone();
    refused_build.more.proton.builds[1].refused = Some("Not usable on this card.".into());
    let mut recommended = advanced.clone();
    recommended.more.advanced.changed = false;
    changes.extend(vec![
        Change::flip(
            "proton: a switch turned off",
            proton.clone(),
            raw_input_off,
            "Wayland driver: raw mouse input",
        ),
        Change::new(
            "proton: menu row under the pointer",
            proton.clone(),
            point_at("Folders"),
            fill_of_row("Folders"),
        ),
        Change::new(
            "proton: another menu row chosen",
            proton.clone(),
            show(folders.clone()),
            text_colour("Folders"),
        ),
        Change::new(
            "proton: picker under the pointer",
            proton.clone(),
            point_at("Next Proton version"),
            fill_of_arrow("Next Proton version"),
        ),
        Change::new(
            "proton: picker turned to a refused build",
            proton.clone(),
            show(refused_build),
            text_colour("9.0"),
        ),
        Change::new(
            "proton: text button under the pointer",
            proton,
            point_at("Open winecfg"),
            text_colour("OPEN WINECFG"),
        ),
        Change::new(
            "folders: data path under the pointer",
            folders,
            point_at("Change data folder"),
            |opened: &Opened, picture: &Picture| {
                let path = opened.control("Change data folder").edges;
                pixel(picture, (path.centre().0, path.top))
            },
        ),
        Change::new(
            "updates: text button under the pointer",
            updates,
            point_at("Check now"),
            text_colour("CHECK NOW"),
        ),
        Change::new(
            "graphics: picker under the pointer",
            graphics,
            |opened: &Opened| {
                let picker = opened.control("Window mode").edges;
                opened
                    .headless
                    .point_at((picker.left + 16.0, picker.centre().1));
            },
            fill_of_arrow("Window mode"),
        ),
        Change::new(
            "advanced: text button turning usable",
            recommended,
            show(advanced.clone()),
            button_edge("Back to recommended"),
        ),
        Change::new(
            "advanced: text button under the pointer",
            advanced,
            point_at("Back to recommended"),
            text_colour("BACK TO RECOMMENDED"),
        ),
        Change::new(
            "logs: start of the game under the pointer",
            logs.clone(),
            |opened: &Opened| opened.headless.point_at(the_second_run(opened).centre()),
            |opened: &Opened, picture: &Picture| pixel(picture, row_fill(the_second_run(opened))),
        ),
        // Logs holds no text button since the rail took over the way to the other places: a row
        // of the rail under the pointer stands for it.
        Change::new(
            "logs: the rail's row under the pointer",
            logs,
            |opened: &Opened| {
                opened
                    .headless
                    .point_at(opened.place("Play").edges.centre());
            },
            |opened: &Opened, picture: &Picture| {
                pixel(picture, row_fill(opened.place("Play").edges))
            },
        ),
        Change::new(
            "main: field under the pointer",
            screens::found(),
            |opened: &Opened| {
                let path = opened.text("/mnt/games/my-game").edges;
                opened.headless.point_at(path.centre());
            },
            |opened: &Opened, picture: &Picture| {
                let field = folder_field(opened);
                pixel(picture, (field.centre().0, field.top))
            },
        ),
        Change::new(
            "main: slots filled",
            screens::empty(),
            show(screens::found()),
            |opened: &Opened, picture: &Picture| {
                let field = folder_field(opened);
                pixel(picture, (field.left + 4.0, field.centre().1))
            },
        ),
        Change::new(
            "main: slot refused",
            screens::found(),
            show(refused()),
            |opened: &Opened, picture: &Picture| {
                let field = folder_field(opened);
                pixel(picture, (field.centre().0, field.top))
            },
        ),
    ]);
    changes
}

#[test]
fn pictures_of_each_state_at_both_sizes() {
    let (duration, _) = motion();
    let dir = pictures();
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    let main = [
        ("empty", screens::empty()),
        ("filled", screens::found()),
        ("refused", refused()),
        ("long-path", long()),
    ];
    for (state, screen) in main {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{state}-{width}x{height}.ppm")));
        }
    }

    // The long path read whole under the pointer.
    opened.display(&long());
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let start = opened.text("Game exe").edges;
        opened
            .headless
            .point_at((start.left + 40.0, start.bottom + 16.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("long-path-hover-{width}x{height}.ppm")));
    }

    // The game folder's field under the pointer, and the keyboard on its button.
    opened.display(&screens::found());
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.clear_focus();
        let path = opened.text("/mnt/games/my-game").edges;
        opened.headless.point_at(path.centre());
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("filled-hover-{width}x{height}.ppm")));
        opened.headless.point_at((1.0, 1.0));
        opened.tab_to("Change game folder");
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("filled-focus-{width}x{height}.ppm")));
        opened.clear_focus();
    }

    for flip in flipped_pages() {
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.display(&flip.before);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let row = opened.control(flip.other_row).edges;
            opened.headless.point_at(row.centre());
            opened.settle();
            opened.headless.picture(width, height);
            opened.window.display(&flip.after);
            // The first picture starts the switch's animation, the second shows it halfway.
            opened.headless.picture(width, height);
            opened.headless.advance(duration / 2);
            let picture = opened.headless.picture(width, height);
            let page = flip.page;
            picture.write(&dir.join(format!("{page}-{width}x{height}.ppm")));
            opened.settle();
        }
    }

    let logs = screens::logs(SystemTime::now());
    opened.display(&logs);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.headless.point_at(the_second_run(&opened).centre());
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("logs-{width}x{height}.ppm")));
    }
}

#[test]
fn each_path_stands_in_a_field_of_its_own() {
    let slots = [
        (
            "Game folder",
            "/mnt/games/my-game",
            None,
            "Change game folder",
        ),
        (
            "Game exe",
            "/mnt/games/my-game-exe/game.exe",
            Some("Auto-detected."),
            "Change game exe",
        ),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        for (title, path, note, button) in slots {
            let what = format!("{title} at {width}x{height}");
            let field = field_around(&opened, path)
                .unwrap_or_else(|| panic!("{what}: the path stands in no field"));
            let text = opened.text(path);
            assert!(
                field.left + 8.0 <= text.ink.left
                    && text.ink.right + 8.0 <= field.right
                    && field.top + 3.0 <= text.edges.top
                    && text.edges.bottom + 3.0 <= field.bottom,
                "{what}: no room around the path: {text:?} in {field:?}"
            );
            assert!(opened.text(title).edges.bottom <= field.top, "{what}");
            if let Some(note) = note {
                assert!(opened.text(note).edges.top >= field.bottom, "{what}");
            }
            assert_eq!(opened.control(button).edges, field, "{what}: the hit area");

            // Its own fill, darker than the page beside it, and an edge that shows.
            let (_, centre) = field.centre();
            let inside = pixel(&picture, (field.right - 4.0, centre));
            let page = pixel(&picture, (field.right + 3.0, centre));
            assert!(
                sum(inside) + 30 <= sum(page),
                "{what}: {inside:?} on {page:?}"
            );
            let (across, _) = field.centre();
            let edge = pixel(&picture, (across, field.top));
            let under_edge = pixel(&picture, (across, field.top + 3.0));
            assert!(
                sum(edge) >= sum(under_edge) + 30,
                "{what}: edge {edge:?} over {under_edge:?}"
            );
        }
    }
}

#[test]
fn an_empty_slot_shows_its_hint_inside_its_field() {
    let hints = [
        ("The folder with game files (~208GB).", "Choose folder"),
        (
            "The game executable (game_scarlett_master.exe).",
            "Choose exe",
        ),
    ];
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screens::empty());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let empty = opened.headless.picture(width, height);
        for (hint, button) in hints {
            let field = field_around(&opened, hint)
                .unwrap_or_else(|| panic!("{what}: {hint} stands in no field"));
            assert_eq!(field, opened.control(button).edges, "{what}: {hint}");
        }
        let field = field_around(&opened, hints[0].0).expect("the folder's field");
        let spot = (field.left + 4.0, field.centre().1);

        // A filled field stands at the same place, darker.
        opened.display(&screens::found());
        let found = opened.headless.picture(width, height);
        let filled = field_around(&opened, "/mnt/games/my-game").expect("the folder's field");
        assert_eq!((filled.left, filled.top), (field.left, field.top), "{what}");
        assert!(
            sum(pixel(&empty, spot)) >= sum(pixel(&found, spot)) + 12,
            "{what}: empty {:?}, filled {:?}",
            pixel(&empty, spot),
            pixel(&found, spot)
        );
    }
}

#[test]
fn a_refused_path_shows_its_field_in_the_error_colour() {
    const ERROR: Rgb = [0xFE, 0xC4, 0xD7];
    let opened = Opened::new(&refused(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let edge_of = |screen: &Screen, path: &str| {
            opened.display(screen);
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            let field = field_around(&opened, path)
                .unwrap_or_else(|| panic!("{what}: {path} stands in no field"));
            pixel(&picture, (field.centre().0, field.top))
        };
        let refused = edge_of(&refused(), "/mnt/games/downloads");
        assert!(
            refused
                .into_iter()
                .zip(ERROR)
                .all(|(drawn, error)| drawn.abs_diff(error) <= 8),
            "{what}: {refused:?}"
        );
        let filled = edge_of(&screens::found(), "/mnt/games/my-game");
        let distance: u32 = filled
            .into_iter()
            .zip(ERROR)
            .map(|(drawn, error)| u32::from(drawn.abs_diff(error)))
            .sum();
        assert!(distance > 60, "{what}: a filled field's edge {filled:?}");
    }
}

#[test]
fn a_field_lights_up_under_the_pointer_and_on_keyboard_focus() {
    let path = "/mnt/games/my-game";
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.clear_focus();
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let field = field_around(&opened, path).expect("the folder's field");
        let edge = || {
            opened.settle();
            pixel(
                &opened.headless.picture(width, height),
                (field.centre().0, field.top),
            )
        };
        let resting = edge();
        opened.headless.point_at(opened.text(path).edges.centre());
        let pointed = edge();
        assert!(
            sum(pointed) >= sum(resting) + 20,
            "{what}: {pointed:?} from {resting:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.tab_to("Change game folder");
        let ringed = edge();
        assert!(
            sum(ringed) >= sum(resting) + 20,
            "{what}: {ringed:?} from {resting:?}"
        );
        opened.clear_focus();
    }
}

/// The line of markup sets no duration or easing of its own: it takes the main screen's, or it is
/// where the main screen's are set, or it moves the six stars, whose flight, glide, fill and glow
/// take the times their own design gives them: their file, and the clock of the window's opening.
fn takes_the_shared_motion(file: &Path, line: &str) -> bool {
    let line = line.trim();
    let own = line.starts_with("out property <duration> duration:")
        || line.starts_with("out property <easing> easing:");
    let stars = file.ends_with("stars.slint")
        || file.ends_with("app.slint") && line.contains("animate clock");
    own || stars
        || [
            ("duration:", "Motion.duration"),
            ("easing:", "Motion.easing"),
        ]
        .into_iter()
        .all(|(word, shared)| !line.contains(word) || line.contains(shared))
}

#[test]
fn every_animation_takes_the_main_screen_switches_motion() {
    let settings = Path::new("ui/settings.slint");
    assert!(!takes_the_shared_motion(
        settings,
        "animate x { duration: 120ms; easing: ease-out; }"
    ));
    assert!(!takes_the_shared_motion(
        settings,
        "animate x { duration: Motion.duration; easing: ease-in; }"
    ));
    assert!(takes_the_shared_motion(
        settings,
        "animate x { duration: Motion.duration; easing: Motion.easing; }"
    ));
    let (duration, easing) = motion();
    assert_eq!(
        easing, "ease-out",
        "{EASE_OUT_AT_HALF} is the half of ease-out"
    );
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut files = 0;
    for entry in fs::read_dir(&ui).expect("list the markup") {
        let file = entry.expect("a file of the markup").path();
        if file
            .extension()
            .is_none_or(|extension| extension != "slint")
        {
            continue;
        }
        files += 1;
        let markup = fs::read_to_string(&file).expect("read the markup");
        for (number, line) in markup.lines().enumerate() {
            assert!(
                takes_the_shared_motion(&file, line),
                "{}:{}: {line}",
                file.display(),
                number + 1
            );
        }
    }
    assert!(files >= 5, "{files} files of markup in {}", ui.display());

    let size = SIZES[0];
    let opened = Opened::new(&screens::found(), size);
    let mut microphone = screens::found();
    microphone.allowed.insert(Access::Microphone);
    let main = Change::flip(
        "the main screen's switch",
        screens::found(),
        microphone,
        "Microphone",
    );
    // The 8-bit picture rounds each channel's premultiplied composite, so a small change between
    // two nearby colours measures a few steps off: the tolerance allows four steps of its distance.
    let half_tolerance = |from: Rgb, to: Rgb| {
        let distance = f64::from(sum(to) - sum(from)).abs().max(1.0);
        0.06 + 4.0 / distance
    };
    let filled = main.moved(&opened, size, duration);
    assert_starts_where_it_was(main.what, filled[0], filled[1]);
    let main_half = progress(filled[1], filled[2], filled[4]);
    let tolerance = half_tolerance(filled[1], filled[4]);
    assert!(
        (main_half - EASE_OUT_AT_HALF).abs() <= tolerance && filled[3] == filled[4],
        "the main screen's switch: {filled:?}, {main_half:.3} halfway"
    );
    assert_square_slides(&main, &opened, size, duration);
    for change in changes() {
        let what = change.what;
        if change.switch.is_some() {
            assert_square_slides(&change, &opened, size, duration);
        }
        let [before, start, halfway, end, stopped] = change.moved(&opened, size, duration);
        // Flipping the sandbox switch puts the permanent line above the title on or off, which
        // moves the page: the sample point keeps its place on the switch, not on the page.
        if what != "advanced" {
            assert_starts_where_it_was(what, before, start);
        }
        assert!(
            sum(start).abs_diff(sum(stopped)) >= 20,
            "{what}: nothing moves: {start:?}"
        );
        let half = progress(start, halfway, stopped);
        let tolerance = half_tolerance(start, stopped);
        assert!(
            (half - main_half).abs() <= tolerance && (half - EASE_OUT_AT_HALF).abs() <= tolerance,
            "{what}: {half:.3} of the way halfway, the main screen's switch {main_half:.3}"
        );
        assert!(
            end.into_iter()
                .zip(stopped)
                .all(|(end, stopped)| end.abs_diff(stopped) <= 1),
            "{what}: still moving after {duration:?}: {end:?}, {stopped:?}"
        );
    }
}

/// The switch's square slides along with its fill, from one side to the other, as drawn.
fn assert_square_slides(change: &Change, opened: &Opened, size: (u16, u16), duration: Duration) {
    let [start, halfway, stopped] = change.square_moved(opened, size, duration);
    let half = (halfway - start) / (stopped - start);
    assert!(
        (stopped - start).abs() >= 16.0 && (half - EASE_OUT_AT_HALF).abs() <= 0.1,
        "{}: square drawn at {start}, {halfway} halfway, {stopped} at the end",
        change.what
    );
}

/// Presses the pointer's button down at `at` and holds it.
fn press(opened: &Opened, (x, y): (f32, f32)) {
    opened.headless.point_at((x, y));
    opened
        .window
        .window()
        .dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
}

/// Lets go of the button away from every control, which presses none.
fn let_go_elsewhere(opened: &Opened) {
    opened.headless.point_at((1.0, 1.0));
    opened
        .window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(1.0, 1.0),
            button: PointerEventButton::Left,
        });
}

fn differs_inside(one: &Picture, other: &Picture, area: Edges) -> bool {
    let columns = area.left as usize..area.right as usize;
    let rows = area.top as usize..area.bottom as usize;
    rows.flat_map(|y| columns.clone().map(move |x| (x, y)))
        .any(|(x, y)| one.pixel(x, y) != other.pixel(x, y))
}

#[test]
fn every_more_settings_control_shows_a_hover_and_a_pressed_look() {
    let logs = screens::logs_short_lines(SystemTime::now());
    let pages = [
        (
            screens::settings(Section::Proton),
            ["Folders", "HDR", "Next Proton version", "Open winecfg"].as_slice(),
        ),
        (
            screens::settings(Section::Folders),
            ["Writable: /mnt/music", "Change data folder"].as_slice(),
        ),
        (
            screens::settings(Section::Updates),
            ["Check every day", "Check now"].as_slice(),
        ),
        (
            screens::settings(Section::Advanced),
            ["Sandbox", "Back to recommended"].as_slice(),
        ),
        (
            screens::settings(Section::Graphics),
            ["Stretch to the window", "Back to recommended"].as_slice(),
        ),
        // Logs is a part of Settings now: its row in their list, and its starts below.
        (logs.clone(), ["Advanced"].as_slice()),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let mut controls: Vec<(&Screen, String)> = pages
            .iter()
            .flat_map(|(screen, names)| names.iter().map(move |name| (screen, (*name).to_owned())))
            .collect();
        opened.display(&logs);
        let run = opened
            .starts()
            .into_iter()
            .nth(1)
            .expect("a second start of the game");
        controls.push((&logs, run.name));
        for (screen, name) in controls {
            let what = format!("{name} at {width}x{height}");
            opened.headless.point_at((1.0, 1.0));
            opened.display(screen);
            let area = opened.control(&name).edges;
            let resting = opened.headless.picture(width, height);
            opened.headless.point_at(area.centre());
            opened.settle();
            let pointed = opened.headless.picture(width, height);
            press(&opened, area.centre());
            opened.settle();
            let pressed = opened.headless.picture(width, height);
            let_go_elsewhere(&opened);
            opened.settle();
            assert_eq!(opened.events(), [], "{what}: pressed");
            assert!(
                differs_inside(&resting, &pointed, area),
                "{what}: no look under the pointer"
            );
            assert!(
                differs_inside(&pointed, &pressed, area),
                "{what}: no look while pressed"
            );
        }
    }
}

#[test]
fn a_menu_row_under_the_pointer_fades_out_to_its_right_more_faintly_than_the_chosen_one() {
    let (duration, _) = motion();
    let screen = screens::settings(Section::Proton);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.display(&screen);
        let resting = opened.headless.picture(width, height);
        let row = opened.control("Folders").edges;
        let chosen = opened.control("Proton").edges;
        let y = row.top + 3.0;
        // How much lighter than the page the row is at `x`.
        let lighter =
            |picture: &Picture, x: f32| sum(pixel(picture, (x, y))) - sum(pixel(&resting, (x, y)));
        let along = |share: f32| (row.right - row.left).mul_add(share, row.left);

        opened.headless.point_at(row.centre());
        opened.headless.picture(width, height);
        opened.headless.advance(duration / 2);
        let coming = opened.headless.picture(width, height);
        opened.settle();
        let pointed = opened.headless.picture(width, height);
        let full = lighter(&pointed, row.left + 4.0);
        assert!(full >= 40, "{what}: {full} lighter under the pointer");
        // From where the chosen row's white starts to fade, it fades the same way to nothing; a
        // step of rounding aside.
        for step in 36..96 {
            let share = f32::from(u8::try_from(step).expect("a share"));
            let (here, next) = (along(share / 100.0), along((share + 1.0) / 100.0));
            assert!(
                lighter(&pointed, next) <= lighter(&pointed, here) + 4,
                "{what}: lighter again at {next}"
            );
        }
        assert!(
            lighter(&pointed, along(0.8)) * 3 <= full,
            "{what}: still {} lighter at four fifths",
            lighter(&pointed, along(0.8))
        );
        for x in [along(0.97), row.right - 2.0] {
            assert!(
                lighter(&pointed, x) <= 2,
                "{what}: no fade to nothing at {x}"
            );
        }
        let chosen_white = sum(pixel(&resting, (chosen.left + 4.0, chosen.top + 3.0)))
            - sum(pixel(&resting, (row.left + 4.0, y)));
        assert!(
            2 * full <= chosen_white,
            "{what}: {full} lighter, the chosen row {chosen_white}"
        );

        // In and out, it takes the main screen's motion.
        let share =
            |picture: &Picture| f64::from(lighter(picture, row.left + 4.0)) / f64::from(full);
        let coming = share(&coming);
        assert!(
            (coming - EASE_OUT_AT_HALF).abs() <= 0.08,
            "{what}: {coming:.3} of its white halfway in"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.headless.picture(width, height);
        opened.headless.advance(duration / 2);
        let going = share(&opened.headless.picture(width, height));
        assert!(
            (going - (1.0 - EASE_OUT_AT_HALF)).abs() <= 0.08,
            "{what}: {going:.3} of its white halfway out"
        );
        opened.settle();

        // The chosen row keeps its own look under the pointer.
        opened.headless.point_at(chosen.centre());
        opened.settle();
        assert_eq!(
            opened.headless.picture(width, height).difference(&resting),
            None,
            "{what}: the chosen row under the pointer"
        );
    }
}

/// One slot: its title, the text standing in its field, its note line if it has one, and its
/// button's name.
type SlotCase = (
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
);
/// A screen whose left column is checked: its name, its state, and both slots.
type ColumnCase = (&'static str, Screen, &'static [SlotCase]);

#[test]
fn every_field_stands_on_the_left_column_with_its_label_note_separator_and_play() {
    let cases: [ColumnCase; 3] = [
        (
            "filled",
            screens::found(),
            &[
                (
                    "Game folder",
                    "/mnt/games/my-game",
                    None,
                    "Change game folder",
                ),
                (
                    "Game exe",
                    "/mnt/games/my-game-exe/game.exe",
                    Some("Auto-detected."),
                    "Change game exe",
                ),
            ],
        ),
        (
            "empty",
            screens::empty(),
            &[
                (
                    "Game folder",
                    "The folder with game files (~208GB).",
                    None,
                    "Choose folder",
                ),
                (
                    "Game exe",
                    "The game executable (game_scarlett_master.exe).",
                    None,
                    "Choose exe",
                ),
            ],
        ),
        (
            "refused",
            refused(),
            &[
                (
                    "Game folder",
                    "/mnt/games/downloads",
                    Some("No game files found."),
                    "Change game folder",
                ),
                (
                    "Game exe",
                    "The game executable (game_scarlett_master.exe).",
                    None,
                    "Choose exe",
                ),
            ],
        ),
    ];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (state, screen, slots) in &cases {
            opened.display(screen);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let play = opened.control("Play").edges;
            for (title, shown, note, button) in *slots {
                let what = format!("{state}, {title} at {width}x{height}");
                let label = opened.text(title).edges;
                let field = field_around(&opened, shown)
                    .unwrap_or_else(|| panic!("{what}: {shown} stands in no field"));
                assert_eq!(
                    field.left, label.left,
                    "{what}: field {field:?} against label {label:?}"
                );
                if let Some(note) = note {
                    let line = opened.text(note).edges;
                    assert_eq!(
                        line.left, label.left,
                        "{what}: note {line:?} against label {label:?}"
                    );
                }
                assert_eq!(
                    play.left, label.left,
                    "{what}: Play {play:?} against label {label:?}"
                );
                let separators: Vec<Edges> = painted(&opened.window)
                    .into_iter()
                    .filter(|shape| {
                        let height = shape.bottom - shape.top;
                        (0.5..1.5).contains(&height)
                            && shape.left <= play.left + 0.5
                            && shape.right >= play.right - 0.5
                    })
                    .collect();
                assert_eq!(
                    separators.len(),
                    2,
                    "{what}: separator lines {separators:?}"
                );
                for line in separators {
                    assert_eq!(
                        line.left, label.left,
                        "{what}: separator {line:?} against label {label:?}"
                    );
                }
                assert_eq!(field.right, play.right, "{what}: field ends before Play");
                assert_eq!(opened.control(button).edges, field, "{what}: hit area");
            }
        }
    }
}

#[test]
fn every_new_animation_ends_in_the_same_picture_with_less_motion() {
    let changes = changes();
    let size = SIZES[0];
    let (width, height) = size;
    let opened = Opened::new(&screens::found(), size);
    let ended: Vec<Picture> = changes
        .iter()
        .map(|change| {
            change.start(&opened, size);
            (change.act)(&opened);
            let moving = opened.headless.picture(width, height);
            opened.settle();
            let ended = opened.headless.picture(width, height);
            assert_ne!(
                moving.difference(&ended),
                None,
                "{}: nothing moves",
                change.what
            );
            ended
        })
        .collect();

    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    for (change, ended) in changes.iter().zip(&ended) {
        change.start(&opened, size);
        (change.act)(&opened);
        assert_eq!(
            opened.headless.picture(width, height).difference(ended),
            None,
            "{}",
            change.what
        );
    }
}

#[test]
fn a_path_read_whole_breaks_between_its_names_where_they_fit() {
    let path = format!("/mnt/{}game.exe", "Downloads/".repeat(30));
    let screen = Screen {
        exe: filled(&path, Origin::FoundBeside),
        ..screens::found()
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let start = opened.text("Game exe").edges;
        opened
            .headless
            .point_at((start.left + 40.0, start.bottom + 16.0));
        opened.settle();
        let whole = opened.text(&path).edges;
        let picture = opened.headless.picture(width, height);
        let (left, top) = (whole.left as usize, whole.top as usize);
        let page = picture.pixel(left - 4, top + 2);
        // The rows of each line of 19, and whether a letter stands on it.
        let band = |line: usize| top + 19 * line..top + 19 * (line + 1);
        let written = |line: usize| {
            band(line).any(|y| {
                (left..whole.right as usize)
                    .any(|x| sum(picture.pixel(x, y)).abs_diff(sum(page)) > 30)
            })
        };
        let room = ((whole.bottom - whole.top) / 19.0) as usize;
        let lines = (0..room).take_while(|&line| written(line)).count();
        assert!(lines >= 4, "{what}: {lines} lines");
        // Each line but the first and the last starts with the same name.
        let opening = |line: usize| -> Vec<Rgb> {
            band(line)
                .flat_map(|y| (left..left + 12).map(move |x| (x, y)))
                .map(|(x, y)| picture.pixel(x, y))
                .collect()
        };
        for line in 2..lines - 1 {
            assert!(
                opening(line) == opening(1),
                "{what}: line {line} of {lines} starts inside a name"
            );
        }
    }
}

#[test]
fn the_graphics_heading_stands_with_more_room_and_a_hairline_like_the_switches_heading() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screens::found());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("graphics-{width}x{height}.ppm")));

        let words = opened.words();
        assert!(
            words.iter().any(|text| text == "GRAPHICS"),
            "{what}: {words:?}"
        );
        assert!(
            !words.iter().any(|text| text == "PICTURE"),
            "{what}: {words:?}"
        );
        opened.assert_tidy(&what);

        let may_use = opened.text("THE GAME MAY USE").edges;
        let graphics = opened.text("GRAPHICS").edges;
        let last_row = opened.control("Microphone").edges;
        let room = graphics.top - last_row.bottom;
        assert!(room >= 10.0, "{what}: only {room} px above GRAPHICS");

        let hairlines: Vec<Edges> = painted(&opened.window)
            .into_iter()
            .filter(|shape| (0.5..1.5).contains(&(shape.bottom - shape.top)))
            .collect();
        let line_below = |heading: Edges| {
            hairlines
                .iter()
                .copied()
                .filter(|line| {
                    (line.left - heading.left).abs() < 0.5 && line.top >= heading.bottom - 0.5
                })
                .min_by(|one, other| one.top.total_cmp(&other.top))
                .unwrap_or_else(|| panic!("{what}: no hairline under {heading:?}"))
        };
        let may_line = line_below(may_use);
        let graphics_line = line_below(graphics);
        assert!(
            (graphics_line.top - graphics.bottom - (may_line.top - may_use.bottom)).abs() < 0.5,
            "{what}: graphics hairline {graphics_line:?} under {graphics:?}, switches hairline {may_line:?} under {may_use:?}"
        );
        assert!(
            (graphics_line.left - may_line.left).abs() < 0.5
                && (graphics_line.right - may_line.right).abs() < 0.5,
            "{what}: graphics hairline {graphics_line:?}, switches hairline {may_line:?}"
        );
        for (name, line) in [("GRAPHICS", graphics_line), ("THE GAME MAY USE", may_line)] {
            let x = line.left + 4.0;
            let on = pixel(&picture, (x, line.top));
            let above = pixel(&picture, (x, line.top - 3.0));
            assert!(
                sum(on) >= sum(above) + 20,
                "{what}: {name}'s hairline {on:?} over {above:?}"
            );
        }
        let arrows = opened.control("Previous preset").edges;
        assert!(
            graphics_line.bottom <= arrows.top,
            "{what}: {graphics_line:?} over {arrows:?}"
        );

        // The keyboard's ring round the arrow under the line stays clear of it.
        opened.clear_focus();
        opened.tab_to("Previous preset");
        opened.settle();
        let ring = painted(&opened.window)
            .into_iter()
            .filter(|shape| shape.contains(arrows) && shape.top < arrows.top)
            .min_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
            .unwrap_or_else(|| panic!("{what}: no ring round {arrows:?}"));
        assert!(
            graphics_line.bottom < ring.top,
            "{what}: the ring {ring:?} round the profile's arrow runs into the hairline {graphics_line:?}"
        );
        opened.clear_focus();
    }
}

#[test]
fn the_whole_slot_field_opens_its_chooser_by_click_space_and_return() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for case in slot_field_cases() {
            let what = format!("{} at {width}x{height}", case.what);
            opened.display(&case.screen);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            opened.events();
            let field = slot_field(&opened, case.title);
            if let Some(inside) = case.inside {
                let text = opened.text(inside);
                assert!(
                    field.contains(text.edges),
                    "{what}: {inside} is outside {field:?}"
                );
            }
            opened.headless.click(field.centre());
            assert_eq!(
                opened.events(),
                std::slice::from_ref(&case.event),
                "{what}: a click on the field"
            );
            opened.clear_focus();
            opened.tab_to(case.button);
            assert_eq!(
                opened.focused().as_deref(),
                Some(case.button),
                "{what}: Tab onto the button"
            );
            assert_eq!(opened.control(case.button).edges, field, "{what}");
            for key in [Key::Space, Key::Return] {
                opened.headless.press(key);
                assert_eq!(
                    opened.events(),
                    std::slice::from_ref(&case.event),
                    "{what}: {key:?}"
                );
            }
        }
    }
}

#[test]
fn every_slot_field_lights_up_under_the_pointer_and_on_keyboard_focus() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for case in slot_field_cases() {
            let what = format!("{} at {width}x{height}", case.what);
            opened.display(&case.screen);
            opened.clear_focus();
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let field = slot_field(&opened, case.title);
            let spot = (field.centre().0, field.top);
            let resting = pixel(&opened.headless.picture(width, height), spot);

            opened.headless.point_at(field.centre());
            opened.settle();
            let pointed_picture = opened.headless.picture(width, height);
            let pointed = pixel(&pointed_picture, spot);
            assert!(
                sum(pointed) >= sum(resting) + 20,
                "{what}: {pointed:?} from {resting:?} under the pointer"
            );
            let slug = case.what.replace(' ', "-");
            pointed_picture.write(&pictures().join(format!("hover-{slug}-{width}x{height}.ppm")));

            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            opened.tab_to(case.button);
            opened.settle();
            let ringed = pixel(&opened.headless.picture(width, height), spot);
            assert!(
                sum(ringed) >= sum(resting) + 20,
                "{what}: {ringed:?} from {resting:?} with the ring on its button"
            );
            opened.clear_focus();
        }
    }
}

#[test]
fn a_field_showing_the_typing_box_stays_a_text_box() {
    let typing = Screen {
        folder: Slot::Typing {
            sentence: "No window to choose a folder opened. Type the path of the game folder."
                .to_owned(),
            earlier: Box::default(),
        },
        ..screens::empty()
    };
    let opened = Opened::new(&typing, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screens::empty());
        opened.display(&typing);
        opened.headless.resize(width, height);
        opened.clear_focus();
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.events();
        let field = slot_field(&opened, "Game folder");
        opened.headless.click(field.centre());
        opened.settle();
        assert_eq!(opened.events(), [], "{what}: a click on the typing box");
        assert_eq!(
            opened.focused().as_deref(),
            Some("Game folder path"),
            "{what}: a click focuses the box to type in"
        );
        assert_eq!(
            opened.field("Game folder path").role,
            AccessibleRole::TextInput,
            "{what}"
        );
        for _ in 0..32 {
            opened.headless.press(Key::Backspace);
            opened.headless.press(Key::Delete);
        }
        opened.headless.click(field.centre());
        assert_eq!(opened.field("Game folder path").value, "", "{what}");
        opened.headless.type_text("/mnt/games/my-game");
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::Typed(
                Which::Folder,
                PathBuf::from("/mnt/games/my-game")
            )],
            "{what}: Enter hands the path over"
        );
        opened.display(&typing);
        opened.clear_focus();
        opened.tab_to("Choose folder");
        assert_eq!(
            opened.focused().as_deref(),
            Some("Choose folder"),
            "{what}: the button still takes the keyboard"
        );
    }
}
