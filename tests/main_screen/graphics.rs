//! The Graphics page: the preset card, the 158 rows in larp's order, their controls, and the
//! keyboard and wheel that move through them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use i_slint_core::items::AccessibleRole;
use sixstar::engine::list::{CardMaker, Overrides, Preset, Rules, Size};
use sixstar::engine::preset::{Card, Computer, PresetRef, graphics as preset_graphics};
use sixstar::engine::state::Settings;
use sixstar::ui::{
    Event, GraphicsControl, GraphicsForm, GraphicsKind, GraphicsRow, GraphicsSettings,
    INTERFACE_SIZES, Screen, Section, Source, Spot,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::look::lowest_contrast;
use crate::opened::Opened;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn option<'a>(rows: &'a [GraphicsRow], label: &str) -> &'a GraphicsRow {
    rows.iter()
        .find(|row| row.kind == GraphicsKind::Option && row.label == label)
        .unwrap_or_else(|| panic!("no option {label}"))
}

/// Scrolls the page's list down until the text is wholly in view.
fn scroll_until(opened: &Opened, text: &str) {
    for _ in 0..80 {
        let shown = opened
            .texts()
            .into_iter()
            .find(|drawn| drawn.text == text && list_box(opened).contains(drawn.edges));
        if shown.is_some() {
            return;
        }
        let list = list_box(opened);
        opened.headless.scroll(list.centre(), -250.0);
    }
    panic!("{text} never came wholly into view");
}

fn list_box(opened: &Opened) -> Edges {
    tree::scroll_boxes(&opened.window)
        .into_iter()
        .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
        .expect("the list's box")
}

/// Scrolls the page's list down until the control of this name lies wholly in view.
fn scroll_control_until(opened: &Opened, name: &str) {
    for _ in 0..80 {
        let list = list_box(opened);
        if opened
            .controls()
            .into_iter()
            .any(|control| control.name == name && list.contains(control.edges))
        {
            return;
        }
        opened.headless.scroll(list.centre(), -120.0);
    }
    panic!("the control {name} never came wholly into view");
}

/// The page's rows for the built-in Very High preset on a computer with this card of 24 GB and
/// this display, with the person's `changes` as names with their values.
fn with_very_high(
    (maker, name): (CardMaker, &str),
    (width, height): (u32, u32),
    changes: &[(&str, &str)],
) -> GraphicsSettings {
    let list = screens::built_in();
    let preset = list
        .presets
        .iter()
        .find(|preset| preset.id == "very-high")
        .expect("the Very High preset");
    let computer = Computer {
        card: Some(Card {
            name: name.into(),
            maker: Some(maker),
            video_memory: Some(24 << 30),
        }),
        ram: Some(64 << 30),
        threads: Some(24),
        display: Some(Size { width, height }),
    };
    rows_of(Some(preset), &computer, changes)
}

/// The page's rows with no preset chosen: larp's defaults and the person's `changes`.
fn without_preset(changes: &[(&str, &str)]) -> GraphicsSettings {
    rows_of(None, &Computer::default(), changes)
}

fn rows_of(
    preset: Option<&Preset>,
    computer: &Computer,
    changes: &[(&str, &str)],
) -> GraphicsSettings {
    let changes = changes
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let own = sixstar::engine::launch::graphics::own_defaults(None, Path::new(""));
    GraphicsSettings::from_engine(
        &preset_graphics(
            Overrides::strict(),
            preset.map(PresetRef::Listed),
            computer,
            &changes,
            &own,
        ),
        false,
        &changes,
    )
}

/// The Graphics page's screen for the built-in Very High preset on an AMD card at 1440p with the
/// person's `changes`: a changed picker, slider and switch when the frame carries all three.
fn changed_frame(changes: &[(&str, &str)]) -> Screen {
    let mut screen = screens::settings(Section::Graphics);
    *screen.more.graphics = with_very_high(
        (CardMaker::Amd, "Radeon RX 7900 XTX"),
        (2560, 1440),
        changes,
    );
    screen.more.graphics.changed = !changes.is_empty();
    screen
}

/// A changed picker (Window mode), slider (Frame-rate cap) and switch (Stretch to the window)
/// under each other, beside unchanged rows.
fn three_changes() -> Screen {
    changed_frame(&[
        ("LARP_DISPLAY_MODE", "windowed"),
        ("LARP_FRAME_RATE", "40"),
        ("stretch", "1"),
    ])
}

/// W7-b: the view for a fixture list holds all 158 options in larp's F10 order, under larp's
/// headings, with each row's control, source tip, next-start mark and changed value.
#[test]
fn the_view_holds_all_options_in_larps_order_with_controls_and_sources() {
    let settings = screens::graphics();
    let rows = &settings.rows;
    let options: Vec<&GraphicsRow> = rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Option)
        .collect();
    assert_eq!(options.len(), 158);
    assert!(
        options.iter().all(|row| row.name != "profile"),
        "the profile comes with the key bindings"
    );
    assert_eq!(
        options.first().map(|row| row.label.as_str()),
        Some("Console")
    );
    assert_eq!(
        options.last().map(|row| row.label.as_str()),
        Some("Water tessellation")
    );
    let headings: Vec<&str> = rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Heading)
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(headings.first().copied(), Some("DISPLAY - OUTPUT"));
    assert_eq!(headings.get(1).copied(), Some("DISPLAY - PICTURE"));
    assert_eq!(headings.last().copied(), Some("WATER AND VOLUMETRICS"));
    let untested: Vec<&str> = rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Heading && row.tip == "Untested by larp")
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(untested.len(), 4, "{untested:?}");
    let next_start: Vec<&str> = options
        .iter()
        .filter(|row| row.next_start)
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(next_start.len(), 29);
    assert!(next_start.contains(&"Console"));
    assert!(next_start.contains(&"HDR10 output"));
    assert!(next_start.contains(&"Tinted see-through shadows"));
    assert!(next_start.contains(&"Long shadows"));
    assert!(next_start.contains(&"Particle shadows"));
    assert!(!next_start.contains(&"Window mode"));
    assert!(
        options
            .iter()
            .any(|row| row.control == GraphicsControl::Switch)
    );
    assert!(
        options
            .iter()
            .any(|row| row.control == GraphicsControl::Picker)
    );
    assert!(
        options
            .iter()
            .any(|row| row.control == GraphicsControl::Slider)
    );
    for row in rows {
        match row.kind {
            GraphicsKind::Option => {
                assert!(row.source.is_some(), "{row:?}");
                let default = row.source == Some(Source::Default);
                assert_eq!(row.source_tip.is_empty(), default, "{row:?}");
                assert!(
                    row.tip.is_empty() || row.description.starts_with(&row.tip),
                    "the description starts with what it does: {row:?}"
                );
                assert!(
                    row.description.is_empty() == (row.tip.is_empty() && default),
                    "the description holds a sentence or a source: {row:?}"
                );
                assert!(!row.tip.contains("larp's default"), "{row:?}");
            }
            GraphicsKind::Custom => {
                assert!(row.source.is_some(), "{row:?}");
                assert!(!row.tip.is_empty() && !row.source_tip.is_empty(), "{row:?}");
            }
            GraphicsKind::Heading | GraphicsKind::CustomAdd => {
                assert!(row.source.is_none(), "{row:?}");
            }
        }
    }

    // A changed row: the person's value, theirs, beside the preset's.
    let rate = option(rows, "Frame-rate cap");
    assert_eq!(rate.name, "LARP_FRAME_RATE");
    assert_eq!(rate.value, "75");
    assert_eq!(rate.source, Some(Source::Person));
    assert!(rate.changed);
    assert!(
        rate.undo,
        "the person's single change shows the undo button"
    );
    assert!(rate.choices.iter().any(|choice| choice == "75"));
    assert!(rate.tip.is_empty(), "no sentence of its own: {}", rate.tip);
    assert_eq!(rate.source_tip, "Yours. Preset: 60.");
    assert_eq!(rate.description, "Yours. Preset: 60.");

    // A row the preset does not set shows larp's default.
    let vignette = option(rows, "Vignette");
    assert_eq!(vignette.source, Some(Source::Default));
    assert_eq!(vignette.tip, "Dark corners and edges of the picture.");
    assert!(
        vignette.source_tip.is_empty(),
        "a default has no source tip"
    );
    assert_eq!(
        vignette.description,
        "Dark corners and edges of the picture. larp's default."
    );
    assert!(!vignette.changed && !vignette.undo);

    // The row the Proton page's HDR switch owns: its value, no control, a way there.
    let hdr = option(rows, "HDR10 output");
    assert!(hdr.proton);
    assert!(!hdr.undo, "the Proton page's row shows no undo button");
    assert_eq!(hdr.control, GraphicsControl::None);
    assert_eq!(hdr.source, Some(Source::Proton));
    assert_eq!(hdr.value, "off");
    assert_eq!(hdr.tip, "Needs a screen in HDR mode.");
    assert_eq!(hdr.source_tip, "Set in Settings > Proton.");
    assert_eq!(
        hdr.description,
        "Needs a screen in HDR mode. Set in Settings > Proton."
    );
    assert!(hdr.next_start);
}

/// W7-b, W7-d: a signed list's conditional values show for the card and the display, and a change
/// the table cannot use shows P4 beside its row without hiding the preset's value.
#[test]
fn preset_values_follow_the_card_and_display_and_an_unusable_change_keeps_them() {
    let settings = with_very_high(
        (CardMaker::Nvidia, "GeForce RTX 4090"),
        (3840, 2160),
        &[("LARP_RESOLUTION", "1x1")],
    );
    let rows = &settings.rows;
    let resolution = option(rows, "Resolution");
    assert_eq!(resolution.value, "3840x2160");
    assert_eq!(resolution.source, Some(Source::Measured));
    assert_eq!(
        resolution.problem.as_deref(),
        Some("Your change to Resolution isn't supported in this version.")
    );
    let upscaler = option(rows, "Upscaler");
    assert_eq!(upscaler.value, "dlss");
    assert_eq!(upscaler.source, Some(Source::Larp));
}

