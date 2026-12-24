//! The build cards on Play, the build sheet over its right column, and the Builds page: what each
//! shows, what each control asks for, and the questions before an install and a removal.

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
use i_slint_core::items::AccessibleRole;
#[cfg(target_os = "linux")]
use sixstar::ui::Progress;
use sixstar::ui::{
    BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds, Event, Page, Platform, Screen,
};
use slint::platform::Key;

#[cfg(target_os = "linux")]
use crate::common::Picture;
use crate::common::screens::{self, SIZES};
use crate::common::tree::Node;
#[cfg(target_os = "linux")]
use crate::common::tree::{Edges, scroll_boxes};
#[cfg(target_os = "linux")]
use crate::look::lowest_contrast;
use crate::opened::Opened;

#[cfg(target_os = "linux")]
const PINK: [u8; 3] = [0xFD, 0x8A, 0xB4];
#[cfg(target_os = "linux")]
const ERROR: [u8; 3] = [0xFE, 0xC4, 0xD7];
const ASK_INSTALL: &str =
    "SixStar doesn't check Fast: it comes straight from its maker. Install it?";
const ASK_REMOVE: &str = "Remove Wide? Your saves and the other builds stay.";
#[cfg(target_os = "linux")]
const WHILE_PLAYING: &str = "Builds can't change while the game is running.";
#[cfg(target_os = "linux")]
const ABOUT: &str = "Install, update or remove a build, and pick the one to play.";
#[cfg(target_os = "linux")]
const NOTE: &str = "Removing a build keeps your saves.";
const WORK_UNDERWAY: &str = "A build is being installed or removed.";
#[cfg(target_os = "linux")]
const CHECK: &str = "Check for updates of the builds";

