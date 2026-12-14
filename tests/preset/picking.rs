//! Which preset counts for a computer, and why.

use serde_json::json;
use sixstar::engine::list::CardMaker;
use sixstar::engine::preset::{Advice, Computer, Reason, pick};

use crate::{card, computer, list, preset};

/// Three presets with a gap between the second and the third and no open end.
fn three() -> sixstar::engine::list::List {
    list(
        json!([
            preset("small", 1000, Some(4000), json!([])),
            preset("middle", 4000, Some(8000), json!([])),
            preset("big", 9000, Some(16000), json!([])),
        ]),
        json!([]),
    )
}

fn picked_for(list: &sixstar::engine::list::List, mib: Option<u64>) -> String {
    let computer = computer(Some(card("Card", Some(CardMaker::Amd), mib)), None);
    pick(list, &computer, None).unwrap().preset.id.clone()
}

#[test]
fn memory_picks_the_preset_whose_limits_hold_it() {
    let list = three();
    let cases = [
        (2000, "small"),
        (3999, "small"),
        (4000, "middle"),
        (7999, "middle"),
        // In the gap: the preset for the most memory below it.
        (8000, "middle"),
        (8999, "middle"),
        (9000, "big"),
        (15999, "big"),
        // Bigger than every limit.
        (16000, "big"),
        (1 << 20, "big"),
        // Smaller than every limit.
        (999, "small"),
        (0, "small"),
    ];
    for (mib, id) in cases {
        assert_eq!(picked_for(&list, Some(mib)), id, "{mib} MiB");
    }
}

#[test]
fn reason_carries_the_card_and_its_memory() {
    let list = three();
    let computer = computer(
        Some(card(
            "AMD Radeon RX 7900 XTX",
            Some(CardMaker::Amd),
            Some(24560),
        )),
        None,
    );
    let picked = pick(&list, &computer, None).unwrap();
    assert_eq!(picked.preset.id, "big");
    assert_eq!(
        picked.reason,
        Reason::Card {
            name: "AMD Radeon RX 7900 XTX".to_owned(),
            video_memory: 24560 << 20,
        }
    );
    assert_eq!(picked.gone, None);
    assert_eq!(picked.advice, []);
}

#[test]
fn unknown_memory_or_no_card_gets_the_lightest_preset() {
    // The lightest stands last, so that taking the first or the last preset fails.
    let list = list(
        json!([
            preset("middle", 4000, Some(8000), json!([])),
            preset("small", 1000, Some(4000), json!([])),
            preset("big", 8000, None, json!([])),
        ]),
        json!([]),
    );
    let unknown = computer(Some(card("Card", Some(CardMaker::Intel), None)), None);
    let picked = pick(&list, &unknown, None).unwrap();
    assert_eq!(picked.preset.id, "small");
    assert_eq!(
        picked.reason,
        Reason::Unknown {
            card: Some("Card".to_owned())
        }
    );
    let picked = pick(&list, &computer(None, None), None).unwrap();
    assert_eq!(picked.preset.id, "small");
    assert_eq!(picked.reason, Reason::Unknown { card: None });
}

#[test]
fn of_overlapping_limits_the_first_preset_counts() {
    let list = list(
        json!([
            preset("first", 2000, Some(9000), json!([])),
            preset("second", 1000, Some(8000), json!([])),
            preset("third", 4000, None, json!([])),
        ]),
        json!([]),
    );
    assert_eq!(picked_for(&list, Some(5000)), "first");
    assert_eq!(picked_for(&list, Some(1500)), "second");
    assert_eq!(picked_for(&list, Some(9500)), "third");
}

#[test]
fn of_equal_limits_the_first_preset_counts_where_none_holds_the_memory() {
    let list = list(
        json!([
            preset("first", 2000, Some(3000), json!([])),
            preset("second", 2000, Some(3000), json!([])),
            preset("fourth", 5000, Some(6000), json!([])),
            preset("third", 5000, Some(6000), json!([])),
        ]),
        json!([]),
    );
    assert_eq!(picked_for(&list, Some(1000)), "first");
    assert_eq!(picked_for(&list, None), "first");
    assert_eq!(picked_for(&list, Some(4000)), "first");
    assert_eq!(picked_for(&list, Some(7000)), "fourth");
}

#[test]
fn chosen_preset_wins_over_the_card() {
    let list = three();
    let computer = computer(
        Some(card("Card", Some(CardMaker::Nvidia), Some(2000))),
        None,
    );
    let picked = pick(&list, &computer, Some("big")).unwrap();
    assert_eq!(picked.preset.id, "big");
    assert_eq!(picked.reason, Reason::Chosen);
    assert_eq!(picked.gone, None);
}

#[test]
fn chosen_preset_the_list_lacks_falls_back_and_says_so() {
    let list = three();
    let computer = computer(
        Some(card("Card", Some(CardMaker::Nvidia), Some(5000))),
        None,
    );
    let picked = pick(&list, &computer, Some("ultra")).unwrap();
    assert_eq!(picked.preset.id, "middle");
    assert_eq!(
        picked.reason,
        Reason::Card {
            name: "Card".to_owned(),
            video_memory: 5000 << 20,
        }
    );
    assert_eq!(picked.gone.as_deref(), Some("ultra"));
}

#[test]
fn list_without_presets_picks_none() {
    let list = list(json!([]), json!([]));
    assert_eq!(pick(&list, &computer(None, None), None), None);
    assert_eq!(pick(&list, &computer(None, None), Some("big")), None);
}

#[test]
fn ram_and_threads_give_advice_and_leave_the_preset() {
    let list = three();
    let with = |ram: Option<u64>, threads: Option<u32>| {
        let computer = Computer {
            ram,
            threads,
            ..computer(Some(card("Card", Some(CardMaker::Amd), Some(5000))), None)
        };
        let picked = pick(&list, &computer, None).unwrap();
        assert_eq!(picked.preset.id, "middle");
        picked.advice
    };
    let sixteen = 16 << 30;
    assert_eq!(
        with(Some(sixteen), Some(8)),
        [Advice::LittleRam(sixteen), Advice::FewThreads(8)]
    );
    assert_eq!(with(Some(sixteen + 1), Some(9)), []);
    assert_eq!(with(Some(8 << 30), Some(16)), [Advice::LittleRam(8 << 30)]);
    assert_eq!(with(None, None), []);
}
