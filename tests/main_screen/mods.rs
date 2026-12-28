use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use i_slint_core::items::AccessibleRole;
use sixstar::engine::state::Settings;
use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, Event, ModAction, ModCard, ModTyping, ModWarning, Mods, Page,
    Screen, Stage,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{self, Edges};
use crate::harness::{FakeCheck, Home, Run};
use crate::look::lowest_contrast;
use crate::opened::Opened;

fn page(cards: Vec<ModCard>) -> Screen {
    Screen {
        page: Page::Mods,
        mods: Mods {
            cards,
            ..Mods::default()
        },
        ..screens::found()
    }
}

fn listed() -> ModCard {
    ModCard {
        key: "list:1".into(),
        id: "night-lights".into(),
        name: "Night lights".into(),
        line: "Adds a softer glow to street lights.".into(),
        source: "Curated".into(),
        credits: "MIT  /  Light kit".into(),
        maker: "Light kit".into(),
        group: "Lights".into(),
        tested: true,
        ..ModCard::default()
    }
}

fn local() -> ModCard {
    ModCard {
        key: "local:1".into(),
        id: "local-1".into(),
        name: "Night lights".into(),
        source: "Local".into(),
        enabled: Some(true),
        ..ModCard::default()
    }
}

fn choose(opened: &Opened) -> i32 {
    opened.invoke("Add mod");
    opened.settle();
    opened.invoke("Choose a mod folder");
    opened.settle();
    let [Event::Mod(ModAction::ChooseFolder(number))] = &opened.events()[..] else {
        panic!("one folder request")
    };
    *number
}

/// The question before a mod of the person's own is added stands in the window, with the keyboard
/// on its safe answer.
fn asks_to_add(opened: &Opened) {
    assert!(opened.control("Add").enabled);
    assert!(opened.control("Don't add").enabled);
    assert_eq!(opened.focused().as_deref(), Some("Don't add"));
}

fn warning(request: i32) -> Screen {
    let mut screen = page(vec![]);
    screen.mods.warning = Some(ModWarning {
        request,
        name: "Night lights".into(),
        count: 2,
    });
    screen
}

#[test]
fn the_first_tab_draws_the_ring_and_the_whole_toggle_reports_once() {
    let opened = Opened::new(&page(vec![local(), listed()]), SIZES[0]);
    opened.clear_focus();
    let idle = opened.headless.picture(1000, 680);
    let row = opened.control("Night lights, Local");
    assert_eq!(
        (row.role, row.checked),
        (AccessibleRole::Switch, Some(true))
    );
    opened.tab_to(&row.name);
    let focused = opened.headless.picture(1000, 680);
    let ring = focused.difference(&idle).expect("first Tab draws a ring");
    assert!(row.edges.contains(ring));
    let (x, _) = ring.centre();
    assert_eq!(focused.pixel(x as usize, ring.top as usize), [0xf9; 3]);
    let action = Event::Mod(ModAction::Enable(local().key, false));
    for key in [Key::Space, Key::Return] {
        opened.headless.press(key);
        assert_eq!(opened.events(), std::slice::from_ref(&action));
    }
    opened.invoke(&row.name);
    assert_eq!(opened.events(), std::slice::from_ref(&action));
    for point in [
        (row.edges.left + 8.0, row.edges.top + 9.0),
        row.edges.centre(),
        (x, ring.centre().1),
    ] {
        opened.headless.click(point);
        assert_eq!(opened.events(), std::slice::from_ref(&action));
    }
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(opened.headless.picture(1000, 680).difference(&idle), None);
    opened.invoke("Install Night lights");
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Install(listed().key))]
    );
    opened.invoke("Remove Night lights, Local");
    opened.settle();
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    opened.invoke("Remove");
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Remove(local().key))]
    );
}

#[test]
fn the_safe_answer_and_escape_return_to_add_without_accepting_or_reopening() {
    let opened = Opened::new(&page(vec![]), SIZES[1]);
    for key in [Key::Escape, Key::Return] {
        let number = choose(&opened);
        opened.display(&warning(number));
        asks_to_add(&opened);
        opened.headless.press(key);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("Add mod"));
        assert_eq!(opened.events(), [Event::Mod(ModAction::Discard(number))]);
        opened.display(&warning(number));
        assert_eq!(opened.focused().as_deref(), Some("Add mod"));
        assert_eq!(opened.events(), []);
    }
    let number = choose(&opened);
    opened.display(&warning(number));
    opened.invoke("Add");
    opened.display(&warning(number));
    assert_eq!(opened.events(), [Event::Mod(ModAction::Confirm(number))]);
    assert!(opened.control("Add mod").enabled);
}

#[test]
fn closing_over_a_warning_discards_it_without_a_confirmation() {
    let opened = Opened::new(&page(vec![]), SIZES[1]);
    let request = choose(&opened);
    opened.display(&warning(request));
    asks_to_add(&opened);
    opened.headless.close();
    assert_eq!(opened.events(), [Event::Mod(ModAction::Discard(request))]);
}

#[test]
fn a_late_selection_never_replaces_a_build_question_or_its_keyboard() {
    let opened = Opened::new(&page(vec![]), SIZES[0]);
    let number = choose(&opened);
    let mut builds = screens::found();
    builds.page = Page::Builds;
    builds.builds.consents.push("1".into());
    builds.builds.cards.push(BuildCard {
        id: BuildRef::Id("square".into()),
        source: BuildSource::Maker,
        name: "Square".into(),
        line: "Compact build".into(),
        version: None,
        installed: false,
        offer: None,
        ask_first: true,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    });
    opened.display(&builds);
    assert_eq!(opened.events(), [Event::Mod(ModAction::Discard(number))]);
    opened.invoke("Install Square");
    opened.settle();
    opened.tab_to("Install");
    let before = opened.words();
    builds.mods = warning(number).mods;
    opened.display(&builds);
    assert_eq!(opened.words(), before);
    assert_eq!(opened.focused().as_deref(), Some("Install"));
    opened.headless.press(Key::Return);
    let install = Event::InstallBuild(BuildRef::Id("square".into()), "1".into(), true);
    assert_eq!(opened.events(), [install]);
    opened.display(&warning(number));
    assert!(opened.control("Add mod").enabled);
}

