//! The window's lists switch and what the Proton and Graphics pages say about entries the lists
//! refuse: the question, the quiet lines, the dimmed entries, the form for larp's own settings and
//! its refusal, and the keys and clicks that reach each.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::engine::list::Overrides;
use sixstar::engine::preset::{Computer, graphics as preset_graphics};
use sixstar::engine::state::Settings;
use sixstar::ui::{
    Event, GraphicsNotice, GraphicsSettings, ProtonBuild, Screen, Section, SettingFile, Variable,
    VariableRow,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const LIST_LABEL: &str = "Unlisted settings";
/// The few words that carry each sentence's fact.
const LIST_ON_LINE: &str = "The game may not start";
const ASK_TITLE: &str = "Turn on unlisted settings?";
const ASK_TEXT: &str = "not start";
const FORM_PROBLEM: &str = "wouldn't read that back";
const ROW_LEFT_OUT: &str = "Left out: ";
const OWN_HEADING: &str = "YOURS";
const ADD_LINE: &str = "Other setting";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lists-window");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn list_box(opened: &Opened) -> Edges {
    tree::scroll_boxes(&opened.window)
        .into_iter()
        .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
        .expect("the list's box")
}

fn scroll_until(opened: &Opened, text: &str) {
    for _ in 0..120 {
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

/// Where the list stands is told by its group alone: the chip of the shown one is there, and whole
/// where the row of groups is cut off.
fn assert_shown_group_in_view(opened: &Opened, what: &str) {
    let rail = opened.place("Settings").edges.right;
    let chips: Vec<_> = opened
        .places()
        .into_iter()
        .filter(|node| node.selected == Some(true) && node.edges.left > rail)
        .collect();
    assert_eq!(chips.len(), 1, "{what}: {chips:?}");
    for row in tree::sideways_boxes(&opened.window) {
        assert!(
            row.contains(chips[0].edges),
            "{what}: {:?} cut off by {row:?}",
            chips[0]
        );
    }
}

fn graphics_screen(settings: &Settings) -> Screen {
    let mut screen = screens::settings(Section::Graphics);
    screen.more.advanced.lists_off = settings.lists_off;
    let built = preset_graphics(
        Overrides::of(settings),
        None,
        &Computer::default(),
        &settings.profile_switches,
        &[],
    );
    *screen.more.graphics = GraphicsSettings::from_settings(&built, settings);
    screen
}

fn variable(name: &str, value: &str) -> Variable {
    Variable {
        name: name.into(),
        value: value.into(),
    }
}

/// A value in the form's field, typed after the field is focused.
fn type_in(opened: &Opened, field: &str, text: &str) {
    opened.headless.click(opened.field(field).edges.centre());
    opened.headless.type_text(text);
}

/// The Unlisted settings row asks before turning its switch on, the safe answer has the keyboard,
/// it and Escape leave the switch off with no event, TURN ON reports it, the on line says what
/// happens, turning it off asks nothing, and every state is drawn at both sizes.
#[test]
fn the_advanced_switch_asks_first_and_says_what_it_does() {
    let dir = pictures();
    let opened = Opened::new(&screens::settings(Section::Safety), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let label = opened.text(LIST_LABEL).edges;
        let sandbox = opened.text("Sandbox").edges;
        assert!(
            sandbox.top < label.top,
            "the lists row is not under the Sandbox row at {width}x{height}"
        );
        let switch = opened.control(LIST_LABEL);
        assert_eq!(
            (switch.role, switch.checked, switch.enabled),
            (AccessibleRole::Switch, Some(false), true)
        );
        assert!(
            !switch.description.is_empty(),
            "nothing says what the switch does before it is on"
        );
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word.contains(LIST_ON_LINE)),
            "the warning stands while the switch is off"
        );
        opened.assert_tidy_in_view(&format!("advanced off at {width}x{height}"));
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("advanced-off-{width}x{height}.ppm")));
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(
                contrast >= 4.5,
                "advanced off at {width}x{height}: {contrast:.2} for {text:?}"
            );
        }
    }

    // Clicking the switch asks; the safe answer has the keyboard; nothing is reported.
    opened
        .headless
        .click(opened.control(LIST_LABEL).edges.centre());
    opened.settle();
    assert_eq!(
        opened.events(),
        [],
        "the switch turned on without the question"
    );
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(names, ["Keep off", "Turn on"]);
    assert_eq!(opened.focused().as_deref(), Some("Keep off"));
    opened.text(ASK_TITLE);
    opened.saying(ASK_TEXT);
    for (width, height) in SIZES {
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("advanced-question-{width}x{height}.ppm")));
        opened.assert_tidy(&format!("lists question at {width}x{height}"));
    }
    opened
        .headless
        .click(opened.control("Keep off").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.control(LIST_LABEL).checked, Some(false));
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "Turn on" && node.name != "Keep off"),
        "the question stayed after KEEP OFF"
    );
    opened.settle();

    // Escape leaves it off too, and Space on the switch asks.
    opened
        .headless
        .click(opened.control(LIST_LABEL).edges.centre());
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.events(), []);
    assert_eq!(opened.control(LIST_LABEL).checked, Some(false));
    opened.clear_focus();
    opened.tab_to(LIST_LABEL);
    opened.headless.press(Key::Space);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Keep off"));
    opened
        .headless
        .click(opened.control("Turn on").edges.centre());
    // The question closes; the screen only changes when the next one is shown.
    assert_eq!(opened.events(), [Event::ListsOff(true)]);
    assert_eq!(opened.control(LIST_LABEL).checked, Some(false));

    // While it is on, the quiet line says what the switch does, and turning it off asks nothing.
    let mut on = screens::settings(Section::Safety);
    on.more.advanced.lists_off = true;
    opened.display(&on);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.saying(LIST_ON_LINE);
        let switch = opened.control(LIST_LABEL);
        assert_eq!(
            (switch.role, switch.checked),
            (AccessibleRole::Switch, Some(true))
        );
        opened.assert_tidy_in_view(&format!("advanced on at {width}x{height}"));
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("advanced-on-{width}x{height}.ppm")));
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(
                contrast >= 4.5,
                "advanced on at {width}x{height}: {contrast:.2} for {text:?}"
            );
        }
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    opened
        .headless
        .click(opened.control(LIST_LABEL).edges.centre());
    opened.settle();
    assert_eq!(opened.events(), [Event::ListsOff(false)]);
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "Turn on" && node.name != "Keep off"),
        "turning the switch off asked a question"
    );

    // Closing the window over the question asks for nothing either.
    opened.display(&screens::settings(Section::Safety));
    opened
        .headless
        .click(opened.control(LIST_LABEL).edges.centre());
    opened.text(ASK_TITLE);
    opened.headless.close();
    assert_eq!(opened.events(), []);
}

