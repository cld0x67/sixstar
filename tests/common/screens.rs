//! One screen for each state the main screen can be in. Versions, paths and log lines are samples.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sixstar::engine::list::{CardMaker, Lists, Overrides, Size};
use sixstar::engine::preset::{Card, Computer, PresetRef, graphics as preset_graphics};
use sixstar::engine::state::history;
use sixstar::engine::update::LauncherOffer;
use sixstar::ui::{
    AdvancedSettings, CrashNews, ExtraFolder, FolderSettings, Game, Getting, GraphicsSettings,
    Group, LogLines, LogText, Logs, More, Offer, Offered, Origin, Page, Phase, Picture, Platform,
    PlayTime, Progress, ProtonBuild, ProtonSettings, ProtonSwitch, Reason, Report, ReportState,
    ReportView, Running, Screen, Section, Slot, SourceKind, SourceRow, SourceSettings, Stage,
    SteamLine, SteamPage, Step, StorageBuild, StorageKind, StorageLine, StoragePage, StoragePart,
    UpdateSettings, WindowSettings,
};

/// Any well-formed key: a list read as the built-in one is not checked against it.
const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
const BUILT_IN: &str = include_str!("../../src/engine/list/built-in.json");

/// The list the launcher is built with.
pub(crate) fn built_in() -> sixstar::engine::list::List {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("graphics-list");
    Lists::open_from(&folder, KEY, BUILT_IN)
        .expect("the built-in list")
        .current()
        .clone()
}

pub(crate) const SIZES: [(u16, u16); 2] = [(1000, 680), (760, 560)];