/// W7-b: with no preset and no change, every row shows SixStar's own default where the start
/// gives one, and larp's default as default everywhere else.
#[test]
fn with_no_preset_and_no_change_rows_show_larps_default_as_default() {
    let settings = without_preset(&[]);
    let rows = &settings.rows;
    assert_eq!(
        rows.iter()
            .filter(|row| row.kind == GraphicsKind::Option)
            .count(),
        158
    );
    assert!(
        rows.iter().all(|row| !row.undo),
        "an undo button where nothing is changed"
    );
    let rate = option(rows, "Frame-rate cap");
    assert_eq!(rate.source, Some(Source::Sixstar));
    assert_eq!(rate.value, "60");
    assert!(!rate.changed);
    assert!(rate.tip.is_empty(), "no sentence of its own: {}", rate.tip);
    assert_eq!(rate.source_tip, "SixStar's default.");
    assert_eq!(rate.description, "SixStar's default.");
    let stretch = option(rows, "Stretch to the window");
    assert_eq!(stretch.source, Some(Source::Default));
    assert_eq!(stretch.value, "0");
    assert_eq!(
        stretch.tip,
        "Fills the window, whatever shape the picture has."
    );
    assert!(stretch.source_tip.is_empty(), "a default has no source tip");
    assert_eq!(
        stretch.description,
        "Fills the window, whatever shape the picture has. larp's default."
    );
    let sharpening = option(rows, "Upscaler sharpening");
    assert_eq!(sharpening.source, Some(Source::Default));
    assert_eq!(sharpening.value, "0.2");
    assert!(!sharpening.next_start);
    assert_eq!(
        sharpening.description,
        "Sharpens the enlarged picture. larp's default."
    );
    let console = option(rows, "Console");
    assert_eq!(console.source, Some(Source::Default));
    assert_eq!(console.value, "series-x");
    assert_eq!(console.tip, "");
    assert_eq!(console.source_tip, "");
    assert_eq!(console.description, "");
    let hdr = option(rows, "HDR10 output");
    assert_eq!(hdr.source, Some(Source::Proton));
    assert_eq!(hdr.value, "off");
    assert_eq!(hdr.tip, "Needs a screen in HDR mode.");
    assert_eq!(hdr.source_tip, "Set in Settings > Proton.");
    // A row larp's default sets, with no sentence of its own, says nothing in a tip.
    let tessellation = option(rows, "Water tessellation");
    assert_eq!(tessellation.source, Some(Source::Default));
    assert!(
        tessellation.tip.is_empty(),
        "a sentence-less row at larp's default has no tip: {}",
        tessellation.tip
    );
    assert_eq!(tessellation.source_tip, "");
    assert_eq!(tessellation.description, "");
    // A changed row without a sentence of its own shows its source alone; with a sentence its
    // tip holds what it does and the description holds both.
    let changed = without_preset(&[("water_quality", "ultra")]);
    let water = option(&changed.rows, "Water quality");
    assert_eq!(water.source, Some(Source::Person));
    assert_eq!(water.tip, "");
    assert_eq!(water.source_tip, "Yours.");
    assert_eq!(water.description, "Yours.");
    let film = option(&changed.rows, "Vignette");
    assert_eq!(film.tip, "Dark corners and edges of the picture.");
    assert_eq!(film.source_tip, "");
    assert_eq!(
        film.description,
        "Dark corners and edges of the picture. larp's default."
    );
}

/// W7-b, W7-f: the page draws its preset title, its group chips and the first rows of larp's
/// list, and keeps its pictures at each size.
#[test]
fn the_page_shows_the_card_and_the_display_output_rows() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("graphics-top-{what}.ppm")));
        // The star keeps its tip, clear of the line under the preset's name.
        let star = opened
            .nodes()
            .into_iter()
            .find(|node| node.role == AccessibleRole::Image && node.name == "Recommended")
            .expect("the star badge");
        opened.headless.point_at(star.edges.centre());
        opened.settle();
        let tip = opened.saying("Recommended for your");
        let line = opened
            .text("1440p on a 16:9 screen of 1440p or more, full textures.")
            .edges;
        assert!(
            !tip.edges.overlaps(line),
            "{what}: the star's tip {tip:?} covers the line {line:?}"
        );
        let heading = opened.text("SETTINGS").edges;
        assert!(
            !tip.edges.overlaps(heading),
            "{what}: the star's tip {tip:?} covers the page title {heading:?}"
        );
        assert!(!tip.is_cut && !tip.is_clipped, "{what}: {tip:?}");
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        for words in [
            "Very High",
            "1440p on a 16:9 screen of 1440p or more, full textures.",
            "Display",
            "DISPLAY - OUTPUT",
            "Console",
            "series-x",
            "Window mode",
            "borderless",
            "Resolution",
            "2560x1440",
            "Frame-rate cap",
            "75",
        ] {
            assert!(
                opened.words().iter().any(|word| word == words),
                "{what}: no {words:?} in {:?}",
                opened.words()
            );
        }
        assert_eq!(opened.text("DISPLAY - OUTPUT").color, [0xFD, 0x8A, 0xB4]);
        assert_eq!(opened.text("75").color, [0xFD, 0x8A, 0xB4]);
        assert_eq!(opened.text("Console").color, [0xF9; 3]);
        // The rows stand one line high.
        let console = opened.text("Console").edges.top;
        let window_mode = opened.text("Window mode").edges.top;
        let one_line = if height == 560 { 30.0 } else { 32.0 };
        assert!(
            (window_mode - console - one_line).abs() <= 0.5,
            "{what}: the Console row is {} high, not {one_line}",
            window_mode - console
        );
        // The preset title carries its pink line under it.
        let mut line_row = None;
        for y in 0..usize::from(height) {
            let mut pink = 0;
            for x in 0..usize::from(width) {
                let [r, g, b] = picture.pixel(x, y);
                if r > 200 && r > g.saturating_add(60) && b > g.saturating_add(30) {
                    pink += 1;
                }
            }
            if pink > 100 {
                line_row = Some(y);
                break;
            }
        }
        assert!(
            line_row.is_some(),
            "{what}: no pink line under the preset title"
        );
        scroll_until(&opened, "Window mode");
        opened.settle();
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-changed-{what}.ppm")));
        opened.assert_tidy_in_view(&what);
    }
    opened.headless.resize(2560, 1440);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let picture = opened.headless.picture(2560, 1440);
    picture.write(&pictures().join("graphics-top-2560x1440.ppm"));
    assert!(opened.words().iter().any(|word| word == "DISPLAY - OUTPUT"));
    opened.assert_tidy_in_view("2560x1440");
}

/// W7-b, W7-c: the switch of a row flips by a click anywhere on its row and by Space or Enter.
#[test]
fn a_switch_row_flips_by_click_space_and_enter() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    scroll_until(&opened, "Stretch to the window");
    let label = opened.text("Stretch to the window").edges.centre();
    opened.headless.click(label);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("stretch".into(), "1".into())]
    );
    opened.clear_focus();
    opened.tab_to("Stretch to the window");
    for key in [Key::Space, Key::Return] {
        opened.headless.press(key);
        assert_eq!(
            opened.events(),
            [Event::SetGraphics("stretch".into(), "1".into())],
            "{key:?}"
        );
    }
    let control = opened.control("Stretch to the window");
    assert_eq!(control.role, AccessibleRole::Switch);
    assert_eq!(control.checked, Some(false));
}

/// W7-c: a picker steps by its arrows, by keyboard Left and Right, and stops at its ends.
#[test]
fn a_picker_steps_by_its_arrows_and_left_and_right() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    let console = opened.control("Console");
    assert_eq!(console.role, AccessibleRole::Combobox);
    assert_eq!(console.value, "series-x");
    let edges = console.edges;
    // The right arrow at the right end of the picker.
    opened
        .headless
        .click((edges.right - 14.0, edges.centre().1));
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("--console".into(), "series-s".into())]
    );
    // The left arrow at the first choice leads nowhere.
    opened.headless.click((edges.left + 14.0, edges.centre().1));
    assert_eq!(opened.events(), [], "left arrow at the first choice");

    // At the last choice the right arrow leads nowhere, and the left steps back.
    let mut screen = screens::settings(Section::Graphics);
    let row = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.name == "--console")
        .expect("the console row");
    row.value = "series-s".into();
    row.chosen = row
        .choices
        .iter()
        .position(|choice| choice == "series-s")
        .expect("series-s");
    opened.display(&screen);
    let edges = opened.control("Console").edges;
    opened
        .headless
        .click((edges.right - 14.0, edges.centre().1));
    assert_eq!(opened.events(), [], "right arrow at the last choice");
    opened.headless.click((edges.left + 14.0, edges.centre().1));
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("--console".into(), "series-x".into())]
    );

    // Left and Right keys on the focused picker, stepping only where a choice lies.
    let at_first = screens::settings(Section::Graphics);
    opened.display(&at_first);
    opened.clear_focus();
    opened.tab_to("Console");
    opened.headless.press(Key::RightArrow);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("--console".into(), "series-s".into())]
    );
    opened.display(&screen);
    opened.clear_focus();
    opened.tab_to("Console");
    opened.headless.press(Key::RightArrow);
    assert_eq!(opened.events(), [], "Right at the last choice");
    opened.headless.press(Key::LeftArrow);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("--console".into(), "series-x".into())]
    );
    opened.display(&at_first);
    opened.clear_focus();
    opened.tab_to("Console");
    opened.headless.press(Key::LeftArrow);
    assert_eq!(opened.events(), [], "Left at the first choice");
}

/// W7-c: the slider moves through larp's stops only, by Left and Right and by the pointer.
#[test]
fn a_slider_moves_through_larps_stops_by_key_and_pointer() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    let slider = opened.control("Frame-rate cap");
    assert_eq!(slider.role, AccessibleRole::Slider);
    assert_eq!(slider.value, "75");
    opened.tab_to("Frame-rate cap");
    opened.headless.press(Key::LeftArrow);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("LARP_FRAME_RATE".into(), "60".into())]
    );
    opened.headless.press(Key::RightArrow);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics(
            "LARP_FRAME_RATE".into(),
            "default".into()
        )]
    );
    // The pointer snaps to the nearest stop: at the track's left end it is the first.
    let edges = opened.control("Frame-rate cap").edges;
    opened.headless.click((edges.left + 2.0, edges.centre().1));
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("LARP_FRAME_RATE".into(), "15".into())]
    );
}

/// W7-c: the wheel over a picker or a slider scrolls the page and changes no value.
#[test]
fn the_wheel_over_a_picker_or_slider_scrolls_and_changes_nothing() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    for name in ["Console", "Frame-rate cap"] {
        opened.display(&screens::found());
        opened.display(&screens::settings(Section::Graphics));
        opened.settle();
        let centre = opened.control(name).edges.centre();
        opened.headless.scroll(centre, -400.0);
        assert_eq!(opened.events(), [], "{name}");
        assert!(
            !opened.words().iter().any(|word| word == "Console"),
            "{name}: the page did not scroll"
        );
    }
}

/// W7-c, W7-f, graphics.md: Tab goes row by row, then the row's undo button when it has one,
/// brings each focused stop into view with its ring, and Left and Right do not leave the row.
#[test]
fn tab_goes_row_by_row_and_keeps_the_focused_row_in_view() {
    let screen = screens::settings(Section::Graphics);
    let stops: Vec<(String, String)> = screen
        .more
        .graphics
        .rows
        .iter()
        .filter(|row| {
            row.kind == GraphicsKind::Option
                && (row.control != GraphicsControl::None || row.proton || row.undo)
        })
        .flat_map(|row| {
            let mut stops: Vec<(String, String)> = Vec::new();
            if row.proton {
                stops.push((row.label.clone(), "Open Proton".to_owned()));
            } else if row.control != GraphicsControl::None {
                stops.push((row.label.clone(), row.label.clone()));
            }
            if row.undo {
                stops.push((row.label.clone(), format!("Put back {}", row.label)));
            }
            stops
        })
        .collect();
    assert!(stops.len() > 100, "{stops:?}");
    let opened = Opened::new(&screen, SIZES[0]);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let without = opened.headless.picture(1000, 680);
    opened.tab_to("Previous preset");
    for next in [
        "Next preset",
        "Save as new preset",
        "Import settings",
        "Export settings",
        "Reset to recommended",
        // The one stop of the row of groups, whose arrows go through the others.
        "Display",
    ] {
        opened.headless.press(Key::Tab);
        assert_eq!(opened.focused().as_deref(), Some(next));
    }
    opened.headless.press(Key::Tab);
    for (index, (label, control_name)) in stops.iter().take(15).enumerate() {
        assert_eq!(
            opened.focused().as_deref(),
            Some(control_name.as_str()),
            "{index} {label}"
        );
        let control = opened.control(control_name).edges;
        let list = list_box(&opened);
        assert!(
            list.left <= control.left && control.right <= list.right,
            "{label}: {control:?} outside {list:?}"
        );
        assert!(
            list.top <= control.top && control.bottom <= list.bottom,
            "{label}: {control:?} outside {list:?}"
        );
        if index == 0 {
            let with = opened.headless.picture(1000, 680);
            let ring = with
                .difference_beside(&without, opened.tip())
                .expect("the ring");
            let room = Edges {
                left: control.left - 6.0,
                top: control.top - 6.0,
                right: control.right + 6.0,
                bottom: control.bottom + 6.0,
            };
            assert!(room.contains(ring), "{ring:?} around {control:?}");
        }
        // This row was out of view, and made only when the keyboard went there: the arrow keys
        // change it, not the row the keyboard came from.
        if control_name == "HDR paper white (nits)" {
            opened.headless.press(Key::RightArrow);
            assert_eq!(
                opened.events(),
                [Event::SetGraphics(
                    "LARP_HDR_PAPER_WHITE".into(),
                    "160".into()
                )]
            );
        }
        opened.headless.press(Key::Tab);
    }
}

