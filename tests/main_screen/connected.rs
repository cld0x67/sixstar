//! The window driven through the launcher (C1-e): a picture of each step at both sizes, and W1's
//! checks on the states the connection adds.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::engine::hardware::{Maker, Problem};
use sixstar::ui::{Event, Match, Origin, Screen, Slot, Stage, Which};
use slint::platform::Key;

use crate::common::screens::{SIZES, filled};
use crate::common::tree::{Edges, painted, scroll_boxes};
use crate::harness::{FakeCheck, Home, Run};
use crate::look::lowest_contrast;
use crate::opened::Opened;

/// The test's folders lie deep in the build's folder; a picture shows them where a person keeps
/// games. Long paths have their own tests (W1-e).
fn as_in_games(screen: Screen, home: &Home) -> Screen {
    let moved = |path: &mut PathBuf| {
        if let Ok(rest) = path.strip_prefix(&home.games) {
            *path = Path::new("/mnt/games").join(rest);
        }
    };
    let slot = |mut slot: Slot| {
        match &mut slot {
            Slot::Filled { path, .. }
            | Slot::Told { path, .. }
            | Slot::Searching { path, .. }
            | Slot::Refused {
                path: Some(path), ..
            } => moved(path),
            Slot::Several { path, matches, .. } => {
                if let Some(path) = path {
                    moved(path);
                }
                for found in matches {
                    moved(&mut found.path);
                }
            }
            Slot::Empty
            | Slot::NotFound
            | Slot::Refused { path: None, .. }
            | Slot::Typing { .. } => {}
        }
        slot
    };
    Screen {
        folder: slot(screen.folder),
        exe: slot(screen.exe),
        ..screen
    }
}

/// Picks the game folder of a home with one game and its exe beside it, and waits until the
/// launcher has nothing left to do.
fn picked_pair(name: &str, problems: Vec<Problem>) -> Screen {
    let home = Home::new(name);
    let game = home.game_folder("my-game");
    home.exe("my-game-exe/game.exe");
    let mut run = Run::start(&home, &FakeCheck::finding(problems));
    run.handle(Event::Typed(Which::Folder, game));
    let screen = settled(&mut run, "the pair", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    as_in_games(screen, &home)
}

fn settled(run: &mut Run, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
    run.until(what, |screen| {
        wanted(screen) && screen.stage != Stage::Checking
    })
}

/// Each step of C1-e, then the other states the connection adds to the main screen.
fn steps() -> Vec<(&'static str, Screen)> {
    let mut steps = vec![("found-both", picked_pair("pictures-found", Vec::new()))];

    let home = Home::new("pictures-several");
    home.game_folder("pack/first-copy");
    home.game_folder("pack/second-copy");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::Typed(Which::Folder, home.games.join("pack")));
    let several = settled(&mut run, "the list", |screen| {
        matches!(screen.folder, Slot::Several { .. })
    });
    steps.push(("several", as_in_games(several, &home)));

    steps.push((
        "no-graphics-driver",
        picked_pair(
            "pictures-driver",
            vec![Problem::NoGraphicsDriver {
                maker: Maker::Nvidia,
                installed: false,
                package: Some("nvidia-open-dkms"),
                headers: Some("linux-zen-headers".to_owned()),
            }],
        ),
    ));
    steps.push((
        "no-pipewire",
        picked_pair(
            "pictures-pipewire",
            vec![Problem::MissingProgram {
                program: "pipewire",
                package: Some("pipewire"),
            }],
        ),
    ));

    let home = Home::new("pictures-exes");
    let game = home.game_folder("my-game");
    home.exe("my-game/game.exe");
    home.exe("my-game/bin/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::Typed(Which::Folder, game));
    let several = settled(&mut run, "the list", |screen| {
        matches!(screen.exe, Slot::Several { .. })
    });
    steps.push(("several-exes", as_in_games(several, &home)));

    let home = Home::new("pictures-typing");
    let mut run = Run::start(
        &home,
        &FakeCheck::finding(vec![Problem::NoDesktopPortal {
            package: Some("xdg-desktop-portal-gtk"),
        }]),
    );
    run.handle(Event::ChooseFolder);
    steps.push((
        "typing",
        settled(&mut run, "the box to type in", |screen| {
            matches!(screen.folder, Slot::Typing { .. })
        }),
    ));

    let home = Home::new("pictures-refused");
    let refused = home.game_folder("100%");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::Typed(Which::Folder, refused));
    let refusal = settled(&mut run, "the refusal", |screen| {
        matches!(screen.folder, Slot::Refused { .. })
    });
    steps.push(("refused", as_in_games(refusal, &home)));

    // A second launcher on the same settings, before any file is chosen.
    let home = Home::new("pictures-second");
    let mut first = Run::start(&home, &FakeCheck::default());
    settled(&mut first, "the first launcher", |_| true);
    let mut second = Run::start(&home, &FakeCheck::default());
    steps.push((
        "second-launcher",
        second.until("the refusal", |screen| {
            matches!(screen.stage, Stage::Blocked(_))
        }),
    ));

    steps.push((
        "searching",
        Screen {
            folder: Slot::Searching {
                path: PathBuf::from("/run/media/someone/Games/my-game"),
                slow: true,
            },
            stage: Stage::Ready,
            ..Screen::default()
        },
    ));
    steps
}

