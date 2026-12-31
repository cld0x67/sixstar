//! The Graphics page's rows: every F10 option, its control and what applies for a computer.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sixstar::engine::list::{ALLOWED, CardMaker, Control, Fault, List, Overrides};
use sixstar::engine::preset::{
    Graphics, Launch, PresetOrigin, PresetRef, PresetSource, PresetValue, Row, RowValue, Unusable,
    graphics,
};
use sixstar::engine::state::OwnPreset;

use crate::{card, computer, list, preset};

fn one(settings: Value) -> List {
    list(json!([preset("only", 0, None, settings)]), json!([]))
}

fn row<'a>(page: &'a Graphics, key: &str) -> &'a Row {
    page.rows
        .iter()
        .find(|row| row.option.key == key)
        .unwrap_or_else(|| panic!("no row for {key}"))
}

fn stops(row: &Row) -> Vec<&str> {
    row.choices.iter().map(String::as_str).collect()
}

#[test]
fn rows_cover_the_table_in_order_with_controls_and_choices() {
    let list = one(json!([
        { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
    ]));
    let computer = computer(Some(card("Card", Some(CardMaker::Amd), Some(8192))), None);
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Listed(&list.presets[0])),
        &computer,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(page.rows.len(), 157);
    let keys: Vec<&str> = page.rows.iter().map(|row| row.option.key).collect();
    let table: Vec<&str> = ALLOWED
        .iter()
        .filter_map(|allowed| allowed.f10.as_ref().map(|f10| f10.key))
        .collect();
    assert_eq!(keys, table);
    assert_eq!(keys.first().copied(), Some("console"));
    assert_eq!(keys.last().copied(), Some("water_tessellation_quality"));

    let rate = row(&page, "frame_rate");
    assert_eq!(rate.control, Control::Slider);
    assert_eq!(
        stops(rate),
        [
            "15", "20", "25", "30", "35", "40", "45", "50", "55", "60", "default",
        ]
    );
    assert_eq!(
        rate.value,
        RowValue::Preset(PresetValue {
            value: "30".to_owned(),
            source: PresetSource::Larp,
        })
    );

    let gamma = row(&page, "gamma");
    assert_eq!(gamma.control, Control::Slider);
    assert_eq!(gamma.choices.len(), 32);
    assert_eq!(gamma.choices.first().map(String::as_str), Some("0"));
    assert_eq!(gamma.choices.get(30).map(String::as_str), Some("30"));
    assert_eq!(gamma.choices.last().map(String::as_str), Some("default"));
    assert_eq!(gamma.value, RowValue::Default);

    let opacity = row(&page, "panel_opacity");
    assert_eq!(opacity.control, Control::Slider);
    assert_eq!(
        stops(opacity),
        [
            "0", "5", "10", "15", "20", "25", "30", "35", "40", "45", "50", "55", "60", "65", "70",
            "75", "80", "85", "90", "95", "100",
        ]
    );

    let gain = row(&page, "haptics_gain");
    assert_eq!(
        stops(gain),
        [
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14",
        ]
    );

    let language = row(&page, "language");
    assert_eq!(language.control, Control::Picker);
    assert_eq!(
        stops(language),
        [
            "en", "de", "fr", "pl", "tr", "zh-CN", "zh-TW", "es", "pt-BR", "ru", "it", "default",
        ]
    );
    assert_eq!(language.value, RowValue::Default);

    let stretch = row(&page, "stretch");
    assert_eq!(stretch.control, Control::Switch);
    assert_eq!(stops(stretch), ["0", "1"]);

    let hdr = row(&page, "hdr");
    assert_eq!(hdr.control, Control::Switch);
    assert_eq!(stops(hdr), ["off", "on"]);
    assert!(hdr.switch_decided);
    let proton: Vec<&str> = page
        .rows
        .iter()
        .filter(|row| row.switch_decided)
        .map(|row| row.option.key)
        .collect();
    assert_eq!(proton, ["hdr"]);

    let budget = row(&page, "stream_budget");
    assert_eq!(budget.control, Control::Picker);
    assert_eq!(
        stops(budget),
        [
            "default", "1500", "1750", "2000", "2250", "2500", "2750", "3000", "3250", "3500",
            "3750", "4000", "4250", "4500", "4750", "5000", "5250", "5500", "5750", "6000", "6250",
            "6500", "6750", "7000", "7250", "7500", "7750", "8000",
        ]
    );
}