/// Whether the two pictures differ at any pixel of `area`.
fn differs_inside(
    one: &crate::common::Picture,
    other: &crate::common::Picture,
    area: Edges,
) -> bool {
    let left = area.left.max(0.0) as usize;
    let top = area.top.max(0.0) as usize;
    let right = (area.right.ceil() as usize).min(one.width);
    let bottom = (area.bottom.ceil() as usize).min(one.height);
    (top..bottom).any(|y| (left..right).any(|x| one.pixel(x, y) != other.pixel(x, y)))
}

/// The box around `area` grown by `room` on every side.
fn around(area: Edges, room: f32) -> Edges {
    Edges {
        left: area.left - room,
        top: area.top - room,
        right: area.right + room,
        bottom: area.bottom + room,
    }
}

/// The part of `picture` inside `area`, clipped to the picture.
fn cropped(picture: &crate::common::Picture, area: Edges) -> crate::common::Picture {
    let left = area.left.max(0.0) as usize;
    let top = area.top.max(0.0) as usize;
    let right = (area.right.ceil() as usize).min(picture.width);
    let bottom = (area.bottom.ceil() as usize).min(picture.height);
    let mut pixels = Vec::with_capacity((right - left) * (bottom - top));
    for y in top..bottom {
        for x in left..right {
            let [r, g, b] = picture.pixel(x, y);
            pixels.push(slint::Rgba8Pixel { r, g, b, a: 255 });
        }
    }
    crate::common::Picture::from_rgba(right - left, bottom - top, &pixels)
}

/// First and last columns and rows inside `area` that hold a pixel of the pink arrow.
fn pink_box(picture: &crate::common::Picture, area: Edges) -> [f32; 4] {
    let left = area.left.max(0.0) as usize;
    let top = area.top.max(0.0) as usize;
    let right = (area.right.ceil() as usize).min(picture.width);
    let bottom = (area.bottom.ceil() as usize).min(picture.height);
    let (mut first_x, mut last_x) = (usize::MAX, 0);
    let (mut first_y, mut last_y) = (usize::MAX, 0);
    for y in top..bottom {
        for x in left..right {
            let [r, g, b] = picture.pixel(x, y);
            if r > 160 && b > 130 && r > g + 40 {
                first_x = first_x.min(x);
                last_x = last_x.max(x);
                first_y = first_y.min(y);
                last_y = last_y.max(y);
            }
        }
    }
    assert!(first_x != usize::MAX, "no pink arrow pixel inside {area:?}");
    [
        first_x as f32,
        first_y as f32,
        last_x as f32 + 1.0,
        last_y as f32 + 1.0,
    ]
}

/// Holds the pointer's button down at a point.
fn press_at(opened: &Opened, (x, y): (f32, f32)) {
    opened.headless.point_at((x, y));
    opened
        .window
        .window()
        .dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
}

/// Lets the pointer's button go away from every control, which presses none.
fn release_elsewhere(opened: &Opened) {
    opened.headless.point_at((1.0, 1.0));
    opened
        .window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(1.0, 1.0),
            button: PointerEventButton::Left,
        });
    opened.settle();
}

/// graphics.md: a changed picker, slider and switch each show an undo button in one column just
/// left of where the pickers and sliders begin, unchanged rows show none, and every row keeps
/// its room when changes come and go; pictures of the state at both sizes.
#[test]
fn undo_buttons_share_one_column_left_of_the_controls_and_keep_every_row_in_place() {
    const ROWS: [&str; 6] = [
        "Console",
        "Window mode",
        "Resolution",
        "Frame-rate cap",
        "Sync interval",
        "Stretch to the window",
    ];
    let opened = Opened::new(&three_changes(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&three_changes());
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.text("Very High");
        let picker_undo = opened.control("Put back Window mode").edges;
        let slider_undo = opened.control("Put back Frame-rate cap").edges;
        let switch_undo = opened.control("Put back Stretch to the window").edges;
        for (one, other) in [(picker_undo, slider_undo), (picker_undo, switch_undo)] {
            assert_eq!(
                (one.left, one.right),
                (other.left, other.right),
                "{what}: undo buttons out of one column"
            );
        }
        assert!(
            ((picker_undo.right - picker_undo.left) - 32.0).abs() <= 0.5,
            "{what}: undo button {picker_undo:?}"
        );
        let picker = opened.control("Window mode").edges;
        let slider = opened.control("Frame-rate cap").edges;
        let control_left = picker.left.min(slider.left);
        assert!(
            (control_left - picker_undo.right).abs() <= 0.5,
            "{what}: undo column ends at {} while the controls begin at {control_left}",
            picker_undo.right
        );
        assert!(
            slider_undo.right <= slider.left && picker_undo.right <= picker.left,
            "{what}: an undo button covers a control"
        );
        for name in ["Console", "Resolution", "Sync interval"] {
            assert!(
                opened
                    .controls()
                    .iter()
                    .all(|control| control.name != format!("Put back {name}")),
                "{what}: an undo button on unchanged {name}"
            );
        }
        let list = list_box(&opened);
        for text in &ROWS {
            let edges = opened.text(text).edges;
            assert!(
                list.contains(edges),
                "{what}: {text} at {edges:?} outside {list:?}"
            );
        }
        for undo in [picker_undo, slider_undo, switch_undo] {
            assert!(
                list.contains(undo),
                "{what}: undo button at {undo:?} outside {list:?}"
            );
        }
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-row-undo-changed-{what}.ppm")));

        // The rows stand in the same places when the changes go back: every row's room was kept
        // free, so nothing moves or wraps anew.
        let labels: Vec<Edges> = ROWS.iter().map(|text| opened.text(text).edges).collect();
        let controls: Vec<Edges> = ROWS
            .iter()
            .map(|control| opened.control(control).edges)
            .collect();
        opened.display(&changed_frame(&[]));
        opened.settle();
        for (text, before) in ROWS.iter().zip(&labels) {
            let after = opened.text(text).edges;
            assert!(
                (after.left - before.left).abs() <= 0.5 && (after.top - before.top).abs() <= 0.5,
                "{what}: {text} moved from {before:?} to {after:?}"
            );
        }
        for (control, before) in ROWS.iter().zip(&controls) {
            let after = opened.control(control).edges;
            assert!(
                (after.left - before.left).abs() <= 0.5 && (after.top - before.top).abs() <= 0.5,
                "{what}: control {control} moved from {before:?} to {after:?}"
            );
        }
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| !control.name.starts_with("Put back ")),
            "{what}: an undo button with no change"
        );
        // A single change adds no mark to the preset's name: it shows as on main.
        opened.text("Very High");
    }
}

/// graphics.md: the undo button's arrow is a 16 by 12 pixel undo sign at the 100, 125 and 150
/// percent interface sizes, centered in the button; a picture of the button alone at each.
#[test]
fn the_undo_arrow_stands_on_the_pixel_grid_at_100_125_and_150_percent() {
    let opened = Opened::new(&three_changes(), SIZES[0]);
    for index in [2usize, 4, 5] {
        let percent = INTERFACE_SIZES[index];
        let what = format!("interface {percent}%");
        let factor = f32::from(percent) / 100.0;
        opened.display(&three_changes());
        opened.headless.resize(1000, 680);
        opened.settle();
        let mut sized = three_changes();
        sized.more.window.interface_size = index;
        opened.display(&sized);
        opened.headless.point_at((0.0, 0.0));
        opened.clear_focus();
        opened.settle();
        let undo = opened.control("Put back Frame-rate cap");
        let button_width = 32.0 * factor;
        assert!(
            ((undo.edges.right - undo.edges.left) - button_width).abs() <= 0.5,
            "{what}: undo button {:?}",
            undo.edges
        );
        let (width, height) = (
            (1000.0 * factor).round() as u16,
            (680.0 * factor).round() as u16,
        );
        let picture = opened.headless.picture(width, height);
        let ink = pink_box(&picture, undo.edges);
        let (across, down) = (ink[2] - ink[0], ink[3] - ink[1]);
        let (want_across, want_down) = (16.0 * factor, 12.0 * factor);
        assert!(
            (across - want_across).abs() <= 2.0 && (down - want_down).abs() <= 2.0,
            "{what}: the arrow's ink is {across} by {down}"
        );
        let centre = (f32::midpoint(ink[0], ink[2]), f32::midpoint(ink[1], ink[3]));
        let want = undo.edges.centre();
        assert!(
            (centre.0 - want.0).abs() <= 1.5 && (centre.1 - want.1).abs() <= 1.5,
            "{what}: the arrow's ink stands at {centre:?}, the button at {want:?}"
        );
        cropped(&picture, around(undo.edges, 12.0 * factor))
            .write(&pictures().join(format!("graphics-row-undo-button-{percent}.ppm")));
    }
}