#[test]
fn each_step_is_drawn_tidy_and_readable_at_both_sizes() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13/connected");
    fs::create_dir_all(&dir).expect("create the picture folder");
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (step, screen) in steps() {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.point_at((1.0, 1.0));
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{step}-{width}x{height}.ppm")));
            opened.assert_tidy(&format!("{step} at {width}x{height}"));
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(
                    contrast >= 4.5,
                    "{step} at {width}x{height}: {contrast:.2} for {text:?}"
                );
            }
            for control in opened.controls() {
                assert!(!control.name.is_empty(), "{step}: a control without a name");
            }
            // What stops the game stands in the error colour, with a file still to choose too.
            // Advice does not, and gives way to a file still to choose.
            let both = screen.folder.path().is_some() && screen.exe.path().is_some();
            match (&screen.stage, both) {
                (Stage::Blocked(sentence), _) => {
                    assert_eq!(opened.text(sentence).color, [0xFE, 0xC4, 0xD7], "{step}");
                }
                (Stage::Advised(sentence), true) => {
                    assert_eq!(opened.text(sentence).color, [0xE1, 0xDE, 0xE0], "{step}");
                }
                _ => {}
            }
        }
    }
}

#[test]
fn the_steps_say_their_sentences() {
    let steps = steps();
    let stage = |name: &str| {
        steps
            .iter()
            .find(|(step, _)| *step == name)
            .map(|(_, screen)| screen.stage.clone())
            .expect("a step of that name")
    };
    assert_eq!(stage("found-both"), Stage::Ready);
    assert_eq!(
        stage("no-graphics-driver"),
        Stage::Blocked(
            "Your NVIDIA card has no usable driver. Install nvidia-open-dkms and \
             linux-zen-headers, then retry."
                .to_owned()
        )
    );
    assert_eq!(
        stage("no-pipewire"),
        Stage::Blocked("Game sound needs pipewire. Install pipewire and retry.".to_owned())
    );
    assert_eq!(
        stage("second-launcher"),
        Stage::Blocked("Another SixStar window is already open.".to_owned())
    );
}

#[test]
fn tab_reaches_each_listed_path_after_its_slot_and_enter_takes_it() {
    let steps = steps();
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for (step, slot, which) in [
        ("several", "Change game folder", Which::Folder),
        ("several-exes", "Choose exe", Which::Exe),
    ] {
        let (_, screen) = steps
            .iter()
            .find(|(name, _)| *name == step)
            .expect("the step");
        opened.display(screen);
        opened.clear_focus();
        opened.tab_to(slot);
        let Slot::Several { matches, .. } = (match which {
            Which::Folder => &screen.folder,
            Which::Exe => &screen.exe,
        }) else {
            panic!("{step}: no list");
        };
        for (index, found) in matches.iter().enumerate() {
            opened.headless.press(Key::Tab);
            assert_eq!(
                opened.focused().as_deref(),
                Some(found.path.to_string_lossy().as_ref()),
                "{step}"
            );
            opened.headless.press(Key::Return);
            assert_eq!(opened.events(), [Event::PickMatch(which, index)], "{step}");
        }
        // A click takes the first one too.
        let first = matches[0].path.to_string_lossy().into_owned();
        opened.headless.click(opened.control(&first).edges.centre());
        assert_eq!(opened.events(), [Event::PickMatch(which, 0)], "{step}");
    }
}