/// A newer launcher as the signed list names it.
pub(crate) fn launcher_offer() -> LauncherOffer {
    LauncherOffer {
        serial: 12,
        version: "0.2.0".to_owned(),
        size: 12 << 20,
        sha256: "00112233445566778899aabbccddeeff0123456789abcdeffedcba9876543210"
            .parse()
            .expect("a SHA-256"),
    }
}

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
            own: vec![false; 5],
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
        cancels: false,
        source_larp: false,
        problem: None,
    }];
    screen.last_game = Some(
        "14 min. Last game: 87 FPS average, 52 FPS lowest, 9.4\u{a0}GB of video memory. Generated \
         frames excluded."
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

/// The Sources page with a row for each part this system uses, each with a sample official
/// address of the signed list, and no address or link of the person's.
pub(crate) fn sources_sample() -> SourceSettings {
    let row = |kind, name: &str, official: &[&str]| SourceRow {
        kind,
        name: name.to_owned(),
        added: Vec::new(),
        official: official
            .iter()
            .map(|address| (*address).to_owned())
            .collect(),
    };
    let larp = row(
        SourceKind::Larp,
        "larp (official)",
        &[
            "https://downloads.example/larp/larp-1.3.1-linux-linux-FULL.zip",
            "https://mirror.example/larp/larp-1.3.1-linux-linux-FULL.zip",
        ],
    );
    let proton = row(
        SourceKind::Proton,
        "Proton",
        &["https://downloads.example/proton/GE-Proton11-19-x86_64.tar.gz"],
    );
    let umu = row(
        SourceKind::Umu,
        "umu",
        &["https://downloads.example/umu/umu-launcher-1.4.4-zipapp.tar"],
    );
    let runtime = row(
        SourceKind::Runtime,
        "umu's runtime",
        &["https://downloads.example/runtime/SteamLinuxRuntime_4.tar.xz"],
    );
    let sdl3 = row(
        SourceKind::Sdl3,
        "SDL3.dll",
        &["https://downloads.example/sdl/SDL3-3.4.22-win32-x64.zip"],
    );
    let compiler = row(
        SourceKind::D3dCompiler,
        "d3dcompiler_47.dll",
        &["https://downloads.example/sdk/d3dcompiler_47.cab"],
    );
    let hosts = row(
        SourceKind::Hosts,
        "List hosts",
        &["https://list.example/sixstar/list/"],
    );
    let rows = if Platform::THIS == Platform::Linux {
        vec![larp, proton, umu, runtime, sdl3, compiler, hosts]
    } else {
        vec![larp, sdl3, compiler, hosts]
    };
    SourceSettings {
        repository: None,
        line: "Checked against SixStar's signed list.".to_owned(),
        problem: None,
        rows,
        changed: false,
        unchecked: false,
        locked: None,
    }
}

/// The Graphics page's rows for the built-in Very High preset on an AMD card at 1440p, with one
/// change of the person's to the frame-rate cap.
pub(crate) fn graphics() -> GraphicsSettings {
    let list = built_in();
    let preset = list
        .presets
        .iter()
        .find(|preset| preset.id == "very-high")
        .expect("the Very High preset");
    let computer = Computer {
        card: Some(Card {
            name: "Radeon RX 7900 XTX".into(),
            maker: Some(CardMaker::Amd),
            video_memory: Some(24 << 30),
        }),
        ram: Some(64 << 30),
        threads: Some(24),
        display: Some(Size {
            width: 2560,
            height: 1440,
        }),
    };
    let changes = BTreeMap::from([("LARP_FRAME_RATE".to_owned(), "75".to_owned())]);
    let mut settings = GraphicsSettings::from_engine(
        &preset_graphics(
            Overrides::strict(),
            Some(PresetRef::Listed(preset)),
            &computer,
            &changes,
            &[],
        ),
        false,
        &changes,
    );
    settings.changed = true;
    settings
}

/// More settings on `section`, over the found main screen, with every part filled as a person may
/// have it.
pub(crate) fn settings(section: Section) -> Screen {
    let build = |name: &str| ProtonBuild {
        name: name.into(),
        refused: None,
    };
    let mut screen = Screen {
        page: Page::Settings(section),
        more: More {
            graphics: Box::default(),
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
                changed: true,
            },
            sources: sources_sample(),
            window: WindowSettings::default(),
            unsaved: None,
        },
        ..found()
    };
    match section {
        Section::Storage => {
            screen.storage = Box::new(storage_filled());
            screen
        }
        Section::AddToSteam => {
            screen.steam = Box::new(steam_ready());
            screen
        }
        Section::Graphics => Screen {
            picture: Picture {
                profiles: ["Very Low", "Low", "Balanced", "High", "Very High"]
                    .map(String::from)
                    .to_vec(),
                own: vec![false; 5],
                chosen: 4,
                reason: Reason::PickedFor {
                    card: "Radeon RX 7900 XTX".into(),
                    memory_gb: 24,
                },
                line: Some("1440p on a 16:9 screen of 1440p or more, full textures.".into()),
                ..Picture::default()
            },
            more: More {
                graphics: Box::new(graphics()),
                ..screen.more
            },
            ..screen
        },
        _ => screen,
    }
}

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

/// The six parts of the Storage page's sample, in the order the page lists them: the sizes on the
/// approved picture, with two installed builds under Game data.
pub(crate) const STORAGE_BYTES: [u64; 6] = [
    24 * GIB / 10 + 1,
    18 * GIB / 10 + 1,
    31 * GIB / 10 + 1,
    620 * MIB,
    480 * MIB,
    34 * MIB,
];

/// The total of the six sample parts: 8.4 GB.
pub(crate) const STORAGE_TOTAL: u64 = 9_027_400_501;

fn storage_part(part: StorageKind, bytes: Option<u64>, builds: Vec<StorageBuild>) -> StoragePart {
    StoragePart {
        part,
        bytes,
        builds,
        openable: bytes.is_some_and(|bytes| bytes > 0),
    }
}