#[test]
fn a_folder_round_trip_consumes_the_request_before_a_late_warning() {
    let mut screen = page(vec![local()]);
    screen.more.folders.data_folder = Some("/data/first".into());
    let opened = Opened::new(&screen, SIZES[1]);
    let old = choose(&opened);
    let mut other = screen.clone();
    other.more.folders.data_folder = Some("/data/second".into());
    opened.display(&other);
    opened.display(&screen);
    assert_eq!(opened.events(), [Event::Mod(ModAction::Discard(old))]);
    let before = (opened.focused(), opened.words());
    screen.mods.warning = warning(old).mods.warning;
    opened.display(&screen);
    assert_eq!((opened.focused(), opened.words()), before);
    assert_eq!(opened.events(), []);
    let fresh = choose(&opened);
    assert_ne!(fresh, old);
    opened.display(&screen);
    assert!(opened.control("Add mod").enabled);
    screen.mods.warning = warning(fresh).mods.warning;
    opened.display(&screen);
    asks_to_add(&opened);
    opened.invoke("Add");
    opened.display(&screen);
    assert_eq!(opened.events(), [Event::Mod(ModAction::Confirm(fresh))]);
}

#[test]
fn leaving_discards_the_request_before_a_queued_screen_can_take_focus() {
    let screen = page(vec![]);
    let opened = Opened::new(&screen, SIZES[0]);
    let number = choose(&opened);
    opened.invoke_place("Builds");
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Discard(number)), Event::OpenBuilds]
    );
    let before = (opened.words(), opened.focused());
    opened.display(&warning(number));
    assert_eq!((opened.words(), opened.focused()), before);
    opened.display(&screens::found());
    opened.display(&screen);
    assert_eq!(opened.events(), []);
    let fresh = choose(&opened);
    let mut late = screen;
    late.mods.request = Some(number);
    late.mods.problem = Some("Rejected selection".into());
    late.mods.status = Some("Inspecting".into());
    let before = (opened.words(), opened.focused());
    opened.display(&late);
    assert_eq!((opened.words(), opened.focused()), before);
    opened.display(&warning(fresh));
    asks_to_add(&opened);
    opened.invoke("Add");
    assert_eq!(opened.events(), [Event::Mod(ModAction::Confirm(fresh))]);
}

/// The window for a mod can stay unanswered for good. "Add mod" goes on working beside it: another
/// window is asked for, and the first request is discarded.
#[test]
fn a_silent_window_for_a_mod_leaves_add_mod_working() {
    let mut screen = page(vec![]);
    let opened = Opened::new(&screen, SIZES[0]);
    let number = choose(&opened);
    screen.mods.request = Some(number);
    screen.mods.status = Some("Choosing a mod".into());
    screen.mods.choosing = true;
    opened.display(&screen);
    opened.invoke("Add mod");
    opened.settle();
    opened.invoke("Choose a mod folder");
    opened.settle();
    assert_eq!(
        opened.events(),
        [
            Event::Mod(ModAction::Discard(number)),
            Event::Mod(ModAction::ChooseFolder(number + 1))
        ]
    );
}

#[test]
fn another_question_even_when_cancelled_consumes_the_selection() {
    let screen = page(vec![local()]);
    let opened = Opened::new(&screen, SIZES[1]);
    let number = choose(&opened);
    opened.invoke("Remove Night lights, Local");
    opened.settle();
    assert_eq!(opened.events(), [Event::Mod(ModAction::Discard(number))]);
    opened.headless.press(Key::Escape);
    opened.settle();
    let focused = opened.focused();
    let mut late = screen;
    late.mods.warning = warning(number).mods.warning;
    opened.display(&late);
    assert_eq!(opened.focused(), focused);
    assert!(opened.control("Add mod").enabled);
    assert_eq!(opened.events(), []);
}

#[test]
fn busy_and_unavailable_cards_do_not_take_a_second_action() {
    let mut screen = page(vec![local(), listed()]);
    screen.mods.cards[1].work = Some("Downloading: 41%".into());
    screen.mods.cards[1].cancel = true;
    let opened = Opened::new(&screen, SIZES[1]);
    for name in [
        "Night lights, Local",
        "Remove Night lights, Local",
        "Add mod",
    ] {
        assert!(!opened.control(name).enabled);
        opened.invoke(name);
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), []);
    }
    opened.invoke("Cancel the install of Night lights");
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Cancel(listed().key))]
    );
    screen.mods.cards[1] = listed();
    screen.mods.status = Some("Game running".into());
    opened.display(&screen);
    opened.invoke("Install Night lights");
    assert_eq!(opened.events(), []);
}

fn capture(opened: &Opened, state: &str) {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13/mods");
    fs::create_dir_all(&folder).expect("create the picture folder");
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&folder.join(format!("{state}-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(state);
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast(opened, &picture, &texts, index);
            assert!(contrast >= 4.5, "{state}: {contrast} for {text:?}");
        }
    }
}

