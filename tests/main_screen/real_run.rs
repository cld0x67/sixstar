//! The first run on Play, the bar while the game starts, the times it shows, and the Builds,
//! Updates and Proton states this lane change: each drawn at both sizes and judged by eye.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds, Event, Page, Phase, PlayTime,
    Progress, Readiness, Screen, Section, Stage, Step,
};
use std::time::{Duration, SystemTime};

use crate::common::Picture;
use crate::common::screens::{self, SIZES};
use crate::common::tree;
use crate::opened::Opened;

const STOPPED: &str = "Stopped. Press Play to resume.";
const SHADERS_TIME: &str = "10 to 30 min for shaders.";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("window/real-run");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn save(opened: &Opened, name: &str, width: u16, height: u16) {
    opened.headless.resize(width, height);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
}

/// The box of the outlined word at a row's right end, such as USE.
fn word_box(opened: &Opened, word: &str) -> tree::Edges {
    let text = opened.text(word).edges;
    tree::painted(&opened.window)
        .into_iter()
        .filter(|box_| box_.contains(text) && (box_.bottom - box_.top) < 40.0)
        .min_by(|a, b| {
            (a.right - a.left)
                .partial_cmp(&(b.right - b.left))
                .expect("a width")
        })
        .expect("the word's box")
}

/// The node a screen reader finds for an image, such as a badge or a state glyph.
fn image_node(opened: &Opened, name: &str) -> tree::Node {
    let mut nodes = opened.nodes();
    nodes.retain(|node| node.role == AccessibleRole::Image && node.name == name);
    assert_eq!(
        nodes.len(),
        1,
        "not exactly one image named {name}: {nodes:?}"
    );
    nodes.remove(0)
}

/// Whether a white glyph stroke lights the pixel near `(x, y)` of `picture`.
fn lit(picture: &Picture, (x, y): (f32, f32)) -> bool {
    (-1..=1).any(|dx| {
        (-1..=1).any(|dy| {
            let [r, g, b] = picture.pixel((x as i32 + dx) as usize, (y as i32 + dy) as usize);
            r > 190 && g > 190 && b > 190
        })
    })
}

/// Whether the white glyph of a 17 px glyph on its 16 px grid lights `grid`, inside the 36 px
/// `MarkTile` whose top-left corner is `tile`.
fn glyph_lit(picture: &Picture, tile: (f32, f32), grid: (f32, f32)) -> bool {
    // The glyph is 17 px across, centred in the 36 px tile, on a 16 px grid.
    let scale = 17.0 / 16.0;
    lit(
        picture,
        (
            grid.0.mul_add(scale, tile.0 + 9.5),
            grid.1.mul_add(scale, tile.1 + 9.5),
        ),
    )
}

fn ready_to_start(download: u64, here: u64) -> Screen {
    let mut screen = screens::found();
    screen.ready = Readiness {
        checked: true,
        have: here,
        total: download,
    };
    screen
}

fn build_screen(cards: Vec<BuildCard>, chosen: usize) -> Screen {
    let consents = cards
        .iter()
        .map(|card| match &card.id {
            BuildRef::Official => String::new(),
            BuildRef::Id(id) => format!("{id}-consent"),
        })
        .collect();
    Screen {
        page: Page::Builds,
        builds: Box::new(Builds {
            cards,
            consents,
            chosen,
            ..Builds::default()
        }),
        ..screens::found()
    }
}

fn build(
    id: &str,
    name: &str,
    version: Option<&str>,
    installed: bool,
    offer: Option<BuildOffer>,
) -> BuildCard {
    BuildCard {
        id: BuildRef::Id(id.to_owned()),
        name: name.to_owned(),
        line: format!("{name}, a build of its own."),
        source: BuildSource::Maker,
        version: version.map(str::to_owned),
        installed,
        offer,
        ask_first: false,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }
}

fn updates_screen() -> Screen {
    let mut screen = screens::settings(Section::Updates);
    screen.more.updates.current = false;
    screen.more.updates.larp_current = false;
    screen.more.updates.checked = None;
    screen.more.updates.news = None;
    screen.more.updates.checking = false;
    screen
}