/// graphics.md: the undo button lights up under the pointer and the keyboard, Enter, Space, a
/// click and a screen reader put back that row and no other, the keyboard stands on the row's
/// control, and a locked page dims it and turns it off; pictures of the pointer, the keyboard
/// and the row after the click at both sizes.
#[test]
fn an_undo_button_lights_up_and_puts_back_only_its_row() {
    let opened = Opened::new(&three_changes(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&three_changes());
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let undo = opened.control("Put back Frame-rate cap");
        assert_eq!(undo.role, AccessibleRole::Button, "{what}");
        assert!(undo.enabled, "{what}");
        let rest = opened.headless.picture(width, height);

        // The pointer on the undo button: its round ground lights up.
        opened.headless.point_at(undo.edges.centre());
        opened.settle();
        let pointed = opened.headless.picture(width, height);
        assert!(
            differs_inside(&rest, &pointed, undo.edges),
            "{what}: no look under the pointer"
        );
        pointed.write(&pictures().join(format!("graphics-row-undo-pointer-{what}.ppm")));

        // Held down, the ground darkens as a picker's chevron does under its own.
        press_at(&opened, undo.edges.centre());
        opened.settle();
        let pressed = opened.headless.picture(width, height);
        assert!(
            differs_inside(&pointed, &pressed, undo.edges),
            "{what}: no pressed look on the undo button"
        );
        release_elsewhere(&opened);
        assert_eq!(
            opened.events(),
            [],
            "{what}: a press let go elsewhere pressed the undo button"
        );

        // A click: its row's change goes, the row holds the preset's value again, and the
        // keyboard stands on the row's own control without a ring; the picture of that row.
        let after = changed_frame(&[("LARP_DISPLAY_MODE", "windowed"), ("stretch", "1")]);
        opened.events();
        opened.headless.click(undo.edges.centre());
        assert_eq!(
            opened.events(),
            [Event::UndoGraphics("LARP_FRAME_RATE".into())],
            "{what}: click"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: keyboard after a click"
        );
        opened.display(&after);
        opened.settle();
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: keyboard after the row went back"
        );
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| control.name != "Put back Frame-rate cap"),
            "{what}: the undo button stayed"
        );
        assert!(
            opened.words().iter().all(|word| word != "40"),
            "{what}: the changed value stayed"
        );
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-row-undo-after-{what}.ppm")));

        // The keyboard on it: a ring around it, and the arrow keys change nothing.
        opened.display(&three_changes());
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.tab_to("Put back Frame-rate cap");
        opened.settle();
        assert_eq!(
            opened.focused().as_deref(),
            Some("Put back Frame-rate cap"),
            "{what}"
        );
        for key in [Key::LeftArrow, Key::RightArrow] {
            opened.headless.press(key);
            assert_eq!(opened.events(), [], "{what}: {key:?} on the undo button");
        }
        let keyed = opened.headless.picture(width, height);
        assert!(
            differs_inside(&rest, &keyed, around(undo.edges, 6.0)),
            "{what}: no ring on the undo button"
        );
        keyed.write(&pictures().join(format!("graphics-row-undo-keyboard-{what}.ppm")));

        // Enter on it does the same, with the ring back on the row's own control.
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::UndoGraphics("LARP_FRAME_RATE".into())],
            "{what}: Enter"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: keyboard after Enter"
        );
        opened.display(&after);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: keyboard after Enter's row went back"
        );

        // A click on another row's undo button reports that row's name and puts the keyboard on
        // the row's own control.
        opened.events();
        let stretch = opened.control("Put back Stretch to the window");
        opened.headless.click(stretch.edges.centre());
        assert_eq!(
            opened.events(),
            [Event::UndoGraphics("stretch".into())],
            "{what}: click"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Stretch to the window"),
            "{what}: keyboard after a click"
        );

        // Space on the picker's undo button reports it too.
        opened.display(&three_changes());
        opened.clear_focus();
        opened.tab_to("Put back Window mode");
        opened.headless.press(Key::Space);
        assert_eq!(
            opened.events(),
            [Event::UndoGraphics("LARP_DISPLAY_MODE".into())],
            "{what}: Space"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Window mode"),
            "{what}: keyboard after Space"
        );

        // A changed switch row still flips by a click on its words.
        opened.display(&three_changes());
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.events();
        let label = opened.text("Stretch to the window").edges.centre();
        opened.headless.click(label);
        assert_eq!(
            opened.events(),
            [Event::SetGraphics("stretch".into(), "0".into())],
            "{what}: a click on the words of a changed switch row"
        );

        // Tab reaches the undo button right after the row's control and Shift+Tab goes back.
        opened.display(&three_changes());
        opened.clear_focus();
        opened.tab_to("Frame-rate cap");
        opened.headless.press(Key::Tab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Put back Frame-rate cap"),
            "{what}: Tab after the slider"
        );
        opened.headless.press(Key::Tab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Background FPS"),
            "{what}: Tab after the undo button"
        );
        opened.headless.press(Key::Backtab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Put back Frame-rate cap"),
            "{what}: Shift+Tab back to the undo button"
        );
        opened.headless.press(Key::Backtab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: Shift+Tab back to the slider"
        );
        opened.headless.press(Key::Backtab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Resolution"),
            "{what}: Shift+Tab to the row before"
        );

        // A screen reader presses it too.
        opened.events();
        opened.invoke("Put back Stretch to the window");
        assert_eq!(
            opened.events(),
            [Event::UndoGraphics("stretch".into())],
            "{what}: screen reader"
        );

        // While the page is locked it is dimmed and does nothing, and Tab goes over it.
        let mut locked = three_changes();
        locked.more.graphics.locked = true;
        opened.display(&locked);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let locked_undo = opened.control("Put back Frame-rate cap");
        assert!(!locked_undo.enabled, "{what}: enabled while locked");
        opened.headless.click(locked_undo.edges.centre());
        opened.invoke("Put back Frame-rate cap");
        assert_eq!(opened.events(), [], "{what}: a locked undo button acted");
        // A locked undo button on a switch row neither acts nor lets the click flip the switch.
        let locked_switch_undo = opened.control("Put back Stretch to the window");
        assert!(
            !locked_switch_undo.enabled,
            "{what}: switch undo enabled while locked"
        );
        opened.headless.click(locked_switch_undo.edges.centre());
        assert_eq!(
            opened.events(),
            [],
            "{what}: a locked undo button on a switch row acted or flipped it"
        );
        opened.clear_focus();
        opened.tab_to("Frame-rate cap");
        opened.headless.press(Key::Tab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Background FPS"),
            "{what}: Tab over the locked undo button"
        );
        let locked_picture = opened.headless.picture(width, height);
        assert!(
            differs_inside(&rest, &locked_picture, undo.edges),
            "{what}: the undo button was not dimmed while the page is locked"
        );
    }
}

/// graphics.md: a changed row far down the list scrolls into view with its undo button when Tab
/// reaches it, and Shift+Tab goes back to the row's control.
#[test]
fn an_undo_button_far_down_the_list_comes_into_view_with_the_keyboard() {
    let opened = Opened::new(&changed_frame(&[("LARP_HDR_PAPER_WHITE", "203")]), SIZES[1]);
    opened.clear_focus();
    opened.tab_to("Put back HDR paper white (nits)");
    opened.settle();
    assert_eq!(
        opened.focused().as_deref(),
        Some("Put back HDR paper white (nits)")
    );
    let list = list_box(&opened);
    let undo = opened.control("Put back HDR paper white (nits)").edges;
    assert!(list.contains(undo), "{undo:?} outside {list:?}");
    opened.headless.press(Key::Backtab);
    assert_eq!(opened.focused().as_deref(), Some("HDR paper white (nits)"));
    let control = opened.control("HDR paper white (nits)").edges;
    assert!(list.contains(control), "{control:?} outside {list:?}");
    opened.headless.press(Key::Tab);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Put back HDR paper white (nits)")
    );
}

/// graphics.md: a row that goes with its undo button (a change whose name the table lacks) hands
/// the keyboard to what `return-to-row` picks, also when the new rows replace the model; pictures
/// of the two row-removal states at both sizes.
#[test]
fn a_removed_row_hands_the_keyboard_to_the_stop_return_to_row_picks() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (case, before_changes, after_changes, gone, remains) in [
        (
            "single",
            &[("future_one", "1")][..],
            &[][..],
            "future_one",
            None,
        ),
        (
            "two",
            &[("future_one", "1"), ("future_two", "2")][..],
            &[("future_two", "2")][..],
            "future_one",
            Some("future_two"),
        ),
    ] {
        let before = changed_frame(before_changes);
        let after = changed_frame(after_changes);
        for (width, height) in SIZES {
            let what = format!("{case} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.display(&before);
            opened.clear_focus();
            opened.settle();
            opened.tab_to(&format!("Put back {gone}"));
            opened.events();
            opened.headless.press(Key::Return);
            assert_eq!(
                opened.events(),
                [Event::UndoGraphics(gone.to_owned())],
                "{what}: Enter on Put back {gone}"
            );
            if let Some(remains) = remains {
                assert_eq!(
                    opened.focused().as_deref(),
                    Some(format!("Put back {remains}").as_str()),
                    "{what}: after the undo of {gone}"
                );
            } else {
                let immediate = opened.focused();
                assert!(immediate.is_some(), "{what}: no control takes the keyboard");
                assert_ne!(
                    immediate.as_deref(),
                    Some(format!("Put back {gone}").as_str()),
                    "{what}: the keyboard stayed on the button that went"
                );
            }
            let expected = opened.focused();
            opened.display(&after);
            opened.settle();
            assert_eq!(
                opened.focused(),
                expected,
                "{what}: the keyboard left return-to-row's pick when the rows were replaced"
            );
            opened
                .headless
                .picture(width, height)
                .write(&pictures().join(format!(
                    "graphics-row-undo-row-gone-{case}-{width}x{height}.ppm"
                )));
            if let Some(remains) = remains {
                opened.headless.press(Key::Backtab);
                let index = after
                    .more
                    .graphics
                    .rows
                    .iter()
                    .position(|row| row.name == remains)
                    .expect("the remaining extra row");
                let row = &after.more.graphics.rows[index];
                let previous = row.prev_focus;
                assert!(previous >= 0, "{what}: no stop before {remains}");
                let expected = if after.more.graphics.rows[previous as usize].proton {
                    "Open Proton".to_owned()
                } else {
                    after.more.graphics.rows[previous as usize].label.clone()
                };
                assert_eq!(
                    opened.focused().as_deref(),
                    Some(expected.as_str()),
                    "{what}: Shift+Tab from {remains} after the row went"
                );
            }
        }
    }
}

/// The launcher takes a moment to bring the new rows. A person who undoes two rows in that moment,
/// or goes back with Shift and Tab, still has the keyboard on a stop once they are there.
#[test]
fn the_keyboard_stays_with_who_is_faster_than_the_new_rows() {
    let both = changed_frame(&[("future_one", "1"), ("future_two", "2")]);
    let first = changed_frame(&[("future_one", "1")]);
    let none = changed_frame(&[]);
    let opened = Opened::new(&both, SIZES[0]);

    // Undone one after the other: the stop before both.
    opened.tab_to("Put back future_one");
    opened.headless.press(Key::Return);
    opened.settle();
    opened.headless.press(Key::Return);
    opened.settle();
    assert_eq!(
        opened.events(),
        [
            Event::UndoGraphics("future_one".into()),
            Event::UndoGraphics("future_two".into())
        ]
    );
    let stop = opened.focused();
    assert!(
        stop.as_ref()
            .is_some_and(|stop| !stop.starts_with("Put back future_")),
        "{stop:?}"
    );
    opened.display(&none);
    assert_eq!(opened.focused(), stop, "after two at once");

    // Back from the one before the row that goes: the keyboard stays where it was moved.
    opened.display(&both);
    opened.clear_focus();
    opened.tab_to("Put back future_two");
    opened.headless.press(Key::Return);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Put back future_one"));
    opened.headless.press(Key::Backtab);
    opened.settle();
    assert_eq!(opened.focused(), stop, "Shift and Tab");
    opened.display(&first);
    assert_eq!(opened.focused(), stop, "pulled back by the new rows");
}

/// graphics.md: an undo button that goes while it has the keyboard hands the keyboard to the row's
/// own control when the new row data arrives, even after a Tab that still saw the old row; pictures
/// of the stale undo focus and the control it lands on at both sizes.
#[test]
fn an_undo_button_that_goes_while_focused_hands_the_keyboard_back() {
    let before = three_changes();
    let after = changed_frame(&[("LARP_DISPLAY_MODE", "windowed"), ("stretch", "1")]);
    let opened = Opened::new(&before, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&before);
        opened.clear_focus();
        opened.settle();
        opened.tab_to("Put back Frame-rate cap");
        opened.events();
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::UndoGraphics("LARP_FRAME_RATE".into())],
            "{what}: Enter on the undo button"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: the keyboard after Enter"
        );
        // Before the new rows arrive, Tab still reads the old row's undo button.
        opened.headless.press(Key::Tab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Put back Frame-rate cap"),
            "{what}: Tab before the new rows"
        );
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-row-undo-waiting-tab-{what}.ppm")));
        opened.display(&after);
        opened.settle();
        assert_eq!(
            opened.focused().as_deref(),
            Some("Frame-rate cap"),
            "{what}: the undo button went while it had the keyboard"
        );
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| control.name != "Put back Frame-rate cap"),
            "{what}: the undo button stayed"
        );
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-row-undo-button-gone-focus-{what}.ppm")));
    }
}

