//! The frames a preset is shown with: the run on this card, or another card's run as an estimate.

use serde_json::{Value, json};
use sixstar::engine::list::{CardMaker, List};
use sixstar::engine::preset::{Frames, frames};

use crate::{card, list, preset};

/// A measured run on `card`, with `frames` average frames a second.
fn run(card: &str, frames: f64, machine: &str, name: &str) -> Value {
    json!({
        "frames": frames,
        "lowest": frames / 2.0,
        "video_memory": 10240,
        "ram": 16384,
        "processor_load": 50.0,
        "machine": machine,
        "card": card,
        "run": name,
    })
}

/// A list whose one preset has these measured runs.
fn with_runs(runs: Vec<Value>) -> List {
    let mut only = preset("balanced", 7000, Some(9000), json!([]));
    only["measured"] = Value::Array(runs);
    list(json!([only]), json!([]))
}

fn shown(frames: f64, card: &str, machine: &str, measured: bool) -> Frames {
    Frames {
        frames,
        card: card.to_owned(),
        machine: machine.to_owned(),
        measured,
    }
}

#[test]
fn first_run_on_this_cards_model_reads_as_measured() {
    let list = with_runs(vec![
        run(
            "NVIDIA GeForce RTX 4090",
            41.5,
            "RTX 4090, Ryzen 7 7800X3D",
            "other-card",
        ),
        run(
            "AMD Radeon RX 7900 XTX",
            56.8,
            "RX 7900 XTX, Ryzen 9 7900X",
            "night-1",
        ),
        run(
            "AMD Radeon RX 7900 XTX",
            59.0,
            "RX 7900 XTX, Ryzen 9 7900X",
            "night-2",
        ),
    ]);
    let gpu = card(
        "AMD Radeon RX 7900 XTX (RADV NAVI31)",
        Some(CardMaker::Amd),
        Some(24560),
    );
    assert_eq!(
        frames(&list.presets[0], Some(&gpu)),
        Some(shown(
            56.8,
            "AMD Radeon RX 7900 XTX",
            "RX 7900 XTX, Ryzen 9 7900X",
            true,
        ))
    );
}

#[test]
fn another_model_or_part_of_the_model_text_is_not_measured() {
    let cases = [
        (
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900 XTX",
            true,
        ),
        (
            "AMD Radeon RX 7900 XT (RADV NAVI31)",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900 XTX",
            false,
        ),
        (
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900 XT",
            false,
        ),
        (
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900",
            false,
        ),
        (
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            Some(CardMaker::Amd),
            "Radeon RX 7900 XTX",
            false,
        ),
        (
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900 XTX 24GB",
            false,
        ),
        (
            "AMD Radeon RX 7900 XTX",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900 XTX",
            true,
        ),
        (
            "AMD Radeon 890M (RADV GFX1150)",
            Some(CardMaker::Amd),
            "AMD Radeon 890M",
            true,
        ),
        (
            "AMD Radeon 890M (RADV GFX1150)",
            Some(CardMaker::Amd),
            "AMD Radeon RX 7900 XTX",
            false,
        ),
        (
            "Intel(R) Arc(TM) B580 Graphics",
            Some(CardMaker::Intel),
            "Intel(R) Arc(TM) B580 Graphics",
            true,
        ),
        (
            "Intel(R) Arc(TM) B580 Graphics",
            Some(CardMaker::Intel),
            "Intel(R) Arc(TM)",
            false,
        ),
        (
            "Intel(R) UHD Graphics 770",
            Some(CardMaker::Intel),
            "Intel(R) UHD Graphics 770",
            true,
        ),
        (
            "NVIDIA GeForce RTX 4090",
            Some(CardMaker::Nvidia),
            "NVIDIA GeForce RTX 4090",
            true,
        ),
        (
            "NVIDIA GeForce RTX 4090",
            Some(CardMaker::Nvidia),
            "NVIDIA GeForce RTX 4080",
            false,
        ),
        ("Card ending in )", None, "Card ending in )", true),
    ];
    for (driver, maker, measurement, measured) in cases {
        let list = with_runs(vec![run(measurement, 47.5, "Test PC, 32 GB", "night-1")]);
        let gpu = card(driver, maker, Some(24560));
        assert_eq!(
            frames(&list.presets[0], Some(&gpu)),
            Some(shown(47.5, measurement, "Test PC, 32 GB", measured)),
            "{driver} against {measurement}"
        );
    }
}

#[test]
fn no_card_or_another_card_reads_the_first_run_as_an_estimate() {
    let list = with_runs(vec![
        run(
            "AMD Radeon RX 6800 XT",
            33.25,
            "RX 6800 XT, Ryzen 5 5600X",
            "older-run",
        ),
        run(
            "NVIDIA GeForce RTX 4090",
            71.0,
            "RTX 4090, Ryzen 7 7800X3D",
            "later-run",
        ),
    ]);
    let other = card(
        "AMD Radeon RX 7900 XTX (RADV NAVI31)",
        Some(CardMaker::Amd),
        Some(24560),
    );
    let unknown = card("Some Unnamed GPU", None, None);
    for gpu in [None, Some(&unknown), Some(&other)] {
        assert_eq!(
            frames(&list.presets[0], gpu),
            Some(shown(
                33.25,
                "AMD Radeon RX 6800 XT",
                "RX 6800 XT, Ryzen 5 5600X",
                false,
            )),
            "{gpu:?}"
        );
    }
}

#[test]
fn preset_without_measured_runs_gives_none() {
    let omitted = list(
        json!([preset("balanced", 7000, Some(9000), json!([]))]),
        json!([]),
    );
    let empty = with_runs(Vec::new());
    let gpu = card(
        "AMD Radeon RX 7900 XTX (RADV NAVI31)",
        Some(CardMaker::Amd),
        Some(24560),
    );
    for list in [&omitted, &empty] {
        assert_eq!(frames(&list.presets[0], Some(&gpu)), None);
        assert_eq!(frames(&list.presets[0], None), None);
    }
}
