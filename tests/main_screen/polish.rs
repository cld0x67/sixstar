use std::fs;
use std::path::Path;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{Access, Event, Page, ProtonSwitch, SaveState, SavesPage, Section};
use slint::ComponentHandle;
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, painted};
use crate::opened::Opened;
use crate::sizes::every_place;

// Keep the comparison set independent of assertions about the new design.
#[test]
fn native_views_of_every_page() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (width, height) in [
        (760, 560),
        (1000, 680),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
    ] {
        opened.window.window().set_maximized(width >= 2560);
        opened.headless.resize(width, height);
        for (page, screen) in every_place() {
            opened.display(&screen);
            opened.clear_focus();
            opened.settle();
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("pages-{page}-{width}x{height}.ppm")));
        }
    }
}

#[test]
fn folders_with_a_long_path_and_a_refusal() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::settings(Section::Folders), SIZES[0]);
    let both = crate::settings::long_folders();
    let mut long = both.clone();
    let mut refused = screens::settings(Section::Folders);
    refused.more.folders.data_folder_problem = long.more.folders.data_folder_problem.take();
    for (name, screen) in [("long", long), ("refused", refused), ("long-refused", both)] {
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.display(&screen);
            opened.clear_focus();
            opened.settle();
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("folders-{name}-{width}x{height}.ppm")));
        }
    }
}

#[test]
fn hover_views_of_each_page_and_the_questions() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    let capture = |name: &str, at| {
        opened.headless.point_at(at);
        opened.settle();
        opened
            .headless
            .picture(1000, 680)
            .write(&dir.join(format!("hover-{name}.ppm")));
    };
    for (page, mut screen) in every_place() {
        screen.more.window.changed = true;
        opened.display(&screen);
        let target = match screen.page {
            Page::Main => opened.control("Microphone"),
            Page::Logs => opened.starts().remove(1),
            Page::Settings(_) => opened
                .controls()
                .into_iter()
                .find(|node| node.name == "Reset to recommended" && node.enabled)
                .unwrap_or_else(|| opened.control("Proton")),
            Page::Builds | Page::Mods | Page::Saves => opened.place("Settings"),
        };
        capture(&page, target.edges.centre());
    }
    for (section, button) in [
        (Section::Proton, "Reset Windows folder"),
        (Section::Safety, "Sandbox"),
    ] {
        opened.display(&screens::settings(section));
        opened.headless.click(opened.control(button).edges.centre());
        opened.nodes();
        let answer = opened.focused_node().expect("safe answer");
        capture(&format!("ask-{section:?}"), answer.edges.centre());
        opened.headless.press(Key::Escape);
    }
    opened.display(&screens::settings(Section::Folders));
    capture("data", opened.text("/mnt/games/sixstar").edges.centre());
    opened.display(&screens::found());
    capture(
        "folder",
        opened.control("Change game folder").edges.centre(),
    );
}

fn switch_points(opened: &Opened, name: &str, label: &str) -> [(f32, f32); 4] {
    let row = opened.control(name);
    assert_eq!(row.role, AccessibleRole::Switch);
    let words = opened
        .texts()
        .into_iter()
        .find(|text| text.text == label && row.edges.contains(text.edges))
        .expect("label inside the switch row")
        .ink;
    let square = crate::finished::switch_box(opened, name);
    let gap = f32::midpoint(words.right, square.left);
    assert!(words.right < gap && gap < square.left, "{name}");
    [
        words.centre(),
        (gap, square.centre().1),
        (words.left + 1.0, row.edges.bottom - 3.0),
        square.centre(),
    ]
}

fn assert_switch(opened: &Opened, name: &str, label: &str, checked: bool, event: &Event) {
    assert_eq!(opened.control(name).checked, Some(checked));
    for point in switch_points(opened, name, label) {
        opened.headless.click(point);
        assert_eq!(
            opened.events(),
            std::slice::from_ref(event),
            "{name} {point:?}"
        );
    }
    opened.clear_focus();
    opened.tab_to(name);
    for key in [Key::Space, Key::Return] {
        opened.headless.press(key);
        assert_eq!(
            opened.events(),
            std::slice::from_ref(event),
            "{name} {key:?}"
        );
    }
}

/// The points a tile of Play's switches takes: its word, its middle and two opposite corners.
fn tile_points(opened: &Opened, name: &str) -> [(f32, f32); 4] {
    let tile = opened.control(name);
    assert_eq!(tile.role, AccessibleRole::Switch);
    let words = opened
        .texts()
        .into_iter()
        .find(|text| text.text == name && tile.edges.contains(text.edges))
        .expect("label inside the tile")
        .ink;
    let centre = tile.edges.centre();
    [
        words.centre(),
        centre,
        (tile.edges.left + 4.0, tile.edges.top + 4.0),
        (tile.edges.right - 4.0, tile.edges.bottom - 4.0),
    ]
}

fn assert_tile(opened: &Opened, name: &str, checked: bool, event: &Event) {
    assert_eq!(opened.control(name).checked, Some(checked));
    for point in tile_points(opened, name) {
        opened.headless.click(point);
        assert_eq!(
            opened.events(),
            std::slice::from_ref(event),
            "{name} {point:?}"
        );
    }
    opened.clear_focus();
    opened.tab_to(name);
    for key in [Key::Space, Key::Return] {
        opened.headless.press(key);
        assert_eq!(
            opened.events(),
            std::slice::from_ref(event),
            "{name} {key:?}"
        );
    }
}

