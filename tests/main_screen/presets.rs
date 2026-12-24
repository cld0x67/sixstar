//! The rest of the Graphics window: the preset card's actions and forms, the delete question,
//! the Play picker with own presets, the export and import lines, and the changed-in-game
//! question.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use i_slint_core::items::AccessibleRole;
use sixstar::engine::list::{CardMaker, Overrides, Size};
use sixstar::engine::preset::{Card, Computer, PresetRef, graphics as preset_graphics};
use sixstar::engine::state::OwnPreset;
use sixstar::ui::{
    ChangedOption, ChangesQuestion, Event, GraphicsForm, GraphicsKind, GraphicsNotice,
    GraphicsSettings, Page, Picture, Reason, Screen, Section, Source, Spot, Stage,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges, painted};
use crate::opened::Opened;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

fn card_edges(opened: &Opened) -> Edges {
    tree::painted(&opened.window)
        .into_iter()
        .filter(|shape| {
            shape.contains(opened.text("PRESET").edges)
                && shape.contains(opened.control("Back to recommended").edges)
        })
        .min_by(|one, other| (one.bottom - one.top).total_cmp(&(other.bottom - other.top)))
        .expect("the card")
}

/// The edges of each action row, in the order the test names them.
fn action_rows(opened: &Opened, names: &[&[&str]]) -> Vec<Vec<Edges>> {
    names
        .iter()
        .map(|row| {
            row.iter()
                .map(|name| opened.control(name).edges)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Every boxed action is 24 px high, its rows end on one right edge, and the gap between
/// neighbours along and between rows is one value, at least 8 px.
fn assert_actions_lay_out(what: &str, rows: &[Vec<Edges>]) {
    for row in rows {
        for button in row {
            let height = button.bottom - button.top;
            assert!(
                (height - 24.0).abs() < 0.75,
                "{what}: an action is {height} px high"
            );
        }
    }
    let ends: Vec<f32> = rows
        .iter()
        .map(|row| row.last().expect("an action in the row").right)
        .collect();
    assert!(
        ends.iter().all(|end| (end - ends[0]).abs() < 0.75),
        "{what}: the rows end at {ends:?}"
    );
    let mut gaps = Vec::new();
    for row in rows {
        for pair in row.windows(2) {
            gaps.push(pair[1].left - pair[0].right);
        }
    }
    for pair in rows.windows(2) {
        gaps.push(pair[1][0].top - pair[0][0].bottom);
    }
    let gap = gaps[0];
    assert!(gap >= 8.0, "{what}: a gap between neighbours is {gap} px");
    for other in &gaps {
        assert!(
            (*other - gap).abs() < 0.75,
            "{what}: a gap of {other} px beside one of {gap} px"
        );
    }
}

/// The air above the first action row and below the last is the same.
fn assert_action_air(what: &str, card: Edges, rows: &[Vec<Edges>]) {
    let above = rows[0][0].top - card.top;
    let below = card.bottom - rows[rows.len() - 1].last().expect("an action").bottom;
    assert!(
        (above - below).abs() < 0.75,
        "{what}: {above} px above the first action row and {below} px below the last"
    );
}

fn own_screen() -> Screen {
    let mut screen = screens::settings(Section::Graphics);
    let name = "My Preset";
    screen.more.graphics.own = Some(name.into());
    screen.more.graphics.has_changes = true;
    screen.picture.profiles.push(name.into());
    screen.picture.own.push(true);
    screen.picture.chosen = screen.picture.profiles.len() - 1;
    screen.picture.reason = Reason::ChosenByPerson;
    screen.picture.line = None;
    screen
}

fn form_screen(form: GraphicsForm) -> Screen {
    let mut screen = screens::settings(Section::Graphics);
    screen.more.graphics.form = Some(form);
    screen
}

fn changed_screen(rows: Vec<ChangedOption>) -> Screen {
    let mut screen = screens::found();
    screen.changes = Box::new(ChangesQuestion {
        showing: true,
        busy: false,
        problem: None,
        rows,
    });
    screen
}

fn two_changes() -> Vec<ChangedOption> {
    vec![
        ChangedOption {
            label: "Frame-rate cap".into(),
            sixstar: "60".into(),
            game: "30".into(),
        },
        ChangedOption {
            label: "Gamma".into(),
            sixstar: "Default".into(),
            game: "12".into(),
        },
    ]
}

/// W8-f, W9-a, W9-b: the card on the right offers the listed actions, stays under 112 px high,
/// and each action reports its event.
#[test]
fn the_card_offers_listed_actions_and_stays_low() {
    const ROWS: &[&[&str]] = &[
        &["Save as preset"],
        &["Back to recommended"],
        &["Import settings", "Export settings"],
    ];
    let screen = screens::settings(Section::Graphics);
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        assert_actions_lay_out(&what, &action_rows(&opened, ROWS));
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-card-listed-{what}.ppm")));
        let names: Vec<String> = opened
            .controls()
            .iter()
            .map(|control| control.name.clone())
            .collect();
        for wanted in [
            "Save as preset",
            "Back to recommended",
            "Import settings",
            "Export settings",
        ] {
            assert!(
                names.iter().any(|name| name == wanted),
                "{what}: no {wanted} in {names:?}"
            );
        }
        for absent in ["Update preset", "Rename preset", "Delete preset"] {
            assert!(
                !names.iter().any(|name| name == absent),
                "{what}: {absent} on a listed preset"
            );
        }
        opened.assert_tidy_in_view(&format!("listed card at {what}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&screen);
    opened.settle();
    let card = card_edges(&opened);
    let height = card.bottom - card.top;
    assert!(height <= 112.0, "the card is {height} px high");
    assert_action_air("listed card", card, &action_rows(&opened, ROWS));

    for (name, event) in [
        ("Save as preset", Event::OpenSavePreset),
        ("Back to recommended", Event::Recommended(Section::Graphics)),
        ("Import settings", Event::Import),
        ("Export settings", Event::Export),
    ] {
        opened.events();
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), [event], "{name}");
    }

    // A settings file that cannot be opened now turns the card's actions off.
    let mut locked = screens::settings(Section::Graphics);
    locked.more.graphics.locked = true;
    opened.display(&locked);
    for name in [
        "Save as preset",
        "Back to recommended",
        "Import settings",
        "Export settings",
    ] {
        assert!(!opened.control(name).enabled, "{name}");
    }
}

/// W8-c, W8-f: an own preset offers UPDATE only with single changes open, RENAME and DELETE; each
/// acts, and DELETE asks once with the safe answer focused.
#[test]
fn an_own_preset_offers_its_actions_and_delete_asks_first() {
    const ROWS: &[&[&str]] = &[
        &[
            "Save as preset",
            "Update preset",
            "Rename preset",
            "Delete preset",
        ],
        &["Back to recommended", "Import settings", "Export settings"],
    ];
    let screen = own_screen();
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        assert_actions_lay_out(&what, &action_rows(&opened, ROWS));
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-card-own-{what}.ppm")));
        let names: Vec<String> = opened
            .controls()
            .iter()
            .map(|control| control.name.clone())
            .collect();
        for wanted in [
            "Save as preset",
            "Update preset",
            "Rename preset",
            "Delete preset",
            "Back to recommended",
            "Import settings",
            "Export settings",
        ] {
            assert!(
                names.iter().any(|name| name == wanted),
                "{what}: no {wanted} in {names:?}"
            );
        }
        opened.assert_tidy_in_view(&format!("own card at {what}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&screen);
    opened.settle();
    let card = card_edges(&opened);
    let height = card.bottom - card.top;
    assert!(height <= 100.0, "the own preset's card is {height} px high");
    assert_action_air("own card", card, &action_rows(&opened, ROWS));

    opened.events();
    opened
        .headless
        .click(opened.control("Update preset").edges.centre());
    assert_eq!(opened.events(), [Event::UpdatePreset]);
    opened
        .headless
        .click(opened.control("Rename preset").edges.centre());
    assert_eq!(opened.events(), [Event::OpenRenamePreset]);

    // Without single changes, UPDATE is not offered at all.
    let mut unchanged = screen.clone();
    unchanged.more.graphics.has_changes = false;
    opened.display(&unchanged);
    assert!(
        opened
            .controls()
            .iter()
            .all(|control| control.name != "Update preset"),
        "UPDATE with no single changes"
    );
    opened.assert_tidy_in_view("own card without single changes");

    // DELETE asks once, names the preset, focuses CANCEL, and Escape keeps it.
    opened.display(&screen);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.settle();
        opened.events();
        opened
            .headless
            .click(opened.control("Delete preset").edges.centre());
        opened.settle();
        opened.text("Delete My Preset? This can't be undone.");
        assert_eq!(opened.focused().as_deref(), Some("Cancel"), "{what}");
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-delete-question-{what}.ppm")));
        opened.assert_tidy(&format!("delete question at {what}"));
        opened.headless.press(Key::Escape);
        opened.settle();
        assert_eq!(opened.events(), [], "{what}: safe Escape");
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word.starts_with("Delete My Preset?")),
            "{what}: the question stayed"
        );
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&screen);
    opened.events();
    opened
        .headless
        .click(opened.control("Delete preset").edges.centre());
    opened.settle();
    opened
        .headless
        .click(opened.control("Delete").edges.centre());
    assert_eq!(opened.events(), [Event::DeletePreset("My Preset".into())]);
}

/// The Graphics page with `form` opened on it, as the click on the form's button opens it.
fn with_form(form: GraphicsForm) -> Opened {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    opened.display(&form_screen(form));
    opened
}

/// Runs `check` in a thread of its own: a thread draws into one window for good.
fn in_its_own_window(check: impl FnOnce() + Send + 'static) {
    thread::spawn(check).join().expect("the check holds");
}

/// W8-b: the save form has its name field focused and saves on Enter.
#[test]
fn the_save_form_focuses_its_field_and_saves() {
    let opened = with_form(GraphicsForm::Save { refused: None });
    assert_eq!(opened.focused().as_deref(), Some("Preset name"));
    assert!(
        !opened.words().iter().any(|word| word == "PRESET"),
        "the card is hidden: {:?}",
        opened.words()
    );
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&form_screen(GraphicsForm::Save { refused: None }));
        opened.settle();
        assert_eq!(
            opened.focused().as_deref(),
            Some("Preset name"),
            "{what}: the name field keeps the keyboard"
        );
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-save-form-empty-{what}.ppm")));
        opened.assert_tidy_in_view(&format!("save form at {what}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&form_screen(GraphicsForm::Save { refused: None }));
    assert_eq!(opened.focused().as_deref(), Some("Preset name"));
    opened.headless.type_text("My Preset");
    assert_eq!(opened.field("Preset name").value, "My Preset");
    opened.events();
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::SubmitPreset("My Preset".into())]);
}

/// W8-b: Escape and CANCEL each close the save form without saving.
#[test]
fn escape_and_cancel_close_the_save_form() {
    let ways: [fn(&Opened); 2] = [
        |opened| opened.headless.press(Key::Escape),
        |opened| {
            opened
                .headless
                .click(opened.control("Cancel").edges.centre());
        },
    ];
    for close in ways {
        in_its_own_window(move || {
            let opened = with_form(GraphicsForm::Save { refused: None });
            opened.events();
            close(&opened);
            assert_eq!(opened.events(), [Event::ClosePresetForm]);
        });
    }
}

/// W8-b: a refused name says why beside the field and keeps what was typed.
#[test]
fn a_refused_preset_name_stays_in_its_field_with_the_reason_beside_it() {
    let opened = with_form(GraphicsForm::Save { refused: None });
    opened.headless.type_text("Balanced");
    let refused = form_screen(GraphicsForm::Save {
        refused: Some("One of SixStar's presets already has that name.".into()),
    });
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&refused);
        opened.settle();
        assert_eq!(opened.field("Preset name").value, "Balanced", "{what}");
        let problem = opened.text("One of SixStar's presets already has that name.");
        let field = opened.field("Preset name").edges;
        assert!(
            problem.edges.top >= field.bottom && problem.edges.top - field.bottom < 24.0,
            "{what}: {problem:?} not beside {field:?}"
        );
        // The field and its refusal stand inside the card's padding, as its other contents do.
        let card = tree::painted(&opened.window)
            .into_iter()
            .filter(|shape| shape.contains(problem.edges))
            .min_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
            .expect("the card behind the form");
        assert!(
            (problem.edges.left - card.left - 14.0).abs() < 0.75,
            "{what}: the refusal at {:?} is not 14 px inside the card at {:?}",
            problem.edges,
            card
        );
        assert!(
            (field.left - card.left - 22.0).abs() < 0.75,
            "{what}: the field at {field:?} is not 14 px inside the card at {card:?} and its inset"
        );
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-save-form-refused-{what}.ppm")));
        opened.assert_tidy_in_view(&format!("refused save form at {what}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.events();
    opened.display(&refused);
    opened.headless.type_text("!");
    assert!(
        opened.events().contains(&Event::PresetNameEdited),
        "editing the name clears its refusal"
    );
}

/// W8-c: rename is the same form with the old name in it, and a save that could not be written
/// says so beside the form and under the card.
#[test]
fn the_rename_form_holds_the_old_name_and_a_failed_save_says_so() {
    let opened = with_form(GraphicsForm::Rename {
        from: "My Preset".into(),
        refused: None,
    });
    assert_eq!(opened.focused().as_deref(), Some("Preset name"));
    assert_eq!(opened.field("Preset name").value, "My Preset");
    opened.events();
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::SubmitPreset("My Preset".into())]);
    opened.display(&form_screen(GraphicsForm::Rename {
        from: "My Preset".into(),
        refused: Some("Another of your presets already has that name.".into()),
    }));
    opened.text("Another of your presets already has that name.");

    let mut unsaved = form_screen(GraphicsForm::Save { refused: None });
    unsaved.more.unsaved = Some(Spot::Preset);
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&unsaved);
    let field = opened.field("Preset name").edges;
    let said = opened.text("Couldn't save changes.");
    assert!(
        said.edges.top >= field.bottom && said.edges.top - field.bottom < 28.0,
        "{said:?} beside {field:?}"
    );
    let mut unsaved_card = screens::settings(Section::Graphics);
    unsaved_card.more.unsaved = Some(Spot::Preset);
    opened.display(&unsaved_card);
    opened.text("Couldn't save changes.");
}