#[test]
fn conditional_choices_pick_the_first_fit_with_its_source() {
    let list = one(json!([
        { "name": "LARP_RESOLUTION", "value": "3840x2160", "source": "measured",
          "when": { "memory_from": 20000, "display_from": { "width": 3840, "height": 2160 } } },
        { "name": "LARP_RESOLUTION", "value": "2560x1440", "source": "larp",
          "when": { "display_from": { "width": 2560, "height": 1440 } } },
        { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
        { "name": "LARP_UPSCALER", "value": "dlss", "source": "larp", "when": { "maker": "nvidia" } },
        { "name": "LARP_UPSCALER", "value": "fsr", "source": "measured", "when": { "maker": "amd" } },
        { "name": "LARP_UPSCALER", "value": "off", "source": "larp" },
    ]));
    let picked = |maker, mib, display| {
        let computer = computer(Some(card("Card", Some(maker), Some(mib))), display);
        let page = graphics(
            Overrides::strict(),
            Some(PresetRef::Listed(&list.presets[0])),
            &computer,
            &BTreeMap::new(),
            &[],
        );
        (
            row(&page, "resolution").value.clone(),
            row(&page, "upscaler").value.clone(),
        )
    };
    let from_preset = |value: &str, source: PresetSource| {
        RowValue::Preset(PresetValue {
            value: value.to_owned(),
            source,
        })
    };
    assert_eq!(
        picked(CardMaker::Nvidia, 24_576, Some((3840, 2160))),
        (
            from_preset("3840x2160", PresetSource::Measured),
            from_preset("dlss", PresetSource::Larp),
        )
    );
    assert_eq!(
        picked(CardMaker::Nvidia, 24_576, Some((2560, 1440))),
        (
            from_preset("2560x1440", PresetSource::Larp),
            from_preset("dlss", PresetSource::Larp),
        )
    );
    assert_eq!(
        picked(CardMaker::Amd, 16_384, Some((1920, 1080))),
        (
            from_preset("1920x1080", PresetSource::Larp),
            from_preset("fsr", PresetSource::Measured),
        )
    );
    assert_eq!(
        picked(CardMaker::Amd, 16_384, Some((3840, 2160))),
        (
            from_preset("2560x1440", PresetSource::Larp),
            from_preset("fsr", PresetSource::Measured),
        )
    );
}

#[test]
fn a_personal_change_wins_with_the_presets_value_beside_it() {
    let list = one(json!([
        { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
        { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
        { "name": "--stream-budget", "value": "3000", "source": "larp" },
    ]));
    let computer = computer(None, None);
    let changes = BTreeMap::from([
        ("LARP_FRAME_RATE".to_owned(), "75".to_owned()),
        ("--stream-budget".to_owned(), "2400".to_owned()),
    ]);
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Listed(&list.presets[0])),
        &computer,
        &changes,
        &[],
    );
    let rate = row(&page, "frame_rate");
    assert_eq!(
        rate.value,
        RowValue::Person {
            value: "75".to_owned(),
            preset: Some(PresetValue {
                value: "30".to_owned(),
                source: PresetSource::Larp,
            }),
        }
    );
    assert_eq!(
        stops(rate),
        [
            "15", "20", "25", "30", "35", "40", "45", "50", "55", "60", "75", "default",
        ]
    );

    let budget = row(&page, "stream_budget");
    assert_eq!(
        budget.value,
        RowValue::Person {
            value: "2400".to_owned(),
            preset: Some(PresetValue {
                value: "3000".to_owned(),
                source: PresetSource::Larp,
            }),
        }
    );
    assert_eq!(
        stops(budget),
        [
            "default", "1500", "1750", "2000", "2250", "2500", "2750", "3000", "3250", "3500",
            "3750", "4000", "4250", "4500", "4750", "5000", "5250", "5500", "5750", "6000", "6250",
            "6500", "6750", "7000", "7250", "7500", "7750", "8000", "2400",
        ]
    );

    assert_eq!(
        row(&page, "resolution").value,
        RowValue::Preset(PresetValue {
            value: "1920x1080".to_owned(),
            source: PresetSource::Larp,
        })
    );
    assert_eq!(page.launch.value("LARP_FRAME_RATE"), Some("75"));
    assert_eq!(page.launch.value("--stream-budget"), Some("2400"));
}

#[test]
fn an_unusable_change_stays_unusable_and_leaves_the_preset_value() {
    let list = one(json!([
        { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
        { "name": "gamma", "value": "15", "source": "larp" },
    ]));
    let computer = computer(None, None);
    let changes = BTreeMap::from([
        ("LARP_DLSS_PATH".to_owned(), "C:\\x.dll".to_owned()),
        ("LARP_RESOLUTION".to_owned(), "1x1".to_owned()),
        ("gamma".to_owned(), "31".to_owned()),
        ("style".to_owned(), "compact".to_owned()),
    ]);
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Listed(&list.presets[0])),
        &computer,
        &changes,
        &[],
    );
    assert_eq!(
        page.launch.unusable,
        Launch::new(
            Overrides::strict(),
            Some(&list.presets[0]),
            &computer,
            &changes
        )
        .unusable
    );
    assert_eq!(
        page.launch.unusable,
        [
            Unusable {
                name: "LARP_DLSS_PATH".to_owned(),
                why: Fault::UnknownSetting("LARP_DLSS_PATH".to_owned()),
            },
            Unusable {
                name: "LARP_RESOLUTION".to_owned(),
                why: Fault::Value {
                    name: "LARP_RESOLUTION",
                    value: "1x1".to_owned(),
                },
            },
            Unusable {
                name: "gamma".to_owned(),
                why: Fault::Value {
                    name: "gamma",
                    value: "31".to_owned(),
                },
            },
            Unusable {
                name: "style".to_owned(),
                why: Fault::Value {
                    name: "style",
                    value: "compact".to_owned(),
                },
            },
        ]
    );
    assert_eq!(
        row(&page, "resolution").value,
        RowValue::Preset(PresetValue {
            value: "1920x1080".to_owned(),
            source: PresetSource::Larp,
        })
    );
    assert_eq!(
        row(&page, "gamma").value,
        RowValue::Preset(PresetValue {
            value: "15".to_owned(),
            source: PresetSource::Larp,
        })
    );
    assert_eq!(row(&page, "style").value, RowValue::Default);
}

