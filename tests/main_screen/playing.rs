//! The main screen while Play gets the game ready, while the game runs and stops, and the question
//! that closing the window asks while it runs, each held to W1's checks.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_core::items::AccessibleRole;
use i_slint_core::{MotionPreference, context};
use sixstar::ui::{Event, Getting, Phase, Progress, Running, Screen, Stage, Step};
use slint::ComponentHandle;
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::look::lowest_contrast;
use crate::opened::Opened;

const G0: &str = "The first start takes 10 to 30 minutes.";
const B12: &str = "Your desktop can't restrict the game's window, so the game can read the \
                   clipboard or record the screen.";
const R21: &str = "Can't give the game the network in this version yet.";

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("playing");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// Work that ends leaves Play off for a moment. The keyboard that stood on the bar's cross waits
/// for it instead of going on to another control, and stays where somebody took it meanwhile.
#[test]
fn the_keyboard_is_on_play_again_after_the_work() {
    let checking = Screen {
        stage: Stage::Checking,
        ..screens::found()
    };
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (meanwhile, after) in [(None, "Play"), (Some("Sound"), "Sound")] {
        opened.display(&screens::found());
        opened.clear_focus();
        opened.tab_to("Play");
        opened.display(&getting());
        assert_eq!(opened.focused().as_deref(), Some("Cancel"));
        opened.display(&checking);
        assert_ne!(
            opened.focused().as_deref(),
            Some("Build: larp (official)"),
            "the keyboard went on by itself"
        );
        if let Some(name) = meanwhile {
            opened.tab_to(name);
        }
        opened.display(&screens::found());
        assert_eq!(opened.focused().as_deref(), Some(after));
        // The rail has a row of the bar's name.
        assert!(!opened.focus_is_in_rail(), "{after}");
    }
}

/// Getting ready on a first start, larp at 41%.
fn getting() -> Screen {
    let step = |name: &str, progress| Step {
        name: name.into(),
        progress,
    };
    Screen {
        stage: Stage::Getting(Getting {
            share: 412,
            left: Some("~12 min to download, then 10 to 30 min for shaders.".to_owned()),
            steps: vec![
                step(
                    "larp v1.3.1",
                    // 41.0000001858% of larp's archive, 55_162_292 of 134_542_175 bytes.
                    Progress::Active {
                        done: 55_162_292,
                        total: 134_542_175,
                    },
                ),
                step("Proton GE-Proton11-17", Progress::Waiting),
                step("umu 1.4.4", Progress::Waiting),
                step("Controller support", Progress::Waiting),
                step("Shader compiler", Progress::Waiting),
                step("Proton runtime", Progress::Waiting),
                step("Windows folder", Progress::Waiting),
            ],
        }),
        ..screens::found()
    }
}

fn running(phase: Phase, lines: &[&str]) -> Screen {
    Screen {
        stage: Stage::Running(Running {
            phase,
            since: None,
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        }),
        ..screens::found()
    }
}

/// Each state of Play this row adds, and W1's nearest state beside it.
fn states() -> [(&'static str, Screen, Screen); 4] {
    [
        ("getting-41", getting(), screens::getting()),
        (
            "shaders",
            running(
                Phase::Shaders {
                    left: 59,
                    all: Some(100),
                },
                &[],
            ),
            screens::running(),
        ),
        (
            "running-lines",
            running(Phase::Playing, &[B12, R21]),
            screens::running(),
        ),
        (
            "stopping",
            running(Phase::Stopping, &[B12]),
            screens::running(),
        ),
    ]
}

/// C3-i: pictures of each state at both sizes beside W1's nearest, and of the question over a
/// game that runs.
#[test]
fn pictures_of_play_from_getting_ready_to_stop_at_both_sizes() {
    let dir = pictures();
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, screen, nearest) in states() {
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.headless.point_at((1.0, 1.0));
            opened.display(&screen);
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{state}-{width}x{height}.ppm")));
            opened.assert_tidy(&format!("{state} at {width}x{height}"));
            opened.display(&nearest);
            let picture = opened.headless.picture(width, height);
            picture.write(&dir.join(format!("{state}-w1-{width}x{height}.ppm")));
        }
    }
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.display(&running(Phase::Playing, &[B12, R21]));
        opened.headless.close();
        opened.settle();
        let picture = opened.headless.picture(width, height);
        picture.write(&dir.join(format!("question-{width}x{height}.ppm")));
        opened.headless.press(Key::Escape);
        opened.settle();
    }
}

