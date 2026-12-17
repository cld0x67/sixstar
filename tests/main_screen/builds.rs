//! The build cards on Play, the build sheet over its right column, and the Builds page: what each
//! shows, what each control asks for, and the questions before an install and a removal.

use std::fs;
use std::path::PathBuf;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    BuildCard, BuildOffer, BuildSource, BuildWork, Builds, Event, Page, Progress, Screen,
};
use slint::platform::Key;

use crate::common::Picture;
use crate::common::screens::{self, SIZES};
use crate::common::tree::Node;
use crate::look::lowest_contrast;
use crate::opened::Opened;

const PINK: [u8; 3] = [0xFD, 0x8A, 0xB4];
const ERROR: [u8; 3] = [0xFE, 0xC4, 0xD7];
const ASK_INSTALL: &str =
    "Sixstar doesn't check Fast: it comes straight from its maker. Install it?";
const ASK_REMOVE: &str = "Remove Wide? Your saves and the other builds stay.";
const WHILE_PLAYING: &str = "Builds can't change while the game is running.";
const ABOUT: &str = "Install, update or remove a build, and pick the one to play.";
const NOTE: &str = "Removing a build keeps your saves.";

/// Where CI keeps the window's pictures.
fn pictures() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("w13/builds");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// A build of the test's own on its card.
fn card(name: &str, version: Option<&str>, installed: bool) -> BuildCard {
    BuildCard {
        name: name.to_owned(),
        line: format!("{name}, a build of the test's own."),
        source: BuildSource::Maker,
        version: version.map(str::to_owned),
        installed,
        offer: None,
        ask_first: false,
        work: None,
        problem: None,
    }
}

fn v2() -> BuildOffer {
    BuildOffer {
        version: "v2".to_owned(),
        size: 96 << 20,
    }
}

fn with_builds(cards: Vec<BuildCard>, chosen: usize) -> Screen {
    Screen {
        builds: Builds {
            cards,
            chosen,
            ..Builds::default()
        },
        ..screens::found()
    }
}

/// Play with larp's official release and Fast installed, Fast chosen.
fn two_installed() -> Screen {
    with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".to_owned()), true),
            card("Fast", Some("v1"), true),
        ],
        1,
    )
}

/// Play with three builds: larp's official release chosen, Fast installed, Wide not.
fn three() -> Screen {
    with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".to_owned()), true),
            card("Fast", Some("v1"), true),
            card("Wide", None, false),
        ],
        0,
    )
}

/// The Builds page: larp's official release chosen; Fast not installed, its newer release found
/// and its warning not answered; Wide installed with an update.
fn page() -> Screen {
    Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                BuildCard {
                    offer: Some(v2()),
                    ask_first: true,
                    ..card("Fast", None, false)
                },
                BuildCard {
                    offer: Some(v2()),
                    ..card("Wide", Some("v1"), true)
                },
            ],
            0,
        )
    }
}

fn sheet(mut screen: Screen) -> Screen {
    screen.builds.sheet = true;
    screen
}

/// Whether any of `said` says "play starts", in any case.
fn says_play_starts(said: &[String]) -> bool {
    said.iter()
        .any(|text| text.to_lowercase().contains("play starts"))
}

/// Everything the window says: its texts, and what a screen reader says of each control.
fn all_said(opened: &Opened) -> Vec<String> {
    let mut said = opened.words();
    for node in opened.nodes() {
        said.extend([node.name, node.description]);
    }
    said
}

/// B3-b': no text says "PLAY STARTS"; the heading over the cards keeps its place with its working
/// text, and the card of the chosen build stands apart by its look alone.
#[test]
fn nothing_says_play_starts_and_the_chosen_card_stands_apart_by_its_look() {
    assert!(says_play_starts(&["PLAY STARTS".to_owned()]));
    assert!(says_play_starts(&["Choose what Play starts.".to_owned()]));
    assert!(!says_play_starts(&["BUILD".to_owned(), "Play".to_owned()]));

    let opened = Opened::new(&two_installed(), SIZES[0]);
    for (name, screen) in [
        ("play-two-builds", two_installed()),
        ("play-sheet", sheet(two_installed())),
        ("builds-page", page()),
    ] {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            assert!(
                !says_play_starts(&all_said(&opened)),
                "{what}: {:?}",
                all_said(&opened)
            );
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
            if name == "builds-page" {
                continue;
            }
            if name == "play-two-builds" {
                // Above the cards, where W13 drew it.
                let heading = opened.text("BUILD").edges;
                let first = opened.control("larp (official)").edges;
                assert!(heading.bottom <= first.top, "{what}: {heading:?} {first:?}");
            }
            let chosen = opened.control("Fast");
            let other = opened.control("larp (official)");
            assert_eq!(
                (chosen.checked, other.checked),
                (Some(true), Some(false)),
                "{what}"
            );
            assert_eq!(
                edge_colour(&picture, &chosen),
                PINK,
                "{what}: the chosen card"
            );
            assert_ne!(
                edge_colour(&picture, &other),
                PINK,
                "{what}: the other card"
            );
        }
    }
}

