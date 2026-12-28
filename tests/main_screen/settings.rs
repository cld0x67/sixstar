use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    BuildCard, BuildRef, BuildSource, Event, FolderBox, Page, ProtonBuild, ProtonSwitch, Screen,
    Section, Source, Spot, StorageBuild, StorageClear, StorageKind, Variable, VariableRow,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, Node};
use crate::look::lowest_contrast;
use crate::opened::Opened;

/// The tabs whose rows stand in the one box that scrolls.
const TABS: [Section; 4] = [
    Section::Proton,
    Section::Storage,
    Section::Updates,
    Section::Launcher,
];
/// What resets each part to what SixStar recommends: its button, and the tab it stands on.
const RESETS: [(Section, &str); 6] = [
    (Section::Proton, "Reset to recommended"),
    (Section::Safety, "Reset safety"),
    (Section::Folders, "Reset to recommended"),
    (Section::Updates, "Reset to recommended"),
    (Section::Sources, "Reset sources"),
    (Section::Launcher, "Reset to recommended"),
];
const SANDBOX_OFF: &str = "Sandbox off: the game can read and change all your files.";
const ASK_SANDBOX_OFF_TITLE: &str = "Turn the sandbox off?";
/// The few words that carry what each question is about.
const ASK_SANDBOX_OFF: &str = "read and change all your files";
const ASK_RESET_TITLE: &str = "Reset the game's Windows folder?";
const ASK_RESET: &str = "Saves, game settings and shader caches stay";
const REFUSED_NAME: &str =
    "HOME isn't on the allowed list. Unlisted settings in Settings, Proton lifts that.";
const FAULT: &str = "Internal error. Send the report from Logs.";

/// A control's name and what it reports.
type Reports = Vec<(&'static str, Event)>;

/// The tabs before Logs, top to bottom.
pub(crate) const LISTED: [Section; 5] = [
    Section::Graphics,
    Section::Proton,
    Section::Storage,
    Section::Updates,
    Section::Launcher,
];

/// The rows of the inner menu, top to bottom, with what each asks for: every tab, then Logs.
fn menu() -> Reports {
    LISTED
        .map(|section| (name(section), Event::ShowSection(section)))
        .into_iter()
        .chain([("Logs", Event::OpenLogs)])
        .collect()
}

/// The controls of each tab in reading order, the inner menu's first.
fn tabs() -> [(Section, Reports); 4] {
    let menu = menu();
    let with = |own: &[(&'static str, Event)]| [&menu[..], own].concat();
    let open = |part| Event::OpenStorage(part);
    [
        (
            Section::Proton,
            with(&[
                ("Reset to recommended", Event::Recommended(Section::Proton)),
                ("Previous Proton version", Event::PickProton(0)),
                ("Next Proton version", Event::PickProton(2)),
                (
                    "Raw mouse input",
                    Event::ProtonSwitch(ProtonSwitch::RawInput, false),
                ),
                (
                    "Borderless",
                    Event::ProtonSwitch(ProtonSwitch::NoFrame, true),
                ),
                ("HDR", Event::ProtonSwitch(ProtonSwitch::Hdr, true)),
                ("ntsync", Event::ProtonSwitch(ProtonSwitch::Ntsync, false)),
                ("Open winecfg", Event::OpenWinecfg),
                ("Reset Windows folder", Event::ResetWindowsFolder),
                (
                    "Add variable",
                    Event::AddVariable(Variable {
                        name: "LARP_HDR".into(),
                        value: "1".into(),
                    }),
                ),
                ("Reset safety", Event::Recommended(Section::Safety)),
                ("Sandbox", Event::SandboxOff(true)),
                ("Unlisted settings", Event::ListsOff(true)),
            ]),
        ),
        (
            Section::Storage,
            with(&[
                ("Reset to recommended", Event::Recommended(Section::Folders)),
                ("Change data folder", Event::ChooseDataFolder),
                ("Open larp and saves", open(StorageKind::GameData)),
                ("Open Proton", open(StorageKind::Proton)),
                ("Open Windows folder", open(StorageKind::WindowsFolder)),
                ("Open Shader cache", open(StorageKind::ShaderCache)),
                (
                    "Clear Shader cache",
                    Event::ClearStorage(StorageClear::ShaderCache),
                ),
                ("Open Downloads", open(StorageKind::DownloadedUpdates)),
                (
                    "Clear Downloads",
                    Event::ClearStorage(StorageClear::DownloadedUpdates),
                ),
                ("Open Logs", open(StorageKind::Logs)),
                ("Clear Logs", Event::ClearStorage(StorageClear::Logs)),
                ("Add folder", Event::AddExtraFolder),
                (
                    "Writable: /mnt/games/screenshots",
                    Event::ExtraWritable(0, false),
                ),
                ("Remove /mnt/games/screenshots", Event::RemoveExtraFolder(0)),
                ("Writable: /mnt/music", Event::ExtraWritable(1, true)),
                ("Remove /mnt/music", Event::RemoveExtraFolder(1)),
            ]),
        ),
        (
            Section::Updates,
            with(&[
                ("Check for updates", Event::CheckUpdates),
                ("Reset to recommended", Event::Recommended(Section::Updates)),
                ("Check daily", Event::DailyCheck(true)),
                // Folded: what opens it reports nothing.
                ("SOURCES", Event::ShowSection(Section::Sources)),
                ("Reset sources", Event::Recommended(Section::Sources)),
            ]),
        ),
        (
            Section::Launcher,
            with(&[
                (
                    "Reset to recommended",
                    Event::Recommended(Section::Launcher),
                ),
                ("Smaller interface", Event::InterfaceSize(1)),
                ("Larger interface", Event::InterfaceSize(3)),
                ("Start maximized", Event::StartMaximized(true)),
                ("Add to Steam", Event::AddToSteam),
            ]),
        ),
    ]
}

/// The tab's name in the inner menu.
pub(crate) fn name(section: Section) -> &'static str {
    match section.tab() {
        Section::Graphics => "Graphics",
        Section::Proton => "Proton",
        Section::Storage => "Storage",
        Section::Updates => "Updates",
        Section::Launcher => "Launcher",
        Section::Safety | Section::Folders | Section::Sources => unreachable!("groups, no tabs"),
    }
}

/// Whether the section holds other values than the recommended ones.
fn changed_of(screen: &mut Screen, section: Section) -> &mut bool {
    match section {
        Section::Proton => &mut screen.more.proton.changed,
        Section::Safety => &mut screen.more.advanced.changed,
        Section::Folders => &mut screen.more.folders.changed,
        Section::Updates => &mut screen.more.updates.changed,
        Section::Sources => &mut screen.more.sources.changed,
        Section::Launcher => &mut screen.more.window.changed,
        Section::Graphics | Section::Storage => panic!("{section:?} is none of {RESETS:?}"),
    }
}

/// The tab of `section` with everything on it as recommended, or all of it changed.
fn tab(section: Section, changed: bool) -> Screen {
    let mut screen = screens::settings(section);
    for (section, _) in RESETS {
        *changed_of(&mut screen, section) = changed;
    }
    screen
}

/// The controls of a tab that report at once. The ones that ask first, open a form to fill in or
/// unfold a group are left out; their entries name what they lead to.
fn reporting(controls: Reports) -> Reports {
    controls
        .into_iter()
        .filter(|(name, _)| {
            !matches!(
                *name,
                "Reset Windows folder"
                    | "Add variable"
                    | "Sandbox"
                    | "Unlisted settings"
                    | "SOURCES"
            ) && !name.starts_with("Clear ")
        })
        .collect()
}

/// Where the pictures of these pages go.
fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("more-settings");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// Brings the control of this name into view, as the keyboard does, and says where it stands.
fn bring(opened: &Opened, name: &str) -> Edges {
    opened.clear_focus();
    opened.tab_to(name);
    opened.settle();
    opened.control(name).edges
}

/// Scrolls the tab from its top until this text lies wholly in its box.
fn scroll_to(opened: &Opened, text: &str) {
    let body = |opened: &Opened| {
        crate::common::tree::scroll_boxes(&opened.window)
            .into_iter()
            .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
            .expect("the tab's box")
    };
    opened.headless.scroll(body(opened).centre(), 9000.0);
    for _ in 0..40 {
        let body = body(opened);
        if opened
            .texts()
            .iter()
            .any(|drawn| drawn.text == text && body.contains(drawn.edges))
        {
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            return;
        }
        opened.headless.scroll(body.centre(), -60.0);
    }
    panic!("{text} never came into view: {:?}", opened.words());
}

/// Escape on the control the keyboard is on leaves the page; a tip that stands there goes first.
fn assert_escape_leaves(opened: &Opened, what: &str) {
    if opened.tip().is_some() {
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), [], "{what}: Escape on the tip");
        assert_eq!(opened.tip(), None, "{what}: the tip stays");
    }
    opened.headless.press(Key::Escape);
    assert_eq!(opened.events(), [Event::Back], "{what}");
}

