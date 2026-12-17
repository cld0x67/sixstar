//! One screen for each state the main screen can be in. Versions, paths and log lines are samples.

use std::path::Path;
use std::time::{Duration, SystemTime};

use sixstar::ui::{
    AdvancedSettings, Ending, ExtraFolder, FolderSettings, Getting, LogLines, LogText, Logs, More,
    Origin, Page, Phase, Picture, ProfileSetting, Progress, ProtonBuild, ProtonSettings,
    ProtonSwitch, Reason, Run, Running, Screen, Section, Slot, Source, Stage, Step, UpdateSettings,
    WindowSettings,
};

pub(crate) const SIZES: [(u16, u16); 2] = [(1000, 680), (760, 560)];

pub(crate) fn all() -> [(&'static str, Screen); 6] {
    [
        ("empty", empty()),
        ("found", found()),
        ("getting", getting()),
        ("stuck", stuck()),
        ("crash", crash()),
        ("running", running()),
    ]
}

pub(crate) fn empty() -> Screen {
    Screen {
        picture: Picture {
            profiles: ["Sharp", "Balanced", "Light"].map(String::from).to_vec(),
            chosen: 1,
            reason: Reason::PickedFor {
                card: "Radeon RX 7900 XTX".into(),
                memory_gb: 24,
            },
        },
        ..Screen::default()
    }
}

pub(crate) fn found() -> Screen {
    Screen {
        folder: filled("/mnt/games/my-game", Origin::Chosen),
        exe: filled("/mnt/games/my-game-exe/game.exe", Origin::FoundBeside),
        ..empty()
    }
}

pub(crate) fn getting() -> Screen {
    let step = |name: &str, progress| Step {
        name: name.into(),
        progress,
    };
    let proton = Progress::Active {
        done: 1_200_000_000,
        total: 2_900_000_000,
    };
    Screen {
        stage: Stage::Getting(Getting {
            about: None,
            eta: None,
            steps: vec![
                step("Launcher 1.3.0", Progress::Done),
                step("Proton 9.0", proton),
                step("Proton runtime", Progress::Waiting),
                step("Controller support", Progress::Waiting),
                step("Shader compiler", Progress::Waiting),
            ],
        }),
        ..found()
    }
}

/// Getting ready with these steps and no line above them.
pub(crate) fn getting_of(steps: Vec<Step>) -> Stage {
    Stage::Getting(Getting {
        about: None,
        eta: None,
        steps,
    })
}

pub(crate) fn stuck() -> Screen {
    Screen {
        exe: Slot::NotFound,
        ..found()
    }
}

pub(crate) fn crash() -> Screen {
    let log = [
        "00:14:02 boot   game.exe ready",
        "00:14:03 bind   sound, controller",
        "00:14:05 view   1280x720",
        "00:14:26 game   scene loaded",
        "00:14:41 game   stopped, exit 1",
        "00:14:41 save   log kept",
    ];
    Screen {
        stage: Stage::Crashed(log.map(String::from).to_vec()),
        ..found()
    }
}

pub(crate) fn running() -> Screen {
    Screen {
        stage: Stage::Running(Running {
            phase: Phase::Playing,
            lines: Vec::new(),
        }),
        ..found()
    }
}

pub(crate) fn filled(path: impl AsRef<Path>, origin: Origin) -> Slot {
    Slot::Filled {
        path: path.as_ref().to_owned(),
        origin,
    }
}

/// More settings on `section`, over the found main screen, with every part filled as a person may
/// have it.
pub(crate) fn settings(section: Section) -> Screen {
    let build = |name: &str| ProtonBuild {
        name: name.into(),
        refused: None,
    };
    let setting = |name: &str, choices: &[&str], chosen, source| ProfileSetting {
        name: name.into(),
        choices: choices.iter().copied().map(String::from).collect(),
        chosen,
        source,
    };
    Screen {
        page: Page::Settings(section),
        more: More {
            proton: ProtonSettings {
                builds: vec![build("8.0"), build("9.0"), build("GE-Proton 11-17")],
                chosen: 1,
                on: [ProtonSwitch::RawInput, ProtonSwitch::Ntsync].into(),
                variables: Vec::new(),
                changed: true,
                unavailable: None,
                reset_done: None,
                failure: None,
            },
            folders: FolderSettings {
                data_folder: Some("/mnt/games/sixstar".into()),
                data_folder_problem: None,
                extra: vec![
                    ExtraFolder {
                        path: "/mnt/games/screenshots".into(),
                        writable: true,
                        problem: None,
                    },
                    ExtraFolder {
                        path: "/mnt/music".into(),
                        writable: false,
                        problem: None,
                    },
                ],
                changed: true,
            },
            updates: UpdateSettings {
                launcher: "0.1.0".into(),
                larp: Some("1.3.0".into()),
                proton: Some("9.0".into()),
                news: Some("You're all up to date. Last checked today at 14:02.".into()),
                daily: false,
                changed: true,
            },
            advanced: AdvancedSettings {
                sandbox_off: false,
                profile: vec![
                    setting("LARP_UPSCALER", &["off", "dlss", "fsr"], 2, Source::Larp),
                    setting("LARP_FRAME_RATE", &["30", "40", "60"], 2, Source::Measured),
                    setting("LARP_SHARPENING", &["0", "1"], 0, Source::Person),
                ],
                changed: true,
            },
            window: WindowSettings::default(),
            unsaved: None,
        },
        ..found()
    }
}

/// Logs, with three starts of the game, the newest chosen.
pub(crate) fn logs(now: SystemTime) -> Screen {
    let run = |hours_ago: u64, ending| Run {
        started: now
            .checked_sub(Duration::from_secs(hours_ago * 3600 + 120))
            .expect("a time after 1970"),
        ending,
    };
    let text = (1..=60)
        .map(|line| format!("00:14:{:02} game   line {line}\n", line % 60))
        .collect::<String>();
    Screen {
        page: Page::Logs,
        logs: Logs {
            runs: vec![
                run(0, Some(Ending::Crashed)),
                run(3, Some(Ending::Stopped)),
                run(50, Some(Ending::Closed)),
            ],
            chosen: 0,
            text: LogText::Read(LogLines::new(text)),
        },
        ..found()
    }
}