/// A list of `count` found paths in the slot `which`, and the control Tab reaches before it.
fn long_list(which: Which, count: usize) -> (Screen, &'static str) {
    let matches = |folder: &str, origin| {
        (0..count)
            .map(|index| Match {
                path: PathBuf::from(format!("/mnt/games/pack/{folder}-{index}")),
                origin,
            })
            .collect()
    };
    match which {
        Which::Folder => (
            Screen {
                folder: Slot::Several {
                    path: Some(PathBuf::from("/mnt/games/pack")),
                    sentence: "Multiple game folders found.".to_owned(),
                    matches: matches("copy", None),
                },
                ..Screen::default()
            },
            "Change game folder",
        ),
        Which::Exe => (
            Screen {
                folder: filled("/mnt/games/pack", Origin::Chosen),
                exe: Slot::Several {
                    path: None,
                    sentence: "Multiple exes found.".to_owned(),
                    matches: matches("bin", Some(Origin::FoundInside)),
                },
                ..Screen::default()
            },
            "Choose exe",
        ),
    }
}

#[test]
fn resizing_with_matches_keeps_the_hint_clear_of_the_chooser() {
    let opened = Opened::new(&Screen::default(), SIZES[1]);
    let (screen, _) = long_list(Which::Folder, 5);
    opened.display(&screen);
    for (width, height) in [SIZES[1], SIZES[0], SIZES[1]] {
        let picture = opened.headless.picture(width, height);
        let field = opened.control("Choose exe").edges;
        let (_, list) = row_and_box(&opened, &listed(Which::Folder, 0));
        assert!(list.bottom <= opened.text("Game exe").edges.top);
        let texts = opened.texts();
        let hint = texts
            .iter()
            .position(|text| field.contains(text.edges))
            .expect("the hint inside the empty field");
        let contrast = lowest_contrast(&opened, &picture, &texts, hint);
        assert!(contrast >= 4.5, "{width}x{height}: {contrast:.2}");
        let right = field.right as usize;
        let middle = field.centre().1 as usize;
        assert_eq!(
            picture.white_box(right - 24..right - 4, middle - 8..middle + 8),
            Some([right - 17, right - 14, middle - 4, middle + 3]),
            "{width}x{height}: chooser at the field edge"
        );
    }
}

/// Where the row of this path stands, and the box of the list it lies in, cut off or not.
fn row_and_box(opened: &Opened, path: &str) -> (Edges, Edges) {
    let row = opened.control(path).edges;
    let boxes = scroll_boxes(&opened.window);
    let list = boxes
        .into_iter()
        .find(|list| {
            list.bottom > list.top && list.left <= row.left && row.right <= list.right + 0.1
        })
        .unwrap_or_else(|| panic!("{path}: in no list"));
    (row, list)
}

fn assert_in_view(opened: &Opened, path: &str, what: &str) {
    let (row, list) = row_and_box(opened, path);
    assert!(
        list.contains(row),
        "{what}: {path} at {row:?} outside {list:?}"
    );
}

fn slot_name(which: Which) -> &'static str {
    match which {
        Which::Folder => "folder",
        Which::Exe => "exe",
    }
}

/// The bar of a list: the one painted shape right of its rows, inside its box.
fn bar_of(opened: &Opened, list: Edges) -> Option<Edges> {
    let mut bars: Vec<Edges> = painted(&opened.window)
        .into_iter()
        .filter(|shape| {
            shape.left >= list.right - 0.1
                && shape.right <= list.right + 10.1
                && shape.top >= list.top - 0.1
                && shape.bottom <= list.bottom + 0.1
        })
        .collect();
    assert!(bars.len() <= 1, "{bars:?}");
    bars.pop()
}