#[test]
fn section_shows_the_values_it_is_given() {
    let mut screen = screens::settings(Section::Proton);
    screen.more.proton.chosen = 2;
    screen.more.proton.on = [ProtonSwitch::Hdr].into();
    screen.more.proton.variables = vec![VariableRow {
        name: "LARP_HDR".into(),
        value: "1".into(),
        line: String::new(),
        dimmed: false,
    }];
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("GE-Proton 11-17");
    // The name at the left, its value at the right end of the same row.
    let (name, value) = (opened.text("LARP_HDR").edges, opened.text("1").edges);
    assert!(
        name.right < value.left && (name.centre().1 - value.centre().1).abs() < 2.0,
        "{name:?} {value:?}"
    );
    let on = |name: &str| opened.control(name).checked;
    assert_eq!(
        ["Raw mouse input", "Borderless", "HDR", "ntsync"].map(on),
        [Some(false), Some(false), Some(true), Some(false)]
    );
    opened
        .headless
        .click(opened.control("Remove LARP_HDR").edges.centre());
    assert_eq!(opened.events(), [Event::RemoveVariable(0)]);

    // A build that cannot be used says why.
    screen.more.proton.builds[2] = ProtonBuild {
        name: "GE-Proton 10-4".into(),
        refused: Some(
            "GE-Proton 10-4 needs an unsupported older runtime. Pick GE-Proton 11 or newer.".into(),
        ),
        untested: false,
    };
    opened.display(&screen);
    opened.text("GE-Proton 10-4 needs an unsupported older runtime. Pick GE-Proton 11 or newer.");
    opened.assert_tidy_in_view("refused build");
}

#[test]
fn every_control_reports_its_event_by_click_and_by_keyboard() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (section, controls) in tabs() {
        let controls = reporting(controls);
        opened.display(&tab(section, true));
        for (name, event) in &controls {
            opened.headless.click(bring(&opened, name).centre());
            assert_eq!(
                opened.events(),
                std::slice::from_ref(event),
                "{section:?}: click {name}"
            );
        }
        opened.display(&tab(section, true));
        opened.clear_focus();
        // After the rail, the inner menu, then the tab's own controls.
        let all = [&sections_menu_first()[..], &controls_after_menu(section)].concat();
        let (first, rest) = all.split_first().expect("the menu's first row");
        assert_eq!(
            opened.tab_past_rail().as_deref(),
            Some(*first),
            "{section:?}"
        );
        for name in rest {
            opened.headless.press(Key::Tab);
            assert_eq!(opened.focused().as_deref(), Some(*name), "{section:?}");
        }
        // Each key on its own: a Remove hands the keyboard on as its row goes.
        for (name, event) in &controls {
            for key in [Key::Space, Key::Return] {
                opened.clear_focus();
                opened.tab_to(name);
                opened.headless.press(key);
                assert_eq!(
                    opened.events(),
                    std::slice::from_ref(event),
                    "{section:?}: {key:?} on {name}"
                );
            }
        }
    }
}

/// The names of the rows of the inner menu, top to bottom.
fn sections_menu_first() -> Vec<&'static str> {
    menu().into_iter().map(|(name, _)| name).collect()
}

/// Every control after the menu, the ones that ask first too, in reading order.
fn controls_after_menu(section: Section) -> Vec<&'static str> {
    let (_, controls) = tabs()
        .into_iter()
        .find(|(of, _)| *of == section)
        .unwrap_or_else(|| panic!("{section:?} is none of {TABS:?}"));
    controls
        .into_iter()
        .map(|(name, _)| name)
        .skip(menu().len())
        .collect()
}

#[test]
fn ring_goes_around_each_settings_control_the_keyboard_is_on() {
    const WHITE: [u8; 3] = [0xF9; 3];

    let opened = Opened::new(&screens::found(), SIZES[0]);
    // On Logs the game rows follow the list of Settings, then the two choices over the box.
    let logs_page = screens::logs(SystemTime::now());
    let mut logs: Vec<String> = sections_menu_first()
        .into_iter()
        .map(str::to_owned)
        .collect();
    logs.extend([
        screens::row_name(
            &logs_page.logs.games[0],
            "2 minutes ago - Crashed",
            "larp v1.3.0 - High - 14 min",
        ),
        screens::row_name(
            &logs_page.logs.games[1],
            "3 hours ago - Stopped",
            "larp v1.3.0 - Balanced - 22 min",
        ),
        screens::row_name(
            &logs_page.logs.games[2],
            "2 days ago - Stopped",
            "larp v1.3.0 - High - 50 min",
        ),
        "Show the log".to_owned(),
        "Show the report".to_owned(),
    ]);
    let pages = TABS
        .map(|section| {
            // Those in view without a scroll, which would change more than the ring.
            opened.display(&tab(section, true));
            let shown: Vec<String> = opened
                .controls()
                .into_iter()
                .filter(|control| control.edges.bottom + 6.0 < f32::from(SIZES[0].1) - 28.0)
                .map(|control| control.name)
                .collect();
            let names: Vec<String> = [&sections_menu_first()[..], &controls_after_menu(section)]
                .concat()
                .into_iter()
                .map(str::to_owned)
                .take_while(|name| shown.contains(name))
                .collect();
            assert!(names.len() > menu().len(), "{section:?}: {names:?}");
            (tab(section, true), names, SIZES[0])
        })
        .into_iter()
        .chain(SIZES.map(|size| (logs_page.clone(), logs.clone(), size)));
    for (screen, names, (width, height)) in pages {
        opened.headless.resize(width, height);
        opened.display(&screen);
        // The rows a picture makes take the keyboard as the page opens: clear it after them.
        opened.headless.picture(width, height);
        opened.settle();
        opened.clear_focus();
        opened.settle();
        let without = opened.headless.picture(width, height);
        // The rail comes first; its rows have their own test.
        for _ in opened.places() {
            opened.headless.press(Key::Tab);
        }
        for name in &names {
            let what = format!("{:?} at {width}x{height}: {name}", screen.page);
            opened.headless.press(Key::Tab);
            opened.settle();
            let with = opened.headless.picture(width, height);
            let drawn = assert_ring_whole(
                with.difference_beside(&without, opened.tip()),
                ring_target(&opened, name),
                &what,
            );
            // The top of a round ring is white in its middle only.
            let (middle, _) = drawn.centre();
            let top: Vec<_> = (middle as usize - 3..=middle as usize + 3)
                .map(|x| with.pixel(x, drawn.top as usize))
                .collect();
            assert!(top.contains(&WHITE), "{what}: {top:?}");
        }
    }
}

fn ring_target(opened: &Opened, name: &str) -> Edges {
    let control = opened.control(name);
    // The switch of an extra folder is a pencil and a word, and has the ring around both.
    if control.role == AccessibleRole::Switch && !name.starts_with("Writable: ") {
        crate::finished::switch_box(opened, name)
    } else {
        control.edges
    }
}

/// Panics unless `drawn`, what the keyboard's arrival changed in the picture, is a ring on all
/// four sides of the control at `edges`, and gives it back.
fn assert_ring_whole(drawn: Option<Edges>, edges: Edges, what: &str) -> Edges {
    let drawn = drawn.unwrap_or_else(|| panic!("{what}: no ring"));
    assert!(
        with_ring(edges).contains(drawn),
        "{what}: {drawn:?} around {edges:?}"
    );
    // The ring stands up to 4 pixels off the control, or along the edge of a glyph button's hit
    // area, and is 2 wide; a box around the control cuts off the sides it reaches past.
    let reach = [
        edges.left - drawn.left,
        edges.top - drawn.top,
        drawn.right - edges.right,
        drawn.bottom - edges.bottom,
    ];
    assert!(
        reach.iter().all(|&reach| reach >= -0.5),
        "{what}: ring {drawn:?} around {edges:?} reaches {reach:?}"
    );
    drawn
}

/// The control at `edges` with the room its ring takes.
fn with_ring(edges: Edges) -> Edges {
    Edges {
        left: edges.left - 6.0,
        top: edges.top - 6.0,
        right: edges.right + 6.0,
        bottom: edges.bottom + 6.0,
    }
}

#[test]
fn back_and_escape_return_to_the_main_screen_as_it_was() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::crash(), SIZES[0]);
    let before = opened.headless.picture(width, height);
    for page in [Page::Settings(Section::Proton), Page::Logs] {
        let shown = Screen {
            page,
            ..screens::crash()
        };
        opened.display(&shown);
        // The rail's row of Play stands where Back stood: it leads back from every place.
        opened.go_to("Play");
        assert_eq!(opened.events(), [Event::Back], "{page:?}");
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), [Event::Back], "{page:?}: Escape");
        opened.tab_to("Logs");
        opened.headless.press(Key::Escape);
        assert_eq!(
            opened.events(),
            [Event::Back],
            "{page:?}: Escape on a control"
        );

        opened.display(&screens::crash());
        opened.headless.point_at((1.0, 1.0));
        // The keyboard stood on a row of the list, which is gone with its ring.
        opened.clear_focus();
        opened.settle();
        assert_eq!(
            opened.headless.picture(width, height).difference(&before),
            None,
            "{page:?}"
        );
        // Escape on the main screen goes nowhere.
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), []);
    }
}

