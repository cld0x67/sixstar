//! What larp is started with: the preset's choices for the computer and the person's changes.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sixstar::engine::list::{CardMaker, Fault, List, Overrides, Place, Setting, Source};
use sixstar::engine::preset::{
    By, Card, Chosen, Computer, Frames, Launch, PresetOrigin, Reason, Unusable, frames, pick,
    resolve,
};
use sixstar::engine::state::{OwnPreset, Profile, Settings};

use crate::{card, computer, list, preset};

fn one(settings: Value) -> List {
    list(json!([preset("only", 0, None, settings)]), json!([]))
}

fn launch(list: &List, computer: &Computer, changes: &[(&str, &str)]) -> Launch {
    let changes: BTreeMap<String, String> = changes
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    Launch::new(
        Overrides::strict(),
        list.presets.first(),
        computer,
        &changes,
    )
}

/// Each setting as `name=value`, in order.
fn set(launch: &Launch) -> Vec<String> {
    launch
        .settings
        .iter()
        .map(|set| format!("{}={}", set.setting.name(), set.setting.value()))
        .collect()
}

#[test]
fn first_choice_whose_condition_fits_counts() {
    let list = one(json!([
        { "name": "LARP_UPSCALER", "value": "dlss", "source": "larp", "when": { "maker": "nvidia" } },
        { "name": "LARP_UPSCALER", "value": "fsr", "source": "larp", "when": { "maker": "amd" } },
        { "name": "LARP_UPSCALER", "value": "off", "source": "measured", "when": { "maker": "amd" } },
        { "name": "LARP_REFLEX", "value": "boost", "source": "larp", "when": { "maker": "nvidia" } },
    ]));
    let nvidia = computer(
        Some(card("Card", Some(CardMaker::Nvidia), Some(8192))),
        None,
    );
    assert_eq!(
        set(&launch(&list, &nvidia, &[])),
        ["LARP_UPSCALER=dlss", "LARP_REFLEX=boost"]
    );
    let amd = computer(Some(card("Card", Some(CardMaker::Amd), Some(8192))), None);
    let started = launch(&list, &amd, &[]);
    assert_eq!(set(&started), ["LARP_UPSCALER=fsr"]);
    assert_eq!(started.settings[0].by, By::Preset(Source::Larp));
    // None fits: larp keeps its own default.
    for other in [
        computer(Some(card("Card", Some(CardMaker::Intel), Some(8192))), None),
        computer(Some(card("Card", None, Some(8192))), None),
        computer(None, None),
    ] {
        assert_eq!(set(&launch(&list, &other, &[])), Vec::<String>::new());
    }
}