/// The Storage page with all six parts filled, as the approved picture shows them.
pub(crate) fn storage_filled() -> StoragePage {
    StoragePage {
        parts: vec![
            storage_part(
                StorageKind::GameData,
                Some(STORAGE_BYTES[0]),
                vec![
                    StorageBuild {
                        name: "Alpine v5".into(),
                        bytes: 1_503_238_554,
                    },
                    StorageBuild {
                        name: "Fast v1.2".into(),
                        bytes: 650_117_120,
                    },
                ],
            ),
            storage_part(StorageKind::Proton, Some(STORAGE_BYTES[1]), Vec::new()),
            storage_part(
                StorageKind::WindowsFolder,
                Some(STORAGE_BYTES[2]),
                Vec::new(),
            ),
            storage_part(StorageKind::ShaderCache, Some(STORAGE_BYTES[3]), Vec::new()),
            storage_part(
                StorageKind::DownloadedUpdates,
                Some(STORAGE_BYTES[4]),
                Vec::new(),
            ),
            storage_part(StorageKind::Logs, Some(STORAGE_BYTES[5]), Vec::new()),
        ],
        total: STORAGE_TOTAL,
        counting: false,
        clearing: None,
        lines: Vec::new(),
        blocked: None,
    }
}

/// The Storage page while it counts: three parts known, three not yet reached.
pub(crate) fn storage_counting() -> StoragePage {
    let total = STORAGE_BYTES[0] + STORAGE_BYTES[1] + STORAGE_BYTES[3];
    StoragePage {
        parts: vec![
            storage_part(StorageKind::GameData, Some(STORAGE_BYTES[0]), Vec::new()),
            storage_part(StorageKind::Proton, Some(STORAGE_BYTES[1]), Vec::new()),
            storage_part(StorageKind::WindowsFolder, None, Vec::new()),
            storage_part(StorageKind::ShaderCache, Some(STORAGE_BYTES[3]), Vec::new()),
            storage_part(StorageKind::DownloadedUpdates, None, Vec::new()),
            storage_part(StorageKind::Logs, None, Vec::new()),
        ],
        total,
        counting: true,
        clearing: None,
        lines: Vec::new(),
        blocked: None,
    }
}

/// The Storage page with Shader cache empty: 0 B and no CLEAR on its row.
pub(crate) fn storage_empty_part() -> StoragePage {
    let mut page = storage_filled();
    page.parts[3] = storage_part(StorageKind::ShaderCache, Some(0), Vec::new());
    page.total = STORAGE_TOTAL - STORAGE_BYTES[3];
    page
}

/// The Storage page after a clear that freed most of the shader cache and left a link behind.
pub(crate) fn storage_cleared() -> StoragePage {
    let remaining = 5_000_000;
    let mut page = storage_filled();
    page.parts[3] = storage_part(StorageKind::ShaderCache, Some(remaining), Vec::new());
    page.total = STORAGE_TOTAL - STORAGE_BYTES[3] + remaining;
    page.lines = vec![
        StorageLine {
            text: format!(
                "Freed {}.",
                storage_size_sample(STORAGE_BYTES[3] - remaining)
            ),
            error: false,
        },
        StorageLine {
            text: "Couldn't remove game/cache/larp: it's a link, so SixStar didn't follow it."
                .into(),
            error: true,
        },
    ];
    page
}

/// The size of `bytes` as the Storage page spells it: only the samples this file makes are
/// needed.
fn storage_size_sample(bytes: u64) -> String {
    if bytes < MIB {
        return format!("{}\u{a0}MB", bytes / (1 << 10));
    }
    if bytes < GIB {
        return format!("{}\u{a0}MB", bytes / MIB);
    }
    let tenths = u128::from(bytes) * 10 / u128::from(GIB);
    format!("{}.{}\u{a0}GB", tenths / 10, tenths % 10)
}

/// The Add to Steam page before its press.
pub(crate) fn steam_ready() -> SteamPage {
    SteamPage::default()
}

/// The Add to Steam page after a press added SixStar for two accounts, one of them Flatpak's.
pub(crate) fn steam_added_two() -> SteamPage {
    SteamPage {
        working: false,
        added: true,
        lines: vec![
            SteamLine {
                text: "Steam account 100: added.".into(),
                error: false,
            },
            SteamLine {
                text: "Steam account 200 (Flatpak): added.".into(),
                error: false,
            },
            SteamLine {
                text: "Steam shows it after its next start.".into(),
                error: false,
            },
        ],
        command: String::new(),
    }
}