/// W1-g for these states and the question: every text keeps 4.5 to 1 against what is behind it.
#[test]
fn every_text_of_play_stands_out_from_what_is_behind_it() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (state, screen, _) in states() {
        for (width, height) in SIZES {
            opened.headless.resize(width, height);
            opened.display(&screen);
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
            let picture = opened.headless.picture(width, height);
            let texts = opened.texts();
            for (index, text) in texts.iter().enumerate() {
                let contrast = lowest_contrast(&opened, &picture, &texts, index);
                assert!(
                    contrast >= 4.5,
                    "{state} at {width}x{height}: {contrast:.2} for {text:?}"
                );
            }
        }
    }
    opened.display(&running(Phase::Playing, &[]));
    opened.headless.close();
    opened.settle();
    for (width, height) in SIZES {
        let picture = opened.headless.picture(width, height);
        let texts = opened.texts();
        for (index, text) in texts.iter().enumerate() {
            let contrast = lowest_contrast(&opened, &picture, &texts, index);
            assert!(
                contrast >= 4.5,
                "the question at {width}x{height}: {contrast:.2} for {text:?}"
            );
        }
    }
}

/// The bar names the phase and its progress, and the lines under it say each sentence that
/// holds, one under the other; a finished game says nothing.
#[test]
fn the_line_under_play_follows_the_start_and_names_what_holds_under_it() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    for (stage, words_expected, images) in [
        (Phase::Starting, vec!["Starting"], vec!["Starting the game"]),
        (
            Phase::Shaders {
                left: 59,
                all: Some(100),
            },
            vec!["Compiling shaders", "41%", "41 of 100 shaders"],
            vec![],
        ),
        (Phase::Playing, vec!["Stop"], vec![]),
        (Phase::Stopping, vec!["Stopping"], vec!["Stopping the game"]),
    ] {
        opened.display(&running(stage, &[B12, R21]));
        let words = opened.words();
        assert!(
            words.contains(&format!("{B12}\n{R21}")),
            "{stage:?}: {words:?}"
        );
        for wanted in words_expected {
            assert!(
                words.iter().any(|word| word == wanted),
                "{stage:?}: no {wanted}: {words:?}"
            );
        }
        let shown_images: Vec<String> = opened
            .nodes()
            .into_iter()
            .filter(|node| node.role == AccessibleRole::Image)
            .map(|node| node.name)
            .collect();
        for wanted in images {
            assert!(
                shown_images.iter().any(|name| name.as_str() == wanted),
                "{stage:?}: no {wanted}: {shown_images:?}"
            );
        }
    }
    // The first start's shader work counts larp's own total and says how long it takes.
    opened.display(&running(
        Phase::Shaders {
            left: 54_173,
            all: None,
        },
        &[G0],
    ));
    let words = opened.words();
    assert!(
        words.iter().any(|word| word == "Compiling shaders"),
        "{words:?}"
    );
    assert!(
        words.iter().any(|word| word == "54,173 shaders left"),
        "{words:?}"
    );
    assert!(words.contains(&G0.to_owned()), "{words:?}");

    for stage in [Stage::Stopped, Stage::Closed] {
        opened.display(&Screen {
            stage,
            ..screens::found()
        });
        assert!(opened.control("Play").enabled);
        assert!(
            !opened
                .words()
                .iter()
                .any(|word| word.contains("The game was stopped")
                    || word.contains("The game closed normally")),
            "a sentence for a finished game"
        );
    }
    opened.display(&getting());
    let words = opened.words();
    for wanted in [
        "Getting ready",
        "41%",
        "larp v1.3.1",
        "52 of 129\u{a0}MB",
        "~12 min to download, then 10 to 30 min for shaders.",
    ] {
        assert!(
            words.iter().any(|word| word == wanted),
            "no {wanted}: {words:?}"
        );
    }
}