/// Proton: an untested Proton shows its mark; a variable SixStar sets itself says so; an entry
/// left out is dimmed with its reason and REMOVE still works; and the form takes any storable
/// name and refuses what it cannot store.
#[test]
fn the_proton_page_shows_what_the_start_does_with_each_entry() {
    let dir = pictures();
    let mut screen = screens::settings(Section::Proton);
    screen.more.advanced.lists_off = true;
    screen.more.proton.builds = vec![
        ProtonBuild {
            name: "GE-Proton11-17".into(),
            refused: None,
            untested: false,
        },
        ProtonBuild {
            name: "GE-Proton 10-4".into(),
            refused: None,
            untested: true,
        },
    ];
    screen.more.proton.chosen = 1;
    screen.more.proton.variables = vec![
        VariableRow {
            name: "MANGOHUD".into(),
            value: "1".into(),
            line: String::new(),
            dimmed: false,
        },
        VariableRow {
            name: "HOME".into(),
            value: "/tmp".into(),
            line: "SixStar sets this one itself. Yours isn't used.".into(),
            dimmed: false,
        },
        VariableRow {
            name: "LARP_RESOLUTION".into(),
            value: "1x1".into(),
            line: "Left out: The setting LARP_RESOLUTION doesn't take that value.".into(),
            dimmed: true,
        },
        VariableRow {
            name: "gamma".into(),
            value: "999".into(),
            line: "Left out: gamma isn't an allowed variable.".into(),
            dimmed: true,
        },
    ];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.headless.scroll(list_box(&opened).centre(), 4000.0);
        opened.text("GE-Proton 10-4 untested");
        assert!(
            !opened.words().iter().any(|word| word == "GE-Proton 10-4"),
            "the untested build shows without its mark"
        );
        scroll_until(&opened, "MANGOHUD");
        assert_eq!(opened.text("MANGOHUD").color, [0xF9, 0xF9, 0xF9]);
        scroll_until(&opened, "SixStar sets this one itself. Yours isn't used.");
        scroll_until(&opened, "LARP_RESOLUTION");
        assert_eq!(opened.text("LARP_RESOLUTION").color, [0xE1, 0xDE, 0xE0]);
        opened.text("1x1");
        scroll_until(
            &opened,
            "Left out: The setting LARP_RESOLUTION doesn't take that value.",
        );
        scroll_until(&opened, "Left out: gamma isn't an allowed variable.");
        opened.assert_tidy_in_view(&format!("proton lists at {width}x{height}"));
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("proton-lists-{width}x{height}.ppm")));
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            if text.is_clipped {
                continue;
            }
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(
                contrast >= 4.5,
                "proton lists at {width}x{height}: {contrast:.2} for {text:?}"
            );
        }
    }

    // A dimmed row's REMOVE works by click and by the keyboard.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    opened.clear_focus();
    opened.tab_to("Remove gamma");
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::RemoveVariable(3)]);
    opened.settle();
    opened
        .headless
        .click(opened.control("Remove LARP_RESOLUTION").edges.centre());
    assert_eq!(opened.events(), [Event::RemoveVariable(2)]);

    // The variable form with the switch on takes a name the table lacks and a value it would
    // refuse, and refuses a name the system cannot store under its field.
    let mut open = screens::settings(Section::Proton);
    open.more.advanced.lists_off = true;
    opened.display(&open);
    for (name, value, event) in [
        (
            "MANGOHUD",
            "1",
            Event::AddVariable(variable("MANGOHUD", "1")),
        ),
        (
            "LARP_FRAME_RATE",
            "2000",
            Event::AddVariable(variable("LARP_FRAME_RATE", "2000")),
        ),
    ] {
        opened
            .headless
            .click(opened.control("Add variable").edges.centre());
        opened.settle();
        type_in(&opened, "Variable name", name);
        type_in(&opened, "Variable value", value);
        opened.headless.click(opened.control("Add").edges.centre());
        opened.settle();
        assert_eq!(opened.events(), [event], "{name}");
        assert!(
            opened
                .nodes()
                .iter()
                .all(|node| node.name != "Variable name"),
            "{name}: the form stayed"
        );
    }
    opened
        .headless
        .click(opened.control("Add variable").edges.centre());
    opened.settle();
    type_in(&opened, "Variable name", "A=B");
    type_in(&opened, "Variable value", "1");
    opened.headless.click(opened.control("Add").edges.centre());
    opened.settle();
    assert_eq!(opened.events(), [], "an unstorable name was kept");
    let refusal = opened.saying("isn't a plain word");
    let field = opened.field("Variable name").edges;
    assert!(
        refusal.edges.top >= field.bottom && refusal.edges.top - field.bottom < 30.0,
        "{refusal:?} under {field:?}"
    );
    opened.headless.press(Key::Escape);
    let long_name = "A".repeat(257);
    opened
        .headless
        .click(opened.control("Add variable").edges.centre());
    opened.settle();
    type_in(&opened, "Variable name", &long_name);
    type_in(&opened, "Variable value", "1");
    opened.headless.click(opened.control("Add").edges.centre());
    opened.settle();
    assert_eq!(opened.events(), []);
    opened.saying("257 characters");
    opened.headless.press(Key::Escape);
    opened
        .headless
        .click(opened.control("Add variable").edges.centre());
    opened.settle();
    type_in(&opened, "Variable name", "LARP_HDR");
    type_in(&opened, "Variable value", "default");
    opened.headless.click(opened.control("Add").edges.centre());
    opened.settle();
    assert_eq!(opened.events(), [], "a default sentinel was kept");
    opened.saying("LARP_HDR doesn't take that value");
}