/// U3: "Add mod" without a chooser gives a box to type the path, as Play and Folders do, and a
/// typed path is inspected and confirmed like a chosen one.
#[test]
fn without_a_chooser_a_mod_path_is_typed_in_a_box_and_taken() {
    let opened = Opened::new(&page(vec![]), SIZES[0]);
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13/mods");
    fs::create_dir_all(&folder).expect("create the picture folder");
    for (width, height) in SIZES {
        let home = Home::new(&format!("mods-typed-{width}"));
        let mut kept = Settings::default();
        kept.game_folder = Some(home.game_folder("my-game"));
        kept.game_exe = Some(home.exe("my-game/game.exe"));
        kept.save(&home.folders().config).expect("keep the game");
        let file = home.file("kit/shade.dll", b"shade");
        let mut run = Run::start(&home, &FakeCheck::default());
        run.until("ready", |screen| screen.stage == Stage::Ready);
        run.handle(Event::OpenMods);
        let mods_page = run.until("the Mods page", |screen| screen.page == Page::Mods);

        opened.headless.resize(width, height);
        opened.display(&mods_page);
        opened.clear_focus();
        let add = opened.control("Add mod").edges;
        opened.headless.click(add.centre());
        opened.settle();
        let file_button = opened.control("Choose a mod file").edges;
        opened.headless.click(file_button.centre());
        opened.settle();
        let events = opened.events();
        let [Event::Mod(ModAction::ChooseFile(request))] = events.as_slice() else {
            panic!("one choose request: {events:?}")
        };
        let request = *request;
        run.handle(Event::Mod(ModAction::ChooseFile(request)));

        let typing = run.until("the box to type a mod path in", |screen| {
            screen.mods.typing.is_some()
        });
        let Some(ModTyping { folder: false, why }) = &typing.mods.typing else {
            panic!(
                "{width}x{height}: a box for a file: {:?}",
                typing.mods.typing
            )
        };
        assert!(why.contains("xdg-desktop-portal"), "{why}");
        opened.display(&typing);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Mod path"),
            "{width}x{height}: the box takes the typing at once"
        );
        let why = opened.text(why);
        assert!(!why.is_cut && !why.is_clipped, "{why:?}");
        opened.assert_tidy_in_view(&format!(
            "the box to type a mod path in at {width}x{height}"
        ));
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        opened
            .headless
            .picture(width, height)
            .write(&folder.join(format!("mods-path-box-{width}x{height}.ppm")));
        assert_eq!(opened.events(), [], "the box was left");

        let path = file.display().to_string();
        opened.headless.type_text(&path);
        assert_eq!(opened.field("Mod path").value, path);
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::Mod(ModAction::Typed(file.clone()))]
        );
        run.handle(Event::Mod(ModAction::Typed(file)));

        let warned = run.until("the question about the typed mod", |screen| {
            screen
                .mods
                .warning
                .as_ref()
                .is_some_and(|warning| warning.request == request)
        });
        opened.display(&warned);
        opened.settle();
        asks_to_add(&opened);
        opened.invoke("Add");
        opened.settle();
        assert_eq!(opened.events(), [Event::Mod(ModAction::Confirm(request))]);
        run.handle(Event::Mod(ModAction::Confirm(request)));
        let installed = run.until(
            "the mod installed",
            |screen| matches!(screen.mods.cards.as_slice(), [card] if card.enabled == Some(true)),
        );
        assert_eq!(installed.mods.cards[0].name, "shade.dll");
        assert_eq!(installed.mods.cards[0].source, "Local");
        let active = home
            .folders()
            .data
            .join("tools/.mods/current/active/shade.dll");
        assert_eq!(fs::read(&active).expect("the mod copied"), b"shade");
    }
}

/// F4, F5, F6: a typed mod path that is missing, relative or the other kind says why on the page,
/// names the kind wanted, and gives the keyboard back to "Add mod".
#[test]
fn a_mod_path_problem_names_what_is_wrong_and_gives_the_keyboard_back() {
    let opened = Opened::new(&page(vec![]), SIZES[0]);
    let home = Home::new("mod-path-problems");
    let file = home.file("kit/shade.dll", b"shade");
    let folder = home.root.join("mod-folder");
    fs::create_dir_all(&folder).expect("make the mod folder");
    let mut kept = Settings::default();
    kept.game_folder = Some(home.game_folder("my-game"));
    kept.game_exe = Some(home.exe("my-game/game.exe"));
    kept.save(&home.folders().config).expect("keep the game");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("ready", |screen| screen.stage == Stage::Ready);
    run.handle(Event::OpenMods);
    let mods_page = run.until("the Mods page", |screen| screen.page == Page::Mods);
    opened.display(&mods_page);

    let mut problems = Vec::new();
    let mut refused = None;
    for (name, folder_choice, path) in [
        ("path-missing", false, home.root.join("absent/shade.dll")),
        ("path-relative", false, PathBuf::from("kit/shade.dll")),
        ("path-wrong-kind-file", false, folder),
        ("path-wrong-kind-folder", true, file),
    ] {
        opened.clear_focus();
        let add = opened.control("Add mod").edges;
        opened.headless.click(add.centre());
        opened.settle();
        let choose_name = if folder_choice {
            "Choose a mod folder"
        } else {
            "Choose a mod file"
        };
        let button = opened.control(choose_name).edges;
        opened.headless.click(button.centre());
        opened.settle();
        let events = opened.events();
        // A new choice first lets go of the path refused before it.
        let (discarded, request) = match events.as_slice() {
            [before @ .., Event::Mod(ModAction::ChooseFile(request))] if !folder_choice => {
                (before, *request)
            }
            [before @ .., Event::Mod(ModAction::ChooseFolder(request))] if folder_choice => {
                (before, *request)
            }
            other => panic!("{name}: one choose request: {other:?}"),
        };
        let expected = refused.map(|before| Event::Mod(ModAction::Discard(before)));
        assert_eq!(discarded, expected.as_slice(), "{name}");
        refused = Some(request);
        for event in events {
            run.handle(event);
        }
        let typing = run.until("the box to type in", |screen| screen.mods.typing.is_some());
        opened.display(&typing);
        assert_eq!(opened.focused().as_deref(), Some("Mod path"), "{name}");
        let text = path.display().to_string();
        opened.headless.type_text(&text);
        assert_eq!(opened.field("Mod path").value, text, "{name}");
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::Mod(ModAction::Typed(path.clone()))],
            "{name}"
        );
        run.handle(Event::Mod(ModAction::Typed(path)));
        let failed = run.until("the path refused", |screen| screen.mods.problem.is_some());
        opened.display(&failed);
        let problem = failed.mods.problem.expect("the sentence");
        assert!(
            opened.words().iter().any(|drawn| drawn == &problem),
            "{name}: {problem} not shown"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Add mod"),
            "{name}: the keyboard stayed in the closed box"
        );
        capture(&opened, name);
        problems.push(problem);
    }
    let [missing, relative, wrong_file, wrong_folder]: [String; 4] =
        problems.try_into().expect("four sentences");
    assert_ne!(missing, relative, "a relative path is named as such");
    assert_ne!(missing, wrong_file, "a wrong kind is named as such");
    assert_ne!(relative, wrong_file, "a wrong kind is named as such");
    assert_ne!(
        wrong_file, wrong_folder,
        "each kind asks for the kind it needs"
    );

    let mut failed_box = page(vec![]);
    failed_box.mods.typing = Some(ModTyping {
        folder: false,
        why: "The file chooser failed. Type the path instead.".to_owned(),
    });
    opened.display(&failed_box);
    capture(&opened, "path-box-failed");
}