/// Where CI keeps the window's pictures.
#[cfg(target_os = "linux")]
fn pictures(feature: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("window")
        .join(feature);
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// A build of the test's own on its card.
fn card(name: &str, version: Option<&str>, installed: bool) -> BuildCard {
    named(&name.to_lowercase(), name, version, installed)
}

/// A build with its own id on its card; its display name may be one another build also shows.
fn named(id: &str, name: &str, version: Option<&str>, installed: bool) -> BuildCard {
    BuildCard {
        id: BuildRef::Id(id.to_owned()),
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

/// The consent token a card of `id` carries in a test's screen.
fn consent_of(id: &str) -> String {
    format!("{id}-consent")
}

fn v2() -> BuildOffer {
    BuildOffer {
        version: "v2".to_owned(),
        size: 96 << 20,
        repair: false,
        changed: false,
    }
}

fn with_builds(cards: Vec<BuildCard>, chosen: usize) -> Screen {
    let consents = cards
        .iter()
        .map(|card| match &card.id {
            BuildRef::Official => String::new(),
            BuildRef::Id(id) => consent_of(id),
        })
        .collect();
    Screen {
        builds: Builds {
            cards,
            consents,
            chosen,
            ..Builds::default()
        },
        // The module pins Linux's window, the one whose layout it checks.
        platform: Platform::Linux,
        ..screens::found()
    }
}

/// Play with larp's official release and Fast installed, Fast chosen.
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
fn says_play_starts(said: &[String]) -> bool {
    said.iter()
        .any(|text| text.to_lowercase().contains("play starts"))
}

/// Everything the window says: its texts, and what a screen reader says of each control.
#[cfg(target_os = "linux")]
fn all_said(opened: &Opened) -> Vec<String> {
    let mut said = opened.words();
    for node in opened.nodes() {
        said.extend([node.name, node.description]);
    }
    said
}

/// No text says "PLAY STARTS"; the heading over the cards keeps its place with its working
/// text, and the card of the chosen build stands apart by its look alone.
#[cfg(target_os = "linux")]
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
            picture.write(&pictures("builds").join(format!("{name}-{width}x{height}.ppm")));
            if name == "builds-page" {
                continue;
            }
            if name == "play-two-builds" {
                // Above the cards.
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
#[cfg(target_os = "linux")]
fn edge_colour(picture: &Picture, card: &Node) -> [u8; 3] {
    let (_, middle) = card.edges.centre();
    picture.pixel(card.edges.left as usize + 1, middle as usize)
}

/// The cards on Play each choose their build, one not installed cannot be chosen,
/// CHANGE opens the sheet, and the sheet's cards choose too; CLOSE and Escape close it and
/// MANAGE BUILDS opens the Builds page.
#[cfg(target_os = "linux")]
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
        (
            "Fast",
            vec![Event::ChooseBuild(BuildRef::Id("fast".to_owned()))],
        ),
        (
            "larp (official)",
            vec![Event::ChooseBuild(BuildRef::Official)],
        ),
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
        (
            "Fast",
            vec![Event::ChooseBuild(BuildRef::Id("fast".to_owned()))],
        ),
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

/// The sheet closing because another page opens leaves the keyboard off the hidden CHANGE.
#[test]
fn the_sheet_closing_for_another_page_leaves_focus_off_the_hidden_change() {
    let opened = Opened::new(&sheet(three()), SIZES[0]);
    let mut builds = three();
    builds.page = Page::Builds;
    opened.display(&builds);
    assert_ne!(opened.focused().as_deref(), Some("Change build"));
}

/// Play shows as many cards as it has room for, the first ones in the list's order with
/// the chosen one always among them; the sheet shows them all.
#[cfg(target_os = "linux")]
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

/// Installing a build whose warning is not answered asks first, with Cancel focused;
/// Cancel, Escape and closing the window ask for nothing; INSTALL asks for the install with the
/// warning answered. A build whose warning was answered installs and updates without asking, and
/// larp's official release has no such control.
#[cfg(target_os = "linux")]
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
        picture.write(&pictures("questions").join(format!("ask-install-{width}x{height}.ppm")));
        opened.assert_tidy(&format!("the question at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened
        .headless
        .click(opened.control("Install").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            consent_of("fast"),
            true
        )]
    );

    opened
        .headless
        .click(opened.control("Update Wide").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("wide".to_owned()),
            consent_of("wide"),
            false
        )]
    );
    assert!(!opened.words().iter().any(|text| text == ASK_INSTALL));

    // Closing the window over the question asks for nothing either.
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    opened.text(ASK_INSTALL);
    opened.headless.close();
    assert_eq!(opened.events(), []);
}

/// Any question opening over the page tells the launcher, and so does closing the window, so a
/// click kept on Play is dropped instead of starting the game behind it.
#[test]
fn a_question_opening_or_a_close_tells_the_launcher() {
    use std::cell::Cell;
    use std::rc::Rc;

    let opened = Opened::new(&page(), SIZES[0]);
    let told = Rc::new(Cell::new(0));
    opened.window.on_question_opened({
        let told = Rc::clone(&told);
        move || told.set(told.get() + 1)
    });
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    opened.settle();
    assert_eq!(told.get(), 1, "the install question told nobody");
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(told.get(), 1, "closing the question told again");
    opened
        .headless
        .click(opened.control("Remove Wide").edges.centre());
    opened.settle();
    assert_eq!(told.get(), 2, "the removal question told nobody");
    opened.headless.close();
    assert_eq!(told.get(), 3, "the close told nobody");
}

/// REMOVE asks once with Cancel focused; only its answer asks for the removal.
#[cfg(target_os = "linux")]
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
    picture.write(&pictures("questions").join(format!("ask-remove-{width}x{height}.ppm")));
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
    assert_eq!(
        opened.events(),
        [Event::RemoveBuild(
            BuildRef::Id("wide".to_owned()),
            consent_of("wide")
        )]
    );
}

/// The Builds page names each build's state, its newer release and its size, says
/// why a try failed, shows an install under way with its Cancel, and while the game runs says why
/// nothing changes; every control of it works, none carries the "not built" mark.
#[cfg(target_os = "linux")]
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
            "Checked against SixStar's signed list.",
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
        (
            "Select Wide",
            Event::ChooseBuild(BuildRef::Id("wide".to_owned())),
        ),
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
        picture.write(&pictures("builds").join(format!("builds-installing-{width}x{height}.ppm")));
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

    // With no maker build offered, checking has nothing to ask, and its button is not there.
    let mut alone = page();
    alone.builds.cards.truncate(1);
    opened.display(&alone);
    assert!(!opened.nodes().iter().any(|node| node.name == CHECK));
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word == "CHECK FOR UPDATES")
    );
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("page-official-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&format!(
            "larp's official release alone at {width}x{height}"
        ));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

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
            vec![Event::ChooseBuild(BuildRef::Id("wide".to_owned()))]
        } else {
            vec![]
        };
        assert_eq!(opened.events(), expected, "{name}");
    }
}

