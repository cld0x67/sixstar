//! The six pictures of the README, each an honest state of the window: its texts, versions, sizes
//! and preset names come from the program and its built-in list, or are copied letter for letter
//! and cited in the report. Throwaway: run once, never kept.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sixstar::engine::list::{Larp, List, Overrides, Size, System};
use sixstar::engine::preset::{self, Card, Computer, PresetRef, graphics as preset_graphics};
use sixstar::engine::state::Settings;
use sixstar::engine::watch::utc_time;
use sixstar::ui::{
    BackupRow, BuildCard, BuildOffer, BuildRef, BuildSource, Builds, Getting, GraphicsSettings,
    LastGame, ModCard, Mods, Origin, Page, Picture, PlayTime, Progress, Readiness, Reason,
    Recommended, SaveState, SavesPage, Screen, Section, SetCard, Slot, Stage, Step, UntestedCard,
};

use crate::common::screens::{self, SIZES};
use crate::opened::Opened;

/// The sample card the preset is picked for: 16 GB of video memory, from no maker the list names.
/// The list keeps the one tested card of its own, so on Linux the window marks this sample card
/// untested.
const CARD: &str = "sample card";
const CARD_MEMORY_GB: u32 = 16;
/// The dots of the interface at the pictures' scale of 2: 2000 by 1360 for a 1000 by 680 window.
const SCALE: f32 = 2.0;

/// In a download's own work, in thousandths: the bytes, the check and unpacking's share
/// (`src/ui/launcher.rs` `DOWNLOADED`, `CHECKED`, `PART_DONE`).
const PART_DONE: u16 = 1000;
const DOWNLOADED: u16 = 850;

/// The bytes of Proton's download that are here when the first-start picture is drawn, and how long
/// the first new byte has taken to come in, which the time left is measured over.
const PROTON_DOWNLOADED: u64 = 300_000_000;
const DOWNLOAD_ELAPSED: Duration = Duration::from_mins(2);

/// The size of each backup and of the save set "Second try".
const BACKUP_BYTES: u64 = 13_500_000;

fn pictures() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("window/readme");
    fs::create_dir_all(&dir).expect("create the picture directory");
    dir
}

/// Draws `screen` in a fresh 1000 by 680 window at twice the dots, with the pointer out of the way
/// and no focus ring, and writes it as `name.ppm`.
fn capture(name: &str, screen: &Screen) {
    let (width, height) = (SIZES[0].0 * 2, SIZES[0].1 * 2);
    let opened = Opened::new(screen, SIZES[0]);
    opened.headless.set_scale(SCALE);
    opened.headless.resize(width, height);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    let picture = opened.headless.picture(width, height);
    picture.write(&pictures().join(format!("{name}.ppm")));
}

/// The card the preset is picked for: a sample 16 GB card on a 1440p desktop.
fn computer() -> Computer {
    Computer {
        card: Some(Card {
            name: CARD.to_owned(),
            maker: None,
            video_memory: Some(u64::from(CARD_MEMORY_GB) << 30),
        }),
        ram: Some(32 << 30),
        threads: Some(16),
        display: Some(Size {
            width: 2560,
            height: 1440,
        }),
    }
}

/// The Linux larp that the built-in list names.
fn linux_larp(list: &List) -> &Larp {
    list.larp
        .iter()
        .find(|larp| larp.system == System::Linux)
        .expect("a Linux larp in the list")
}

fn larp_version(list: &List) -> &str {
    linux_larp(list).version.as_str()
}

/// The preset SixStar picks for the picture's computer, with its launch under default settings.
fn preset_for<'a>(list: &'a List, settings: &'a Settings) -> (preset::Chosen<'a>, preset::Launch) {
    let computer = computer();
    let (chosen, launch) = preset::for_start(Some(list), &computer, settings);
    let chosen = chosen.expect("a preset picked for the card");
    assert!(
        matches!(&chosen, preset::Chosen::Listed(picked) if picked.advice.is_empty()),
        "the computer has the memory and threads for busy scenes"
    );
    (chosen, launch)
}

