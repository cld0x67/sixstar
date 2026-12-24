//! What a preset needs at each output size it names, and the warning for a card with less.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sixstar::engine::list::{CardMaker, Fault, Lists, Overrides, Size};
use sixstar::engine::preset::{Computer, Launch, Reason, Short, pick, short};

use crate::built_in::built_in;
use crate::{BUILT_IN, KEY, card, computer, nowhere, preset};

const FHD: Size = Size {
    width: 1920,
    height: 1080,
};
const QHD: Size = Size {
    width: 2560,
    height: 1440,
};
const UHD: Size = Size {
    width: 3840,
    height: 2160,
};

fn need(output: Size, video_memory: u32) -> Value {
    json!({
        "output": { "width": output.width, "height": output.height },
        "video_memory": video_memory,
        "source": "round pre2, measured 2026-12-16"
    })
}

/// The figures of round `pre2`, card memory in use less larp's free heap, with their source.
#[test]
fn built_in_presets_carry_what_they_need_at_each_output_size() {
    let list = built_in();
    let needs: Vec<(String, Vec<(String, u32)>)> = list
        .presets
        .iter()
        .map(|preset| {
            (
                preset.id.clone(),
                preset
                    .needs
                    .iter()
                    .map(|need| {
                        (
                            format!("{}x{}", need.output.width, need.output.height),
                            need.video_memory,
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        needs,
        [
            ("very-low".to_owned(), vec![("1280x720".to_owned(), 4701)]),
            ("low".to_owned(), vec![("1920x1080".to_owned(), 4885)]),
            ("balanced".to_owned(), vec![("1920x1080".to_owned(), 5146)]),
            (
                "high".to_owned(),
                vec![
                    ("1920x1080".to_owned(), 5379),
                    ("2560x1440".to_owned(), 5681)
                ]
            ),
            (
                "very-high".to_owned(),
                vec![
                    ("1920x1080".to_owned(), 7006),
                    ("2560x1440".to_owned(), 7519),
                    ("3840x2160".to_owned(), 8594)
                ]
            ),
        ]
    );
    for preset in &list.presets {
        for need in &preset.needs {
            assert!(
                need.source.starts_with("round pre2, measured 2026-12-16")
                    && need.source.contains("record of 2026-12-15, row pre2"),
                "{}: {}",
                preset.id,
                need.source
            );
        }
    }
}

/// A need that cannot be true, that repeats an output, that lacks its source or that holds a field
/// this launcher does not know leaves its preset out alone; a list written before needs is read.
#[test]
fn a_need_that_cannot_be_true_leaves_its_preset_out_alone() {
    let with = |id: &str, needs: Value| {
        let mut entry = preset(id, 1000, Some(4000), json!([]));
        entry["needs"] = needs;
        entry
    };
    let good = with("good", json!([need(FHD, 5000)]));
    let zero = with("zero", json!([need(FHD, 0)]));
    let twice = with("twice", json!([need(FHD, 5000), need(FHD, 6000)]));
    let mut no_source = need(FHD, 5000);
    no_source
        .as_object_mut()
        .expect("an object")
        .remove("source");
    let unsourced = with("unsourced", json!([no_source]));
    let mut unknown = need(FHD, 5000);
    unknown["budget"] = json!(13500);
    let unknown = with("unknown", json!([unknown]));
    let empty = with(
        "empty",
        json!([need(
            Size {
                width: 0,
                height: 0
            },
            5000
        )]),
    );
    let flat = with(
        "flat",
        json!([need(
            Size {
                width: 1920,
                height: 0
            },
            5000
        )]),
    );
    let read = |presets: Value| {
        let mut text: Value = serde_json::from_str(BUILT_IN).unwrap();
        text["presets"] = presets;
        let lists = Lists::open_from(&nowhere(), KEY, &text.to_string()).unwrap();
        lists.current().clone()
    };
    let whole = read(json!([good, zero, twice, unsourced, unknown, empty, flat]));
    assert_eq!(
        whole
            .presets
            .iter()
            .map(|preset| preset.id.as_str())
            .collect::<Vec<_>>(),
        ["good"]
    );
    let left_out: Vec<(Option<String>, Fault)> = whole
        .left_out
        .iter()
        .map(|left| (left.id.clone(), left.why.clone()))
        .collect();
    assert_eq!(left_out.len(), 6);
    assert_eq!(left_out[0], (Some("zero".to_owned()), Fault::Memory));
    assert_eq!(left_out[1], (Some("twice".to_owned()), Fault::Twice));
    assert!(matches!(&left_out[2], (Some(id), Fault::Shape(_)) if id == "unsourced"));
    assert!(matches!(&left_out[3], (Some(id), Fault::Shape(_)) if id == "unknown"));
    assert!(matches!(&left_out[4], (Some(id), Fault::Shape(_)) if id == "empty"));
    assert!(matches!(&left_out[5], (Some(id), Fault::Shape(_)) if id == "flat"));

    // A list written before needs still reads, with none.
    let before = read(json!([preset("old", 1000, Some(4000), json!([]))]));
    assert_eq!(before.left_out, []);
    assert_eq!(before.presets[0].needs, []);
}

/// The list's need against the card: one MiB below it is short, at it is not; for a preset the
/// person chose and for one the launcher picked; the need follows the output size the game gets.
#[test]
fn a_card_below_the_need_at_the_output_size_is_short_at_it_is_not() {
    let list = built_in();
    let check = |chosen: Option<&str>, mib: Option<u64>, display: Option<(u32, u32)>, changes| {
        let computer = computer(
            Some(card("AMD Radeon RX 6600", Some(CardMaker::Amd), mib)),
            display,
        );
        let picked = pick(&list, &computer, chosen).unwrap();
        let launch = Launch::new(Overrides::strict(), Some(picked.preset), &computer, changes);
        let found = (
            picked.preset.id.clone(),
            short(&computer, picked.preset, &launch),
        );
        (picked.reason, found)
    };
    let none = &BTreeMap::new();
    let want = |needed: u32, output: Size| {
        Some(Short {
            card: "AMD Radeon RX 6600".to_owned(),
            found: 4884_u64 << 20,
            output,
            needed,
        })
    };
    // Chosen: Low at 1080p needs 4885.
    assert_eq!(
        check(Some("low"), Some(4884), Some((1920, 1080)), none),
        (Reason::Chosen, ("low".to_owned(), want(4885, FHD)))
    );
    assert_eq!(
        check(Some("low"), Some(4885), Some((1920, 1080)), none).1,
        ("low".to_owned(), None)
    );
    // Picked: a 4 GB card gets Very Low at 720p, which needs 4701.
    assert_eq!(
        check(None, Some(4884), Some((1920, 1080)), none),
        (
            Reason::Card {
                name: "AMD Radeon RX 6600".to_owned(),
                video_memory: 4884_u64 << 20
            },
            ("very-low".to_owned(), None)
        )
    );
    let forty_hundred = computer(
        Some(card("AMD Radeon RX 6600", Some(CardMaker::Amd), Some(4096))),
        Some((1920, 1080)),
    );
    let picked = pick(&list, &forty_hundred, None).unwrap();
    let launch = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &forty_hundred,
        none,
    );
    assert_eq!(picked.preset.id, "very-low");
    assert_eq!(
        short(&forty_hundred, picked.preset, &launch),
        Some(Short {
            card: "AMD Radeon RX 6600".to_owned(),
            found: 4096 << 20,
            output: Size {
                width: 1280,
                height: 720
            },
            needed: 4701
        })
    );
    // Picked Very Low at 720p, at its 4701 MiB need: one MiB below is short, at it is not.
    assert_eq!(
        check(None, Some(4700), Some((1920, 1080)), none),
        (
            Reason::Card {
                name: "AMD Radeon RX 6600".to_owned(),
                video_memory: 4700_u64 << 20
            },
            (
                "very-low".to_owned(),
                Some(Short {
                    card: "AMD Radeon RX 6600".to_owned(),
                    found: 4700 << 20,
                    output: Size {
                        width: 1280,
                        height: 720
                    },
                    needed: 4701
                })
            )
        )
    );
    assert_eq!(
        check(None, Some(4701), Some((1920, 1080)), none),
        (
            Reason::Card {
                name: "AMD Radeon RX 6600".to_owned(),
                video_memory: 4701_u64 << 20
            },
            ("very-low".to_owned(), None)
        )
    );
    // The need follows the output size: High on a 1440p display needs more than on 1080p.
    assert_eq!(
        check(Some("high"), Some(4884), Some((2560, 1440)), none).1,
        ("high".to_owned(), want(5681, QHD))
    );
    assert_eq!(
        check(Some("high"), Some(4884), Some((1920, 1080)), none).1,
        ("high".to_owned(), want(5379, FHD))
    );
    // Very High's 4K needs a 20 GB card: on a 4K display a smaller card gets 1440p and its need.
    assert_eq!(
        check(Some("very-high"), Some(4884), Some((3840, 2160)), none).1,
        ("very-high".to_owned(), want(7519, QHD))
    );
    assert_eq!(
        check(Some("very-high"), Some(24576), Some((3840, 2160)), none).1,
        ("very-high".to_owned(), None)
    );
    // A person's own size counts, and a size the list names no need for gives none.
    let own = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "1664x936".to_owned())]);
    assert_eq!(
        check(Some("low"), Some(4884), Some((1920, 1080)), &own).1,
        ("low".to_owned(), None)
    );
    // Very High at 4K, which only a person asks of an 8 GB card, needs 8594 there.
    let own_4k = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "3840x2160".to_owned())]);
    let eight = computer(
        Some(card("AMD Radeon RX 6600", Some(CardMaker::Amd), Some(8192))),
        Some((1920, 1080)),
    );
    let picked = pick(&list, &eight, Some("very-high")).unwrap();
    let launch = Launch::new(Overrides::strict(), Some(picked.preset), &eight, &own_4k);
    assert_eq!(launch.value("LARP_RESOLUTION"), Some("3840x2160"));
    assert_eq!(
        short(&eight, picked.preset, &launch),
        Some(Short {
            card: "AMD Radeon RX 6600".to_owned(),
            found: 8192 << 20,
            output: UHD,
            needed: 8594
        })
    );
    // Unknown memory warns nobody, and no card either.
    assert_eq!(
        check(Some("low"), None, Some((1920, 1080)), none).1,
        ("low".to_owned(), None)
    );
    let no_card = Computer::default();
    let picked = pick(&list, &no_card, Some("low")).unwrap();
    let launch = Launch::new(Overrides::strict(), Some(picked.preset), &no_card, none);
    assert_eq!(short(&no_card, picked.preset, &launch), None);
}
