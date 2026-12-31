//! Saving, changing, renaming, deleting and choosing presets of the person's own.

use std::collections::BTreeMap;
use std::fs;

use serde_json::json;
use sixstar::engine::list::{CardMaker, List, Overrides};
use sixstar::engine::preset::{
    Chosen, PresetChoice, PresetError, Reason, choose, delete, rename, resolve, save_as, update,
};
use sixstar::engine::state::{OwnPreset, Profile, Settings};

use crate::{card, computer, list, preset};

fn own(name: &str, settings: &[(&str, &str)]) -> OwnPreset {
    OwnPreset::new(
        name.to_owned(),
        settings
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
    )
}

fn list_of() -> List {
    list(
        json!([
            preset(
                "high",
                0,
                None,
                json!([
                    { "name": "LARP_UPSCALER", "value": "dlss", "source": "larp" },
                    { "name": "gamma", "value": "15", "source": "larp" },
                ])
            ),
            preset(
                "balanced",
                0,
                None,
                json!([{ "name": "LARP_UPSCALER", "value": "fsr", "source": "measured" }]),
            ),
        ]),
        json!([]),
    )
}

fn amd() -> sixstar::engine::preset::Computer {
    computer(
        Some(card("Card", Some(CardMaker::Amd), Some(8192))),
        Some((1920, 1080)),
    )
}

fn settings_from(json: &serde_json::Value) -> Settings {
    let folder = crate::nowhere().join("config");
    fs::create_dir_all(&folder).expect("create the config folder");
    fs::write(folder.join("settings.json"), json.to_string()).expect("write the settings");
    let loaded = Settings::load(&folder);
    fs::remove_dir_all(&folder).expect("remove the config folder");
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    loaded.settings
}

fn saved_json(settings: &Settings) -> serde_json::Value {
    let folder = crate::nowhere().join("config");
    settings.save(&folder).expect("save the settings");
    let bytes = fs::read(folder.join("settings.json")).expect("read the settings");
    fs::remove_dir_all(&folder).expect("remove the config folder");
    serde_json::from_slice(&bytes).expect("parse the settings")
}

#[test]
fn save_as_keeps_the_effective_settings_chooses_the_preset_and_clears_changes() {
    let list = list_of();
    let computer = amd();
    let mut settings = Settings::default();
    settings.profile = Profile::named("high".to_owned());
    settings.profile_switches = BTreeMap::from([
        ("gamma".to_owned(), "20".to_owned()),
        ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
    ]);
    save_as(&mut settings, &list, &computer, "  Mine  ").unwrap();
    assert_eq!(settings.profile, Profile::own("Mine".to_owned()));
    assert_eq!(settings.profile_switches, BTreeMap::new());
    assert_eq!(settings.own_presets.len(), 1);
    assert_eq!(settings.own_presets[0].name, "Mine");
    assert_eq!(
        settings.own_presets[0].settings,
        BTreeMap::from([
            ("LARP_UPSCALER".to_owned(), "dlss".to_owned()),
            ("gamma".to_owned(), "20".to_owned()),
            ("LARP_FRAME_RATE".to_owned(), "60".to_owned()),
        ])
    );

    settings
        .profile_switches
        .insert("gamma".to_owned(), "25".to_owned());
    save_as(&mut settings, &list, &computer, "Second").unwrap();
    let names: Vec<&str> = settings
        .own_presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    assert_eq!(names, ["Mine", "Second"]);
    assert_eq!(settings.profile, Profile::own("Second".to_owned()));
    assert_eq!(
        settings.own_presets[1]
            .settings
            .get("gamma")
            .map(String::as_str),
        Some("25")
    );
}

#[test]
fn save_as_refuses_a_bad_name_by_kind_and_changes_nothing() {
    let list = list_of();
    let computer = amd();
    let mut settings = Settings::default();
    settings.own_presets = vec![own("Mine", &[("gamma", "15")])];
    settings
        .profile_switches
        .insert("gamma".to_owned(), "20".to_owned());
    let before = settings.clone();
    let long = "a".repeat(65);
    let cases = [
        ("", PresetError::EmptyName),
        ("   \t\n", PresetError::EmptyName),
        (long.as_str(), PresetError::LongName),
        ("High\u{7}name", PresetError::ControlCharacter),
        ("high", PresetError::ListName),
        ("HIGH", PresetError::ListName),
        ("mine", PresetError::OwnName),
    ];
    for (name, why) in cases {
        assert_eq!(
            save_as(&mut settings, &list, &computer, name),
            Err(why),
            "{name:?}"
        );
        assert_eq!(settings, before, "{name:?}");
    }
    let exactly = "b".repeat(64);
    assert_eq!(save_as(&mut settings, &list, &computer, &exactly), Ok(()));
    assert_eq!(
        settings
            .own_presets
            .last()
            .map(|preset| preset.name.as_str()),
        Some(exactly.as_str())
    );
}