/// W9-a, W9-b: where no desktop dialog answers, the typed-path box opens for export and import.
#[test]
fn the_typed_path_box_opens_where_no_dialog_answers() {
    const WHY: &str =
        "The file chooser needs xdg-desktop-portal. Until it's installed, type the path.";
    for (form, typed, event) in [
        (
            GraphicsForm::ExportPath { why: WHY.into() },
            "/mnt/out.ini",
            Event::ExportPath("/mnt/out.ini".into()),
        ),
        (
            GraphicsForm::ImportPath { why: WHY.into() },
            "/mnt/in.ini",
            Event::ImportPath("/mnt/in.ini".into()),
        ),
    ] {
        let escaped = form.clone();
        in_its_own_window(move || {
            let opened = with_form(form.clone());
            assert_eq!(
                opened.focused().as_deref(),
                Some("Settings file path"),
                "{form:?}"
            );
            opened.text(WHY);
            if let GraphicsForm::ExportPath { .. } = form {
                opened.assert_tidy_in_view("export path box");
            }
            opened.headless.type_text(typed);
            opened.events();
            opened.headless.press(Key::Return);
            assert_eq!(opened.events(), [event], "{form:?}");
        });
        in_its_own_window(move || {
            let opened = with_form(escaped.clone());
            opened.events();
            opened.headless.press(Key::Escape);
            assert_eq!(
                opened.events(),
                [Event::ClosePresetForm],
                "{escaped:?} Escape"
            );
        });
    }
}