/// The preset on Play and the Graphics page, as `src/ui/launcher/picture.rs` `picture_shown`
/// builds it for the sample computer.
fn picture_of(list: &List) -> Picture {
    let computer = computer();
    let settings = Settings::default();
    let (chosen, launch) = preset_for(list, &settings);
    let preset = match chosen.preset() {
        PresetRef::Listed(preset) => preset,
        PresetRef::Own(_) => panic!("no own preset"),
    };
    assert!(
        preset::short(&computer, preset, &launch).is_none(),
        "the 16 GB card has the video memory the preset needs"
    );
    assert!(
        preset::frames(preset, computer.card.as_ref()).is_none(),
        "the built-in list measures no frames"
    );
    let index = list
        .presets
        .iter()
        .position(|listed| listed.id == preset.id)
        .expect("the picked preset is one of the list's");
    Picture {
        profiles: list
            .presets
            .iter()
            .map(|listed| listed.name.clone())
            .collect(),
        own: vec![false; list.presets.len()],
        chosen: index,
        reason: Reason::PickedFor {
            card: CARD.to_owned(),
            memory_gb: CARD_MEMORY_GB,
        },
        recommended: Some(Recommended {
            profile: index,
            card: CARD.to_owned(),
            memory_gb: CARD_MEMORY_GB,
        }),
        line: Some(preset.line.clone()),
        short: None,
        frames: None,
        advice: Vec::new(),
    }
}

/// The README's folder and exe: the chosen folder, and the exe found inside it.
fn game_slots() -> (Slot, Slot) {
    (
        Slot::Filled {
            path: PathBuf::from("/mnt/games/my-game"),
            origin: Origin::Chosen,
        },
        Slot::Filled {
            path: PathBuf::from("/mnt/games/my-game/game.exe"),
            origin: Origin::FoundInside,
        },
    )
}

/// larp's official release alone, as the built-in list names it, not on the computer yet.
fn official_only(list: &List) -> Builds {
    Builds {
        cards: vec![BuildCard::official(Some(larp_version(list).to_owned()), false)],
        ..Builds::default()
    }
}

/// The window before any game was played: both paths found, the check answered, and larp's
/// official release not downloaded yet.
fn fresh(list: &List) -> Screen {
    let (folder, exe) = game_slots();
    let mut screen = screens::found();
    screen.folder = folder;
    screen.exe = exe;
    screen.check_answered = true;
    screen.untested_card = Some(UntestedCard);
    screen.picture = picture_of(list);
    screen.builds = official_only(list);
    screen
}

/// The builds after the update check asked the maker of Gimzzy Larp for its newest release.
fn builds_page(list: &List, larp_installed: bool) -> Builds {
    Builds {
        cards: vec![
            BuildCard::official(Some(larp_version(list).to_owned()), larp_installed),
            BuildCard {
                id: BuildRef::Id("gimzzy-larp".to_owned()),
                name: "Gimzzy Larp".to_owned(),
                line: "An experimental build based on larp and VIctory. Back up your saves before \
                       updating."
                    .to_owned(),
                source: BuildSource::Maker,
                version: None,
                installed: false,
                offer: Some(BuildOffer {
                    version: "V5-1".to_owned(),
                    size: 238_386_085,
                    repair: false,
                    changed: false,
                }),
                ask_first: true,
                work: None,
                problem: None,
            },
        ],
        consents: vec![String::new(), "1".to_owned()],
        ..Builds::default()
    }
}

/// The Mods page with one local mod of the person's own, switched on.
fn mods_page() -> Mods {
    Mods {
        cards: vec![ModCard {
            key: "local:1".to_owned(),
            name: "Photo mode".to_owned(),
            source: "Local".to_owned(),
            enabled: Some(true),
            ..ModCard::default()
        }],
        ..Mods::default()
    }
}

fn epoch_seconds(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// `time` at its minute, so that the dates the backup rows carry and their "days ago" stay true
/// however many seconds pass before the window reads the clock.
fn whole_minute(time: SystemTime) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(epoch_seconds(time) / 60 * 60)
}

/// A backup's date as the backup list writes it (`src/engine/saves/store.rs` `date`), to the
/// second, at the whole minute the test chooses.
fn backup_date(seconds: u64) -> String {
    let minute = utc_time(seconds);
    let minute = minute.strip_suffix(" UTC").expect("a UTC time from the program");
    format!("{minute}:00 UTC")
}

/// A size as the Saves page writes it (`src/ui/saves.rs` `size`).
fn saves_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let (unit, label) = if bytes < 1 << 20 {
        (1024, "KB")
    } else if bytes < 1 << 30 {
        (1 << 20, "MB")
    } else {
        (1 << 30, "GB")
    };
    format!("{}.{} {label}", bytes / unit, bytes % unit * 10 / unit)
}

