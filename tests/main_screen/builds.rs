//! The build cards on Play, the build sheet over its right column, and the Builds page: what each
//! shows, what each control asks for, and the questions before an install and a removal.

#[cfg(target_os = "linux")]
use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
use i_slint_core::items::AccessibleRole;
#[cfg(target_os = "linux")]
use sixstar::engine::request::Site;
#[cfg(target_os = "linux")]
use sixstar::ui::{
    AddBuild, BuildQuestion, ChangedOption, ChangesQuestion, FileChoice, FileRow, OwnCard,
    Progress, Section,
};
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
/// The colour of a lit mark tile: the page's white.
#[cfg(target_os = "linux")]
const WHITE: [u8; 3] = [0xF9, 0xF9, 0xF9];
#[cfg(target_os = "linux")]
const ERROR: [u8; 3] = [0xFE, 0xC4, 0xD7];
/// The colour of the quiet text of the request row at rest.
#[cfg(target_os = "linux")]
const QUIET: [u8; 3] = [0xE1, 0xDE, 0xE0];
/// The titles of the two questions, which name the build and what is asked of it.
const ASK_INSTALL: &str = "Install Fast unchecked?";
const ASK_REMOVE: &str = "Remove Wide?";
#[cfg(target_os = "linux")]
const WHILE_PLAYING: &str = "Builds can't change while the game is running.";
const WORK_UNDERWAY: &str = "A build is being installed or removed.";
const CHECK: &str = "Check for updates";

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
        gray: false,
        reason: String::new(),
        sentence: String::new(),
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
        builds: Box::new(Builds {
            cards,
            consents,
            chosen,
            ..Builds::default()
        }),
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

/// No text says "PLAY STARTS"; Play's card opens the sheet, and in the sheet the chosen card
/// stands apart by its look alone.
#[cfg(target_os = "linux")]
#[test]
fn nothing_says_play_starts_and_the_chosen_card_stands_apart_by_its_look() {
    assert!(says_play_starts(&["PLAY STARTS".to_owned()]));
    assert!(says_play_starts(&["Choose what Play starts.".to_owned()]));
    assert!(!says_play_starts(&["BUILD".to_owned(), "Play".to_owned()]));

    let opened = Opened::new(&two_installed(), SIZES[0]);
    let mut blocked = two_installed();
    blocked.builds.cards[1].gray = true;
    for (name, screen) in [
        ("play-two-builds", two_installed()),
        ("play-blocked", blocked),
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
            if name != "play-sheet" {
                let card = opened.control("Build: Fast");
                assert_eq!(card.description, "v1", "{what}");
                assert_eq!(card.enabled, name == "play-two-builds", "{what}");
                continue;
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

/// Play's one card opens the sheet, whose cards choose among the builds on this computer: one not
/// installed stands on the Builds page alone. Close and Escape close it, and All builds opens the
/// Builds page.
#[cfg(target_os = "linux")]
#[test]
fn cards_and_the_sheet_choose_and_the_sheet_closes_or_leads_to_the_builds_page() {
    let opened = Opened::new(&three(), SIZES[0]);
    let told = |node: Node| (node.role, node.name, node.checked, node.enabled);
    let play: Vec<_> = opened
        .controls()
        .into_iter()
        .filter(|node| node.name.starts_with("Build: "))
        .map(told)
        .collect();
    assert_eq!(
        play,
        [(
            AccessibleRole::Button,
            "Build: larp (official)".to_owned(),
            None,
            true
        )]
    );
    assert_eq!(
        opened.control("Build: larp (official)").description,
        "v1.3.1"
    );
    opened
        .headless
        .click(opened.control("Build: larp (official)").edges.centre());
    assert_eq!(opened.events(), [Event::OpenBuildSheet]);

    opened.display(&sheet(three()));
    let words = opened.words();
    assert!(words.iter().any(|text| text == "BUILD"), "{words:?}");
    assert_eq!(opened.control("Fast").description, "v1");
    assert!(!opened.controls().iter().any(|node| node.name == "Wide"));
    // The right column gives way to the sheet.
    assert!(!opened.controls().iter().any(|node| node.name == "Sound"));
    assert_eq!(opened.focused().as_deref(), Some("larp (official)"));
    for (name, events) in [
        (
            "Fast",
            vec![Event::ChooseBuild(BuildRef::Id("fast".to_owned()))],
        ),
        ("Close", vec![Event::CloseBuildSheet]),
        ("All builds", vec![Event::OpenBuilds]),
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

    // Closed again, the keyboard is back on Play's card.
    opened.display(&three());
    assert_eq!(opened.focused().as_deref(), Some("Build: larp (official)"));
}

/// The sheet closing because another page opens leaves the keyboard off Play's hidden card.
#[test]
fn the_sheet_closing_for_another_page_leaves_focus_off_the_hidden_change() {
    let opened = Opened::new(&sheet(three()), SIZES[0]);
    let mut builds = three();
    builds.page = Page::Builds;
    opened.display(&builds);
    assert_ne!(opened.focused().as_deref(), Some("Build: larp (official)"));
}

/// Installing a build whose warning is not answered asks first, with the safe answer focused;
/// that answer, Escape and closing the window ask for nothing; INSTALL asks for the install with
/// the warning answered. A build whose warning was answered installs and updates without asking,
/// and larp's official release has no such control.
#[cfg(target_os = "linux")]
#[test]
fn an_install_asks_first_with_the_safe_answer_focused_and_only_install_installs() {
    let opened = Opened::new(&page(), SIZES[0]);
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(
        names,
        [
            "Add build",
            CHECK,
            "larp (official)",
            "Install Fast",
            "Wide",
            "Update Wide",
            "Remove Wide",
            "Request a build",
        ]
    );
    for (how, answer) in [
        ("Enter on the safe answer", Key::Return),
        ("Escape", Key::Escape),
    ] {
        opened
            .headless
            .click(opened.control("Install Fast").edges.centre());
        assert_eq!(opened.events(), [], "{how}: no answer yet");
        opened.text(ASK_INSTALL);
        assert_eq!(opened.focused().as_deref(), Some("Don't install"), "{how}");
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
    opened.settle();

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

/// A removal asks once with the safe answer focused; only REMOVE asks for it.
#[cfg(target_os = "linux")]
#[test]
fn a_removal_asks_once_with_the_safe_answer_focused() {
    let opened = Opened::new(&page(), SIZES[1]);
    opened
        .headless
        .click(opened.control("Remove Wide").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_REMOVE);
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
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

/// The Builds page tells of each build whether SixStar checked it, its version, the newer one and
/// what that downloads; it says why a try failed, shows an install under way with its Cancel, and
/// while the game runs says why nothing changes; every control of it works.
#[cfg(target_os = "linux")]
#[test]
fn the_builds_page_shows_each_state_and_its_controls_work() {
    let opened = Opened::new(&page(), SIZES[0]);
    let shields: Vec<String> = opened
        .nodes()
        .into_iter()
        .map(|node| node.name)
        .filter(|name| name == "Checked" || name == "Unchecked")
        .collect();
    assert_eq!(shields, ["Checked", "Unchecked", "Unchecked"]);
    // Fast has the one line it would install, Wide its own and the one an update brings.
    for (build, line) in [
        ("larp (official)", vec!["v1.3.1"]),
        ("Fast", vec!["v2", "INSTALL 96\u{a0}MB"]),
        ("Wide", vec!["v1", "v2", "UPDATE 96\u{a0}MB"]),
    ] {
        let name = opened.text(build).edges;
        let said: Vec<String> = opened
            .texts()
            .into_iter()
            .filter(|text| {
                let (_, middle) = text.edges.centre();
                (middle - name.centre().1).abs() <= 12.0
                    && (text.text.starts_with('v') || text.text.ends_with("MB"))
            })
            .map(|text| text.text)
            .collect();
        assert_eq!(said, line, "{build}");
    }
    for control in opened.controls() {
        assert!(control.enabled, "{control:?}");
    }
    for (name, event) in [
        (CHECK, Event::CheckBuilds),
        ("Wide", Event::ChooseBuild(BuildRef::Id("wide".to_owned()))),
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
    opened.text("Downloading: 41% of 96\u{a0}MB");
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
    opened.saying("Downloading: 96\u{a0}MB");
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
    assert!(!opened.controls().iter().any(|node| node.name == "Wide"));

    // With no maker build offered, checking has nothing to ask, and its button is not there.
    let mut alone = page();
    alone.builds.cards.truncate(1);
    opened.display(&alone);
    assert!(!opened.nodes().iter().any(|node| node.name == CHECK));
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

    // While the game runs: why, and nothing but picking a build does anything.
    let mut playing = page();
    playing.builds.unavailable = Some(WHILE_PLAYING.to_owned());
    opened.display(&playing);
    opened.text(WHILE_PLAYING);
    for (name, enabled) in [
        (CHECK, false),
        ("Install Fast", false),
        ("Wide", true),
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

/// A damaged installed build says its files are missing or changed, can still be removed, and
/// offers a REPAIR that installs its own version anew.
#[cfg(target_os = "linux")]
#[test]
fn a_damaged_installed_build_offers_a_repair_beside_its_removal() {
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
        opened.saying("missing or changed");
        opened.assert_tidy_in_view(&format!("damaged build at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.settle();
    let repair = opened.control("Repair Wide");
    assert!(repair.enabled);
    assert!(opened.control("Remove Wide").enabled);
    opened.headless.click(repair.edges.centre());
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
    opened.text(WORK_UNDERWAY);
    for name in [CHECK, "Install Fast", "Update Wide", "Remove Wide"] {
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

const BUILD_ACTIONS: [&str; 4] = [CHECK, "Install Fast", "Update Wide", "Remove Wide"];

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
    opened.text(WORK_UNDERWAY);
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
    let pick = opened.control("Wide");
    assert!(pick.enabled);
    opened.headless.click(pick.edges.centre());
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
    opened.headless.click(opened.control(CHECK).edges.centre());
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
        .click(opened.control("Don't install").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Install Fast"));
    opened.settle();
    opened
        .headless
        .click(opened.control("Remove Wide").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_REMOVE);
    opened.headless.click(opened.control("Keep").edges.centre());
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
    opened.display(&sheet(twins()));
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

    opened.display(&Screen {
        page: Page::Builds,
        ..twins()
    });
    let rows = twins_at(&opened);
    assert_eq!(rows.len(), 2, "{rows:?}");
    opened.headless.click(rows[0].edges.centre());
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("one".to_owned()))]
    );
    opened.headless.click(rows[1].edges.centre());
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
    assert_eq!(opened.focused().as_deref(), Some("Don't install"));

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
    assert_eq!(opened.focused().as_deref(), Some("Don't install"));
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
/// neither the replacement nor its files anything; Escape, KEEP and closing ask for nothing; a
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
    let remove_fast = "Remove Fast?";
    let opened = Opened::new(&removable(), SIZES[0]);
    opened
        .headless
        .click(opened.control("Remove Fast").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(remove_fast);
    assert_eq!(opened.focused().as_deref(), Some("Keep"));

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
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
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
    opened.headless.click(opened.control("Keep").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Remove Fast"));
    opened.settle();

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
    opened.settle();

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
        .click(opened.control("Don't install").edges.centre());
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
    opened.text("Other");
    opened.text("v2");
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
    opened.display(&sheet(three()));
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
    opened.display(&sheet(three()));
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
    opened.invoke("Close");
    assert_eq!(opened.events(), [Event::CloseBuildSheet]);

    opened.display(&page());
    opened.invoke("Wide");
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("wide".to_owned()))]
    );
    opened.invoke(CHECK);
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
    opened.display(&sheet(twins()));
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
    opened.invoke_nth("Twin", 1);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(BuildRef::Id("two".to_owned()))]
    );
    opened.invoke_nth("Twin", 0);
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
    let work = opened.text("Downloading: 41% of 96\u{a0}MB");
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
    assert!(!opened.control(CHECK).enabled);
    assert!(!opened.control("Update Wide").enabled);
    assert!(!opened.control("Remove Wide").enabled);

    let mut slow = page();
    slow.builds.cards[1].work = Some(BuildWork::LookingUp);
    opened.display(&slow);
    let fast = opened.text("Fast");
    let wide = opened.text("Wide");
    let mut spinners = opened.nodes();
    spinners.retain(|node| node.name == "Checking for updates");
    assert_eq!(spinners.len(), 1, "{spinners:?}");
    let checking = spinners.remove(0);
    assert!(
        checking.edges.top >= fast.edges.top && checking.edges.bottom <= wide.edges.top,
        "the look-up is not on Fast's card: {fast:?} {checking:?} {wide:?}"
    );
}

/// The keyboard stays on a build's row while its acts come and go.
#[test]
fn an_install_hands_the_keyboard_on_to_what_stops_it_and_then_to_the_build() {
    let mut page = page();
    page.builds.cards[1].ask_first = false;
    let opened = Opened::new(&page, SIZES[0]);
    opened.tab_to("Install Fast");
    opened.headless.press(Key::Return);
    let mut installing = page.clone();
    installing.builds.cards[1].work = Some(BuildWork::Starting);
    opened.display(&installing);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Cancel the install of Fast")
    );
    let mut installed = page;
    installed.builds.cards[1] = card("Fast", Some("v2"), true);
    opened.display(&installed);
    assert_eq!(opened.focused().as_deref(), Some("Fast"));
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
        !opened.words().iter().any(|text| text == "BUILD"),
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
        walk(&opened, Key::Tab, "Build 5", 5.0, is_card, &what);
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

/// The Builds page with more builds than it has room for: the keyboard goes through every row
/// and its buttons to the last build's and back with each whole in view, a press acts on the
/// build it is on, and errors that appear above it keep it in view.
#[cfg(target_os = "linux")]
#[test]
fn the_keyboard_stays_in_view_through_a_long_builds_page() {
    let page = |chosen| Screen {
        page: Page::Builds,
        ..many(chosen)
    };
    let in_list = |name: &str| {
        name == "larp (official)"
            || ["Build ", "Update ", "Remove "]
                .iter()
                .any(|start| name.starts_with(start))
    };
    // The widest ring here: a border of two pixels one pixel off a button.
    let ring = 3.0;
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
        // The official release is its row alone; each of the eleven others has two buttons on it.
        let last = format!("Remove {LAST}");
        assert_eq!(walk(&opened, Key::Tab, &last, ring, in_list, &what), 34);
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("page-long-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);
        walk(&opened, Key::Backtab, LAST, ring, in_list, &what);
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
                ring,
                in_list,
                &what
            ),
            31
        );
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::ChooseBuild(BuildRef::Official)],
            "{what}"
        );

        // Every other build above the one the keyboard is on says why it failed.
        walk(&opened, Key::Tab, "Update Build 5", ring, in_list, &what);
        let mut failed = page(9);
        for card in &mut failed.builds.cards[1..5] {
            card.problem = Some(
                "Couldn't reach the maker's page. Check your network, then look for updates of \
                 this build again."
                    .to_owned(),
            );
        }
        opened.display(&failed);
        assert_eq!(focused_in_view(&opened, ring, &what).name, "Update Build 5");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("page-refreshed-{width}x{height}.ppm")));
    }
}

/// A build on the Builds page that this computer is not offered, as its gray card.
#[cfg(target_os = "linux")]
fn gray(id: &str, name: &str, reason: &str, ask_first: bool) -> BuildCard {
    BuildCard {
        gray: true,
        reason: reason.to_owned(),
        ask_first,
        ..named(id, name, None, false)
    }
}

/// The Builds page with larp's official release, a build that fits, a gray one, the chosen one
/// gray, a tried and installed one that keeps its reason, and a "Soon" entry.
#[cfg(target_os = "linux")]
fn gray_page() -> Screen {
    Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                card("Wide", Some("v1"), true),
                gray("gimzzy", "Gimzzy Larp", "Made for Linux.", true),
                BuildCard {
                    sentence: "This build needs an AMD card. Pick another one.".to_owned(),
                    version: Some("v1".to_owned()),
                    installed: true,
                    ..gray("fast", "Fast", "Made for AMD cards.", true)
                },
                BuildCard {
                    reason: "Made for Windows.".to_owned(),
                    ..card("Tried", Some("v1"), true)
                },
                BuildCard {
                    source: BuildSource::Soon,
                    gray: true,
                    line: String::new(),
                    ..named("victory", "VIctory", None, false)
                },
            ],
            3,
        )
    }
}