/// The keyboard is on `path`, whose row lies all inside its list's box with the white ring along
/// its top and bottom.
fn assert_focus_in_view(opened: &Opened, path: &str, (width, height): (u16, u16), what: &str) {
    const WHITE: [u8; 3] = [0xF9; 3];

    assert_eq!(opened.focused().as_deref(), Some(path), "{what}");
    assert_in_view(opened, path, what);
    let picture = opened.headless.picture(width, height);
    let (row, _) = row_and_box(opened, path);
    let (middle, _) = row.centre();
    assert_eq!(
        picture.pixel(middle as usize, row.top as usize),
        WHITE,
        "{what}: no ring along the top of {path}"
    );
    assert_eq!(
        picture.pixel(middle as usize, row.bottom as usize - 1),
        WHITE,
        "{what}: no ring along the bottom of {path}"
    );
}

#[test]
fn tab_brings_each_row_of_a_long_list_into_view_with_its_ring() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13/connected");
    fs::create_dir_all(&dir).expect("create the picture folder");
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        for (width, height) in SIZES {
            let what = format!("{} list at {width}x{height}", slot_name(which));
            let (screen, before) = long_list(which, 5);
            let Slot::Several { matches, .. } = (match which {
                Which::Folder => &screen.folder,
                Which::Exe => &screen.exe,
            }) else {
                panic!("{what}: no list");
            };
            let paths: Vec<String> = matches
                .iter()
                .map(|found| found.path.to_string_lossy().into_owned())
                .collect();
            opened.headless.resize(width, height);
            opened.display(&screen);
            opened.clear_focus();
            opened.tab_to(before);

            let visit = |index: usize, key: Key| {
                opened.headless.press(key);
                opened.settle();
                assert_focus_in_view(&opened, &paths[index], (width, height), &what);
                opened.assert_tidy(&what);
                opened.headless.press(Key::Return);
                assert_eq!(opened.events(), [Event::PickMatch(which, index)], "{what}");
            };
            for index in 0..paths.len() {
                visit(index, Key::Tab);
            }
            let slot = slot_name(which);
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("long-{slot}-list-{width}x{height}.ppm")));
            for index in (0..paths.len() - 1).rev() {
                visit(index, Key::Backtab);
            }
        }
    }
}

#[test]
fn a_long_list_shows_a_bar_and_scrolls_by_wheel_and_drag() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        // Rows each size shows, and the share of five rows that is in view.
        for ((width, height), (shown, share)) in SIZES.into_iter().zip([(3, 0.6), (2, 0.4)]) {
            let what = format!("{} list at {width}x{height}", slot_name(which));

            // A list that fits shows every row and no bar.
            let (screen, _) = long_list(which, shown);
            opened.headless.resize(width, height);
            opened.display(&screen);
            let name = |index: usize| match which {
                Which::Folder => format!("/mnt/games/pack/copy-{index}"),
                Which::Exe => format!("/mnt/games/pack/bin-{index}"),
            };
            for index in 0..shown {
                assert_in_view(&opened, &name(index), &what);
            }
            let (_, list) = row_and_box(&opened, &name(0));
            assert_eq!(
                bar_of(&opened, list),
                None,
                "{what}: a bar on a list that fits"
            );

            // Five rows: the bar covers the share in view, and moves with the list.
            let (screen, before) = long_list(which, 5);
            opened.display(&screen);
            let (_, list) = row_and_box(&opened, &name(0));
            let shown_bar = bar_of(&opened, list).unwrap_or_else(|| panic!("{what}: no bar"));
            assert!(
                ((shown_bar.bottom - shown_bar.top) / (list.bottom - list.top) - share).abs()
                    < 0.01,
                "{what}: {shown_bar:?} in {list:?}"
            );
            assert!(
                (shown_bar.top - list.top).abs() < 0.5,
                "{what}: {shown_bar:?}"
            );

            // The wheel brings the last row into view and the bar to the bottom.
            opened.headless.scroll(list.centre(), -5.0 * 46.0);
            assert_in_view(&opened, &name(4), &format!("{what}, after the wheel"));
            let moved = bar_of(&opened, list).unwrap_or_else(|| panic!("{what}: no bar"));
            assert!(
                (moved.bottom - list.bottom).abs() < 0.5,
                "{what}: {moved:?}"
            );

            // Tab after the wheel brings the first row back.
            opened.clear_focus();
            opened.tab_to(before);
            opened.headless.press(Key::Tab);
            opened.settle();
            assert_eq!(opened.focused(), Some(name(0)), "{what}");
            assert_in_view(&opened, &name(0), &format!("{what}, Tab after the wheel"));

            // The wheel turns over the bar too.
            let at = bar_of(&opened, list).unwrap_or_else(|| panic!("{what}: no bar"));
            opened.headless.scroll(at.centre(), -5.0 * 46.0);
            assert_in_view(
                &opened,
                &name(4),
                &format!("{what}, after the wheel on the bar"),
            );

            // Dragging the rows down brings the first one back, and picks nothing.
            opened.headless.drag(
                (list.centre().0, list.top + 10.0),
                (list.centre().0, list.bottom + 230.0),
            );
            assert_in_view(&opened, &name(0), &format!("{what}, after the drag"));
            assert_eq!(opened.events(), [], "{what}: the drag picked a row");

            // Dragging the bar down moves the list as far as the bar moves.
            let at = bar_of(&opened, list).unwrap_or_else(|| panic!("{what}: no bar"));
            opened
                .headless
                .drag(at.centre(), (at.centre().0, list.bottom + 50.0));
            assert_in_view(&opened, &name(4), &format!("{what}, after the bar's drag"));
            assert_eq!(opened.events(), [], "{what}: the bar's drag picked a row");
        }
    }
}