/// The names of the reset buttons the window has now, in view or not.
fn resets(opened: &Opened) -> Vec<String> {
    let mut names = Vec::new();
    opened.clear_focus();
    let first = opened.tab_past_rail();
    let mut at = first;
    // The keyboard comes around to the rail once it has been everywhere.
    while at.is_some() && !opened.focus_is_in_rail() {
        names.extend(at.filter(|name| RESETS.iter().any(|(_, reset)| reset == name)));
        opened.headless.press(Key::Tab);
        at = opened.focused();
    }
    names
}

/// P7: a reset button is there only while its own part differs from what SixStar recommends, and
/// asks for that part alone.
#[test]
fn a_reset_button_shows_only_while_its_own_part_differs_and_resets_that_part() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for section in TABS {
        opened.display(&tab(section, false));
        assert_eq!(resets(&opened), Vec::<String>::new(), "{section:?}");
    }
    for (section, button) in RESETS {
        let mut screen = tab(section.tab(), false);
        *changed_of(&mut screen, section) = true;
        opened.display(&screen);
        assert_eq!(resets(&opened), [button], "{section:?}");
        opened.events();
        opened.headless.click(bring(&opened, button).centre());
        assert_eq!(
            opened.events(),
            [Event::Recommended(section)],
            "{section:?}"
        );
    }
}

#[test]
fn a_reset_button_that_goes_hands_the_keyboard_on() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (section, button) in RESETS {
        // The group that folds takes the keyboard itself; else the row of the tab does.
        let next = if section == Section::Sources {
            "SOURCES"
        } else {
            name(section)
        };
        for by_key in [true, false] {
            let what = format!("{section:?}, by key: {by_key}");
            opened.display(&tab(section.tab(), true));
            opened.headless.point_at((1.0, 1.0));
            let at = bring(&opened, button);
            if by_key {
                opened.headless.press(Key::Space);
            } else {
                opened.headless.click(at.centre());
                opened.headless.point_at((1.0, 1.0));
            }
            assert_eq!(opened.events(), [Event::Recommended(section)], "{what}");
            opened.display(&tab(section.tab(), false));
            assert_eq!(opened.focused().as_deref(), Some(next), "{what}");
            opened.settle();
            let with = opened.headless.picture(width, height);
            opened.clear_focus();
            opened.settle();
            let ring = with.difference(&opened.headless.picture(width, height));
            if by_key {
                assert_ring_whole(ring, opened.control(next).edges, &what);
            } else {
                assert_eq!(ring, None, "{what}");
            }
        }
    }
}

#[test]
fn sandbox_off_asks_once_with_the_safe_answer_first() {
    let opened = Opened::new(&screens::settings(Section::Safety), SIZES[0]);
    for (how, answer, events) in [
        ("keep by Space", Key::Space, vec![]),
        ("keep by Escape", Key::Escape, vec![]),
    ] {
        opened
            .headless
            .click(opened.control("Sandbox").edges.centre());
        assert_eq!(opened.events(), [], "{how}: no answer yet");
        opened.text(ASK_SANDBOX_OFF_TITLE);
        opened.saying(ASK_SANDBOX_OFF);
        assert_eq!(opened.focused().as_deref(), Some("Keep on"), "{how}");
        // Nothing behind the question can be used meanwhile.
        opened.headless.press(Key::Tab);
        assert!(
            matches!(opened.focused().as_deref(), Some("Keep on" | "Turn off")),
            "{how}: {:?}",
            opened.focused()
        );
        opened.headless.press(Key::Backtab);
        opened.headless.press(answer);
        assert_eq!(opened.events(), events, "{how}");
        assert!(
            !opened
                .words()
                .iter()
                .any(|text| text == ASK_SANDBOX_OFF_TITLE || text.contains(ASK_SANDBOX_OFF)),
            "{how}: the question stays"
        );
        assert_eq!(opened.control("Sandbox").checked, Some(true), "{how}");
    }
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    for (width, height) in SIZES {
        let picture = opened.headless.picture(width, height);
        picture.write(&pictures().join(format!("ask-sandbox-off-{width}x{height}.ppm")));
        opened.assert_tidy(&format!("question at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened
        .headless
        .click(opened.control("Turn off").edges.centre());
    assert_eq!(opened.events(), [Event::SandboxOff(true)]);

    // Turning it back on asks nothing.
    let mut off = screens::settings(Section::Safety);
    off.more.advanced.sandbox_off = true;
    opened.display(&off);
    opened.text(SANDBOX_OFF);
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    assert_eq!(opened.events(), [Event::SandboxOff(false)]);
}

#[test]
fn sandbox_off_puts_a_red_line_on_the_main_screen_that_cannot_be_closed() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, mut screen) in screens::all() {
        screen.more.advanced.sandbox_off = true;
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            let line = opened.text(SANDBOX_OFF);
            let picture = opened.headless.picture(width, height);
            picture.write(&pictures().join(format!("{state}-sandbox-off-{width}x{height}.ppm")));
            let [red, green, blue] =
                picture.pixel(line.ink.left as usize - 2, line.ink.top as usize + 2);
            assert!(
                red > 140 && green < 60 && blue < 80,
                "{state} at {width}x{height}: not red: {red} {green} {blue}"
            );
            assert!(
                lowest_contrast(&opened, &picture, std::slice::from_ref(&line), 0) >= 4.5,
                "{state} at {width}x{height}"
            );
            opened.assert_tidy(&format!("{state} at {width}x{height}"));
            assert!(
                opened
                    .controls()
                    .iter()
                    .all(|control| !control.edges.overlaps(line.edges)),
                "{state} at {width}x{height}: a control on the line"
            );
        }
    }
    opened.display(&screens::found());
    assert!(!opened.words().iter().any(|text| text == SANDBOX_OFF));
}

#[test]
fn reset_of_the_windows_folder_asks_first_and_names_what_stays() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[1]);
    opened
        .headless
        .click(opened.control("Reset Windows folder").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_RESET_TITLE);
    opened.saying(ASK_RESET);
    assert_eq!(opened.focused().as_deref(), Some("Keep"));
    let (width, height) = SIZES[1];
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("ask-reset-{width}x{height}.ppm")));
    opened.assert_tidy("question");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), []);
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == ASK_RESET_TITLE || text.contains(ASK_RESET))
    );

    opened
        .headless
        .click(opened.control("Reset Windows folder").edges.centre());
    opened
        .headless
        .click(opened.control("Reset").edges.centre());
    assert_eq!(opened.events(), [Event::ResetWindowsFolder]);
}

#[test]
fn answered_question_gives_the_keyboard_back_to_what_asked_it() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let unfocused = |section| {
        opened.display(&screens::settings(section));
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.headless.picture(width, height)
    };
    for (section, asker, answer, events) in [
        (Section::Safety, "Sandbox", &[Key::Escape][..], vec![]),
        (
            Section::Safety,
            "Sandbox",
            &[Key::Tab, Key::Space],
            vec![Event::SandboxOff(true)],
        ),
        (
            Section::Proton,
            "Reset Windows folder",
            &[Key::Return],
            vec![],
        ),
        (
            Section::Proton,
            "Reset Windows folder",
            &[Key::Tab, Key::Return],
            vec![Event::ResetWindowsFolder],
        ),
    ] {
        let what = format!("{asker}, answered by {answer:?}");
        let without = unfocused(section);
        opened.tab_to(asker);
        opened.headless.press(Key::Space);
        for &key in answer {
            opened.headless.press(key);
        }
        opened.settle();
        assert_eq!(opened.events(), events, "{what}");
        assert_eq!(opened.focused().as_deref(), Some(asker), "{what}");
        assert_ring_whole(
            opened
                .headless
                .picture(width, height)
                .difference_beside(&without, opened.tip()),
            ring_target(&opened, asker),
            &what,
        );
        assert_escape_leaves(&opened, &what);
    }

    // Answered by the pointer, it is back as after a click: without a ring.
    let without = unfocused(Section::Safety);
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    opened
        .headless
        .click(opened.control("Keep on").edges.centre());
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Sandbox"));
    assert_eq!(
        opened.headless.picture(width, height).difference(&without),
        None
    );
}