/// W9-c, W9-a: the export-saved line and an import's left-out count stand under the card.
#[test]
fn the_export_and_import_lines_stand_under_the_card() {
    let mut export = screens::settings(Section::Graphics);
    export.more.graphics.notice = Some(GraphicsNotice {
        text: "Saved to ~/Downloads.".into(),
        failed: false,
    });
    let opened = Opened::new(&export, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&export);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-export-saved-{what}.ppm")));
        let notice = opened.text("Saved to ~/Downloads.");
        let card = card_edges(&opened);
        assert!(
            notice.edges.top >= card.bottom && notice.edges.top - card.bottom < 20.0,
            "{what}: {notice:?} under {card:?}"
        );
        assert_eq!(notice.color, [0xE1, 0xDE, 0xE0], "{what}");
        opened.assert_tidy_in_view(&format!("export line at {what}"));
    }

    let mut import = screens::settings(Section::Graphics);
    import.more.graphics.notice = Some(GraphicsNotice {
        text: "Imported 4 settings. 2 settings left out.".into(),
        failed: false,
    });
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&import);
        opened.settle();
        opened.text("Imported 4 settings. 2 settings left out.");
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-import-skipped-{what}.ppm")));
        opened.assert_tidy_in_view(&format!("import line at {what}"));
    }

    let mut failed = screens::settings(Section::Graphics);
    failed.more.graphics.notice = Some(GraphicsNotice {
        text: "Couldn't save the settings file there. Check the folder and try again.".into(),
        failed: true,
    });
    opened.display(&failed);
    assert_eq!(
        opened
            .text("Couldn't save the settings file there. Check the folder and try again.")
            .color,
        [0xFE, 0xC4, 0xD7]
    );
}