/// G3 and G3-list: a download waiting to retry says so and keeps what it has.
#[test]
fn a_download_waiting_to_retry_says_so() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.display(&Screen {
        stage: screens::getting_of(vec![Step {
            name: "Proton GE-Proton11-17".into(),
            progress: Progress::Reconnecting {
                done: 1_200_000_000,
            },
        }]),
        ..screens::found()
    });
    let words = opened.words();
    assert!(
        words.contains(&"Proton GE-Proton11-17".to_owned()),
        "{words:?}"
    );
    assert!(
        words.contains(&"Connection lost. Retrying.".to_owned()),
        "{words:?}"
    );
    opened.assert_tidy("reconnecting");
}

/// W1-c, W1-d and W1-f for these states: Stop and Cancel report their events by click and by key,
/// a Stop that is under way reports nothing, and a screen reader finds each with its role.
#[test]
fn play_controls_answer_the_pointer_and_the_keyboard() {
    let opened = Opened::new(
        &running(
            Phase::Shaders {
                left: 59,
                all: None,
            },
            &[],
        ),
        SIZES[0],
    );
    let stop = opened.control("Stop");
    assert_eq!((stop.role, stop.enabled), (AccessibleRole::Button, true));
    opened.headless.click(stop.edges.centre());
    assert_eq!(opened.events(), [Event::Stop]);
    opened.tab_to("Stop");
    opened.headless.press(Key::Space);
    assert_eq!(opened.events(), [Event::Stop]);

    opened.display(&running(Phase::Stopping, &[B12]));
    let stopping = opened.control("Stopping");
    assert!(!stopping.enabled);
    opened.headless.click(stopping.edges.centre());
    opened.invoke("Stopping");
    assert!(opened.controls().iter().all(|node| node.name != "Stop"));
    assert_eq!(opened.events(), []);

    opened.display(&getting());
    let cancel = opened.control("Cancel");
    opened.headless.click(cancel.edges.centre());
    assert_eq!(opened.events(), [Event::CancelGetting]);
}

/// C3-f: closing while the game runs asks first, says what can be lost and has Keep playing
/// focused; Keep playing, Escape and closing the question leave the game running and the window
/// open; Stop and close reports it, and the window closes once the screen says so. Without a game
/// it closes at once.
#[test]
fn closing_while_the_game_runs_asks_first() {
    let opened = Opened::new(&running(Phase::Playing, &[]), SIZES[0]);
    let asks = || {
        opened
            .controls()
            .iter()
            .any(|node| node.name == "Stop and close")
    };
    opened.headless.close();
    opened.settle();
    let words = opened.words();
    assert!(
        words.iter().any(|word| word.contains("progress")),
        "{words:?}"
    );
    assert_eq!(opened.focused().as_deref(), Some("Keep playing"));
    let answers: Vec<(AccessibleRole, String)> = opened
        .controls()
        .into_iter()
        .map(|node| (node.role, node.name))
        .collect();
    assert_eq!(
        answers,
        [
            (AccessibleRole::Button, "Keep playing".to_owned()),
            (AccessibleRole::Button, "Stop and close".to_owned()),
        ]
    );

    for answer in [Key::Escape, Key::Return] {
        opened.headless.press(answer);
        opened.settle();
        assert!(!asks(), "the question stays after {answer:?}");
        assert!(opened.window.window().is_visible());
        assert_eq!(opened.events(), []);
        opened.headless.close();
        opened.settle();
        assert!(asks());
    }

    opened.headless.close();
    opened.settle();
    assert!(
        opened.window.window().is_visible(),
        "a second close closed it"
    );
    opened.invoke("Stop and close");
    opened.settle();
    assert_eq!(opened.events(), [Event::StopAndClose]);
    assert!(
        opened.window.window().is_visible(),
        "closed before the game ended"
    );
    opened.display(&Screen {
        stage: Stage::Stopped,
        close: true,
        ..screens::found()
    });
    assert!(!opened.window.window().is_visible());
}