#[test]
fn mod_page_pictures_cover_the_empty_list_actions_and_each_question() {
    let opened = Opened::new(&page(vec![]), SIZES[0]);
    capture(&opened, "empty");
    let request = choose(&opened);
    opened.display(&warning(request));
    capture(&opened, "local-warning");
    opened.headless.press(Key::Escape);
    opened.settle();
    let mut off = local();
    off.enabled = Some(false);
    let mut busy = listed();
    busy.work = Some("Downloading: 41%".into());
    busy.progress = Some(41);
    busy.cancel = true;
    let mut conflict = off.clone();
    conflict.problem = Some("Street glow (curated) already uses light.dll.".into());
    let mut on = listed();
    on.name = "Street glow".into();
    on.enabled = Some(true);
    let mut failed = listed();
    failed.name = "Soft mist".into();
    failed.problem = Some("Download interrupted.".into());
    for (name, cards) in [
        ("busy", vec![busy, local()]),
        ("installed-on", vec![local(), listed()]),
        ("installed-off", vec![off.clone(), listed()]),
        ("conflict", vec![on.clone(), conflict]),
        ("failure", vec![on, off, listed(), failed]),
    ] {
        opened.display(&page(cards));
        opened.clear_focus();
        capture(&opened, name);
    }
    opened.invoke("Remove Night lights, Local");
    opened.settle();
    capture(&opened, "removal");
}

