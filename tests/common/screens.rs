//! One screen for each state the main screen can be in. Versions, paths and log lines are samples.

use std::path::Path;
use std::time::{Duration, SystemTime};

use sixstar::ui::{
    AdvancedSettings, CrashNews, Ending, ExtraFolder, FolderSettings, Getting, LogLines, LogText,
    Logs, More, Offer, Offered, Origin, Page, Phase, Picture, ProfileSetting, Progress,
    ProtonBuild, ProtonSettings, ProtonSwitch, Reason, Run, Running, Screen, Section, Slot, Source,
    Stage, Step, UpdateSettings, WindowSettings,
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
            ..Picture::default()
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

/// A crash larp documents and a fix is known for, which one setting ends.
pub(crate) fn known_crash() -> Screen {
    Screen {
        crash: CrashNews {
            meaning: Some("larp says: Engine breakpoint / assertion (int3)".into()),
            cause: Some("The Series S profile has no room for native 1080p upscaling.".into()),
            fix: Some("LARP_UPSCALER_SCALE".into()),
            report: None,
        },
        ..crash()
    }
}

/// A crash a person has to end themselves, in the longest words the built-in list has for one.
pub(crate) fn crash_with_a_step() -> Screen {
    Screen {
        crash: CrashNews {
            meaning: Some("larp says: DXGI_ERROR_DEVICE_REMOVED (GPU hung / driver reset)".into()),
            cause: Some(
                "NVIDIA's driver gives larp 512 MB for shaders, and the game fills it. Open a \
                 terminal as administrator in larp's bin folder and run larp.exe nv-profile --mb \
                 2048 on a card with 12 GB or more, or --mb 1024 on a card with 8 to 10 GB."
                    .into(),
            ),
            fix: None,
            report: None,
        },
        ..crash()
    }
}

/// Everything Play can say of a preset at once, in the longest line the built-in list has for one.
pub(crate) fn full_picture(screen: Screen) -> Screen {
    let gigabytes = "\u{a0}GB";
    Screen {
        picture: Picture {
            profiles: ["Very Low", "Low", "Balanced", "High", "Very High"]
                .map(String::from)
                .to_vec(),
            chosen: 4,
            reason: Reason::PickedFor {
                card: "AMD Radeon RX 7900 XTX".into(),
                memory_gb: 24,
            },
            line: Some(
                "1440p on a 16:9 screen of 1440p or more, 4K on a 4K screen from 20 GB, full \
                 textures. Made for cards with 16 GB and more."
                    .into(),
            ),
            short: Some(format!(
                "Only 6.0{gigabytes} of video memory; 8.4{gigabytes} is recommended."
            )),
            frames: Some("Estimate: 87 FPS average, measured on AMD Radeon RX 7900 XTX.".into()),
            advice: vec![
                format!(
                    "With 16{gigabytes} of RAM, busy scenes can stutter. Close other programs \
                     while playing."
                ),
                "With 8 CPU threads, busy scenes can stutter.".into(),
            ],
            computer: Some(format!(
                "Your PC: AMD Radeon RX 7900 XTX, 24{gigabytes} VRAM, 64{gigabytes} RAM, 24 \
                 threads, 3840x2160."
            )),
        },
        ..screen
    }
}

/// A newer larp to take, and how the last game ran, over the found main screen.
pub(crate) fn offered() -> Screen {
    let mut screen = found();
    screen.more.updates.offers = vec![Offer {
        what: Offered::Larp,
        version: "v1.4.0".into(),
        sentence: "A new version of larp (official) is available (v1.4.0)! Install update?".into(),
        notes: "All shaders compile again on next launch (10-30min).".into(),
        size: 2_900_000_000,
        waits: false,
        problem: None,
    }];
    screen.last_game = Some(
        "Last game: 87 FPS average, 52 FPS lowest, 9.4\u{a0}GB of video memory. Generated frames \
         excluded."
            .into(),
    );
    screen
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
        problem: None,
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
                reset_failure: None,
                winecfg_failure: None,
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
                typing: None,
            },
            updates: UpdateSettings {
                launcher: "0.1.0".into(),
                larp: Some("1.3.0".into()),
                proton: Some("9.0".into()),
                news: Some("You're all up to date. Last checked today at 14:02.".into()),
                daily: false,
                changed: true,
                ..UpdateSettings::default()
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