#[test]
fn closed_variable_form_gives_the_keyboard_back_to_add_variable() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let without = opened.headless.picture(width, height);
    let hdr = Event::AddVariable(Variable {
        name: "LARP_HDR".into(),
        value: "1".into(),
    });
    // Closed by Escape, and by Enter in the value's field once the table takes the variable.
    for (typed, events) in [(None, vec![]), (Some(("LARP_HDR", "1")), vec![hdr])] {
        let what = format!("{typed:?}");
        opened.tab_to("Add variable");
        opened.headless.press(Key::Space);
        assert_eq!(opened.focused().as_deref(), Some("Variable name"), "{what}");
        match typed {
            None => opened.headless.press(Key::Escape),
            Some((name, value)) => {
                opened.headless.type_text(name);
                opened.headless.press(Key::Return);
                opened.headless.type_text(value);
                opened.headless.press(Key::Return);
            }
        }
        opened.settle();
        assert_eq!(opened.events(), events, "{what}");
        assert!(
            opened
                .nodes()
                .iter()
                .all(|node| node.name != "Variable name"),
            "{what}: the form stays"
        );
        assert_eq!(opened.focused().as_deref(), Some("Add variable"), "{what}");
        assert_ring_whole(
            opened
                .headless
                .picture(width, height)
                .difference_beside(&without, opened.tip()),
            opened.control("Add variable").edges,
            &what,
        );
        assert_escape_leaves(&opened, &what);
        opened.clear_focus();
    }

    // Closed by a click on Cancel, it is back as after a click: without a ring.
    opened
        .headless
        .click(opened.control("Add variable").edges.centre());
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Add variable"));
    assert_eq!(
        opened.headless.picture(width, height).difference(&without),
        None
    );
}

/// A control the program gives the keyboard back to keeps its tip shut until the person moves
/// the keyboard on or moves the pointer onto it.
#[test]
fn a_given_back_keyboard_opens_no_tip_until_the_person_moves() {
    let opened = Opened::new(&screens::settings(Section::Safety), SIZES[0]);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    // An answered question gives the keyboard back to the switch that asked it.
    opened.tab_to("Sandbox");
    opened.settle();
    assert!(
        opened.tip().is_some(),
        "the keyboard's arrival shows the tip"
    );
    opened.headless.press(Key::Space);
    assert_eq!(opened.focused().as_deref(), Some("Keep on"));
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Sandbox"));
    assert_eq!(
        opened.tip(),
        None,
        "a tip opened on the given-back keyboard"
    );
    // The keyboard moves on: the next control opens its tip at once.
    opened.headless.press(Key::Tab);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Unlisted settings"));
    assert!(opened.tip().is_some(), "the tip of the control Tab reached");
    // The pointer moving onto the switch opens its tip.
    opened.clear_focus();
    opened.tab_to("Sandbox");
    opened.headless.press(Key::Space);
    opened.headless.press(Key::Escape);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Sandbox"));
    assert_eq!(opened.tip(), None);
    opened
        .headless
        .point_at(opened.control("Sandbox").edges.centre());
    opened.settle();
    assert!(
        opened.tip().is_some(),
        "the tip after the pointer moved onto it"
    );

    // A variable added with Enter gives the keyboard back to "Add variable".
    opened.display(&screens::settings(Section::Proton));
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.tab_to("Add variable");
    opened.headless.press(Key::Space);
    assert_eq!(opened.focused().as_deref(), Some("Variable name"));
    opened.headless.type_text("LARP_HDR");
    opened.headless.press(Key::Return);
    opened.headless.type_text("1");
    opened.headless.press(Key::Return);
    opened.settle();
    assert_eq!(
        opened.events(),
        [Event::AddVariable(Variable {
            name: "LARP_HDR".into(),
            value: "1".into(),
        })]
    );
    assert_eq!(opened.focused().as_deref(), Some("Add variable"));
    assert_eq!(opened.tip(), None, "a tip opened over the new row's value");
    opened.headless.press(Key::Tab);
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Reset safety"));
    assert!(opened.tip().is_some(), "the tip of the control Tab reached");
}

#[test]
fn removed_row_gives_the_keyboard_to_the_button_that_adds_one() {
    let (width, height) = SIZES[0];
    let mut proton = screens::settings(Section::Proton);
    proton.more.proton.variables = ["LARP_HDR", "LARP_FRAME_RATE"]
        .map(|name| VariableRow {
            name: name.into(),
            value: "1".into(),
            line: String::new(),
            dimmed: false,
        })
        .to_vec();
    let mut without_variable = proton.clone();
    without_variable.more.proton.variables.remove(0);
    let folders = screens::settings(Section::Folders);
    let mut without_folder = folders.clone();
    without_folder.more.folders.extra.remove(0);
    let opened = Opened::new(&proton, SIZES[0]);
    // The screen, its Remove, what it reports, the screen after it and the button that adds.
    for (shown, remove, event, removed, adder) in [
        (
            &proton,
            "Remove LARP_HDR",
            Event::RemoveVariable(0),
            &without_variable,
            "Add variable",
        ),
        (
            &folders,
            "Remove /mnt/games/screenshots",
            Event::RemoveExtraFolder(0),
            &without_folder,
            "Add folder",
        ),
    ] {
        for by_key in [true, false] {
            let what = format!("{remove}, by key: {by_key}");
            opened.display(shown);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            if by_key {
                opened.tab_to(remove);
                opened.headless.press(Key::Space);
            } else {
                opened.headless.click(opened.control(remove).edges.centre());
                opened.headless.point_at((1.0, 1.0));
            }
            assert_eq!(opened.events(), std::slice::from_ref(&event), "{what}");
            opened.display(removed);
            assert_eq!(opened.focused().as_deref(), Some(adder), "{what}");
            assert_escape_leaves(&opened, &what);
            let with = opened.headless.picture(width, height);
            let tip = opened.tip();
            opened.clear_focus();
            opened.settle();
            let ring = with.difference_beside(&opened.headless.picture(width, height), tip);
            if by_key {
                assert_ring_whole(ring, opened.control(adder).edges, &what);
            } else {
                assert_eq!(ring, None, "{what}");
            }
        }
    }
}

#[test]
fn keyboard_that_opens_a_page_or_picks_a_row_keeps_its_ring() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let logs = screens::logs(SystemTime::now());
    let second = screens::row_name(
        &logs.logs.games[1],
        "3 hours ago - Stopped",
        "larp v1.3.0 - Balanced - 22 min",
    );
    let older = Screen {
        logs: Box::new(sixstar::ui::Logs {
            chosen: 1,
            ..(*logs.logs).clone()
        }),
        ..logs.clone()
    };
    // The control pressed, what it reports, the screen that follows and where the keyboard is.
    // Settings opens from the rail, and Logs from the list of Settings, whose row keeps the
    // keyboard: it stays on the page.
    for (label, from, pressed, event, then, focused) in [
        (
            "settings",
            screens::found(),
            "Settings".to_owned(),
            Event::OpenSettings,
            screens::settings(Section::Proton),
            "Proton".to_owned(),
        ),
        (
            "storage",
            screens::settings(Section::Proton),
            "Storage".to_owned(),
            Event::ShowSection(Section::Storage),
            screens::settings(Section::Storage),
            "Storage".to_owned(),
        ),
        (
            "open logs",
            screens::settings(Section::Proton),
            "Logs".to_owned(),
            Event::OpenLogs,
            screens::logs(SystemTime::now()),
            "Logs".to_owned(),
        ),
        (
            "pick a game",
            logs,
            second.clone(),
            Event::PickGame(1),
            older,
            second,
        ),
    ] {
        for by_key in [true, false] {
            let what = format!("{label}: {pressed}, by key: {by_key}");
            opened.display(&from);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            let in_rail = from.page == Page::Main;
            if by_key {
                if in_rail {
                    opened.tab_to_place(&pressed);
                } else {
                    opened.tab_to(&pressed);
                }
                opened.headless.press(Key::Space);
            } else {
                let pressed = if in_rail {
                    opened.place(&pressed)
                } else {
                    opened.control(&pressed)
                };
                opened.headless.click(pressed.edges.centre());
                opened.headless.point_at((1.0, 1.0));
            }
            assert_eq!(opened.events(), std::slice::from_ref(&event), "{what}");
            opened.display(&then);
            // The rows a picture makes take the keyboard as the page opens.
            opened.headless.picture(width, height);
            opened.settle();
            assert_eq!(
                opened.focused().as_deref(),
                Some(focused.as_str()),
                "{what}"
            );
            let with = opened.headless.picture(width, height);
            opened.clear_focus();
            opened.settle();
            let ring = with.difference(&opened.headless.picture(width, height));
            if by_key {
                assert_ring_whole(ring, opened.control(&focused).edges, &what);
            } else {
                assert_eq!(ring, None, "{what}");
            }
        }
    }
}