/// E1, E2: a badge's tip stands beside the name line, clear of the card's second line and the
/// card below; a cut name's tip stands under its card, from the card's left edge; and the pointer
/// on either lights the whole card as its name does.
#[test]
fn a_mod_badges_tip_stands_beside_its_name_and_a_cut_name_under_its_card() {
    let mut card = local();
    card.line = "Adds a softer glow to street lights.".into();
    let opened = Opened::new(&page(vec![card.clone()]), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&page(vec![card.clone()]));
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let row = opened.control("Night lights, Local");
        let name = opened.text("Night lights");
        let line = opened.text("Adds a softer glow to street lights.");
        let badge = opened
            .nodes()
            .into_iter()
            .find(|node| node.role == AccessibleRole::Image && node.name == "Local")
            .unwrap_or_else(|| panic!("{what}: no badge"));
        let rest = opened.headless.picture(width, height);
        let edge = captured_edge(&rest, row.edges);
        opened.headless.point_at(badge.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on the badge"));
        opened.text("Your own file. SixStar doesn't check it.");
        assert!(
            tip.left >= badge.edges.right + 10.0,
            "{what}: the badge's tip is not beside the name line: {tip:?} beside {badge:?}"
        );
        assert!(
            tip.top < name.edges.bottom && tip.bottom > name.edges.top,
            "{what}: the badge's tip stands off the name line: {tip:?} beside {name:?}"
        );
        assert!(
            !tip.overlaps(line.edges),
            "{what}: the badge's tip covers the second line: {tip:?} over {line:?}"
        );
        let hovered = opened.headless.picture(width, height);
        assert_ne!(
            captured_edge(&hovered, row.edges),
            edge,
            "{what}: the badge does not light its card"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }

    let long = "A Very Long Mod Name With Wide Letters WWWW MMMM WWWW MMMM WWWW MMMM WWWW MMMM \
                WWWW MMMM";
    for (width, height) in SIZES {
        let mut named = card.clone();
        named.name = long.into();
        opened.display(&page(vec![named]));
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let row = opened.control(&format!("{long}, Local"));
        let cut = opened
            .texts()
            .into_iter()
            .find(|text| text.text == long && text.is_cut)
            .unwrap_or_else(|| panic!("{what}: the long name is not cut"));
        opened.headless.point_at(cut.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on the cut name"));
        let whole = opened
            .texts()
            .into_iter()
            .find(|text| text.text == long && !text.is_cut)
            .unwrap_or_else(|| panic!("{what}: the whole name is not in a tip"));
        assert!(!whole.is_clipped, "{what}: {whole:?}");
        assert!(
            (tip.left - row.edges.left).abs() <= 1.5,
            "{what}: the tip does not start at the card's left edge: {tip:?} beside {row:?}"
        );
        assert!(
            tip.top >= row.edges.bottom + 2.0,
            "{what}: the tip is not under the card: {tip:?} beside {row:?}"
        );
    }
}

/// T13: a mod's Remove tips straight above its own glyph, centred, 3 px away, and never over the
/// switch.
#[test]
fn a_mods_remove_tips_above_its_own_glyph_and_never_over_the_switch() {
    let opened = Opened::new(&page(vec![local()]), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&page(vec![local()]));
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let remove = opened.control("Remove Night lights, Local");
        opened.headless.point_at(remove.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        opened.text("Remove");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on Remove"));
        assert!(
            tip.bottom <= remove.edges.top + 1.0,
            "{what}: the tip is not above the glyph: {tip:?} beside {remove:?}"
        );
        assert!(
            (tip.centre().0 - remove.edges.centre().0).abs() <= 1.5,
            "{what}: the tip is not centred on the glyph: {tip:?} on {remove:?}"
        );
    }
}

const GROUPS: [&str; 8] = [
    "Weather", "Menus", "Driving", "Fixes", "Clothing", "Radio", "Missions", "Tools",
];
const LONG_NAME: &str = "A wide glowing lamp for every street now";
const LONG_LINE: &str = "Adds a softer glow to street lights, lamps, signs and headlights across the city at night time.";
const LONG_MAKER: &str = "The Weather and Lights Building Workshop";
const TESTED_NAME: &str = "A bright glowing lamp for every street";

fn catalogue_name(index: usize) -> String {
    if index == 3 {
        LONG_NAME.to_owned()
    } else {
        format!("Lamp kit {}", index + 1)
    }
}

/// Sixty invented mods in eight groups whose order is not alphabetical, with the longest name,
/// line and maker among them.
fn catalogue() -> Vec<ModCard> {
    let makers = [
        "Alder Works",
        "Bram Studio",
        "Cedar Labs",
        "Dune Smith",
        "Ember House",
        "Fern Press",
        "Gale Crew",
        "Harbour Set",
    ];
    (0..60)
        .map(|index| {
            let group = GROUPS[index % GROUPS.len()];
            let name = catalogue_name(index);
            let line = if index == 3 {
                LONG_LINE.to_owned()
            } else {
                format!("Adds a softer glow to street lights in {group}.")
            };
            let maker = if index == 4 {
                LONG_MAKER.to_owned()
            } else {
                makers[(index / 2) % makers.len()].to_owned()
            };
            ModCard {
                key: format!("list:{}", index + 1),
                id: format!("mod-{}", index + 1),
                name,
                line,
                source: "Curated".into(),
                credits: format!("MIT  /  {maker}"),
                maker,
                group: group.to_owned(),
                tested: true,
                ..ModCard::default()
            }
        })
        .collect()
}

/// The order the page lists offers in: groups by their first entry, cards by their place.
fn offer_order(cards: &[ModCard]) -> Vec<usize> {
    let mut groups: Vec<&str> = Vec::new();
    for card in cards {
        if card.source == "Curated" && !groups.contains(&card.group.as_str()) {
            groups.push(card.group.as_str());
        }
    }
    let mut order = Vec::new();
    for group in groups {
        for (index, card) in cards.iter().enumerate() {
            if card.enabled.is_none() && card.source == "Curated" && card.group == group {
                order.push(index);
            }
        }
    }
    order
}

fn three_installed() -> Screen {
    let mut cards = catalogue();
    for index in [0, 1, 2] {
        cards[index].enabled = Some(true);
    }
    page(cards)
}

fn search_screen() -> Screen {
    let card = |key: &str, id: &str, name: &str, line: &str, maker: &str, group: &str| ModCard {
        key: key.into(),
        id: id.into(),
        name: name.into(),
        line: line.into(),
        source: "Curated".into(),
        credits: format!("MIT  /  {maker}"),
        maker: maker.into(),
        group: group.into(),
        tested: true,
        ..ModCard::default()
    };
    page(vec![
        ModCard {
            key: "local:1".into(),
            id: "home-kit".into(),
            name: "Home kit".into(),
            source: "Local".into(),
            enabled: Some(true),
            ..ModCard::default()
        },
        card(
            "list:2",
            "name-only",
            "Ripple glow",
            "Shows the road ahead.",
            "Alder",
            "Driving",
        ),
        card(
            "list:3",
            "line-only",
            "Fog lamps",
            "Adds a broad lantern beam.",
            "Alder",
            "Driving",
        ),
        card(
            "list:4",
            "group-only",
            "SUNRISE",
            "Warm light.",
            "Bram",
            "Weather",
        ),
        card(
            "list:5",
            "maker-only",
            "Dim mist",
            "Quiet haze.",
            "Fern Works",
            "",
        ),
    ])
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

fn install_names(opened: &Opened) -> Vec<String> {
    sorted(
        opened
            .controls()
            .into_iter()
            .filter_map(|node| node.name.strip_prefix("Install ").map(str::to_owned))
            .collect(),
    )
}

/// The offer cards lying in the list's view, with where their INSTALL buttons stand.
fn visible_installs(opened: &Opened) -> Vec<(String, Edges)> {
    let box_ = list_box(opened);
    opened
        .controls()
        .into_iter()
        .filter_map(|node| {
            let name = node.name.strip_prefix("Install ")?.to_owned();
            (node.edges.top < box_.bottom && node.edges.bottom > box_.top)
                .then_some((name, node.edges))
        })
        .collect()
}

fn chip_names(opened: &Opened) -> Vec<String> {
    const RAIL: [&str; 5] = ["Play", "Builds", "Mods", "Saves", "Settings"];
    opened
        .places()
        .into_iter()
        .map(|node| node.name)
        .filter(|name| !RAIL.contains(&name.as_str()))
        .collect()
}

fn selected_chips(opened: &Opened) -> Vec<String> {
    opened
        .places()
        .into_iter()
        .filter(|node| node.selected == Some(true) && node.name != "Mods")
        .map(|node| node.name)
        .collect()
}

fn list_box(opened: &Opened) -> Edges {
    let area = |edges: &Edges| (edges.right - edges.left) * (edges.bottom - edges.top);
    tree::scroll_boxes(&opened.window)
        .into_iter()
        .filter(|edges| edges.bottom - edges.top > 100.0)
        .max_by(|one, other| area(one).total_cmp(&area(other)))
        .expect("the list's scrolling box")
}

fn type_search(opened: &Opened, text: &str) {
    if !opened.field("Search mods").value.is_empty() {
        opened.headless.press(Key::Escape);
        opened.settle();
    }
    if opened.focused().as_deref() != Some("Search mods") {
        opened
            .headless
            .click(opened.field("Search mods").edges.centre());
        opened.settle();
    }
    opened.headless.type_text(text);
    opened.settle();
}

fn matches_query(card: &ModCard, query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return true;
    }
    let group = if card.source == "Curated" && card.group.is_empty() {
        "Other"
    } else {
        card.group.as_str()
    };
    let fields =
        [&card.name, &card.line, &group.to_owned(), &card.maker].map(|field| field.to_lowercase());
    words
        .iter()
        .all(|word| fields.iter().any(|field| field.contains(word.as_str())))
}

/// ML-14: the search finds a word in name, line, group or maker, in any case, every typed word in
/// some field; installed cards stay; chips hide while text stands; Escape empties then leaves.
#[test]
fn the_search_finds_every_field_in_any_case_and_escape_acts_twice() {
    let screen = search_screen();
    let opened = Opened::new(&screen, SIZES[0]);
    assert_eq!(chip_names(&opened), ["Driving", "Weather", "Other"]);
    for (query, expected) in [
        ("lantern", vec!["Fog lamps"]),
        ("ahead", vec!["Ripple glow"]),
        ("WEATHER", vec!["SUNRISE"]),
        ("sunrise", vec!["SUNRISE"]),
        ("ripple alder", vec!["Ripple glow"]),
        ("fern", vec!["Dim mist"]),
        ("other", vec!["Dim mist"]),
        ("driving", vec!["Fog lamps", "Ripple glow"]),
    ] {
        type_search(&opened, query);
        assert_eq!(opened.field("Search mods").value, query);
        assert_eq!(
            install_names(&opened),
            sorted(expected.into_iter().map(str::to_owned).collect()),
            "{query}"
        );
        assert!(
            opened.control("Home kit, Local").enabled,
            "{query}: the installed card stayed"
        );
        assert!(chip_names(&opened).is_empty(), "{query}: chips stayed");
    }
    // The first Escape empties the box and keeps the keyboard in it.
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.field("Search mods").value, "");
    assert_eq!(opened.focused().as_deref(), Some("Search mods"));
    assert_eq!(chip_names(&opened), ["Driving", "Weather", "Other"]);
    assert_eq!(opened.events(), []);
    let box_ = list_box(&opened);
    opened.headless.scroll(box_.centre(), -4000.0);
    opened.settle();
    assert!(
        visible_installs(&opened)
            .iter()
            .any(|(name, _)| name == "Dim mist")
    );
    // The next Escape leaves the page.
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.events(), [Event::Back]);
}