/// The Add to Steam page when Steam runs.
pub(crate) fn steam_running() -> SteamPage {
    SteamPage {
        working: false,
        added: false,
        lines: vec![SteamLine {
            text: "Steam is running. Close it, then try again.".into(),
            error: true,
        }],
        command: String::new(),
    }
}

/// The Add to Steam page with no Steam installation found.
pub(crate) fn steam_none() -> SteamPage {
    SteamPage {
        working: false,
        added: false,
        lines: vec![SteamLine {
            text: "SixStar found no Steam installation.".into(),
            error: false,
        }],
        command: String::new(),
    }
}

/// The Add to Steam page when Flatpak Steam lacks the permission its shortcut needs.
pub(crate) fn steam_flatpak() -> SteamPage {
    SteamPage {
        working: false,
        added: false,
        lines: vec![
            SteamLine {
                text: "Added to your Steam library! Steam shows it after its next start.".into(),
                error: false,
            },
            SteamLine {
                text: "Flatpak Steam needs permission to start SixStar on your computer. Run this \
                       command, then restart Steam:"
                    .into(),
                error: true,
            },
        ],
        command: "flatpak override --user --talk-name=org.freedesktop.Flatpak \
                  com.valvesoftware.Steam"
            .into(),
    }
}

/// The Add to Steam page after one of two accounts failed: each account keeps its outcome and the
/// button is ready to try again.
pub(crate) fn steam_one_failed() -> SteamPage {
    SteamPage {
        working: false,
        added: false,
        lines: vec![
            SteamLine {
                text: "Steam account 100: added.".into(),
                error: false,
            },
            SteamLine {
                text: "Steam account 200: not changed: /home/you/.local/share/Steam/userdata/200/\
                       config/shortcuts.vdf isn't a Steam shortcuts file, so it was left as it was."
                    .into(),
                error: true,
            },
            SteamLine {
                text: "Steam shows it after its next start.".into(),
                error: false,
            },
        ],
        command: String::new(),
    }
}

/// Play with one short run recorded: 42 minutes in all, last played 2 hours ago.
pub(crate) fn short_run(now: SystemTime) -> Screen {
    Screen {
        play_time: Some(PlayTime {
            total: 42 * 60,
            last: now
                .checked_sub(Duration::from_mins(122))
                .expect("a time after 1970"),
        }),
        ..found()
    }
}

/// Play with a long total: 14 h 22 min in all, last played 2 days ago.
pub(crate) fn long_total(now: SystemTime) -> Screen {
    Screen {
        play_time: Some(PlayTime {
            total: 14 * 3600 + 22 * 60,
            last: now
                .checked_sub(Duration::from_mins(2882))
                .expect("a time after 1970"),
        }),
        ..found()
    }
}

/// Play after a game: the long total and the after-game line with the run's length in front.
pub(crate) fn after_game(now: SystemTime) -> Screen {
    Screen {
        last_game: Some(
            "14 min. Last game: 87 FPS average, 52 FPS lowest, 9.4\u{a0}GB of video memory. \
             Generated frames excluded."
                .into(),
        ),
        ..long_total(now)
    }
}

