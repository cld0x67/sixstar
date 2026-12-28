//! The build cards on Play, the build sheet over its right column, and the Builds page: what each
//! shows, what each control asks for, and the questions before an install and a removal.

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

/// No text says "PLAY STARTS"; Play's card opens the sheet, and in the sheet the chosen card
/// stands apart by its look alone.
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
                let card = opened.control("Build: Fast");
                assert_eq!(card.description, "v1", "{what}");
                assert!(card.enabled, "{what}");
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
    // The look for updates stands beside the page's title, over the list.
    let in_list = |name: &str| name != CHECK && expected.contains(&name);
    for name in expected {
        assert_eq!(
            walk(&opened, Key::Tab, name, 3.0, in_list, "the keyboard order"),
            usize::from(name != CHECK),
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
