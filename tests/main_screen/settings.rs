use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use i_slint_core::items::AccessibleRole;
use sixstar::ui::{
    Event, Page, ProtonBuild, ProtonSwitch, Screen, Section, Source, Spot, Variable,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::common::tree::{Edges, Node};
use crate::look::lowest_contrast;
use crate::opened::Opened;

/// What stands before a part's own words: the rail with the launcher's version, the title, and
/// the list of Settings with its three groups.
const HEAD: [&str; 24] = [
    "SIXSTAR",
    "Launcher 0.1.0",
    "Play",
    "Builds",
    "Mods",
    "Saves",
    "Settings",
    "SETTINGS",
    "GAME",
    "Graphics",
    "Proton",
    "Folders",
    "Updates",
    "Sources",
    "Advanced",
    "Storage",
    "WINDOW",
    "Key bindings",
    "Release notes",
    "Add to Steam",
    "Interface size",
    "Start maximized",
    "LOGS",
    "Logs",
];
/// The parts whose values the engine holds today, with their Back to recommended.
const BUILT: [Section; 4] = [
    Section::Proton,
    Section::Folders,
    Section::Updates,
    Section::Advanced,
];
const SANDBOX_OFF: &str = "The sandbox is off: the game can read and change all your files.";
const ASK_SANDBOX_OFF: &str = "Turn the sandbox off? The game can then read and change all your \
                               files and reach the programs you run.";
const REAL_SOUND_SERVER_LINE: &str =
    "The game uses your desktop's sound server in place of the sandbox's own.";
const ASK_REAL_SOUND_SERVER: &str = "Turn on the real sound server? The game can then record from \
                                     your microphone and see your audio devices.";
const ASK_RESET: &str =
    "Reset the game's Windows folder? Your saves, game settings and shader caches stay.";
const REFUSED_NAME: &str = "The game may not get the variable HOME. Remove it on the Proton page.";
const FAULT: &str = "Sixstar ran into a fault of its own, so the game wasn't started. Open Logs, \
                     and send the report from there.";

/// A control's name and what it reports.
type Reports = Vec<(&'static str, Event)>;

/// The rows of the list of Settings, top to bottom, with what each asks for: every part, then
/// Logs.
fn menu() -> Reports {
    Section::ALL
        .map(|section| (name(section), Event::ShowSection(section)))
        .into_iter()
        .chain([("Logs", Event::OpenLogs)])
        .collect()
}

/// Each section's words after the list, and the controls in it, in reading order.
fn sections() -> [(Section, Vec<&'static str>, Reports); 4] {
    let menu = menu();
    let with = |own: &[(&'static str, Event)]| [&menu[..], own].concat();
    [
        (
            Section::Proton,
            vec![
                "PROTON",
                "Proton version",
                "9.0",
                "Wayland driver: raw mouse input",
                "Wayland driver: no window frame",
                "HDR",
                "ntsync",
                "Windows settings",
                "OPEN WINECFG",
                "Reset Windows folder but keep saves",
                "Your saves stay.",
                "RESET",
                "Extra variables",
                "None set.",
                "ADD VARIABLE",
                "BACK TO RECOMMENDED",
            ],
            with(&[
                ("Previous Proton version", Event::PickProton(0)),
                ("Next Proton version", Event::PickProton(2)),
                (
                    "Wayland driver: raw mouse input",
                    Event::ProtonSwitch(ProtonSwitch::RawInput, false),
                ),
                (
                    "Wayland driver: no window frame",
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
                ("Back to recommended", Event::Recommended(Section::Proton)),
            ]),
        ),
        (
            Section::Folders,
            vec![
                "FOLDERS",
                "Data folder",
                "/mnt/games/sixstar",
                "CHANGE",
                "Extra folders",
                "ADD FOLDER",
                "/mnt/games/screenshots",
                "Writable",
                "REMOVE",
                "/mnt/music",
                "Read-only",
                "REMOVE",
                "BACK TO RECOMMENDED",
            ],
            with(&[
                ("Change data folder", Event::ChooseDataFolder),
                ("Add folder", Event::AddExtraFolder),
                (
                    "Writable: /mnt/games/screenshots",
                    Event::ExtraWritable(0, false),
                ),
                ("Remove /mnt/games/screenshots", Event::RemoveExtraFolder(0)),
                ("Writable: /mnt/music", Event::ExtraWritable(1, true)),
                ("Remove /mnt/music", Event::RemoveExtraFolder(1)),
                ("Back to recommended", Event::Recommended(Section::Folders)),
            ]),
        ),
        (
            Section::Updates,
            vec![
                "UPDATES",
                "Sixstar",
                "0.1.0",
                "larp",
                "1.3.0",
                "Proton",
                "9.0",
                "You're up to date. Last checked today at 14:02.",
                "Check for updates",
                "CHECK NOW",
                "Check every day",
                "BACK TO RECOMMENDED",
            ],
            with(&[
                ("Check now", Event::CheckUpdates),
                ("Check every day", Event::DailyCheck(true)),
                ("Back to recommended", Event::Recommended(Section::Updates)),
            ]),
        ),
        (
            Section::Advanced,
            vec![
                "ADVANCED",
                "Sandbox",
                "The game sees only its own folders and the extra folders.",
                "Real sound server",
                REAL_SOUND_SERVER_LINE,
                "PICTURE SETTINGS",
                "LARP_UPSCALER",
                "larp's recommendation",
                "fsr",
                "LARP_FRAME_RATE",
                "Measured by us",
                "60",
                "LARP_SHARPENING",
                "Changed by you",
                "0",
                "BACK TO RECOMMENDED",
            ],
            with(&[
                ("Sandbox", Event::SandboxOff(true)),
                ("Real sound server", Event::RealSoundServer(true)),
                ("Previous LARP_UPSCALER", Event::PickProfileSetting(0, 1)),
                ("Next LARP_UPSCALER", Event::PickProfileSetting(0, 0)),
                ("Previous LARP_FRAME_RATE", Event::PickProfileSetting(1, 1)),
                ("Next LARP_FRAME_RATE", Event::PickProfileSetting(1, 0)),
                ("Previous LARP_SHARPENING", Event::PickProfileSetting(2, 1)),
                ("Next LARP_SHARPENING", Event::PickProfileSetting(2, 1)),
                ("Back to recommended", Event::Recommended(Section::Advanced)),
            ]),
        ),
    ]
}

/// The section's name in the list of Settings.
pub(crate) fn name(section: Section) -> &'static str {
    match section {
        Section::Graphics => "Graphics",
        Section::Proton => "Proton",
        Section::Folders => "Folders",
        Section::Updates => "Updates",
        Section::Sources => "Sources",
        Section::Advanced => "Advanced",
        Section::Storage => "Storage",
        Section::KeyBindings => "Key bindings",
        Section::ReleaseNotes => "Release notes",
        Section::AddToSteam => "Add to Steam",
        Section::InterfaceSize => "Interface size",
        Section::StartMaximized => "Start maximized",
    }
}

/// Whether the section holds other values than the recommended ones, for one of the parts whose
/// values the engine holds today.
fn changed_of(screen: &mut Screen, section: Section) -> &mut bool {
    match section {
        Section::Proton => &mut screen.more.proton.changed,
        Section::Folders => &mut screen.more.folders.changed,
        Section::Updates => &mut screen.more.updates.changed,
        Section::Advanced => &mut screen.more.advanced.changed,
        other => panic!("{other:?} is none of {BUILT:?}"),
    }
}

/// The controls of a section that report at once. The ones that ask first or open a form to fill
/// in are left out; their entries name what they lead to.
fn reporting(controls: Reports) -> Reports {
    controls
        .into_iter()
        .filter(|(name, _)| {
            !matches!(
                *name,
                "Reset Windows folder" | "Add variable" | "Sandbox" | "Real sound server"
            )
        })
        .collect()
}

/// Where the pictures of these pages go.
fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("more-settings");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// Where the pictures go that CI keeps for a person to judge.
fn kept_pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("w13");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

#[test]
fn settings_shows_each_section_beside_its_list_on_plays_ground_at_both_sizes() {
    let dir = pictures();
    let opened = Opened::new(&screens::found(), SIZES[0]);
    // The page's upper right corner, which neither Play nor Settings draws on.
    let corner = |width: u16| (usize::from(width) - 32, 25);
    let on_play = SIZES.map(|(width, height)| {
        let (x, y) = corner(width);
        opened.headless.picture(width, height).pixel(x, y)
    });
    for (section, words, _) in sections() {
        opened.display(&screens::settings(section));
        for ((width, height), ground) in SIZES.into_iter().zip(on_play) {
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{}-{width}x{height}.ppm", name(section))));
            assert_eq!(
                opened.words(),
                [&HEAD[..], &words].concat(),
                "{section:?} at {width}x{height}"
            );
            // Settings stands on the ground Play stands on: the blue page is gone.
            let (x, y) = corner(width);
            assert_eq!(
                picture.pixel(x, y),
                ground,
                "{section:?} at {width}x{height}: not Play's ground"
            );
            let [red, green, blue] = picture.pixel(x, y);
            assert!(
                !(red.abs_diff(0x28) <= 12
                    && green.abs_diff(0x3B) <= 40
                    && blue.abs_diff(0x60) <= 30),
                "{section:?} at {width}x{height}: blue: {red:02X}{green:02X}{blue:02X}"
            );
            opened.assert_tidy_in_view(&format!("{section:?} at {width}x{height}"));
        }
    }
}

#[test]
fn section_shows_the_values_it_is_given() {
    let mut screen = screens::settings(Section::Proton);
    screen.more.proton.chosen = 2;
    screen.more.proton.on = [ProtonSwitch::Hdr].into();
    screen.more.proton.variables = vec![Variable {
        name: "LARP_HDR".into(),
        value: "1".into(),
    }];
    let opened = Opened::new(&screen, SIZES[0]);
    opened.text("GE-Proton 11-17");
    opened.text("LARP_HDR=1");
    let on = |name: &str| opened.control(name).checked;
    assert_eq!(
        [
            "Wayland driver: raw mouse input",
            "Wayland driver: no window frame",
            "HDR",
            "ntsync"
        ]
        .map(on),
        [Some(false), Some(false), Some(true), Some(false)]
    );
    opened
        .headless
        .click(opened.control("Remove LARP_HDR=1").edges.centre());
    assert_eq!(opened.events(), [Event::RemoveVariable(0)]);

    // A build that cannot be used says why.
    screen.more.proton.builds[2] = ProtonBuild {
        name: "GE-Proton 10-4".into(),
        refused: Some(
            "GE-Proton 10-4 needs an older runtime Sixstar doesn't set up. Pick GE-Proton 11 or \
             newer."
                .into(),
        ),
    };
    opened.display(&screen);
    opened.text(
        "GE-Proton 10-4 needs an older runtime Sixstar doesn't set up. Pick GE-Proton 11 or newer.",
    );
    opened.assert_tidy_in_view("refused build");
}

#[test]
fn every_control_reports_its_event_by_click_and_by_keyboard() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (section, _, controls) in sections() {
        let controls = reporting(controls);
        opened.display(&screens::settings(section));
        for (name, event) in &controls {
            opened.headless.click(opened.control(name).edges.centre());
            assert_eq!(
                opened.events(),
                std::slice::from_ref(event),
                "{section:?}: click {name}"
            );
        }
        opened.display(&screens::settings(section));
        opened.clear_focus();
        // After the rail, the list of Settings, then the section's own controls.
        let all = [&sections_menu_first()[..], &controls_after_menu(section)].concat();
        let (first, rest) = all.split_first().expect("the list's first row");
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

/// The names of the rows of the list of Settings, top to bottom.
fn sections_menu_first() -> Vec<&'static str> {
    menu().into_iter().map(|(name, _)| name).collect()
}

/// Every control after the list, the ones that ask first too, in reading order.
fn controls_after_menu(section: Section) -> Vec<&'static str> {
    let (_, _, controls) = sections()
        .into_iter()
        .find(|(of, _, _)| *of == section)
        .unwrap_or_else(|| panic!("{section:?} is none of {BUILT:?}"));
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
    // On Logs the starts follow the list of Settings.
    let logs = [
        &sections_menu_first()[..],
        &["2 minutes ago", "3 hours ago", "2 days ago"],
    ]
    .concat();
    let pages = BUILT
        .map(|section| {
            let names = [&sections_menu_first()[..], &controls_after_menu(section)].concat();
            (screens::settings(section), names, SIZES[0])
        })
        .into_iter()
        .chain(SIZES.map(|size| (screens::logs(SystemTime::now()), logs.clone(), size)));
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
        for name in names {
            let what = format!("{:?} at {width}x{height}: {name}", screen.page);
            opened.headless.press(Key::Tab);
            opened.settle();
            let with = opened.headless.picture(width, height);
            let drawn =
                assert_ring_whole(with.difference(&without), opened.control(name).edges, &what);
            // The top of a round ring is white in its middle only.
            let (middle, _) = drawn.centre();
            let top: Vec<_> = (middle as usize - 3..=middle as usize + 3)
                .map(|x| with.pixel(x, drawn.top as usize))
                .collect();
            assert!(top.contains(&WHITE), "{what}: {top:?}");
        }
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
    // The ring stands 3 or 4 pixels off the control and is 2 wide; a box around the control cuts
    // off the sides it reaches past.
    let reach = [
        edges.left - drawn.left,
        edges.top - drawn.top,
        drawn.right - edges.right,
        drawn.bottom - edges.bottom,
    ];
    assert!(
        reach.iter().all(|&reach| reach >= 4.0),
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
    for page in [Page::Settings(Section::Advanced), Page::Logs] {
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

#[test]
fn back_to_recommended_is_off_while_the_section_holds_them() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for section in BUILT {
        let mut screen = screens::settings(section);
        for changed in [
            &mut screen.more.proton.changed,
            &mut screen.more.folders.changed,
            &mut screen.more.updates.changed,
            &mut screen.more.advanced.changed,
        ] {
            *changed = false;
        }
        opened.display(&screen);
        let button = opened.control("Back to recommended");
        assert!(!button.enabled, "{section:?}");
        opened.headless.click(button.edges.centre());
        opened.invoke("Back to recommended");
        assert_eq!(opened.events(), [], "{section:?}");
        // Dimmer, but its letters still stand out from the page as the body text does.
        let (width, height) = SIZES[0];
        opened.headless.point_at((1.0, 1.0));
        let picture = opened.headless.picture(width, height);
        let ink = opened.text("BACK TO RECOMMENDED").ink;
        let brightest = (ink.left as usize..ink.right as usize)
            .flat_map(|x| (ink.top as usize..ink.bottom as usize).map(move |y| (x, y)))
            .map(|(x, y)| picture.pixel(x, y)[1])
            .max();
        assert!(brightest >= Some(0xC8), "{section:?}: {brightest:?}");

        let mut changed = screen;
        *changed_of(&mut changed, section) = true;
        opened.display(&changed);
        opened.invoke("Back to recommended");
        assert_eq!(
            opened.events(),
            [Event::Recommended(section)],
            "{section:?}"
        );
    }
}

#[test]
fn back_to_recommended_hands_the_keyboard_to_its_section() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for section in BUILT {
        let changed = screens::settings(section);
        let mut recommended = changed.clone();
        for changed in [
            &mut recommended.more.proton.changed,
            &mut recommended.more.folders.changed,
            &mut recommended.more.updates.changed,
            &mut recommended.more.advanced.changed,
        ] {
            *changed = false;
        }
        for by_key in [true, false] {
            let what = format!("{section:?}, by key: {by_key}");
            opened.display(&changed);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            if by_key {
                opened.tab_to("Back to recommended");
                opened.headless.press(Key::Space);
            } else {
                opened
                    .headless
                    .click(opened.control("Back to recommended").edges.centre());
                opened.headless.point_at((1.0, 1.0));
            }
            assert_eq!(opened.events(), [Event::Recommended(section)], "{what}");
            // The button goes off under the keyboard, which moves to the section's own row.
            opened.display(&recommended);
            assert_eq!(opened.focused().as_deref(), Some(name(section)), "{what}");
            let with = opened.headless.picture(width, height);
            opened.clear_focus();
            opened.settle();
            let ring = with.difference(&opened.headless.picture(width, height));
            if by_key {
                assert_ring_whole(ring, opened.control(name(section)).edges, &what);
            } else {
                assert_eq!(ring, None, "{what}");
            }
        }
    }
}

#[test]
fn sandbox_off_asks_once_with_the_safe_answer_first() {
    let opened = Opened::new(&screens::settings(Section::Advanced), SIZES[0]);
    for (how, answer, events) in [
        ("keep by Space", Key::Space, vec![]),
        ("keep by Escape", Key::Escape, vec![]),
    ] {
        opened
            .headless
            .click(opened.control("Sandbox").edges.centre());
        assert_eq!(opened.events(), [], "{how}: no answer yet");
        opened.text(ASK_SANDBOX_OFF);
        assert_eq!(opened.focused().as_deref(), Some("Keep it on"), "{how}");
        // Nothing behind the question can be used meanwhile.
        opened.headless.press(Key::Tab);
        assert!(
            matches!(
                opened.focused().as_deref(),
                Some("Keep it on" | "Turn it off")
            ),
            "{how}: {:?}",
            opened.focused()
        );
        opened.headless.press(Key::Backtab);
        opened.headless.press(answer);
        assert_eq!(opened.events(), events, "{how}");
        assert!(
            !opened.words().iter().any(|text| text == ASK_SANDBOX_OFF),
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
        .click(opened.control("Turn it off").edges.centre());
    assert_eq!(opened.events(), [Event::SandboxOff(true)]);

    // Turning it back on asks nothing.
    let mut off = screens::settings(Section::Advanced);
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

/// The real sound server stands directly under the sandbox's switch, off at first. Turning it on
/// asks first with Cancel on the keyboard; turning it off asks nothing; while it is on no page
/// carries a line about it. Where the game runs without a sandbox it is not there.
#[test]
fn real_sound_server_asks_before_it_goes_on_and_shows_no_line_while_on() {
    let advanced = screens::settings(Section::Advanced);
    let opened = Opened::new(&advanced, SIZES[0]);
    let (sandbox, real) = (
        opened.control("Sandbox"),
        opened.control("Real sound server"),
    );
    assert_eq!(real.checked, Some(false));
    assert!(
        real.edges.top > sandbox.edges.bottom,
        "{real:?} under {sandbox:?}"
    );
    assert!(
        (real.edges.left - sandbox.edges.left).abs() < 1.0,
        "{real:?} beside {sandbox:?}"
    );
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    let after_sandbox = names
        .iter()
        .position(|name| name == "Sandbox")
        .map(|at| at + 1);
    assert_eq!(
        after_sandbox
            .and_then(|at| names.get(at))
            .map(String::as_str),
        Some("Real sound server")
    );
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        let picture = opened.headless.picture(width, height);
        picture.write(&kept_pictures().join(format!("real-sound-server-off-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&format!("off at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

    for (how, answer) in [
        ("cancel by Space", Key::Space),
        ("cancel by Return", Key::Return),
        ("cancel by Escape", Key::Escape),
    ] {
        opened
            .headless
            .click(opened.control("Real sound server").edges.centre());
        assert_eq!(opened.events(), [], "{how}: no answer yet");
        opened.text(ASK_REAL_SOUND_SERVER);
        assert_eq!(opened.focused().as_deref(), Some("Cancel"), "{how}");
        // Nothing behind the question can be used meanwhile.
        opened.headless.press(Key::Tab);
        assert!(
            matches!(opened.focused().as_deref(), Some("Cancel" | "Turn it on")),
            "{how}: {:?}",
            opened.focused()
        );
        opened.headless.press(Key::Backtab);
        opened.headless.press(answer);
        assert_eq!(opened.events(), [], "{how}");
        assert!(
            !opened
                .words()
                .iter()
                .any(|text| text == ASK_REAL_SOUND_SERVER),
            "{how}: the question stays"
        );
        assert_eq!(
            opened.control("Real sound server").checked,
            Some(false),
            "{how}"
        );
    }
    opened
        .headless
        .click(opened.control("Real sound server").edges.centre());
    opened
        .headless
        .click(opened.control("Cancel").edges.centre());
    assert_eq!(opened.events(), [], "cancel by the pointer");

    opened
        .headless
        .click(opened.control("Real sound server").edges.centre());
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        let picture = opened.headless.picture(width, height);
        picture.write(&kept_pictures().join(format!("ask-real-sound-server-{width}x{height}.ppm")));
        opened.assert_tidy(&format!("question at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened
        .headless
        .click(opened.control("Turn it on").edges.centre());
    assert_eq!(opened.events(), [Event::RealSoundServer(true)]);

    // On: the switch says so, and the page reads as it did.
    let words_off = opened.words();
    let mut on = advanced.clone();
    on.more.advanced.real_sound_server = Some(true);
    opened.display(&on);
    assert_eq!(opened.control("Real sound server").checked, Some(true));
    assert_eq!(opened.words(), words_off);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        let picture = opened.headless.picture(width, height);
        picture.write(&kept_pictures().join(format!("real-sound-server-on-{width}x{height}.ppm")));
        opened.assert_tidy_in_view(&format!("on at {width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);

    // The main screen with it on is drawn as with it off.
    let (width, height) = SIZES[0];
    let unfocused = |screen: &Screen| {
        opened.display(screen);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        (opened.words(), opened.headless.picture(width, height))
    };
    let (main_words, main_picture) = unfocused(&screens::found());
    let mut main_on = screens::found();
    main_on.more.advanced.real_sound_server = Some(true);
    let (words_on, picture_on) = unfocused(&main_on);
    assert_eq!(words_on, main_words);
    assert_eq!(picture_on.difference(&main_picture), None);

    // Turning it off asks nothing.
    opened.display(&on);
    opened
        .headless
        .click(opened.control("Real sound server").edges.centre());
    assert_eq!(opened.events(), [Event::RealSoundServer(false)]);
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == ASK_REAL_SOUND_SERVER)
    );

    // Without a sandbox there is no such option.
    let mut elsewhere = advanced;
    elsewhere.more.advanced.real_sound_server = None;
    opened.display(&elsewhere);
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Real sound server")
    );
    assert!(
        !opened
            .words()
            .iter()
            .any(|text| text == "Real sound server" || text == REAL_SOUND_SERVER_LINE)
    );
    assert_eq!(Screen::default().more.advanced.real_sound_server, None);
}

/// A click on the words of the real sound server's row works its switch, as the main screen's
/// switch rows do, and the row shows the hover the switch shows.
#[test]
fn the_real_sound_server_row_works_from_a_click_on_its_words() {
    let opened = Opened::new(&screens::settings(Section::Advanced), SIZES[0]);
    let (width, height) = SIZES[0];
    let switch = opened.control("Real sound server").edges;
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let resting = opened.headless.picture(width, height);
    opened
        .headless
        .point_at(opened.text(REAL_SOUND_SERVER_LINE).edges.centre());
    opened.settle();
    let pointed = opened.headless.picture(width, height);
    let changed = pointed
        .difference(&resting)
        .expect("a look under the pointer");
    assert!(
        switch.contains(changed),
        "the row's hover shows on its switch: {changed:?} against {switch:?}"
    );

    for (what, area) in [
        ("label", opened.text("Real sound server").edges),
        ("line", opened.text(REAL_SOUND_SERVER_LINE).edges),
    ] {
        opened.headless.point_at((1.0, 1.0));
        opened.headless.click(area.centre());
        opened.text(ASK_REAL_SOUND_SERVER);
        assert_eq!(opened.focused().as_deref(), Some("Cancel"), "{what}");
        opened
            .headless
            .click(opened.control("Cancel").edges.centre());
        opened.settle();
        assert_eq!(opened.events(), [], "{what}");
        assert_eq!(
            opened.control("Real sound server").checked,
            Some(false),
            "{what}"
        );
    }

    // On, a click on the row turns it off and takes the keyboard without a ring, so the next Tab
    // goes on from this switch.
    let mut on = screens::settings(Section::Advanced);
    on.more.advanced.real_sound_server = Some(true);
    opened.display(&on);
    opened.clear_focus();
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let quiet = opened.headless.picture(width, height);
    opened.tab_to("Real sound server");
    opened.headless.press(Key::Tab);
    let next = opened.focused().expect("a control after the switch");
    assert_ne!(next, "Real sound server");
    opened
        .headless
        .click(opened.text(REAL_SOUND_SERVER_LINE).edges.centre());
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert_eq!(opened.events(), [Event::RealSoundServer(false)]);
    assert_eq!(opened.focused().as_deref(), Some("Real sound server"));
    assert_eq!(
        opened.headless.picture(width, height).difference(&quiet),
        None,
        "a ring nobody asked for"
    );
    opened.headless.press(Key::Tab);
    assert_eq!(opened.focused().as_deref(), Some(next.as_str()));
}

#[test]
fn reset_of_the_windows_folder_asks_first_and_names_what_stays() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[1]);
    opened
        .headless
        .click(opened.control("Reset Windows folder").edges.centre());
    assert_eq!(opened.events(), []);
    opened.text(ASK_RESET);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    let (width, height) = SIZES[1];
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("ask-reset-{width}x{height}.ppm")));
    opened.assert_tidy("question");
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), []);
    assert!(!opened.words().iter().any(|text| text == ASK_RESET));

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
        (Section::Advanced, "Sandbox", &[Key::Escape][..], vec![]),
        (
            Section::Advanced,
            "Sandbox",
            &[Key::Tab, Key::Space],
            vec![Event::SandboxOff(true)],
        ),
        (
            Section::Advanced,
            "Real sound server",
            &[Key::Escape],
            vec![],
        ),
        (
            Section::Advanced,
            "Real sound server",
            &[Key::Tab, Key::Space],
            vec![Event::RealSoundServer(true)],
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
            opened.headless.picture(width, height).difference(&without),
            opened.control(asker).edges,
            &what,
        );
        // Escape goes on from there and leaves the page.
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), [Event::Back], "{what}");
    }

    // Answered by the pointer, it is back as after a click: without a ring.
    let without = unfocused(Section::Advanced);
    opened
        .headless
        .click(opened.control("Sandbox").edges.centre());
    opened
        .headless
        .click(opened.control("Keep it on").edges.centre());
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
            opened.headless.picture(width, height).difference(&without),
            opened.control("Add variable").edges,
            &what,
        );
        // Escape goes on from there and leaves the page.
        opened.headless.press(Key::Escape);
        assert_eq!(opened.events(), [Event::Back], "{what}");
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

#[test]
fn removed_row_gives_the_keyboard_to_the_button_that_adds_one() {
    let (width, height) = SIZES[0];
    let mut proton = screens::settings(Section::Proton);
    proton.more.proton.variables = ["LARP_HDR", "LARP_FRAME_RATE"]
        .map(|name| Variable {
            name: name.into(),
            value: "1".into(),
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
            "Remove LARP_HDR=1",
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
            // Escape goes on from there and leaves the page.
            opened.headless.press(Key::Escape);
            assert_eq!(opened.events(), [Event::Back], "{what}");
            let with = opened.headless.picture(width, height);
            opened.clear_focus();
            opened.settle();
            let ring = with.difference(&opened.headless.picture(width, height));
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
    let mut older = screens::logs(SystemTime::now());
    older.logs.chosen = 1;
    // The control pressed, what it reports, the screen that follows and where the keyboard is.
    // Settings opens from the rail, and Logs from the list of Settings, whose row keeps the
    // keyboard: it stays on the page.
    for (from, pressed, event, then, focused) in [
        (
            screens::found(),
            "Settings",
            Event::OpenSettings,
            screens::settings(Section::Proton),
            "Proton",
        ),
        (
            screens::settings(Section::Proton),
            "Folders",
            Event::ShowSection(Section::Folders),
            screens::settings(Section::Folders),
            "Folders",
        ),
        (
            screens::settings(Section::Proton),
            "Logs",
            Event::OpenLogs,
            screens::logs(SystemTime::now()),
            "Logs",
        ),
        (
            screens::logs(SystemTime::now()),
            "3 hours ago",
            Event::PickLog(1),
            older,
            "3 hours ago",
        ),
    ] {
        for by_key in [true, false] {
            let what = format!("{pressed}, by key: {by_key}");
            opened.display(&from);
            opened.headless.point_at((1.0, 1.0));
            opened.clear_focus();
            let in_rail = from.page == Page::Main;
            if by_key {
                if in_rail {
                    opened.tab_to_place(pressed);
                } else {
                    opened.tab_to(pressed);
                }
                opened.headless.press(Key::Space);
            } else {
                let pressed = if in_rail {
                    opened.place(pressed)
                } else {
                    opened.control(pressed)
                };
                opened.headless.click(pressed.edges.centre());
                opened.headless.point_at((1.0, 1.0));
            }
            assert_eq!(opened.events(), std::slice::from_ref(&event), "{what}");
            opened.display(&then);
            // The rows a picture makes take the keyboard as the page opens.
            opened.headless.picture(width, height);
            opened.settle();
            assert_eq!(opened.focused().as_deref(), Some(focused), "{what}");
            let with = opened.headless.picture(width, height);
            opened.clear_focus();
            opened.settle();
            let ring = with.difference(&opened.headless.picture(width, height));
            if by_key {
                assert_ring_whole(ring, opened.control(focused).edges, &what);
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
            .any(|text| text.starts_with("The game may not get the variable")),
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
fn refusal_goes_once_its_field_changes() {
    let opened = Opened::new(&screens::settings(Section::Proton), SIZES[0]);
    let refusals = || {
        opened
            .words()
            .into_iter()
            .filter(|text| text.starts_with("The game may not get the variable") || text == FAULT)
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
        (Button, "Previous Proton version", None, true),
        (Button, "Next Proton version", None, true),
        (Switch, "Wayland driver: raw mouse input", Some(true), true),
        (Switch, "Wayland driver: no window frame", Some(false), true),
        (Switch, "HDR", Some(false), true),
        (Switch, "ntsync", Some(true), true),
        (Button, "Open winecfg", None, true),
        (Button, "Reset Windows folder", None, true),
        (Button, "Add variable", None, true),
        (Button, "Back to recommended", None, true),
    ];
    assert_eq!(
        opened.controls().into_iter().map(told).collect::<Vec<_>>(),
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
            assert!(
                node.enabled || node.name == "Back to recommended",
                "{what}: {node:?}"
            );
            let checkable = matches!(node.role, Switch | RadioButton);
            assert_eq!(node.checked.is_some(), checkable, "{what}: {node:?}");
            assert!(
                matches!(node.role, Button | Switch | RadioButton),
                "{what}: {node:?}"
            );
        }
    };
    for section in BUILT {
        opened.display(&screens::settings(section));
        let names = [&sections_menu_first()[..], &controls_after_menu(section)].concat();
        check(&format!("{section:?}"), &names);
    }
    let advanced = screens::settings(Section::Advanced);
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
    check("sandbox question", &["Keep it on", "Turn it off"]);
    opened.headless.press(Key::Escape);
    assert_eq!(
        opened.control("Real sound server").checked,
        advanced.more.advanced.real_sound_server
    );
    opened
        .headless
        .click(opened.control("Real sound server").edges.centre());
    check("real sound server question", &["Cancel", "Turn it on"]);
    opened.headless.press(Key::Escape);
    opened.display(&screens::settings(Section::Proton));
    opened
        .headless
        .click(opened.control("Reset Windows folder").edges.centre());
    check("reset question", &["Cancel", "Reset"]);
    opened.headless.press(Key::Escape);
    opened.display(&screens::logs(std::time::SystemTime::now()));
    let logs = [
        &sections_menu_first()[..],
        &["2 minutes ago", "3 hours ago", "2 days ago"],
    ]
    .concat();
    check("Logs", &logs);
    // The switch of a place still to come stands off and says so.
    let saves = Screen {
        page: Page::Saves,
        ..screens::found()
    };
    opened.display(&saves);
    let switch = opened.control("Back up after each game");
    assert_eq!((switch.role, switch.checked), (Switch, Some(false)));
}

#[test]
fn every_settings_text_stands_out_from_what_is_behind_it() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let mut off = screens::settings(Section::Advanced);
    off.more.advanced.sandbox_off = true;
    // Each section, with Back to recommended on and off, the red line over them, and both
    // questions.
    let questions = [
        (Section::Advanced, "Sandbox"),
        (Section::Advanced, "Real sound server"),
        (Section::Proton, "Reset Windows folder"),
    ]
    .map(|(section, asking)| (screens::settings(section), Some(asking)));
    let recommended = BUILT.map(|section| {
        let mut screen = screens::settings(section);
        screen.more.proton.changed = false;
        screen.more.folders.changed = false;
        screen.more.updates.changed = false;
        screen.more.advanced.changed = false;
        (screen, None)
    });
    let shown = BUILT
        .map(|section| (screens::settings(section), None))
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

#[test]
fn long_values_break_no_layout() {
    let long = format!("/mnt/{}/games", "\u{e9}t\u{e9}".repeat(130));
    let mut screen = screens::settings(Section::Folders);
    screen.more.folders.data_folder = Some(long.clone().into());
    screen.more.folders.data_folder_problem = Some(
        "Sixstar isn't allowed to write to the data folder. Choose another one in More settings."
            .into(),
    );
    screen.more.folders.extra[0].path = long.into();
    screen.more.folders.extra[0].problem = Some(
        "The extra folder /mnt/x can't be found. Plug in its drive, or remove it from the list."
            .into(),
    );
    // The longest value the table of settings has, and a long name of an installed Proton.
    let mut advanced = screens::settings(Section::Advanced);
    advanced.more.advanced.profile[0].choices[2] = "ultra performance".to_owned();
    let mut proton = screens::settings(Section::Proton);
    proton.more.proton.builds[1].name = "GE-Proton11-17-custom".to_owned();
    let opened = Opened::new(&screen, SIZES[0]);
    for screen in [screen, advanced, proton] {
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
        opened.assert_tidy_in_view(&what);
        // The whole name is drawn, on as many lines as it takes.
        opened.text(&long);
    }
}

#[test]
fn long_section_scrolls_and_keeps_the_keyboard_in_view() {
    let mut screen = screens::settings(Section::Proton);
    screen.more.proton.variables = (0..12)
        .map(|index| Variable {
            name: format!("LARP_GUARD_HOT_{index}"),
            value: "1".into(),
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
        "Back to recommended",
        "Remove LARP_GUARD_HOT_0=1",
        "Previous Proton version",
    ] {
        tab_to(name);
        let control = opened.control(name).edges;
        assert!(body.contains(control), "{control:?} outside {body:?}");
        assert!(
            body.contains(with_ring(control)),
            "{name}: ring of {control:?} outside {body:?}"
        );
    }

    // The wheel moves what is below into view.
    let shown = |text: &str| opened.words().iter().any(|word| word == text);
    assert!(!shown("LARP_GUARD_HOT_9=1"));
    opened.headless.scroll(body.centre(), -400.0);
    assert!(shown("LARP_GUARD_HOT_9=1"));
    assert!(!shown("Proton version"));

    // The page opened again starts at its top.
    opened.display(&screens::found());
    opened.display(&screen);
    assert!(shown("Proton version"));
    opened.headless.scroll(body.centre(), -400.0);
    assert!(!shown("Proton version"));

    // Another section as long, and this one again, start at their top.
    let mut folders = Screen {
        page: Page::Settings(Section::Folders),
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
    assert!(shown("Proton version"));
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

const D11: &str = "Sixstar couldn't save this change, so it lasts only until you close Sixstar. \
                   Check that the drive isn't full.";

#[test]
fn a_change_that_was_not_saved_says_so_beside_its_control_on_its_page() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    // Each control, its section and the words that stand right before the sentence.
    for (spot, section, before) in [
        (Spot::ProtonVersion, Section::Proton, "Proton version"),
        (
            Spot::Switch(ProtonSwitch::RawInput),
            Section::Proton,
            "Wayland driver: raw mouse input",
        ),
        (
            Spot::Switch(ProtonSwitch::Ntsync),
            Section::Proton,
            "ntsync",
        ),
        (Spot::Variables, Section::Proton, "None set."),
        (Spot::ExtraFolders, Section::Folders, "Extra folders"),
        (Spot::Writable(1), Section::Folders, "Read-only"),
        (Spot::DailyCheck, Section::Updates, "Check every day"),
        (
            Spot::Sandbox,
            Section::Advanced,
            "The game sees only its own folders and the extra folders.",
        ),
        (
            Spot::RealSoundServer,
            Section::Advanced,
            REAL_SOUND_SERVER_LINE,
        ),
        (
            Spot::Recommended(Section::Updates),
            Section::Updates,
            "BACK TO RECOMMENDED",
        ),
    ] {
        let mut screen = screens::settings(section);
        screen.more.unsaved = Some(spot);
        opened.display(&screen);
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.settle();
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
    const B4: &str = "The extra folder /mnt/films can't be found. Plug in its drive, or remove it from the list.";
    const P1: &str =
        "GE-Proton 10-4 needs an older runtime Sixstar doesn't set up. Pick GE-Proton 11 or newer.";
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
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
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
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(contrast >= 4.5, "{what}: {contrast:.2} for {text:?}");
            }
            opened.assert_tidy_in_view(&what);
        }
    }
}

#[test]
fn advanced_settings_name_their_source() {
    let opened = Opened::new(&screens::settings(Section::Advanced), SIZES[0]);
    for (source, words) in [
        (Source::Larp, "larp's recommendation"),
        (Source::Measured, "Measured by us"),
        (Source::Person, "Changed by you"),
    ] {
        let mut screen = screens::settings(Section::Advanced);
        screen.more.advanced.profile.truncate(1);
        screen.more.advanced.profile[0].source = source;
        opened.display(&screen);
        opened.text(words);
    }
}