/// A made-up SHA-256, as the backup and save-set records carry.
fn digest(mark: u8) -> String {
    format!("{mark:02x}").repeat(32)
}

/// The Saves page after three games: their three shared backups, the shared saves in use, and the
/// named set "Second try".
fn saves_page(list: &List, now: SystemTime) -> SavesPage {
    let version = larp_version(list);
    let backup = |days: u64, id: String| {
        let made = now
            .checked_sub(Duration::from_hours(days * 24))
            .expect("a time after 1970");
        BackupRow {
            id,
            date: backup_date(epoch_seconds(made)),
            ago: format!("{days} days ago"),
            bytes: BACKUP_BYTES,
            detail: format!("After playing larp {version}"),
            set: "Shared saves".to_owned(),
            work: String::new(),
            problem: String::new(),
            done: String::new(),
        }
    };
    let shared = saves_size(BACKUP_BYTES);
    let second = format!("{shared}  /  Copied from Shared saves, 1 day ago");
    let named = digest(4);
    SavesPage {
        request: 1,
        state: SaveState::Ready,
        build: "larp (official)".to_owned(),
        stored: vec!["larp (official)".to_owned()],
        progress: true,
        rows: vec![
            backup(2, digest(1)),
            backup(4, digest(2)),
            backup(6, digest(3)),
        ],
        sets: vec![
            SetCard {
                key: "shared".to_owned(),
                receipt: "shared".to_owned(),
                title: "Shared saves".to_owned(),
                second: shared,
                in_play: true,
                progress: true,
                copy: true,
                export: true,
                ..SetCard::default()
            },
            SetCard {
                key: "named:1".to_owned(),
                receipt: format!("named:{named}"),
                title: "Second try".to_owned(),
                second,
                progress: true,
                copy: true,
                rename: true,
                export: true,
                delete: true,
                use_right: true,
                ..SetCard::default()
            },
        ],
        seen: true,
        ..SavesPage::default()
    }
}

/// The window after 14 hours of play: everything ready, all six stars full, and the three figures.
fn after_playing(list: &List) -> Screen {
    let now = whole_minute(SystemTime::now());
    let total = download_total(list);
    let mut screen = fresh(list);
    screen.ready = Readiness {
        checked: true,
        have: total,
        total,
    };
    screen.builds = builds_page(list, true);
    screen.mods = mods_page();
    screen.saves = saves_page(list, now);
    screen.play_time = Some(PlayTime {
        total: 14 * 3600,
        last: now.checked_sub(Duration::from_hours(48)).expect("a time after 1970"),
    });
    screen.last_game = Some(LastGame {
        average: 60,
        lowest: 52,
        video_memory: Some("9.4\u{a0}GB".to_owned()),
    });
    screen
}

/// The first start's parts in the order the setup works on them, with the window's names
/// (`src/ui/words.rs` `part_name`, `part_label`): larp, Proton, umu, SDL3, the shader compiler,
/// umu's runtime and the Windows folder.
fn first_start_parts(list: &List) -> Vec<(String, u64)> {
    let larp = linux_larp(list);
    let (larp_version, proton_version, umu_version) = (
        &larp.version,
        &list.proton.version,
        &list.umu.version,
    );
    vec![
        (format!("larp {larp_version}"), larp.file.size),
        (format!("Proton {proton_version}"), list.proton.files[0].size),
        (format!("umu {umu_version}"), list.umu.files[0].size),
        ("Controller support".to_owned(), list.sdl3.files[0].size),
        ("Shader compiler".to_owned(), list.d3dcompiler.files[0].size),
        ("Proton runtime".to_owned(), list.umu.files[1].size),
        ("Windows folder".to_owned(), 0),
    ]
}

/// The bytes of all the parts the first Play downloads, as the setup's plan sums them.
fn download_total(list: &List) -> u64 {
    first_start_parts(list).iter().map(|(_, size)| *size).sum()
}