/// A gray card shows its reason in quiet text and asks one question before it installs anything:
/// the safe answer in focus, Escape changing nothing, the button back in focus after, and the
/// chosen card's sentence in place of the reason while its question still names the reason.
#[cfg(target_os = "linux")]
#[test]
fn a_gray_card_asks_its_question_and_only_try_installs() {
    let opened = Opened::new(&gray_page(), SIZES[0]);
    // The badges: the official release is checked, each build from its maker is unchecked, and
    // the "Soon" entry has its own badge and no shield.
    let badges: Vec<String> = opened
        .nodes()
        .into_iter()
        .map(|node| node.name)
        .filter(|name| name == "Checked" || name == "Unchecked" || name == "Soon")
        .collect();
    assert_eq!(
        badges,
        [
            "Checked",
            "Unchecked",
            "Unchecked",
            "Unchecked",
            "Unchecked",
            "Soon"
        ]
    );
    // The chosen gray card says her sentence in place of the reason; the gray card that is not
    // chosen says its reason.
    opened.text("Made for Linux.");
    opened.text("This build needs an AMD card. Pick another one.");
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == "Made for AMD cards."),
        "the chosen card shows her sentence in place of the reason"
    );
    // A gray card is no radio button, and its only act is TRY ANYWAY: no INSTALL or UPDATE.
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Gimzzy Larp" || node.name == "Fast"),
        "{:?}",
        opened.controls()
    );
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name.starts_with("Install ") || node.name.starts_with("Update ")),
        "{:?}",
        opened.controls()
    );
    assert!(opened.control("Try Gimzzy Larp anyway").enabled);
    // The Soon card has no control at all.
    opened.text("VIctory");
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name.contains("VIctory"))
    );

    // The question names the gray card's reason, never the chosen card's sentence.
    for (how, answer) in [
        ("Enter on the safe answer", Key::Return),
        ("Escape", Key::Escape),
    ] {
        opened
            .headless
            .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
        assert_eq!(opened.events(), [], "{how}");
        opened.text("Try Gimzzy Larp anyway?");
        opened.text("Made for Linux. It may not start. SixStar doesn't check it.");
        assert_eq!(opened.focused().as_deref(), Some("Don't try"), "{how}");
        opened.headless.press(answer);
        assert_eq!(opened.events(), [], "{how}");
        assert!(
            !opened
                .words()
                .iter()
                .any(|text| text == "Try Gimzzy Larp anyway?"),
            "{how}: the question stays"
        );
        assert_eq!(
            opened.focused().as_deref(),
            Some("Try Gimzzy Larp anyway"),
            "{how}"
        );
    }
    opened
        .headless
        .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
    opened.headless.click(opened.control("Try").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::TryBuild(
            BuildRef::Id("gimzzy".to_owned()),
            consent_of("gimzzy")
        )]
    );
    assert_eq!(opened.focused().as_deref(), Some("Try Gimzzy Larp anyway"));
    opened.settle();

    // The chosen card's question names its reason, not its sentence.
    opened
        .headless
        .click(opened.control("Try Fast anyway").edges.centre());
    opened.text("Made for AMD cards. It may not start. SixStar doesn't check it.");
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text.contains("Pick another one.") && text.contains("It may not start"))
    );
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), []);

    // With no sandbox holding the game, the question says so as the install warning does.
    let mut free = gray_page();
    free.more.advanced.sandbox_off = true;
    opened.display(&free);
    opened
        .headless
        .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
    opened.text(
        "Made for Linux. It may not start. SixStar doesn't check it. No sandbox holds it: it can \
         read and change all your files.",
    );
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), []);

    // A tried build whose install stopped keeps its yes: its button installs without a question.
    let mut tried = gray_page();
    tried.builds.cards[2] = gray("gimzzy", "Gimzzy Larp", "Made for Linux.", false);
    opened.display(&tried);
    opened
        .headless
        .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("gimzzy".to_owned()),
            consent_of("gimzzy"),
            false
        )]
    );
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == "Try Gimzzy Larp anyway?")
    );
}

/// With the keyboard alone every control is reached in the order it stands, a gray card is no
/// radio button, the tried installed one is, and the gray card's button gets the keyboard back
/// after the question.
#[cfg(target_os = "linux")]
#[test]
fn the_keyboard_reaches_the_gray_cards_controls_in_order() {
    let screen = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                card("Plain", Some("v1"), true),
                BuildCard {
                    reason: "Made for AMD cards.".to_owned(),
                    ..card("Fast", Some("v1"), true)
                },
                gray("gimzzy", "Gimzzy Larp", "Made for Linux.", true),
                BuildCard {
                    source: BuildSource::Soon,
                    gray: true,
                    line: String::new(),
                    ..named("victory", "VIctory", None, false)
                },
            ],
            0,
        )
    };
    let opened = Opened::new(&screen, SIZES[0]);
    let expected = [
        "Add build",
        CHECK,
        "larp (official)",
        "Plain",
        "Remove Plain",
        "Fast",
        "Remove Fast",
        "Try Gimzzy Larp anyway",
        "Request a build",
    ];
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(names, expected);
    opened.clear_focus();
    // The look for updates and ADD BUILD stand beside the page's title, over the list.
    let in_list = |name: &str| name != CHECK && name != "Add build" && expected.contains(&name);
    for name in expected {
        assert_eq!(
            walk(&opened, Key::Tab, name, 3.0, in_list, "the keyboard order"),
            usize::from(name != CHECK) * usize::from(name != "Add build"),
            "{name}"
        );
    }
    let roles: Vec<(String, AccessibleRole)> = opened
        .controls()
        .into_iter()
        .filter(|node| node.name == "Plain" || node.name == "Fast" || node.name == "Gimzzy Larp")
        .map(|node| (node.name, node.role))
        .collect();
    assert_eq!(
        roles,
        [
            ("Plain".to_owned(), AccessibleRole::RadioButton),
            ("Fast".to_owned(), AccessibleRole::RadioButton),
        ]
    );
    // The question's answer gives the keyboard back to the gray card's button.
    opened
        .headless
        .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
    opened.text("Try Gimzzy Larp anyway?");
    assert_eq!(opened.focused().as_deref(), Some("Don't try"));
    opened
        .headless
        .click(opened.control("Don't try").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Try Gimzzy Larp anyway"));
    opened.settle();
    opened.headless.press(Key::Return);
    opened.text("Try Gimzzy Larp anyway?");
    opened.headless.click(opened.control("Try").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::TryBuild(
            BuildRef::Id("gimzzy".to_owned()),
            consent_of("gimzzy")
        )]
    );
    assert_eq!(opened.focused().as_deref(), Some("Try Gimzzy Larp anyway"));
}

/// What the list drops, on Play, in the build sheet, on Builds and on Mods, with sentences of 300
/// characters, where CI keeps the window's pictures.
#[cfg(target_os = "linux")]
#[test]
fn pictures_of_what_the_list_drops() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let states = crate::tour::play().into_iter().chain(crate::tour::places());
    let mut drawn = 0;
    for (name, screen) in states {
        if !(name.contains("drop") || name.starts_with("build-") || name.ends_with("-blocked")) {
            continue;
        }
        for (width, height) in [(1000, 680), (760, 560)] {
            opened.display(&screen);
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let what = format!("{name}-{width}x{height}");
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures("dropped").join(format!("{what}.ppm")));
            opened.assert_tidy_in_view(&what);
            drawn += 1;
        }
    }
    assert!(drawn >= 14, "only {drawn} pictures of what the list drops");
}

/// Each press of Play that waits for the yes to a broken version opens one question over Play, with
/// the list's sentence; the safe answer starts nothing, and the other one hands the yes over.
#[cfg(target_os = "linux")]
#[test]
fn a_press_of_play_asks_once_about_a_broken_version() {
    let mut screen = two_installed();
    screen.builds.cards[1].reason = "Saves can be lost.".to_owned();
    let opened = Opened::new(&screen, SIZES[0]);
    let asks = || opened.words().iter().any(|text| text == "Try Fast anyway?");
    assert!(!asks(), "nobody pressed Play");
    screen.builds.broken_asked = 1;
    opened.display(&screen);
    assert!(asks());
    let sentence = |text: &String| text == "Saves can be lost.";
    assert!(opened.words().iter().any(sentence));
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    for (width, height) in [(1000, 680), (760, 560)] {
        opened.headless.resize(width, height);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("questions").join(format!("question-broken-{width}x{height}.ppm")));
    }
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    assert_eq!(opened.events(), []);
    // The next screen of the same press asks nothing again.
    screen.builds.checking = true;
    opened.display(&screen);
    assert!(!asks());

    screen.builds.broken_asked = 2;
    opened.display(&screen);
    opened.settle();
    opened
        .headless
        .click(opened.control("Play anyway").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::TryBuild(
            BuildRef::Id("fast".to_owned()),
            consent_of("fast")
        )]
    );
}

/// With the keyboard, TRY on an installed gray card whose build becomes ordinary hands the
/// keyboard on to what the card then offers: its own pick, when no install or update stands.
#[cfg(target_os = "linux")]
#[test]
fn a_try_answer_hands_the_keyboard_on_to_what_the_card_offers() {
    let screen = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), false),
                BuildCard {
                    version: Some("v1".to_owned()),
                    installed: true,
                    ..gray("gimzzy", "Gimzzy Larp", "Made for Linux.", true)
                },
                BuildCard {
                    sentence: "This build needs an AMD card. Pick another one.".to_owned(),
                    version: Some("v1".to_owned()),
                    installed: true,
                    ..gray("fast", "Fast", "Made for AMD cards.", true)
                },
            ],
            2,
        )
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (index, id, name, try_name, reason) in [
        (
            1,
            "gimzzy",
            "Gimzzy Larp",
            "Try Gimzzy Larp anyway",
            "Made for Linux.",
        ),
        (2, "fast", "Fast", "Try Fast anyway", "Made for AMD cards."),
    ] {
        opened.clear_focus();
        opened.tab_to(try_name);
        opened.headless.press(Key::Return);
        assert_eq!(opened.focused().as_deref(), Some("Don't try"), "{name}");
        opened.headless.press(Key::Tab);
        assert_eq!(opened.focused().as_deref(), Some("Try"), "{name}");
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::TryBuild(BuildRef::Id(id.to_owned()), consent_of(id))],
            "{name}"
        );
        assert_eq!(opened.focused().as_deref(), Some(try_name), "{name}");
        // The launcher's answer: the card is ordinary and installed, keeps its reason, and has
        // no install or update to offer.
        let mut tried = screen.clone();
        tried.builds.cards[index].gray = false;
        tried.builds.cards[index].reason = reason.to_owned();
        tried.builds.cards[index].sentence = String::new();
        tried.builds.cards[index].offer = None;
        opened.display(&tried);
        assert_eq!(
            opened.focused().as_deref(),
            Some(name),
            "after TRY on {name}"
        );
        opened.display(&screen);
    }
}