/// ML-15: the search and the position stay across pages.
#[test]
fn search_and_position_stay_across_pages() {
    let screen = page(catalogue());
    let opened = Opened::new(&screen, SIZES[0]);
    type_search(&opened, "glow");
    let box_ = list_box(&opened);
    opened
        .headless
        .scroll((box_.centre().0, box_.centre().1), -240.0);
    opened.settle();
    let visible = opened
        .controls()
        .into_iter()
        .filter_map(|node| {
            let name = node.name.strip_prefix("Install ")?.to_owned();
            (node.edges.top >= box_.top - 1.0 && node.edges.bottom <= box_.bottom + 1.0)
                .then_some((name, node.edges))
        })
        .collect::<Vec<_>>();
    let (name, edges) = visible
        .get(visible.len() / 2)
        .cloned()
        .expect("a card in view");
    let mut other = screen.clone();
    other.page = Page::Builds;
    opened.display(&other);
    opened.display(&screen);
    assert_eq!(opened.field("Search mods").value, "glow");
    let after = opened.control(&format!("Install {name}")).edges;
    assert!(
        (after.top - edges.top).abs() <= 0.5 && (after.left - edges.left).abs() <= 0.5,
        "{name} moved from {edges:?} to {after:?}"
    );
}

/// ML-15: a new start has neither the search nor a scrolled position.
#[test]
fn a_new_window_starts_with_no_search_and_at_the_top() {
    let cards = catalogue();
    let screen = page(cards.clone());
    let opened = Opened::new(&screen, SIZES[0]);
    assert_eq!(opened.field("Search mods").value, "");
    assert_eq!(
        chip_names(&opened),
        [
            "Weather", "Menus", "Driving", "Fixes", "Clothing", "Radio", "Missions", "Tools"
        ]
    );
    assert_eq!(
        selected_chips(&opened),
        ["Weather"],
        "the chip of the group at the top is chosen from the start"
    );
    let box_ = list_box(&opened);
    let order = offer_order(&cards);
    let first = opened
        .control(&format!("Install {}", cards[order[0]].name))
        .edges;
    assert!(
        first.top >= box_.top - 1.0 && first.bottom <= box_.bottom + 1.0,
        "the fresh list does not stand at its top: {first:?} in {box_:?}"
    );
    opened.headless.scroll(box_.centre(), -8000.0);
    opened.settle();
    let last_name = &cards[*order.last().expect("a last offer")].name;
    assert!(
        visible_installs(&opened)
            .iter()
            .any(|(name, _)| name == last_name),
        "the list does not reach its last offer at a new start"
    );
}

/// ML-15: far down the list, the card under the pointer keeps its place while one below it
/// installs.
#[test]
fn an_install_keeps_the_card_under_the_pointer_in_its_place() {
    let cards = catalogue();
    let screen = page(cards.clone());
    let opened = Opened::new(&screen, SIZES[0]);
    let box_ = list_box(&opened);
    opened.headless.scroll(box_.centre(), -640.0);
    opened.settle();
    let order = offer_order(&cards);
    let candidates = visible_installs(&opened)
        .into_iter()
        .filter_map(|(name, edges)| {
            let card = cards.iter().position(|card| card.name == name)?;
            let position = order.iter().position(|&index| index == card)?;
            (position + 1 < order.len()).then_some((position, name, edges))
        })
        .collect::<Vec<_>>();
    let (position, pointer_name, pointer_edges) = candidates
        .get(candidates.len() / 2)
        .or_else(|| candidates.first())
        .cloned()
        .expect("a card with one after it in view");
    let installed = order[position + 1];
    opened.headless.point_at(pointer_edges.centre());
    opened.settle();
    let mut after_cards = cards.clone();
    after_cards[installed].enabled = Some(true);
    opened.display(&page(after_cards));
    let still = opened.control(&format!("Install {pointer_name}")).edges;
    assert!(
        (still.top - pointer_edges.top).abs() <= 0.5
            && (still.left - pointer_edges.left).abs() <= 0.5,
        "{pointer_name} moved from {pointer_edges:?} to {still:?}"
    );
    assert!(
        opened
            .control(&format!("{}, Curated", cards[installed].name))
            .enabled
    );
}

/// ML-15: installed by a press on its own card, the cards after it stay in their place.
#[test]
fn an_install_pressed_on_a_card_keeps_the_cards_after_it_in_place() {
    let cards = catalogue();
    let screen = page(cards.clone());
    let opened = Opened::new(&screen, SIZES[0]);
    let box_ = list_box(&opened);
    opened.headless.scroll(box_.centre(), -640.0);
    opened.settle();
    let box_ = list_box(&opened);
    let order = offer_order(&cards);
    let visible: Vec<(usize, String, Edges)> = opened
        .controls()
        .into_iter()
        .filter_map(|node| {
            let name = node.name.strip_prefix("Install ")?.to_owned();
            if node.edges.top < box_.top - 1.0 || node.edges.bottom > box_.bottom + 1.0 {
                return None;
            }
            let index = cards.iter().position(|card| card.name == name)?;
            Some((index, name, node.edges))
        })
        .collect();
    let picks = visible[..visible.len().saturating_sub(1)]
        .iter()
        .filter(|(index, _, _)| {
            let position = order.iter().position(|entry| entry == index).unwrap_or(0);
            position > 0 && cards[order[position - 1]].group != cards[*index].group
        })
        .collect::<Vec<_>>();
    let pick = picks
        .first()
        .copied()
        .or_else(|| visible.first())
        .expect("a card in view with one after it");
    let (_, click_name, click_edges) = pick;
    let click_index = cards
        .iter()
        .position(|card| card.name.as_str() == click_name.as_str())
        .expect("the card pressed");
    let position = order
        .iter()
        .position(|&index| index == click_index)
        .expect("its place");
    let next_name = cards[order[position + 1]].name.clone();
    let next_before = opened.control(&format!("Install {next_name}")).edges;
    opened.headless.click(click_edges.centre());
    opened.settle();
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Install(
            cards[click_index].key.clone()
        ))]
    );
    let mut after_cards = cards.clone();
    after_cards[click_index].enabled = Some(true);
    opened.display(&page(after_cards));
    let next_after = opened.control(&format!("Install {next_name}")).edges;
    assert!(
        (next_after.top - next_before.top).abs() <= 0.5
            && (next_after.left - next_before.left).abs() <= 0.5,
        "{next_name} moved from {next_before:?} to {next_after:?} after installing {click_name}"
    );
}