/// Graphics: the own-settings group stands after the last group while the switch is on or an
/// entry exists; its quiet line opens a form with the file picker, name, value, ADD and CANCEL;
/// what larp's reader cannot read back is refused under the boxes; and closing the form gives the
/// keyboard back to ADD SETTING.
#[test]
fn the_own_settings_group_and_form_add_a_setting_of_larps() {
    let dir = pictures();
    let mut settings = Settings::default();
    settings.lists_off = true;
    let screen = graphics_screen(&settings);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        scroll_until(&opened, OWN_HEADING);
        scroll_until(&opened, ADD_LINE);
        scroll_control_until(&opened, "Add setting");
        let add = opened.control("Add setting");
        assert_eq!(add.role, AccessibleRole::Button);
        let line = opened.text(ADD_LINE).edges;
        assert!(
            add.edges.left >= line.right && (add.edges.top - line.top).abs() < 30.0,
            "the plus at {add:?} not at the right end of {line:?}"
        );
        opened.assert_tidy_in_view(&format!("own settings empty at {width}x{height}"));
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("graphics-own-empty-{width}x{height}.ppm")));
    }

    // Open the form: the file picker, the two boxes, ADD and CANCEL; the name box has the keyboard.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    scroll_control_until(&opened, "Add setting");
    opened
        .headless
        .click(opened.control("Add setting").edges.centre());
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Setting name"));
    for field in ["Setting name", "Setting value"] {
        opened.field(field);
    }
    opened.control("Add setting to the page");
    opened.control("Cancel");
    opened.text("Picture");

    // The file picker steps through the four files.
    for file in ["Untested", "Menu", "Controls", "Picture"] {
        opened.control("Next setting file");
        opened
            .headless
            .click(opened.control("Next setting file").edges.centre());
        opened.settle();
        opened.text(file);
    }

    // larp cuts a value of its controls file at a semicolon: refused under the boxes with the
    // reason, and the form stays.
    opened
        .headless
        .click(opened.control("Previous setting file").edges.centre());
    opened.settle();
    opened.text("Controls");
    type_in(&opened, "Setting name", "my_key");
    type_in(&opened, "Setting value", "a;b");
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened
            .headless
            .click(opened.control("Add setting to the page").edges.centre());
        opened.settle();
        assert_eq!(opened.events(), [], "larp's reader refused the line");
        let refusal = opened.saying(FORM_PROBLEM);
        let field = opened.field("Setting value").edges;
        assert!(
            refusal.edges.top >= field.bottom && refusal.edges.top - field.bottom < 40.0,
            "{width}x{height}: {refusal:?} under {field:?}"
        );
        opened.assert_tidy_in_view(&format!("form refused at {width}x{height}"));
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("graphics-form-refused-{width}x{height}.ppm")));
    }
    // Changing the value takes the refusal away.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    opened
        .headless
        .click(opened.field("Setting value").edges.centre());
    opened.headless.press(Key::Backspace);
    opened.settle();
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word.contains(FORM_PROBLEM)),
        "the refusal stayed after the value changed"
    );

    // Escape closes it and gives the keyboard back to ADD SETTING.
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.events(), []);
    assert!(
        opened
            .nodes()
            .iter()
            .all(|node| node.name != "Setting name"),
        "the form stayed after Escape"
    );
    assert_eq!(opened.focused().as_deref(), Some("Add setting"));

    // Picture takes the value with the semicolon quoted: ADD hands it on and closes the form.
    opened
        .headless
        .click(opened.control("Add setting").edges.centre());
    opened.settle();
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.assert_tidy_in_view(&format!("form open at {width}x{height}"));
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("graphics-form-open-{width}x{height}.ppm")));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    type_in(&opened, "Setting name", "my_key");
    type_in(&opened, "Setting value", "a;b");
    opened.headless.press(Key::Return);
    opened.settle();
    assert_eq!(
        opened.events(),
        [Event::AddCustomSetting(
            SettingFile::Picture,
            "my_key".into(),
            "a;b".into()
        )]
    );
    assert!(
        opened
            .nodes()
            .iter()
            .all(|node| node.name != "Setting name"),
        "the form stayed after ADD"
    );
}