#[test]
fn variable_the_table_does_not_take_is_refused_beside_its_field() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    let add = |name: &str, value: &str| {
        opened
            .headless
            .click(opened.control("Add variable").edges.centre());
        opened
            .headless
            .click(opened.field("Variable name").edges.centre());
        opened.headless.type_text(name);
        opened
            .headless
            .click(opened.field("Variable value").edges.centre());
        opened.headless.type_text(value);
        opened.headless.click(opened.control("Add").edges.centre());
        opened.settle();
    };
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        add("HOME", "/tmp");
        assert_eq!(opened.events(), []);
        let refusal = opened.text(REFUSED_NAME);
        let field = opened.field("Variable name").edges;
        assert!(
            refusal.edges.top >= field.bottom && refusal.edges.top - field.bottom < 30.0,
            "{refusal:?} under {field:?}"
        );
        // The box scrolled it into view, wherever the form stood.
        let boxes = crate::common::tree::scroll_boxes(&opened.window);
        assert!(
            boxes.iter().any(|body| body.contains(refusal.edges)),
            "{width}x{height}: {refusal:?} outside {boxes:?}"
        );
        opened.assert_tidy_in_view(&format!("refused at {width}x{height}"));
        // Escape closes the form and stays on the page.
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), []);
        assert!(!opened.words().iter().any(|text| text == REFUSED_NAME));
        assert!(
            opened
                .nodes()
                .iter()
                .all(|node| node.name != "Variable name")
        );
    }

    // Without a name nothing happens; spaces around the name and value go.
    add("  ", "1");
    assert_eq!(opened.events(), []);
    opened.field("Variable name");
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text.contains("isn't on the allowed list.")),
        "{:?}",
        opened.words()
    );
    opened.headless.press(Key::Escape);
    add(" LARP_HDR ", " 0 ");
    assert_eq!(
        opened.events(),
        [Event::AddVariable(Variable {
            name: "LARP_HDR".into(),
            value: "0".into(),
        })]
    );

    add("LARP_HDR", "7");
    assert_eq!(opened.events(), []);
    opened.text(FAULT);
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());

    add("LARP_HDR", "1");
    assert_eq!(
        opened.events(),
        [Event::AddVariable(Variable {
            name: "LARP_HDR".into(),
            value: "1".into(),
        })]
    );
}

#[test]
fn editor_only_names_and_the_default_sentinel_are_refused_by_the_variable_form() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    let add = |name: &str, value: &str| {
        opened
            .headless
            .click(opened.control("Add variable").edges.centre());
        opened
            .headless
            .click(opened.field("Variable name").edges.centre());
        opened.headless.type_text(name);
        opened
            .headless
            .click(opened.field("Variable value").edges.centre());
        opened.headless.type_text(value);
        opened.headless.click(opened.control("Add").edges.centre());
        opened.settle();
    };
    add("gamma", "15");
    assert_eq!(opened.events(), []);
    opened
        .text("gamma isn't on the allowed list. Unlisted settings in Settings, Proton lifts that.");
    opened.headless.press(Key::Escape);

    add("gamma", "31");
    assert_eq!(opened.events(), []);
    opened
        .text("gamma isn't on the allowed list. Unlisted settings in Settings, Proton lifts that.");
    opened.headless.press(Key::Escape);

    add("LARP_HDR", "default");
    assert_eq!(opened.events(), []);
    opened.text(FAULT);
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());

    add("PROTON_LOG", "default");
    assert_eq!(
        opened.events(),
        [Event::AddVariable(Variable {
            name: "PROTON_LOG".into(),
            value: "default".into(),
        })]
    );
}

#[test]
fn refusal_goes_once_its_field_changes() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    let refusals = || {
        opened
            .words()
            .into_iter()
            .filter(|text| text.contains("isn't on the allowed list.") || text == FAULT)
            .collect::<Vec<_>>()
    };
    let type_in = |field: &str, text: &str| {
        opened.headless.click(opened.field(field).edges.centre());
        opened.headless.type_text(text);
    };
    let erase = |field: &str, letters: usize| {
        opened.headless.click(opened.field(field).edges.centre());
        for _ in 0..letters {
            opened.headless.press(Key::Backspace);
        }
    };
    let add = || {
        opened.headless.click(opened.control("Add").edges.centre());
        opened.settle();
    };
    opened
        .headless
        .click(opened.control("Add variable").edges.centre());
    type_in("Variable name", "HOME");
    type_in("Variable value", "7");
    add();
    assert_eq!(refusals(), [REFUSED_NAME]);

    // The table judges the pair: a change to either field takes the refusal away.
    erase("Variable value", 1);
    assert_eq!(refusals(), Vec::<String>::new());
    type_in("Variable value", "7");
    add();
    assert_eq!(refusals(), [REFUSED_NAME]);

    // The name emptied: its refusal goes, and an empty name adds nothing.
    erase("Variable name", 4);
    assert_eq!(opened.field("Variable name").value, "");
    assert_eq!(refusals(), Vec::<String>::new());
    add();
    assert_eq!(refusals(), Vec::<String>::new());
    assert_eq!(opened.events(), []);

    // A name the table holds with a value it refuses: a change to the name, or to the value,
    // takes that refusal away too.
    type_in("Variable name", "LARP_HDR");
    add();
    assert_eq!(refusals(), [FAULT]);
    erase("Variable name", 1);
    assert_eq!(refusals(), Vec::<String>::new());
    // Still in the field: a second click there would pick the whole word.
    opened.headless.type_text("R");
    add();
    assert_eq!(refusals(), [FAULT]);
    erase("Variable value", 1);
    assert_eq!(refusals(), Vec::<String>::new());
    type_in("Variable value", "1");
    add();
    assert_eq!(
        opened.events(),
        [Event::AddVariable(Variable {
            name: "LARP_HDR".into(),
            value: "1".into(),
        })]
    );
}

#[test]
fn open_form_and_its_refusal_go_when_the_section_does() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    for away in [
        screens::settings(Section::Folders),
        screens::found(),
        screens::logs(SystemTime::now()),
    ] {
        opened
            .headless
            .click(opened.control("Add variable").edges.centre());
        opened
            .headless
            .click(opened.field("Variable name").edges.centre());
        opened.headless.type_text("HOME");
        opened.headless.click(opened.control("Add").edges.centre());
        opened.settle();
        opened.text(REFUSED_NAME);

        opened.display(&away);
        opened.display(&screens::settings(Section::Proton));
        let what = format!("back from {:?}", away.page);
        assert!(
            opened
                .nodes()
                .iter()
                .all(|node| node.name != "Variable name"),
            "{what}: the form stays"
        );
        opened.headless.scroll((800.0, 400.0), -1000.0);
        assert!(
            !opened.words().iter().any(|text| text == REFUSED_NAME),
            "{what}: the refusal stays"
        );
        opened.assert_tidy_in_view(&what);
        opened.headless.scroll((800.0, 400.0), 1000.0);
    }
}

#[test]
fn screen_reader_finds_role_name_and_state_of_every_settings_control() {
    use AccessibleRole::{Button, RadioButton, Switch};

    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    let told = |node: Node| (node.role, node.name, node.checked, node.enabled);
    // Every row of the list of Settings, Logs last, with the open part's one checked.
    let menu: Vec<_> = sections_menu_first()
        .into_iter()
        .map(|name| (RadioButton, name, Some(name == "Proton"), true))
        .collect();
    let own = [
        (Button, "Reset to recommended", None, true),
        (Button, "Previous Proton version", None, true),
        (Button, "Next Proton version", None, true),
        (Switch, "Raw mouse input", Some(true), true),
        (Switch, "Borderless", Some(false), true),
        (Switch, "HDR", Some(false), true),
        (Switch, "ntsync", Some(true), true),
        (Button, "Open winecfg", None, true),
        (Button, "Reset Windows folder", None, true),
        (Button, "Add variable", None, true),
    ];
    let told: Vec<_> = opened.controls().into_iter().map(told).collect();
    // The rows under these stand out of view.
    assert_eq!(
        told[..menu.len() + own.len()].to_vec(),
        [&menu[..], &own]
            .concat()
            .into_iter()
            .map(|(role, name, checked, enabled)| (role, name.to_owned(), checked, enabled))
            .collect::<Vec<_>>()
    );
}