/// Play's own list shows a tried build as any installed one, the chosen gray one as the played
/// one, and never a gray build that is not chosen nor a "Soon" entry.
#[cfg(target_os = "linux")]
#[test]
fn the_sheet_shows_the_tried_one_the_chosen_one_and_no_other_gray_one() {
    let mut main = gray_page();
    main.page = Page::Main;
    let opened = Opened::new(&sheet(main), SIZES[0]);
    let words = opened.words();
    assert!(words.iter().any(|text| text == "Tried"), "{words:?}");
    assert!(words.iter().any(|text| text == "Fast"), "{words:?}");
    assert!(!words.iter().any(|text| text == "Gimzzy Larp"), "{words:?}");
    assert!(!words.iter().any(|text| text == "VIctory"), "{words:?}");
    let controls: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert!(controls.iter().any(|name| name == "Tried"), "{controls:?}");
    assert!(controls.iter().any(|name| name == "Fast"), "{controls:?}");
    assert!(
        !controls.iter().any(|name| name == "Gimzzy Larp"),
        "{controls:?}"
    );
    assert!(
        !controls.iter().any(|name| name.contains("VIctory")),
        "{controls:?}"
    );
}

/// The refresh button is absent when only gray builds and a "Soon" entry are left to ask about,
/// and a tried and installed build brings it back.
#[cfg(target_os = "linux")]
#[test]
fn the_refresh_button_is_absent_when_only_gray_builds_remain() {
    let alone = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                gray("gimzzy", "Gimzzy Larp", "Made for Linux.", true),
                BuildCard {
                    source: BuildSource::Soon,
                    gray: true,
                    line: String::new(),
                    ..named("victory", "VIctory", None, false)
                },
            ],
            0,
        )
    };
    let opened = Opened::new(&alone, SIZES[0]);
    assert!(!opened.controls().iter().any(|node| node.name == CHECK));
    let mut tried = alone;
    tried.builds.cards[1] = BuildCard {
        reason: "Made for Linux.".to_owned(),
        ..named("gimzzy", "Gimzzy Larp", Some("v1"), true)
    };
    opened.display(&tried);
    assert!(opened.controls().iter().any(|node| node.name == CHECK));
}

/// Pictures of the gray cards, the "Soon" entry and the try question at every size: gray, chosen
/// and gray, tried and installed, "Soon", a long name with a long line and reason, more cards
/// than fit, the pointer on a gray card's button, the keyboard on it, the question with and
/// without a sandbox, and a failed try: nothing overlaps or leaves the window and every text
/// keeps its contrast.
#[cfg(target_os = "linux")]
#[test]
fn pictures_of_the_gray_cards_the_soon_entry_and_the_try_question() {
    let sizes = [(1000, 680), (760, 560), (2560, 1440)];
    let opened = Opened::new(&gray_page(), SIZES[0]);
    for (width, height) in sizes {
        let what = format!("the gray cards at {width}x{height}");
        opened.display(&gray_page());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("gray-cards-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            assert!(!text.is_cut, "{what}: {text:?}");
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
        }
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&gray_page());
    opened.settle();

    // The pointer on a gray card's button, and the keyboard on it.
    let button = opened.control("Try Gimzzy Larp anyway");
    opened.headless.point_at(button.edges.centre());
    opened.settle();
    let picture = opened.headless.picture(SIZES[0].0, SIZES[0].1);
    picture.write(&pictures("builds").join("gray-card-pointer-1000x680.ppm"));
    opened.assert_tidy_in_view("the pointer on TRY ANYWAY");
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.tab_to("Try Gimzzy Larp anyway");
    opened.settle();
    let picture = opened.headless.picture(SIZES[0].0, SIZES[0].1);
    picture.write(&pictures("builds").join("gray-card-keyboard-1000x680.ppm"));
    opened.assert_tidy_in_view("the keyboard on TRY ANYWAY");

    // The try question, with a sandbox and without one.
    opened
        .headless
        .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
    opened.text("Try Gimzzy Larp anyway?");
    opened.settle();
    for (width, height) in sizes {
        let what = format!("the try question at {width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("questions").join(format!("question-try-{width}x{height}.ppm")));
        opened.assert_tidy(&what);
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.headless.press(Key::Escape);
    let mut free = gray_page();
    free.more.advanced.sandbox_off = true;
    opened.display(&free);
    opened
        .headless
        .click(opened.control("Try Gimzzy Larp anyway").edges.centre());
    opened.text(
        "Made for Linux. It may not start. SixStar doesn't check it. No sandbox holds it: it can \
         read and change all your files.",
    );
    opened.settle();
    for (width, height) in sizes {
        let what = format!("the try question without a sandbox at {width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture
            .write(&pictures("questions").join(format!("question-try-free-{width}x{height}.ppm")));
        opened.assert_tidy(&what);
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.headless.press(Key::Escape);

    // A failed try keeps the gray card and says what failed.
    let mut failed = gray_page();
    failed.builds.cards[2] = BuildCard {
        problem: Some(
            "The drive filled up while getting Gimzzy Larp. Free some space, then try again."
                .to_owned(),
        ),
        ..gray("gimzzy", "Gimzzy Larp", "Made for Linux.", false)
    };
    opened.display(&failed);
    for (width, height) in sizes {
        let what = format!("the failed try at {width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("gray-card-failed-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

    // A long name with a long line and a two-sentence reason, and a "Soon" entry with a line.
    let long_name = "An Extraordinarily Long Build Name Of Its Own";
    let chosen_long = "Another Extraordinarily Long Build Name";
    let long_line = "A line under the name that wraps onto a second line in the smallest window \
                     and still reads.";
    let long = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                BuildCard {
                    line: long_line.to_owned(),
                    ..gray(
                        "long",
                        long_name,
                        "Made for Windows, Linux and macOS. Made for AMD, NVIDIA and Intel cards.",
                        true,
                    )
                },
                BuildCard {
                    line: long_line.to_owned(),
                    sentence: "This build is made for Windows, Linux and macOS. Pick another one."
                        .to_owned(),
                    ..gray(
                        "chosen-long",
                        chosen_long,
                        "Made for Windows, Linux and macOS.",
                        true,
                    )
                },
                BuildCard {
                    source: BuildSource::Soon,
                    gray: true,
                    line: "A line of the signed list under its name.".to_owned(),
                    ..named("later", "Later Build", None, false)
                },
            ],
            2,
        )
    };
    opened.display(&long);
    for (width, height) in sizes {
        let what = format!("the long gray cards at {width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("gray-cards-long-{width}x{height}.ppm")));
        opened.assert_tidy_in_view_cutting(&what, |text| {
            text.text == long_name || text.text == chosen_long
        });
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

    // More cards than fit: fitting, gray, tried and "Soon" cards down the page.
    let crowd = Screen {
        page: Page::Builds,
        ..with_builds(
            [BuildCard::official(Some("v1.3.1".to_owned()), true)]
                .into_iter()
                .chain(
                    (1..=4)
                        .map(|n| named(&format!("fit-{n}"), &format!("Fit {n}"), Some("v1"), true)),
                )
                .chain((1..=4).map(|n| {
                    gray(
                        &format!("gray-{n}"),
                        &format!("Gray {n}"),
                        "Made for AMD cards.",
                        true,
                    )
                }))
                .chain((1..=2).map(|n| BuildCard {
                    source: BuildSource::Soon,
                    gray: true,
                    line: String::new(),
                    ..named(&format!("soon-{n}"), &format!("Soon {n}"), None, false)
                }))
                .collect(),
            0,
        )
    };
    opened.display(&crowd);
    for (width, height) in sizes {
        let what = format!("the many gray cards at {width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("gray-cards-many-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&what);
    }
}

/// The three windows of G12.
#[cfg(target_os = "linux")]
const REQUEST_SIZES: [(u16, u16); 3] = [(1000, 680), (760, 560), (2560, 1440)];

/// The Builds page with the request row asking GitHub, or naming why no browser opened.
#[cfg(target_os = "linux")]
fn requesting(asking: bool, failed: Option<Site>) -> Screen {
    let mut screen = page();
    screen.request.asking = asking;
    screen.request.failed = failed;
    screen
}

/// No text cut or overlapping, and every text at a contrast of 4.5 or more.
#[cfg(target_os = "linux")]
fn assert_readable(opened: &Opened, picture: &Picture, what: &str) {
    opened.assert_tidy_in_view(what);
    let texts = opened.texts();
    for (index, text) in texts.iter().enumerate() {
        let contrast = lowest_contrast(opened, picture, &texts, index);
        assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
    }
}

/// G12: the request row at rest, under the pointer, with the keyboard, asking and failed, at the
/// three sizes: its picture, no text cut or overlapping, every text readable, and its own mark
/// under the pointer and while asking.
#[cfg(target_os = "linux")]
#[test]
fn pictures_of_the_request_row_in_each_state_keep_it_readable() {
    let row = "Request a build";
    let opened = Opened::new(&requesting(false, None), REQUEST_SIZES[0]);
    for (width, height) in REQUEST_SIZES {
        let at = format!("{width}x{height}");
        opened.display(&requesting(false, None));
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();

        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("request-rest-{at}.ppm")));
        assert_readable(&opened, &picture, &format!("at rest at {at}"));
        assert_eq!(opened.text(row).color, QUIET, "at rest at {at}");

        opened.headless.point_at(opened.control(row).edges.centre());
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("request-hover-{at}.ppm")));
        assert_readable(&opened, &picture, &format!("under the pointer at {at}"));
        assert_eq!(opened.text(row).color, ERROR, "hover at {at}");

        opened.display(&requesting(false, None));
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.tab_to(row);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some(row), "focus at {at}");
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures("builds").join(format!("request-focus-{at}.ppm")));
        assert_readable(&opened, &picture, &format!("with the keyboard at {at}"));

        for (state, screen) in [
            ("asking", requesting(true, None)),
            ("failed", requesting(false, Some(Site::GitHub))),
        ] {
            opened.display(&screen);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures("builds").join(format!("request-{state}-{at}.ppm")));
            assert_readable(&opened, &picture, &format!("{state} at {at}"));
        }

        opened.display(&requesting(true, None));
        assert!(opened.has_glyph("Requesting a build"), "asking at {at}");
        let github = "Couldn't open the browser. Go to github.com/cld0x67/sixstar/issues.";
        opened.display(&requesting(false, Some(Site::GitHub)));
        assert_eq!(opened.text(github).color, ERROR, "GitHub at {at}");
        let gtahub = "Couldn't open the browser. Go to git.gtahub.st/cloudy/sixstar/issues.";
        opened.display(&requesting(false, Some(Site::Gtahub)));
        assert_eq!(opened.text(gtahub).color, ERROR, "gtahub at {at}");
    }
}

/// G10, G11, G13: the keyboard reaches the request row last of the page's controls, a click or
/// key asks once, asking takes no second press, a failed line goes at the next press, and a game
/// running does not stop the row.
#[cfg(target_os = "linux")]
#[test]
fn the_request_row_asks_once_from_the_pointer_and_the_keyboard() {
    let opened = Opened::new(&page(), SIZES[0]);
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(
        names.last().map(String::as_str),
        Some("Request a build"),
        "{names:?}"
    );
    let row = opened.control("Request a build");
    assert_eq!(row.role, AccessibleRole::Button);
    assert!(row.enabled);
    opened.headless.click(row.edges.centre());
    assert_eq!(opened.events(), [Event::RequestBuild]);

    opened.clear_focus();
    opened.tab_to("Request a build");
    assert_eq!(opened.focused().as_deref(), Some("Request a build"));
    for key in [Key::Return, Key::Space] {
        opened.headless.press(key);
        assert_eq!(opened.events(), [Event::RequestBuild], "{key:?}");
    }
    opened.invoke("Request a build");
    assert_eq!(opened.events(), [Event::RequestBuild]);

    // While it asks, a press by pointer, key or screen reader does nothing.
    opened.display(&requesting(true, None));
    opened
        .headless
        .click(opened.control("Request a build").edges.centre());
    opened.invoke("Request a build");
    assert_eq!(opened.events(), []);

    // A failed line stands until the next press.
    opened.display(&requesting(false, Some(Site::GitHub)));
    opened.text("Couldn't open the browser. Go to github.com/cld0x67/sixstar/issues.");
    opened.display(&requesting(true, None));
    assert!(
        !opened
            .words()
            .iter()
            .any(|word| word.starts_with("Couldn't open"))
    );

    // With a game running the row still works.
    let mut playing = page();
    playing.builds.unavailable = Some(WHILE_PLAYING.to_owned());
    opened.display(&playing);
    assert!(opened.control("Request a build").enabled);
    opened
        .headless
        .click(opened.control("Request a build").edges.centre());
    assert_eq!(opened.events(), [Event::RequestBuild]);
}

/// D5: the played build's mark tile is lit like the chosen save set's row, and another card's
/// tile keeps the card's ground.
#[cfg(target_os = "linux")]
#[test]
fn the_played_builds_mark_tile_is_lit_like_the_chosen_saves_row() {
    let opened = Opened::new(&page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let picture = opened.headless.picture(width, height);
        let tile = |name: &str| {
            let card = opened.control(name).edges;
            picture.pixel(card.left as usize + 16, card.top as usize + 16)
        };
        assert_eq!(tile("larp (official)"), WHITE, "{what}: the played card");
        assert_ne!(tile("Wide"), WHITE, "{what}: another card");
    }
}