#[test]
fn closing_without_a_game_closes_at_once() {
    let opened = Opened::new(&screens::found(), SIZES[0]);
    opened.headless.close();
    opened.settle();
    assert!(!opened.window.window().is_visible());
    assert_eq!(opened.events(), []);
}

/// C3-r, C3-k: on the Proton page winecfg and RESET are off while the line of the upper one says
/// why, once for both, and RESET says what a reset kept, or why it failed.
#[test]
fn the_tools_on_the_proton_page_are_off_with_why_and_say_what_a_reset_kept() {
    const WHY: &str =
        "Proton didn't start. Open Logs to see why, or pick a different Proton in Settings.";
    let mut screen = screens::settings(sixstar::ui::Section::Proton);
    screen.more.proton.unavailable = Some("Choose the game exe.".to_owned());
    let opened = Opened::new(&screen, SIZES[0]);
    for name in ["Open winecfg", "Reset Windows folder"] {
        assert!(!opened.control(name).enabled, "{name}");
    }
    let why = opened.text("Choose the game exe.").edges;
    let [winecfg, folder] =
        ["Windows settings", "Windows folder"].map(|row| opened.text(row).edges);
    assert!(
        winecfg.bottom <= why.top && why.bottom <= folder.top,
        "{winecfg:?}, {why:?}, {folder:?}"
    );

    screen.more.proton.unavailable = None;
    screen.more.proton.reset_done =
        Some("Windows folder reset. Kept: saves, game settings and shader caches.".to_owned());
    opened.display(&screen);
    for name in ["Open winecfg", "Reset Windows folder"] {
        assert!(opened.control(name).enabled, "{name}");
    }
    assert!(opened.words().contains(
        &"Windows folder reset. Kept: saves, game settings and shader caches.".to_owned()
    ));
    opened.invoke("Open winecfg");
    assert_eq!(opened.events(), [Event::OpenWinecfg]);

    screen.more.proton.reset_done = None;
    let dir = pictures();
    for tool in ["winecfg", "reset"] {
        screen.more.proton.winecfg_failure = (tool == "winecfg").then(|| WHY.to_owned());
        screen.more.proton.reset_failure = (tool == "reset").then(|| WHY.to_owned());
        opened.display(&screen);
        for (width, height) in SIZES {
            let what = format!("{tool} at {width}x{height}");
            opened.headless.resize(width, height);
            opened.settle();
            let (failure, winecfg) = (opened.text(WHY), opened.text("Windows settings"));
            assert_ne!(failure.color, winecfg.color, "{what}");
            let reset = opened.text("Windows folder").edges;
            let (above, below) = if tool == "winecfg" {
                (winecfg.edges, Some(reset))
            } else {
                (reset, None)
            };
            assert!(
                above.bottom <= failure.edges.top
                    && below.is_none_or(|below| failure.edges.bottom <= below.top),
                "{what}: {:?}, {above:?}, {below:?}",
                failure.edges
            );
            opened
                .headless
                .picture(width, height)
                .write(&dir.join(format!("{tool}-failed-{width}x{height}.ppm")));
        }
    }
}

/// W1-h: with less motion, the question and each new line show at once as they end.
#[test]
fn less_motion_shows_play_and_the_question_at_once() {
    let (width, height) = SIZES[0];
    let opened = Opened::new(&screens::found(), SIZES[0]);
    let after = running(Phase::Playing, &[B12, R21]);
    opened.display(&after);
    let ended = opened.headless.picture(width, height);
    opened.display(&screens::found());
    opened.headless.picture(width, height);
    context::with_existing_context(|context| {
        context.set_motion_preference(MotionPreference::Reduced);
    })
    .expect("a window is open");
    opened.window.display(&after);
    assert_eq!(
        opened.headless.picture(width, height).difference(&ended),
        None
    );
    opened.headless.close();
    let asked = opened.headless.picture(width, height);
    opened.settle();
    assert_eq!(
        opened.headless.picture(width, height).difference(&asked),
        None
    );
}