#[test]
fn update_replaces_an_own_presets_settings_and_clears_changes_keeping_its_place_and_fields() {
    let list = list_of();
    let computer = amd();
    let mut settings = settings_from(&json!({
        "version": 1,
        "own_presets": [
            {"name": "Mine", "settings": {"gamma": "15"}, "future_entry": {"deep": [1, true]}},
            {"name": "Other", "settings": {"gamma": "10", "style": "classic"}}
        ],
        "profile": {"kind": "own", "name": "Mine"},
        "profile_switches": {"gamma": "20"}
    }));
    let before = settings.clone();
    assert_eq!(
        update(&mut settings, &list, &computer, "Missing"),
        Err(PresetError::UnknownOwn)
    );
    assert_eq!(settings, before);

    update(&mut settings, &list, &computer, "Mine").unwrap();
    assert_eq!(settings.profile_switches, BTreeMap::new());
    assert_eq!(settings.profile, Profile::own("Mine".to_owned()));
    let names: Vec<&str> = settings
        .own_presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    assert_eq!(names, ["Mine", "Other"]);
    assert_eq!(
        settings.own_presets[0].settings,
        BTreeMap::from([("gamma".to_owned(), "20".to_owned())])
    );
    assert_eq!(
        settings.own_presets[1].settings,
        BTreeMap::from([
            ("gamma".to_owned(), "10".to_owned()),
            ("style".to_owned(), "classic".to_owned()),
        ])
    );
    assert_eq!(
        saved_json(&settings)["own_presets"][0]["future_entry"],
        json!({"deep": [1, true]})
    );

    let mut other = settings_from(&json!({
        "version": 1,
        "own_presets": [
            {"name": "Mine", "settings": {"gamma": "15"}},
            {"name": "Other", "settings": {"gamma": "10"}}
        ],
        "profile": {"kind": "own", "name": "Mine"},
        "profile_switches": {"gamma": "20"}
    }));
    update(&mut other, &list, &computer, "Other").unwrap();
    assert_eq!(other.profile, Profile::own("Mine".to_owned()));
    assert_eq!(
        other.own_presets[1].settings,
        BTreeMap::from([("gamma".to_owned(), "20".to_owned())])
    );
}

#[test]
fn rename_keeps_the_place_and_fields_and_the_choice_follows() {
    let list = list_of();
    let mut settings = settings_from(&json!({
        "version": 1,
        "own_presets": [
            {"name": "Mine", "settings": {"gamma": "15"}, "future_entry": true},
            {"name": "Second", "settings": {"gamma": "10", "style": "classic"}}
        ],
        "profile": {"kind": "own", "name": "Mine"}
    }));
    let before = settings.clone();
    let long = "a".repeat(65);
    let cases = [
        ("", PresetError::EmptyName),
        (long.as_str(), PresetError::LongName),
        ("High\u{7}name", PresetError::ControlCharacter),
        ("high", PresetError::ListName),
        ("second", PresetError::OwnName),
    ];
    for (name, why) in cases {
        assert_eq!(
            rename(&mut settings, &list, "Mine", name),
            Err(why),
            "{name:?}"
        );
        assert_eq!(settings, before, "{name:?}");
    }
    assert_eq!(
        rename(&mut settings, &list, "Missing", "New"),
        Err(PresetError::UnknownOwn)
    );
    assert_eq!(settings, before);

    rename(&mut settings, &list, "Mine", "Renamed").unwrap();
    assert_eq!(settings.profile, Profile::own("Renamed".to_owned()));
    let names: Vec<&str> = settings
        .own_presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    assert_eq!(names, ["Renamed", "Second"]);
    assert_eq!(
        settings.own_presets[0].settings,
        BTreeMap::from([("gamma".to_owned(), "15".to_owned())])
    );
    assert_eq!(
        saved_json(&settings)["own_presets"][0]["future_entry"],
        true
    );

    // Renaming a preset to its own name is allowed, and the choice follows a change of case.
    rename(&mut settings, &list, "Renamed", "Renamed").unwrap();
    assert_eq!(settings.profile, Profile::own("Renamed".to_owned()));
    rename(&mut settings, &list, "Renamed", "RENAMED").unwrap();
    assert_eq!(settings.profile, Profile::own("RENAMED".to_owned()));
    assert_eq!(settings.own_presets[0].name, "RENAMED");

    rename(&mut settings, &list, "Second", "Third").unwrap();
    assert_eq!(settings.profile, Profile::own("RENAMED".to_owned()));
    let names: Vec<&str> = settings
        .own_presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    assert_eq!(names, ["RENAMED", "Third"]);
}