/// The request row's tip, while it asks, stands beside its name in the free ground of the row,
/// and a press while asking is off.
#[cfg(target_os = "linux")]
#[test]
fn the_request_rows_tip_stands_beside_its_name_while_it_asks() {
    let opened = Opened::new(&requesting(true, None), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&requesting(true, None));
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let row = opened.control("Request a build");
        assert!(!row.enabled, "{what}: asking takes no second press");
        let name = opened.text("Request a build");
        opened.headless.point_at(row.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip while asking"));
        assert!(
            tip.left >= name.edges.right,
            "{what}: the tip covers the name: {tip:?} beside {name:?}"
        );
        assert!(
            tip.top < row.edges.bottom && tip.bottom > row.edges.top,
            "{what}: the tip is not beside the row: {tip:?} beside {row:?}"
        );
    }
}

/// L1: the shield of a checked build speaks with its own words, never with those of the hidden
/// Unchecked badge that lies over it.
#[cfg(target_os = "linux")]
#[test]
fn a_checked_shields_tip_is_its_own_and_the_hidden_badge_says_nothing() {
    let opened = Opened::new(&page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&page());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let shield = opened
            .nodes()
            .into_iter()
            .find(|node| node.role == AccessibleRole::Image && node.name == "Checked")
            .unwrap_or_else(|| panic!("{what}: no checked shield"));
        opened.headless.point_at(shield.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened
                .words()
                .iter()
                .any(|word| word == "Checked by SixStar."),
            "{what}: the checked shield's own tip is not shown: {:?}",
            opened.words()
        );
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word == "From its maker, unchecked."),
            "{what}: the hidden Unchecked badge spoke"
        );
    }
}

/// L2: a build's Remove tips under its own glyph, centred, and never over USE.
#[cfg(target_os = "linux")]
#[test]
fn a_builds_remove_tips_under_its_own_glyph_and_never_over_use() {
    let mut screen = with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".to_owned()), true),
            card("Fast", Some("v1"), true),
        ],
        0,
    );
    screen.page = Page::Builds;
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let remove = opened.control("Remove Fast");
        let use_word = opened.text("USE");
        opened.headless.point_at(remove.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        opened.text("Remove");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on Remove"));
        assert!(
            tip.top >= remove.edges.bottom - 0.5,
            "{what}: the tip is not under the glyph: {tip:?} beside {remove:?}"
        );
        assert!(
            (tip.centre().0 - remove.edges.centre().0).abs() <= 1.5,
            "{what}: the tip is not centred on the glyph: {tip:?} on {remove:?}"
        );
        assert!(
            !tip.overlaps(use_word.edges),
            "{what}: the tip covers USE: {tip:?} over {use_word:?}"
        );
    }
}

/// T15: with the update line at 760x560 the Builds list fits, shows no bar and does not scroll.
#[test]
fn the_builds_list_at_760_shows_the_update_line_without_a_scrollbar() {
    let opened = Opened::new(&page(), SIZES[0]);
    opened.headless.resize(760, 560);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let before = opened.text("Wide").edges.top;
    opened
        .headless
        .scroll(opened.control("Update Wide").edges.centre(), -40.0);
    opened.settle();
    assert_eq!(opened.text("Wide").edges.top, before, "the list scrolled");
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word == "Shaders compile again (10-30 min)."),
        "the update line is missing"
    );
}

#[cfg(target_os = "linux")]
const OWN_ID: &str = "larp-0123456789abcdef0123456789abcdef";
#[cfg(target_os = "linux")]
const OWN_CONSENT: &str = "own-consent";
#[cfg(target_os = "linux")]
const OWN_NAME_60: &str = "A build of the person's own with a name of sixty letters now";
#[cfg(target_os = "linux")]
const LONG_FILE_ROW: &str = "larp-fork-of-the-persons-own-with-a-file-name-that-is-far-too-long-for-its-row-and-so-loses-its-middle-somewhere-here-v2.zip";
#[cfg(target_os = "linux")]
const REFUSED_LINK: &str = "That isn't a repository link. Use one like https://host/owner/name.";

#[cfg(target_os = "linux")]
fn own_entry(confirmed: bool) -> OwnCard {
    OwnCard {
        confirmed,
        remove_title: "Remove larp (forge.example/maker)?".into(),
        remove_text: "Its files and its card go. Your saves stay.".into(),
        ..OwnCard::default()
    }
}

#[cfg(target_os = "linux")]
fn own_card(id: &str, name: &str, line: &str, version: Option<&str>, installed: bool) -> BuildCard {
    BuildCard {
        id: BuildRef::Id(id.into()),
        name: name.into(),
        line: line.into(),
        source: BuildSource::Own,
        version: version.map(str::to_owned),
        installed,
        offer: None,
        ask_first: false,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }
}

#[cfg(target_os = "linux")]
fn larp_own(own: OwnCard) -> Screen {
    let mut screen = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".into()), true),
                own_card(OWN_ID, "larp", "forge.example/maker", None, false),
            ],
            0,
        )
    };
    screen.builds.consents[1] = OWN_CONSENT.into();
    screen.builds.own.insert(1, own);
    screen
}

#[cfg(target_os = "linux")]
fn add_box(link: &str, refused: &str) -> Screen {
    let mut screen = Screen {
        page: Page::Builds,
        ..with_builds(vec![BuildCard::official(Some("v1.3.1".into()), true)], 0)
    };
    screen.builds.add = AddBuild {
        open: true,
        link: link.into(),
        refused: refused.into(),
        question: None,
    };
    screen
}

#[cfg(target_os = "linux")]
fn add_question(inside_sandbox: bool) -> Screen {
    let warning = if inside_sandbox {
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. They run \
         inside the sandbox."
    } else {
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. No \
         sandbox holds it: it can read and change all your files."
    };
    let mut screen = add_box("https://forge.example/maker/larp", "");
    screen.builds.add.question = Some(BuildQuestion {
        repository: "https://forge.example/maker/larp".into(),
        title: "Add larp?".into(),
        text: warning.into(),
    });
    screen
}

#[cfg(target_os = "linux")]
fn offer_v1() -> BuildOffer {
    BuildOffer {
        version: "v1".into(),
        size: 96 << 20,
        repair: false,
        changed: false,
    }
}

#[cfg(target_os = "linux")]
fn two_file_rows() -> Screen {
    larp_own(OwnCard {
        file_choice: Some(FileChoice {
            title: "Which file?".into(),
            rows: vec![
                FileRow {
                    name: "larp-1.3.1-win64.zip".into(),
                    size: 96 << 20,
                },
                FileRow {
                    name: "larp-1.3.1-win64-full.zip".into(),
                    size: 150_000_000,
                },
            ],
        }),
        ..own_entry(true)
    })
}

#[cfg(target_os = "linux")]
fn thirty_file_rows() -> Screen {
    larp_own(OwnCard {
        file_choice: Some(FileChoice {
            title: "Which file?".into(),
            rows: (0..30)
                .map(|number| FileRow {
                    name: if number == 7 {
                        LONG_FILE_ROW.into()
                    } else {
                        format!("larp-1.3.1-part-{number:02}.zip")
                    },
                    size: (40 + number) << 20,
                })
                .collect(),
        }),
        ..own_entry(true)
    })
}

/// The box opens, refuses a bad link, closes its two ways and asks its question, with and without
/// a sandbox; the keyboard stands on the field, the question's CANCEL and the field again.
#[cfg(target_os = "linux")]
#[test]
fn the_add_build_box_takes_a_link_and_asks_before_any_host() {
    let base = Screen {
        page: Page::Builds,
        ..with_builds(vec![BuildCard::official(Some("v1.3.1".into()), true)], 0)
    };
    let opened = Opened::new(&base, SIZES[0]);
    let add = opened.control("Add build");
    assert!(add.enabled);
    opened.headless.click(add.edges.centre());
    assert_eq!(opened.events(), [Event::OpenAddBuild]);

    let empty = add_box("", "");
    opened.display(&empty);
    opened.text("https://host/owner/name");
    assert_eq!(opened.focused().as_deref(), Some("Repository link"));
    assert_eq!(opened.field("Repository link").value, "");
    assert!(!opened.control("Add").enabled, "ADD stands off while empty");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [], "Enter on an empty field asked nothing");

    let link = "https://forge.example/maker/larp";
    let typed = add_box(link, "");
    opened.display(&typed);
    assert_eq!(opened.field("Repository link").value, link);
    assert!(opened.control("Add").enabled);
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::AddOwnBuild(link.to_owned())]);
    opened.display(&typed);
    opened.invoke("Add");
    assert_eq!(opened.events(), [Event::AddOwnBuild(link.to_owned())]);

    opened.display(&empty);
    opened
        .headless
        .click(opened.field("Repository link").edges.centre());
    opened.headless.type_text(link);
    opened.settle();
    assert_eq!(opened.field("Repository link").value, link);
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::AddOwnBuild(link.to_owned())]);

    let refused = add_box("https://localhost/a/b", REFUSED_LINK);
    opened.display(&refused);
    opened.text(REFUSED_LINK);
    assert_eq!(
        opened.field("Repository link").value,
        "https://localhost/a/b"
    );
    assert_eq!(opened.focused().as_deref(), Some("Repository link"));
    assert!(opened.control("Add").enabled);
    // Editing takes the refusal away, and a screen that still carries it leaves it gone.
    opened
        .headless
        .click(opened.field("Repository link").edges.centre());
    opened.headless.type_text("x");
    opened.settle();
    assert!(!opened.words().iter().any(|word| word == REFUSED_LINK));
    opened.display(&refused);
    assert!(!opened.words().iter().any(|word| word == REFUSED_LINK));
    // A new ADD of the same bad link shows the refusal again.
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::AddOwnBuild("https://localhost/a/bx".to_owned())]
    );
    opened.display(&refused);
    opened.text(REFUSED_LINK);
    opened.display(&add_box("https://localhost/a/b", ""));
    assert!(!opened.words().iter().any(|word| word == REFUSED_LINK));
    // Spaces alone are no link either: ADD stays off.
    opened.display(&add_box("   ", ""));
    assert!(!opened.control("Add").enabled);
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [], "Enter on spaces alone asked nothing");
    opened.display(&refused);

    opened.invoke("Close");
    assert_eq!(opened.events(), [Event::CloseAddBuild]);
    assert_eq!(opened.focused().as_deref(), Some("Add build"));
    opened.display(&typed);
    opened
        .headless
        .click(opened.field("Repository link").edges.centre());
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::CloseAddBuild]);
    assert_eq!(opened.focused().as_deref(), Some("Add build"));
    opened.display(&empty);
    opened.clear_focus();
    opened.tab_to("Add build");
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::CloseAddBuild]);
    assert_eq!(opened.focused().as_deref(), Some("Add build"));

    let question = add_question(true);
    opened.display(&question);
    opened.text("Add larp?");
    opened.text(
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. They run \
         inside the sandbox.",
    );
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Cancel");
    assert_eq!(opened.events(), [Event::AnswerAddBuild(false)]);
    opened.display(&add_box(link, ""));
    assert_eq!(opened.focused().as_deref(), Some("Repository link"));
    assert_eq!(opened.field("Repository link").value, link);
    opened.display(&question);
    opened.invoke("Add");
    assert_eq!(opened.events(), [Event::AnswerAddBuild(true)]);

    opened.display(&add_question(false));
    opened.text(
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. No sandbox \
         holds it: it can read and change all your files.",
    );
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::AnswerAddBuild(false)]);
}