/// The bar before the first Play names the downloads left and the shaders' time, drops the
/// download part once nothing is left, and is gone once a game has started.
#[test]
fn the_first_start_line_says_what_play_starts() {
    let opened = Opened::new(&ready_to_start(900 << 20, 0), SIZES[0]);
    let words = opened.words();
    assert!(
        words.contains(&"First start: 900\u{a0}MB, then 10 to 30 minutes.".to_owned()),
        "{words:?}"
    );
    for (width, height) in SIZES {
        save(&opened, "first-start", width, height);
        opened.assert_tidy("first start");
    }

    // After a cancelled setup only what is still to download stands.
    opened.display(&ready_to_start(900 << 20, 300 << 20));
    assert!(
        opened
            .words()
            .contains(&"First start: 600\u{a0}MB, then 10 to 30 minutes.".to_owned())
    );

    // Only the shaders left: only their time stands.
    opened.display(&ready_to_start(900 << 20, 900 << 20));
    let words = opened.words();
    assert_eq!(
        words
            .iter()
            .filter(|word| word.starts_with("First start:"))
            .collect::<Vec<_>>(),
        ["First start: 10 to 30 minutes."]
    );

    // Stopped by the person after a cancelled setup: the stop and the first start stand together.
    let mut stopped = ready_to_start(900 << 20, 300 << 20);
    stopped.stage = Stage::Failed(STOPPED.to_owned());
    opened.display(&stopped);
    let words = opened.words();
    assert!(
        words
            .iter()
            .any(|word| word.starts_with(&format!("{STOPPED}\n"))),
        "{words:?}"
    );
    assert!(
        words.iter().any(|word| word
            .lines()
            .any(|line| line == "First start: 600\u{a0}MB, then 10 to 30 minutes.")),
        "{words:?}"
    );

    // A first Play that failed: its sentence and the first start stand together, sentence first.
    let failure = "github.com is unreachable. Check your network.";
    let mut failed = ready_to_start(900 << 20, 300 << 20);
    failed.stage = Stage::Failed(failure.to_owned());
    opened.display(&failed);
    let words = opened.words();
    let expected = format!("{failure}\nFirst start: 600\u{a0}MB, then 10 to 30 minutes.");
    assert!(words.contains(&expected), "{words:?}");

    // A game has started: the line is gone for good, beside a failure too.
    let mut played = ready_to_start(900 << 20, 900 << 20);
    played.play_time = Some(PlayTime {
        total: 600,
        last: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
    });
    opened.display(&played);
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word.starts_with("First start:"))
    );
    played.stage = Stage::Failed(failure.to_owned());
    opened.display(&played);
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word.starts_with("First start:"))
    );
}

/// Stopping it oneself is no problem: the sentence has the colour of an ordinary line, not the
/// alert triangle's error colour.
#[test]
fn stopped_by_the_person_shows_no_alert() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let mut ordinary = screens::found();
    ordinary.stage = Stage::Advised("An ordinary line.".to_owned());
    opened.display(&ordinary);
    let body = opened.text("An ordinary line.").color;
    let mut error = screens::found();
    error.stage = Stage::Failed("github.com is unreachable. Check your network.".to_owned());
    opened.display(&error);
    let error_colour = opened
        .text("github.com is unreachable. Check your network.")
        .color;
    assert_ne!(body, error_colour, "a failure shows the error colour");

    let mut stopped = ready_to_start(900 << 20, 300 << 20);
    stopped.stage = Stage::Failed(STOPPED.to_owned());
    opened.display(&stopped);
    assert_eq!(opened.saying(STOPPED).color, body);
    for (width, height) in SIZES {
        save(&opened, "stopped", width, height);
        opened.assert_tidy("stopped");
    }
}