/// graphics.md: the Proton page's rows never show an undo button, whatever their row says.
#[test]
fn a_proton_page_row_never_shows_an_undo_button() {
    let mut screen = three_changes();
    let hdr = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.name == "LARP_HDR")
        .expect("the HDR row");
    assert!(hdr.proton);
    hdr.undo = true;
    hdr.changed = true;
    let opened = Opened::new(&screen, SIZES[0]);
    scroll_until(&opened, "HDR10 output");
    assert!(
        opened
            .controls()
            .iter()
            .all(|control| control.name != "Put back HDR10 output"),
        "an undo button on the Proton page's row"
    );
    assert_eq!(opened.control("Open Proton").role, AccessibleRole::Button);
}

/// W7-b, W7-f, W7-h: the untested groups open with larp's quiet sentence, the Proton page's row
/// shows its value with a way there and no control, the list reaches its last row, and coming
/// back starts at the top; pictures of each at both sizes.
#[test]
fn untested_groups_the_proton_row_and_the_bottom_of_the_list() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screens::found());
        opened.display(&screens::settings(Section::Graphics));
        opened.settle();

        // A heading stands closer to its own rows than to the rows above it.
        scroll_until(&opened, "DISPLAY - PICTURE");
        let heading = opened.text("DISPLAY - PICTURE").edges;
        let above = opened
            .texts()
            .into_iter()
            .filter(|text| {
                text.text != "DISPLAY - PICTURE" && text.edges.bottom <= heading.top + 0.5
            })
            .max_by(|one, other| one.edges.bottom.total_cmp(&other.edges.bottom))
            .expect("the row above the heading");
        let below = opened.text("Gamma").edges;
        assert!(
            heading.top - above.edges.bottom > below.top - heading.bottom,
            "{what}: heading at {heading:?}, above {above:?}, below {below:?}"
        );

        // The Proton page's row: no control, its value, a way there; its tip says what it does
        // and a screen reader hears what it does and its source.
        scroll_until(&opened, "HDR10 output");
        let proton_row = opened.text("HDR10 output").edges;
        opened.headless.point_at(proton_row.centre());
        opened.settle();
        let tip = opened.hover_drawn().tip.expect("the HDR row's tip");
        assert_eq!(tip.words, "Needs a screen in HDR mode.", "{what}");
        assert!(
            opened.nodes().into_iter().any(|node| {
                node.description == "Needs a screen in HDR mode. Set in Settings > Proton."
            }),
            "{what}: the HDR row's description lacks what it does or its source"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        scroll_control_until(&opened, "Open Proton");
        let link = opened.control("Open Proton");
        assert_eq!(link.role, AccessibleRole::Button);
        assert!(
            opened
                .controls()
                .iter()
                .all(|control| control.name != "HDR10 output"),
            "{what}: a control for the Proton page's option"
        );
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("graphics-proton-{what}.ppm")));
        opened.headless.click(link.edges.centre());
        assert_eq!(
            opened.events(),
            [Event::ShowSection(Section::Proton)],
            "{what}: the link to the Proton page"
        );
        opened.assert_tidy_in_view(&format!("proton row at {what}"));

        // The untested groups stand beside larp's mark.
        scroll_until(&opened, "QUALITY");
        scroll_until(&opened, "Untested by larp");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("graphics-untested-{what}.ppm")));
        assert_eq!(opened.text("QUALITY").color, [0xFD, 0x8A, 0xB4]);
        assert_eq!(opened.text("Untested by larp").color, [0xE1, 0xDE, 0xE0]);
        opened.assert_tidy_in_view(&format!("untested at {what}"));

        scroll_until(&opened, "Water tessellation");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("graphics-bottom-{what}.ppm")));
        opened.assert_tidy_in_view(&format!("bottom at {what}"));

        // Coming back to the page starts at its top.
        opened.display(&screens::found());
        opened.display(&screens::settings(Section::Graphics));
        assert!(
            opened.words().iter().any(|word| word == "Console"),
            "{what}"
        );
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word == "Water tessellation"),
            "{what}"
        );
    }
}

/// W7-f: the value column never moves when a value gets longer, and the longest value is whole.
#[test]
fn the_value_column_stays_wide_enough_for_the_longest_value() {
    let mut screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, SIZES[0]);
    scroll_until(&opened, "Texture detail");
    let before = opened.control("Texture detail").edges;
    let row = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.label == "Texture detail")
        .expect("the texture detail row");
    row.value = "2 levels down".into();
    row.chosen = row
        .choices
        .iter()
        .position(|choice| choice == "2 levels down")
        .expect("2 levels down");
    opened.display(&screen);
    scroll_until(&opened, "Texture detail");
    let after = opened.control("Texture detail").edges;
    assert_eq!(
        (before.left, before.right),
        (after.left, after.right),
        "the column moved"
    );
    let value = opened.text("2 levels down");
    assert!(!value.is_cut, "{value:?}");
    assert!(value.edges.right <= after.right + 0.1);
    // Every row control ends at the same right edge; the undo buttons stand in their own column
    // left of the controls, checked by `undo_buttons_share_one_column_left_of_the_controls`.
    let right = after.right;
    for control in opened.controls() {
        if control.role == AccessibleRole::RadioButton
            || control.name == "Reset to recommended"
            || control.name == "Open Proton"
            || control.name.starts_with("Put back ")
            || matches!(
                control.name.as_str(),
                "Previous preset"
                    | "Next preset"
                    | "Save as new preset"
                    | "Import settings"
                    | "Export settings"
            )
        {
            continue;
        }
        assert!(
            (control.edges.right - right).abs() <= 0.5,
            "{} ends at {} not {right}",
            control.name,
            control.edges.right
        );
    }
}

/// W7-e, P7: the reset button on the preset title shows only while something changed, gives one
/// event for the section, and hands the keyboard to its tab when it goes under the keyboard.
#[test]
fn back_to_recommended_on_the_card_is_off_while_nothing_changed() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    let button = opened.control("Reset to recommended");
    assert!(button.enabled);
    opened.headless.click(button.edges.centre());
    assert_eq!(opened.events(), [Event::Recommended(Section::Graphics)]);
    opened.invoke("Reset to recommended");
    assert_eq!(opened.events(), [Event::Recommended(Section::Graphics)]);

    let mut recommended = screens::settings(Section::Graphics);
    recommended.more.graphics.changed = false;
    opened.display(&recommended);
    assert!(
        opened
            .controls()
            .iter()
            .all(|control| control.name != "Reset to recommended"),
        "a reset button while nothing changed"
    );
}

/// W7-e, W7-f: after the reset button goes off under the keyboard, the keyboard moves to the
/// Graphics row in the list of Settings.
#[test]
fn back_to_recommended_hands_the_keyboard_to_its_section() {
    let mut recommended = screens::settings(Section::Graphics);
    recommended.more.graphics.changed = false;
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    opened.tab_to("Reset to recommended");
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::Recommended(Section::Graphics)]);
    opened.display(&recommended);
    assert_eq!(opened.focused().as_deref(), Some("Graphics"));
}

/// W7-f: the page and its controls keep W1-g's contrast at both sizes.
#[test]
fn every_graphics_text_stands_out_from_what_is_behind_it() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    let mut recommended = screens::settings(Section::Graphics);
    recommended.more.graphics.changed = false;
    for screen in [screens::settings(Section::Graphics), recommended] {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(
                    contrast >= 4.5,
                    "{width}x{height}: {contrast:.2} for {text:?}"
                );
            }
            opened.assert_tidy_in_view(&format!("{width}x{height}"));
        }
    }
}

/// W7-d: a change the table cannot use says P4 beside its row, and the row keeps its preset value.
#[test]
fn an_unusable_change_sits_beside_its_row() {
    let mut screen = screens::settings(Section::Graphics);
    *screen.more.graphics = with_very_high(
        (CardMaker::Amd, "Radeon RX 7900 XTX"),
        (2560, 1440),
        &[("LARP_RESOLUTION", "1x1")],
    );
    screen.more.graphics.changed = true;
    screen.more.unsaved = Some(Spot::Graphics(
        screen
            .more
            .graphics
            .rows
            .iter()
            .position(|row| row.label == "Window mode")
            .expect("the window-mode row"),
    ));
    let opened = Opened::new(&screen, SIZES[0]);
    let problem = "Your change to Resolution isn't supported in this version.";
    opened.text(problem);
    opened.text("2560x1440");
    opened.text("Couldn't save changes.");
    assert!(opened.control("Resolution").edges.left > 0.0);
}

/// W7-a, W7-f: Play's Graphics settings glyph opens the Graphics page in one click, and Back and
/// Escape return to Play.
#[test]
fn open_graphics_opens_the_page_and_back_returns_to_play() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screens::found());
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("play-open-graphics-{what}.ppm")));
        opened.events();
        opened.tab_to("Graphics settings");
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::ShowSection(Section::Graphics)],
            "{what}"
        );
        opened.display(&screens::settings(Section::Graphics));
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), [Event::Back], "{what}: Escape");
        opened.go_to("Play");
        assert_eq!(opened.events(), [Event::Back], "{what}: Play's row");
        // The page still stands there, whose list ends in the middle of a row.
        opened.assert_tidy_in_view(&what);
    }
}

/// The painted shapes wholly inside `area`.
fn shapes_in(opened: &Opened, area: Edges) -> Vec<Edges> {
    tree::painted(&opened.window)
        .into_iter()
        .filter(|shape| {
            shape.left >= area.left - 0.5
                && shape.right <= area.right + 0.5
                && shape.top >= area.top - 0.5
                && shape.bottom <= area.bottom + 0.5
        })
        .collect()
}

/// W7-b: the slider's stops and handle stand by their numbers; a value off the scale shows no
/// handle.
#[test]
fn a_sliders_stops_and_handle_stand_by_their_numbers() {
    let plain = without_preset(&[]);
    let rows = &plain.rows;
    let rate = option(rows, "Frame-rate cap");
    assert_eq!(rate.value, "60");
    assert_eq!(rate.source, Some(Source::Sixstar));
    assert_eq!(
        rate.stops,
        ["15", "20", "25", "30", "35", "40", "45", "50", "55", "60"]
    );
    assert_eq!(
        rate.stop_positions,
        [0, 111, 222, 333, 444, 556, 667, 778, 889, 1000]
    );
    assert_eq!(rate.handle_position, 1000, "SixStar's own 60 stands on 60");
    assert_eq!(rate.pick_table.len(), 101);
    assert_eq!(rate.pick_table[16], "20");
    assert_eq!(rate.pick_table[17], "25");
    assert_eq!(rate.pick_table[50], "35");
    assert_eq!(rate.pick_table[95], "60");
    // A default that is one of larp's own stops stands on it.
    let exposure = option(rows, "Exposure (EV)");
    assert_eq!(exposure.value, "0.0");
    assert_eq!(exposure.handle_position, 500);
    assert_eq!(exposure.stop_positions.first(), Some(&0));
    assert_eq!(exposure.stop_positions.last(), Some(&1000));
    // A title default that is no point of the scale shows no handle.
    let gamma = option(rows, "Gamma");
    assert_eq!(gamma.value, "Default");
    assert_eq!(gamma.stops.len(), 31);
    assert_eq!(gamma.handle_position, -1);

    // 50 lies between larp's stops 40 and 60: the handle stands between them by its number.
    let between = without_preset(&[("LARP_FRAME_RATE", "50")]);
    let rate = option(&between.rows, "Frame-rate cap");
    assert_eq!(rate.value, "50");
    assert_eq!(
        rate.stops,
        ["15", "20", "25", "30", "35", "40", "45", "50", "55", "60"]
    );
    assert_eq!(
        rate.stop_positions,
        [0, 111, 222, 333, 444, 556, 667, 778, 889, 1000]
    );
    assert_eq!(rate.handle_position, 778);
    assert_eq!(rate.pick_table[10], "20");
    assert_eq!(rate.pick_table[20], "25");
    assert_eq!(rate.pick_table[60], "40");
    assert_eq!(rate.pick_table[80], "50");

    // 75 lies past larp's highest stop 60: the scale stretches to cover it, so the handle
    // stands beyond 60, not on it.
    let beyond = without_preset(&[("LARP_FRAME_RATE", "75")]);
    let rate = option(&beyond.rows, "Frame-rate cap");
    assert_eq!(
        rate.stops,
        ["15", "20", "25", "30", "35", "40", "45", "50", "55", "60"]
    );
    assert_eq!(
        rate.stop_positions,
        [0, 83, 167, 250, 333, 417, 500, 583, 667, 750]
    );
    assert_eq!(rate.handle_position, 1000);
    assert_eq!(rate.pick_table[10], "20");
    assert_eq!(rate.pick_table[20], "25");
    assert_eq!(rate.pick_table[60], "50");
}