/// W8-d, W8-e: an own preset's values carry the person's own source; an unusable one shows P4
/// beside its row once; and a change over it stands beside the preset's value.
#[test]
fn own_preset_rows_and_an_unusable_setting_show_on_the_page() {
    let computer = Computer {
        card: Some(Card {
            name: "Radeon RX 7900 XTX".into(),
            maker: Some(CardMaker::Amd),
            video_memory: Some(24 << 30),
        }),
        ram: Some(64 << 30),
        threads: Some(24),
        display: Some(Size {
            width: 2560,
            height: 1440,
        }),
    };
    let own = OwnPreset::new(
        "Mine".into(),
        BTreeMap::from([
            ("stretch".to_owned(), "1".to_owned()),
            ("gamma".to_owned(), "99".to_owned()),
            ("LARP_GONE".to_owned(), "7".to_owned()),
        ]),
    );
    let changes = BTreeMap::new();
    let built = preset_graphics(
        Overrides::strict(),
        Some(PresetRef::Own(&own)),
        &computer,
        &changes,
        &[],
    );
    assert!(
        built
            .launch
            .settings
            .iter()
            .any(|applied| applied.setting.name() == "stretch" && applied.setting.value() == "1")
    );
    let settings = GraphicsSettings::from_engine(&built, false, &changes);
    let option = |label: &str| {
        settings
            .rows
            .iter()
            .find(|row| row.kind == GraphicsKind::Option && row.label == label)
            .unwrap_or_else(|| panic!("no row {label}"))
    };
    let stretch = option("Stretch to the window");
    assert_eq!(stretch.value, "1");
    assert_eq!(stretch.source, Some(Source::Own));
    assert_eq!(stretch.line, "Set by your preset - next start");
    let gamma = option("Gamma");
    assert_eq!(
        gamma.problem.as_deref(),
        Some("Your change to Gamma isn't supported in this version.")
    );
    let gone = option("LARP_GONE");
    assert_eq!(gone.source, Some(Source::Own));
    assert_eq!(
        gone.problem.as_deref(),
        Some("Your change to LARP_GONE isn't supported in this version.")
    );
    let named = settings
        .rows
        .iter()
        .filter(|row| row.label == "LARP_GONE")
        .count();
    assert_eq!(named, 1, "the unusable setting is named once");

    // A row changed over the own preset shows the person's value with the preset's beside it.
    let changes = BTreeMap::from([("stretch".to_owned(), "0".to_owned())]);
    let built = preset_graphics(
        Overrides::strict(),
        Some(PresetRef::Own(&own)),
        &computer,
        &changes,
        &[],
    );
    let settings = GraphicsSettings::from_engine(&built, false, &changes);
    let stretch = settings
        .rows
        .iter()
        .find(|row| row.name == "stretch")
        .expect("the stretch row");
    assert_eq!(stretch.value, "0");
    assert_eq!(stretch.source, Some(Source::Person));
    assert_eq!(stretch.line, "Set by you - preset 1 - next start");
}

