use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use sixstar::engine::state::Settings;
use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, Event, ModAction, ModCard, ModTyping, ModWarning, Mods, Page,
    Screen, Stage,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, painted};
use crate::harness::{FakeCheck, Home, Run};
use crate::look::lowest_contrast;
use crate::opened::Opened;
use crate::saves;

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
        name: "Night lights".into(),
        line: "Adds a softer glow to street lights.".into(),
        source: "Curated".into(),
        credits: "MIT  /  Light kit".into(),
        ..ModCard::default()
    }
}

fn local() -> ModCard {
    ModCard {
        key: "local:1".into(),
        name: "Night lights".into(),
        source: "Local".into(),
        enabled: Some(true),
        ..ModCard::default()
    }
}

fn choose(opened: &Opened) -> i32 {
    opened.invoke("Add mod +");
    opened.settle();
    opened.invoke("Choose a mod folder");
    opened.settle();
    let [Event::Mod(ModAction::ChooseFolder(number))] = &opened.events()[..] else {
        panic!("one folder request")
    };
    *number
}

/// The question stands in the window with its Cancel on the keyboard, as the base's question
/// tests read theirs.
fn cancel_focused(opened: &Opened) {
    assert!(opened.control("Cancel").enabled);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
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
    cancel_focused(&opened);
    opened.invoke("Remove");
    assert_eq!(
        opened.events(),
        [Event::Mod(ModAction::Remove(local().key))]
    );
}

#[test]
fn the_count_takes_every_installed_mod_and_no_offer() {
    let mut off = local();
    off.key = "local:2".into();
    off.enabled = Some(false);
    let opened = Opened::new(&page(vec![]), SIZES[0]);
    for (cards, count) in [
        (vec![], 0),
        (vec![listed()], 0),
        (vec![listed(), off.clone()], 1),
        (vec![listed(), local(), off], 2),
    ] {
        opened.display(&page(cards));
        let counts: Vec<usize> = opened
            .words()
            .iter()
            .filter_map(|text| text.split_once(' ')?.0.parse().ok())
            .collect();
        assert_eq!(counts, [count]);
    }
}

#[test]
fn cancel_and_escape_return_to_add_without_accepting_or_reopening() {
    let opened = Opened::new(&page(vec![]), SIZES[1]);
    for key in [Key::Escape, Key::Return] {
        let number = choose(&opened);
        opened.display(&warning(number));
        cancel_focused(&opened);
        opened.headless.press(key);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("Add mod +"));
        assert_eq!(opened.events(), [Event::Mod(ModAction::Discard(number))]);
        opened.display(&warning(number));
        assert_eq!(opened.focused().as_deref(), Some("Add mod +"));
        assert_eq!(opened.events(), []);
    }
    let number = choose(&opened);
    opened.display(&warning(number));
    opened.invoke("Add and enable");
    opened.display(&warning(number));
    assert_eq!(opened.events(), [Event::Mod(ModAction::Confirm(number))]);
    assert!(opened.control("Add mod +").enabled);
}

#[test]
fn closing_over_a_warning_discards_it_without_a_confirmation() {
    let opened = Opened::new(&page(vec![]), SIZES[1]);
    let request = choose(&opened);
    opened.display(&warning(request));
    cancel_focused(&opened);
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
    assert!(opened.control("Add mod +").enabled);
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
    assert!(opened.control("Add mod +").enabled);
    screen.mods.warning = warning(fresh).mods.warning;
    opened.display(&screen);
    cancel_focused(&opened);
    opened.invoke("Add and enable");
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
    cancel_focused(&opened);
    opened.invoke("Add and enable");
    assert_eq!(opened.events(), [Event::Mod(ModAction::Confirm(fresh))]);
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
    assert!(opened.control("Add mod +").enabled);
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
        "Add mod +",
    ] {
        assert!(!opened.control(name).enabled);
        opened.invoke(name);
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), []);
    }
    opened.invoke("Cancel install of Night lights");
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

/// A question without a heading starts its text where a heading would stand: no empty band over it.
#[test]
fn a_question_without_a_heading_has_no_band_over_its_text() {
    let opened = Opened::new(&page(vec![local()]), SIZES[0]);
    let assert_no_band = |starts: &str| {
        opened.settle();
        let texts = opened.texts();
        let text = texts.iter().find(|text| text.text.starts_with(starts));
        let text = text.unwrap_or_else(|| panic!("{starts}: {texts:?}")).edges;
        let height = |edges: &Edges| edges.bottom - edges.top;
        let around = painted(&opened.window)
            .into_iter()
            .filter(|edges| edges.contains(text))
            .min_by(|one, other| height(one).total_cmp(&height(other)))
            .expect("the question's box");
        let over = text.top - around.top;
        assert!((over - 20.0).abs() <= 1.0, "{starts}: {over} over the text");
    };
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.display(&page(vec![local()]));
        opened.invoke("Remove Night lights, Local");
        assert_no_band("Remove Night lights (Local)?");
        opened.invoke("Cancel");
        opened.settle();
        let request = choose(&opened);
        opened.display(&warning(request));
        assert_no_band("Copy and enable Night lights");
        opened.invoke("Cancel");
        opened.settle();
        opened.display(&saves::page());
        opened.invoke("Restore Alpine saves from 2024-02-28 11:23:45 UTC");
        assert_no_band("Restore Alpine saves from 2024-02-28 11:23:45 UTC?");
        opened.invoke("Cancel");
        opened.events();
    }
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

/// U3: Add mod + without a chooser gives a box to type the path, as Play and Folders do, and a
/// typed path is inspected and confirmed like a chosen one.
#[test]
fn without_a_chooser_a_mod_path_is_typed_in_a_box_and_taken() {
    const NO_CHOOSER: &str =
        "The file chooser needs xdg-desktop-portal. Until it's installed, type the path.";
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
        let add = opened.control("Add mod +").edges;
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
        assert_eq!(
            typing.mods.typing,
            Some(ModTyping {
                folder: false,
                why: NO_CHOOSER.to_owned(),
            }),
            "{width}x{height}"
        );
        opened.display(&typing);
        assert_eq!(
            opened.focused().as_deref(),
            Some("Mod path"),
            "{width}x{height}: the box takes the typing at once"
        );
        let why = opened.text(NO_CHOOSER);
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
        cancel_focused(&opened);
        opened.invoke("Add and enable");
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
/// names the kind wanted, and gives the keyboard back to Add mod +.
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
        let add = opened.control("Add mod +").edges;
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
            Some("Add mod +"),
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
        why: "The file chooser failed.".to_owned(),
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