/// W7-c: a slider's Left and Right wrap between larp's default and its stops, and a click on
/// the track picks the nearest stop.
#[test]
fn a_sliders_keys_wrap_between_default_and_its_stops() {
    let mut screen = screens::settings(Section::Graphics);
    *screen.more.graphics = without_preset(&[]);
    let row = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.name == "LARP_FRAME_RATE")
        .expect("the frame-rate row");
    // The person picked larp's `default` marker: the slider shows no handle and wraps to its
    // stops from there.
    row.value = "default".into();
    row.chosen = row
        .choices
        .iter()
        .position(|choice| choice == "default")
        .expect("default");
    row.handle_position = -1;
    let opened = Opened::new(&screen, SIZES[0]);
    opened.tab_to("Frame-rate cap");
    opened.headless.press(Key::RightArrow);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("LARP_FRAME_RATE".into(), "15".into())],
        "one step right from Default is the first stop"
    );
    let edges = opened.control("Frame-rate cap").edges;
    opened.headless.click((edges.left + 2.0, edges.centre().1));
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("LARP_FRAME_RATE".into(), "15".into())],
        "a click at the track's left end picks the first stop"
    );

    // One step left from the first stop goes back to larp's default.
    let row = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.name == "LARP_FRAME_RATE")
        .expect("the frame-rate row");
    row.value = "15".into();
    row.chosen = row
        .choices
        .iter()
        .position(|choice| choice == "15")
        .expect("15");
    row.handle_position = 0;
    opened.display(&screen);
    opened.clear_focus();
    opened.tab_to("Frame-rate cap");
    opened.headless.press(Key::LeftArrow);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics(
            "LARP_FRAME_RATE".into(),
            "default".into()
        )],
        "one step left from the first stop is Default"
    );
}

/// W7-b: the slider's track fills the room up to the value column, stands at least 110 px wide
/// at 1000x680, and the value stands right behind it.
#[test]
fn a_slider_uses_its_room_and_shows_where_its_value_stands() {
    let mut screen = screens::settings(Section::Graphics);
    *screen.more.graphics = without_preset(&[("LARP_FRAME_RATE", "50")]);
    let opened = Opened::new(&screen, SIZES[0]);
    let control = opened.control("Frame-rate cap").edges;
    let shapes = shapes_in(&opened, control);
    let track = shapes
        .iter()
        .copied()
        .find(|shape| shape.bottom - shape.top <= 3.0 && shape.right - shape.left >= 100.0)
        .expect("the track");
    let width = track.right - track.left;
    assert!(width >= 110.0, "the track is only {width} px wide");
    assert!(
        (track.left - control.left).abs() <= 1.0,
        "the track starts at {} not {}",
        track.left,
        control.left
    );
    // The letters, not the box they stand in: a short value stands by its track too.
    let value = opened.text("50");
    let gap = value.ink.left - track.right;
    assert!(
        (0.0..=16.0).contains(&gap),
        "the gap from the track to the value is {gap} px"
    );
    assert!(
        (value.edges.right - control.right).abs() <= 0.5,
        "the value's column ends at {} not {}",
        value.edges.right,
        control.right
    );
    // The handle stands between the stops of 40 and 60, 35 of the 45 steps along the track.
    let handle = shapes
        .iter()
        .copied()
        .find(|shape| {
            (shape.bottom - shape.top - 12.0).abs() <= 0.5
                && (shape.right - shape.left - 12.0).abs() <= 0.5
        })
        .expect("the handle");
    let run = (track.right - track.left) - (handle.right - handle.left);
    let place = (handle.left - track.left) / run;
    assert!(
        (place - (35.0_f32 / 45.0)).abs() <= 0.03,
        "the handle stands at {place}, not 35/45 of the track"
    );
    // Taking hold of the handle and letting go keeps a value that is none of larp's stops.
    let (x, y) = handle.centre();
    opened.headless.click((x + 3.0, y));
    assert_eq!(opened.events(), [], "a click on the handle");
    opened.headless.point_at((1.0, 1.0));

    // The person's `default` (no number) shows a dimmed track with no handle.
    *screen.more.graphics = without_preset(&[("LARP_FRAME_RATE", "default")]);
    opened.display(&screen);
    let control = opened.control("Frame-rate cap").edges;
    let shapes = shapes_in(&opened, control);
    assert!(
        shapes.iter().all(|shape| shape.bottom - shape.top <= 3.0),
        "a handle stands on larp's default: {shapes:?}"
    );
    assert!(opened.words().iter().any(|word| word == "Default"));

    // 75 lies past the stops: the handle stands at the track's right end, beyond them.
    *screen.more.graphics = without_preset(&[("LARP_FRAME_RATE", "75")]);
    opened.display(&screen);
    let control = opened.control("Frame-rate cap").edges;
    let shapes = shapes_in(&opened, control);
    let track = shapes
        .iter()
        .copied()
        .find(|shape| shape.bottom - shape.top <= 3.0 && shape.right - shape.left >= 100.0)
        .expect("the track");
    let handle = shapes
        .iter()
        .copied()
        .find(|shape| {
            (shape.bottom - shape.top - 12.0).abs() <= 0.5
                && (shape.right - shape.left - 12.0).abs() <= 0.5
        })
        .expect("the handle");
    let run = (track.right - track.left) - (handle.right - handle.left);
    let place = (handle.left - track.left) / run;
    assert!(
        place >= 0.98,
        "75's handle stands at {place}, not past the stops"
    );
}

/// W7-b, W7-f: the title row holds the preset's stepper and its glyph buttons in one band, rows
/// are quiet and one line high, and at least seven whole rows stand under the title at 1000x680.
#[test]
fn the_card_stays_low_and_seven_rows_stand_under_it() {
    let screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, SIZES[0]);
    let preset = opened.text("Very High").edges;
    let reset = opened.control("Reset to recommended").edges;
    let save = opened.control("Save as new preset").edges;
    assert!(
        (reset.top - save.top).abs() <= 1.0,
        "the title's buttons at {reset:?} and {save:?}"
    );
    assert!(
        preset.top < reset.bottom && reset.top < preset.bottom,
        "the preset {preset:?} and its buttons {reset:?}"
    );

    // Rows are 30 to 32 px high at the measured size, and the next row clears the one above.
    let console = opened.text("Console").edges;
    let mode = opened.text("Window mode").edges;
    let pitch = mode.top - console.top;
    assert!(
        (30.0..=34.0).contains(&pitch),
        "rows stand {pitch} px apart"
    );
    let padding = mode.top - console.bottom;
    assert!(
        padding >= 0.0,
        "the label of the next row overlaps the row above: {padding}"
    );
    let heading = opened.text("DISPLAY - OUTPUT").edges;
    assert!(
        heading.bottom <= console.top,
        "{heading:?} over {console:?}"
    );

    // At least seven whole option rows stand under the title.
    let list = list_box(&opened);
    let labels: Vec<&str> = screen
        .more
        .graphics
        .rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Option)
        .map(|row| row.label.as_str())
        .collect();
    let words = opened.words();
    let whole = labels
        .iter()
        .filter(|label| {
            words.iter().any(|word| word == **label)
                && opened
                    .texts()
                    .iter()
                    .any(|text| text.text == **label && list.contains(text.edges))
        })
        .count();
    assert!(whole >= 7, "only {whole} whole rows stand under the title");

    // A picker's chevrons are plain at rest and take a click 31 px from the control's edge.
    let picker = opened.control("Window mode").edges;
    let grounds = shapes_in(&opened, picker)
        .into_iter()
        .filter(|shape| (shape.right - shape.left - 28.0).abs() <= 0.5)
        .count();
    assert_eq!(grounds, 0, "a chevron stands in a ground at rest");
    opened
        .headless
        .click((picker.left + 31.0, picker.centre().1));
    assert_eq!(
        opened.events(),
        [Event::SetGraphics(
            "LARP_DISPLAY_MODE".into(),
            "windowed".into()
        )]
    );
    let resolution = opened.control("Resolution").edges;
    opened
        .headless
        .click((resolution.right - 31.0, resolution.centre().1));
    assert_eq!(
        opened.events(),
        [Event::SetGraphics(
            "LARP_RESOLUTION".into(),
            "1920x1080".into()
        )]
    );

    // Under the pointer a chevron shows its ground.
    opened
        .headless
        .point_at((picker.left + 16.0, picker.centre().1));
    opened.settle();
    let hovered = shapes_in(&opened, picker)
        .into_iter()
        .filter(|shape| (shape.right - shape.left - 28.0).abs() <= 0.5)
        .count();
    assert_eq!(hovered, 1, "no ground under the pointer");
    opened
        .headless
        .picture(1000, 680)
        .write(&pictures().join("graphics-arrow-hover-1000x680.ppm"));
    let slider = opened.control("Frame-rate cap").edges;
    opened
        .headless
        .point_at((slider.left + 40.0, slider.centre().1));
    opened.settle();
    opened
        .headless
        .picture(1000, 680)
        .write(&pictures().join("graphics-slider-hover-1000x680.ppm"));
}

/// The page stays tidy at the smallest window: a long label wraps inside its row and the value
/// column stays whole.
#[test]
fn a_long_label_wraps_inside_its_row() {
    let mut screen = screens::settings(Section::Graphics);
    if let Some(row) = screen
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.label == "NVAPI CPU-Visible VRAM (CVV)")
    {
        row.label = "NVAPI CPU-Visible VRAM (CVV) and a much longer label that has to wrap".into();
    }
    let opened = Opened::new(&screen, SIZES[1]);
    scroll_until(
        &opened,
        "NVAPI CPU-Visible VRAM (CVV) and a much longer label that has to wrap",
    );
    opened.assert_tidy_in_view("the wrapped label");
    let control =
        opened.control("NVAPI CPU-Visible VRAM (CVV) and a much longer label that has to wrap");
    assert!(control.edges.right > 0.0);
}

/// The Graphics page with one setting of the person's own under Unlisted settings: the last row
/// opens the form that adds another.
fn own_settings() -> Screen {
    let mut settings = Settings::default();
    settings.lists_off = true;
    settings.profile_switches =
        BTreeMap::from([("picture/bloom_scale".to_owned(), "7".to_owned())]);
    let mut screen = screens::settings(Section::Graphics);
    screen.more.advanced.lists_off = true;
    let built = preset_graphics(
        Overrides::of(&settings),
        None,
        &Computer::default(),
        &settings.profile_switches,
        &[],
    );
    *screen.more.graphics = GraphicsSettings::from_settings(&built, &settings);
    screen
}