/// A damaged installed build says its files are missing or changed, keeps its REMOVE, and offers
/// an INSTALL of its own version to repair it.
#[cfg(target_os = "linux")]
#[test]
fn a_damaged_installed_build_offers_a_fresh_install_beside_remove() {
    let damaged = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                BuildCard {
                    offer: Some(BuildOffer {
                        version: "v1".to_owned(),
                        size: 96 << 20,
                        repair: true,
                        changed: false,
                    }),
                    ..card("Wide", Some("v1"), true)
                },
            ],
            0,
        )
    };
    let opened = Opened::new(&damaged, SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture
            .write(&pictures("builds").join(format!("builds-damaged-repair-{width}x{height}.ppm")));
        let detail = opened.text("v1 · Installed · files missing or changed");
        assert!(
            detail.edges.right <= picture.width as f32 && detail.edges.left >= 0.0,
            "{width}x{height}: {detail:?}"
        );
        opened.assert_tidy_in_view(&format!("damaged build at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    let install = opened.control("Install Wide");
    assert!(install.enabled);
    assert!(opened.control("Remove Wide").enabled);
    opened.headless.click(install.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("wide".to_owned()),
            consent_of("wide"),
            false
        )]
    );
}

/// Work whose build changed source or target while it ran stays busy on the
/// Builds page and says why, and an install keeps a Cancel there.
#[cfg(target_os = "linux")]
#[test]
fn hidden_work_keeps_the_builds_page_busy_and_an_install_cancellable() {
    let opened = Opened::new(&page(), SIZES[0]);
    let mut hidden = page();
    hidden.builds.busy = true;
    hidden.builds.hidden_work = Some(BuildWork::Starting);
    hidden.builds.unavailable = Some(WORK_UNDERWAY.to_owned());
    opened.display(&hidden);
    assert_eq!(opened.text(WORK_UNDERWAY).color, ERROR);
    for name in [
        "Check for updates of the builds",
        "Install Fast",
        "Update Wide",
        "Remove Wide",
    ] {
        assert!(!opened.control(name).enabled, "{name}");
    }
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name.starts_with("Cancel the install of"))
    );
    opened
        .headless
        .click(opened.control("Cancel the install").edges.centre());
    assert_eq!(opened.events(), [Event::CancelBuild]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        opened.assert_tidy_in_view(&format!("hidden install at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

    let mut removing = page();
    removing.builds.busy = true;
    removing.builds.hidden_work = Some(BuildWork::Removing);
    removing.builds.unavailable = Some(WORK_UNDERWAY.to_owned());
    opened.display(&removing);
    assert!(!opened.control("Update Wide").enabled);
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Cancel the install")
    );
}

const BUILD_ACTIONS: [&str; 4] = [
    "Check for updates of the builds",
    "Install Fast",
    "Update Wide",
    "Remove Wide",
];

/// The Builds page with work under way that no card shows, and its sentence when one names it.
fn busy_page(hidden_work: Option<BuildWork>, unavailable: Option<&str>) -> Screen {
    let mut screen = page();
    screen.builds.busy = true;
    screen.builds.hidden_work = hidden_work;
    screen.builds.unavailable = unavailable.map(str::to_owned);
    screen
}

/// Hidden install progress keeps one enabled page Cancel, no card Cancel, and one click
/// cancels once.
#[cfg(target_os = "linux")]
#[test]
fn hidden_install_progress_has_one_page_cancel_and_no_card_cancel() {
    let opened = Opened::new(&page(), SIZES[0]);
    let hidden = busy_page(
        Some(BuildWork::Installing(Progress::Active {
            done: 41,
            total: 100,
        })),
        Some(WORK_UNDERWAY),
    );
    opened.display(&hidden);
    assert_eq!(opened.text(WORK_UNDERWAY).color, ERROR);
    for name in BUILD_ACTIONS {
        assert!(!opened.control(name).enabled, "{name}");
    }
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name.starts_with("Cancel the install of"))
    );
    let cancel = opened.control("Cancel the install");
    assert!(cancel.enabled);
    opened.headless.click(cancel.edges.centre());
    assert_eq!(opened.events(), [Event::CancelBuild]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        assert!(opened.control("Cancel the install").enabled);
        opened.assert_tidy_in_view(&format!("hidden install progress at {width}x{height}"));
    }
}