/// A custom row shows its key, its file and "Set by you", its value in a box and REMOVE; a value
/// larp's reader refuses is named under its box; with the switch off the row is dimmed with its
/// reason and its value box is off while REMOVE works.
#[test]
fn a_custom_row_keeps_its_value_and_remove_works_dimmed() {
    let dir = pictures();
    let mut settings = Settings::default();
    settings.lists_off = true;
    settings.profile_switches = BTreeMap::from([
        ("picture/foo".to_owned(), "7".to_owned()),
        ("controls/bad".to_owned(), "x".to_owned()),
    ]);
    let screen = graphics_screen(&settings);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        scroll_until(&opened, "foo");
        let row = opened.text("foo").edges;
        assert!(
            opened.nodes().into_iter().any(|node| {
                node.role == AccessibleRole::Image
                    && node.name == "Changed by you"
                    && node.edges.top < row.bottom + 8.0
                    && node.edges.bottom > row.top - 8.0
            }),
            "{width}x{height}: no source glyph at {row:?}"
        );
        assert_eq!(opened.field("Value of foo").value, "7");
        assert_eq!(opened.control("Remove foo").role, AccessibleRole::Button);
        assert_shown_group_in_view(&opened, &format!("{width}x{height}"));
        opened.assert_tidy_in_view(&format!("custom rows at {width}x{height}"));
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("graphics-custom-rows-{width}x{height}.ppm")));
    }

    // Enter in the value box sets the row's new value.
    opened
        .headless
        .click(opened.field("Value of foo").edges.centre());
    opened.headless.press(Key::Backspace);
    opened.headless.type_text("8");
    opened.headless.press(Key::Return);
    opened.settle();
    assert_eq!(
        opened.events(),
        [Event::SetGraphics("picture/foo".into(), "8".into())]
    );

    // The controls file refuses a semicolon in the row's box, named under the box.
    scroll_control_until(&opened, "Remove bad");
    opened
        .headless
        .click(opened.field("Value of bad").edges.centre());
    opened.headless.press(Key::Backspace);
    opened.headless.type_text("a;b");
    opened.headless.press(Key::Return);
    opened.settle();
    assert_eq!(opened.events(), []);
    let refusal = opened.saying(FORM_PROBLEM);
    let field = opened.field("Value of bad").edges;
    assert!(
        refusal.edges.top >= field.bottom && refusal.edges.top - field.bottom < 30.0,
        "{refusal:?} under {field:?}"
    );
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.assert_tidy_in_view(&format!("custom row refused at {width}x{height}"));
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("graphics-custom-row-refused-{width}x{height}.ppm")));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    opened
        .headless
        .click(opened.field("Value of bad").edges.centre());
    opened.headless.press(Key::Backspace);
    opened.settle();
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word.contains(FORM_PROBLEM)),
        "the row refusal stayed after the value changed"
    );

    // REMOVE reports the row; by keyboard too.
    scroll_control_until(&opened, "Remove foo");
    opened.clear_focus();
    opened.tab_to("Remove foo");
    opened.headless.press(Key::Space);
    assert_eq!(
        opened.events(),
        [Event::RemoveCustomSetting("picture/foo".into())]
    );

    // Switch off: the saved entry stays, dimmed, with its reason; its box is off, REMOVE works.
    let mut off = settings;
    off.lists_off = false;
    off.profile_switches = BTreeMap::from([("picture/foo".to_owned(), "7".to_owned())]);
    let screen = graphics_screen(&off);
    opened.display(&screen);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        scroll_until(&opened, "foo");
        opened.saying(ROW_LEFT_OUT);
        assert_eq!(opened.text("foo").color, [0xE1, 0xDE, 0xE0], "not dimmed");
        assert!(!opened.field("Value of foo").enabled, "the box is not off");
        let remove = opened.control("Remove foo");
        assert!(remove.enabled, "REMOVE is off");
        opened.assert_tidy_in_view(&format!("custom row dimmed at {width}x{height}"));
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("graphics-custom-dimmed-{width}x{height}.ppm")));
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            // The list's top edge goes through a row: what it hides is not there to read.
            if text.is_clipped {
                continue;
            }
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(
                contrast >= 4.5,
                "custom row dimmed at {width}x{height}: {contrast:.2} for {text:?}"
            );
        }
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    scroll_control_until(&opened, "Remove foo");
    opened
        .headless
        .click(opened.control("Remove foo").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::RemoveCustomSetting("picture/foo".into())]
    );

    // With the switch off and no entry, neither the group nor its quiet line stands.
    let plain = graphics_screen(&Settings::default());
    opened.display(&plain);
    opened.headless.scroll(list_box(&opened).centre(), -4000.0);
    opened.settle();
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word == OWN_HEADING || word == ADD_LINE),
        "the own settings group stands with the switch off and no entry"
    );
}