#[test]
fn delete_removes_a_preset_and_the_chosen_one_returns_to_the_automatic_pick() {
    let mut settings = settings_from(&json!({
        "version": 1,
        "own_presets": [
            {"name": "Mine", "settings": {"gamma": "15"}},
            {"name": "Second", "settings": {"gamma": "10"}}
        ],
        "profile": {"kind": "own", "name": "Mine"},
        "profile_switches": {"gamma": "20"}
    }));
    let before = settings.clone();
    assert_eq!(
        delete(&mut settings, "Missing"),
        Err(PresetError::UnknownOwn)
    );
    assert_eq!(settings, before);

    delete(&mut settings, "Mine").unwrap();
    assert_eq!(settings.profile, Profile::automatic());
    assert_eq!(
        settings.profile_switches,
        BTreeMap::from([("gamma".to_owned(), "20".to_owned())])
    );
    let names: Vec<&str> = settings
        .own_presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    assert_eq!(names, ["Second"]);

    let mut other = settings_from(&json!({
        "version": 1,
        "own_presets": [
            {"name": "Mine", "settings": {"gamma": "15"}},
            {"name": "Second", "settings": {"gamma": "10"}}
        ],
        "profile": {"kind": "own", "name": "Second"}
    }));
    delete(&mut other, "Mine").unwrap();
    assert_eq!(other.profile, Profile::own("Second".to_owned()));
    let names: Vec<&str> = other
        .own_presets
        .iter()
        .map(|preset| preset.name.as_str())
        .collect();
    assert_eq!(names, ["Second"]);
    delete(&mut other, "Second").unwrap();
    assert_eq!(other.own_presets, []);
    assert_eq!(other.profile, Profile::automatic());
}

#[test]
fn choose_sets_the_preset_kind_and_refuses_an_unknown_choice() {
    let list = list_of();
    let mut settings = Settings::default();
    settings.own_presets = vec![
        own("Mine", &[("gamma", "15")]),
        own("high", &[("gamma", "10")]),
    ];
    settings
        .profile_switches
        .insert("gamma".to_owned(), "20".to_owned());

    choose(
        &mut settings,
        &list,
        PresetChoice::Listed("high".to_owned()),
    )
    .unwrap();
    assert_eq!(settings.profile, Profile::named("high".to_owned()));
    assert_eq!(settings.profile.listed(), Some("high"));
    assert_eq!(settings.profile.own_name(), None);
    assert_eq!(
        settings.profile_switches,
        BTreeMap::from([("gamma".to_owned(), "20".to_owned())])
    );

    choose(&mut settings, &list, PresetChoice::Own("high".to_owned())).unwrap();
    assert_eq!(settings.profile, Profile::own("high".to_owned()));
    assert_ne!(settings.profile, Profile::named("high".to_owned()));
    assert_eq!(settings.profile.own_name(), Some("high"));
    assert_eq!(settings.profile.listed(), None);

    let before = settings.clone();
    assert_eq!(
        choose(
            &mut settings,
            &list,
            PresetChoice::Listed("gone".to_owned())
        ),
        Err(PresetError::UnknownListed)
    );
    assert_eq!(
        choose(&mut settings, &list, PresetChoice::Own("gone".to_owned())),
        Err(PresetError::UnknownOwn)
    );
    assert_eq!(settings, before);
}

/// R3 F3: choosing the preset that is chosen already changes nothing: the stored choice keeps the
/// fields a newer launcher wrote inside it.
#[test]
fn choosing_the_same_preset_again_keeps_the_profile_as_it_was() {
    let list = list_of();
    let mut listed = settings_from(&json!({
        "version": 1,
        "profile": {"kind": "named", "name": "high", "source": "hardware"}
    }));
    let before = listed.clone();
    choose(&mut listed, &list, PresetChoice::Listed("high".to_owned())).unwrap();
    assert_eq!(listed, before);

    let mut own_chosen = settings_from(&json!({
        "version": 1,
        "own_presets": [{"name": "Mine", "settings": {"gamma": "15"}}],
        "profile": {"kind": "own", "name": "Mine", "source": "measured"}
    }));
    let before = own_chosen.clone();
    choose(&mut own_chosen, &list, PresetChoice::Own("Mine".to_owned())).unwrap();
    assert_eq!(own_chosen, before);

    // Another choice replaces the profile, as a choice of its own.
    let mut other = listed.clone();
    other.own_presets = vec![own("Mine", &[("gamma", "15")])];
    choose(&mut other, &list, PresetChoice::Own("Mine".to_owned())).unwrap();
    assert_eq!(other.profile, Profile::own("Mine".to_owned()));
}