/// Busy alone, with no unavailable sentence and no work on a card, blocks conflicting build
/// actions; once idle the same controls act.
#[test]
fn busy_alone_blocks_build_actions_and_they_act_once_idle() {
    let opened = Opened::new(&page(), SIZES[0]);
    let busy = busy_page(None, None);
    assert!(busy.builds.cards.iter().all(|card| card.work.is_none()));
    opened.display(&busy);
    assert!(!opened.words().iter().any(|word| word == WORK_UNDERWAY));
    assert!(
        !opened
            .controls()
            .into_iter()
            .any(|node| node.name == "Cancel the install")
    );
    for name in BUILD_ACTIONS {
        let control = opened.control(name);
        assert!(!control.enabled, "{name}");
        opened.headless.click(control.edges.centre());
        assert_eq!(opened.events(), [], "{name}");
    }
    let select = opened.control("Select Wide");
    assert!(select.enabled);
    opened.headless.click(select.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("wide".to_owned()))]
    );

    // Once idle, the same controls work.
    opened.display(&page());
    assert!(!opened.words().iter().any(|word| word == WORK_UNDERWAY));
    for name in BUILD_ACTIONS {
        assert!(opened.control(name).enabled, "{name}");
    }
    opened.headless.click(
        opened
            .control("Check for updates of the builds")
            .edges
            .centre(),
    );
    assert_eq!(opened.events(), [Event::CheckBuilds]);
    opened
        .headless
        .click(opened.control("Update Wide").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("wide".to_owned()),
            consent_of("wide"),
            false
        )]
    );
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_INSTALL);
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Install Fast"));
    opened
        .headless
        .click(opened.control("Remove Wide").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_REMOVE);
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Remove Wide"));
}

/// Pictures of Play with its cards, of the open sheet and of the Builds page with
/// installed, not installed and updatable builds, at 760x560 and 1000x680: nothing overlaps or
/// leaves the window, and every text keeps its contrast.
#[cfg(target_os = "linux")]
#[test]
fn pictures_of_the_cards_the_sheet_and_the_builds_page_keep_their_sizes_and_contrast() {
    let opened = Opened::new(&three(), SIZES[0]);
    for (name, screen) in [
        ("play-cards", three()),
        ("play-sheet-open", sheet(three())),
        ("builds-page-states", page()),
    ] {
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures("builds").join(format!("{name}-{width}x{height}.ppm")));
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
            assert_eq!(waiting, Vec::<String>::new(), "{what}");
        }
    }
}

/// Play's cards, the sheet and the Builds page choose by build identity, so two builds
/// whose display names are equal still choose their own build and larp's official release stays
/// its own choice.
fn twins() -> Screen {
    with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".to_owned()), true),
            named("one", "Twin", Some("v1"), true),
            named("two", "Twin", Some("v1"), true),
        ],
        0,
    )
}

