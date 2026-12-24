//! Frame generation in the built-in High and Very High presets, and a person turning it on.

use std::collections::BTreeMap;

use sixstar::engine::list::{CardMaker, Overrides, Preset};
use sixstar::engine::preset::{Card, Launch};

use crate::built_in::{built_in, labelled};
use crate::{card, computer};

/// What larp is started with by the built-in preset `id`, each setting as `name=value` and its
/// source, over the person's `changes`.
fn started(id: &str, card: Card, display: (u32, u32), changes: &[(&str, &str)]) -> Vec<String> {
    let list = built_in();
    let computer = computer(Some(card), Some(display));
    let preset: &Preset = list
        .presets
        .iter()
        .find(|preset| preset.id == id)
        .unwrap_or_else(|| panic!("the built-in list has the preset {id}"));
    let changes: BTreeMap<String, String> = changes
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let launch = Launch::new(Overrides::strict(), Some(preset), &computer, &changes);
    assert_eq!(launch.unusable, []);
    labelled(&launch)
}

type Case = (&'static str, Card, (u32, u32), &'static [&'static str]);

#[test]
fn amd_frame_generation_is_off_in_high_and_very_high() {
    let cases: [Case; 16] = [
        (
            "high",
            card("AMD Radeon RX 5700 XT", Some(CardMaker::Amd), Some(8176)),
            (1920, 1080),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=1920x1080 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card(
                "AMD Radeon RX 6700 XT (RADV NAVI22)",
                Some(CardMaker::Amd),
                Some(12288),
            ),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card(
                "AMD Radeon RX 7700 XT (RADV NAVI32)",
                Some(CardMaker::Amd),
                Some(12288),
            ),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card(
                "AMD Radeon RX 9070 XT (RADV GFX1201)",
                Some(CardMaker::Amd),
                Some(16304),
            ),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card("AMD Radeon RX 580 Series", Some(CardMaker::Amd), Some(8192)),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card(
                "NVIDIA GeForce RTX 3080",
                Some(CardMaker::Nvidia),
                Some(10240),
            ),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card(
                "NVIDIA GeForce RTX 4070",
                Some(CardMaker::Nvidia),
                Some(12282),
            ),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=2x (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "high",
            card(
                "NVIDIA GeForce RTX 5070",
                Some(CardMaker::Nvidia),
                Some(12288),
            ),
            (2560, 1440),
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=2x (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card("AMD Radeon RX 5700 XT", Some(CardMaker::Amd), Some(8176)),
            (1920, 1080),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=1920x1080 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card(
                "AMD Radeon RX 6800 XT (RADV NAVI21)",
                Some(CardMaker::Amd),
                Some(16384),
            ),
            (3840, 2160),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card(
                "AMD Radeon RX 7900 XTX (RADV NAVI31)",
                Some(CardMaker::Amd),
                Some(24560),
            ),
            (3840, 2160),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=3840x2160 (measured)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card(
                "AMD Radeon RX 9070 XT (RADV GFX1201)",
                Some(CardMaker::Amd),
                Some(16304),
            ),
            (3840, 2160),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card("AMD Radeon RX 580 Series", Some(CardMaker::Amd), Some(8192)),
            (1920, 1080),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=1920x1080 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card(
                "NVIDIA GeForce RTX 4080",
                Some(CardMaker::Nvidia),
                Some(16376),
            ),
            (3840, 2160),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=2x (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card(
                "NVIDIA GeForce RTX 5090",
                Some(CardMaker::Nvidia),
                Some(32760),
            ),
            (3840, 2160),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=3840x2160 (measured)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=2x (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            "very-high",
            card(
                "Intel(R) Arc(TM) B580 Graphics",
                Some(CardMaker::Intel),
                Some(12216),
            ),
            (3840, 2160),
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
    ];
    for (id, card, display, expected) in cases {
        let name = card.name.clone();
        let expected: Vec<String> = expected.iter().map(|&line| line.to_owned()).collect();
        assert_eq!(started(id, card, display, &[]), expected, "{id} {name}");
    }
}

/// Checks that the preset starts off on `card`, and that the person's change to `2x` reaches larp
/// with the FSR generator.
fn turns_on(id: &str, card: Card, display: (u32, u32), default: &[&str], on: &[&str]) {
    let name = card.name.clone();
    let owned = |lines: &[&str]| {
        lines
            .iter()
            .map(|&line| line.to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        started(id, card.clone(), display, &[]),
        owned(default),
        "default {id} {name}"
    );
    assert_eq!(
        started(id, card, display, &[("LARP_FRAME_GENERATION", "2x")]),
        owned(on),
        "changed {id} {name}"
    );
}

#[test]
fn person_turns_frame_generation_on_for_amd_in_high_and_very_high() {
    let high = [
        "--console=series-s (larp)",
        "LARP_RESOLUTION=2560x1440 (larp)",
        "LARP_UPSCALER=fsr (larp)",
        "LARP_UPSCALER_SCALE=quality (larp)",
        "LARP_TEXTURE_DETAIL=full (larp)",
        "LARP_FRAME_GENERATION=off (larp)",
        "LARP_FRAME_GENERATOR=fsr (larp)",
        "LARP_FRAME_RATE=60 (larp)",
        "LARP_DISPLAY_MODE=borderless (larp)",
    ];
    let high_on = [
        "--console=series-s (larp)",
        "LARP_RESOLUTION=2560x1440 (larp)",
        "LARP_UPSCALER=fsr (larp)",
        "LARP_UPSCALER_SCALE=quality (larp)",
        "LARP_TEXTURE_DETAIL=full (larp)",
        "LARP_FRAME_GENERATION=2x (person)",
        "LARP_FRAME_GENERATOR=fsr (larp)",
        "LARP_FRAME_RATE=60 (larp)",
        "LARP_DISPLAY_MODE=borderless (larp)",
    ];
    let very_high = [
        "--console=series-x (larp)",
        "LARP_RESOLUTION=3840x2160 (measured)",
        "LARP_UPSCALER=fsr (larp)",
        "LARP_UPSCALER_SCALE=quality (larp)",
        "LARP_TEXTURE_DETAIL=full (larp)",
        "LARP_FRAME_GENERATION=off (larp)",
        "LARP_FRAME_GENERATOR=fsr (larp)",
        "LARP_FRAME_RATE=60 (larp)",
        "LARP_DISPLAY_MODE=borderless (larp)",
    ];
    let very_high_on = [
        "--console=series-x (larp)",
        "LARP_RESOLUTION=3840x2160 (measured)",
        "LARP_UPSCALER=fsr (larp)",
        "LARP_UPSCALER_SCALE=quality (larp)",
        "LARP_TEXTURE_DETAIL=full (larp)",
        "LARP_FRAME_GENERATION=2x (person)",
        "LARP_FRAME_GENERATOR=fsr (larp)",
        "LARP_FRAME_RATE=60 (larp)",
        "LARP_DISPLAY_MODE=borderless (larp)",
    ];
    turns_on(
        "high",
        card(
            "AMD Radeon RX 6700 XT (RADV NAVI22)",
            Some(CardMaker::Amd),
            Some(12288),
        ),
        (2560, 1440),
        &high,
        &high_on,
    );
    turns_on(
        "high",
        card(
            "AMD Radeon RX 9070 XT (RADV GFX1201)",
            Some(CardMaker::Amd),
            Some(16304),
        ),
        (2560, 1440),
        &high,
        &high_on,
    );
    turns_on(
        "high",
        card("AMD Radeon RX 580 Series", Some(CardMaker::Amd), Some(8192)),
        (2560, 1440),
        &high,
        &high_on,
    );
    turns_on(
        "very-high",
        card(
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            Some(CardMaker::Amd),
            Some(24560),
        ),
        (3840, 2160),
        &very_high,
        &very_high_on,
    );
}

/// DLSS frame generation needs an RTX 40 card or newer, and larp never replaces a generator it was
/// told to use: below RTX 40 the preset names none, so larp takes one that works.
#[test]
fn person_turns_frame_generation_on_below_rtx_40_without_dlss_as_the_generator() {
    let high = |generation: &'static str| {
        [
            "--console=series-s (larp)",
            "LARP_RESOLUTION=2560x1440 (larp)",
            "LARP_UPSCALER=dlss (larp)",
            "LARP_UPSCALER_SCALE=quality (larp)",
            "LARP_TEXTURE_DETAIL=full (larp)",
            generation,
            "LARP_FRAME_RATE=60 (larp)",
            "LARP_REFLEX=boost (larp)",
            "LARP_DISPLAY_MODE=borderless (larp)",
        ]
    };
    for (name, mib) in [
        ("NVIDIA GeForce RTX 2080 Ti", 11264),
        ("NVIDIA GeForce RTX 3080", 10240),
    ] {
        turns_on(
            "high",
            card(name, Some(CardMaker::Nvidia), Some(mib)),
            (2560, 1440),
            &high("LARP_FRAME_GENERATION=off (larp)"),
            &high("LARP_FRAME_GENERATION=2x (person)"),
        );
    }
    let very_high = |generation: &'static str| {
        [
            "--console=series-x (larp)",
            "LARP_RESOLUTION=2560x1440 (larp)",
            "LARP_UPSCALER=dlss (larp)",
            "LARP_UPSCALER_SCALE=quality (larp)",
            "LARP_TEXTURE_DETAIL=full (larp)",
            generation,
            "LARP_FRAME_RATE=60 (larp)",
            "LARP_REFLEX=boost (larp)",
            "LARP_DISPLAY_MODE=borderless (larp)",
        ]
    };
    turns_on(
        "very-high",
        card(
            "NVIDIA GeForce RTX 3090",
            Some(CardMaker::Nvidia),
            Some(24576),
        ),
        (2560, 1440),
        &very_high("LARP_FRAME_GENERATION=off (larp)"),
        &very_high("LARP_FRAME_GENERATION=2x (person)"),
    );

    // From RTX 40 on, DLSS stays the generator.
    let rtx_40 = |generation: &'static str| {
        [
            "--console=series-s (larp)",
            "LARP_RESOLUTION=2560x1440 (larp)",
            "LARP_UPSCALER=dlss (larp)",
            "LARP_UPSCALER_SCALE=quality (larp)",
            "LARP_TEXTURE_DETAIL=full (larp)",
            generation,
            "LARP_FRAME_GENERATOR=dlss (larp)",
            "LARP_FRAME_RATE=60 (larp)",
            "LARP_REFLEX=boost (larp)",
            "LARP_DISPLAY_MODE=borderless (larp)",
        ]
    };
    turns_on(
        "high",
        card(
            "NVIDIA GeForce RTX 4070",
            Some(CardMaker::Nvidia),
            Some(12282),
        ),
        (2560, 1440),
        &rtx_40("LARP_FRAME_GENERATION=2x (larp)"),
        &rtx_40("LARP_FRAME_GENERATION=2x (person)"),
    );
}