/// The person's own settings `foo` and `goo` in larp's picture file, both 7.
fn two_own_settings(lists_off: bool) -> Settings {
    let mut settings = Settings::default();
    settings.lists_off = lists_off;
    settings.profile_switches = BTreeMap::from([
        ("picture/foo".to_owned(), "7".to_owned()),
        ("picture/goo".to_owned(), "7".to_owned()),
    ]);
    settings
}

/// What a person typed into the box of an own setting is what the next start uses, or it is gone
/// from the box: however the box is left the value is handed on once, and Escape gives back the
/// one that stood there.
#[test]
fn a_value_typed_for_an_own_setting_is_taken_when_its_box_is_left() {
    type Leave = fn(&Opened);

    let screen = graphics_screen(&two_own_settings(true));
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let taken = [Event::SetGraphics("picture/foo".into(), "8".into())];
    let ways: [(&str, Leave); 6] = [
        ("Enter", |opened| opened.headless.press(Key::Return)),
        ("Tab", |opened| opened.headless.press(Key::Tab)),
        ("the other box", |opened| {
            opened
                .headless
                .click(opened.field("Value of goo").edges.centre());
        }),
        ("a control elsewhere", |opened| {
            opened
                .headless
                .click(opened.control("Graphics").edges.centre());
        }),
        ("a place of the rail", |opened| opened.go_to("Builds")),
        ("the wheel", |opened| {
            opened.headless.scroll(list_box(opened).centre(), 4000.0);
        }),
    ];
    for (way, leave) in ways {
        opened.display(&screens::found());
        opened.display(&screen);
        scroll_control_until(&opened, "Remove goo");
        type_in(&opened, "Value of foo", "");
        opened.headless.press(Key::Backspace);
        opened.headless.type_text("8");
        opened.settle();
        assert_eq!(opened.events(), [], "{way}: taken while it is typed");
        leave(&opened);
        opened.settle();
        let mut events = opened.events();
        events.retain(|event| matches!(event, Event::SetGraphics(..)));
        assert_eq!(events, taken, "{way}");
    }

    // Escape stays on the page and gives the old value back; there is nothing to take then.
    opened.display(&screens::found());
    opened.display(&screen);
    scroll_control_until(&opened, "Remove goo");
    type_in(&opened, "Value of foo", "9");
    opened.headless.press(Key::Escape);
    assert_eq!(opened.field("Value of foo").value, "7");
    opened.headless.press(Key::Tab);
    opened.settle();
    assert_eq!(opened.events(), []);

    // The bin takes the setting away with what stands in its box.
    type_in(&opened, "Value of foo", "9");
    opened
        .headless
        .click(opened.control("Remove foo").edges.centre());
    opened.settle();
    assert_eq!(
        opened.events().last(),
        Some(&Event::RemoveCustomSetting("picture/foo".into()))
    );
}