/// Logs, with three games played, the newest chosen and its log open.
pub(crate) fn logs(now: SystemTime) -> Screen {
    let text = (1..=60)
        .map(|line| format!("00:14:{:02} game   line {line}\n", line % 60))
        .collect::<String>();
    Screen {
        page: Page::Logs,
        logs: Logs {
            games: vec![
                game(
                    now,
                    0,
                    "larp",
                    "v1.3.0",
                    Some("High"),
                    Some(14 * 60),
                    Some(60),
                    Some(52),
                    Some("9.4\u{a0}GB"),
                    Some(history::Ending::Crashed),
                    true,
                ),
                game(
                    now,
                    3,
                    "larp",
                    "v1.3.0",
                    Some("Balanced"),
                    Some(22 * 60),
                    Some(48),
                    Some(30),
                    Some("4.2\u{a0}GB"),
                    Some(history::Ending::Stopped),
                    true,
                ),
                game(
                    now,
                    50,
                    "larp",
                    "v1.3.0",
                    Some("High"),
                    Some(50 * 60),
                    Some(61),
                    Some(43),
                    Some("9.4\u{a0}GB"),
                    Some(history::Ending::Stopped),
                    true,
                ),
            ],
            chosen: 0,
            text: LogText::Read(LogLines::new(text)),
            ..Logs::default()
        },
        ..found()
    }
}

/// Logs before any game was played.
pub(crate) fn logs_none() -> Screen {
    Screen {
        page: Page::Logs,
        logs: Logs::default(),
        ..found()
    }
}

/// Logs with three games whose first lines say only when they were played, so every row fits the
/// narrow window whole: a row's own look is the only change under the pointer or the keyboard.
pub(crate) fn logs_short_lines(now: SystemTime) -> Screen {
    let mut screen = logs(now);
    for game in &mut screen.logs.games {
        game.ending = None;
    }
    screen
}

/// Whether `text` is the beginning of one of the sample rows' first lines as it stands where the
/// line gives way in its middle: the one text on the Logs page a narrow window may cut.
pub(crate) fn logs_middle_cut(text: &str) -> bool {
    [
        "2 minutes ago - The game crashed.",
        "3 hours ago - The game was stopped.",
        "2 days ago - The game was stopped.",
    ]
    .iter()
    .any(|line| {
        let end_at = line
            .char_indices()
            .rev()
            .nth(14 - 1)
            .map_or(0, |(at, _)| at);
        &line[..end_at] == text
    })
}

/// One game of the sample, as the record and its log give it: `hours_ago` hours before `now`.
#[expect(
    clippy::too_many_arguments,
    reason = "a sample row names each of its fields as the record and the log give them"
)]
pub(crate) fn game(
    now: SystemTime,
    hours_ago: u64,
    build: &str,
    version: &str,
    preset: Option<&str>,
    length: Option<u64>,
    average: Option<u32>,
    lowest: Option<u32>,
    memory: Option<&str>,
    ending: Option<history::Ending>,
    has_log: bool,
) -> Game {
    Game {
        started: now
            .checked_sub(Duration::from_secs(hours_ago * 3600 + 120))
            .expect("a time after 1970"),
        ending,
        build: build.into(),
        version: version.into(),
        preset: preset.map(str::to_owned),
        length,
        average: average.map(|value| format!("{value}")),
        lowest: lowest.map(|value| format!("{value}")),
        video_memory: memory.map(str::to_owned),
        has_log,
        recorded: ending.is_some(),
    }
}

/// Logs with `count` games recorded: one build at two presets, newest first.
pub(crate) fn logs_games(now: SystemTime, count: usize) -> Screen {
    let games: Vec<Game> = (0..count)
        .map(|index| {
            let preset = if index.is_multiple_of(2) {
                "High"
            } else {
                "Balanced"
            };
            let base = if index.is_multiple_of(2) { 60 } else { 48 };
            let average = base + u32::try_from(index % 5).unwrap_or(0);
            game(
                now,
                u64::try_from(index).unwrap_or(0) * 4 + 1,
                "larp",
                "v1.3.0",
                Some(preset),
                Some(50 * 60 + 7),
                Some(average),
                Some(average / 2),
                Some("9.4\u{a0}GB"),
                Some(history::Ending::ByItself),
                true,
            )
        })
        .collect();
    let mut screen = logs(now);
    screen.logs.games = games;
    screen
}

