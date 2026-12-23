//! The Graphics page: the preset card, the 145 rows in larp's order, their controls, and the
//! keyboard and wheel that move through them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::engine::list::{CardMaker, Size};
use sixstar::engine::preset::{Card, Computer, graphics as preset_graphics};
use sixstar::ui::{
    Event, GraphicsControl, GraphicsKind, GraphicsRow, GraphicsSettings, Section, Source, Spot,
};
use slint::platform::Key;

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
    for _ in 0..40 {
        let list = list_box(opened);
        if let Some(control) = opened
            .controls()
            .into_iter()
            .find(|control| control.name == name && list.contains(control.edges))
        {
            assert!(control.edges.right > 0.0);
            return;
        }
        opened.headless.scroll(list.centre(), -120.0);
    }
    panic!("the control {name} never came wholly into view");
}

/// The rows a fixture list gives the page for a computer with the given card, display and
/// changes.
fn fixture(
    card: Option<(CardMaker, &str, u64)>,
    display: Option<(u32, u32)>,
    changes: &BTreeMap<String, String>,
) -> GraphicsSettings {
    let list = screens::built_in();
    let preset = list
        .presets
        .iter()
        .find(|preset| preset.id == "very-high")
        .expect("the Very High preset");
    let computer = Computer {
        card: card.map(|(maker, name, mib)| Card {
            name: name.into(),
            maker: Some(maker),
            video_memory: Some(mib << 20),
        }),
        ram: Some(64 << 30),
        threads: Some(24),
        display: display.map(|(width, height)| Size { width, height }),
    };
    GraphicsSettings::from_engine(
        &preset_graphics(Some(preset), &computer, changes),
        false,
        changes,
    )
}

/// W7-b: the view for a fixture list holds all 145 options in larp's F10 order, under larp's
/// headings, with each row's control, source line, next-start mark and changed value.
#[test]
fn the_view_holds_all_options_in_larps_order_with_controls_and_sources() {
    let settings = screens::graphics();
    let rows = &settings.rows;
    let options: Vec<&GraphicsRow> = rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Option)
        .collect();
    assert_eq!(options.len(), 145);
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
    let notes: Vec<&str> = rows
        .iter()
        .filter(|row| row.kind == GraphicsKind::Note)
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(notes, ["Untested by larp."; 4]);
    let next_start: Vec<&str> = options
        .iter()
        .filter(|row| row.next_start)
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(next_start.len(), 17);
    assert!(next_start.contains(&"Console"));
    assert!(next_start.contains(&"HDR10 output"));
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
                assert!(!row.line.is_empty(), "{row:?}");
            }
            GraphicsKind::Heading | GraphicsKind::Note => assert!(row.source.is_none(), "{row:?}"),
        }
    }

    // A changed row: the person's value, theirs, beside the preset's.
    let rate = option(rows, "Frame-rate cap");
    assert_eq!(rate.name, "LARP_FRAME_RATE");
    assert_eq!(rate.value, "75");
    assert_eq!(rate.source, Some(Source::Person));
    assert!(rate.changed);
    assert!(rate.choices.iter().any(|choice| choice == "75"));
    assert_eq!(rate.line, "Set by you - preset 60");

    // A row the preset does not set shows larp's default.
    let vignette = option(rows, "Vignette");
    assert_eq!(vignette.source, Some(Source::Default));
    assert!(vignette.line.starts_with("larp's default"));

    // The row the Proton page's HDR switch owns: its value, no control, a way there.
    let hdr = option(rows, "HDR10 output");
    assert!(hdr.proton);
    assert_eq!(hdr.control, GraphicsControl::None);
    assert_eq!(hdr.source, Some(Source::Proton));
    assert_eq!(hdr.value, "off");
    assert!(hdr.line.starts_with("Set on the Proton page"));
    assert!(hdr.next_start);
}