/// An own card's file rows, picked file, OTHER FILE, thirty rows that scroll, two programs, and
/// the keyboard standing on the next step after each.
#[cfg(target_os = "linux")]
#[test]
fn an_own_card_offers_its_file_rows_program_rows_its_acts_and_other_file() {
    let opened = Opened::new(&two_file_rows(), SIZES[0]);
    let shields: Vec<String> = opened
        .nodes()
        .into_iter()
        .map(|node| node.name)
        .filter(|name| name == "Checked" || name == "Unchecked")
        .collect();
    assert_eq!(shields, ["Checked", "Unchecked"]);
    for word in [
        "larp",
        "forge.example/maker",
        "Which file?",
        "96\u{a0}MB",
        "144\u{a0}MB",
    ] {
        opened.text(word);
    }
    assert!(opened.control("Remove larp").enabled);
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Install larp")
    );
    let first = opened.control("larp-1.3.1-win64.zip");
    let second = opened.control("larp-1.3.1-win64-full.zip");
    assert_eq!(first.description, "96\u{a0}MB");
    assert_eq!(second.description, "144\u{a0}MB");
    assert!(
        first.edges.bottom <= second.edges.top + 0.5,
        "{first:?} {second:?}"
    );
    opened.headless.click(first.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::PickOwnFile(
            BuildRef::Id(OWN_ID.into()),
            "larp-1.3.1-win64.zip".into()
        )]
    );

    // Picked: the card offers its main act with OTHER FILE left of it, which takes the keyboard.
    let mut picked = larp_own(OwnCard {
        other_file: true,
        ..own_entry(true)
    });
    picked.builds.cards[1].offer = Some(offer_v1());
    opened.display(&picked);
    assert_eq!(opened.focused().as_deref(), Some("Install larp"));
    let other = opened.control("Other file");
    let install = opened.control("Install larp");
    assert!(
        other.edges.right <= install.edges.left + 0.5,
        "OTHER FILE at {:?} is not left of {:?}",
        other.edges,
        install.edges
    );
    opened.headless.click(other.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::OtherOwnFile(BuildRef::Id(OWN_ID.into()))]
    );
    opened.display(&two_file_rows());
    assert_eq!(opened.focused().as_deref(), Some("larp-1.3.1-win64.zip"));
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::PickOwnFile(
            BuildRef::Id(OWN_ID.into()),
            "larp-1.3.1-win64.zip".into()
        )]
    );
    opened.invoke("larp-1.3.1-win64-full.zip");
    assert_eq!(
        opened.events(),
        [Event::PickOwnFile(
            BuildRef::Id(OWN_ID.into()),
            "larp-1.3.1-win64-full.zip".into()
        )]
    );

    // Thirty rows: six stand in view, the rest scroll inside the card, and a 60-letter name
    // gives way in its middle and shows whole in the tip.
    let thirty = thirty_file_rows();
    opened.display(&thirty);
    let boxes: Vec<_> = scroll_boxes(&opened.window)
        .into_iter()
        .filter(|list| list.bottom > list.top)
        .collect();
    let six: Vec<_> = (0..6)
        .map(|number| format!("larp-1.3.1-part-{number:02}.zip"))
        .collect();
    for name in &six {
        let row = opened.control(name);
        assert!(
            boxes.iter().any(|list| list.contains(row.edges)),
            "{name} at {:?} stands outside every scrolling box: {boxes:?}",
            row.edges
        );
    }
    opened.clear_focus();
    opened.tab_to("larp-1.3.1-part-00.zip");
    for _ in 0..7 {
        opened.headless.press(Key::Tab);
        opened.settle();
    }
    assert_eq!(opened.focused().as_deref(), Some(LONG_FILE_ROW));
    let focused = opened.focused_node().expect("the keyboard on a row");
    assert!(
        boxes.iter().any(|list| list.contains(focused.edges)),
        "{focused:?} stands outside every scrolling box: {boxes:?}"
    );
    assert!(
        opened
            .texts()
            .iter()
            .any(|text| text.text.contains('\u{2026}')
                && text.text.contains("larp-fork")
                && text.text.contains("v2.zip")),
        "the long file name is not shortened in its middle"
    );
    opened.clear_focus();
    opened.headless.point_at(focused.edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    opened.settle();
    assert!(opened.tip().is_some(), "the cut file name shows no tip");
    opened.text(LONG_FILE_ROW);

    // Two programs: both paths below the release root, no INSTALL yet, a press sends the path.
    let programs = larp_own(OwnCard {
        program_choice: Some(vec!["bin/larp.exe".into(), "tools/larp-helper.exe".into()]),
        ..own_entry(true)
    });
    opened.display(&programs);
    opened.text("Which program?");
    let installs = opened
        .controls()
        .into_iter()
        .filter(|node| node.name.starts_with("Install"))
        .count();
    assert_eq!(installs, 0);
    let second = opened.control("tools/larp-helper.exe");
    opened.headless.click(second.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::PickOwnProgram(
            BuildRef::Id(OWN_ID.into()),
            "tools/larp-helper.exe".into()
        )]
    );

    // A later release whose rule fits none asks under its own title, the installed one stays
    // the one Play can use.
    let mut ambiguous = larp_own(OwnCard {
        file_choice: Some(FileChoice {
            title: "Which file of v2?".into(),
            rows: vec![
                FileRow {
                    name: "larp-v2.zip".into(),
                    size: 96 << 20,
                },
                FileRow {
                    name: "larp-v2-full.zip".into(),
                    size: 100 << 20,
                },
            ],
        }),
        ..own_entry(true)
    });
    ambiguous.builds.cards[1] = own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true);
    opened.display(&ambiguous);
    opened.text("Which file of v2?");
    opened.text("v1");
    assert!(opened.words().iter().any(|word| word == "USE"));
}

/// At both sizes each file or program row stands as a grounded, outlined box with a chevron after
/// its size, 4 px apart, ending at the card's inner edge under the remove glyph; the question is
/// white at the card's line size, 8 px under its line and 6 px above the rows.
#[cfg(target_os = "linux")]
#[test]
fn own_pick_rows_stand_out_and_end_under_the_bin_at_both_sizes() {
    let opened = Opened::new(&two_file_rows(), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        let thirty: Vec<String> = (0..30)
            .map(|i| {
                if i == 7 {
                    LONG_FILE_ROW.to_owned()
                } else {
                    format!("larp-1.3.1-part-{i:02}.zip")
                }
            })
            .collect();
        let programs = larp_own(OwnCard {
            program_choice: Some(vec!["bin/larp.exe".into(), "tools/larp-helper.exe".into()]),
            ..own_entry(true)
        });
        let cases: Vec<(&str, Screen, Vec<String>)> = vec![
            (
                "Which file?",
                two_file_rows(),
                vec![
                    "larp-1.3.1-win64.zip".to_owned(),
                    "larp-1.3.1-win64-full.zip".to_owned(),
                ],
            ),
            ("Which file?", thirty_file_rows(), thirty),
            (
                "Which program?",
                programs,
                vec![
                    "bin/larp.exe".to_owned(),
                    "tools/larp-helper.exe".to_owned(),
                ],
            ),
        ];
        for (title, screen, names) in cases {
            opened.display(&screen);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let remove = opened.control("Remove larp");
            let heading = opened.text(title);
            let line = opened.text("forge.example/maker");
            assert_eq!(heading.color, [0xF9, 0xF9, 0xF9], "{what}: {title}");
            assert!(
                (heading.size - line.size).abs() < 0.1,
                "{what}: {title} at {} and the line at {}",
                heading.size,
                line.size
            );
            assert!(
                (heading.edges.top - line.edges.bottom - 8.0).abs() <= 0.5,
                "{what}: {title} at {:?} under the line {:?}",
                heading.edges,
                line.edges
            );
            let first = opened.control(&names[0]);
            assert!(
                (first.edges.top - heading.edges.bottom - 6.0).abs() <= 0.5,
                "{what}: {title} bottom {:?} first row {:?}",
                heading.edges,
                first.edges
            );
            assert!(
                (first.edges.right - remove.edges.right).abs() <= 0.5,
                "{what}: row right {:?} and remove right {:?}",
                first.edges,
                remove.edges
            );
            let borders = crate::common::tree::borders(&opened.window);
            assert!(
                borders.iter().any(|(edges, border)| {
                    (edges.left - first.edges.left).abs() <= 0.5
                        && (edges.top - first.edges.top).abs() <= 0.5
                        && (edges.right - first.edges.right).abs() <= 0.5
                        && (edges.bottom - first.edges.bottom).abs() <= 0.5
                        && (*border - 1.0).abs() <= 0.5
                }),
                "{what}: {title} row has no border: {:?}",
                first.edges
            );
            let paths = crate::common::tree::stroked_paths(&opened.window);
            assert!(
                paths.iter().any(|path| {
                    path.left >= first.edges.left
                        && path.right <= first.edges.right
                        && path.top >= first.edges.top
                        && path.bottom <= first.edges.bottom
                        && (path.right - path.left - 6.0).abs() <= 1.0
                        && (path.bottom - path.top - 11.0).abs() <= 1.0
                }),
                "{what}: {title} row has no chevron: {paths:?}"
            );
            if names.len() == 2 {
                let second = opened.control(&names[1]);
                assert!(
                    (second.edges.top - first.edges.bottom - 4.0).abs() <= 0.5,
                    "{what}: {title} rows {:?} and {:?}",
                    first.edges,
                    second.edges
                );
            } else {
                let boxes: Vec<_> = scroll_boxes(&opened.window);
                for name in &names[..6] {
                    let row = opened.control(name);
                    assert!(
                        boxes.iter().any(|list| list.contains(row.edges)),
                        "{what}: {name} at {:?} stands outside {boxes:?}",
                        row.edges
                    );
                }
                let thumb = crate::common::tree::painted(&opened.window)
                    .into_iter()
                    .find(|edges| {
                        edges.left >= first.edges.right - 0.5
                            && edges.right <= remove.edges.right + 12.5
                            && (edges.right - edges.left - 4.0).abs() <= 1.0
                    });
                assert!(
                    thumb.is_some(),
                    "{what}: no scrollbar thumb right of the rows inside the card"
                );
            }
        }
    }
}

/// A card added by the question's ADD takes the keyboard on its main act or its first row.
#[cfg(target_os = "linux")]
#[test]
fn the_add_question_hands_the_keyboard_to_the_new_card() {
    let opened = Opened::new(&add_question(true), SIZES[0]);
    opened.invoke("Add");
    assert_eq!(opened.events(), [Event::AnswerAddBuild(true)]);

    let mut offered = larp_own(OwnCard::default());
    offered.builds.own.insert(1, own_entry(true));
    offered.builds.cards[1].offer = Some(offer_v1());
    opened.display(&offered);
    assert_eq!(opened.focused().as_deref(), Some("Install larp"));

    opened.display(&add_question(true));
    opened.invoke("Add");
    assert_eq!(opened.events(), [Event::AnswerAddBuild(true)]);
    opened.display(&two_file_rows());
    assert_eq!(opened.focused().as_deref(), Some("larp-1.3.1-win64.zip"));

    // A new card whose look-up found nothing gives the keyboard to its remove glyph.
    opened.display(&add_question(true));
    opened.invoke("Add");
    assert_eq!(opened.events(), [Event::AnswerAddBuild(true)]);
    let mut failed = larp_own(own_entry(true));
    failed.builds.cards[1].problem = Some("No finished release yet.".into());
    opened.display(&failed);
    assert_eq!(opened.focused().as_deref(), Some("Remove larp"));
}

/// An own card without its yes asks the add question before INSTALL and before USE, with the
/// sandbox's sentence, and only ADD sends the act.
#[cfg(target_os = "linux")]
#[test]
fn an_unconfirmed_own_card_asks_before_install_and_before_use() {
    let mut installing = larp_own(own_entry(false));
    installing.builds.cards[1].offer = Some(offer_v1());
    installing.builds.cards[1].ask_first = true;
    let opened = Opened::new(&installing, SIZES[0]);
    let warning = "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. They run \
         inside the sandbox.";
    opened
        .headless
        .click(opened.control("Install larp").edges.centre());
    opened.text("Add larp?");
    opened.text(warning);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Cancel");
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Install larp"));
    opened
        .headless
        .click(opened.control("Install larp").edges.centre());
    opened.invoke("Add");
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into(),
            true
        )]
    );

    // Without the sandbox the question says the game can reach every file.
    let mut bare = installing;
    bare.more.advanced.sandbox_off = true;
    opened.display(&bare);
    opened.invoke("Install larp");
    opened.text(
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. No sandbox \
         holds it: it can read and change all your files.",
    );
    opened.invoke("Cancel");

    let mut using = larp_own(own_entry(false));
    using.builds.cards[1] = own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true);
    using.builds.cards[1].ask_first = true;
    opened.display(&using);
    assert!(opened.words().iter().any(|word| word == "USE"));
    opened.headless.click(opened.control("larp").edges.centre());
    opened.text("Add larp?");
    opened.invoke("Cancel");
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("larp"));
    opened.headless.click(opened.control("larp").edges.centre());
    opened.invoke("Add");
    assert_eq!(
        opened.events(),
        [Event::ConfirmOwnBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into()
        )]
    );
    assert_eq!(opened.focused().as_deref(), Some("larp"));
}

/// Removing an own card asks its own question, and the keyboard goes to the card after it, or to
/// ADD BUILD after the last one.
#[cfg(target_os = "linux")]
#[test]
fn removing_an_own_card_asks_its_question_and_hands_the_keyboard_on() {
    let mut screen = larp_own(OwnCard {
        remove_text:
            "Its files and its card go. Your saves stay. The official larp plays from then \
                      on."
            .into(),
        ..own_entry(true)
    });
    let fast_id = "larp-fedcba9876543210fedcba9876543210";
    let mut fast = own_card(fast_id, "Fast", "forge.example/other", Some("v1"), true);
    fast.installed = true;
    screen.builds.cards.push(fast);
    screen.builds.consents.push("fast-consent".into());
    screen.builds.own.insert(2, own_entry(true));
    let opened = Opened::new(&screen, SIZES[0]);
    opened
        .headless
        .click(opened.control("Remove larp").edges.centre());
    opened.text("Remove larp (forge.example/maker)?");
    opened
        .text("Its files and its card go. Your saves stay. The official larp plays from then on.");
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    opened.headless.click(opened.control("Keep").edges.centre());
    assert_eq!(opened.events(), []);
    assert_eq!(opened.focused().as_deref(), Some("Remove larp"));
    opened.settle();
    opened
        .headless
        .click(opened.control("Remove larp").edges.centre());
    opened.invoke("Remove");
    assert_eq!(
        opened.events(),
        [Event::RemoveBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into()
        )]
    );
    // The card after it takes its place and its keyboard.
    let mut after = screen;
    after.builds.cards.remove(1);
    after.builds.consents.remove(1);
    let mut own = BTreeMap::new();
    own.insert(1, own_entry(true));
    after.builds.own = own;
    opened.display(&after);
    assert_eq!(opened.focused().as_deref(), Some("Fast"));

    // The last card gone leaves ADD BUILD with the keyboard.
    let alone = larp_own(own_entry(true));
    opened.display(&alone);
    opened
        .headless
        .click(opened.control("Remove larp").edges.centre());
    opened.invoke("Remove");
    assert_eq!(
        opened.events(),
        [Event::RemoveBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into()
        )]
    );
    let mut gone = alone;
    gone.builds.cards.remove(1);
    gone.builds.consents.remove(1);
    gone.builds.own.clear();
    opened.display(&gone);
    assert_eq!(opened.focused().as_deref(), Some("Add build"));

    // A gray card after the removed one takes the keyboard on its own act.
    let mut with_gray = larp_own(own_entry(true));
    with_gray
        .builds
        .cards
        .push(gray("gimzzy", "Gimzzy Larp", "Made for Linux.", true));
    with_gray.builds.consents.push("gray-consent".into());
    opened.display(&with_gray);
    opened
        .headless
        .click(opened.control("Remove larp").edges.centre());
    opened.invoke("Remove");
    opened.events();
    let mut only_gray = with_gray;
    only_gray.builds.cards.remove(1);
    only_gray.builds.consents.remove(1);
    only_gray.builds.own.clear();
    opened.display(&only_gray);
    assert_eq!(opened.focused().as_deref(), Some("Try Gimzzy Larp anyway"));

    // A "Soon" card after it has no control: ADD BUILD takes the keyboard.
    let mut with_soon = larp_own(own_entry(true));
    with_soon.builds.cards.push(BuildCard {
        source: BuildSource::Soon,
        gray: true,
        line: String::new(),
        ..named("victory", "VIctory", None, false)
    });
    with_soon.builds.consents.push(String::new());
    opened.display(&with_soon);
    opened
        .headless
        .click(opened.control("Remove larp").edges.centre());
    opened.invoke("Remove");
    opened.events();
    let mut only_soon = with_soon;
    only_soon.builds.cards.remove(1);
    only_soon.builds.consents.remove(1);
    only_soon.builds.own.clear();
    opened.display(&only_soon);
    assert_eq!(opened.focused().as_deref(), Some("Add build"));
}