/// New rows arriving while a person types into an own setting's box leave what was typed in the
/// box with the keyboard in it; the value is taken when the box is left, never by the refresh.
#[test]
fn a_typed_value_stays_in_its_box_when_the_rows_come_again() {
    let mut settings = two_own_settings(true);
    let screen = graphics_screen(&settings);
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.display(&screen);
    scroll_control_until(&opened, "Remove goo");
    type_in(&opened, "Value of foo", "");
    opened.headless.press(Key::Backspace);
    opened.headless.type_text("8");
    opened.settle();
    assert_eq!(opened.field("Value of foo").value, "8");
    assert_eq!(opened.focused().as_deref(), Some("Value of foo"));

    // The screen comes again with another own setting beside the two: the list gets new rows.
    settings
        .profile_switches
        .insert("picture/baz".into(), "1".into());
    let again = graphics_screen(&settings);
    opened.display(&again);
    opened.settle();
    assert_eq!(opened.events(), [], "the refresh took the half-typed value");
    assert_eq!(opened.field("Value of foo").value, "8");
    assert_eq!(opened.focused().as_deref(), Some("Value of foo"));

    // Leaving the box takes it.
    opened.headless.press(Key::Tab);
    opened.settle();
    let mut events = opened.events();
    events.retain(|event| matches!(event, Event::SetGraphics(..)));
    assert_eq!(
        events,
        [Event::SetGraphics("picture/foo".into(), "8".into())]
    );
}