#[test]
fn family_memory_and_display_conditions_need_the_fact() {
    let list = one(json!([
        { "name": "LARP_FRAME_GENERATION", "value": "2x", "source": "larp", "when": { "families": ["rtx40", "rdna3"] } },
        { "name": "LARP_FRAME_GENERATION", "value": "off", "source": "larp" },
        { "name": "LARP_RESOLUTION", "value": "3840x2160", "source": "measured", "when": { "memory_from": 19456, "display_from": { "width": 3840, "height": 2160 } } },
        { "name": "LARP_RESOLUTION", "value": "2560x1440", "source": "larp", "when": { "display_from": { "width": 2560, "height": 1440 } } },
        { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
    ]));
    let cases = [
        (
            "NVIDIA GeForce RTX 4090",
            CardMaker::Nvidia,
            Some(24564),
            Some((3840, 2160)),
            ["2x", "3840x2160"],
        ),
        (
            "NVIDIA GeForce RTX 4090",
            CardMaker::Nvidia,
            Some(19456),
            Some((3840, 2160)),
            ["2x", "3840x2160"],
        ),
        (
            "NVIDIA GeForce RTX 4080",
            CardMaker::Nvidia,
            Some(19455),
            Some((3840, 2160)),
            ["2x", "2560x1440"],
        ),
        (
            "NVIDIA GeForce RTX 4090",
            CardMaker::Nvidia,
            None,
            Some((3840, 2160)),
            ["2x", "2560x1440"],
        ),
        (
            "NVIDIA GeForce RTX 3090",
            CardMaker::Nvidia,
            Some(24576),
            Some((5120, 2880)),
            ["off", "3840x2160"],
        ),
        (
            "AMD Radeon RX 7900 XTX (RADV NAVI31)",
            CardMaker::Amd,
            Some(24560),
            Some((2560, 1440)),
            ["2x", "2560x1440"],
        ),
        (
            "AMD Radeon RX 6800 XT",
            CardMaker::Amd,
            Some(16384),
            Some((3440, 1440)),
            ["off", "1920x1080"],
        ),
        (
            "AMD Radeon RX 6800 XT",
            CardMaker::Amd,
            Some(16384),
            Some((2560, 1600)),
            ["off", "1920x1080"],
        ),
        (
            "AMD Radeon RX 6800 XT",
            CardMaker::Amd,
            Some(16384),
            Some((2559, 1439)),
            ["off", "1920x1080"],
        ),
        (
            "AMD Radeon RX 6800 XT",
            CardMaker::Amd,
            Some(16384),
            None,
            ["off", "1920x1080"],
        ),
        (
            "AMD Radeon Graphics (RADV GFX1103_R1)",
            CardMaker::Amd,
            Some(4096),
            Some((1920, 1080)),
            ["2x", "1920x1080"],
        ),
        (
            "Intel(R) Arc(TM) A770 Graphics",
            CardMaker::Intel,
            Some(16384),
            Some((2560, 1440)),
            ["off", "2560x1440"],
        ),
    ];
    for (name, maker, mib, display, [generation, resolution]) in cases {
        let computer = computer(Some(card(name, Some(maker), mib)), display);
        assert_eq!(
            set(&launch(&list, &computer, &[])),
            [
                format!("LARP_FRAME_GENERATION={generation}"),
                format!("LARP_RESOLUTION={resolution}"),
            ],
            "{name} {mib:?} {display:?}"
        );
    }
}

#[test]
fn card_family_comes_from_its_name() {
    let cases = [
        ("NVIDIA GeForce RTX 2060", CardMaker::Nvidia, Some("rtx20")),
        (
            "NVIDIA GeForce RTX 3080 Ti",
            CardMaker::Nvidia,
            Some("rtx30"),
        ),
        (
            "NVIDIA GeForce RTX 4060 Laptop GPU",
            CardMaker::Nvidia,
            Some("rtx40"),
        ),
        ("NVIDIA GeForce RTX 5090", CardMaker::Nvidia, Some("rtx50")),
        ("NVIDIA RTX 4000 Ada Generation", CardMaker::Nvidia, None),
        ("NVIDIA RTX A4000", CardMaker::Nvidia, None),
        ("NVIDIA GeForce GTX 1660 SUPER", CardMaker::Nvidia, None),
        ("NVIDIA GeForce RTX 40900", CardMaker::Nvidia, None),
        ("AMD Radeon RX 5700 XT", CardMaker::Amd, Some("rdna1")),
        (
            "AMD Radeon RX 6600 (RADV NAVI23)",
            CardMaker::Amd,
            Some("rdna2"),
        ),
        ("AMD Radeon RX 7900 XTX", CardMaker::Amd, Some("rdna3")),
        (
            "AMD Radeon RX 9070 XT (RADV GFX1201)",
            CardMaker::Amd,
            Some("rdna4"),
        ),
        ("AMD Radeon RX 580 Series", CardMaker::Amd, None),
        (
            "AMD Radeon Graphics (RADV GFX1036)",
            CardMaker::Amd,
            Some("rdna2"),
        ),
        (
            "AMD Radeon 890M (RADV GFX1150)",
            CardMaker::Amd,
            Some("rdna3"),
        ),
        ("AMD Custom GPU 0405 (RADV VANGOGH)", CardMaker::Amd, None),
        ("AMD Radeon Graphics (RADV GFX90C)", CardMaker::Amd, None),
        // A family belongs to its maker.
        ("Some RTX 4070", CardMaker::Amd, None),
        ("Intel(R) Arc(TM) B580 Graphics", CardMaker::Intel, None),
    ];
    for (name, maker, family) in cases {
        assert_eq!(card(name, Some(maker), None).family(), family, "{name}");
    }
    assert_eq!(card("NVIDIA GeForce RTX 4090", None, None).family(), None);
}

#[test]
fn person_changes_win_and_bad_ones_are_left_out() {
    let list = one(json!([
        { "name": "--console", "value": "series-s", "source": "larp" },
        { "name": "LARP_UPSCALER_SCALE", "value": "balanced", "source": "larp" },
        { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
    ]));
    let computer = computer(Some(card("Card", Some(CardMaker::Amd), Some(8192))), None);
    let started = launch(
        &list,
        &computer,
        &[
            ("LARP_UPSCALER_SCALE", "quality"),
            ("--stream-budget", "2400"),
            ("LARP_DLSS_PATH", "C:\\x.dll"),
            ("LARP_FRAME_RATE", "0"),
        ],
    );
    assert_eq!(
        set(&started),
        [
            "--console=series-s",
            "LARP_UPSCALER_SCALE=quality",
            "LARP_FRAME_RATE=30",
            "--stream-budget=2400",
        ]
    );
    let by: Vec<By> = started.settings.iter().map(|set| set.by).collect();
    assert_eq!(
        by,
        [
            By::Preset(Source::Larp),
            By::Person,
            By::Preset(Source::Larp),
            By::Person
        ]
    );
    assert_eq!(
        started.unusable,
        [
            Unusable {
                name: "LARP_DLSS_PATH".to_owned(),
                why: Fault::UnknownSetting("LARP_DLSS_PATH".to_owned()),
            },
            Unusable {
                name: "LARP_FRAME_RATE".to_owned(),
                why: Fault::Value {
                    name: "LARP_FRAME_RATE",
                    value: "0".to_owned(),
                },
            },
        ]
    );
    let variables: Vec<(&str, &str)> = started.variables().collect();
    assert_eq!(
        variables,
        [
            ("LARP_UPSCALER_SCALE", "quality"),
            ("LARP_FRAME_RATE", "30")
        ]
    );
    let arguments: Vec<&str> = started.arguments().collect();
    assert_eq!(
        arguments,
        ["--console", "series-s", "--stream-budget", "2400"]
    );
    assert_eq!(started.value("LARP_UPSCALER_SCALE"), Some("quality"));
    assert_eq!(started.value("LARP_REFLEX"), None);
}

#[test]
fn without_a_preset_only_the_person_changes_count() {
    let computer = computer(None, None);
    let changes = BTreeMap::from([("LARP_REFLEX".to_owned(), "off".to_owned())]);
    let started = Launch::new(Overrides::strict(), None, &computer, &changes);
    assert_eq!(set(&started), ["LARP_REFLEX=off"]);
}

#[test]
fn file_only_and_default_settings_stay_off_the_variables_and_arguments() {
    let list = one(json!([
        { "name": "gamma", "value": "15", "source": "larp" },
        { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
        { "name": "--console", "value": "series-s", "source": "larp" },
        { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
    ]));
    let computer = computer(None, None);
    let started = launch(
        &list,
        &computer,
        &[
            ("LARP_FRAME_RATE", "75"),
            ("LARP_DLSS_PATH", "C:\\x.dll"),
            ("style", "new"),
            ("--stream-budget", "2400"),
        ],
    );
    assert_eq!(
        set(&started),
        [
            "gamma=15",
            "LARP_RESOLUTION=1920x1080",
            "--console=series-s",
            "LARP_FRAME_RATE=75",
            "--stream-budget=2400",
            "style=new",
        ]
    );
    let places: Vec<(Place, By)> = started
        .settings
        .iter()
        .map(|applied| (applied.setting.place(), applied.by))
        .collect();
    assert_eq!(
        places,
        [
            (Place::File, By::Preset(Source::Larp)),
            (Place::Variable, By::Preset(Source::Larp)),
            (Place::Argument, By::Preset(Source::Larp)),
            (Place::Variable, By::Person),
            (Place::Argument, By::Person),
            (Place::File, By::Person),
        ]
    );
    assert_eq!(
        started.variables().collect::<Vec<_>>(),
        [("LARP_RESOLUTION", "1920x1080"), ("LARP_FRAME_RATE", "75"),]
    );
    assert_eq!(
        started.arguments().collect::<Vec<_>>(),
        ["--console", "series-s", "--stream-budget", "2400",]
    );
    assert_eq!(
        started.unusable,
        [Unusable {
            name: "LARP_DLSS_PATH".to_owned(),
            why: Fault::UnknownSetting("LARP_DLSS_PATH".to_owned()),
        }]
    );

    let default = launch(&list, &computer, &[("LARP_RESOLUTION", "default")]);
    assert_eq!(
        set(&default),
        [
            "gamma=15",
            "LARP_RESOLUTION=default",
            "--console=series-s",
            "LARP_FRAME_RATE=30",
        ]
    );
    assert_eq!(
        default.variables().collect::<Vec<_>>(),
        [("LARP_FRAME_RATE", "30")]
    );
    assert_eq!(
        default.arguments().collect::<Vec<_>>(),
        ["--console", "series-s"]
    );
    assert_eq!(default.value("LARP_RESOLUTION"), Some("default"));
}

#[test]
fn literal_default_on_debug_variables_stays_a_value_beside_f10_defaults_left_out() {
    let list = one(json!([
        { "name": "PROTON_LOG", "value": "default", "source": "larp" },
        { "name": "DXVK_HUD", "value": "default", "source": "larp" },
        { "name": "LARP_RESOLUTION", "value": "default", "source": "larp" },
        { "name": "gamma", "value": "15", "source": "larp" },
    ]));
    let computer = computer(None, None);
    let started = launch(
        &list,
        &computer,
        &[
            ("WINEDEBUG", "default"),
            ("--card-budget", "default"),
            ("--console", "series-s"),
            ("style", "new"),
        ],
    );
    assert_eq!(
        started.variables().collect::<Vec<_>>(),
        [
            ("PROTON_LOG", "default"),
            ("DXVK_HUD", "default"),
            ("WINEDEBUG", "default"),
        ]
    );
    assert_eq!(
        started.arguments().collect::<Vec<_>>(),
        ["--console", "series-s"]
    );
    assert_eq!(started.unusable, []);
    assert_eq!(started.value("LARP_RESOLUTION"), Some("default"));
    assert_eq!(started.value("--card-budget"), Some("default"));
    assert_eq!(
        set(&started),
        [
            "PROTON_LOG=default",
            "DXVK_HUD=default",
            "LARP_RESOLUTION=default",
            "gamma=15",
            "--card-budget=default",
            "--console=series-s",
            "WINEDEBUG=default",
            "style=new",
        ]
    );
}

#[test]
fn choice_and_changes_stay_when_a_new_list_arrives() {
    let old = list(
        json!([
            preset(
                "low",
                0,
                Some(8000),
                json!([{ "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" }])
            ),
            preset(
                "high",
                8000,
                None,
                json!([{ "name": "LARP_FRAME_RATE", "value": "60", "source": "larp" }])
            ),
        ]),
        json!([]),
    );
    let new = list(
        json!([
            preset(
                "low",
                0,
                Some(6000),
                json!([{ "name": "LARP_FRAME_RATE", "value": "40", "source": "measured" }])
            ),
            preset(
                "high",
                6000,
                None,
                json!([{ "name": "LARP_FRAME_RATE", "value": "60", "source": "larp" }])
            ),
        ]),
        json!([]),
    );
    let computer = computer(Some(card("Card", Some(CardMaker::Amd), Some(7000))), None);
    let changes = BTreeMap::from([("LARP_REFLEX".to_owned(), "off".to_owned())]);
    for (list, rate) in [(&old, "LARP_FRAME_RATE=30"), (&new, "LARP_FRAME_RATE=40")] {
        let picked = pick(list, &computer, Some("low")).unwrap();
        assert_eq!(picked.preset.id, "low");
        assert_eq!(picked.gone, None);
        let started = Launch::new(
            Overrides::strict(),
            Some(picked.preset),
            &computer,
            &changes,
        );
        assert_eq!(set(&started), [rate, "LARP_REFLEX=off"]);
    }
    // Without a choice, the new limits move the same card.
    assert_eq!(pick(&new, &computer, None).unwrap().preset.id, "high");
    let gone = list(json!([preset("medium", 0, None, json!([]))]), json!([]));
    let picked = pick(&gone, &computer, Some("low")).unwrap();
    assert_eq!(
        (picked.preset.id.as_str(), picked.gone.as_deref()),
        ("medium", Some("low"))
    );
    let started = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &computer,
        &changes,
    );
    assert_eq!(set(&started), ["LARP_REFLEX=off"]);
}

#[test]
fn card_of_unknown_family_fits_no_family_condition() {
    let list = one(json!([
        { "name": "LARP_FRAME_GENERATION", "value": "2x", "source": "larp", "when": { "families": ["rtx40"] } },
    ]));
    let unknown = Card {
        name: "NVIDIA Graphics Device".to_owned(),
        maker: Some(CardMaker::Nvidia),
        video_memory: Some(16 << 30),
    };
    assert_eq!(unknown.family(), None);
    let started = launch(&list, &computer(Some(unknown), None), &[]);
    assert_eq!(set(&started), Vec::<String>::new());
}

#[test]
fn frames_follow_neither_choice_nor_changes_and_take_a_new_lists_runs() {
    let measured = |frames: f64, machine: &str| {
        json!({
            "frames": frames,
            "lowest": frames / 2.0,
            "video_memory": 10240,
            "ram": 16384,
            "processor_load": 50.0,
            "machine": machine,
            "card": "AMD Radeon RX 7900 XTX",
            "run": "night-1",
        })
    };
    let mut low = preset(
        "low",
        0,
        None,
        json!([{ "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" }]),
    );
    low["measured"] = json!([measured(48.5, "RX 7900 XTX, Ryzen 9 7900X")]);
    let mut high = preset(
        "high",
        0,
        None,
        json!([{ "name": "LARP_FRAME_RATE", "value": "60", "source": "larp" }]),
    );
    high["measured"] = json!([measured(62.25, "RX 7900 XTX, Ryzen 9 7900X")]);
    let old = list(json!([low, high]), json!([]));
    let gpu = card(
        "AMD Radeon RX 7900 XTX (RADV NAVI31)",
        Some(CardMaker::Amd),
        Some(24560),
    );
    let computer = computer(Some(gpu), Some((2560, 1440)));
    let expected_low = Some(Frames {
        frames: 48.5,
        card: "AMD Radeon RX 7900 XTX".to_owned(),
        machine: "RX 7900 XTX, Ryzen 9 7900X".to_owned(),
        measured: true,
    });

    let picked = pick(&old, &computer, None).unwrap();
    assert_eq!(picked.preset.id, "low");
    assert_eq!(frames(picked.preset, computer.card.as_ref()), expected_low);

    let picked = pick(&old, &computer, Some("low")).unwrap();
    assert_eq!(picked.reason, Reason::Chosen);
    assert_eq!(frames(picked.preset, computer.card.as_ref()), expected_low);

    let picked_high = pick(&old, &computer, Some("high")).unwrap();
    assert_eq!(picked_high.preset.id, "high");
    assert_eq!(
        frames(picked_high.preset, computer.card.as_ref()),
        Some(Frames {
            frames: 62.25,
            card: "AMD Radeon RX 7900 XTX".to_owned(),
            machine: "RX 7900 XTX, Ryzen 9 7900X".to_owned(),
            measured: true,
        })
    );

    let changes = BTreeMap::from([
        ("LARP_FRAME_RATE".to_owned(), "30".to_owned()),
        ("LARP_RESOLUTION".to_owned(), "1280x720".to_owned()),
        ("LARP_DLSS_PATH".to_owned(), "C:\\x.dll".to_owned()),
    ]);
    let started = Launch::new(
        Overrides::strict(),
        Some(picked.preset),
        &computer,
        &changes,
    );
    assert_eq!(started.value("LARP_RESOLUTION"), Some("1280x720"));
    assert_eq!(frames(picked.preset, computer.card.as_ref()), expected_low);

    let mut low_new = preset(
        "low",
        0,
        None,
        json!([{ "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" }]),
    );
    low_new["measured"] = json!([measured(53.75, "RX 7900 XTX, Ryzen 9 7900X, night-2")]);
    let mut high_new = preset(
        "high",
        0,
        None,
        json!([{ "name": "LARP_FRAME_RATE", "value": "60", "source": "larp" }]),
    );
    high_new["measured"] = json!([measured(62.25, "RX 7900 XTX, Ryzen 9 7900X")]);
    let new = list(json!([low_new, high_new]), json!([]));
    let picked = pick(&new, &computer, Some("low")).unwrap();
    assert_eq!(
        frames(picked.preset, computer.card.as_ref()),
        Some(Frames {
            frames: 53.75,
            card: "AMD Radeon RX 7900 XTX".to_owned(),
            machine: "RX 7900 XTX, Ryzen 9 7900X, night-2".to_owned(),
            measured: true,
        })
    );
}

#[test]
fn an_own_preset_wins_over_the_automatic_pick_and_reaches_every_route() {
    let list = one(json!([
        { "name": "LARP_UPSCALER", "value": "dlss", "source": "larp" },
        { "name": "gamma", "value": "15", "source": "larp" },
        { "name": "LARP_RESOLUTION", "value": "3840x2160", "source": "measured" },
    ]));
    let computer = computer(
        Some(card("Card", Some(CardMaker::Nvidia), Some(8192))),
        None,
    );
    let own = [OwnPreset::new(
        "Mine".to_owned(),
        BTreeMap::from([
            ("LARP_UPSCALER".to_owned(), "off".to_owned()),
            ("gamma".to_owned(), "20".to_owned()),
            ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
            ("--stream-budget".to_owned(), "4000".to_owned()),
        ]),
    )];
    let chosen = resolve(&list, &computer, &Profile::own("Mine".to_owned()), &own).unwrap();
    let Chosen::Own(picked) = &chosen else {
        panic!("the own preset does not count: {chosen:?}");
    };
    assert_eq!(picked.preset.name, "Mine");
    assert_eq!(picked.advice, []);
    let changes = BTreeMap::from([("gamma".to_owned(), "30".to_owned())]);
    let launch = chosen
        .preset()
        .launch(Overrides::strict(), &computer, &changes);
    assert_eq!(launch.origin, PresetOrigin::Own);
    assert_eq!(launch.value("LARP_UPSCALER"), Some("off"));
    assert_eq!(launch.value("gamma"), Some("30"));
    assert_eq!(launch.value("LARP_FRAME_RATE"), Some("60"));
    assert_eq!(launch.value("--stream-budget"), Some("4000"));
    assert_eq!(launch.value("LARP_RESOLUTION"), None);
    assert_eq!(Setting::new("gamma", "30").unwrap().place(), Place::File);
    assert_eq!(
        launch.variables().collect::<Vec<_>>(),
        [("LARP_FRAME_RATE", "60"), ("LARP_UPSCALER", "off")]
    );
    assert_eq!(
        launch.arguments().collect::<Vec<_>>(),
        ["--stream-budget", "4000"]
    );
    assert_eq!(launch.unusable, []);
    let applied = |name: &str| {
        launch
            .settings
            .iter()
            .find(|set| set.setting.name() == name)
            .unwrap()
    };
    assert_eq!(applied("gamma").by, By::Person);
    assert!(matches!(applied("LARP_UPSCALER").by, By::Preset(_)));
}

#[test]
fn an_own_preset_leaves_out_each_setting_the_table_does_not_take() {
    let own = OwnPreset::new(
        "Mine".to_owned(),
        BTreeMap::from([
            ("--execute".to_owned(), "cmd".to_owned()),
            ("gamma".to_owned(), "15".to_owned()),
            ("future_option".to_owned(), "kept".to_owned()),
            ("LARP_FRAME_RATE".to_owned(), "abc".to_owned()),
            ("LARP_DLSS_PATH".to_owned(), "C:\\x.dll".to_owned()),
            ("WINEDLLOVERRIDES".to_owned(), "d3d11=n".to_owned()),
            ("sandbox_off".to_owned(), "true".to_owned()),
        ]),
    );
    let changes = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "1x1".to_owned())]);
    let launch = Launch::own(Overrides::strict(), &own, &changes);
    assert_eq!(set(&launch), ["gamma=15"]);
    assert_eq!(
        launch.unusable,
        [
            Unusable {
                name: "--execute".to_owned(),
                why: Fault::UnknownSetting("--execute".to_owned()),
            },
            Unusable {
                name: "LARP_DLSS_PATH".to_owned(),
                why: Fault::UnknownSetting("LARP_DLSS_PATH".to_owned()),
            },
            Unusable {
                name: "LARP_FRAME_RATE".to_owned(),
                why: Fault::Value {
                    name: "LARP_FRAME_RATE",
                    value: "abc".to_owned(),
                },
            },
            Unusable {
                name: "WINEDLLOVERRIDES".to_owned(),
                why: Fault::UnknownSetting("WINEDLLOVERRIDES".to_owned()),
            },
            Unusable {
                name: "future_option".to_owned(),
                why: Fault::UnknownSetting("future_option".to_owned()),
            },
            Unusable {
                name: "sandbox_off".to_owned(),
                why: Fault::UnknownSetting("sandbox_off".to_owned()),
            },
            Unusable {
                name: "LARP_RESOLUTION".to_owned(),
                why: Fault::Value {
                    name: "LARP_RESOLUTION",
                    value: "1x1".to_owned(),
                },
            },
        ]
    );
}