/// W7-b, W7-d: a signed list's conditional values show for the card and the display, and a change
/// the table cannot use shows P4 beside its row without hiding the preset's value.
#[test]
fn preset_values_follow_the_card_and_display_and_an_unusable_change_keeps_them() {
    let list = screens::built_in();
    let preset = list
        .presets
        .iter()
        .find(|preset| preset.id == "very-high")
        .expect("the Very High preset");
    let computer = Computer {
        card: Some(Card {
            name: "GeForce RTX 4090".into(),
            maker: Some(CardMaker::Nvidia),
            video_memory: Some(24 << 30),
        }),
        ram: Some(32 << 30),
        threads: Some(24),
        display: Some(Size {
            width: 3840,
            height: 2160,
        }),
    };
    let changes = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "1x1".to_owned())]);
    let settings = GraphicsSettings::from_engine(
        &preset_graphics(Some(preset), &computer, &changes),
        false,
        &changes,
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

/// W7-b: with no preset and no change, every row shows larp's default as default.
#[test]
fn with_no_preset_and_no_change_rows_show_larps_default_as_default() {
    let changes = BTreeMap::new();
    let settings = GraphicsSettings::from_engine(
        &preset_graphics(None, &Computer::default(), &changes),
        false,
        &changes,
    );
    let rows = &settings.rows;
    assert_eq!(
        rows.iter()
            .filter(|row| row.kind == GraphicsKind::Option)
            .count(),
        145
    );
    let rate = option(rows, "Frame-rate cap");
    assert_eq!(rate.source, Some(Source::Default));
    assert_eq!(rate.value, "Default");
    assert!(!rate.changed);
    assert!(rate.line.starts_with("larp's default"));
    let stretch = option(rows, "Stretch to window");
    assert_eq!(stretch.source, Some(Source::Default));
    assert_eq!(stretch.value, "0");
    let console = option(rows, "Console");
    assert_eq!(console.source, Some(Source::Default));
    assert_eq!(console.value, "series-x");
    let hdr = option(rows, "HDR10 output");
    assert_eq!(hdr.source, Some(Source::Proton));
    assert_eq!(hdr.value, "off");
}

/// W7-b, W7-f: the page draws its heading, preset card and the first rows of larp's list, and
/// keeps its pictures at each size.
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
        for words in [
            "GRAPHICS",
            "PRESET",
            "Very High",
            "1440p on a 16:9 screen of 1440p or more, full textures.",
            "DISPLAY - OUTPUT",
            "Console",
            "series-x",
            "larp's recommendation - next start",
            "Window mode",
            "borderless",
            "larp's recommendation",
            "Resolution",
            "2560x1440",
            "Frame-rate cap",
            "75 *",
            "Set by you - preset 60",
        ] {
            assert!(
                opened.words().iter().any(|word| word == words),
                "{what}: no {words:?} in {:?}",
                opened.words()
            );
        }
        assert_eq!(opened.text("DISPLAY - OUTPUT").color, [0xFD, 0x8A, 0xB4]);
        assert_eq!(opened.text("75 *").color, [0xFD, 0x8A, 0xB4]);
        assert_eq!(opened.text("Console").color, [0xF9; 3]);
        assert_eq!(
            opened.text("Set by you - preset 60").color,
            [0xE1, 0xDE, 0xE0]
        );
        // The changed row's value stands in pink; the heading GRAPHICS carries its pink line.
        let line = opened.text("GRAPHICS").edges;
        let mut pink = 0;
        for x in line.left as usize..=line.right as usize {
            for y in line.bottom as usize + 4..=line.bottom as usize + 20 {
                let [r, g, b] = picture.pixel(x, y);
                if r > 200 && r > g + 60 && b > g + 30 {
                    pink += 1;
                }
            }
        }
        assert!(pink > 20, "{what}: no pink line under GRAPHICS: {pink}");
        scroll_until(&opened, "Set by you - preset 60");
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
    scroll_until(&opened, "Stretch to window");
    let label = opened.text("Stretch to window").edges.centre();
    opened.headless.click(label);
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("stretch".into(), "1".into())]
    );
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    opened.tab_to("Stretch to window");
    for key in [Key::Space, Key::Return] {
        opened.headless.press(key);
        assert_eq!(
            opened.events(),
            [Event::SetGraphics("stretch".into(), "1".into())],
            "{key:?}"
        );
    }
    let control = opened.control("Stretch to window");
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
    let opened = Opened::new(&at_first, SIZES[0]);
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
        [Event::SetGraphics("LARP_FRAME_RATE".into(), "30".into())]
    );
}

/// W7-c: the wheel over a picker or a slider scrolls the page and changes no value.
#[test]
fn the_wheel_over_a_picker_or_slider_scrolls_and_changes_nothing() {
    for name in ["Console", "Frame-rate cap"] {
        let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
        let centre = opened.control(name).edges.centre();
        opened.headless.scroll(centre, -400.0);
        assert_eq!(opened.events(), [], "{name}");
        assert!(
            !opened.words().iter().any(|word| word == "Console"),
            "{name}: the page did not scroll"
        );
    }
}