/// The path of row `index` in a list of [`long_list`].
fn listed(which: Which, index: usize) -> String {
    match which {
        Which::Folder => format!("/mnt/games/pack/copy-{index}"),
        Which::Exe => format!("/mnt/games/pack/bin-{index}"),
    }
}

/// Shows a new five-row list in the slot `which` at this size, puts the keyboard on row `row` by
/// Tab, and returns the list's box.
fn tab_into_long_list(
    opened: &Opened,
    which: Which,
    (width, height): (u16, u16),
    row: usize,
) -> Edges {
    let (screen, before) = long_list(which, 5);
    opened.headless.resize(width, height);
    opened.display(&Screen::default());
    opened.display(&screen);
    opened.clear_focus();
    opened.tab_to(before);
    for _ in 0..=row {
        opened.headless.press(Key::Tab);
    }
    opened.settle();
    let path = listed(which, row);
    assert_eq!(opened.focused(), Some(path.clone()), "Tab into the list");
    row_and_box(opened, &path).1
}

/// A way to move a list without the keyboard.
#[derive(Clone, Copy, Debug)]
enum Scroll {
    Wheel,
    DragRows,
    DragBar,
}

#[test]
fn a_list_scrolled_away_from_the_keyboard_leaves_it_on_a_row_in_view() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        // The first row all in view once five rows are scrolled to their end, and a row that a
        // short turn of the wheel leaves in view.
        for (size, (first, stays)) in SIZES.into_iter().zip([(2, 2), (3, 1)]) {
            let (slot, (width, height)) = (slot_name(which), size);
            for how in [Scroll::Wheel, Scroll::DragRows, Scroll::DragBar] {
                let what = format!("{slot} list at {width}x{height}, {how:?}");
                let list = tab_into_long_list(&opened, which, size, 0);
                let (x, _) = list.centre();
                match how {
                    Scroll::Wheel => opened.headless.scroll(list.centre(), -5.0 * 46.0),
                    Scroll::DragRows => opened
                        .headless
                        .drag((x, list.bottom - 10.0), (x, list.top - 230.0)),
                    Scroll::DragBar => {
                        let bar = bar_of(&opened, list).unwrap_or_else(|| panic!("{what}: no bar"));
                        opened
                            .headless
                            .drag(bar.centre(), (bar.centre().0, list.bottom + 50.0));
                    }
                }
                opened.settle();
                let end = format!("{what}: not at the end");
                assert_in_view(&opened, &listed(which, 4), &end);
                assert_focus_in_view(&opened, &listed(which, first), size, &what);
                opened.headless.press(Key::Return);
                assert_eq!(opened.events(), [Event::PickMatch(which, first)], "{what}");
            }

            // A turn that leaves the row in view leaves the keyboard on it.
            let what = format!("{slot} list at {width}x{height}, a short turn");
            let list = tab_into_long_list(&opened, which, size, stays);
            opened.headless.scroll(list.centre(), -20.0);
            opened.settle();
            let (top_row, list) = row_and_box(&opened, &listed(which, 0));
            assert!(!list.contains(top_row), "{what}: not turned");
            assert_focus_in_view(&opened, &listed(which, stays), size, &what);
            opened.headless.press(Key::Return);
            assert_eq!(opened.events(), [Event::PickMatch(which, stays)], "{what}");
        }
    }
}