#[test]
fn with_the_lists_off_an_own_preset_keeps_a_custom_key_and_takes_any_value() {
    let mut settings = Settings::default();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let mut values = BTreeMap::new();
    values.insert("gamma".to_owned(), "999".to_owned());
    values.insert("picture/foo".to_owned(), "1".to_owned());
    values.insert("plain_unknown".to_owned(), "x".to_owned());
    let own = OwnPreset::new("mine".to_owned(), values);
    let loose = Launch::own(overrides, &own, &BTreeMap::new());
    assert_eq!(set(&loose), ["gamma=999", "picture/foo=1"]);
    assert_eq!(
        loose.unusable,
        [Unusable {
            name: "plain_unknown".to_owned(),
            why: Fault::UnknownSetting("plain_unknown".to_owned()),
        }]
    );
    assert_eq!(loose.origin, PresetOrigin::Own);
    assert_eq!(
        loose.variables().collect::<Vec<_>>(),
        Vec::<(&str, &str)>::new()
    );

    // The person's single change over it holds a custom key and a known key as well.
    let changes = BTreeMap::from([
        ("gamma".to_owned(), "7".to_owned()),
        ("picture/foo".to_owned(), "2".to_owned()),
    ]);
    let changed = Launch::own(overrides, &own, &changes);
    assert_eq!(set(&changed), ["gamma=7", "picture/foo=2"]);

    // With the lists on, none of the three is taken.
    let strict = Launch::own(Overrides::strict(), &own, &BTreeMap::new());
    assert_eq!(strict.settings, [] as [sixstar::engine::preset::Applied; 0]);
    assert_eq!(strict.unusable.len(), 3);
}

#[test]
fn updating_a_preset_that_is_not_chosen_keeps_its_custom_keys() {
    let list = one(json!([{ "name": "gamma", "value": "15", "source": "larp" }]));
    let mut settings = Settings::default();
    settings.lists_off = true;
    settings.own_presets = vec![
        OwnPreset::new(
            "Other".to_owned(),
            BTreeMap::from([("picture/foo".to_owned(), "1".to_owned())]),
        ),
        OwnPreset::new("Mine".to_owned(), BTreeMap::new()),
    ];
    settings.profile = Profile::own("Mine".to_owned());
    let computer = computer(None, None);
    sixstar::engine::preset::update(&mut settings, &list, &computer, "Other").expect("update");
    let other = settings
        .own_presets
        .iter()
        .find(|preset| preset.name == "Other")
        .expect("the preset");
    assert_eq!(
        other.settings,
        BTreeMap::from([("picture/foo".to_owned(), "1".to_owned())])
    );
}