#[test]
fn screen_reader_finds_every_control_of_every_page_and_question() {
    use AccessibleRole::{Button, RadioButton, Switch};

    let opened = Opened::new(&screens::found(), SIZES[0]);
    let check = |what: &str, wanted: &[&str]| {
        let controls = opened.controls();
        let names: Vec<&str> = controls.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, wanted, "{what}");
        for node in &controls {
            assert!(node.enabled, "{what}: {node:?}");
            let checkable = matches!(node.role, Switch | RadioButton);
            assert_eq!(node.checked.is_some(), checkable, "{what}: {node:?}");
            assert!(
                matches!(node.role, Button | Switch | RadioButton),
                "{what}: {node:?}"
            );
        }
    };
    for section in TABS {
        opened.display(&tab(section, true));
        let names = [&sections_menu_first()[..], &controls_after_menu(section)].concat();
        // A box shows as many of them as it has room for.
        let shown = opened.controls().len().min(names.len());
        assert!(shown > menu().len(), "{section:?}");
        check(&format!("{section:?}"), &names[..shown]);
    }
    opened.display(&screens::settings(Section::Safety));
    let advanced = screens::settings(Section::Safety);
    assert_eq!(
        opened
            .controls()
            .iter()
            .find(|node| node.name == "Sandbox")
            .and_then(|node| node.checked),
        Some(!advanced.more.advanced.sandbox_off)
    );
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    check("sandbox question", &["Keep on", "Turn off"]);
    opened.headless.press(Key::Escape);
    opened.display(&screens::settings(Section::Proton));
    opened
        .headless
        .click(opened.control("Reset Windows folder").edges.centre());
    check("reset question", &["Keep", "Reset"]);
    opened.headless.press(Key::Escape);
    let logs_page = screens::logs(std::time::SystemTime::now());
    let logs_names = [
        screens::row_name(
            &logs_page.logs.games[0],
            "2 minutes ago - Crashed",
            "larp v1.3.0 - High - 14 min",
        ),
        screens::row_name(
            &logs_page.logs.games[1],
            "3 hours ago - Stopped",
            "larp v1.3.0 - Balanced - 22 min",
        ),
        screens::row_name(
            &logs_page.logs.games[2],
            "2 days ago - Stopped",
            "larp v1.3.0 - High - 50 min",
        ),
    ];
    let mut logs: Vec<&str> = sections_menu_first();
    logs.extend(logs_names.iter().map(String::as_str));
    logs.extend(["Show the log", "Show the report"]);
    opened.display(&logs_page);
    check("Logs", &logs);
    let saves = Screen {
        page: Page::Saves,
        ..screens::found()
    };
    opened.display(&saves);
    let switch = opened.control("Back up after each game");
    assert_eq!(
        (switch.role, switch.checked, switch.enabled),
        (Switch, Some(true), true)
    );
    opened.invoke(&switch.name);
    assert_eq!(
        opened.events(),
        [sixstar::ui::Event::Saves(
            0,
            sixstar::ui::SaveAction::Automatic(false)
        )]
    );
}

#[test]
fn every_settings_text_stands_out_from_what_is_behind_it() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let mut off = screens::settings(Section::Safety);
    off.more.advanced.sandbox_off = true;
    // Each tab, changed and as recommended, the red line over them, and both questions.
    let questions = [
        (Section::Safety, "Sandbox"),
        (Section::Proton, "Reset Windows folder"),
    ]
    .map(|(section, asking)| (screens::settings(section), Some(asking)));
    let recommended = TABS.map(|section| (tab(section, false), None));
    let shown = TABS
        .map(|section| (tab(section, true), None))
        .into_iter()
        .chain(recommended)
        .chain([(off, None)])
        .chain(questions);
    for (screen, asking) in shown {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            if let Some(asking) = asking {
                opened.headless.click(opened.control(asking).edges.centre());
            }
            opened.headless.point_at((1.0, 1.0));
            let picture = opened.headless.picture(width, height);
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(
                    contrast >= 4.5,
                    "{:?} asking {asking:?} at {width}x{height}: {contrast:.2} for {text:?}",
                    screen.page
                );
            }
            if asking.is_some() {
                opened.headless.press(Key::Escape);
            }
        }
    }
}

pub(crate) fn long_folders() -> Screen {
    let long = format!("/mnt/{}/games", "\u{e9}t\u{e9}".repeat(130));
    let mut screen = screens::settings(Section::Folders);
    screen.more.folders.data_folder = Some(long.clone().into());
    screen.more.folders.data_folder_problem = Some(
        "No permission to write to the data folder. Choose a different one in Settings.".into(),
    );
    screen.more.folders.extra[0].path = long.into();
    screen.more.folders.extra[0].problem = Some("/mnt/x not found.".into());
    screen
}

#[test]
fn long_values_break_no_layout() {
    let screen = long_folders();
    // The longest value the table of settings has, a long name of an installed Proton, and the
    // Graphics page with its long option labels.
    let mut graphics = screens::settings(Section::Graphics);
    if let Some(row) = graphics
        .more
        .graphics
        .rows
        .iter_mut()
        .find(|row| row.name == "LARP_UPSCALER")
    {
        row.value = "ultra performance".into();
        row.choices.push("ultra performance".into());
        row.chosen = row.choices.len() - 1;
    }
    let mut proton = screens::settings(Section::Proton);
    proton.more.proton.builds[1].name = "GE-Proton11-17-custom".to_owned();
    let opened = Opened::new(&screen, SIZES[0]);
    for screen in [screen, graphics, proton] {
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.assert_tidy_in_view(&format!("{:?} at {width}x{height}", screen.page));
        }
    }
}

#[test]
fn long_name_of_a_version_breaks_no_layout() {
    // An installed Proton build whose folder's name is 200 characters long.
    let long: String = "GE-Proton11-17-custom-build-"
        .repeat(8)
        .chars()
        .take(200)
        .collect();
    let mut screen = screens::settings(Section::Updates);
    screen.more.updates.proton = Some(long.clone());
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        // It ends in dots before the row's glyph, and a screen reader says all of it.
        opened.assert_tidy_in_view_cutting(&what, |text| text.text == long);
        let glyph = opened
            .nodes()
            .into_iter()
            .find(|node| node.name.starts_with("Proton: "))
            .expect("how the version stands");
        let version = opened.text(&long).edges;
        assert!(
            version.right <= glyph.edges.left,
            "{what}: {version:?} runs into {glyph:?}"
        );
    }
}

#[test]
fn long_section_scrolls_and_keeps_the_keyboard_in_view() {
    let mut screen = screens::settings(Section::Proton);
    screen.more.proton.variables = (0..12)
        .map(|index| VariableRow {
            name: format!("LARP_GUARD_HOT_{index}"),
            value: "1".into(),
            line: String::new(),
            dimmed: false,
        })
        .collect();
    let opened = Opened::new(&screen, SIZES[1]);
    let boxes = crate::common::tree::scroll_boxes(&opened.window);
    let [body] = boxes[..] else {
        panic!("one scrolling box: {boxes:?}");
    };
    // Tab reaches controls the box does not show yet, and the box brings each into view.
    let tab_to = |name: &str| {
        for _ in 0..60 {
            opened.headless.press(Key::Tab);
            opened.settle();
            if opened.focused().as_deref() == Some(name) {
                return;
            }
        }
        panic!("Tab never reaches {name}");
    };
    opened.clear_focus();
    // Each with its ring: what the box cuts off is not drawn.
    for name in [
        "Unlisted settings",
        "Remove LARP_GUARD_HOT_0",
        "Previous Proton version",
    ] {
        tab_to(name);
        // The ring of a switch goes around its box, not around the row it takes. It ends 5 pixels
        // off that, as off an arrow; a glyph button has it inside its own area.
        let ringed = ring_target(&opened, name);
        let reach = if name.starts_with("Remove ") {
            0.0
        } else {
            5.0
        };
        let ring = Edges {
            left: ringed.left - reach,
            top: ringed.top - reach,
            right: ringed.right + reach,
            bottom: ringed.bottom + reach,
        };
        assert!(
            body.contains(ring),
            "{name}: ring {ring:?} outside {body:?}"
        );
    }

    // The wheel moves what is below into view.
    let shown = |text: &str| opened.words().iter().any(|word| word == text);
    assert!(!shown("LARP_GUARD_HOT_9"));
    opened.headless.scroll(body.centre(), -400.0);
    assert!(shown("LARP_GUARD_HOT_9"));
    assert!(!shown("Version"));

    // The page opened again starts at its top.
    opened.display(&screens::found());
    opened.display(&screen);
    assert!(shown("Version"));
    opened.headless.scroll(body.centre(), -400.0);
    assert!(!shown("Version"));

    // Another tab as long, and this one again, start at their top.
    let mut folders = Screen {
        page: Page::Settings(Section::Storage),
        ..screen.clone()
    };
    folders.more.folders.extra = (0..12)
        .map(|index| sixstar::ui::ExtraFolder {
            path: format!("/mnt/folder-{index}").into(),
            writable: false,
            problem: None,
        })
        .collect();
    opened.display(&folders);
    assert!(shown("Data folder"));
    opened.display(&screen);
    assert!(shown("Version"));
}

#[test]
fn page_change_ends_in_the_same_picture_with_less_motion() {
    use i_slint_core::{MotionPreference, context};

    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    let ended = opened.headless.picture(width, height);
    opened.display(&screens::found());
    opened.headless.picture(width, height);
    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    opened.window.display(&screens::settings(Section::Proton));
    assert_eq!(
        opened.headless.picture(width, height).difference(&ended),
        None
    );
}

const D11: &str = "Couldn't save changes.";