#[test]
fn each_part_of_a_switch_row_flips_only_that_switch_once() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for on in [false, true] {
            let mut play = screens::found();
            let mut proton = screens::settings(Section::Proton);
            let mut folders = screens::settings(Section::Folders);
            let mut updates = screens::settings(Section::Updates);
            let mut window = screens::settings(Section::Launcher);
            let switches = [
                ("Wayland driver: raw mouse input", ProtonSwitch::RawInput),
                ("Wayland driver: no window frame", ProtonSwitch::NoFrame),
                ("HDR", ProtonSwitch::Hdr),
                ("ntsync", ProtonSwitch::Ntsync),
            ];
            if on {
                play.allowed.insert(Access::Microphone);
                proton.more.proton.on = switches.map(|(_, key)| key).into();
            } else {
                play.allowed.clear();
                proton.more.proton.on.clear();
            }
            folders.more.folders.extra[0].writable = on;
            updates.more.updates.daily = on;
            window.more.window.start_maximized = on;
            opened.display(&play);
            for (name, access) in [
                ("Sound", Access::Sound),
                ("Controller", Access::Controller),
                ("Microphone", Access::Microphone),
            ] {
                assert_tile(&opened, name, on, &Event::Allow(access, !on));
            }
            opened.display(&proton);
            for (name, key) in switches {
                assert_switch(&opened, name, name, on, &Event::ProtonSwitch(key, !on));
            }
            opened.display(&folders);
            assert_switch(
                &opened,
                "Writable: /mnt/games/screenshots",
                "/mnt/games/screenshots",
                on,
                &Event::ExtraWritable(0, !on),
            );
            let remove = opened.control("Remove /mnt/games/screenshots").edges;
            opened.headless.click(remove.centre());
            assert_eq!(opened.events(), [Event::RemoveExtraFolder(0)]);
            opened.display(&updates);
            assert_switch(
                &opened,
                "Check every day",
                "Check every day",
                on,
                &Event::DailyCheck(!on),
            );
            opened.display(&window);
            assert_switch(
                &opened,
                "Start maximized",
                "Start maximized",
                on,
                &Event::StartMaximized(!on),
            );
        }
    }
}

#[test]
fn the_sandbox_row_still_asks_and_the_disabled_row_does_nothing() {
    let mut page = screens::settings(Section::Safety);
    let opened = Opened::new(&page, SIZES[0]);
    for point in switch_points(&opened, "Sandbox", "Sandbox") {
        opened.headless.click(point);
        opened.nodes();
        assert_eq!(opened.focused().as_deref(), Some("Keep it on"));
        opened.headless.press(Key::Escape);
        opened.settle();
        assert_eq!(opened.events(), []);
    }
    page.more.advanced.sandbox_off = true;
    opened.display(&page);
    let sandbox = "Sandbox";
    let state = Event::SandboxOff(false);
    assert_switch(&opened, sandbox, sandbox, false, &state);
    page.page = Page::Saves;
    page.saves = SavesPage {
        state: SaveState::Reading,
        automatic: false,
        ..SavesPage::default()
    };
    opened.display(&page);
    opened.clear_focus();
    let name = "Back up after each game";
    let row = opened.control(name);
    assert!(!row.enabled);
    for point in [
        opened.text(name).ink.centre(),
        row.edges.centre(),
        (row.edges.left + 8.0, row.edges.centre().1),
    ] {
        opened.headless.click(point);
        opened.headless.press(Key::Space);
        opened.headless.press(Key::Return);
    }
    opened.invoke(name);
    assert_eq!(opened.events(), []);
    assert_eq!(opened.control(name).checked, Some(false));
}

#[test]
fn the_data_path_itself_is_the_chooser() {
    let opened = Opened::new(&screens::settings(Section::Folders), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let field = opened.control("Change data folder");
        let path = opened.text("/mnt/games/sixstar");
        assert!(field.edges.contains(path.edges));
        assert!(painted(&opened.window).contains(&field.edges));
        for point in [
            path.ink.centre(),
            (field.edges.right - 5.0, field.edges.centre().1),
        ] {
            opened.headless.click(point);
            assert_eq!(opened.events(), [Event::ChooseDataFolder]);
        }
    }
}

#[test]
fn compact_copy_fits_or_wraps_into_two_balanced_lines() {
    let opened = Opened::new(&screens::empty(), SIZES[0]);
    for (width, height) in SIZES {
        for on in [false, true] {
            let mut page = screens::empty();
            if on {
                page.allowed.insert(Access::Microphone);
            }
            opened.display(&page);
            opened.headless.resize(width, height);
            let picture = opened.headless.picture(width, height);
            let text = opened.texts();
            for area in [
                opened.control("Choose exe").edges,
                opened.control("Microphone").edges,
                Edges {
                    top: opened.control("Previous preset").edges.bottom,
                    bottom: opened.control("Balanced").edges.top,
                    ..opened.control("Microphone").edges
                },
            ] {
                let line = text
                    .iter()
                    .rev()
                    .find(|t| area.contains(t.edges))
                    .expect("line in the control");
                assert!(!line.is_cut);
                let rows = line.edges.top.ceil() as usize..line.edges.bottom.floor() as usize;
                if rows.len() as f32 > line.size * 1.6 {
                    assert!(rows.len() as f32 <= line.size * 2.6);
                    let last = (line.edges.centre().1.ceil() as usize)..rows.end;
                    let columns =
                        line.edges.left.ceil() as usize..line.edges.right.floor() as usize;
                    let lit = |&x: &usize| last.clone().any(|y| picture.pixel(x, y)[1] > 160);
                    let first = columns.clone().find(lit).expect("ink");
                    let end = columns.clone().rfind(lit).expect("ink");
                    assert!(
                        (end - first) * 2 >= columns.len(),
                        "{}: {} px",
                        line.text,
                        end - first
                    );
                }
            }
        }
    }
}