/// A link already on a card closes the box and brings that card into view with its first control
/// in the keyboard.
#[cfg(target_os = "linux")]
#[test]
fn a_link_already_on_a_card_reveals_it_and_its_first_control_takes_the_keyboard() {
    let screen = Screen {
        page: Page::Builds,
        ..many(0)
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        let mut revealed = screen.clone();
        revealed.builds.reveal += 1;
        revealed.builds.reveal_card = Some(11);
        opened.headless.resize(width, height);
        opened.display(&revealed);
        let focused = opened.focused_node().expect("the keyboard on a card");
        assert_eq!(focused.name, "Build 11", "{what}");
        let list = list(&opened);
        assert!(
            list.contains(focused.edges),
            "{what}: {focused:?} stands outside {list:?}"
        );
    }
    // A revealed own card that lists files takes the keyboard on its first row.
    let mut own = two_file_rows();
    own.builds.reveal = 3;
    own.builds.reveal_card = Some(1);
    opened.display(&own);
    assert_eq!(opened.focused().as_deref(), Some("larp-1.3.1-win64.zip"));
}

/// A card whose name is 60 letters has no room for it; its whole name stands in its tip.
#[cfg(target_os = "linux")]
#[test]
fn a_long_own_name_is_cut_and_shows_whole_in_its_tip() {
    let mut screen = larp_own(own_entry(true));
    screen.builds.cards[1].name = OWN_NAME_60.into();
    screen.builds.cards[1].offer = Some(offer_v1());
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let name = opened
            .texts()
            .into_iter()
            .find(|text| text.text == OWN_NAME_60)
            .unwrap_or_else(|| panic!("{what}: no name drawn"));
        assert!(name.is_cut, "{what}: the 60-letter name fits whole");
        opened.headless.point_at(name.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(opened.tip().is_some(), "{what}: the cut name shows no tip");
        assert_eq!(
            opened
                .words()
                .iter()
                .filter(|word| word.as_str() == OWN_NAME_60)
                .count(),
            2,
            "{what}: the tip does not hold the whole name"
        );
    }
}

/// Pictures of the new states at both sizes, each whole and readable.
#[cfg(target_os = "linux")]
#[test]
fn pictures_of_the_own_build_states_are_written() {
    let mut long = larp_own(own_entry(true));
    long.builds.cards[1].name = OWN_NAME_60.into();
    long.builds.cards[1].offer = Some(offer_v1());
    let mut update = larp_own(OwnCard {
        other_file: true,
        ..own_entry(true)
    });
    update.builds.cards[1] = own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true);
    update.builds.cards[1].offer = Some(BuildOffer {
        version: "v2".into(),
        size: 96 << 20,
        repair: false,
        changed: false,
    });
    let states = vec![
        ("own-long-name", long),
        ("own-file-2", two_file_rows()),
        ("own-file-30", thirty_file_rows()),
        (
            "own-program-2",
            larp_own(OwnCard {
                program_choice: Some(vec!["bin/larp.exe".into(), "tools/larp-helper.exe".into()]),
                ..own_entry(true)
            }),
        ),
        ("own-update", update),
        ("own-add-empty", add_box("", "")),
        (
            "own-add-typed",
            add_box("https://forge.example/maker/larp", ""),
        ),
        (
            "own-add-refused",
            add_box("https://localhost/a/b", REFUSED_LINK),
        ),
        ("own-question-sandbox", add_question(true)),
        ("own-question-no-sandbox", add_question(false)),
    ];
    let opened = Opened::new(&states[0].1, SIZES[0]);
    for (name, screen) in &states {
        opened.display(screen);
        for (width, height) in SIZES {
            let what = format!("{name} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures("own").join(format!("{name}-{width}x{height}.ppm")));
            let faults: Vec<String> = opened
                .untidy(&what)
                .into_iter()
                .filter(|fault| !(fault.contains(": cut: ") && fault.contains(OWN_NAME_60)))
                .collect();
            assert!(faults.is_empty(), "{}", faults.join("\n"));
        }
    }
}

/// On macOS none of an own build exists: no ADD BUILD and no box.
#[test]
fn no_own_build_exists_on_macos() {
    let mut screen = screens::found();
    screen.page = Page::Builds;
    screen.platform = Platform::MacOs;
    let opened = Opened::new(&screen, SIZES[0]);
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "Add build")
    );
    assert!(!opened.words().iter().any(|word| word == "ADD BUILD"));
}

/// W8: the add box's cross says "Close", and its tip covers neither ADD BUILD nor the refresh
/// glyph.
#[cfg(target_os = "linux")]
#[test]
fn the_add_boxes_cross_says_close_and_its_tip_covers_neither_title_button() {
    let mut screen = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".into()), true),
                card("Fast", Some("v1"), true),
            ],
            0,
        )
    };
    screen.builds.add = AddBuild {
        open: true,
        link: String::new(),
        refused: String::new(),
        question: None,
    };
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let cross = opened.control("Close");
        let add = opened.control("Add build");
        let check = opened.control(CHECK);
        opened.headless.point_at(cross.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        opened.text("Close");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on the add box's cross"));
        assert!(
            !tip.overlaps(add.edges),
            "{what}: the cross tip covers ADD BUILD: {tip:?} over {:?}",
            add.edges
        );
        assert!(
            !tip.overlaps(check.edges),
            "{what}: the cross tip covers the refresh glyph: {tip:?} over {:?}",
            check.edges
        );
    }
}

/// W9: every Unchecked badge explains itself, also on a card that cannot be picked: an own card
/// not installed yet and a gray card with its try alone.
#[cfg(target_os = "linux")]
#[test]
fn an_unchecked_badge_on_a_card_that_cannot_be_picked_shows_its_tip() {
    let mut uninstalled = larp_own(own_entry(true));
    uninstalled.builds.cards[1].offer = Some(offer_v1());
    let mut cut_uninstalled = larp_own(own_entry(true));
    cut_uninstalled.builds.cards[1].name = OWN_NAME_60.into();
    cut_uninstalled.builds.cards[1].offer = Some(offer_v1());
    let gray = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".into()), true),
                BuildCard {
                    gray: true,
                    reason: "Made for Linux.".into(),
                    ..card("Gimzzy", None, false)
                },
            ],
            0,
        )
    };
    let opened = Opened::new(&uninstalled, SIZES[0]);
    for (which, screen) in [
        ("uninstalled own", uninstalled),
        ("cut uninstalled own", cut_uninstalled),
        ("gray", gray),
    ] {
        for (width, height) in SIZES {
            let what = format!("{which} {width}x{height}");
            opened.display(&screen);
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let badge = opened
                .nodes()
                .into_iter()
                .find(|node| node.role == AccessibleRole::Image && node.name == "Unchecked")
                .unwrap_or_else(|| panic!("{what}: no Unchecked badge"));
            opened.headless.point_at(badge.edges.centre());
            opened.headless.advance(Duration::from_millis(450));
            assert!(
                opened
                    .words()
                    .iter()
                    .any(|word| word == "From its maker, unchecked."),
                "{what}: the Unchecked badge shows no tip: {:?}",
                opened.words()
            );
        }
    }
}

/// W10: on a card whose name is cut, the pointer on its Unchecked badge shows the badge's own
/// words, not the whole name.
#[cfg(target_os = "linux")]
#[test]
fn a_cut_names_unchecked_badge_shows_its_own_tip() {
    let mut screen = larp_own(own_entry(true));
    screen.builds.cards[1].name = OWN_NAME_60.into();
    screen.builds.cards[1].version = Some("v0.5.2".into());
    screen.builds.cards[1].installed = true;
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.display(&screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let badge = opened
            .nodes()
            .into_iter()
            .find(|node| node.role == AccessibleRole::Image && node.name == "Unchecked")
            .unwrap_or_else(|| panic!("{what}: no Unchecked badge"));
        opened.headless.point_at(badge.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened
                .words()
                .iter()
                .any(|word| word == "From its maker, unchecked."),
            "{what}: the badge's own tip is not shown: {:?}",
            opened.words()
        );
        assert_eq!(
            opened
                .words()
                .iter()
                .filter(|word| *word == OWN_NAME_60)
                .count(),
            1,
            "{what}: the badge shows the whole name: {:?}",
            opened.words()
        );
    }
}

/// W1: an own build shows `<host>/<owner>` under its name on Play's card and as a second line
/// of its row in the list; the tip and the accessible name say `<name> (<host>/<owner>)` whole,
/// and a list that mixes kinds has rows of one height.
#[cfg(target_os = "linux")]
#[test]
fn own_builds_show_their_owner_under_the_name_on_plays_card_and_in_its_list() {
    let second = "larp-0123456789abcdef0123456789abcdea";
    let mut screen = with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".into()), true),
            own_card(
                OWN_ID,
                "vodka-rdna",
                "git.example/one",
                Some("v1.4.2"),
                true,
            ),
            own_card(
                second,
                "vodka-rdna",
                "git.example/two",
                Some("v1.4.2"),
                true,
            ),
        ],
        1,
    );
    screen.page = Page::Main;
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let version = opened.text("v1.4.2 · ");
        let line = opened.text("git.example/one");
        assert!(
            (version.edges.top - line.edges.top).abs() <= 1.0,
            "{what}: the owner is not on the version's line: {version:?} {line:?}"
        );
        let played = opened.control("Build: vodka-rdna (git.example/one)");
        assert!(played.enabled, "{what}: Play's card is not openable");
        assert_eq!(
            played.description, "vodka-rdna (git.example/one)",
            "{what}: the card's screen reader words"
        );

        // The sheet: both forks carry their own owner line; a listed row beside them is as high.
        let mut sheet = screen.clone();
        sheet.builds.sheet = true;
        sheet.builds.cards.push(card("Alpine", Some("v5"), true));
        sheet.builds.consents.push(consent_of("alpine"));
        opened.display(&sheet);
        opened.text("git.example/one");
        opened.text("git.example/two");
        let one = opened.control("vodka-rdna (git.example/one)");
        let two = opened.control("vodka-rdna (git.example/two)");
        let listed = opened.control("Alpine");
        assert_eq!(
            opened.control("larp (official)").description,
            "v1.3.1",
            "{what}: the official row's version changed"
        );
        let official = opened.control("larp (official)");
        let official_height = official.edges.bottom - official.edges.top;
        let own_height = one.edges.bottom - one.edges.top;
        assert!(
            (official_height - own_height).abs() <= 1.0,
            "{what}: the official row is not as high as an own row in a mixed list"
        );
        assert_eq!(
            one.edges.bottom - one.edges.top,
            listed.edges.bottom - listed.edges.top,
            "{what}: a mixed list's rows differ in height"
        );
        assert_eq!(
            two.edges.bottom - two.edges.top,
            one.edges.bottom - one.edges.top,
            "{what}: two own rows differ in height"
        );
    }

    // A very long name and owner end in dots, with the whole one-line form in their tip.
    let long = "git.example/an-owner-name-that-is-far-too-long-for-the-second-line-of-the-card";
    let label = format!("{OWN_NAME_60} ({long})");
    let mut long_screen = with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".into()), true),
            own_card(OWN_ID, OWN_NAME_60, long, Some("v0.5.2"), true),
        ],
        1,
    );
    long_screen.page = Page::Main;
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&long_screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let played = opened.control(&format!("Build: {label}"));
        assert!(played.enabled, "{what}: the long own card is not openable");
        assert_eq!(played.description, label, "{what}");
        let name = opened
            .texts()
            .into_iter()
            .find(|text| text.text == OWN_NAME_60 && text.is_cut)
            .unwrap_or_else(|| panic!("{what}: the name is not cut"));
        opened.headless.point_at(name.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened.words().iter().any(|word| word == &label),
            "{what}: the cut name's tip lacks the whole one-line form: {:?}",
            opened.words()
        );
        let owner = opened
            .texts()
            .into_iter()
            .find(|text| text.text == long && text.is_cut)
            .unwrap_or_else(|| panic!("{what}: the owner line is not cut"));
        opened.headless.point_at(owner.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened.words().iter().any(|word| word == &label),
            "{what}: the cut owner line's tip lacks the whole one-line form: {:?}",
            opened.words()
        );

        // In the sheet its row is cut too, and its whole tip carries the one-line form.
        let mut long_sheet = long_screen.clone();
        long_sheet.builds.sheet = true;
        opened.display(&long_sheet);
        let row = opened.control(&label);
        opened.headless.point_at(row.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened.words().iter().any(|word| word.contains(&label)),
            "{what}: the sheet row's tip lacks the whole one-line form: {:?}",
            opened.words()
        );
    }
}