/// F4: UPDATE and SAVE AS carry on what this launcher's table does not take, in the preset and
/// among the single changes; RENAME leaves them untouched.
#[test]
fn own_preset_operations_carry_settings_this_table_does_not_take() {
    let list = list_of();
    let computer = amd();
    let raw = json!({
        "version": 1,
        "own_presets": [
            {
                "name": "Mine",
                "settings": {
                    "gamma": "15",
                    "future_option": "kept",
                    "LARP_FRAME_RATE": "abc",
                    "LARP_DLSS_PATH": "C:\\x.dll",
                    "sandbox_off": "true"
                },
                "future_entry": "kept"
            },
            {"name": "Other", "settings": {"gamma": "10", "future_other": "stays"}}
        ],
        "profile": {"kind": "own", "name": "Mine"},
        "profile_switches": {
            "gamma": "20",
            "future_change": "from-single",
            "LARP_DLSS_PATH": "D:\\single.dll"
        }
    });
    let kept = [
        ("future_option", "kept"),
        ("LARP_FRAME_RATE", "abc"),
        ("sandbox_off", "true"),
        ("future_change", "from-single"),
        ("LARP_DLSS_PATH", "D:\\single.dll"),
    ];

    let mut settings = settings_from(&raw);
    update(&mut settings, &list, &computer, "Mine").unwrap();
    let updated = settings.own_presets[0].settings.clone();
    assert_eq!(updated.get("gamma").map(String::as_str), Some("20"));
    for (name, value) in kept {
        assert_eq!(
            updated.get(name).map(String::as_str),
            Some(value),
            "update: {name}"
        );
    }
    assert_eq!(settings.profile_switches, BTreeMap::new());
    assert_eq!(
        saved_json(&settings)["own_presets"][0]["future_entry"],
        json!("kept")
    );

    let mut settings = settings_from(&raw);
    save_as(&mut settings, &list, &computer, "New").unwrap();
    assert_eq!(settings.profile, Profile::own("New".to_owned()));
    let saved = settings
        .own_presets
        .iter()
        .find(|preset| preset.name == "New")
        .expect("the new preset")
        .settings
        .clone();
    assert_eq!(saved.get("gamma").map(String::as_str), Some("20"));
    for (name, value) in kept {
        assert_eq!(
            saved.get(name).map(String::as_str),
            Some(value),
            "save as: {name}"
        );
    }
    assert_eq!(settings.profile_switches, BTreeMap::new());

    // SAVE AS from a listed preset carries the unknown single changes alone.
    let mut listed = settings_from(&json!({
        "version": 1,
        "profile": {"kind": "named", "name": "high"},
        "profile_switches": {
            "gamma": "20",
            "future_change": "from-single",
            "LARP_DLSS_PATH": "D:\\single.dll"
        }
    }));
    save_as(&mut listed, &list, &computer, "Listed Copy").unwrap();
    let saved = listed.own_presets[0].settings.clone();
    assert_eq!(saved.get("gamma").map(String::as_str), Some("20"));
    assert_eq!(
        saved.get("future_change").map(String::as_str),
        Some("from-single")
    );
    assert_eq!(
        saved.get("LARP_DLSS_PATH").map(String::as_str),
        Some("D:\\single.dll")
    );

    // RENAME keeps the preset's unknown settings, its fields and the unknown single changes.
    let mut settings = settings_from(&raw);
    rename(&mut settings, &list, "Mine", "Renamed").unwrap();
    assert_eq!(settings.profile, Profile::own("Renamed".to_owned()));
    let renamed = settings
        .own_presets
        .iter()
        .find(|preset| preset.name == "Renamed")
        .expect("the renamed preset")
        .settings
        .clone();
    for (name, value) in [
        ("future_option", "kept"),
        ("LARP_FRAME_RATE", "abc"),
        ("LARP_DLSS_PATH", "C:\\x.dll"),
        ("sandbox_off", "true"),
    ] {
        assert_eq!(
            renamed.get(name).map(String::as_str),
            Some(value),
            "rename: {name}"
        );
    }
    assert_eq!(
        settings
            .profile_switches
            .get("future_change")
            .map(String::as_str),
        Some("from-single")
    );
    assert_eq!(
        saved_json(&settings)["own_presets"][0]["future_entry"],
        json!("kept")
    );

    // UPDATE of an own preset that is not chosen keeps its own unknown settings too.
    let mut settings = settings_from(&raw);
    update(&mut settings, &list, &computer, "Other").unwrap();
    let other = settings
        .own_presets
        .iter()
        .find(|preset| preset.name == "Other")
        .expect("Other")
        .settings
        .clone();
    assert_eq!(other.get("future_other").map(String::as_str), Some("stays"));
    assert_eq!(other.get("gamma").map(String::as_str), Some("20"));
    assert_eq!(
        other.get("future_change").map(String::as_str),
        Some("from-single")
    );
}