/// The bar while the game starts reads "Starting" with the spinner and the cross that stops it,
/// and then "Stop" with the running time.
#[test]
fn the_starting_bar_reads_starting_with_a_spinner_and_the_cross() {
    let opened = Opened::new(&screens::running_at(Phase::Starting), SIZES[0]);
    let words = opened.words();
    assert!(words.contains(&"Starting".to_owned()), "{words:?}");
    assert!(!words.contains(&"Stop".to_owned()), "{words:?}");
    assert!(opened.has_glyph("Starting the game"), "no spinner");
    let stop = opened.control("Stop");
    assert_eq!(stop.role, i_slint_core::items::AccessibleRole::Button);
    opened.headless.click(stop.edges.centre());
    assert_eq!(opened.events(), [Event::Stop]);
    for (width, height) in SIZES {
        save(&opened, "starting", width, height);
        opened.assert_tidy("starting");
        // The spinner stands over the bar's ground: it is as white as the words and the cross.
        let spinner = image_node(&opened, "Starting the game").edges;
        let columns = spinner.left.max(0.0) as usize
            ..(spinner.right.max(0.0) as usize).min(usize::from(width));
        let rows = spinner.top.max(0.0) as usize
            ..(spinner.bottom.max(0.0) as usize).min(usize::from(height));
        let picture = opened.headless.picture(width, height);
        assert!(
            picture.white_box(columns, rows).is_some(),
            "{width}x{height}: the spinner is dimmed under the bar's ground"
        );
    }

    // Then Stop with the running time.
    let mut playing = screens::running_at(Phase::Playing);
    if let Stage::Running(running) = &mut playing.stage {
        running.since = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000));
    }
    opened.display(&playing);
    let words = opened.words();
    assert!(words.contains(&"Stop".to_owned()), "{words:?}");
}

/// A growing shader total never makes the shown percentage go back; the count beside it stays
/// larp's own.
#[test]
fn the_shaders_bar_holds_its_percentage_and_keeps_larks_count() {
    let mut screen = screens::running_at(Phase::Shaders {
        left: 53_280 - 17_444,
        all: Some(53_280),
    });
    screen.shaders_share = Some(327);
    let opened = Opened::new(&screen, SIZES[0]);
    let words = opened.words();
    assert!(words.contains(&"32%".to_owned()), "{words:?}");
    assert!(
        words.contains(&"17,444 of 53,280 shaders".to_owned()),
        "{words:?}"
    );

    // The total grew: the percentage stands, the count is the new one larp gave.
    let mut screen = screens::running_at(Phase::Shaders {
        left: 60_619 - 17_952,
        all: Some(60_619),
    });
    screen.shaders_share = Some(327);
    opened.display(&screen);
    let words = opened.words();
    assert!(words.contains(&"32%".to_owned()), "{words:?}");
    assert!(
        words.contains(&"17,952 of 60,619 shaders".to_owned()),
        "{words:?}"
    );

    // Past the held share, the real one shows; without a held share it is the real one.
    screen.shaders_share = Some(340);
    opened.display(&screen);
    assert!(opened.words().contains(&"34%".to_owned()));
    screen.shaders_share = None;
    opened.display(&screen);
    let words = opened.words();
    assert!(words.contains(&"29%".to_owned()), "{words:?}");
}

/// Getting ready with a download left names the download's minutes and the shaders'; with no
/// download left, only the shaders' time stands.
#[test]
fn getting_ready_keeps_download_time_only_while_a_download_is_left() {
    let mut screen = screens::getting();
    if let Stage::Getting(getting) = &mut screen.stage {
        getting.share = 960;
        getting.left = Some(SHADERS_TIME.to_owned());
        getting.steps = vec![Step {
            name: "Windows folder".to_owned(),
            progress: Progress::Preparing,
        }];
    }
    let opened = Opened::new(&screen, SIZES[0]);
    let words = opened.words();
    assert!(words.contains(&SHADERS_TIME.to_owned()), "{words:?}");
    assert!(
        !words.iter().any(|word| word.contains("to download")),
        "{words:?}"
    );
    for (width, height) in SIZES {
        save(&opened, "getting-shaders-only", width, height);
    }
    opened.display(&screens::getting());
    for (width, height) in SIZES {
        save(&opened, "getting-with-download", width, height);
    }
}

