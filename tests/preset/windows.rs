//! On Windows the card's maker chooses larp's Windows release from the built-in list, and the
//! preset's conditions on a maker read the same maker.

use std::fs;

use sixstar::engine::hardware::{Card, Driver, DriverId, Kind, Maker};
use sixstar::engine::list::{CardMaker, Lists};
use sixstar::engine::setup::{Files, FilesError};
use sixstar::engine::update::Updates;

const RELEASES: &str = "https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/";

fn card(maker: Maker) -> Card {
    Card {
        name: "Card".to_owned(),
        maker,
        kind: Kind::Own,
        video_memory: 12 << 30,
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

#[test]
fn each_maker_gets_its_windows_release_and_a_card_of_another_maker_none() {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let config = folder.path().join("config");
    fs::create_dir_all(&config).expect("make the config folder");
    let cases = [
        (
            Maker::Nvidia,
            Some(CardMaker::Nvidia),
            Ok(("larp-v1.3.1-windows-FULL.zip", CardMaker::Nvidia)),
        ),
        (
            Maker::Amd,
            Some(CardMaker::Amd),
            Ok(("larp-v1.3.1-amd-windows-amd-FULL.zip", CardMaker::Amd)),
        ),
        (
            Maker::Intel,
            Some(CardMaker::Intel),
            Ok(("larp-v1.3.1-arc-windows-arc-FULL.zip", CardMaker::Intel)),
        ),
        // The list gives each maker a file of its own, so there is none for another maker.
        (Maker::Other, None, Err(FilesError::NoLarpForCard)),
    ];
    for (maker, list_maker, expected) in cases {
        let card = card(maker);
        assert_eq!(CardMaker::of(&card), list_maker, "{maker:?}");
        let updates = Updates::start(Lists::open(&config), &config, list_maker, false, |_| {})
            .expect("the update thread");
        let found = Files::for_start(&updates, Some(&card)).map(|files| {
            (
                files.larp.addresses.first().cloned().unwrap_or_default(),
                files.maker,
            )
        });
        let expected = expected.map(|(file, maker)| (format!("{RELEASES}{file}"), maker));
        assert_eq!(found, expected, "{maker:?}");
    }
    assert_eq!(
        FilesError::NoLarpForCard.to_string(),
        "the signed list names no larp for this graphics card on Windows"
    );
}