/// W8-a, W8-f: Play's picker lists SixStar's presets then the person's own, marks each own one,
/// keeps twelve dots inside the picker, cuts a 64-character name with an ellipsis and reaches
/// every preset by its arrows.
#[test]
fn the_play_picker_marks_own_presets_and_holds_twelve() {
    let long = "A preset name that is exactly sixty-four characters long right!!";
    assert_eq!(long.chars().count(), 64);
    let mut profiles: Vec<String> = ["Very Low", "Low", "Balanced", "High", "Very High"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    profiles.extend((1..=7).map(|index| format!("Mine {index}")));
    let mut own = vec![false; 5];
    own.extend(std::iter::repeat_n(true, 7));
    let mut screen = Screen {
        picture: Picture {
            profiles: profiles.clone(),
            own: own.clone(),
            chosen: 5,
            reason: Reason::ChosenByPerson,
            ..Picture::default()
        },
        ..screens::found()
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.text("Mine 1 *");
        opened.text("YOURS");
        let picker = opened
            .controls()
            .into_iter()
            .find(|control| control.name == "Previous preset")
            .expect("the previous arrow")
            .edges;
        let next = opened.control("Next preset").edges;
        let mark = opened.text("YOURS").edges;
        assert!(
            picker.right <= mark.left && mark.right <= next.left,
            "{what}: {mark:?} between arrows {picker:?} and {next:?}"
        );
        // Every dot stays inside the preset picker.
        let dots: Vec<Edges> = opened
            .controls()
            .into_iter()
            .filter(|control| control.role == AccessibleRole::RadioButton)
            .filter(|control| profiles.contains(&control.name))
            .map(|control| control.edges)
            .collect();
        assert_eq!(dots.len(), profiles.len(), "{what}");
        let inside = Edges {
            left: picker.left,
            top: picker.top,
            right: next.right,
            bottom: dots.iter().map(|dot| dot.bottom).fold(0.0_f32, f32::max) + 4.0,
        };
        for dot in &dots {
            assert!(
                dot.left >= inside.left - 0.5 && dot.right <= inside.right + 0.5,
                "{what}: dot {dot:?} outside {inside:?}"
            );
        }
        let own_dot = opened
            .controls()
            .into_iter()
            .find(|control| control.name == "Mine 1")
            .expect("the own dot");
        assert_eq!(own_dot.description, "Your preset", "{what}");
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("play-picker-own-{what}.ppm")));
        opened.assert_tidy_in_view_cutting(&format!("own picker at {what}"), |text| {
            text.text.starts_with("Mine 1")
        });
    }

    // Every preset is reachable by the arrows and dots, wrapping at the ends.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    for index in 0..profiles.len() {
        let mut one = screen.clone();
        one.picture.chosen = index;
        opened.display(&one);
        opened.events();
        opened
            .headless
            .click(opened.control("Next preset").edges.centre());
        assert_eq!(
            opened.events(),
            [Event::PickProfile((index + 1) % profiles.len())],
            "next from {index}"
        );
        opened
            .headless
            .click(opened.control("Previous preset").edges.centre());
        assert_eq!(
            opened.events(),
            [Event::PickProfile(
                (index + profiles.len() - 1) % profiles.len()
            )],
            "previous from {index}"
        );
        opened
            .headless
            .click(opened.control(&profiles[index]).edges.centre());
        assert_eq!(opened.events(), [Event::PickProfile(index)], "dot {index}");
    }

    // A 64-character own name is shortened in its middle inside the room between the arrows and
    // the mark, keeping its end whole.
    screen.picture.profiles = vec!["Very Low".into(), long.into()];
    screen.picture.own = vec![false, true];
    screen.picture.chosen = 1;
    opened.display(&screen);
    let shown = format!("{long} *");
    let split = shown.len() - 12;
    let (head, tail) = shown.split_at(split);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let first = opened.text(head);
        let last = opened.text(tail);
        assert!(
            first.is_cut,
            "{what}: the 64-character name's beginning is not elided"
        );
        assert!(
            !last.is_cut && !last.is_clipped,
            "{what}: the 64-character name's end is not whole: {last:?}"
        );
        let mark = opened.text("YOURS").edges;
        let previous = opened.control("Previous preset").edges;
        let next = opened.control("Next preset").edges;
        assert!(
            first.edges.left >= previous.right
                && last.edges.right <= mark.left + 0.5
                && mark.right <= next.left + 0.5,
            "{what}: {first:?} and {last:?}, mark {mark:?}, arrows {previous:?} {next:?}"
        );
        opened.assert_tidy_in_view_cutting(&format!("long own name at {what}"), |text| {
            text.text == head || text.text == tail
        });
        // The whole name, mark included, shows while the pointer is on the name.
        opened.headless.point_at(first.edges.centre());
        opened.settle();
        let whole_name = format!("{long}\u{a0}*");
        let whole = opened.text(&whole_name);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: hover: {whole:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

/// F5: a long own preset's name on the Graphics card is shortened in its middle and reads whole
/// under the card while the pointer is on the name and while the keyboard is on the card's actions.
#[test]
fn a_long_own_preset_name_on_the_card_shortens_in_the_middle_and_reads_whole() {
    let long = "A preset name that is exactly sixty-four characters long right!!";
    let shown = format!("{long} *");
    let split = shown.len() - 12;
    let (head, tail) = shown.split_at(split);
    let mut screen = screens::settings(Section::Graphics);
    screen.more.graphics.own = Some(long.into());
    screen.picture.profiles.push(long.into());
    screen.picture.own.push(true);
    screen.picture.chosen = screen.picture.profiles.len() - 1;
    screen.picture.reason = Reason::ChosenByPerson;
    screen.picture.line = None;
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let card = card_edges(&opened);
        let first = opened.text(head);
        let last = opened.text(tail);
        assert!(
            first.is_cut,
            "{what}: the card's name beginning is not elided: {first:?}"
        );
        assert!(
            !last.is_cut && !last.is_clipped,
            "{what}: the card's name end is not whole: {last:?}"
        );
        assert!(
            first.edges.left >= card.left && last.edges.right <= card.right,
            "{what}: {first:?} and {last:?} inside the card {card:?}"
        );
        assert!(
            !opened.words().iter().any(|word| word == &shown),
            "{what}: the whole name shows at rest"
        );
        opened.assert_tidy_in_view_cutting(&format!("card long name at {what}"), |text| {
            text.text == head || text.text == tail
        });

        // The pointer on the name shows the whole name under the card, the trailing ` *` kept with
        // the last word.
        opened.headless.point_at(first.edges.centre());
        opened.settle();
        let whole_name = format!("{long}\u{a0}*");
        let whole = opened.text(&whole_name);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: hover: {whole:?}"
        );
        let box_edges = painted(&opened.window)
            .into_iter()
            .filter(|shape| shape.contains(whole.edges))
            .min_by(|one, other| {
                let area = |edges: Edges| (edges.right - edges.left) * (edges.bottom - edges.top);
                area(*one).total_cmp(&area(*other))
            })
            .expect("the box around the whole name");
        assert!(
            box_edges.top >= card.bottom && box_edges.bottom <= f32::from(height),
            "{what}: hover: {box_edges:?} under the card {card:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        assert!(
            !opened.words().iter().any(|word| word == &whole_name),
            "{what}: the whole name stayed after the pointer left"
        );

        // The keyboard on one of the card's actions shows the whole name under the card too.
        opened.clear_focus();
        opened.tab_to("Rename preset");
        opened.settle();
        let whole = opened.text(&whole_name);
        assert!(
            !whole.is_cut && !whole.is_clipped,
            "{what}: focus: {whole:?}"
        );
        let box_edges = painted(&opened.window)
            .into_iter()
            .filter(|shape| shape.contains(whole.edges))
            .min_by(|one, other| {
                let area = |edges: Edges| (edges.right - edges.left) * (edges.bottom - edges.top);
                area(*one).total_cmp(&area(*other))
            })
            .expect("the box around the whole name");
        assert!(
            box_edges.top >= card.bottom && box_edges.bottom <= f32::from(height),
            "{what}: focus: {box_edges:?} under the card {card:?}"
        );
        opened.clear_focus();
        opened.settle();
    }
}