#[test]
fn cards_act_by_build_identity_with_identical_display_names() {
    let opened = Opened::new(&twins(), SIZES[0]);
    let twins_at = |opened: &Opened| -> Vec<Node> {
        opened
            .controls()
            .into_iter()
            .filter(|node| node.name == "Twin")
            .collect()
    };
    let cards = twins_at(&opened);
    assert_eq!(cards.len(), 2, "{cards:?}");
    assert_ne!(cards[0].edges, cards[1].edges);
    opened.headless.click(cards[0].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.click(cards[1].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
    opened
        .headless
        .click(opened.control("larp (official)").edges.centre());
    assert_eq!(opened.events(), [Event::ChooseBuild(BuildRef::Official)]);

    // At 760x560 Play has room for the first two cards only: the visible twin is still its own.
    opened.headless.resize(SIZES[1].0, SIZES[1].1);
    opened.settle();
    let shown = twins_at(&opened);
    assert_eq!(shown.len(), 1, "{shown:?}");
    opened.headless.click(shown[0].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();

    opened.display(&sheet(twins()));
    let cards = twins_at(&opened);
    assert_eq!(cards.len(), 2, "{cards:?}");
    opened.headless.click(cards[0].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.click(cards[1].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
    opened
        .headless
        .click(opened.control("larp (official)").edges.centre());
    assert_eq!(opened.events(), [Event::ChooseBuild(BuildRef::Official)]);

    opened.display(&Screen {
        page: Page::Builds,
        ..twins()
    });
    let selects: Vec<Node> = opened
        .controls()
        .into_iter()
        .filter(|node| node.name == "Select Twin")
        .collect();
    assert_eq!(selects.len(), 2, "{selects:?}");
    opened.headless.click(selects[0].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.click(selects[1].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
}

/// A question keeps the build, its name and the consent it was opened for when the cards
/// reorder or change, and closing it gives the keyboard back to that build alone.
#[test]
fn an_install_question_keeps_its_build_across_a_reordered_refresh_and_returns_focus_to_it() {
    let opened = Opened::new(&page(), SIZES[0]);
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_INSTALL);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));

    // Fast moves after Wide, and the card now carries another consent.
    let mut refreshed = page();
    let fast = refreshed.builds.cards.remove(1);
    refreshed.builds.cards.push(fast);
    refreshed.builds.consents = refreshed
        .builds
        .cards
        .iter()
        .map(|card| match &card.id {
            BuildRef::Official => String::new(),
            BuildRef::Id(id) => format!("{id}-refreshed"),
        })
        .collect();
    opened.display(&refreshed);
    opened.text(ASK_INSTALL);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened
        .headless
        .click(opened.control("Install").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            consent_of("fast"),
            true
        )]
    );
    assert_eq!(opened.focused().as_deref(), Some("Install Fast"));
}

/// A remove question for a build the refresh replaced still acts on that build and gives
/// neither the replacement nor its files anything; Escape, Cancel and closing ask for nothing; a
/// current confirmation still works.
#[test]
fn a_remove_question_for_a_replaced_build_acts_on_no_other_and_focus_leaves_no_other() {
    let removable = || Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                named("fast", "Fast", Some("v1"), true),
                named("wide", "Wide", Some("v1"), true),
            ],
            0,
        )
    };
    let remove_fast = "Remove Fast? Your saves and the other builds stay.";
    let opened = Opened::new(&removable(), SIZES[0]);
    opened
        .headless
        .click(opened.control("Remove Fast").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(remove_fast);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));

    // Fast is gone and Other stands in its old place.
    let refreshed = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                named("other", "Other", Some("v1"), true),
            ],
            0,
        )
    };
    opened.display(&refreshed);
    opened.text(remove_fast);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened
        .headless
        .click(opened.control("Remove").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::RemoveBuild(
            BuildRef::Id("fast".to_owned()),
            consent_of("fast")
        )]
    );
    let focused = opened.focused();
    assert!(
        !focused
            .as_deref()
            .is_some_and(|name| name.contains("Other")),
        "focus came back to the replacement: {focused:?}"
    );

    opened.display(&removable());
    opened
        .headless
        .click(opened.control("Remove Fast").edges.centre());
    opened.text(remove_fast);
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Remove Fast"));

    opened
        .headless
        .click(opened.control("Remove Fast").edges.centre());
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Remove Fast"));

    opened
        .headless
        .click(opened.control("Remove Fast").edges.centre());
    opened
        .headless
        .click(opened.control("Remove").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::RemoveBuild(
            BuildRef::Id("fast".to_owned()),
            consent_of("fast")
        )]
    );

    opened
        .headless
        .click(opened.control("Remove Fast").edges.centre());
    opened.text(remove_fast);
    opened.headless.close();
    assert_eq!(opened.events(), []);
}

/// Pictures of the open question and of the cards after a refresh, at both sizes.
#[cfg(target_os = "linux")]
#[test]
fn pictures_of_the_open_question_and_the_refreshed_cards() {
    let opened = Opened::new(&page(), SIZES[0]);
    opened
        .headless
        .click(opened.control("Install Fast").edges.centre());
    opened.text(ASK_INSTALL);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("questions").join(format!("question-open-{width}x{height}.ppm")));
        opened.assert_tidy(&format!("the question at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    assert_eq!(opened.events(), []);

    let refreshed = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                named("other", "Other", Some("v2"), true),
                named("fast", "Fast", Some("v1"), true),
            ],
            0,
        )
    };
    opened.display(&refreshed);
    assert!(opened.words().iter().any(|text| text == "v2 · Installed"));
    for (width, height) in SIZES {
        let what = format!("the refreshed cards at {width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("post-refresh-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);
    }
}