#[test]
fn default_in_effect_is_a_choice_of_its_row() {
    let list = one(json!([
        { "name": "vignette", "value": "default", "source": "larp" },
    ]));
    let computer = computer(None, None);
    let changes = BTreeMap::from([
        ("style".to_owned(), "default".to_owned()),
        ("panel_opacity".to_owned(), "default".to_owned()),
    ]);
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Listed(&list.presets[0])),
        &computer,
        &changes,
        &[],
    );
    let vignette = row(&page, "vignette");
    assert_eq!(stops(vignette), ["off", "on", "default"]);
    assert_eq!(
        vignette.value,
        RowValue::Preset(PresetValue {
            value: "default".to_owned(),
            source: PresetSource::Larp,
        })
    );
    let style = row(&page, "style");
    assert_eq!(stops(style), ["classic", "new", "default"]);
    assert_eq!(
        style.value,
        RowValue::Person {
            value: "default".to_owned(),
            preset: None,
        }
    );
    let opacity = row(&page, "panel_opacity");
    assert_eq!(opacity.control, Control::Slider);
    assert_eq!(
        stops(opacity),
        [
            "0", "5", "10", "15", "20", "25", "30", "35", "40", "45", "50", "55", "60", "65", "70",
            "75", "80", "85", "90", "95", "100", "default",
        ]
    );
    assert_eq!(
        opacity.value,
        RowValue::Person {
            value: "default".to_owned(),
            preset: None,
        }
    );
}

#[test]
fn default_suppresses_only_the_value_it_replaces() {
    let list = one(json!([
        { "name": "LARP_RESOLUTION", "value": "1920x1080", "source": "larp" },
        { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
    ]));
    let computer = computer(None, None);
    let changes = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "default".to_owned())]);
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Listed(&list.presets[0])),
        &computer,
        &changes,
        &[],
    );
    assert_eq!(
        row(&page, "resolution").value,
        RowValue::Person {
            value: "default".to_owned(),
            preset: Some(PresetValue {
                value: "1920x1080".to_owned(),
                source: PresetSource::Larp,
            }),
        }
    );
    assert_eq!(
        row(&page, "frame_rate").value,
        RowValue::Preset(PresetValue {
            value: "30".to_owned(),
            source: PresetSource::Larp,
        })
    );
    assert_eq!(
        page.launch.variables().collect::<Vec<_>>(),
        [("LARP_FRAME_RATE", "30")]
    );
    assert_eq!(
        page.launch.arguments().collect::<Vec<_>>(),
        Vec::<&str>::new()
    );
    assert_eq!(page.launch.unusable, []);

    let alone = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "default".to_owned())]);
    let page = graphics(Overrides::strict(), None, &computer, &alone, &[]);
    assert_eq!(
        row(&page, "resolution").value,
        RowValue::Person {
            value: "default".to_owned(),
            preset: None,
        }
    );
    assert_eq!(
        page.launch.variables().collect::<Vec<_>>(),
        Vec::<(&str, &str)>::new()
    );
}