/// INSTALL names the size when SixStar knows it, and the size stands in the progress line; USE
/// picks a build, and the picked one carries a check and "In use" at the right end of its row.
#[test]
fn builds_name_the_size_and_the_picked_one_is_in_use() {
    let size = 96 << 20;
    let offered = BuildOffer {
        version: "v2".to_owned(),
        size,
        repair: false,
        changed: false,
    };
    let mut cards = vec![
        BuildCard::official(Some("v1.3.1".to_owned()), true),
        build("fast", "Fast", Some("v1"), true, None),
        build("wide", "Wide", None, false, Some(offered.clone())),
        build("slow", "Slow", None, false, None),
    ];
    let screen = build_screen(cards.clone(), 0);
    let opened = Opened::new(&screen, SIZES[0]);
    let words = opened.words();
    assert!(
        words.contains(&"INSTALL 96\u{a0}MB".to_owned()),
        "{words:?}"
    );
    assert!(words.contains(&"INSTALL".to_owned()), "{words:?}");
    assert!(words.contains(&"USE".to_owned()), "{words:?}");
    assert!(words.contains(&"In use".to_owned()), "{words:?}");
    assert!(
        opened.has_glyph("In use"),
        "no check badge on the picked build"
    );
    assert!(!words.contains(&"PLAY THIS".to_owned()));

    // Every row keeps its 36 px tile at its left, so the picked build's name starts in line with
    // the other names.
    let names: Vec<f32> = ["larp (official)", "Fast", "Wide", "Slow"]
        .into_iter()
        .map(|name| opened.text(name).edges.left)
        .collect();
    for left in &names[1..] {
        assert!((left - names[0]).abs() < 0.5, "names start at {names:?}");
    }
    let chosen_row = opened.control("larp (official)").edges;
    assert!(
        tree::painted(&opened.window).iter().any(|box_| {
            (box_.right - box_.left - 36.0).abs() < 0.5
                && (box_.bottom - box_.top - 36.0).abs() < 0.5
                && (box_.left - (chosen_row.left + 12.0)).abs() < 0.5
                && (box_.top - (chosen_row.top + 12.0)).abs() < 0.5
        }),
        "no 36 px tile at the left of the picked row"
    );
    for (width, height) in SIZES {
        save(&opened, "builds", width, height);
        opened.assert_tidy_in_view("builds");
        // Under the pointer a row that can be picked shows a check in its tile, never a play
        // glyph: a press picks it.
        let pick = opened.control("Fast").edges;
        opened.headless.point_at(pick.centre());
        opened.settle();
        let hovered = opened.headless.picture(width, height);
        let tile = (pick.left + 12.0, pick.top + 12.0);
        // On the check path "M 2.8 8.4 L 6.3 12 L 13.2 4.3": its tip and the middle of its
        // first stroke.
        assert!(
            glyph_lit(&hovered, tile, (13.2, 4.3)),
            "{width}x{height}: no check at the tile's tip"
        );
        assert!(
            glyph_lit(&hovered, tile, (5.0, 10.66)),
            "{width}x{height}: no check stroke in the tile"
        );
        // The middle of a filled play glyph ("M 4 2.5 L 13 8 L 4 13.5 Z") stays dark.
        assert!(
            !glyph_lit(&hovered, tile, (7.0, 8.0)),
            "{width}x{height}: a play glyph fills the tile"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
    opened.headless.click(opened.control("Fast").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("fast".to_owned()))]
    );

    // The picked build's badge stands at the right end where the rows beside it say USE, its
    // right edge in line with theirs.
    let same_acts = build_screen(
        vec![
            build("fast", "Fast", Some("v1"), true, None),
            build("wide", "Wide", Some("v1"), true, None),
        ],
        0,
    );
    opened.display(&same_acts);
    let badge = image_node(&opened, "In use");
    let use_word = word_box(&opened, "USE");
    assert!(
        (badge.edges.right - use_word.right).abs() < 0.5,
        "the badge ends at {} and USE's box at {}",
        badge.edges.right,
        use_word.right
    );

    // The size comes into the progress line as soon as the look-up knows it.
    cards[2].work = Some(BuildWork::Installing(Progress::Active {
        done: 41,
        total: 100,
    }));
    let mut with_size = build_screen(cards.clone(), 0);
    with_size.builds.cards[2].offer = Some(offered.clone());
    opened.display(&with_size);
    let words = opened.words();
    assert!(
        words.contains(&"Downloading: 41% of 96\u{a0}MB".to_owned()),
        "{words:?}"
    );

    cards[2].offer = None;
    cards[2].work = Some(BuildWork::Starting);
    let offered_later = build_screen(cards.clone(), 0);
    opened.display(&offered_later);
    assert!(
        opened
            .words()
            .contains(&"Starting the download…".to_owned())
    );
    let mut known = build_screen(cards, 0);
    known.builds.cards[2].offer = Some(offered);
    opened.display(&known);
    assert!(
        opened
            .words()
            .contains(&"Downloading: 96\u{a0}MB".to_owned()),
        "{:?}",
        opened.words()
    );
}