#[test]
fn a_change_that_was_not_saved_says_so_beside_its_control_on_its_page() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    // Each control, its section and the words that stand right before the sentence.
    for (spot, section, before) in [
        (Spot::ProtonVersion, Section::Proton, "Version"),
        (
            Spot::Switch(ProtonSwitch::RawInput),
            Section::Proton,
            "Raw mouse input",
        ),
        (
            Spot::Switch(ProtonSwitch::Ntsync),
            Section::Proton,
            "ntsync",
        ),
        (Spot::Variables, Section::Proton, "VARIABLES"),
        (Spot::ExtraFolders, Section::Folders, "EXTRA FOLDERS"),
        (Spot::Writable(1), Section::Folders, "/mnt/music"),
        (Spot::DailyCheck, Section::Updates, "Check daily"),
        (Spot::Sandbox, Section::Safety, "Sandbox"),
        // The last words of the tab's title, beside its reset button.
        (
            Spot::Recommended(Section::Updates),
            Section::Updates,
            "Checked 2 hours ago",
        ),
        (
            Spot::Recommended(Section::Safety),
            Section::Safety,
            "SAFETY",
        ),
    ] {
        let mut screen = screens::settings(section);
        screen.more.unsaved = Some(spot);
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.settle();
            scroll_to(&opened, D11);
            let words = opened.words();
            let at: Vec<usize> = (0..words.len()).filter(|&at| words[at] == D11).collect();
            assert_eq!(
                at.iter()
                    .map(|&at| words[at - 1].as_str())
                    .collect::<Vec<_>>(),
                [before],
                "{spot:?} at {width}x{height}: {words:?}"
            );
            opened.assert_tidy_in_view(&format!("{spot:?} at {width}x{height}"));
            let picture = opened.headless.picture(width, height);
            let name = format!("{spot:?}").replace(['(', ')'], "-");
            picture.write(&pictures().join(format!("unsaved-{name}-{width}x{height}.ppm")));
            let line = opened.text(D11);
            let contrast = lowest_contrast(&opened, &picture, std::slice::from_ref(&line), 0);
            assert!(
                contrast >= 4.5,
                "{spot:?} at {width}x{height}: {contrast:.2}"
            );
        }
    }
    // Another section's control says nothing here.
    let mut screen = screens::settings(Section::Proton);
    screen.more.unsaved = Some(Spot::Recommended(Section::Updates));
    opened.display(&screen);
    assert!(!opened.words().iter().any(|word| word == D11));
}

#[test]
fn folders_with_a_refused_extra_folder_and_the_proton_picker_with_an_older_build() {
    const B4: &str = "/mnt/films not found.";
    const P1: &str =
        "GE-Proton 10-4 needs an unsupported older runtime. Pick GE-Proton 11 or newer.";
    let dir = pictures();
    let mut folders = screens::settings(Section::Folders);
    folders.more.folders.extra.push(sixstar::ui::ExtraFolder {
        path: "/mnt/films".into(),
        writable: false,
        problem: Some(B4.into()),
    });
    let build = |name: &str, refused: Option<&str>| ProtonBuild {
        name: name.into(),
        refused: refused.map(String::from),
        untested: false,
    };
    let mut installed = screens::settings(Section::Proton);
    installed.more.proton.builds = vec![
        build("GE-Proton11-17", None),
        build("GE-Proton11-20", None),
        build("GE-Proton10-4", Some(P1)),
    ];
    installed.more.proton.chosen = 1;
    let mut older = installed.clone();
    older.more.proton.chosen = 2;
    let opened = Opened::new(&folders, SIZES[0]);
    for (name, screen, value, sentence) in [
        ("folders-refused", &folders, "/mnt/films", Some(B4)),
        ("proton-installed", &installed, "GE-Proton11-20", None),
        ("proton-older", &older, "GE-Proton10-4", Some(P1)),
    ] {
        opened.display(screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.settle();
            scroll_to(&opened, sentence.unwrap_or(value));
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{name}-{width}x{height}.ppm")));
            let what = format!("{name} at {width}x{height}");
            let words = opened.words();
            let at = words
                .iter()
                .position(|word| word == value)
                .unwrap_or_else(|| panic!("{what}: no {value} in {words:?}"));
            // The sentence stands in the row of the value it is about.
            if let Some(sentence) = sentence {
                let row = &words[at.saturating_sub(2)..words.len().min(at + 3)];
                assert!(row.iter().any(|word| word == sentence), "{what}: {words:?}");
            }
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                if text.is_clipped {
                    continue;
                }
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
            }
            opened.assert_tidy_in_view(&what);
        }
    }
}

/// Where a value comes from is a glyph right behind the option's name, which a screen reader
/// reads; a default has none.
#[test]
fn a_graphics_row_shows_its_source_behind_its_name() {
    let opened = Opened::new(&screens::settings(Section::Graphics), SIZES[0]);
    let first = screens::settings(Section::Graphics);
    let index = first
        .more
        .graphics
        .rows
        .iter()
        .position(|row| {
            row.kind == sixstar::ui::GraphicsKind::Option && row.source == Some(Source::Larp)
        })
        .expect("a row from the preset");
    for (source, name) in [
        (Source::Larp, Some("Recommended by larp")),
        (Source::Measured, Some("Measured by SixStar")),
        (Source::Person, Some("Changed by you")),
        (Source::Own, Some("From your preset")),
        (Source::Sixstar, None),
        (Source::Default, None),
        (Source::LarpMenu, None),
    ] {
        let mut screen = screens::settings(Section::Graphics);
        let label = screen.more.graphics.rows[index].label.clone();
        screen.more.graphics.rows[index].source = Some(source);
        opened.display(&screen);
        let label = opened.text(&label).edges;
        let behind: Vec<String> = opened
            .nodes()
            .into_iter()
            .filter(|node| {
                node.role == AccessibleRole::Image
                    && node.edges.left >= label.right
                    && node.edges.left <= label.right + 12.0
                    && node.edges.top < label.bottom
                    && node.edges.bottom > label.top
            })
            .map(|node| node.name)
            .collect();
        assert_eq!(behind, Vec::from_iter(name), "{source:?}");
    }
}

/// A tip's words as a person reads them: the marks that give a path its line breaks take no room.
fn plain(text: &str) -> String {
    text.replace(['\u{200b}', '\u{2060}'], "")
        .replace('\u{a0}', " ")
}

/// A switch row's tip stands beside its name, inside its row, the same at its words and at its
/// box.
#[test]
fn a_switch_rows_tip_stands_beside_its_name() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        for name in ["Raw mouse input", "Borderless"] {
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let row = opened.control(name).edges;
            let label = opened.text(name);
            let box_centre = crate::finished::switch_box(&opened, name).centre();
            opened.headless.point_at(label.ink.centre());
            opened.settle();
            let at_words = opened.tip().expect("the row's tip at its words");
            opened.headless.point_at(box_centre);
            opened.settle();
            let at_box = opened.tip().expect("the row's tip at its box");
            assert_eq!(
                at_words, at_box,
                "{what}: {name} answers at two points differently"
            );
            assert!(
                at_words.left >= label.ink.right
                    && at_words.right <= row.right
                    && (at_words.centre().1 - label.ink.centre().1).abs() <= 1.5,
                "{what}: {name}: {at_words:?} beside {:?} in {row:?}",
                label.ink
            );
        }
    }
}

/// A build's name keeps its room in the Updates row and the version gives way.
#[test]
fn a_builds_name_keeps_its_room_and_the_version_gives_way() {
    let mut screen = screens::settings(Section::Updates);
    screen.builds.cards = vec![BuildCard {
        id: BuildRef::Id("vodka".into()),
        name: "Vodka Continued".into(),
        line: String::new(),
        source: BuildSource::Maker,
        version: Some("vodka-continued-1.1.1".into()),
        installed: true,
        offer: None,
        ask_first: false,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }];
    screen.builds.consents = vec![String::new()];
    screen.more.updates.current_builds = vec![BuildRef::Id("vodka".into())];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        let name = opened.text("Vodka Continued");
        let version = opened.text("vodka-continued-1.1.1");
        assert!(!name.is_cut, "{what}: the build's name is cut: {name:?}");
        assert!(!version.is_cut, "{what}: the version is cut: {version:?}");
        assert!(
            name.edges.right <= version.edges.left,
            "{what}: {name:?} runs into {version:?}"
        );
        let glyph = opened
            .nodes()
            .into_iter()
            .find(|node| node.name.starts_with("Vodka Continued: "))
            .expect("the row's state glyph");
        assert!(
            version.edges.right <= glyph.edges.left,
            "{what}: {version:?} runs into the glyph"
        );
    }
}

/// A long extra folder path breaks after its slashes.
#[test]
fn a_long_extra_folder_path_breaks_after_its_slashes() {
    let path = "/run/media/someone/a-drive-with-a-long-name/games/launchers/sixstar/data-folder";
    let mut screen = screens::settings(Section::Storage);
    screen.more.folders.extra[0].path = path.into();
    let opened = Opened::new(&screen, SIZES[1]);
    let drawn = opened
        .texts()
        .into_iter()
        .find(|text| plain(&text.text) == path)
        .unwrap_or_else(|| panic!("no path in {:?}", opened.words()));
    assert!(
        drawn.text.contains("/\u{200b}"),
        "no break after a slash: {:?}",
        drawn.text
    );
    assert!(
        opened
            .nodes()
            .iter()
            .any(|node| node.role == AccessibleRole::Text && node.name == path),
        "a screen reader reads the path with its break marks"
    );
    opened.assert_tidy_in_view("long extra folder");
}