/// A pointer click, a key press and a screen reader's action each act once on the card
/// they name, including two cards whose names are equal.
#[test]
fn one_press_acts_once_on_the_intended_card() {
    let opened = Opened::new(&three(), SIZES[0]);
    opened.headless.click(opened.control("Fast").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("fast".to_owned()))]
    );
    opened.invoke("Fast");
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("fast".to_owned()))]
    );
    opened.display(&three());
    opened.clear_focus();
    opened.tab_to("Fast");
    opened.headless.press(Key::Space);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("fast".to_owned()))]
    );
    opened.headless.repeat(Key::Space);
    assert_eq!(opened.events(), []);
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("fast".to_owned()))]
    );
    opened
        .headless
        .click(opened.control("larp (official)").edges.centre());
    assert_eq!(opened.events(), [Event::ChooseBuild(BuildRef::Official)]);

    opened.display(&sheet(three()));
    opened.invoke("Fast");
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("fast".to_owned()))]
    );
    opened.invoke("Close build sheet");
    assert_eq!(opened.events(), [Event::CloseBuildSheet]);

    opened.display(&page());
    opened.invoke("Select Wide");
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("wide".to_owned()))]
    );
    opened.invoke("Check for updates of the builds");
    assert_eq!(opened.events(), [Event::CheckBuilds]);
    opened.invoke("Install Fast");
    assert_eq!(opened.events(), []);
    opened.text(ASK_INSTALL);
    opened.invoke("Install");
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            consent_of("fast"),
            true
        )]
    );

    // Two cards of one display name: pointer, keyboard and screen reader each reach their own.
    opened.display(&twins());
    let cards: Vec<Node> = opened
        .controls()
        .into_iter()
        .filter(|node| node.name == "Twin")
        .collect();
    assert_eq!(cards.len(), 2, "{cards:?}");
    opened.headless.click(cards[0].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.click(cards[1].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
    opened.clear_focus();
    opened.tab_to("Twin");
    opened.headless.press(Key::Space);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.press(Key::Tab);
    let second = opened.focused_node().expect("the second Twin");
    assert_eq!(second.name, "Twin");
    assert!(second.edges.is_near(cards[1].edges), "{second:?} {cards:?}");
    opened.headless.press(Key::Space);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
    opened.invoke_nth("Twin", 0);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.invoke_nth("Twin", 1);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );

    opened.display(&Screen {
        page: Page::Builds,
        ..twins()
    });
    let selects: Vec<Node> = opened
        .controls()
        .into_iter()
        .filter(|node| node.name == "Select Twin")
        .collect();
    assert_eq!(selects.len(), 2, "{selects:?}");
    opened.invoke_nth("Select Twin", 1);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
    opened.invoke_nth("Select Twin", 0);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
}

/// A slow or failed build says so on its own card, and the other card's controls wait.
#[cfg(target_os = "linux")]
#[test]
fn a_slow_or_failed_build_shows_feedback_on_its_own_card() {
    let mut screen = page();
    screen.builds.cards[1].work = Some(BuildWork::Installing(Progress::Active {
        done: 41,
        total: 100,
    }));
    screen.builds.cards[2].problem = Some("Wide v2 has no download to install.".to_owned());
    let opened = Opened::new(&screen, SIZES[0]);
    let fast = opened.text("Fast");
    let wide = opened.text("Wide");
    let work = opened.text("Downloading: 41%");
    let problem = opened.text("Wide v2 has no download to install.");
    assert_eq!(problem.color, ERROR);
    assert!(
        work.edges.top >= fast.edges.top && work.edges.bottom <= wide.edges.top,
        "the work is not on Fast's card: {fast:?} {work:?} {wide:?}"
    );
    assert!(
        problem.edges.top >= wide.edges.top,
        "the failure is not on Wide's card: {wide:?} {problem:?}"
    );
    assert!(
        opened
            .controls()
            .iter()
            .any(|node| node.name == "Cancel the install of Fast")
    );
    assert!(!opened.control("Check for updates of the builds").enabled);
    assert!(!opened.control("Update Wide").enabled);
    assert!(!opened.control("Remove Wide").enabled);

    let mut slow = page();
    slow.builds.cards[1].work = Some(BuildWork::LookingUp);
    opened.display(&slow);
    let fast = opened.text("Fast");
    let wide = opened.text("Wide");
    let checking = opened.text("Checking for updates…");
    assert!(
        checking.edges.top >= fast.edges.top && checking.edges.bottom <= wide.edges.top,
        "the look-up is not on Fast's card: {fast:?} {checking:?} {wide:?}"
    );
}