/// The colour of a card's left edge, halfway down: the pink bar of the chosen one.
fn edge_colour(picture: &Picture, card: &Node) -> [u8; 3] {
    let (_, middle) = card.edges.centre();
    picture.pixel(card.edges.left as usize + 1, middle as usize)
}

/// B3-a and B3-b: the cards on Play each choose their build, one not installed cannot be chosen,
/// CHANGE opens the sheet, and the sheet's cards choose too; CLOSE and Escape close it and
/// MANAGE BUILDS opens the Builds page.
#[test]
fn cards_and_the_sheet_choose_and_the_sheet_closes_or_leads_to_the_builds_page() {
    let opened = Opened::new(&three(), SIZES[0]);
    let told = |node: Node| (node.role, node.name, node.checked, node.enabled);
    let play: Vec<_> = opened
        .controls()
        .into_iter()
        .filter(|node| {
            ["Change build", "larp (official)", "Fast", "Wide"].contains(&node.name.as_str())
        })
        .map(told)
        .collect();
    assert_eq!(
        play,
        [
            (
                AccessibleRole::Button,
                "Change build".to_owned(),
                None,
                true
            ),
            (
                AccessibleRole::RadioButton,
                "larp (official)".to_owned(),
                Some(true),
                true
            ),
            (
                AccessibleRole::RadioButton,
                "Fast".to_owned(),
                Some(false),
                true
            ),
            (
                AccessibleRole::RadioButton,
                "Wide".to_owned(),
                Some(false),
                false
            ),
        ]
    );
    assert_eq!(opened.control("Fast").description, "v1 · Installed");
    assert_eq!(opened.control("Wide").description, "Not installed");
    for (name, events) in [
        ("Fast", vec![Event::ChooseBuild(1)]),
        ("larp (official)", vec![Event::ChooseBuild(0)]),
        ("Wide", vec![]),
        ("Change build", vec![Event::OpenBuildSheet]),
    ] {
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), events, "{name}");
    }

    opened.display(&sheet(three()));
    let words = opened.words();
    assert!(words.iter().any(|text| text == "CHOOSE BUILD"), "{words:?}");
    assert!(
        words
            .iter()
            .any(|text| text == "Wide, a build of the test's own."),
        "{words:?}"
    );
    // The right column gives way to the sheet.
    assert!(!opened.controls().iter().any(|node| node.name == "Sound"));
    assert_eq!(opened.focused().as_deref(), Some("larp (official)"));
    for (name, events) in [
        ("Fast", vec![Event::ChooseBuild(1)]),
        ("Wide", vec![]),
        ("Close build sheet", vec![Event::CloseBuildSheet]),
        ("Manage builds", vec![Event::OpenBuilds]),
    ] {
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), events, "{name}");
    }
    opened.display(&sheet(three()));
    opened.tab_to("Fast");
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::CloseBuildSheet]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.assert_tidy_in_view(&format!("the sheet at {width}x{height}"));
    }

    // Closed again, the keyboard is back on CHANGE.
    opened.display(&three());
    assert_eq!(opened.focused().as_deref(), Some("Change build"));
}

/// B3-b: the sheet closing because another page opens leaves the keyboard off the hidden CHANGE.
#[test]
fn the_sheet_closing_for_another_page_leaves_focus_off_the_hidden_change() {
    let opened = Opened::new(&sheet(three()), SIZES[0]);
    let mut builds = three();
    builds.page = Page::Builds;
    opened.display(&builds);
    assert_ne!(opened.focused().as_deref(), Some("Change build"));
}