/// ML-16: with sixty mods each typed letter shows its result at once, and scrolling moves the
/// list evenly.
#[test]
fn typing_with_sixty_mods_shows_each_letter_at_once_and_scrolling_stays_even() {
    let cards = catalogue();
    let screen = page(cards.clone());
    let opened = Opened::new(&screen, SIZES[0]);
    let box_ = list_box(&opened);
    let mut previous = visible_installs(&opened);
    let mut steps = Vec::new();
    for _ in 0..4 {
        opened
            .headless
            .scroll((box_.centre().0, box_.centre().1), -40.0);
        opened.settle();
        let now = visible_installs(&opened);
        let (name, before) = previous
            .iter()
            .find_map(|(name, edges)| {
                let after = now.iter().find(|(other, _)| other == name)?.1;
                Some((name, (edges.top, after.top)))
            })
            .expect("a card in view before and after");
        let moved = before.0 - before.1;
        assert!(moved > 0.0, "{name} did not move up: {before:?}");
        steps.push(moved);
        previous = now;
    }
    for step in &steps[1..] {
        assert!(
            (step - steps[0]).abs() <= 0.5,
            "the scroll was not even: {steps:?}"
        );
    }

    opened
        .headless
        .click(opened.field("Search mods").edges.centre());
    opened.settle();
    let query = "lamp 1";
    let mut typed = String::new();
    for letter in query.chars() {
        typed.push(letter);
        opened.headless.type_text(&letter.to_string());
        opened.settle();
        assert_eq!(opened.field("Search mods").value, typed);
        let expected = sorted(
            cards
                .iter()
                .filter(|card| matches_query(card, &typed))
                .map(|card| card.name.clone())
                .collect(),
        );
        let visible = install_names(&opened);
        assert!(
            visible
                .iter()
                .all(|name| expected.binary_search(name).is_ok()),
            "{typed:?}: stale cards {visible:?} in {expected:?}"
        );
        let first = offer_order(&cards)
            .into_iter()
            .map(|index| &cards[index])
            .find(|card| matches_query(card, &typed))
            .expect("a hit in the list's order");
        assert!(
            opened
                .controls()
                .iter()
                .any(|node| node.name == format!("Install {}", first.name)),
            "{typed:?}: the first hit {} is not shown",
            first.name
        );
    }
    assert!(matches_query(&cards[0], "lamp 1"));
    assert!(!matches_query(&cards[1], "lamp 1"));
    let shown = install_names(&opened);
    assert!(
        shown.iter().all(|name| name.contains('1')),
        "the final letter did not narrow the list: {shown:?}"
    );
}

/// ML-17: by keyboard alone from ADD MOD through the installed cards into the search, a hit's
/// INSTALL, and the keyboard on the installed card afterwards.
#[test]
fn the_keyboard_goes_from_add_mod_through_the_search_to_the_installed_card() {
    let screen = search_screen();
    let opened = Opened::new(&screen, SIZES[0]);
    opened.clear_focus();
    opened.tab_to("Add mod");
    assert_eq!(opened.focused().as_deref(), Some("Add mod"));
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Home kit, Local"));
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Remove Home kit, Local"));
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Search mods"));
    opened.headless.type_text("ripple");
    opened.settle();
    assert_eq!(install_names(&opened), ["Ripple glow"]);
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some("Install Ripple glow"));
    opened.headless.press(Key::Return);
    opened.settle();
    let hit = screen
        .mods
        .cards
        .iter()
        .find(|card| card.name == "Ripple glow")
        .expect("the hit");
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Install(hit.key.clone()))]
    );
    let mut installed_screen = screen;
    for card in &mut installed_screen.mods.cards {
        if card.name == "Ripple glow" {
            card.enabled = Some(true);
        }
    }
    opened.display(&installed_screen);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Ripple glow, Curated"),
        "the keyboard did not go with the card"
    );
}

/// ML-17: a pointer press leaves the keyboard off the installed card.
#[test]
fn a_pointer_press_takes_no_keyboard_with_the_card() {
    let screen = search_screen();
    let opened = Opened::new(&screen, SIZES[0]);
    opened.clear_focus();
    opened
        .headless
        .click(opened.control("Install Fog lamps").edges.centre());
    opened.settle();
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Install("list:3".into()))]
    );
    let mut installed_screen = screen;
    for card in &mut installed_screen.mods.cards {
        if card.name == "Fog lamps" {
            card.enabled = Some(true);
        }
    }
    opened.display(&installed_screen);
    assert_ne!(
        opened.focused().as_deref(),
        Some("Fog lamps, Curated"),
        "a pointer press took the keyboard with the card"
    );
}

