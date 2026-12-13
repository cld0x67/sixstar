//! Which card it is, and what keeps the game on it.

use sixstar::engine::hardware::{Card, DriverId, Feature, Kind, Maker, pick};

use crate::desk::{GIB, card};

/// The name of the picked card, for both orders in which a driver can list the two.
fn picked(one: Card, other: Card) -> [String; 2] {
    let there = [one, other];
    let back = [there[1].clone(), there[0].clone()];
    [there, back].map(|cards| pick(&cards).expect("a card is picked").name.clone())
}

#[test]
fn an_own_card_goes_before_one_in_the_processor() {
    let built_in = Card {
        kind: Kind::BuiltIn,
        video_memory: 64 * GIB,
        ..card("in the processor")
    };
    let own = Card {
        video_memory: 4 * GIB,
        ..card("own")
    };
    assert_eq!(picked(built_in.clone(), own), ["own", "own"]);

    // Its driver is what is missing, and nobody finds that out when the game quietly runs elsewhere.
    let incapable = Card {
        missing: vec![Feature::Direct3D12],
        ..card("own")
    };
    assert_eq!(picked(built_in, incapable), ["own", "own"]);
}

#[test]
fn more_memory_wins_between_two_own_cards() {
    let small = Card {
        video_memory: 8 * GIB,
        ..card("small")
    };
    assert_eq!(picked(small, card("large")), ["large", "large"]);
}

#[test]
fn between_two_own_cards_the_one_that_can_run_the_game_wins() {
    let old = Card {
        video_memory: 24 * GIB,
        missing: vec![Feature::MeshShaders],
        ..card("old and large")
    };
    assert_eq!(picked(old, card("able")), ["able", "able"]);
}

#[test]
fn software_is_never_picked() {
    let software = Card {
        kind: Kind::Software,
        ..card("software")
    };
    assert_eq!(pick(std::slice::from_ref(&software)), None);
    assert_eq!(pick(&[]), None);

    let virtual_card = Card {
        kind: Kind::Other,
        video_memory: 0,
        ..card("virtual")
    };
    assert_eq!(
        picked(software, virtual_card.clone()),
        ["virtual", "virtual"]
    );
    let built_in = Card {
        kind: Kind::BuiltIn,
        video_memory: 0,
        ..card("in the processor")
    };
    assert_eq!(
        picked(virtual_card, built_in),
        ["in the processor", "in the processor"]
    );
}

#[test]
fn two_cards_of_one_name_are_told_apart() {
    let twin = |last: u8| Card {
        uuid: Some([0xa0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, last]),
        ..card("twin")
    };
    let pins = |last: &str| {
        vec![
            (
                "DXVK_FILTER_DEVICE_UUID",
                format!("a00000000300000000000000000000{last}"),
            ),
            ("AMD_VULKAN_ICD", "RADV".to_owned()),
        ]
    };
    assert_eq!(twin(1).pin(), pins("01"));
    assert_eq!(twin(2).pin(), pins("02"));
    for cards in [[twin(1), twin(2)], [twin(2), twin(1)]] {
        assert_eq!(pick(&cards).expect("a card is picked").pin(), pins("01"));
    }
}

#[test]
fn pins_hold_only_what_a_card_has() {
    let mut other = Card {
        maker: Maker::Nvidia,
        uuid: Some([0x0f; 16]),
        ..card("other maker")
    };
    other.driver.id = DriverId::Nvidia;
    let digits = "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f".to_owned();
    assert_eq!(other.pin(), [("DXVK_FILTER_DEVICE_UUID", digits)]);
    other.uuid = None;
    assert_eq!(other.pin(), []);
}

#[test]
fn mesa_wins_when_two_drivers_show_one_card() {
    let mut twice = card("from its maker's driver");
    twice.driver.id = DriverId::Other;
    assert_eq!(picked(twice, card("from Mesa")), ["from Mesa", "from Mesa"]);
}