#[test]
fn unknown_and_bad_settings_in_an_own_preset_stay_untouched_through_a_save() {
    let raw = json!({
        "version": 1,
        "own_presets": [{
            "name": "Mine",
            "settings": {
                "gamma": "15",
                "future_option": "kept",
                "LARP_FRAME_RATE": "abc",
                "LARP_DLSS_PATH": "C:\\x.dll",
                "sandbox_off": "true",
                "graphics_quality_preset": "3",
                "texture_quality": "ultra",
                "async_compute_enabled": "on"
            },
            "future_entry": "kept"
        }],
        "profile": {"kind": "own", "name": "Mine"},
        "profile_switches": {"desired_fps": "60", "sharpen_intensity": "1"}
    });
    let settings = settings_from(&raw);
    assert_eq!(settings.own_presets[0].settings.len(), 8);
    let saved = saved_json(&settings);
    assert_eq!(
        saved["own_presets"][0]["settings"],
        raw["own_presets"][0]["settings"]
    );
    assert_eq!(saved["profile_switches"], raw["profile_switches"]);
    assert_eq!(saved["own_presets"][0]["future_entry"], "kept");

    let list = list_of();
    let computer = amd();
    let chosen = resolve(&list, &computer, &settings.profile, &settings.own_presets).unwrap();
    let launch = chosen
        .preset()
        .launch(Overrides::strict(), &computer, &settings.profile_switches);
    assert_eq!(launch.value("gamma"), Some("15"));
    assert_eq!(launch.value("future_option"), None);
    assert_eq!(launch.value("LARP_FRAME_RATE"), None);
    assert_eq!(launch.value("LARP_DLSS_PATH"), None);
    assert_eq!(launch.value("sandbox_off"), None);
    for retired in [
        "desired_fps",
        "graphics_quality_preset",
        "async_compute_enabled",
        "sharpen_intensity",
        "texture_quality",
    ] {
        assert_eq!(launch.value(retired), None, "{retired}");
    }
}

#[test]
fn a_new_list_leaves_own_presets_and_an_own_choice_alone_and_a_dropped_listed_one_falls_back() {
    let new_list = list(
        json!([preset(
            "other",
            0,
            None,
            json!([{ "name": "gamma", "value": "30", "source": "larp" }])
        )]),
        json!([]),
    );
    let computer = amd();
    let mut settings = Settings::default();
    settings.profile = Profile::own("Mine".to_owned());
    settings.own_presets = vec![own("Mine", &[("gamma", "15")])];
    let before = settings.clone();
    let chosen = resolve(
        &new_list,
        &computer,
        &settings.profile,
        &settings.own_presets,
    )
    .unwrap();
    let Chosen::Own(picked) = &chosen else {
        panic!("the own preset does not count: {chosen:?}");
    };
    assert_eq!(picked.preset.name, "Mine");
    let launch = chosen
        .preset()
        .launch(Overrides::strict(), &computer, &BTreeMap::new());
    assert_eq!(launch.value("gamma"), Some("15"));
    assert_eq!(launch.value("LARP_UPSCALER"), None);
    assert_eq!(settings, before);

    settings.profile = Profile::named("high".to_owned());
    let chosen = resolve(
        &new_list,
        &computer,
        &settings.profile,
        &settings.own_presets,
    )
    .unwrap();
    match chosen {
        Chosen::Listed(picked) => {
            assert_eq!(picked.preset.id, "other");
            assert_eq!(picked.gone.as_deref(), Some("high"));
            assert!(matches!(
                picked.reason,
                Reason::Card { .. } | Reason::Unknown { .. }
            ));
        }
        Chosen::Own(_) => panic!("the own preset does not count"),
    }
    assert_eq!(settings.own_presets, before.own_presets);
}