/// ML-13: a picture of every state of the page at both sizes, tidy and readable.
#[test]
fn the_mods_page_pictures_every_state_tidy() {
    let opened = Opened::new(&page(catalogue()), SIZES[0]);
    let picture = |opened: &Opened, state: &str, screen: &Screen| {
        opened.display(screen);
        opened.clear_focus();
        capture(opened, state);
    };
    picture(&opened, "ml13-nothing-installed", &page(catalogue()));
    let cards = catalogue();
    assert_eq!(chip_names(&opened), GROUPS);
    let order = offer_order(&cards);
    let visible: Vec<String> = visible_installs(&opened)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let expected: Vec<String> = order.iter().map(|&i| cards[i].name.clone()).collect();
    assert_eq!(visible, expected[..visible.len()]);

    let three = three_installed();
    picture(&opened, "ml13-three-installed", &three);
    let words = opened.words();
    assert!(
        words.iter().any(|word| word == "by Bram Studio")
            && words.iter().any(|word| word == "by Alder Works"),
        "the installed listed cards show their maker: {words:?}"
    );
    assert!(
        !words.iter().any(|word| word == "Curated"),
        "a listed card shows a Curated badge"
    );
    opened.clear_focus();
    type_search(&opened, "glow");
    assert_ne!(install_names(&opened), Vec::<String>::new());
    capture(&opened, "ml13-search-hits");
    opened.headless.press(Key::Escape);
    opened.settle();
    type_search(&opened, "zzzz");
    assert!(opened.words().iter().any(|word| word == "No mod found."));
    capture(&opened, "ml13-search-none");
    opened.headless.press(Key::Escape);
    opened.settle();
    opened.clear_focus();
    capture(&opened, "ml13-search-emptied");

    opened.display(&three);
    opened.clear_focus();
    let fixes = opened.place("Fixes");
    opened.headless.click(fixes.edges.centre());
    opened.settle();
    assert_eq!(selected_chips(&opened), ["Fixes"]);
    assert!(
        visible_installs(&opened).iter().any(|(name, _)| {
            cards
                .iter()
                .any(|card| &card.name == name && card.group == "Fixes" && card.enabled.is_none())
        }),
        "the list did not go to Fixes"
    );
    opened.clear_focus();
    capture(&opened, "ml13-chip-pressed");
    let box_ = list_box(&opened);
    opened.headless.scroll(box_.centre(), 4000.0);
    opened.settle();
    assert_eq!(selected_chips(&opened), ["Weather"]);
    opened.headless.scroll(box_.centre(), -8000.0);
    opened.settle();
    assert_eq!(selected_chips(&opened), ["Tools"]);
    opened.headless.scroll(box_.centre(), 8000.0);
    opened.settle();

    let mut busy = three.clone();
    busy.mods.cards[8].work = Some("Downloading: 41%".into());
    busy.mods.cards[8].progress = Some(41);
    busy.mods.cards[8].cancel = true;
    picture(&opened, "ml13-in-progress", &busy);
    let cancel = format!("Cancel the install of {}", catalogue_name(8));
    opened.invoke(&cancel);
    opened.settle();
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Cancel("list:9".into()))]
    );
    picture(&opened, "ml13-cancelled", &three);

    let mut failed = three.clone();
    failed.mods.cards[8].problem = Some("The mod download doesn't match the signed list.".into());
    picture(&opened, "ml13-failed", &failed);
    let mut offline = three.clone();
    offline.mods.cards[8].problem =
        Some("The mod download failed. Check your connection and try again.".into());
    picture(&opened, "ml13-offline", &offline);

    let mut update = three.clone();
    update.mods.cards[0].update = true;
    opened.display(&update);
    opened.clear_focus();
    assert!(
        opened
            .control(&format!("Update {}", catalogue_name(0)))
            .enabled
    );
    capture(&opened, "ml13-update");

    let mut held = three;
    held.mods.cards[0].enabled = Some(false);
    held.mods.cards[0].problem = Some(format!(
        "{} (curated) already uses lamp.dll.",
        catalogue_name(1)
    ));
    picture(&opened, "ml13-keep-first", &held);

    picture(&opened, "ml13-list-empty", &page(vec![]));
}

/// ML-13b: a tested and an untested mod side by side, in the list and installed: only the second
/// has the badge, nothing is cut at 760x560 with the longest name and maker, and the next list
/// saying tested takes the badge away without an UPDATE.
#[test]
fn the_untested_badge_shows_only_on_an_untested_mod_and_nothing_is_cut() {
    let card = |key: &str, id: &str, name: &str, tested: bool, installed: bool| ModCard {
        key: key.into(),
        id: id.into(),
        name: name.into(),
        line: "Adds a softer glow to street lights.".into(),
        source: "Curated".into(),
        credits: format!("MIT  /  {LONG_MAKER}"),
        maker: LONG_MAKER.into(),
        group: "Driving".into(),
        tested,
        enabled: installed.then_some(true),
        ..ModCard::default()
    };
    let screen = page(vec![
        card("list:1", "tested-installed", TESTED_NAME, true, true),
        card("list:2", "untested-installed", LONG_NAME, false, true),
        card("list:3", "tested-offer", TESTED_NAME, true, false),
        card("list:4", "untested-offer", LONG_NAME, false, false),
    ]);
    let opened = Opened::new(&screen, SIZES[0]);
    let tip_words = "Nobody has tried this mod with SixStar yet.";
    for (width, height) in SIZES {
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("untested at {width}x{height}");
        opened.assert_tidy_in_view(&what);
        let badges: Vec<_> = opened
            .nodes()
            .into_iter()
            .filter(|node| node.role == AccessibleRole::Image && node.name == "Untested")
            .collect();
        assert_eq!(badges.len(), 2, "{what}: the badges {badges:?}");
        for badge in &badges {
            assert_eq!(badge.description, tip_words, "{what}: {badge:?}");
        }
        assert_eq!(
            opened
                .words()
                .iter()
                .filter(|word| *word == "Untested")
                .count(),
            2,
            "{what}"
        );
    }
    opened.display(&screen);
    opened.headless.resize(760, 560);
    opened.clear_focus();
    opened.settle();
    let badge = opened
        .nodes()
        .into_iter()
        .find(|node| node.role == AccessibleRole::Image && node.name == "Untested")
        .expect("an untested badge");
    opened.headless.point_at(badge.edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(opened.tip().is_some(), "the badge shows no tip");
    opened.text(tip_words);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();

    let mut later = screen;
    for card in &mut later.mods.cards {
        card.tested = true;
    }
    opened.display(&later);
    opened.headless.resize(760, 560);
    opened.clear_focus();
    opened.settle();
    assert!(
        opened
            .nodes()
            .into_iter()
            .all(|node| node.name != "Untested")
    );
    assert!(!opened.words().iter().any(|word| word == "Untested"));
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| !node.name.starts_with("Update "))
    );
}

/// The colour of the card's top border halfway along: its light when the pointer rests on it.
fn captured_edge(picture: &crate::common::Picture, card: crate::common::tree::Edges) -> [u8; 3] {
    let (middle, _) = card.centre();
    picture.pixel(middle.round() as usize, card.top.round() as usize)
}