/// Whether the changed-in-game question stands over the page. Looking at the window also makes and
/// takes away what a changed screen brought or ended, as its next picture would: without a look
/// between two screens the question of the one stays for the other.
fn asks_about_changes(opened: &Opened) -> bool {
    opened
        .words()
        .iter()
        .any(|word| word.starts_with("Keep the settings the game changed"))
}

/// W9-c, graphics.md: the changed-in-game question is a box over the page with KEEP focused each
/// time it comes, both answers reported and Escape closing it.
#[test]
fn the_changed_question_lists_its_options_and_focuses_keep() {
    let screen = changed_screen(two_changes());
    let page = screens::found();
    let opened = Opened::new(&page, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&page);
        assert!(!asks_about_changes(&opened), "{what}: nothing changed");
        opened.clear_focus();
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened.text("Keep the settings the game changed, or go back to SixStar's values?");
        opened.text("Frame-rate cap");
        opened.text("SixStar: 60   In the game: 30");
        opened.text("Gamma");
        opened.text("SixStar: Default   In the game: 12");
        assert_eq!(
            opened.focused().as_deref(),
            Some("Keep the game's changes"),
            "{what}"
        );
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-changed-two-{what}.ppm")));
        opened.assert_tidy_in_view(&format!("changed question at {what}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&screen);
    opened.events();
    opened
        .headless
        .click(opened.control("Keep the game's changes").edges.centre());
    assert_eq!(opened.events(), [Event::KeepChanges]);
    opened.events();
    opened
        .headless
        .click(opened.control("Go back to SixStar's values").edges.centre());
    assert_eq!(opened.events(), [Event::RestoreChanges]);
    opened.events();
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::DismissChanges]);

    // Busy: neither answer can be given.
    let mut busy = screen.clone();
    busy.changes.busy = true;
    opened.display(&busy);
    assert!(!opened.control("Keep the game's changes").enabled);
    assert!(!opened.control("Go back to SixStar's values").enabled);
    opened.events();
    opened
        .headless
        .click(opened.control("Keep the game's changes").edges.centre());
    assert_eq!(opened.events(), []);

    // A problem under the list is shown in the error colour.
    let mut failed = screen;
    failed.changes.problem = Some("The game is still running. Close it first.".into());
    opened.display(&failed);
    assert_eq!(
        opened
            .text("The game is still running. Close it first.")
            .color,
        [0xFE, 0xC4, 0xD7]
    );
}