/// H1, H2, H3, H7, G5, G6, G7: every point of a row's control shows the row's tip beside its
/// name, clear of the control: a picker's arrows, a slider's track, a switch row's fill, the
/// Proton value; a source glyph shows where the value comes from at the same place; a row with
/// no sentence shows no tip on its name; an undo button says "Put back" and the row's name.
#[test]
fn every_point_of_a_row_shows_its_tip_beside_the_name() {
    let screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, SIZES[0]);
    let row_of = |name: &str| {
        screen
            .more
            .graphics
            .rows
            .iter()
            .find(|row| row.name == name)
            .expect("the row")
    };
    let tip_of = |name: &str| row_of(name).tip.clone();
    let source_tip_of = |name: &str| row_of(name).source_tip.clone();
    let glyph_of = |name: &str| {
        let wanted = match row_of(name).source {
            Some(Source::Larp) => "Recommended by larp",
            Some(Source::Measured) => "Measured by SixStar",
            Some(Source::Person) => "Changed by you",
            Some(Source::Own) => "From your preset",
            other => panic!("{name}: no source glyph for {other:?}"),
        };
        let line = opened.text(&row_of(name).label).edges;
        opened
            .nodes()
            .into_iter()
            .find(|node| {
                node.role == AccessibleRole::Image
                    && node.name == wanted
                    && node.edges.top < line.bottom
                    && node.edges.bottom > line.top
            })
            .unwrap_or_else(|| panic!("{name}: no source glyph {wanted:?}"))
    };
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shows = |tip: &str| {
        let wanted = flat(tip);
        assert!(
            opened
                .texts()
                .iter()
                .any(|drawn| flat(&drawn.text) == wanted),
            "no tip {tip:?} in {:?}",
            opened.words()
        );
    };
    let leaves = || {
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    };
    let beside = |label: &str, control: Edges| {
        let box_ = opened.tip().expect("a tip box");
        let name = opened.text(label).edges;
        assert!(
            box_.left > name.right && box_.left <= name.right + 80.0,
            "{label}: tip {box_:?} not beside {name:?} in {:?}",
            opened.hover_drawn().tip
        );
        assert!(
            box_.top < name.bottom && box_.bottom > name.top,
            "{label}: tip {box_:?} not on the name's line {name:?} in {:?}",
            opened.hover_drawn().tip
        );
        assert!(
            !box_.overlaps(control),
            "{label}: tip {box_:?} covers {control:?}"
        );
    };

    // A row without a sentence of its own shows no tip on its picker or name.
    let empty = opened.control("Window mode").edges;
    assert!(
        tip_of("LARP_DISPLAY_MODE").is_empty(),
        "Window mode has a sentence: {}",
        tip_of("LARP_DISPLAY_MODE")
    );
    opened.headless.point_at(empty.centre());
    opened.settle();
    assert_eq!(opened.tip(), None, "Window mode shows no tip on its picker");
    opened
        .headless
        .point_at(opened.text("Window mode").edges.centre());
    opened.settle();
    assert_eq!(opened.tip(), None, "Window mode shows no tip on its name");
    leaves();

    // A picker: its enabled right arrow, and its value, both show the row's tip beside the name;
    // its source glyph shows where the value comes from at that same place.
    let picker = opened.control("Resolution").edges;
    let tip = tip_of("LARP_RESOLUTION");
    assert_eq!(
        opened.control("Resolution").description,
        format!("{tip} {}", source_tip_of("LARP_RESOLUTION")),
        "a screen reader hears what it does, then its source"
    );
    opened
        .headless
        .point_at((picker.right - 14.0, picker.centre().1));
    opened.settle();
    shows(&tip);
    beside("Resolution", picker);
    opened.headless.point_at(picker.centre());
    opened.settle();
    shows(&tip);
    leaves();
    let glyph = glyph_of("LARP_RESOLUTION");
    opened.headless.point_at(glyph.edges.centre());
    opened.settle();
    shows(&source_tip_of("LARP_RESOLUTION"));
    beside("Resolution", picker);
    leaves();

    // A changed row's undo button says "Put back" and the row's name.
    let undo = opened.control("Put back Frame-rate cap").edges;
    opened.headless.point_at(undo.centre());
    opened.settle();
    assert!(
        opened
            .texts()
            .iter()
            .any(|drawn| flat(&drawn.text) == "Put back Frame-rate cap"),
        "the undo button's tip: {:?}",
        opened.words()
    );
    leaves();

    // A switch row's empty middle shows the row's tip.
    scroll_until(&opened, "Stretch to the window");
    let row = opened.text("Stretch to the window").edges;
    let switch = opened.control("Stretch to the window").edges;
    let tip = tip_of("stretch");
    opened
        .headless
        .point_at((f32::midpoint(row.right, switch.left), row.centre().1));
    opened.settle();
    shows(&tip);
    opened.headless.point_at(switch.centre());
    opened.settle();
    shows(&tip);
    beside("Stretch to the window", switch);
    leaves();

    // A slider's track shows the row's tip beside the name.
    scroll_control_until(&opened, "HDR paper white (nits)");
    let slider = opened.control("HDR paper white (nits)").edges;
    let tip = tip_of("LARP_HDR_PAPER_WHITE");
    opened
        .headless
        .point_at((slider.left + 40.0, slider.centre().1));
    opened.settle();
    shows(&tip);
    beside("HDR paper white (nits)", slider);
    leaves();

    // The Proton row's value shows the row's tip.
    scroll_until(&opened, "HDR10 output");
    let label = opened.text("HDR10 output").edges.centre().1;
    let value = opened
        .texts()
        .into_iter()
        .find(|drawn| drawn.text == "off" && (drawn.edges.centre().1 - label).abs() < 2.0)
        .expect("the Proton row's value");
    let tip = tip_of("LARP_HDR");
    opened.headless.point_at(value.edges.centre());
    opened.settle();
    shows(&tip);
    leaves();

    // A changed switch row's glyph shows where the value comes from, beside the name.
    let changed = changed_frame(&[("stretch", "1")]);
    let source_tip = changed
        .more
        .graphics
        .rows
        .iter()
        .find(|row| row.name == "stretch")
        .expect("the changed stretch row")
        .source_tip
        .clone();
    opened.display(&changed);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    scroll_until(&opened, "Stretch to the window");
    let line = opened.text("Stretch to the window").edges;
    let switch = opened.control("Stretch to the window").edges;
    let glyph = opened
        .nodes()
        .into_iter()
        .find(|node| {
            node.role == AccessibleRole::Image
                && node.name == "Changed by you"
                && node.edges.top < line.bottom
                && node.edges.bottom > line.top
        })
        .expect("the changed switch row's source glyph");
    opened.headless.point_at(glyph.edges.centre());
    opened.settle();
    shows(&source_tip);
    beside("Stretch to the window", switch);
}

/// H6: an on switch lights under the pointer as an off one does, on its box and on the row's
/// fill.
#[test]
fn an_on_switch_answers_the_pointer_as_an_off_one_does() {
    let mut on = screens::settings(Section::Graphics);
    {
        let row = on
            .more
            .graphics
            .rows
            .iter_mut()
            .find(|row| row.name == "stretch")
            .expect("the stretch row");
        row.value = "1".into();
        row.on = true;
        row.changed = false;
        row.undo = false;
        row.source = Some(Source::Larp);
        row.tip = "Fills the window, whatever shape the picture has.".into();
        row.source_tip = "Recommended by larp.".into();
        row.description =
            "Fills the window, whatever shape the picture has. Recommended by larp.".into();
    }
    let opened = Opened::new(&on, SIZES[0]);
    scroll_until(&opened, "Stretch to the window");
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let rest = opened.headless.picture(1000, 680);
    let box_ = opened.control("Stretch to the window").edges;
    let name = opened.text("Stretch to the window").edges;
    let changed = |area: Edges| {
        let picture = opened.headless.picture(1000, 680);
        let left = area.left.max(0.0) as usize;
        let top = area.top.max(0.0) as usize;
        let right = (area.right.ceil() as usize).min(picture.width);
        let bottom = (area.bottom.ceil() as usize).min(picture.height);
        let mut count = 0;
        for y in top..bottom {
            for x in left..right {
                if picture.pixel(x, y) != rest.pixel(x, y) {
                    count += 1;
                }
            }
        }
        count
    };
    opened.headless.point_at(box_.centre());
    opened.settle();
    assert!(
        changed(box_) >= 200,
        "an on switch showed {} px",
        changed(box_)
    );
    opened
        .headless
        .point_at((f32::midpoint(name.right, box_.left), name.centre().1));
    opened.settle();
    assert!(
        changed(box_) >= 200,
        "the row's fill lit {} px",
        changed(box_)
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert!(
        opened.headless.picture(1000, 680) == rest,
        "the row at rest again"
    );
}

/// H-chips: a chip pressed with the mouse takes the keyboard without a ring on the chip chosen
/// before.
#[test]
fn a_pressed_chip_takes_the_keyboard_without_a_ring_on_the_one_before() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[1]);
    opened.tab_to("Previous preset");
    for _ in 0..10 {
        opened.headless.press(Key::Tab);
        if opened.focused().as_deref() == Some("Display") {
            break;
        }
    }
    assert_eq!(opened.focused().as_deref(), Some("Display"));
    opened.settle();
    let controls = opened
        .places()
        .into_iter()
        .find(|node| node.name == "Controls")
        .expect("the Controls chip");
    opened.headless.click(controls.edges.centre());
    opened.settle();
    let chosen: Vec<String> = opened
        .nodes()
        .into_iter()
        .filter(|node| node.role == AccessibleRole::Tab && node.selected == Some(true))
        .map(|node| node.name)
        .collect();
    assert!(chosen.contains(&"Controls".to_owned()), "{chosen:?}");
    assert_eq!(
        opened.focused().as_deref(),
        Some("Controls"),
        "the keyboard stayed on the chip chosen before"
    );
}

/// G8: a chip cut by the row's box fades into the ground at its edge instead of ending on a hard
/// cut beside the arrow.
#[test]
fn a_chip_cut_by_the_row_fades_into_the_ground() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[1]);
    let rows = tree::sideways_boxes(&opened.window);
    assert_eq!(rows.len(), 1, "the chips row: {rows:?}");
    let box_ = rows[0];
    let y = box_.centre().1;
    let right = |x: f32| x.clamp(0.0, 759.0) as usize;
    let rest = opened.headless.picture(760, 560);
    let left_ground = rest.pixel(right(box_.left - 5.0), y as usize);
    let right_ground = rest.pixel(right(box_.right + 4.0), y as usize);
    let gap = |ground: [u8; 3], pixel: [u8; 3]| -> u8 {
        (0..3)
            .map(|c| pixel[c].abs_diff(ground[c]))
            .max()
            .expect("three channels")
    };
    // At rest the shown chip stands at the box's left, with no fade over it.
    assert!(
        gap(left_ground, rest.pixel(right(box_.left.ceil()), y as usize)) > 30,
        "at rest the box's left edge is no chip"
    );
    opened.headless.scroll((box_.left + 100.0, y), -60.0);
    let scrolled = opened.headless.picture(760, 560);
    assert!(rest != scrolled, "the chip row did not scroll");
    assert!(
        gap(
            left_ground,
            scrolled.pixel(right(box_.left.ceil()), y as usize)
        ) <= 10,
        "the chip cut at the left ends on a hard edge"
    );
    assert!(
        gap(
            right_ground,
            scrolled.pixel(right(box_.right.floor() - 1.0), y as usize)
        ) <= 10,
        "the chip cut at the right ends on a hard edge"
    );
}