/// The last build of [`many`], whose card is the last one in every list.
#[cfg(target_os = "linux")]
const LAST: &str = "Build 11";

/// larp's official release and eleven installed builds, each with a name and an id of its own, an
/// update, and on every third one the reason its last try failed: more than any list has room
/// for.
#[cfg(target_os = "linux")]
fn many(chosen: usize) -> Screen {
    let builds = (1..=11).map(|number| BuildCard {
        offer: Some(v2()),
        problem: (number % 3 == 0).then(|| {
            format!(
                "Build {number} v2 has no download to install. The maker's page offers several \
                 archives, and none of them is the one this build is made of."
            )
        }),
        ..named(
            &format!("build-{number}"),
            &format!("Build {number}"),
            Some("v1"),
            true,
        )
    });
    with_builds(
        [BuildCard::official(Some("v1.3.1".to_owned()), true)]
            .into_iter()
            .chain(builds)
            .collect(),
        chosen,
    )
}

/// The one box that scrolls in the window. Play's closed match lists behind the sheet have no
/// height, so they show nothing to scroll.
#[cfg(target_os = "linux")]
fn list(opened: &Opened) -> Edges {
    let boxes: Vec<_> = scroll_boxes(&opened.window)
        .into_iter()
        .filter(|list| list.bottom > list.top)
        .collect();
    let [list] = boxes[..] else {
        panic!("not one scrolling box: {boxes:?}");
    };
    list
}

/// The control the keyboard is on, which stands whole in the list with the ring around it, `ring`
/// pixels wide.
#[cfg(target_os = "linux")]
fn focused_in_view(opened: &Opened, ring: f32, what: &str) -> Node {
    // Reading the window makes the sheet's cards, and puts the keyboard on the chosen one then.
    opened.nodes();
    let focused = opened.focused_node().expect("the keyboard on something");
    let ringed = Edges {
        left: focused.edges.left - ring,
        top: focused.edges.top - ring,
        right: focused.edges.right + ring,
        bottom: focused.edges.bottom + ring,
    };
    let list = list(opened);
    assert!(
        list.contains(ringed),
        "{what}: {focused:?} with its ring is outside {list:?}"
    );
    focused
}

/// Presses `key` until the keyboard is on the control called `name`, and checks at each stop that
/// `in_list` says is one of the list's that it stands whole in the list.
#[cfg(target_os = "linux")]
fn walk(
    opened: &Opened,
    key: Key,
    name: &str,
    ring: f32,
    in_list: impl Fn(&str) -> bool,
    what: &str,
) -> usize {
    let mut stops = 0;
    for _ in 0..80 {
        opened.headless.press(key);
        opened.settle();
        let on = opened.focused().expect("the keyboard on something");
        if !opened.focus_is_in_rail() && in_list(&on) {
            focused_in_view(opened, ring, what);
            stops += 1;
        }
        if on == name {
            return stops;
        }
    }
    panic!("{what}: the keyboard never reaches {name}");
}

/// Opens the sheet on `screen`: a sheet that stands is closed and read, so that its cards go,
/// and the window makes the new ones, with the keyboard on the chosen card, when next read.
#[cfg(target_os = "linux")]
fn open_sheet(opened: &Opened, mut screen: Screen, what: &str) {
    screen.builds.sheet = false;
    opened.display(&screen);
    assert!(
        !opened.words().iter().any(|text| text == "CHOOSE BUILD"),
        "{what}: the sheet stayed open"
    );
    screen.builds.sheet = true;
    opened.display(&screen);
}