/// B3-a: Play shows as many cards as it has room for, the first ones in the list's order with
/// the chosen one always among them; the sheet shows them all.
#[test]
fn play_shows_the_cards_it_has_room_for_with_the_chosen_one_among_them() {
    let cards = |chosen| {
        with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                card("Fast", Some("v1"), true),
                card("Wide", Some("v3"), true),
                card("Last", Some("v4"), true),
            ],
            chosen,
        )
    };
    let names = ["larp (official)", "Fast", "Wide", "Last"];
    let shown = |opened: &Opened| -> Vec<String> {
        opened
            .controls()
            .into_iter()
            .map(|node| node.name)
            .filter(|name| names.contains(&name.as_str()))
            .collect()
    };
    let opened = Opened::new(&cards(0), SIZES[0]);
    // 1000x680 has room for three, 760x560 for two.
    for (chosen, at_1000, at_760) in [
        (
            0,
            vec!["larp (official)", "Fast", "Wide"],
            vec!["larp (official)", "Fast"],
        ),
        (
            1,
            vec!["larp (official)", "Fast", "Wide"],
            vec!["larp (official)", "Fast"],
        ),
        (
            2,
            vec!["larp (official)", "Fast", "Wide"],
            vec!["larp (official)", "Wide"],
        ),
        (
            3,
            vec!["larp (official)", "Fast", "Last"],
            vec!["larp (official)", "Last"],
        ),
    ] {
        opened.display(&cards(chosen));
        for ((width, height), expected) in SIZES.into_iter().zip([at_1000, at_760]) {
            let what = format!("chosen {chosen} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            assert_eq!(shown(&opened), expected, "{what}");
            opened.assert_tidy(&what);
        }
        opened.display(&sheet(cards(chosen)));
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.settle();
            assert_eq!(shown(&opened), names, "the sheet, chosen {chosen}");
        }
    }
}

/// B3-e: installing a build whose warning is not answered asks first, with Cancel focused;
/// Cancel, Escape and closing the window ask for nothing; INSTALL asks for the install with the
/// warning answered. A build whose warning was answered installs and updates without asking, and
/// larp's official release has no such control.
#[test]
fn an_install_asks_first_with_cancel_focused_and_only_its_answer_installs() {
    let opened = Opened::new(&page(), SIZES[0]);
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(
        names,
        [
            "Check for updates of the builds",
            "Install Fast",
            "Select Wide",
            "Update Wide",
            "Remove Wide",
        ]
    );
    for (how, answer) in [("Enter on Cancel", Key::Return), ("Escape", Key::Escape)] {
        opened
            .headless
            .click(opened.control("Install Fast").edges.centre());
        assert_eq!(opened.events(), [], "{how}: no answer yet");
        opened.text(ASK_INSTALL);
        assert_eq!(opened.focused().as_deref(), Some("Cancel"), "{how}");
        opened.headless.press(answer);
        assert_eq!(opened.events(), [], "{how}");
        assert!(
            !opened.words().iter().any(|text| text == ASK_INSTALL),
            "{how}: the question stays"
        );
        assert_eq!(opened.focused().as_deref(), Some("Install Fast"), "{how}");
    }
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    for (width, height) in SIZES {
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("ask-install-{width}x{height}.ppm")));
        opened.assert_tidy(&format!("the question at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened
        .headless
        .click(opened.control("Install").edges.centre());
    assert_eq!(opened.events(), [Event::InstallBuild(1, true)]);

    opened
        .headless
        .click(opened.control("Update Wide").edges.centre());
    assert_eq!(opened.events(), [Event::InstallBuild(2, false)]);
    assert!(!opened.words().iter().any(|text| text == ASK_INSTALL));

    // Closing the window over the question asks for nothing either.
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    opened.text(ASK_INSTALL);
    opened.headless.close();
    assert_eq!(opened.events(), []);
}

/// B3-f: REMOVE asks once with Cancel focused; only its answer asks for the removal.
#[test]
fn a_removal_asks_once_with_cancel_focused() {
    let opened = Opened::new(&page(), SIZES[1]);
    opened
        .headless
        .click(opened.control("Remove Wide").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_REMOVE);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    let (width, height) = SIZES[1];
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("ask-remove-{width}x{height}.ppm")));
    opened.assert_tidy("the question");
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Remove Wide"));
    opened
        .headless
        .click(opened.control("Remove Wide").edges.centre());
    opened
        .headless
        .click(opened.control("Remove").edges.centre());
    assert_eq!(opened.events(), [Event::RemoveBuild(2)]);
}