/// A long variable value breaks after its commas.
#[test]
fn a_long_variable_value_breaks_after_its_commas() {
    let value =
        "full,msaa,bindings,samplers,trim,memory,gpu,gpu_load,version,api,compiler,fps,frametimes";
    let mut screen = screens::settings(Section::Proton);
    screen.more.proton.variables = vec![VariableRow {
        name: "DXVK_HUD".into(),
        value: value.into(),
        line: String::new(),
        dimmed: false,
    }];
    let opened = Opened::new(&screen, SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.settle();
        let drawn = opened
            .texts()
            .into_iter()
            .find(|text| plain(&text.text).contains("full,msaa"))
            .unwrap_or_else(|| panic!("{what}: no value in {:?}", opened.words()));
        assert!(
            drawn.text.contains(",\u{200b}"),
            "{what}: the value does not break after a comma: {:?}",
            drawn.text
        );
        assert!(!drawn.is_cut, "{what}: the value is cut: {drawn:?}");
    }
    // A screen reader reads the value itself, without marks for the breaks.
    let names: Vec<String> = opened
        .nodes()
        .into_iter()
        .filter(|node| node.role == AccessibleRole::Text)
        .map(|node| node.name)
        .collect();
    assert!(
        names.iter().any(|name| name == value),
        "no text node reads the value without marks: {names:?}"
    );
    assert!(
        names.iter().all(|name| !name.contains('\u{200b}')),
        "a text node carries a break mark: {names:?}"
    );
}

/// T4: Tab to OPEN or RESET of a Proton row shows that row's tip at once, where the pointer
/// shows it, and the button's accessible description is that tip too.
#[test]
fn the_keyboard_reaches_the_proton_buttons_with_their_rows_tip() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    for (name, tip_words) in [
        ("Open winecfg", "Opens winecfg, where Wine keeps them."),
        (
            "Reset Windows folder",
            "RESET makes it anew when the game stops starting. Saves stay.",
        ),
    ] {
        let what = name;
        opened.display(&screens::settings(Section::Proton));
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let button = opened.control(name);
        assert_eq!(
            button.description, tip_words,
            "{what}: the button's accessible description is not its row's tip"
        );
        opened.headless.point_at(button.edges.centre());
        opened.settle();
        let pointer = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip under the pointer"));
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        opened.tab_to(name);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some(name), "{what}");
        let keyboard = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on the keyboard's arrival"));
        assert_eq!(
            keyboard, pointer,
            "{what}: the keyboard's tip stands elsewhere than the pointer's"
        );
        let said: String = opened.words().pop().expect("the tip's words");
        assert_eq!(
            said.split_whitespace().collect::<Vec<_>>().join(" "),
            tip_words,
            "{what}: the tip's words"
        );
    }
}

/// T3: a press into a box to type in puts the tip of its row or field away, as with every press.
#[test]
fn a_press_into_a_box_puts_the_tip_of_its_row_or_field_away() {
    let folders = screens::settings(Section::Folders);
    let mut typing = folders.clone();
    typing.more.folders.typing = Some((
        FolderBox::Data,
        "No window to choose in opened. Type the path.".to_owned(),
    ));
    let opened = Opened::new(&screens::settings(Section::Folders), SIZES[0]);
    for (what, screen, field, tip_text) in [
        (
            "a custom setting's value box",
            crate::tour::own_settings(),
            "Value of bloom_scale",
            "In larp's Picture settings.",
        ),
        (
            "the data folder box while typing",
            typing,
            "Data folder",
            "Builds, saves and caches go here.",
        ),
    ] {
        let custom = what.starts_with("a custom");
        if custom {
            opened.display(&screen);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            let body = |opened: &Opened| {
                crate::common::tree::scroll_boxes(&opened.window)
                    .into_iter()
                    .max_by(|one, other| {
                        (one.right - one.left).total_cmp(&(other.right - other.left))
                    })
                    .expect("the tab's box")
            };
            for _ in 0..120 {
                if opened
                    .nodes()
                    .iter()
                    .any(|node| node.role == AccessibleRole::TextInput && node.name == field)
                {
                    break;
                }
                opened.headless.scroll(body(&opened).centre(), -250.0);
            }
        } else {
            // Open the box as a person does: press the field, then the launcher shows the box.
            opened.display(&folders);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            opened.settle();
            opened
                .headless
                .click(opened.control("Change data folder").edges.centre());
            assert_eq!(
                opened.events(),
                [Event::ChooseDataFolder],
                "{what}: the field was not pressed"
            );
            opened.display(&screen);
            assert_eq!(
                opened.focused().as_deref(),
                Some("Data folder"),
                "{what}: the box did not take the typing"
            );
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
        }
        let box_ = opened.field(field).edges;
        opened.headless.point_at(box_.centre());
        opened.settle();
        opened.saying(tip_text);
        opened.headless.click(box_.centre());
        opened.settle();
        assert_eq!(opened.tip(), None, "{what}: the tip stayed after the press");
    }
}

/// T19a: a tip whose part a scroll leaves out of its box is gone like one whose pointer left: the
/// first Escape goes to the page though the pointer still stands where the part stood.
#[test]
fn a_tip_scrolled_out_of_its_box_lets_escape_leave_the_page() {
    let mut screen = screens::settings(Section::Storage);
    for index in 0..16 {
        screen.storage.parts[0].builds.push(StorageBuild {
            name: format!("Build {index}"),
            bytes: 1_000_000,
        });
    }
    screen.more.folders.typing = Some((
        FolderBox::Extra,
        "No window to choose in opened. Type the path.".to_owned(),
    ));
    let (width, height) = SIZES[1];
    let opened = Opened::new(&screen, SIZES[1]);
    opened.display(&screen);
    opened.headless.resize(width, height);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let body = crate::common::tree::scroll_boxes(&opened.window)
        .into_iter()
        .max_by(|one, other| (one.right - one.left).total_cmp(&(other.right - other.left)))
        .expect("the tab's box");
    // The pointer rests on the data folder box's tip at the top of the tab.
    let data = opened.control("Change data folder").edges;
    opened.headless.point_at(data.centre());
    opened.headless.advance(Duration::from_millis(450));
    assert!(
        opened.tip().is_some(),
        "no tip under the pointer on the data folder"
    );
    // The keyboard goes to the extra folder box far below, which the tab scrolls into view.
    opened.clear_focus();
    opened.tab_to("Choose folder");
    opened.settle();
    assert_eq!(opened.focused().as_deref(), Some("Choose folder"));
    let entry = opened.control("Choose folder").edges;
    assert!(
        body.contains(entry),
        "the extra folder box did not come into view: {entry:?} in {body:?}"
    );
    assert!(
        opened
            .nodes()
            .iter()
            .all(|node| node.name != "Change data folder"),
        "the data folder control stayed in view: {data:?} in {body:?}"
    );
    assert_eq!(
        opened.tip(),
        None,
        "a tip shows though its part left the box"
    );
    // The walk through the page may have closed the box; only the Escape after it counts.
    opened.events();
    opened.headless.press(Key::Escape);
    assert_eq!(
        opened.events(),
        [Event::Back],
        "the first Escape went to the tip that is not on the screen"
    );
}

/// The writable toggle shows a ground under the pointer while it is on, as a glyph button does.
#[test]
fn the_writable_toggle_shows_a_ground_under_the_pointer_when_on() {
    let opened = Opened::new(&screens::settings(Section::Storage), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let resting = opened.headless.picture(width, height);
        let toggle = opened.control("Writable: /mnt/games/screenshots").edges;
        opened.headless.point_at(toggle.centre());
        opened.settle();
        let hovered = opened.headless.picture(width, height);
        let x = (toggle.left + 2.0) as usize;
        let y = (toggle.top + 16.0) as usize;
        assert_ne!(
            resting.pixel(x, y),
            hovered.pixel(x, y),
            "{what}: no ground under the writable toggle while it is on"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

/// T14: a switch that is on answers the pointer as plainly as one that is off.
#[test]
fn a_switch_that_is_on_answers_the_pointer_as_plainly_as_one_that_is_off() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    for (width, height) in SIZES {
        let what = format!("{width}x{height}");
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let resting = opened.headless.picture(width, height);
        let mut changed = [0usize; 2];
        for (at, name) in ["Raw mouse input", "Borderless"].into_iter().enumerate() {
            let box_ = crate::finished::switch_box(&opened, name);
            opened.headless.point_at(box_.centre());
            opened.settle();
            let hovered = opened.headless.picture(width, height);
            for y in (box_.top as usize)..(box_.bottom as usize) {
                for x in (box_.left as usize)..(box_.right as usize) {
                    if resting.pixel(x, y) != hovered.pixel(x, y) {
                        changed[at] += 1;
                    }
                }
            }
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
        }
        assert!(
            changed[0] >= changed[1].max(1) / 2,
            "{what}: the on switch answers with {changed:?} pixels, the off one with {}",
            changed[1]
        );
    }
}