/// The sheet with more builds than it has room for opens on the chosen one, below its first
/// screen; the keyboard goes to the last one and back to the first with each card whole in view,
/// and a press acts on the card it is on. Rows that grow and a smaller window keep it in view.
#[cfg(target_os = "linux")]
#[test]
fn the_keyboard_stays_in_view_through_a_long_build_sheet() {
    let is_card = |name: &str| name == "larp (official)" || name.starts_with("Build ");
    let opened = Opened::new(&many(0), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("the sheet at {width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        open_sheet(&opened, many(0), &what);
        assert!(
            !opened.words().iter().any(|text| text == LAST),
            "{what}: every build fits"
        );
        open_sheet(&opened, many(9), &what);
        assert_eq!(focused_in_view(&opened, 5.0, &what).name, "Build 9");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("sheet-long-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);

        assert_eq!(walk(&opened, Key::Tab, LAST, 5.0, is_card, &what), 2);
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::ChooseBuild(BuildRef::Id("build-11".to_owned()))],
            "{what}"
        );
        assert_eq!(
            walk(
                &opened,
                Key::Backtab,
                "larp (official)",
                5.0,
                is_card,
                &what
            ),
            11
        );
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::ChooseBuild(BuildRef::Official)],
            "{what}"
        );

        // The cards above the one the keyboard is on grow.
        walk(&opened, Key::Tab, "Build 5", 5.0, is_card, &what);
        let mut grown = sheet(many(9));
        for card in &mut grown.builds.cards[..5] {
            card.line = "A line that takes far more room than the one before it did, over \
                         several lines of the narrow sheet that shows it whole."
                .to_owned();
        }
        opened.display(&grown);
        assert_eq!(focused_in_view(&opened, 5.0, &what).name, "Build 5");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("sheet-refreshed-{width}x{height}.ppm")));
    }

    // The window gets smaller under the card the keyboard is on.
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    open_sheet(&opened, many(5), "before");
    assert_eq!(focused_in_view(&opened, 5.0, "before").name, "Build 5");
    assert_eq!(
        walk(&opened, Key::Tab, "Build 6", 5.0, is_card, "before"),
        1
    );
    opened.headless.resize(SIZES[1].0, SIZES[1].1);
    opened.settle();
    assert_eq!(
        focused_in_view(&opened, 5.0, "in a smaller window").name,
        "Build 6"
    );
}

/// The Builds page with more builds than it has room for: the keyboard goes through every
/// button to the last build's and back with each whole in view, a press acts on the build it is
/// on, and errors that appear above it keep it in view.
#[cfg(target_os = "linux")]
#[test]
fn the_keyboard_stays_in_view_through_a_long_builds_page() {
    let page = |chosen| Screen {
        page: Page::Builds,
        ..many(chosen)
    };
    let is_button = |name: &str| {
        ["Select ", "Update ", "Remove "]
            .iter()
            .any(|act| name.starts_with(act))
    };
    let opened = Opened::new(&page(9), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("the Builds page at {width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        opened.display(&page(9));
        assert!(
            !opened.words().iter().any(|text| text == LAST),
            "{what}: every build fits"
        );
        opened.clear_focus();
        // The official release has SELECT alone, the chosen build no SELECT, the others all three.
        let last = format!("Remove {LAST}");
        assert_eq!(walk(&opened, Key::Tab, &last, 6.0, is_button, &what), 33);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("page-long-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);
        walk(
            &opened,
            Key::Backtab,
            &format!("Select {LAST}"),
            6.0,
            is_button,
            &what,
        );
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::ChooseBuild(BuildRef::Id("build-11".to_owned()))],
            "{what}"
        );
        assert_eq!(
            walk(
                &opened,
                Key::Backtab,
                "Select larp (official)",
                6.0,
                is_button,
                &what
            ),
            30
        );
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::ChooseBuild(BuildRef::Official)],
            "{what}"
        );

        // Every other build above the one the keyboard is on says why it failed.
        walk(&opened, Key::Tab, "Update Build 5", 6.0, is_button, &what);
        let mut failed = page(9);
        for card in &mut failed.builds.cards[1..5] {
            card.problem = Some(
                "Couldn't reach the maker's page. Check your network, then look for updates of \
                 this build again."
                    .to_owned(),
            );
        }
        opened.display(&failed);
        assert_eq!(focused_in_view(&opened, 6.0, &what).name, "Update Build 5");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("page-refreshed-{width}x{height}.ppm")));
    }
}