/// B3-f and B3-g: the Builds page names each build's state, its newer release and its size, says
/// why a try failed, shows an install under way with its Cancel, and while the game runs says why
/// nothing changes; every control of it works, none carries the "not built" mark.
#[test]
fn the_builds_page_shows_each_state_and_its_controls_work() {
    let opened = Opened::new(&page(), SIZES[0]);
    let words = opened.words();
    let from_title = words
        .iter()
        .skip_while(|text| *text != "BUILDS")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        from_title,
        [
            "BUILDS",
            ABOUT,
            "CHECK FOR UPDATES",
            "larp (official)",
            "v1.3.1 · Installed",
            "Checked against Sixstar's signed list.",
            "Fast",
            "v2 · Not installed",
            "Fast, a build of the test's own.",
            "INSTALL 96\u{a0}MB",
            "Wide",
            "v1 · Installed · v2 available",
            "Wide, a build of the test's own.",
            "SELECT",
            "UPDATE 96\u{a0}MB",
            "REMOVE",
            NOTE,
        ]
    );
    for control in opened.controls() {
        assert_eq!(control.description, "", "{control:?}: marked");
        assert!(control.enabled, "{control:?}");
    }
    for (name, event) in [
        ("Check for updates of the builds", Event::CheckBuilds),
        ("Select Wide", Event::ChooseBuild(2)),
    ] {
        opened.headless.click(opened.control(name).edges.centre());
        assert_eq!(opened.events(), [event], "{name}");
    }

    // A failed try says why, in the error colour.
    let mut failed = page();
    failed.builds.cards[1].problem = Some("Fast v0.7.7 has no download to install.".to_owned());
    opened.display(&failed);
    assert_eq!(
        opened.text("Fast v0.7.7 has no download to install.").color,
        ERROR
    );

    // An install under way: its share, its Cancel, and no other install or removal meanwhile.
    let mut installing = page();
    installing.builds.cards[1].work = Some(BuildWork::Installing(Progress::Active {
        done: 41,
        total: 100,
    }));
    opened.display(&installing);
    opened.text("Downloading: 41%");
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Install Fast")
    );
    assert!(!opened.control("Update Wide").enabled);
    assert!(!opened.control("Remove Wide").enabled);
    opened
        .headless
        .click(opened.control("Cancel the install of Fast").edges.centre());
    assert_eq!(opened.events(), [Event::CancelBuild]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("builds-installing-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&format!("installing at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

    // An install still looking up its release: the same work and its Cancel.
    let mut starting = page();
    starting.builds.cards[1].work = Some(BuildWork::Starting);
    opened.display(&starting);
    opened.text("Checking for updates…");
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Install Fast")
    );
    assert!(!opened.control("Update Wide").enabled);
    assert!(!opened.control("Remove Wide").enabled);
    opened
        .headless
        .click(opened.control("Cancel the install of Fast").edges.centre());
    assert_eq!(opened.events(), [Event::CancelBuild]);

    // A build being removed cannot be picked.
    let mut removing = page();
    removing.builds.cards[2].work = Some(BuildWork::Removing);
    opened.display(&removing);
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Select Wide")
    );

    // With no maker build offered, checking has nothing to ask.
    let mut alone = page();
    alone.builds.cards.truncate(1);
    opened.display(&alone);
    assert!(!opened.control("Check for updates of the builds").enabled);

    // While the game runs: why, and nothing but SELECT does anything.
    let mut playing = page();
    playing.builds.unavailable = Some(WHILE_PLAYING.to_owned());
    opened.display(&playing);
    assert_eq!(opened.text(WHILE_PLAYING).color, ERROR);
    for (name, enabled) in [
        ("Check for updates of the builds", false),
        ("Install Fast", false),
        ("Select Wide", true),
        ("Update Wide", false),
        ("Remove Wide", false),
    ] {
        let control = opened.control(name);
        assert_eq!(control.enabled, enabled, "{name}");
        opened.headless.click(control.edges.centre());
        let expected = if enabled {
            vec![Event::ChooseBuild(2)]
        } else {
            vec![]
        };
        assert_eq!(opened.events(), expected, "{name}");
    }
}

/// B3-g: pictures of Play with its cards, of the open sheet and of the Builds page with
/// installed, not installed and updatable builds, at 760x560 and 1000x680: nothing overlaps or
/// leaves the window, and every text keeps W1-g's contrast.
#[test]
fn pictures_of_the_cards_the_sheet_and_the_builds_page_keep_their_sizes_and_contrast() {
    let opened = Opened::new(&three(), SIZES[0]);
    // Only OPEN GRAPHICS under the preset waits for its row; the sheet covers it.
    for (name, screen, marked) in [
        ("play-cards", three(), vec!["Open graphics"]),
        ("play-sheet-open", sheet(three()), vec![]),
        ("builds-page-states", page(), vec![]),
    ] {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures().join(format!("{name}-{width}x{height}.ppm")));
            opened.assert_tidy_in_view(&what);
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                assert!(!text.is_cut, "{what}: {text:?}");
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
            }
            let waiting: Vec<String> = opened
                .controls()
                .into_iter()
                .filter(|node| node.description == "Not built yet.")
                .map(|node| node.name)
                .collect();
            assert_eq!(waiting, marked, "{what}");
        }
    }
}