/// W9-c, F3: thirty changed options scroll inside the question; its first row stands whole when it
/// opens and after a resize, neither focus going to KEEP nor to GO BACK moves the list, and the
/// last row comes into view.
#[test]
fn thirty_changed_options_scroll_inside_the_question() {
    let rows: Vec<ChangedOption> = (1..=30)
        .map(|index| ChangedOption {
            label: format!("Change {index}"),
            sixstar: format!("{}", 60 + index),
            game: format!("{}", 30 + index),
        })
        .collect();
    let many = changed_screen(rows);
    let page = screens::found();
    let opened = Opened::new(&page, SIZES[0]);
    let check_top = |what: &str| {
        let first = opened.text("Change 1");
        let value = opened.text("SixStar: 61   In the game: 31");
        assert!(
            !first.is_cut && !first.is_clipped,
            "{what}: the first row's label is cut: {first:?}"
        );
        assert!(
            !value.is_cut && !value.is_clipped,
            "{what}: the first row's values are cut: {value:?}"
        );
        let boxes = tree::scroll_boxes(&opened.window);
        let list = boxes
            .iter()
            .copied()
            .filter(|scroll_box| scroll_box.contains(first.edges))
            .max_by(|one, other| (one.bottom - one.top).total_cmp(&(other.bottom - other.top)))
            .expect("the list's box");
        assert!(
            first.edges.top >= list.top - 0.5 && value.edges.bottom <= list.bottom + 0.5,
            "{what}: the first row is not whole inside {list:?}: {first:?}, {value:?}"
        );
        assert!(
            list.bottom < opened.control("Keep the game's changes").edges.top + 0.5,
            "{what}: the list runs into the buttons"
        );
    };

    // The question opens with KEEP focused and its first row whole.
    opened.display(&page);
    assert!(!asks_about_changes(&opened), "nothing changed");
    opened.display(&many);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Keep the game's changes"),
        "KEEP does not hold the keyboard when the question opens"
    );
    check_top("1000x680");
    // Shrinking the window while the question stands keeps the first row whole.
    opened.headless.resize(SIZES[1].0, SIZES[1].1);
    opened.settle();
    check_top("760x560 after a resize");
    let first = opened.text("Change 1").edges;
    opened.headless.press(Key::Tab);
    opened.settle();
    assert_eq!(
        opened.focused().as_deref(),
        Some("Go back to SixStar's values")
    );
    assert!(
        opened.text("Change 1").edges.is_near(first),
        "the list moved when the focus went to GO BACK: {first:?} to {:?}",
        opened.text("Change 1").edges
    );
    opened.headless.press(Key::Backtab);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Keep the game's changes"));
    assert!(
        opened.text("Change 1").edges.is_near(first),
        "the list moved when the focus went to KEEP: {first:?} to {:?}",
        opened.text("Change 1").edges
    );

    // At each size the list scrolls to its last row.
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        // A question that stays keeps how far its list was scrolled.
        opened.display(&page);
        assert!(!asks_about_changes(&opened), "{what}: nothing changed");
        opened.display(&many);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Keep the game's changes"),
            "{what}"
        );
        check_top(&what);
        assert!(
            !opened.words().iter().any(|word| word == "Change 30"),
            "{what}: all thirty rows stand in view"
        );
        let boxes = tree::scroll_boxes(&opened.window);
        let list = boxes
            .iter()
            .copied()
            .filter(|scroll_box| scroll_box.contains(opened.text("Change 1").edges))
            .max_by(|one, other| (one.bottom - one.top).total_cmp(&(other.bottom - other.top)))
            .expect("the list's box");
        opened
            .headless
            .picture(width, height)
            .write(&pictures().join(format!("graphics-changed-thirty-{what}.ppm")));
        for _ in 0..20 {
            if opened
                .texts()
                .iter()
                .any(|text| text.text == "Change 30" && list.contains(text.edges))
            {
                break;
            }
            opened.headless.scroll(list.centre(), -300.0);
        }
        assert!(
            opened
                .texts()
                .iter()
                .any(|text| text.text == "Change 30" && list.contains(text.edges)),
            "{what}: the last row never came into view"
        );
    }
}