/// W2: Updates names an own build by `<name> (<host>/<owner>)` in its row and its button, and a
/// long name is cut with the whole one-line form in its tip.
#[cfg(target_os = "linux")]
#[test]
fn updates_name_an_own_build_in_full_and_cut_a_long_one_with_its_whole_tip() {
    let mut screen = screens::settings(Section::Updates);
    let mut own = own_card(
        OWN_ID,
        "larp-rtx",
        "github.com/cixxwastaken",
        Some("v0.5.2"),
        true,
    );
    own.offer = Some(BuildOffer {
        version: "v0.5.3".into(),
        size: 96 << 20,
        repair: false,
        changed: false,
    });
    let long_line = "git.example/owner";
    let mut long = own_card(
        "larp-fedcba9876543210fedcba9876543210",
        OWN_NAME_60,
        long_line,
        Some("v1"),
        true,
    );
    long.offer = Some(BuildOffer {
        version: "v2".into(),
        size: 90 << 20,
        repair: false,
        changed: false,
    });
    let long_label = format!("{OWN_NAME_60} ({long_line})");
    screen.builds.cards = vec![BuildCard::official(Some("v1.3.0".into()), true), own, long];
    screen.builds.consents = vec![String::new(); 3];
    screen.more.updates.current_builds = vec![];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.text("larp-rtx (github.com/cixxwastaken)");
        let button = opened.control("Update larp-rtx (github.com/cixxwastaken)");
        assert!(button.enabled, "{what}: the own row's button is off");
        let name = opened
            .nodes()
            .into_iter()
            .find(|node| node.name == long_label)
            .unwrap_or_else(|| panic!("{what}: no row named in full: {:?}", opened.nodes()));
        assert!(
            !opened
                .texts()
                .iter()
                .any(|text| text.text == long_label && !text.is_cut),
            "{what}: the whole long name stands outside a tip: {:?}",
            opened.words()
        );
        let button = opened.control(&format!("Update {long_label}"));
        assert!(button.enabled, "{what}: the long row's button is off");
        opened.headless.point_at(name.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        assert!(
            opened
                .texts()
                .iter()
                .any(|text| text.text == long_label && !text.is_cut),
            "{what}: the cut name's tip lacks the whole one-line form: {:?}",
            opened.words()
        );
    }
}

/// W4: the played own build without its yes shows USE in place of In use and asks the add
/// question when pressed; once the yes is kept it is In use.
#[cfg(target_os = "linux")]
#[test]
fn a_played_unconfirmed_own_card_shows_use_and_asks_the_add_question() {
    let mut screen = larp_own(own_entry(false));
    screen.builds.cards[1] = own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true);
    screen.builds.cards[1].ask_first = true;
    screen.builds.chosen = 1;
    let opened = Opened::new(&screen, SIZES[0]);
    let warning = "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. They run inside the sandbox.";
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let played = opened.control("larp");
        assert!(
            opened
                .texts()
                .into_iter()
                .any(|text| text.text == "USE" && played.edges.contains(text.edges)),
            "{what}: the played card without its yes shows no USE"
        );
        assert!(
            !opened.words().iter().any(|word| word == "In use"),
            "{what}: the played card without its yes says In use"
        );
        opened.headless.click(opened.control("larp").edges.centre());
        opened.text("Add larp?");
        opened.text(warning);
        assert_eq!(opened.focused().as_deref(), Some("Cancel"));
        opened.invoke("Cancel");
        assert_eq!(opened.events(), []);
        assert_eq!(opened.focused().as_deref(), Some("larp"));
        opened.headless.click(opened.control("larp").edges.centre());
        opened.invoke("Add");
        assert_eq!(
            opened.events(),
            [Event::ConfirmOwnBuild(
                BuildRef::Id(OWN_ID.into()),
                OWN_CONSENT.into()
            )]
        );
    }
    let mut confirmed = screen;
    confirmed.builds.cards[1].ask_first = false;
    confirmed.builds.own.insert(1, own_entry(true));
    opened.display(&confirmed);
    assert!(opened.words().iter().any(|word| word == "In use"));
    let played = opened.control("larp");
    assert!(
        !opened
            .texts()
            .into_iter()
            .any(|text| text.text == "USE" && played.edges.contains(text.edges)),
        "the played card says USE once the yes is kept"
    );
}

/// W5: UPDATE on an unconfirmed own build on Updates asks the add question, as the card's
/// INSTALL does, and ADD sends the install with its warned yes.
#[cfg(target_os = "linux")]
#[test]
fn an_unconfirmed_own_update_asks_the_add_question() {
    let mut screen = screens::settings(Section::Updates);
    let mut own = own_card(
        OWN_ID,
        "larp-rtx",
        "github.com/cixxwastaken",
        Some("v0.5.2"),
        true,
    );
    own.offer = Some(BuildOffer {
        version: "v0.5.3".into(),
        size: 96 << 20,
        repair: false,
        changed: false,
    });
    own.ask_first = true;
    screen.builds.cards = vec![BuildCard::official(Some("v1.3.0".into()), true), own];
    screen.builds.consents = vec![String::new(), OWN_CONSENT.into()];
    screen.more.updates.current_builds = vec![];
    let opened = Opened::new(&screen, SIZES[0]);
    let warning = "github.com/cixxwastaken/larp-rtx isn't on SixStar's list, and nobody checked its files. They run inside the sandbox.";
    let button = opened.control("Update larp-rtx (github.com/cixxwastaken)");
    opened.headless.click(button.edges.centre());
    opened.text("Add larp-rtx?");
    opened.text(warning);
    assert!(
        !opened.words().iter().any(|word| word.contains("unchecked")),
        "the row asks the old install question: {:?}",
        opened.words()
    );
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Cancel");
    assert_eq!(opened.events(), []);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Update larp-rtx (github.com/cixxwastaken)")
    );
    opened.headless.click(
        opened
            .control("Update larp-rtx (github.com/cixxwastaken)")
            .edges
            .centre(),
    );
    opened.invoke("Add");
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into(),
            true
        )]
    );
}

/// W6: a press on an unconfirmed own build in Play's build list asks the add question, and ADD
/// sends its confirmation.
#[cfg(target_os = "linux")]
#[test]
fn an_unconfirmed_own_build_in_plays_list_asks_the_add_question() {
    let mut screen = larp_own(own_entry(false));
    screen.builds.cards[1] = own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true);
    screen.builds.cards[1].ask_first = true;
    screen.builds.sheet = true;
    screen.page = Page::Main;
    let opened = Opened::new(&screen, SIZES[0]);
    let warning = "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. They run inside the sandbox.";
    let row = opened.control("larp (forge.example/maker)");
    assert!(row.enabled, "the unconfirmed installed own row is off");
    opened.headless.click(row.edges.centre());
    opened.text("Add larp?");
    opened.text(warning);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Add");
    assert_eq!(
        opened.events(),
        [Event::ConfirmOwnBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into()
        )]
    );
}

/// W7: ADD BUILD is off while the Builds page says why builds cannot change, as the refresh
/// glyph beside it is, and the reason stands under the title.
#[cfg(target_os = "linux")]
#[test]
fn add_build_is_off_while_the_builds_page_cannot_change() {
    let mut screen = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".into()), true),
                card("Fast", Some("v1"), true),
            ],
            0,
        )
    };
    screen.builds.unavailable = Some("Another SixStar window is already open.".into());
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.text("Another SixStar window is already open.");
        assert!(
            !opened.control("Add build").enabled,
            "{what}: ADD BUILD is on while builds cannot change"
        );
        assert!(
            !opened.control(CHECK).enabled,
            "{what}: the refresh glyph is on while builds cannot change"
        );
    }
    let mut open = screen;
    open.builds.unavailable = None;
    opened.display(&open);
    assert!(opened.control("Add build").enabled);
}

/// W12: a chosen own build whose entry cannot be read stands on Play's card by its one-line name,
/// without a version, and the card still opens the list.
#[cfg(target_os = "linux")]
#[test]
fn a_chosen_own_build_with_an_unreadable_entry_stands_named_on_play_and_opens_the_list() {
    let mut screen = Screen {
        page: Page::Main,
        ..with_builds(vec![BuildCard::official(Some("v1.3.1".into()), true)], 0)
    };
    screen.builds.cards = vec![BuildCard::official(Some("v1.3.1".into()), true)];
    screen.builds.consents = vec![String::new()];
    screen.builds.chosen = 1;
    screen.builds.chosen_missing = Some("larp (forge.invalid/maker)".into());
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.display(&screen);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.text("larp (forge.invalid/maker)");
        let card = opened.control("Build: larp (forge.invalid/maker)");
        assert!(
            card.enabled,
            "{what}: the card with no entry cannot open the list"
        );
        assert_eq!(card.description, "", "{what}: the card shows a version");
        assert!(
            !opened.words().iter().any(|word| word == "v1.3.1"),
            "{what}: a version stands on the card: {:?}",
            opened.words()
        );
        opened.headless.click(card.edges.centre());
        assert_eq!(opened.events(), [Event::OpenBuildSheet]);
    }
}

/// W11: Enter on a link already on a card, after the pointer opened the add box, brings the
/// keyboard to that card with its ring.
#[cfg(target_os = "linux")]
#[test]
fn enter_on_an_added_link_after_a_mouse_press_focuses_its_card_with_a_ring() {
    const WHITE: [u8; 3] = [0xF9; 3];
    let mut screen = with_builds(
        vec![
            BuildCard::official(Some("v1.3.1".into()), true),
            own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true),
        ],
        0,
    );
    screen.page = Page::Builds;
    let opened = Opened::new(&screen, SIZES[0]);
    // The pointer opens the box.
    opened
        .headless
        .click(opened.control("Add build").edges.centre());
    assert_eq!(opened.events(), [Event::OpenAddBuild]);
    let mut typing = screen.clone();
    typing.builds.add.open = true;
    opened.display(&typing);
    opened
        .headless
        .click(opened.field("Repository link").edges.centre());
    opened
        .headless
        .type_text("https://forge.example/maker/larp");
    opened.settle();
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::AddOwnBuild(
            "https://forge.example/maker/larp".into()
        )]
    );
    // The launcher closes the box and brings the card into view.
    let mut revealed = screen;
    revealed.builds.reveal += 1;
    revealed.builds.reveal_card = Some(1);
    opened.display(&revealed);
    assert_eq!(opened.focused().as_deref(), Some("larp"));
    let card = opened.control("larp").edges;
    let picture = opened.headless.picture(1000, 680);
    let y = card.centre().1 as usize;
    assert_eq!(
        picture.pixel((card.left - 1.0) as usize, y),
        WHITE,
        "the focused card has no ring"
    );
}