#[test]
fn a_lower_window_leaves_the_keyboard_on_a_row_in_view() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        // Three rows fit at 680 high and two at 560.
        for (from, to) in [
            ((1000, 680), (1000, 560)),
            ((760, 680), (760, 560)),
            (SIZES[0], SIZES[1]),
        ] {
            // The third row leaves the box and the keyboard goes to the last row in it; the
            // second stays in the box and keeps the keyboard.
            for (row, wanted) in [(2, 1), (1, 1)] {
                let what = format!(
                    "{} list, row {row}, {}x{} to {}x{}",
                    slot_name(which),
                    from.0,
                    from.1,
                    to.0,
                    to.1
                );
                tab_into_long_list(&opened, which, from, row);
                opened.headless.resize(to.0, to.1);
                opened.settle();
                assert_focus_in_view(&opened, &listed(which, wanted), to, &what);
                opened.headless.press(Key::Return);
                assert_eq!(opened.events(), [Event::PickMatch(which, wanted)], "{what}");
            }
        }
    }
}

#[test]
fn a_new_list_of_the_same_length_opens_at_its_top() {
    let opened = Opened::new(&Screen::default(), SIZES[0]);
    for which in [Which::Folder, Which::Exe] {
        for size in SIZES {
            let what = format!("{} list at {}x{}", slot_name(which), size.0, size.1);
            let (screen, _) = long_list(which, 5);
            opened.headless.resize(size.0, size.1);
            opened.display(&Screen::default());
            opened.display(&screen);
            let (_, list) = row_and_box(&opened, &listed(which, 0));
            opened.headless.scroll(list.centre(), -5.0 * 46.0);

            // The same list shown again stays where the person scrolled it.
            opened.display(&screen);
            assert_in_view(&opened, &listed(which, 4), &format!("{what}, shown again"));

            let mut other = screen;
            if let Slot::Several { matches, .. } = match which {
                Which::Folder => &mut other.folder,
                Which::Exe => &mut other.exe,
            } {
                for found in matches {
                    found.path.as_mut_os_string().push("-other");
                }
            }
            opened.display(&other);
            assert_in_view(&opened, &format!("{}-other", listed(which, 0)), &what);
            let bar = bar_of(&opened, list).unwrap_or_else(|| panic!("{what}: no bar"));
            assert!(
                (bar.top - list.top).abs() < 0.5,
                "{what}: {bar:?} in {list:?}"
            );
        }
    }
}

#[test]
fn a_typed_path_is_handed_over_with_enter() {
    let steps = steps();
    let (_, typing) = steps
        .iter()
        .find(|(name, _)| *name == "typing")
        .expect("the typing step");
    let opened = Opened::new(typing, SIZES[1]);
    opened.settle();
    opened.clear_focus();
    assert_eq!(
        opened.tab_past_rail().as_deref(),
        Some("Game folder path"),
        "the first stop after the rail"
    );
    let field: Vec<_> = opened
        .nodes()
        .into_iter()
        .filter(|node| node.name == "Game folder path")
        .map(|node| node.role)
        .collect();
    assert_eq!(field, [AccessibleRole::TextInput]);
    opened.headless.type_text("/mnt/games/my-game");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Typed(
            Which::Folder,
            PathBuf::from("/mnt/games/my-game")
        )]
    );
}