/// G9: the list never stands with a strip of a heading under the chips: a heading that the list's
/// top edge cuts is gone wholly.
#[test]
fn a_heading_cut_by_the_list_top_goes_wholly() {
    let screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, SIZES[0]);
    let headings: Vec<String> = screen
        .more
        .graphics
        .rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Heading)
        .map(|row| row.label.clone())
        .collect();
    let list = list_box(&opened);
    opened.display(&screen);
    opened.text("DISPLAY - OUTPUT");
    for step in (10..=320).step_by(10) {
        opened.display(&screen);
        opened.headless.scroll(list.centre(), -step as f32);
        opened.settle();
        for heading in &headings {
            if let Some(drawn) = opened
                .texts()
                .into_iter()
                .find(|drawn| &drawn.text == heading)
            {
                assert!(
                    drawn.edges.top >= list.top - 0.5 || drawn.edges.bottom <= list.top,
                    "{heading} cut at step {step}: {drawn:?} under {list:?}"
                );
            }
        }
    }
}

/// G15: the group whose rows stand at the top is the chosen chip, from the first moment and
/// after a change of size.
#[test]
fn the_chip_of_the_group_at_the_top_is_chosen_from_the_start() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    for (width, height) in [(1000, 680), (760, 560), (2560, 1440)] {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screens::found());
        opened.display(&screens::settings(Section::Graphics));
        opened.settle();
        opened.settle();
        let chosen: Vec<String> = opened
            .nodes()
            .into_iter()
            .filter(|node| {
                node.role == AccessibleRole::Tab
                    && node.selected == Some(true)
                    && node.name != "Settings"
            })
            .map(|node| node.name)
            .collect();
        assert_eq!(
            chosen,
            ["Display".to_owned()],
            "{what}: chosen chips {chosen:?}"
        );
    }
}

/// H13: the longest label of the camera group stands on one line in the smallest window.
#[test]
fn the_camera_label_stands_on_one_line_in_the_smallest_window() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[1]);
    scroll_until(&opened, "Auto-center when driving");
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word == "Auto-center the camera when driving"),
        "the long label stands on the page"
    );
    let row = opened.text("Auto-center when driving");
    assert!(
        row.edges.bottom - row.edges.top < 24.0,
        "the label wrapped: {row:?}"
    );
    assert!(!row.is_cut && !row.is_clipped, "{row:?}");
    opened.assert_tidy_in_view("the camera row at 760x560");
}

/// H11: the add form's boxes keep their place when its refusal line comes and goes.
#[test]
fn the_add_form_boxes_keep_their_place_when_its_refusal_line_comes_and_goes() {
    let opened = Opened::new(&own_settings(), SIZES[0]);
    scroll_control_until(&opened, "Add setting");
    opened
        .headless
        .click(opened.control("Add setting").edges.centre());
    opened.settle();
    let name = opened.field("Setting name").edges;
    let value = opened.field("Setting value").edges;
    opened
        .headless
        .click(opened.control("Add setting to the page").edges.centre());
    opened.settle();
    opened.text("larp's file can't hold that setting name.");
    assert_eq!(
        opened.field("Setting name").edges,
        name,
        "the name box moved"
    );
    assert_eq!(
        opened.field("Setting value").edges,
        value,
        "the value box moved"
    );
    opened.headless.click(name.centre());
    opened.headless.type_text("n");
    opened.settle();
    assert!(
        opened
            .words()
            .iter()
            .all(|word| word != "larp's file can't hold that setting name."),
        "the refusal line stayed"
    );
    assert_eq!(
        opened.field("Setting name").edges,
        name,
        "the name box moved when the line left"
    );
    assert_eq!(
        opened.field("Setting value").edges,
        value,
        "the value box moved when the line left"
    );
}

/// L6: the empty path box of the import form shows its hint until something is typed.
#[test]
fn the_import_path_box_shows_its_hint_until_something_is_typed() {
    let mut screen = screens::settings(Section::Graphics);
    screen.more.graphics.form = Some(GraphicsForm::ImportPath {
        why: "The file chooser needs xdg-desktop-portal. Until it's installed, type the path."
            .into(),
    });
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.settle();
        let what = format!("{width}x{height}");
        let hint = opened.text("Settings file path");
        assert!(!hint.is_cut, "{what}: the hint is cut: {hint:?}");
    }
    opened.display(&screen);
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    opened.headless.type_text("/mnt/in.ini");
    opened.settle();
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word == "Settings file path"),
        "the hint stays under the typed path"
    );
}

/// L7: the add form's file picker tips above the form's line, clear of the Value field.
#[test]
fn the_add_forms_file_picker_tips_above_the_forms_line() {
    let opened = Opened::new(&own_settings(), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&own_settings());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        scroll_control_until(&opened, "Add setting");
        opened
            .headless
            .click(opened.control("Add setting").edges.centre());
        opened.settle();
        let what = format!("{width}x{height}");
        let arrow = opened.control("Next setting file");
        let value = opened.field("Setting value").edges;
        opened.headless.point_at(arrow.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        opened.text("The file of larp's the setting goes into.");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no picker tip"));
        assert!(
            !tip.overlaps(value),
            "{what}: the tip covers the Value field: {tip:?} over {value:?}"
        );
        assert!(
            tip.bottom <= arrow.edges.top + 2.0,
            "{what}: the tip is not above the picker: {tip:?} beside {arrow:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened
            .headless
            .click(opened.control("Cancel").edges.centre());
        opened.settle();
    }
}

/// T16: a tip above the Graphics title's buttons covers no bright part of the page title's pink
/// line.
#[test]
fn the_graphics_title_tips_cover_no_bright_part_of_the_page_underscore() {
    let screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let rest = opened.headless.picture(width, height);
        let bright = |p: [u8; 3]| p[0].saturating_sub(p[1]) > 55 && p[0] > 170;
        let mut line = (0usize, 0usize);
        for y in 0..120 {
            let count = (0..rest.width)
                .filter(|&x| bright(rest.pixel(x, y)))
                .count();
            if count > line.0 {
                line = (count, y);
            }
        }
        assert!(line.0 > 20, "{what}: no pink line under the page title");
        let y = line.1;
        for at in [
            opened
                .nodes()
                .into_iter()
                .find(|n| n.role == AccessibleRole::Image && n.name == "Recommended")
                .expect("the star")
                .edges
                .centre(),
            opened
                .nodes()
                .into_iter()
                .find(|n| n.role == AccessibleRole::Image && n.name == "Changed by you")
                .expect("the pencil")
                .edges
                .centre(),
            opened.control("Reset to recommended").edges.centre(),
        ] {
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            opened.headless.point_at(at);
            opened.headless.advance(Duration::from_millis(450));
            let tip = opened.tip().expect("a tip");
            for x in 0..rest.width {
                let on_line = bright(rest.pixel(x, y));
                assert!(
                    !(on_line
                        && tip.left <= x as f32
                        && (x as f32) < tip.right
                        && tip.top <= y as f32
                        && (y as f32) < tip.bottom),
                    "{what}: the tip {tip:?} cuts the bright pink line at ({x}, {y})"
                );
            }
        }
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

/// The Graphics page rows with the chosen build `vodka-continued` and its `unread` and `swaps`.
fn rows_with_build() -> GraphicsSettings {
    let changes = BTreeMap::from([
        ("LARP_SHARPENING".to_owned(), "0.15".to_owned()),
        ("LARP_RESOLUTION".to_owned(), "3840x1200".to_owned()),
        ("LARP_FRAME_GENERATOR".to_owned(), "mvfg".to_owned()),
        ("stretch".to_owned(), "1".to_owned()),
    ]);
    let rules = Rules::read(
        Some(&serde_json::json!([
            "stretch",
            "exposure",
            "LARP_RESOLUTION"
        ])),
        Some(&serde_json::json!({
            "LARP_SHARPENING": {"0.15": "0.1"},
            "LARP_FRAME_GENERATOR": {"mvfg": null},
            "LARP_RESOLUTION": {"3840x1200": "3440x1440"},
        })),
    )
    .0;
    let mut built = preset_graphics(
        Overrides::strict(),
        None,
        &Computer::default(),
        &changes,
        &[],
    );
    built.build = Some(("Vodka Continued".to_owned(), rules));
    GraphicsSettings::from_engine(&built, false, &changes)
}

/// K-4, K-4b: a row of `unread` without a variable is gray with the build's sentence, the
/// person's value stays, a row of `unread` with a variable is not gray, and a swapped value shows
/// the person's value with the build's tip.
#[test]
fn unread_rows_are_gray_with_their_tip_and_swapped_rows_name_the_value_used() {
    let settings = rows_with_build();
    let rows = &settings.rows;
    let stretch = option(rows, "Stretch to the window");
    assert!(stretch.dimmed);
    assert_eq!(stretch.tip, "Vodka Continued doesn't use this setting.");
    assert_eq!(
        stretch.description,
        "Vodka Continued doesn't use this setting. Yours."
    );
    assert_eq!(stretch.value, "1", "the person's value stays");
    assert!(!stretch.changed && !stretch.undo);
    assert_eq!(stretch.next_focus, -1, "a gray row holds no keyboard stop");
    let exposure = option(rows, "Exposure (EV)");
    assert!(exposure.dimmed);
    assert_eq!(exposure.tip, "Vodka Continued doesn't use this setting.");
    let resolution = option(rows, "Resolution");
    assert!(
        !resolution.dimmed,
        "a row of unread with a variable of its own is not gray"
    );
    assert_eq!(resolution.value, "3840x1200");
    assert!(
        resolution.tip.ends_with("Vodka Continued uses 3440x1440."),
        "{}",
        resolution.tip
    );
    let sharpening = option(rows, "Upscaler sharpening");
    assert_eq!(sharpening.value, "0.15");
    assert!(
        sharpening.tip.ends_with("Vodka Continued uses 0.1."),
        "{}",
        sharpening.tip
    );
    let generator = option(rows, "Frame generator");
    assert_eq!(generator.value, "mvfg");
    assert!(
        generator
            .tip
            .ends_with("Vodka Continued uses its own default."),
        "{}",
        generator.tip
    );
    let rate = option(rows, "Frame-rate cap");
    assert!(!rate.tip.contains("Vodka Continued"), "{}", rate.tip);
}

/// K-4: a gray row cannot be changed while the build is chosen: its control is disabled and a
/// click on the row emits nothing.
#[test]
fn a_gray_row_cannot_be_changed() {
    let mut screen = screens::settings(Section::Graphics);
    *screen.more.graphics = rows_with_build();
    let opened = Opened::new(&screen, SIZES[0]);
    scroll_until(&opened, "Stretch to the window");
    let control = opened.control("Stretch to the window");
    assert!(!control.enabled, "the gray switch stays enabled");
    assert!(
        !opened.control("Exposure (EV)").enabled,
        "the gray row enables it"
    );
    assert!(
        opened.control("Resolution").enabled,
        "a row with its own variable stays editable"
    );
    opened.headless.click(control.edges.centre());
    assert_eq!(opened.events(), [], "a click on the gray switch changed it");
    opened
        .headless
        .click(opened.text("Stretch to the window").edges.centre());
    assert_eq!(opened.events(), [], "a click on the gray row changed it");
}