/// W7-c, W7-f: Tab goes row by row, brings each focused row into view with its ring, and Left and
/// Right do not leave the row.
#[test]
fn tab_goes_row_by_row_and_keeps_the_focused_row_in_view() {
    let screen = screens::settings(Section::Graphics);
    let focusable: Vec<String> = screen
        .more
        .graphics
        .rows
        .iter()
        .filter(|row| {
            row.kind == GraphicsKind::Option && (row.control != GraphicsControl::None || row.proton)
        })
        .map(|row| row.label.clone())
        .collect();
    assert!(focusable.len() > 100, "{focusable:?}");
    let opened = Opened::new(&screen, SIZES[0]);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let without = opened.headless.picture(1000, 680);
    opened.tab_to("Back to recommended");
    opened.headless.press(Key::Tab);
    for (index, label) in focusable.iter().take(14).enumerate() {
        assert_eq!(opened.focused().as_deref(), Some(label.as_str()), "{index}");
        let control = opened.control(label).edges;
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
            let ring = with.difference(&without).expect("the ring");
            let room = Edges {
                left: control.left - 6.0,
                top: control.top - 6.0,
                right: control.right + 6.0,
                bottom: control.bottom + 6.0,
            };
            assert!(room.contains(ring), "{ring:?} around {control:?}");
        }
        opened.headless.press(Key::Tab);
    }
}

/// W7-b, W7-f, W7-h: the untested groups open with larp's quiet sentence, the Proton page's row
/// shows its value with a way there and no control, the list reaches its last row, and coming
/// back starts at the top; pictures of each at both sizes.
#[test]
fn untested_groups_the_proton_row_and_the_bottom_of_the_list() {
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let opened = Opened::new(&screens::settings(Section::Graphics), (width, height));

        // A heading stands closer to its own rows than to the rows above it.
        scroll_until(&opened, "DISPLAY - PICTURE");
        let heading = opened.text("DISPLAY - PICTURE").edges;
        let above = opened
            .texts()
            .into_iter()
            .filter(|text| text.text == "larp's default" && text.edges.bottom <= heading.top + 0.5)
            .max_by(|one, other| one.edges.bottom.total_cmp(&other.edges.bottom))
            .expect("the row above the heading");
        let below = opened.text("Gamma").edges;
        assert!(
            heading.top - above.edges.bottom > below.top - heading.bottom,
            "{what}: heading at {heading:?}, above {above:?}, below {below:?}"
        );

        // The Proton page's row: no control, its value, and a way there.
        scroll_until(&opened, "HDR10 output");
        scroll_until(&opened, "Set on the Proton page - next start");
        scroll_control_until(&opened, "Open the Proton page");
        let link = opened.control("Open the Proton page");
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

        // The untested groups open with larp's quiet sentence.
        scroll_until(&opened, "QUALITY");
        scroll_until(&opened, "Untested by larp.");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("graphics-untested-{what}.ppm")));
        assert_eq!(opened.text("QUALITY").color, [0xFD, 0x8A, 0xB4]);
        assert_eq!(opened.text("Untested by larp.").color, [0xE1, 0xDE, 0xE0]);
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
    // Every row control ends at the same right edge.
    let right = after.right;
    for control in opened.controls() {
        if control.role == AccessibleRole::RadioButton
            || control.name == "Back to recommended"
            || control.name == "Open the Proton page"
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

/// W7-e: Back to recommended on the card is dimmed while nothing changed, gives one event for
/// the section, and hands the keyboard to its row in the list when it goes off under the keyboard.
#[test]
fn back_to_recommended_on_the_card_is_off_while_nothing_changed() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    let button = opened.control("Back to recommended");
    assert!(button.enabled);
    opened.headless.click(button.edges.centre());
    assert_eq!(opened.events(), [Event::Recommended(Section::Graphics)]);
    opened.invoke("Back to recommended");
    assert_eq!(opened.events(), [Event::Recommended(Section::Graphics)]);

    let mut recommended = screens::settings(Section::Graphics);
    recommended.more.graphics.changed = false;
    opened.display(&recommended);
    let button = opened.control("Back to recommended");
    assert!(!button.enabled);
    opened.headless.click(button.edges.centre());
    opened.invoke("Back to recommended");
    assert_eq!(opened.events(), [], "a disabled Back to recommended");
}

/// W7-e, W7-f: after Back to recommended goes off under the keyboard, the keyboard moves to the
/// Graphics row in the list of Settings.
#[test]
fn back_to_recommended_hands_the_keyboard_to_its_section() {
    let mut recommended = screens::settings(Section::Graphics);
    recommended.more.graphics.changed = false;
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    opened.tab_to("Back to recommended");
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
    let changes = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "1x1".to_owned())]);
    let mut screen = screens::settings(Section::Graphics);
    *screen.more.graphics = fixture(
        Some((CardMaker::Amd, "Radeon RX 7900 XTX", 24 << 10)),
        Some((2560, 1440)),
        &changes,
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

/// W7-a, W7-f: Play's OPEN GRAPHICS button opens the Graphics page in one click, and Back and
/// Escape return to Play.
#[test]
fn open_graphics_opens_the_page_and_back_returns_to_play() {
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let opened = Opened::new(&screens::found(), (width, height));
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("play-open-graphics-{what}.ppm")));
        opened.tab_to("Open graphics");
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
        opened.assert_tidy(&what);
    }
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