/// The share of the whole first start done, in thousandths, as `Gotten::share` counts it
/// (`src/ui/launcher.rs`): a part weighs 100 times its download plus a hundredth of all downloads,
/// four hundredths for the Windows folder, which is made and not downloaded.
fn gotten_share(parts: &[(String, u64)], done: &[u16]) -> u16 {
    let total: u64 = parts.iter().map(|(_, size)| *size).sum();
    let hundredth = u128::from(total.max(1));
    let (mut done_work, mut all_work) = (0_u128, 0_u128);
    for ((name, size), &part_done) in parts.iter().zip(done) {
        let beside: u8 = if name.as_str() == "Windows folder" { 4 } else { 1 };
        let weight = 100 * u128::from(*size) + u128::from(beside) * hundredth;
        all_work += weight * u128::from(PART_DONE);
        done_work += weight * u128::from(part_done.min(PART_DONE));
    }
    let share = done_work * 1000 / all_work;
    u16::try_from(share).map_or(PART_DONE - 1, |share| share.min(PART_DONE - 1))
}

/// Play during the first start: larp's files are here and Proton is downloading.
fn getting_ready_screen(list: &List) -> Screen {
    let parts = first_start_parts(list);
    let total: u64 = parts.iter().map(|(_, size)| *size).sum();
    let received = parts[0].1 + PROTON_DOWNLOADED;
    let left = u128::from(total.saturating_sub(received)) * DOWNLOAD_ELAPSED.as_millis();
    let seconds = u64::try_from(left / u128::from(received) / 1000).unwrap_or(u64::MAX);
    let minutes = seconds.div_ceil(60).max(1);
    let proton_total = parts[1].1;
    let proton_work = u128::from(PROTON_DOWNLOADED) * u128::from(DOWNLOADED);
    let proton_done = u16::try_from(proton_work / u128::from(proton_total))
        .expect("Proton's share of its own download");
    let steps = parts
        .iter()
        .enumerate()
        .map(|(index, (name, size))| Step {
            name: name.clone(),
            progress: match index {
                0 => Progress::Done,
                1 => Progress::Active {
                    done: PROTON_DOWNLOADED,
                    total: *size,
                },
                _ => Progress::Waiting,
            },
        })
        .collect();
    let done = [PART_DONE - 1, proton_done, 0, 0, 0, 0, 0];
    let mut screen = fresh(list);
    screen.stage = Stage::Getting(Getting {
        share: gotten_share(&parts, &done),
        left: Some(format!("~{minutes} min to download, then 10 to 30 min for shaders.")),
        steps,
    });
    screen.ready = Readiness {
        checked: true,
        have: received,
        total,
    };
    screen.saves = SavesPage {
        state: SaveState::Busy,
        build: "larp (official)".to_owned(),
        ..SavesPage::default()
    };
    screen
}

#[test]
fn play() {
    let list = screens::built_in();
    let screen = after_playing(&list);
    capture("play", &screen);
}

#[test]
fn getting_ready() {
    let list = screens::built_in();
    let screen = getting_ready_screen(&list);
    capture("getting-ready", &screen);
}

#[test]
fn graphics() {
    let list = screens::built_in();
    let mut screen = after_playing(&list);
    screen.page = Page::Settings(Section::Graphics);
    let changes = BTreeMap::from([("LARP_FRAME_RATE".to_owned(), "75".to_owned())]);
    let settings = Settings::default();
    let (chosen, _) = preset_for(&list, &settings);
    let preset = match chosen.preset() {
        PresetRef::Listed(preset) => preset,
        PresetRef::Own(_) => panic!("no own preset"),
    };
    let computer = computer();
    let own = sixstar::engine::launch::graphics::own_defaults(None, Path::new(""));
    let mut page = GraphicsSettings::from_engine(
        &preset_graphics(
            Overrides::strict(),
            Some(PresetRef::Listed(preset)),
            &computer,
            &changes,
            &own,
        ),
        false,
        &changes,
    );
    page.changed = true;
    screen.more.graphics = Box::new(page);
    capture("graphics", &screen);
}

#[test]
fn builds() {
    let list = screens::built_in();
    let mut screen = after_playing(&list);
    screen.page = Page::Builds;
    capture("builds", &screen);
}

#[test]
fn mods() {
    let list = screens::built_in();
    let mut screen = after_playing(&list);
    screen.page = Page::Mods;
    capture("mods", &screen);
}

#[test]
fn saves() {
    let list = screens::built_in();
    let mut screen = after_playing(&list);
    screen.page = Page::Saves;
    capture("saves", &screen);
}