/// A picked build with a long name and a long version keeps its words left of the badge at both
/// sizes: the name is whole or cut with dots, never under the badge.
#[test]
fn the_picked_builds_badge_leaves_room_for_a_long_name_and_version() {
    const NAME: &str = "Alpine for older cards, with every speedup its maker ever found";
    const VERSION: &str = "v0.1.3-nightly.20261103";
    const NEWER: &str = "v0.1.4-nightly.20261224";
    let offered = BuildOffer {
        version: NEWER.to_owned(),
        size: 96 << 20,
        repair: false,
        changed: false,
    };
    let screen = build_screen(
        vec![
            BuildCard::official(Some("v1.3.1".to_owned()), true),
            build("long", NAME, Some(VERSION), true, Some(offered)),
        ],
        1,
    );
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let badge = image_node(&opened, "In use").edges;
        let name = opened.text(NAME).edges;
        let version = opened.text(VERSION).edges;
        let newer = opened.text(NEWER).edges;
        for (what, edges) in [("name", name), ("version", version), ("newer", newer)] {
            assert!(
                edges.right <= badge.left + 0.5,
                "{width}x{height}: the {what} ends at {} under the badge at {}",
                edges.right,
                badge.left
            );
        }
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("builds-long-{width}x{height}.ppm")));
        opened.assert_tidy_in_view_cutting("a long picked build", |drawn| drawn.text == NAME);
    }
}

/// The refresh button shows a spinner while it checks, and "Checked 2 hours ago" stands beside it
/// afterwards, also when no server answered; that sentence then stands under it.
#[test]
fn updates_check_shows_a_spinner_then_the_time_and_the_sentence() {
    let opened = Opened::new(&updates_screen(), SIZES[0]);
    for (width, height) in SIZES {
        save(&opened, "updates-before", width, height);
        opened.assert_tidy_in_view("updates before");
    }
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word.starts_with("Checked "))
    );

    let mut checking = updates_screen();
    checking.more.updates.checking = true;
    opened.display(&checking);
    let words = opened.words();
    assert!(words.contains(&"Checking…".to_owned()), "{words:?}");
    assert!(opened.has_glyph("Checking for updates"), "no spinner");
    for (width, height) in SIZES {
        save(&opened, "updates-during", width, height);
        opened.assert_tidy_in_view("updates during");
    }

    let mut failed = updates_screen();
    failed.more.updates.checked = Some("Checked 2 hours ago".to_owned());
    failed.more.updates.news = Some("No update server responded. Retrying tomorrow.".to_owned());
    opened.display(&failed);
    let checked = opened.text("Checked 2 hours ago");
    let button = opened.control("Check for updates");
    assert!(
        checked.edges.right <= button.edges.left + 1.0,
        "the time stands beside the button: {checked:?}, {button:?}"
    );
    let news = opened.text("No update server responded. Retrying tomorrow.");
    assert!(
        news.edges.top >= checked.edges.bottom,
        "the sentence stands under it: {news:?}, {checked:?}"
    );
    for (width, height) in SIZES {
        save(&opened, "updates-after", width, height);
        opened.assert_tidy_in_view("updates after");
    }
}