/// Logs with one game recorded.
pub(crate) fn logs_one(now: SystemTime) -> Screen {
    let mut screen = logs(now);
    screen.logs.games = vec![game(
        now,
        3,
        "larp",
        "v1.3.0",
        Some("High"),
        Some(14 * 60),
        Some(60),
        Some(52),
        Some("9.4\u{a0}GB"),
        Some(history::Ending::Crashed),
        true,
    )];
    screen
}

/// Logs with sixty games recorded.
pub(crate) fn logs_sixty(now: SystemTime) -> Screen {
    logs_games(now, 60)
}

/// Logs with the chosen game's report shown in the box.
pub(crate) fn logs_report(now: SystemTime) -> Screen {
    let mut screen = logs_one(now);
    let text = "SixStar's report of a run.\nRead it before you share it.\n\
                run: 2026-12-24 14:22 UTC, 14 min, ended by itself\n\
                build: larp v1.3.0\n\
                average: 60 FPS\n\
                the log of this run (sixstar-run-000001.log):\nthe game started\n";
    screen.logs.showing_report = true;
    screen.logs.report = Report {
        state: ReportState::Ready(Box::new(ReportView {
            text: text.into(),
            lines: LogLines::new(text.to_owned()),
            log_kept: true,
            copied: None,
            saving: false,
            note: None,
        })),
    };
    screen
}

/// What a screen reader calls a game's row on the Logs page.
pub(crate) fn row_name(game: &Game, first: &str, second: &str) -> String {
    let mut parts = Vec::new();
    for part in [first, second] {
        if !part.is_empty() {
            parts.push(part.to_owned());
        }
    }
    if let Some(average) = &game.average {
        parts.push(format!("average {average} FPS"));
    }
    if let Some(lowest) = &game.lowest {
        parts.push(format!("lowest {lowest} FPS"));
    }
    if let Some(memory) = &game.video_memory {
        parts.push(format!("video memory {memory}"));
    }
    parts.join(", ")
}

/// Logs with one game whose log is no longer kept: it opens on its report, saying so.
pub(crate) fn logs_no_log(now: SystemTime) -> Screen {
    let mut screen = logs_one(now);
    screen.logs.games[0].has_log = false;
    let text = "SixStar's report of a run.\nRead it before you share it.\n\
                run: 2026-12-24 14:22 UTC, 14 min, ended by itself\n\
                build: larp v1.3.0\n\
                average: 60 FPS\n\
                the log of this run is no longer kept.\n";
    screen.logs.showing_report = true;
    screen.logs.report = Report {
        state: ReportState::Ready(Box::new(ReportView {
            text: text.into(),
            lines: LogLines::new(text.to_owned()),
            log_kept: false,
            copied: None,
            saving: false,
            note: None,
        })),
    };
    screen
}

/// The comparison groups of a sample: two presets of one build with `counts` sessions each.
pub(crate) fn compare_screen(now: SystemTime, low: usize, high: usize, spread: bool) -> Screen {
    let mut screen = logs(now);
    let line = |one: &str, other: &str| match (low, high, spread) {
        (low, high, _) if low < 3 || high < 3 => {
            format!("Too few runs to tell between {one} and {other}.")
        }
        (_, _, true) => format!("The runs spread too much to tell between {one} and {other}."),
        _ => format!("{one} is 12 FPS faster than {other} (60 against 48 FPS average)."),
    };
    let high_title = "larp v1.3.0 - High";
    let low_title = "larp v1.3.0 - Balanced";
    screen.logs.groups = vec![
        Group {
            build: "larp".into(),
            version: "v1.3.0".into(),
            preset: Some("High".into()),
            count: high,
            lowest: if spread { "53".into() } else { "55".into() },
            highest: "68".into(),
            lines: vec![line(high_title, low_title)],
        },
        Group {
            build: "larp".into(),
            version: "v1.3.0".into(),
            preset: Some("Balanced".into()),
            count: low,
            lowest: if spread { "45".into() } else { "40".into() },
            highest: if spread { "54".into() } else { "50".into() },
            lines: Vec::new(),
        },
    ];
    screen.logs.comparing = true;
    screen
}
