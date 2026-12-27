//! The computer the system check described: what the presets are picked for, built from the report.

use std::collections::BTreeMap;

use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker, Report, SystemFacts};
use sixstar::engine::list::{CardMaker, Overrides, Size};
use sixstar::engine::preset::{Advice, Computer, Launch, Reason, Short, pick, short};

use crate::built_in::built_in;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const NAME: &str = "AMD Radeon RX 7900 XTX (RADV NAVI31)";

fn card(name: &str, maker: Maker, mebibytes: u64) -> Card {
    Card {
        name: name.to_owned(),
        maker,
        kind: Kind::Own,
        video_memory: mebibytes * MIB,
        driver: Driver {
            id: DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

/// The report's largest detected display and online threads are the preset's input: a 24 GB card
/// chosen Very High plans automatic 4K on a reported 4K display and is not short of its 8594 MiB
/// need; an 8 GB card on the same display plans 1440p and is not short of its 7519 MiB need,
/// while an explicit 4K override on that card needs 8594 and warns; a missing display or thread
/// count stays absent for the window's fallback.
#[test]
fn the_reported_display_and_threads_are_the_presets_own() {
    let list = built_in();
    let described = report(
        Some(card("AMD Radeon RX 6600", Maker::Amd, 24_576)),
        Some(64 * GIB),
        Some(24),
        Some((3840, 2160)),
    );
    let computer = Computer::of(&described);
    assert_eq!(
        computer.display,
        Some(Size {
            width: 3840,
            height: 2160
        })
    );
    assert_eq!(computer.threads, Some(24));
    let picked = pick(&list, &computer, Some("very-high")).unwrap();
    let launch = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &computer,
        &BTreeMap::new(),
    );
    assert_eq!(launch.value("LARP_RESOLUTION"), Some("3840x2160"));
    assert_eq!(short(&computer, picked.preset, &launch), None);

    let eight = Computer::of(&report(
        Some(card("AMD Radeon RX 6600", Maker::Amd, 8192)),
        Some(64 * GIB),
        Some(24),
        Some((3840, 2160)),
    ));
    let picked = pick(&list, &eight, Some("very-high")).unwrap();
    let launch = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &eight,
        &BTreeMap::new(),
    );
    assert_eq!(launch.value("LARP_RESOLUTION"), Some("2560x1440"));
    assert_eq!(short(&eight, picked.preset, &launch), None);

    let override_4k = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "3840x2160".to_owned())]);
    let launch = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &eight,
        &override_4k,
    );
    assert_eq!(launch.value("LARP_RESOLUTION"), Some("3840x2160"));
    assert_eq!(
        short(&eight, picked.preset, &launch),
        Some(Short {
            card: "AMD Radeon RX 6600".to_owned(),
            found: 8192 << 20,
            output: Size {
                width: 3840,
                height: 2160
            },
            needed: 8594
        })
    );

    let small = Computer::of(&report(
        Some(card("AMD Radeon RX 6600", Maker::Amd, 8192)),
        Some(64 * GIB),
        Some(24),
        Some((1920, 1080)),
    ));
    let picked = pick(&list, &small, Some("very-high")).unwrap();
    let launch = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &small,
        &BTreeMap::new(),
    );
    assert_eq!(launch.value("LARP_RESOLUTION"), Some("1920x1080"));
    assert_eq!(short(&small, picked.preset, &launch), None);

    let bare = Computer::of(&report(
        Some(card("AMD Radeon RX 6600", Maker::Amd, 8192)),
        Some(64 * GIB),
        None,
        None,
    ));
    assert_eq!((bare.display, bare.threads), (None, None));
}

/// A report that picked `card`, on a computer of `memory` bytes and `threads` threads, shown on a
/// display of `display`.
fn report(
    card: Option<Card>,
    memory: Option<u64>,
    threads: Option<u32>,
    display: Option<(u32, u32)>,
) -> Report {
    Report {
        cards: card.iter().cloned().collect(),
        card,
        wayland: None,
        memory,
        threads,
        display: display.map(|(width, height)| Size { width, height }),
        system: SystemFacts::default(),
        problems: Vec::new(),
    }
}

fn found(mebibytes: u64, display: Option<(u32, u32)>) -> Computer {
    Computer::of(&report(
        Some(card(NAME, Maker::Amd, mebibytes)),
        Some(64 * GIB),
        Some(24),
        display,
    ))
}