/// K1: after every step on the Builds page the keyboard stands on the next control: a file picked
/// from OTHER FILE's reopened list reaches INSTALL or UPDATE, an install ending with "Which
/// program?" reaches the first program row from that card's act or Cancel and stays put otherwise,
/// and the acts that take their own control away hand it to a control of the card or its
/// neighbour.
#[cfg(target_os = "linux")]
#[test]
fn the_keyboard_stands_on_the_next_control_after_each_own_build_step() {
    let own_screen = |own: OwnCard, installed: bool, offer: Option<BuildOffer>| -> Screen {
        let mut screen = larp_own(own);
        screen.builds.cards[1].installed = installed;
        if installed {
            screen.builds.cards[1].version = Some("v0.5.1".into());
        }
        screen.builds.cards[1].offer = offer;
        screen
    };
    let picked = |installed: bool| -> Screen {
        own_screen(
            OwnCard {
                other_file: true,
                ..own_entry(true)
            },
            installed,
            Some(offer_v1()),
        )
    };
    let rows_open = |installed: bool| -> Screen {
        own_screen(
            OwnCard {
                file_choice: Some(FileChoice {
                    title: "Which file?".into(),
                    rows: vec![
                        FileRow {
                            name: "larp-1.3.1-win64.zip".into(),
                            size: 96 << 20,
                        },
                        FileRow {
                            name: "larp-1.3.1-win64-full.zip".into(),
                            size: 150_000_000,
                        },
                    ],
                }),
                ..own_entry(true)
            },
            installed,
            Some(offer_v1()),
        )
    };
    let programs = |installed: bool| -> Screen {
        own_screen(
            OwnCard {
                program_choice: Some(vec!["bin/larp.exe".into(), "tools/larp-helper.exe".into()]),
                ..own_entry(true)
            },
            installed,
            None,
        )
    };
    let opened = Opened::new(&picked(false), SIZES[0]);

    // K1a: a file picked from the list OTHER FILE opened reaches INSTALL or UPDATE.
    for (installed, act) in [(false, "Install larp"), (true, "Update larp")] {
        let what = format!("file pick to {act}");
        opened.display(&picked(installed));
        opened.clear_focus();
        opened.settle();
        opened.tab_to("Other file");
        assert_eq!(opened.focused().as_deref(), Some("Other file"), "{what}");
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::OtherOwnFile(BuildRef::Id(OWN_ID.into()))],
            "{what}"
        );
        opened.display(&rows_open(installed));
        assert_eq!(
            opened.focused().as_deref(),
            Some("larp-1.3.1-win64.zip"),
            "{what}"
        );
        opened.headless.press(Key::Tab);
        assert_eq!(
            opened.focused().as_deref(),
            Some("larp-1.3.1-win64-full.zip"),
            "{what}"
        );
        opened.headless.press(Key::Return);
        assert_eq!(
            opened.events(),
            [Event::PickOwnFile(
                BuildRef::Id(OWN_ID.into()),
                "larp-1.3.1-win64-full.zip".into()
            )],
            "{what}"
        );
        opened.display(&picked(installed));
        assert_eq!(
            opened.focused().as_deref(),
            Some(act),
            "{what}: the pick did not reach {act}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let button = opened.control(act);
        let picture = opened.headless.picture(1000, 680);
        assert_eq!(
            picture.pixel(
                (button.edges.left - 2.0) as usize,
                button.edges.centre().1 as usize
            ),
            WHITE,
            "{what}: no ring on {act} for the keyboard"
        );
    }

    // The same pick by pointer puts the keyboard on the act without a ring.
    opened.display(&rows_open(false));
    opened.clear_focus();
    opened.settle();
    let row = opened.control("larp-1.3.1-win64-full.zip");
    opened.headless.click(row.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::PickOwnFile(
            BuildRef::Id(OWN_ID.into()),
            "larp-1.3.1-win64-full.zip".into()
        )]
    );
    opened.display(&picked(false));
    assert_eq!(
        opened.focused().as_deref(),
        Some("Install larp"),
        "a pointer pick did not reach INSTALL"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let install = opened.control("Install larp");
    let picture = opened.headless.picture(1000, 680);
    assert_ne!(
        picture.pixel(
            (install.edges.left - 2.0) as usize,
            install.edges.centre().1 as usize
        ),
        WHITE,
        "a pointer pick showed a ring"
    );

    // K1b: an install ending with "Which program?" reaches the first program row.
    let base = own_screen(own_entry(true), false, Some(offer_v1()));
    let mut installing = base.clone();
    installing.builds.cards[1].work = Some(BuildWork::Starting);

    // Straight from INSTALL, with the keyboard: a ring on the first row.
    opened.display(&base);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Install larp");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into(),
            false
        )]
    );
    opened.display(&programs(false));
    assert_eq!(
        opened.focused().as_deref(),
        Some("bin/larp.exe"),
        "program rows did not take the keyboard from INSTALL"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let first_row = opened.control("bin/larp.exe");
    let picture = opened.headless.picture(1000, 680);
    assert_eq!(
        picture.pixel(
            (first_row.edges.left + 1.0) as usize,
            first_row.edges.centre().1 as usize
        ),
        WHITE,
        "the first program row has no ring for the keyboard"
    );
    // After the program pick it goes on as before: to Cancel, then the card.
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::PickOwnProgram(
            BuildRef::Id(OWN_ID.into()),
            "bin/larp.exe".into()
        )]
    );
    let mut picked_installing = own_screen(own_entry(true), false, None);
    picked_installing.builds.cards[1].work = Some(BuildWork::Starting);
    opened.display(&picked_installing);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Cancel the install of larp"),
        "after the program pick the install's Cancel does not take the keyboard"
    );
    let installed = own_screen(own_entry(true), true, None);
    opened.display(&installed);
    assert_eq!(
        opened.focused().as_deref(),
        Some("larp"),
        "after the program pick installs, the card does not take the keyboard"
    );

    // Straight from INSTALL, with the pointer: the first row takes the keyboard, no ring.
    opened.display(&base);
    opened.clear_focus();
    opened.settle();
    opened
        .headless
        .click(opened.control("Install larp").edges.centre());
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into(),
            false
        )]
    );
    opened.display(&programs(false));
    assert_eq!(
        opened.focused().as_deref(),
        Some("bin/larp.exe"),
        "a pointer install did not reach the first program row"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let row = opened.control("bin/larp.exe");
    let picture = opened.headless.picture(1000, 680);
    assert_ne!(
        picture.pixel(
            (row.edges.left + 1.0) as usize,
            row.edges.centre().1 as usize
        ),
        WHITE,
        "a pointer install showed a ring on the first program row"
    );

    // From Cancel, when the install ends asking: the first program row still takes it.
    opened.display(&base);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Install larp");
    opened.headless.press(Key::Return);
    opened.events();
    opened.display(&installing);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Cancel the install of larp")
    );
    opened.display(&programs(false));
    assert_eq!(
        opened.focused().as_deref(),
        Some("bin/larp.exe"),
        "program rows did not take the keyboard from Cancel"
    );

    // From UPDATE, with the older version still installed: the first program row, not the card.
    let update = own_screen(own_entry(true), true, Some(offer_v1()));
    let mut update_installing = update.clone();
    update_installing.builds.cards[1].work = Some(BuildWork::Starting);
    opened.display(&update);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Update larp");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into(),
            false
        )]
    );
    opened.display(&update_installing);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Cancel the install of larp")
    );
    opened.display(&programs(true));
    assert_eq!(
        opened.focused().as_deref(),
        Some("bin/larp.exe"),
        "program rows did not take the keyboard from an update"
    );

    // Focus elsewhere stays where it is when the rows appear.
    let mut with_fast = installing;
    with_fast
        .builds
        .cards
        .push(named("fast", "Fast", Some("v1"), true));
    with_fast.builds.consents.push(consent_of("fast"));
    opened.display(&with_fast);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Fast");
    assert_eq!(opened.focused().as_deref(), Some("Fast"));
    let mut fast_programs = programs(false);
    fast_programs
        .builds
        .cards
        .push(named("fast", "Fast", Some("v1"), true));
    fast_programs.builds.consents.push(consent_of("fast"));
    opened.display(&fast_programs);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Fast"),
        "the program rows took the keyboard from another card"
    );

    // Cancel pressed during an update leaves the keyboard on the card's UPDATE.
    opened.display(&update);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Update larp");
    opened.headless.press(Key::Return);
    opened.events();
    opened.display(&update_installing);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Cancel the install of larp")
    );
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::CancelBuild]);
    opened.display(&update);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Update larp"),
        "Cancel left the keyboard off the card"
    );

    // A failed install leaves the keyboard on the card's UPDATE.
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Update larp");
    opened.headless.press(Key::Return);
    opened.events();
    opened.display(&update_installing);
    let mut failed = update;
    failed.builds.cards[1].problem = Some("The update stopped.".into());
    opened.display(&failed);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Update larp"),
        "a failed install left the keyboard off the card"
    );

    // REMOVE answered with KEEP gives the keyboard back to the card's remove glyph.
    let alone = larp_own(own_entry(true));
    opened.display(&alone);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Remove larp");
    opened.headless.press(Key::Return);
    opened.text("Remove larp (forge.example/maker)?");
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), []);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Remove larp"),
        "KEEP left the keyboard off the card's remove glyph"
    );

    // TRY ANYWAY hands the keyboard on to Cancel while the build installs.
    let gray_screen = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".into()), true),
                gray("gimzzy", "Gimzzy Larp", "Made for Linux.", false),
            ],
            0,
        )
    };
    opened.display(&gray_screen);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Try Gimzzy Larp anyway");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::InstallBuild(
            BuildRef::Id("gimzzy".into()),
            consent_of("gimzzy"),
            false
        )]
    );
    let mut gray_installing = gray_screen;
    gray_installing.builds.cards[1].work = Some(BuildWork::Starting);
    opened.display(&gray_installing);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Cancel the install of Gimzzy Larp"),
        "TRY ANYWAY left the keyboard off the card"
    );

    // ADD of a link already on a card reveals it and gives the keyboard to its first control.
    let with_larp = Screen {
        page: Page::Builds,
        ..with_builds(
            vec![
                BuildCard::official(Some("v1.3.1".into()), true),
                own_card(OWN_ID, "larp", "forge.example/maker", Some("v1"), true),
            ],
            0,
        )
    };
    opened.display(&with_larp);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Add build");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::OpenAddBuild]);
    let link = "https://forge.example/maker/larp";
    opened.display(&add_box(link, ""));
    assert_eq!(opened.focused().as_deref(), Some("Repository link"));
    opened.tab_to("Add");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), [Event::AddOwnBuild(link.into())]);
    let mut revealed = with_larp;
    revealed.builds.reveal += 1;
    revealed.builds.reveal_card = Some(1);
    opened.display(&revealed);
    assert_eq!(
        opened.focused().as_deref(),
        Some("larp"),
        "ADD of a link on a card left the keyboard off the card"
    );
    let card = opened.control("larp").edges;
    let picture = opened.headless.picture(1000, 680);
    assert_eq!(
        picture.pixel((card.left - 1.0) as usize, card.centre().1 as usize),
        WHITE,
        "the revealed card has no ring after the keyboard"
    );

    // REMOVE answered with REMOVE puts the keyboard on the next card.
    let mut two = larp_own(own_entry(true));
    two.builds
        .cards
        .push(named("fast", "Fast", Some("v1"), true));
    two.builds.consents.push(consent_of("fast"));
    opened.display(&two);
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Remove larp");
    opened.headless.press(Key::Return);
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    opened.tab_to("Remove");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::RemoveBuild(
            BuildRef::Id(OWN_ID.into()),
            OWN_CONSENT.into()
        )]
    );
    let mut after = two;
    after.builds.cards.remove(1);
    after.builds.consents.remove(1);
    after.builds.own.clear();
    opened.display(&after);
    assert_eq!(
        opened.focused().as_deref(),
        Some("Fast"),
        "REMOVE left the keyboard off the next card"
    );
}

/// K2: a double click on a question's button closes it on the first press and the second press
/// reaches nothing under it; answers by the keyboard wait for nothing, and a click a second later
/// counts.
#[cfg(target_os = "linux")]
#[test]
fn a_second_press_after_a_question_answered_with_the_pointer_reaches_nothing() {
    let cards: Vec<BuildCard> = std::iter::once(BuildCard::official(Some("v1.3.1".into()), true))
        .chain((1..=11).map(|number| {
            named(
                &format!("build-{number}"),
                &format!("Build {number}"),
                Some("v1"),
                true,
            )
        }))
        .collect();
    let screen = Screen {
        page: Page::Builds,
        ..with_builds(cards, 0)
    };
    let opened = Opened::new(&screen, SIZES[0]);
    let page = opened.controls();
    opened
        .headless
        .click(opened.control("Remove Build 1").edges.centre());
    opened.text("Remove Build 1?");
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    let point = opened.control("Keep").edges.centre();
    let under = page
        .iter()
        .find(|node| {
            node.edges.left <= point.0
                && point.0 <= node.edges.right
                && node.edges.top <= point.1
                && point.1 <= node.edges.bottom
        })
        .unwrap_or_else(|| panic!("no control under KEEP at {point:?}: {page:?}"));
    assert!(
        under.name.starts_with("Build "),
        "under KEEP at {point:?} stands {}",
        under.name
    );
    let target = BuildRef::Id(format!("build-{}", under.name.trim_start_matches("Build ")));

    // A double click 150 ms apart: the first press closes the question, the second reaches
    // nothing under it.
    opened.headless.click(point);
    assert_eq!(opened.events(), [], "KEEP answered with an event");
    assert!(
        !opened.words().iter().any(|word| word == "Remove Build 1?"),
        "the first press did not close the question"
    );
    assert_eq!(opened.focused().as_deref(), Some("Remove Build 1"));
    opened.headless.advance(Duration::ZERO);
    opened.headless.advance(Duration::from_millis(150));
    opened.headless.click(point);
    assert_eq!(
        opened.events(),
        [],
        "the second press of the double click reached {}",
        under.name
    );
    assert_eq!(opened.focused().as_deref(), Some("Remove Build 1"));

    // A single press a second later counts.
    opened.headless.advance(Duration::from_secs(1));
    opened.headless.click(point);
    assert_eq!(opened.events(), [Event::ChooseBuild(target.clone())]);

    // A keyboard answer waits for nothing: the next press counts at once.
    opened.display(&screen);
    opened
        .headless
        .click(opened.control("Remove Build 1").edges.centre());
    opened.text("Remove Build 1?");
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), []);
    assert!(
        !opened.words().iter().any(|word| word == "Remove Build 1?"),
        "the keyboard did not close the question"
    );
    opened.headless.click(point);
    assert_eq!(
        opened.events(),
        [Event::ChooseBuild(target)],
        "the press after a keyboard answer did nothing"
    );

    // The changed-in-game question guards its two buttons the same way.
    let mut changed = screens::found();
    *changed.changes = ChangesQuestion {
        showing: true,
        busy: false,
        problem: None,
        rows: vec![ChangedOption {
            label: "Gamma".into(),
            sixstar: "Default".into(),
            game: "12".into(),
        }],
    };
    opened.display(&changed);
    let keep = opened.control("Keep the game's changes").edges.centre();
    let put_back = opened.control("Put SixStar's values back").edges.centre();
    opened.headless.click(keep);
    assert_eq!(opened.events(), [Event::KeepChanges]);
    opened.headless.advance(Duration::ZERO);
    opened.headless.advance(Duration::from_millis(150));
    opened.headless.click(put_back);
    assert_eq!(
        opened.events(),
        [],
        "the second press after KEEP on the changed question reached PUT BACK"
    );
    opened.headless.advance(Duration::from_secs(1));
    opened.headless.click(put_back);
    assert_eq!(opened.events(), [Event::RestoreChanges]);
}