#[test]
fn an_own_presets_values_are_told_apart_from_the_lists_and_from_a_change() {
    let computer = computer(None, None);
    let own = OwnPreset::new(
        "Mine".to_owned(),
        BTreeMap::from([
            ("gamma".to_owned(), "15".to_owned()),
            ("panel_opacity".to_owned(), "75".to_owned()),
            ("sync_interval".to_owned(), "9".to_owned()),
            ("future_option".to_owned(), "kept".to_owned()),
        ]),
    );
    let changes = BTreeMap::from([("panel_opacity".to_owned(), "50".to_owned())]);
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Own(&own)),
        &computer,
        &changes,
        &[],
    );
    assert_eq!(
        row(&page, "gamma").value,
        RowValue::Preset(PresetValue {
            value: "15".to_owned(),
            source: PresetSource::Own,
        })
    );
    assert_eq!(
        row(&page, "panel_opacity").value,
        RowValue::Person {
            value: "50".to_owned(),
            preset: Some(PresetValue {
                value: "75".to_owned(),
                source: PresetSource::Own,
            }),
        }
    );
    assert_eq!(row(&page, "sync_interval").value, RowValue::Default);
    assert_eq!(page.launch.origin, PresetOrigin::Own);
    assert_eq!(page.launch.value("gamma"), Some("15"));
    assert_eq!(page.launch.value("panel_opacity"), Some("50"));
    assert_eq!(
        page.launch.unusable,
        [
            Unusable {
                name: "future_option".to_owned(),
                why: Fault::UnknownSetting("future_option".to_owned()),
            },
            Unusable {
                name: "sync_interval".to_owned(),
                why: Fault::Value {
                    name: "sync_interval",
                    value: "9".to_owned(),
                },
            },
        ]
    );
}

/// R3 F2: the page shows SixStar's own default where the start writes it, under the preset and
/// the person's change, and larp's default only where neither sets one.
#[test]
fn sixstars_own_defaults_stand_under_the_preset_and_the_persons_change() {
    let own = [
        ("LARP_FRAME_RATE", "60"),
        ("ds_triggers", "1"),
        ("prompts", "auto"),
    ];
    let computer = computer(None, None);
    let page = graphics(Overrides::strict(), None, &computer, &BTreeMap::new(), &own);
    assert_eq!(
        row(&page, "frame_rate").value,
        RowValue::Own {
            value: "60".to_owned(),
        }
    );
    assert_eq!(
        row(&page, "ds_triggers").value,
        RowValue::Own {
            value: "1".to_owned(),
        }
    );
    let prompts = row(&page, "prompts");
    assert_eq!(
        prompts.value,
        RowValue::Own {
            value: "auto".to_owned(),
        }
    );
    assert_eq!(
        stops(prompts),
        ["auto", "xbox", "playstation", "nintendo", "keys"]
    );
    assert_eq!(row(&page, "vignette").value, RowValue::Default);

    // The person's change wins over SixStar's own default, without a preset value beside it.
    let changes = BTreeMap::from([("LARP_FRAME_RATE".to_owned(), "75".to_owned())]);
    let page = graphics(Overrides::strict(), None, &computer, &changes, &own);
    assert_eq!(
        row(&page, "frame_rate").value,
        RowValue::Person {
            value: "75".to_owned(),
            preset: None,
        }
    );

    // The preset's value wins over SixStar's own default.
    let list = one(json!([
        { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
    ]));
    let page = graphics(
        Overrides::strict(),
        Some(PresetRef::Listed(&list.presets[0])),
        &computer,
        &BTreeMap::new(),
        &own,
    );
    assert_eq!(
        row(&page, "frame_rate").value,
        RowValue::Preset(PresetValue {
            value: "30".to_owned(),
            source: PresetSource::Larp,
        })
    );
}