/// F2: a changed-in-game question that stands when the window opens takes the keyboard the moment
/// the opening ends, by a click, a key or the clock: KEEP holds the focus and Escape closes it
/// from the first key.
#[test]
fn a_changed_question_at_the_opening_takes_keep_when_it_ends() {
    for how in ["click", "key", "clock"] {
        thread::spawn(move || {
            let screen = changed_screen(two_changes());
            let opened = Opened::opening(&screen, SIZES[0]);
            opened.headless.picture(1000, 680);
            opened.headless.advance(Duration::from_millis(300));
            opened.headless.picture(1000, 680);
            assert!(
                opened.focused_node().is_none_or(|node| !node.is_control()),
                "{how}: a control held the keyboard during the opening: {:?}",
                opened.focused()
            );
            match how {
                "click" => opened.headless.click((1.0, 1.0)),
                "key" => opened.headless.press(Key::Tab),
                _ => opened.headless.advance(Duration::from_millis(3000)),
            }
            opened.settle();
            assert_eq!(
                opened.focused().as_deref(),
                Some("Keep the game's changes"),
                "{how}: KEEP does not hold the keyboard when the opening ends"
            );
            opened.events();
            opened.headless.press(Key::Escape);
            assert_eq!(opened.events(), [Event::DismissChanges], "{how}");
        })
        .join()
        .expect("the question at the opening");
    }
}

/// graphics.md: the changed-in-game question does not cover a crash panel while that stands in
/// front, and takes its turn on another page.
#[test]
fn the_changed_question_leaves_a_crash_panel_in_front() {
    let mut crashed = changed_screen(two_changes());
    crashed.stage = Stage::Crashed(vec!["00:14:41 game   stopped, exit 1".into()]);
    let opened = Opened::new(&crashed, SIZES[0]);
    opened.text("THE GAME STOPPED");
    opened.control("Open full log");
    assert!(
        !asks_about_changes(&opened),
        "the changed question covers the crash panel"
    );
    // On another page the crash panel is not in front, and the question takes its turn.
    let elsewhere = Screen {
        page: Page::Settings(Section::Graphics),
        ..crashed
    };
    opened.display(&elsewhere);
    opened.text("Keep the settings the game changed, or go back to SixStar's values?");
}

/// graphics.md: the changed-in-game question waits behind another question and takes its turn.
#[test]
fn the_changed_question_waits_for_another_question() {
    let screen = crate::saves::page();
    let opened = Opened::new(&screen, SIZES[0]);
    let target = "Restore Alpine saves from 2024-02-28 11:23:45 UTC";
    let question = "Restore Alpine saves from 2024-02-28 11:23:45 UTC? Your current saves will be \
                    backed up first.";
    opened.headless.click(opened.control(target).edges.centre());
    opened.settle();
    opened.text(question);
    let mut with_changes = screen;
    with_changes.changes.showing = true;
    with_changes.changes.rows = two_changes();
    opened.display(&with_changes);
    opened.text(question);
    assert!(
        !asks_about_changes(&opened),
        "the changed question covered another question"
    );
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    opened.settle();
    opened.text("Keep the settings the game changed, or go back to SixStar's values?");
    assert_eq!(opened.focused().as_deref(), Some("Keep the game's changes"));
}