/// With the switch off both own settings are left out and have nothing but their bins: removing
/// one by the keyboard goes on to the bin of the other, before and after the new rows are there.
#[test]
fn removing_a_dimmed_own_setting_keeps_the_keyboard() {
    let mut settings = two_own_settings(false);
    let before = graphics_screen(&settings);
    settings.profile_switches.remove("picture/foo");
    let after = graphics_screen(&settings);
    let opened = Opened::new(&before, SIZES[0]);
    opened.clear_focus();
    opened.tab_to("Remove foo");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::RemoveCustomSetting("picture/foo".into())]
    );
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Remove goo"));
    opened.display(&after);
    assert_eq!(opened.focused().as_deref(), Some("Remove goo"));
}

/// A revealed row comes into view with the keyboard on it, after ADD set a row the page already
/// had. The import line counts the settings the page does not know apart.
#[test]
fn a_revealed_row_comes_into_view_and_the_import_line_counts_custom_rows() {
    let dir = pictures();
    let mut settings = Settings::default();
    settings.lists_off = true;
    let mut screen = graphics_screen(&settings);
    let index = screen
        .more
        .graphics
        .rows
        .iter()
        .position(|row| row.name == "LARP_FRAME_RATE")
        .expect("the frame-rate row");
    screen.more.graphics.reveal = Some(index);
    screen.more.graphics.reveal_serial = 1;
    let opened = Opened::new(&screen, SIZES[0]);
    opened.clear_focus();
    let mut again = screen.clone();
    again.more.graphics.reveal_serial = 2;
    opened.display(&again);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Frame-rate cap"));
    let control = opened.control("Frame-rate cap").edges;
    let list = list_box(&opened);
    assert!(list.contains(control), "{control:?} outside {list:?}");
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("Frame-rate cap"));
        opened.assert_tidy_in_view(&format!("revealed row at {width}x{height}"));
        opened
            .headless
            .picture(width, height)
            .write(&dir.join(format!("graphics-revealed-{width}x{height}.ppm")));
    }

    // The notice after an import with custom rows.
    let mut imported = screen;
    imported.more.graphics.reveal = None;
    imported.more.graphics.reveal_serial = 0;
    imported.more.graphics.notice = Some(GraphicsNotice {
        text: "Imported 4 settings. 3 under Yours, at the end.".into(),
        failed: false,
    });
    opened.display(&imported);
    opened.text("Imported 4 settings. 3 under Yours, at the end.");
}