/// The whole SOURCES row opens and closes the group, with the hover look of the other rows and
/// from the keyboard; the group starts at its first part, with no repository link row, at both
/// window sizes.
#[test]
fn the_whole_sources_row_opens_and_closes_the_group() {
    let screen = screens::settings(Section::Updates);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width_px, height_px) in SIZES {
        let what = format!("{width_px}x{height_px}");
        opened.headless.resize(width_px, height_px);
        opened.display(&screen);
        opened.clear_focus();
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let row = opened.control("SOURCES");
        let across = row.edges.right - row.edges.left;
        assert!(
            across > 300.0,
            "{what}: the row's control is only {across} wide: {row:?}"
        );

        // The pointer's look on the rest of the row, away from its word.
        let plain = opened.headless.picture(width_px, height_px);
        opened.headless.point_at((
            row.edges.right - 20.0,
            f32::midpoint(row.edges.top, row.edges.bottom),
        ));
        opened.settle();
        assert!(
            opened
                .headless
                .picture(width_px, height_px)
                .difference(&plain)
                .is_some(),
            "{what}: the row looks the same under the pointer"
        );

        // A click far from the word opens it, and again closes it. The first part stands at the
        // top, and nothing of the repository link row is there.
        let first = "larp (official)".to_owned();
        assert!(!opened.words().contains(&first), "{what}");
        opened.headless.click((
            across.mul_add(0.75, row.edges.left),
            f32::midpoint(row.edges.top, row.edges.bottom),
        ));
        opened.settle();
        assert!(
            opened.words().contains(&first),
            "{what}: {:?}",
            opened.words()
        );
        assert!(
            !opened.words().contains(&"larp repository".to_owned()),
            "{what}: {:?}",
            opened.words()
        );
        for gone in [
            "Larp repository link",
            "Use this larp source",
            "Use the official larp",
        ] {
            assert!(
                !opened
                    .nodes()
                    .iter()
                    .any(|node| node.name.as_str() == gone || node.description.as_str() == gone),
                "{what}: nothing of the repository link row is drawn ({gone})"
            );
        }
        let row = opened.control("SOURCES");
        opened.headless.click((
            across.mul_add(0.75, row.edges.left),
            f32::midpoint(row.edges.top, row.edges.bottom),
        ));
        opened.settle();
        assert!(!opened.words().contains(&first), "{what}");

        // The keyboard opens it and closes it too.
        opened.tab_to("SOURCES");
        opened.headless.press(slint::platform::Key::Space);
        opened.settle();
        assert!(opened.words().contains(&first), "{what}");
        opened.headless.press(slint::platform::Key::Space);
        opened.settle();
        assert!(!opened.words().contains(&first), "{what}");
    }
}

/// A refused variable names what the person typed and where the switch that lifts the list is;
/// the sentence stands in one line at 1000x680.
#[test]
fn a_refused_variable_names_it_and_what_lifts_the_list() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    opened
        .headless
        .click(opened.control("Add variable").edges.centre());
    opened
        .headless
        .click(opened.field("Variable name").edges.centre());
    opened.headless.type_text("FOO");
    opened
        .headless
        .click(opened.field("Variable value").edges.centre());
    opened.headless.type_text("1");
    opened.headless.click(opened.control("Add").edges.centre());
    opened.settle();
    assert_eq!(opened.events(), []);
    let refused = opened
        .text("FOO isn't on the allowed list. Unlisted settings in Settings, Proton lifts that.");
    assert!(refused.edges.top > 0.0);
    assert!(
        refused.edges.bottom - refused.edges.top <= 24.0,
        "the refusal takes more than one line at 1000x680: {refused:?}"
    );
    for (width, height) in SIZES {
        save(&opened, "refused-variable", width, height);
        opened.assert_tidy_in_view("refused variable");
    }
}