#[test]
fn the_computer_is_the_reports_card_memory_threads_and_display() {
    assert_eq!(
        found(24_576, Some((3840, 2160))),
        Computer {
            card: Some(sixstar::engine::preset::Card {
                name: NAME.to_owned(),
                maker: Some(CardMaker::Amd),
                video_memory: Some(24_576 * MIB),
            }),
            ram: Some(64 * GIB),
            threads: Some(24),
            display: Some(Size {
                width: 3840,
                height: 2160
            }),
        }
    );
    // A card whose memory the driver did not say has none: absent, never 0.
    let silent = Computer::of(&report(
        Some(card("A card", Maker::Nvidia, 0)),
        None,
        None,
        None,
    ));
    assert_eq!(
        silent.card.as_ref().map(|card| card.video_memory),
        Some(None)
    );
    assert_eq!(
        silent.card.as_ref().map(|card| card.maker),
        Some(Some(CardMaker::Nvidia))
    );
    assert_eq!(
        (silent.ram, silent.threads, silent.display),
        (None, None, None)
    );
    assert_eq!(
        Computer::of(&report(None, None, None, None)),
        Computer::default()
    );
}

/// On a 3840x2160 display a 24 GB card plans Very High at 3840x2160, on a 1920x1080 display Very
/// High at 1920x1080; with no card the lightest preset counts.
#[test]
fn the_detected_computer_plans_the_preset_at_the_displays_size() {
    let list = built_in();
    let plan = |mebibytes: Option<u64>, display: Option<(u32, u32)>| {
        let computer = match mebibytes {
            Some(mebibytes) => found(mebibytes, display),
            None => Computer::of(&report(None, Some(64 * GIB), Some(24), display)),
        };
        let picked = pick(&list, &computer, None).unwrap();
        let launch = Launch::new(
            Overrides::strict(),
            Some(picked.preset),
            &computer,
            &BTreeMap::new(),
        );
        assert_eq!(launch.unusable, []);
        (
            picked.preset.id.clone(),
            launch.value("LARP_RESOLUTION").map(str::to_owned),
            picked.reason,
        )
    };
    assert_eq!(
        plan(Some(24_576), Some((3840, 2160))),
        (
            "very-high".to_owned(),
            Some("3840x2160".to_owned()),
            Reason::Card {
                name: NAME.to_owned(),
                video_memory: 24_576 * MIB
            }
        )
    );
    assert_eq!(
        plan(Some(24_576), Some((2560, 1440))),
        (
            "very-high".to_owned(),
            Some("2560x1440".to_owned()),
            Reason::Card {
                name: NAME.to_owned(),
                video_memory: 24_576 * MIB
            }
        )
    );
    assert_eq!(
        plan(Some(24_576), Some((1920, 1080))),
        (
            "very-high".to_owned(),
            Some("1920x1080".to_owned()),
            Reason::Card {
                name: NAME.to_owned(),
                video_memory: 24_576 * MIB
            }
        )
    );
    // Without a display, a choice for a display size keeps larp's own value.
    assert_eq!(plan(Some(24_576), None).1, Some("1920x1080".to_owned()));
    assert_eq!(
        plan(None, Some((3840, 2160))),
        (
            "very-low".to_owned(),
            Some("1280x720".to_owned()),
            Reason::Unknown { card: None }
        )
    );
}

/// The built-in list's limits, with a card the check found: at a limit the preset it begins counts,
/// above every limit the last, and memory nobody said the lightest.
#[test]
fn the_detected_cards_memory_picks_by_the_lists_limits() {
    let list = built_in();
    for (mebibytes, id) in [
        (0_u64, "very-low"),
        (5499, "very-low"),
        (5500, "low"),
        (6999, "low"),
        (7000, "balanced"),
        (9000, "high"),
        (13500, "very-high"),
        (1 << 20, "very-high"),
    ] {
        assert_eq!(
            pick(&list, &found(mebibytes, None), None)
                .unwrap()
                .preset
                .id,
            id,
            "{mebibytes} MiB"
        );
    }
    let silent = Computer::of(&report(
        Some(card("A card", Maker::Amd, 0)),
        None,
        None,
        None,
    ));
    let picked = pick(&list, &silent, None).unwrap();
    assert_eq!(picked.preset.id, "very-low");
    assert_eq!(
        picked.reason,
        Reason::Unknown {
            card: Some("A card".to_owned())
        }
    );
}

/// 16 GiB or less is little RAM and 8 threads or fewer are few, as the check found them; 64 GiB and
/// 24 threads are neither, and the preset stays the card's.
#[test]
fn the_detected_memory_and_threads_give_advice_and_leave_the_preset() {
    let list = built_in();
    let advice = |ram: u64, threads: u32| {
        let computer = Computer::of(&report(
            Some(card(NAME, Maker::Amd, 24_576)),
            Some(ram),
            Some(threads),
            None,
        ));
        let picked = pick(&list, &computer, None).unwrap();
        assert_eq!(picked.preset.id, "very-high");
        picked.advice
    };
    assert_eq!(
        advice(16 * GIB, 8),
        [Advice::LittleRam(16 * GIB), Advice::FewThreads(8)]
    );
    assert_eq!(advice(8 * GIB, 16), [Advice::LittleRam(8 * GIB)]);
    assert_eq!(advice(16 * GIB + 1, 9), []);
    assert_eq!(advice(64 * GIB, 24), []);
}
