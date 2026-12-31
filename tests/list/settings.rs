//! What a list can set, and what it cannot.

use serde_json::json;
use sixstar::engine::list::{
    ALLOWED, Destination, Fault, LetThrough, Overrides, Place, Remedy, Setting, Values, Variable,
};
use sixstar::engine::state::Settings;

use crate::bench::{Bench, fix, list, preset};

#[test]
fn setting_outside_the_table_costs_its_entry_alone() {
    let unknown = [
        "LARP_DLSS_PATH",
        "LARP_FSR_PATH",
        "LARP_MFG_UNLOCKER_DLL",
        "LARP_SHADER_REPLACE",
        "LARP_GAME_DIR",
        "WINEDLLOVERRIDES",
        "LD_PRELOAD",
        "PROTON_ENABLE_WAYLAND",
        "VK_ADD_LAYER_PATH",
        "VK_ICD_FILENAMES",
        "DXVK_LOG_PATH",
        "VKD3D_LOG_FILE",
        "PROTON_LOG_DIR",
        "DXVK_CONFIG_FILE",
        "PATH",
        "LARP_WINE_NO_SPARSE",
        "LARP_KEEP_GRAPHICS_PIPELINES",
        "larp_resolution",
        "LARP_RESOLUTION ",
        "LARP_RESOLUTION=1",
        "--execute",
        "--",
        "",
    ];
    let values = [
        ("LARP_RESOLUTION", "1x1"),
        ("LARP_RESOLUTION", "1920X1080"),
        ("LARP_RESOLUTION", ""),
        ("LARP_UPSCALER", "dittosr"),
        ("LARP_UPSCALER", "dlss "),
        ("LARP_FRAME_GENERATOR", "ditto"),
        ("--console", "series-s --execute"),
        ("--stream-budget", "0"),
        ("--stream-budget", "1048577"),
        ("--stream-budget", "99999999999999999999"),
        ("--stream-budget", "+5"),
        ("--stream-budget", "-5"),
        ("--stream-budget", "05"),
        ("--stream-budget", "5.5"),
        ("--stream-budget", "C:\\windows"),
        ("LARP_PIPELINE_BLOBS", "2"),
        ("LARP_PRELOAD_THREADS", "0"),
        ("LARP_PRELOAD_THREADS", "5"),
        ("LARP_PRELOAD_THREADS", "32"),
        ("RADV_EXPERIMENTAL", "transfer_queue,sparse"),
    ];
    let unknown = unknown.map(|name| (name, "1")).into_iter().chain([
        // `1` ended a run in an AMD card's page fault; `0` took an NVIDIA PC down.
        ("LARP_WINE_NO_SPARSE", "0"),
    ]);
    let unknown = unknown.map(|(name, value)| {
        let why = format!("this launcher does not know the setting \"{name}\"");
        (name, value, why)
    });
    let values = values.map(|(name, value)| {
        let why = format!("the setting {name} does not take the value \"{value}\"");
        (name, value, why)
    });

    let mut mixed = list(11);
    let mut reasons = Vec::new();
    for (index, (name, value, why)) in unknown.into_iter().chain(values).enumerate() {
        let id = format!("bad-{index}");
        let mut bad = preset(&id);
        let setting = json!({ "name": name, "value": value, "source": "larp" });
        bad["settings"].as_array_mut().unwrap().push(setting);
        mixed["presets"].as_array_mut().unwrap().push(bad);
        let mut bad = fix(&id);
        bad["setting"] = json!({ "name": name, "value": value });
        mixed["fixes"].as_array_mut().unwrap().push(bad);
        reasons.push((index + 2, id, why));
    }
    mixed["presets"]
        .as_array_mut()
        .unwrap()
        .push(preset("last"));
    mixed["fixes"].as_array_mut().unwrap().push(fix("last"));

    let read = Bench::read(&mixed);
    let presets: Vec<_> = read.presets.iter().map(|preset| &preset.id).collect();
    assert_eq!(presets, ["balanced", "last"]);
    let fixes: Vec<_> = read.fixes.iter().map(|fix| &fix.id).collect();
    assert_eq!(fixes, ["frame-generation", "last"]);
    let left_out: Vec<_> = read.left_out.iter().map(ToString::to_string).collect();
    let expected = ["preset", "fix"].into_iter().flat_map(|part| {
        reasons
            .iter()
            .map(move |(place, id, why)| format!("{part} {place} ({id}) is left out: {why}"))
    });
    assert_eq!(left_out, expected.collect::<Vec<_>>());
}

#[test]
fn a_list_takes_a_new_f10_option_or_leaves_its_entry_out_alone() {
    let mut good = list(11);
    good["presets"][0]["settings"] = json!([
        { "name": "gamma", "value": "15", "source": "larp" },
        { "name": "style", "value": "new", "source": "measured" },
        { "name": "language", "value": "default", "source": "larp" },
    ]);
    good["fixes"][0]["setting"] = json!({ "name": "gamma", "value": "16" });
    let read = Bench::read(&good);
    assert_eq!(read.left_out, []);
    assert_eq!(
        read.presets[0]
            .settings
            .iter()
            .map(|choice| (
                choice.setting.name(),
                choice.setting.value(),
                choice.setting.place(),
                choice
                    .setting
                    .allowed()
                    .expect("on the table")
                    .f10
                    .as_ref()
                    .expect("an F10 option")
                    .key,
            ))
            .collect::<Vec<_>>(),
        [
            ("gamma", "15", Place::File, "gamma"),
            ("style", "new", Place::File, "style"),
            ("language", "default", Place::File, "language"),
        ]
    );
    assert_eq!(
        read.fixes[0].remedy,
        Remedy::Setting(Setting::new("gamma", "16").unwrap())
    );

    let mut bad = list(11);
    bad["presets"][0]["settings"] = json!([{ "name": "gamma", "value": "31", "source": "larp" }]);
    bad["presets"].as_array_mut().unwrap().push(preset("last"));
    bad["fixes"][0]["setting"] = json!({ "name": "style", "value": "compact" });
    bad["fixes"].as_array_mut().unwrap().push(fix("last"));
    let read = Bench::read(&bad);
    let presets: Vec<&str> = read
        .presets
        .iter()
        .map(|preset| preset.id.as_str())
        .collect();
    assert_eq!(presets, ["last"]);
    let fixes: Vec<&str> = read.fixes.iter().map(|fixed| fixed.id.as_str()).collect();
    assert_eq!(fixes, ["last"]);
    let left_out: Vec<String> = read.left_out.iter().map(ToString::to_string).collect();
    let expected = [
        "preset 1 (balanced) is left out: the setting gamma does not take the value \"31\"",
        "fix 1 (frame-generation) is left out: the setting style does not take the value \"compact\"",
    ]
    .map(str::to_owned);
    assert_eq!(left_out, expected);
}

#[test]
fn setting_of_a_list_is_what_was_written() {
    let mut full = list(11);
    full["presets"][0]["settings"] = json!([
        { "name": "--stream-budget", "value": "2400", "source": "measured" },
        { "name": "radv_disable_dcc_stores", "value": "true", "source": "larp" },
    ]);
    let read = Bench::read(&full);
    let settings: Vec<_> = read.presets[0]
        .settings
        .iter()
        .map(|choice| {
            let setting = &choice.setting;
            (setting.name(), setting.value(), setting.place())
        })
        .collect();
    assert_eq!(
        settings,
        [
            ("--stream-budget", "2400", Place::Argument),
            ("radv_disable_dcc_stores", "true", Place::Variable),
        ]
    );
    let expected = Setting::new("LARP_FRAME_GENERATION", "off").unwrap();
    assert_eq!(read.fixes[0].remedy, Remedy::Setting(expected));
}

#[test]
fn table_is_the_one_that_was_checked_against_the_programs() {
    let mut names: Vec<&str> = ALLOWED
        .iter()
        .filter(|allowed| allowed.place != Place::File)
        .map(|allowed| allowed.name)
        .collect();
    names.sort_unstable();
    let mut expected = [
        "--console",
        "--stream-budget",
        "--card-budget",
        "LARP_RESOLUTION",
        "LARP_UPSCALER",
        "LARP_UPSCALER_SCALE",
        "LARP_SHARPENING",
        "LARP_TEXTURE_DETAIL",
        "LARP_DLSS_PRESET",
        "LARP_FRAME_GENERATION",
        "LARP_FRAME_GENERATOR",
        "LARP_FRAME_RATE",
        "LARP_REFLEX",
        "LARP_DISPLAY_MODE",
        "LARP_HDR",
        "LARP_HDR_MAX_NITS",
        "LARP_HDR_PAPER_WHITE",
        "LARP_PRELOAD_THREADS",
        "LARP_KEEP_DRAWN_PIPELINES",
        "LARP_KEEP_WORLD_LOAD",
        "LARP_PIPELINE_WAIT_MS",
        "LARP_PIPELINE_BLOBS",
        "LARP_KEPT_MIPS_MB",
        "LARP_AMD_GLASS_PREPASS",
        "LARP_FAST_DEFAULTS",
        "LARP_KILLS_BY_DEPTH",
        "LARP_GUARD_HOT",
        "LARP_WAIT_SPIN_US",
        "LARP_TITLE_WATCHDOG",
        "RADV_DEBUG",
        "RADV_EXPERIMENTAL",
        "radv_disable_dcc_stores",
        "PROTON_NO_NTSYNC",
        "PROTON_ENABLE_HDR",
        "PROTON_FORCE_HDR",
        "PROTON_NO_WM_DECORATION",
        "WAYLANDDRV_RAWINPUT",
        "PROTON_LOG",
        "PROTON_FSR4_INDICATOR",
        "PROTON_DLSS_INDICATOR",
        "DXVK_HUD",
        "DXVK_LOG_LEVEL",
        "DXVK_DEBUG",
        "VKD3D_DEBUG",
        "VKD3D_SHADER_DEBUG",
        "VKD3D_DISABLE_EXTENSIONS",
        "WINEDEBUG",
    ];
    expected.sort_unstable();
    assert_eq!(names, expected);
    for allowed in ALLOWED {
        let name = allowed.name;
        assert_ne!(allowed.harmless, "", "{name}");
        if allowed.place == Place::File {
            assert!(allowed.f10.is_some(), "{name}");
        } else {
            let argument = name.starts_with("--");
            assert_eq!(allowed.place == Place::Argument, argument, "{name}");
        }
        let values = match allowed.values {
            Values::OneOf(values) => {
                if allowed.place != Place::File {
                    for value in values {
                        assert!(!value.contains(['/', '\\', ':', ',']), "{name} {value}");
                    }
                }
                values.iter().copied().map(str::to_owned).collect()
            }
            Values::Whole { least, most } => {
                assert!(least < most, "{name}");
                assert!(
                    Setting::new(name, &(most + 1).to_string()).is_err(),
                    "{name}"
                );
                vec![least.to_string(), most.to_string()]
            }
            Values::Pathless => {
                Setting::new(name, "1").unwrap();
                for bad in ["/tmp/x", "\\tmp\\x", ".."] {
                    assert!(Setting::new(name, bad).is_err(), "{name}={bad}");
                }
                vec!["1".to_owned()]
            }
        };
        for value in values {
            let setting = Setting::new(name, &value).unwrap();
            assert_eq!((setting.name(), setting.value()), (name, value.as_str()));
        }
    }
}

#[test]
fn debug_variables_take_their_documented_pathless_values() {
    let cases: &[(&str, &[&str])] = &[
        ("PROTON_LOG", &["1", "+timestamp,+seh,+tid"]),
        ("PROTON_FSR4_INDICATOR", &["0", "1"]),
        ("PROTON_DLSS_INDICATOR", &["0", "1"]),
        (
            "DXVK_HUD",
            &[
                "1",
                "full",
                "devinfo,fps,gpuload",
                "fps,scale=1.5,opacity=0.5",
            ],
        ),
        (
            "DXVK_LOG_LEVEL",
            &["none", "error", "warn", "info", "debug"],
        ),
        ("DXVK_DEBUG", &["capture", "hang", "markers", "validation"]),
        (
            "VKD3D_DEBUG",
            &["none", "err", "info", "fixme", "warn", "trace"],
        ),
        (
            "VKD3D_SHADER_DEBUG",
            &["none", "err", "info", "fixme", "warn", "trace"],
        ),
        (
            "WINEDEBUG",
            &[
                "-all",
                "+relay",
                "warn+all",
                "fixme-all,warn+cursor,+relay",
                "+timestamp,+pid,+tid,+seh",
            ],
        ),
    ];
    for &(name, values) in cases {
        for &value in values {
            let setting =
                Setting::new(name, value).unwrap_or_else(|fault| panic!("{name}={value}: {fault}"));
            assert_eq!((setting.name(), setting.value()), (name, value));
            assert_eq!(setting.place(), Place::Variable, "{name}");
        }
    }
}

#[test]
fn only_an_f10_option_treats_default_as_its_own_sentinel() {
    for allowed in ALLOWED {
        match Setting::new(allowed.name, "default") {
            Ok(setting) => {
                assert_eq!(
                    setting.is_default(),
                    allowed.f10.is_some(),
                    "{}",
                    allowed.name
                );
            }
            Err(fault) => {
                assert!(allowed.f10.is_none(), "{}: {fault}", allowed.name);
                assert!(
                    !matches!(allowed.values, Values::Pathless),
                    "{}: {fault}",
                    allowed.name
                );
                assert_eq!(
                    fault,
                    Fault::Value {
                        name: allowed.name,
                        value: "default".to_owned(),
                    },
                    "{}",
                    allowed.name
                );
            }
        }
    }
    for name in ["PROTON_LOG", "DXVK_HUD", "WINEDEBUG"] {
        let setting = Setting::new(name, "default").expect("a literal default");
        assert_eq!(
            (setting.name(), setting.value(), setting.is_default()),
            (name, "default", false),
            "{name}"
        );
    }
}

#[test]
fn a_launch_consumer_keeps_the_original_name_and_value_guards() {
    for allowed in ALLOWED {
        match Setting::for_launch(allowed.name, "default") {
            Ok(setting) => {
                assert_eq!(allowed.place, Place::Variable, "{}", allowed.name);
                assert!(allowed.f10.is_none(), "{}", allowed.name);
                assert!(
                    matches!(allowed.values, Values::Pathless),
                    "{}",
                    allowed.name
                );
                assert_eq!(
                    (setting.name(), setting.value(), setting.is_default()),
                    (allowed.name, "default", false),
                    "{}",
                    allowed.name
                );
            }
            Err(fault) => {
                let expected = if allowed.place == Place::File {
                    Fault::UnknownSetting(allowed.name.to_owned())
                } else {
                    assert!(
                        allowed.f10.is_some() || !matches!(allowed.values, Values::Pathless),
                        "{}: {fault}",
                        allowed.name
                    );
                    Fault::Value {
                        name: allowed.name,
                        value: "default".to_owned(),
                    }
                };
                assert_eq!(fault, expected, "{}", allowed.name);
            }
        }
        if allowed.place == Place::File {
            let choices = allowed.f10.as_ref().expect("an F10 option").choices[0];
            for value in [choices, "31"] {
                assert_eq!(
                    Setting::for_launch(allowed.name, value),
                    Err(Fault::UnknownSetting(allowed.name.to_owned())),
                    "{}/{value}",
                    allowed.name
                );
            }
        } else {
            let value = match allowed.values {
                Values::OneOf(values) => values[0].to_owned(),
                Values::Whole { least, .. } => least.to_string(),
                Values::Pathless => "1".to_owned(),
            };
            let setting = Setting::for_launch(allowed.name, &value)
                .unwrap_or_else(|fault| panic!("{}/{value}: {fault}", allowed.name));
            assert_eq!(
                (setting.name(), setting.value()),
                (allowed.name, value.as_str())
            );
        }
    }
}

#[test]
fn debug_variables_refuse_a_path_and_path_named_variables_stay_out() {
    let added: [&'static str; 9] = [
        "PROTON_LOG",
        "PROTON_FSR4_INDICATOR",
        "PROTON_DLSS_INDICATOR",
        "DXVK_HUD",
        "DXVK_LOG_LEVEL",
        "DXVK_DEBUG",
        "VKD3D_DEBUG",
        "VKD3D_SHADER_DEBUG",
        "WINEDEBUG",
    ];
    for name in added {
        for value in ["/tmp/x", "\\tmp\\x", "C:\\windows", "../x", "a..b", ""] {
            assert_eq!(
                Setting::new(name, value),
                Err(Fault::Value {
                    name,
                    value: value.to_owned(),
                }),
                "{name}={value}"
            );
        }
    }
    // Every Wine program prints Wine's usage on this word and ends at once.
    assert_eq!(
        Setting::new("WINEDEBUG", "help"),
        Err(Fault::Value {
            name: "WINEDEBUG",
            value: "help".to_owned(),
        })
    );
    for name in [
        "VK_ICD_FILENAMES",
        "DXVK_LOG_PATH",
        "VKD3D_LOG_FILE",
        "PROTON_LOG_DIR",
        "DXVK_CONFIG_FILE",
        "DXVK_SHADER_CACHE_PATH",
        "VKD3D_DESCRIPTOR_QA_LOG",
        "PROTON_DEBUG_DIR",
    ] {
        assert_eq!(
            Setting::new(name, "1"),
            Err(Fault::UnknownSetting(name.to_owned())),
            "{name}"
        );
    }
}

/// NVIDIA's clothing workaround takes its one value alone; the shader-heap variable, which changes
/// only what larp says on Linux, and the variables that take a computer down stay off the table.
#[test]
fn nvidia_workaround_takes_one_value_and_the_heap_variable_stays_out() {
    let setting = Setting::new("VKD3D_DISABLE_EXTENSIONS", "VK_NV_raw_access_chains").unwrap();
    assert_eq!(
        (setting.name(), setting.value(), setting.place()),
        (
            "VKD3D_DISABLE_EXTENSIONS",
            "VK_NV_raw_access_chains",
            Place::Variable
        )
    );
    for value in [
        "VK_EXT_descriptor_heap",
        "VK_NV_raw_access_chains,VK_EXT_mesh_shader",
        "VK_EXT_mesh_shader,VK_NV_raw_access_chains",
        "vk_nv_raw_access_chains",
        " VK_NV_raw_access_chains",
        "VK_NV_raw_access_chains ",
        "",
    ] {
        assert_eq!(
            Setting::new("VKD3D_DISABLE_EXTENSIONS", value),
            Err(Fault::Value {
                name: "VKD3D_DISABLE_EXTENSIONS",
                value: value.to_owned(),
            }),
            "{value:?}"
        );
    }
    for (name, value) in [
        ("DXVK_NVAPI_DRS_SETTINGS", "0x1ABC0F=0x80000000"),
        ("LARP_LOOP_EXIT", "1"),
        ("LARP_WINE_NO_SPARSE", "1"),
        ("LARP_WINE_NO_SPARSE", "0"),
    ] {
        assert_eq!(
            Setting::new(name, value),
            Err(Fault::UnknownSetting(name.to_owned())),
            "{name}={value}"
        );
    }
}

/// A preset or known fix naming a variable the Proton page's switches decide stays in the list
/// whole, never skipped or marked unknown: the start decides those names.
#[test]
fn switch_decided_names_keep_a_preset_and_a_fix_in_the_list() {
    for name in [
        "PROTON_NO_NTSYNC",
        "PROTON_ENABLE_HDR",
        "LARP_HDR",
        "PROTON_FORCE_HDR",
        "WAYLANDDRV_RAWINPUT",
        "PROTON_NO_WM_DECORATION",
    ] {
        for value in ["0", "1"] {
            let mut full = list(11);
            full["presets"][0]["settings"] = json!([
                { "name": name, "value": value, "source": "larp" },
                { "name": "LARP_FRAME_RATE", "value": "30", "source": "larp" },
            ]);
            full["fixes"][0]["setting"] = json!({ "name": name, "value": value });
            let read = Bench::read(&full);
            assert_eq!(read.left_out, [], "{name}={value}");
            let settings: Vec<_> = read.presets[0]
                .settings
                .iter()
                .map(|choice| (choice.setting.name(), choice.setting.value()))
                .collect();
            assert_eq!(
                settings,
                [(name, value), ("LARP_FRAME_RATE", "30")],
                "{name}={value}"
            );
            assert_eq!(
                read.fixes[0].remedy,
                Remedy::Setting(Setting::new(name, value).unwrap()),
                "{name}={value}"
            );
        }
    }
}

fn lists_off() -> Overrides {
    let mut settings = Settings::default();
    settings.lists_off = true;
    Overrides::of(&settings)
}

#[test]
fn without_the_switch_the_table_answers_as_before() {
    let strict = Overrides::strict();
    assert_eq!(
        strict.setting("gamma", "15", None),
        Setting::new("gamma", "15")
    );
    for (name, value, fault) in [
        (
            "gamma",
            "999",
            Fault::Value {
                name: "gamma",
                value: "999".to_owned(),
            },
        ),
        (
            "picture/foo",
            "1",
            Fault::UnknownSetting("picture/foo".to_owned()),
        ),
        (
            "DXVK_CONFIG_FILE",
            "/x",
            Fault::UnknownSetting("DXVK_CONFIG_FILE".to_owned()),
        ),
    ] {
        assert_eq!(
            strict
                .setting(name, value, Some(Destination::Picture))
                .unwrap_err(),
            fault,
            "{name}={value}"
        );
    }
    assert_eq!(
        Setting::new("picture/foo", "1"),
        Err(Fault::UnknownSetting("picture/foo".to_owned()))
    );
}

#[test]
fn with_the_switch_on_a_known_key_keeps_its_place_and_takes_any_value() {
    let overrides = lists_off();
    let frame_rate = overrides
        .setting("LARP_FRAME_RATE", "2000", None)
        .expect("any value");
    assert_eq!(
        (frame_rate.name(), frame_rate.value(), frame_rate.place()),
        ("LARP_FRAME_RATE", "2000", Place::Variable)
    );
    let gamma = overrides.setting("gamma", "999", None).expect("any value");
    assert_eq!(
        (gamma.name(), gamma.value(), gamma.place()),
        ("gamma", "999", Place::File)
    );
    // A stored name that carries another section still names the table's key.
    let stored = overrides
        .setting("untested/gamma", "999", None)
        .expect("table place wins");
    assert_eq!((stored.name(), stored.place()), ("gamma", Place::File));
    // A hidden character stays refused.
    for bad in ["a\nb", "a\rb", "a\0b", "a\u{2028}b"] {
        assert!(
            matches!(
                overrides.setting("gamma", bad, None),
                Err(Fault::Value { .. })
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn with_the_switch_on_a_key_the_table_lacks_goes_under_the_section_it_names() {
    let overrides = lists_off();
    for (section, key, stored) in [
        (Destination::Picture, "foo", "picture/foo"),
        (Destination::Untested, "foo", "untested/foo"),
        (Destination::MenuStyle, "foo", "menu/foo"),
        (Destination::Controls, "foo", "controls/foo"),
    ] {
        let value = if section == Destination::Controls {
            "a value"
        } else {
            "a value; with # marks"
        };
        let setting = overrides
            .setting(key, value, Some(section))
            .expect("custom");
        assert_eq!(setting.name(), stored);
        assert_eq!(setting.custom(), Some((section, key)));
        assert_eq!(setting.place(), Place::File);
        assert!(setting.allowed().is_none());
        // The stored name reads back to the same setting.
        assert_eq!(
            overrides.setting(stored, setting.value(), None),
            Ok(setting)
        );
    }
    // A key without a section, or with a section no larp file has, stays refused.
    assert_eq!(
        overrides.setting("foo", "1", None),
        Err(Fault::UnknownSetting("foo".to_owned()))
    );
    assert_eq!(
        overrides.setting("weird/foo", "1", None),
        Err(Fault::UnknownSetting("weird/foo".to_owned()))
    );
    // A key with a hidden character, `=` or a shape larp's file cannot hold stays refused.
    for bad in [
        "",
        "foo\nbar",
        "foo\rbar",
        "foo\0bar",
        "a=b",
        "[untested]",
        ";comment",
        "#comment",
        " foo",
        "foo ",
    ] {
        assert!(
            overrides
                .setting(bad, "1", Some(Destination::Picture))
                .is_err(),
            "{bad:?}"
        );
    }
    for bad in ["a\nb", "a\rb", "a\0b", "a\u{2028}b"] {
        assert!(
            overrides
                .setting("foo", bad, Some(Destination::Picture))
                .is_err(),
            "{bad:?}"
        );
    }
    // A key that itself starts with a section name is held under the picked section when the
    // section is given, and read back from the stored name.
    let doubled = overrides
        .setting("menu/foo", "1", Some(Destination::Picture))
        .expect("raw key");
    assert_eq!(doubled.name(), "picture/menu/foo");
    assert_eq!(doubled.custom(), Some((Destination::Picture, "menu/foo")));
    assert_eq!(
        overrides.setting("picture/menu/foo", "1", None),
        Ok(doubled)
    );
}

#[test]
fn the_variables_list_names_what_sixstar_takes_and_refuses_what_it_cannot_store() {
    use std::ffi::OsStr;
    assert_eq!(
        Overrides::strict().variable(OsStr::new("MANGOHUD")),
        Variable::Refused
    );
    let overrides = lists_off();
    assert_eq!(
        overrides.variable(OsStr::new("MANGOHUD")),
        Variable::Allowed
    );
    assert_eq!(
        overrides.variable(OsStr::new("LD_PRELOAD")),
        Variable::Allowed
    );
    for taken in [
        "HOME",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "PATH",
        "WINEPREFIX",
        "LARP_DATA_DIR",
        "LARP_CACHE_DIR",
        "LARP_SAFE_MODE",
        "PROTONPATH",
        "PRESSURE_VESSEL_FILESYSTEMS_RW",
        "PULSE_SERVER",
        "SIXSTAR_LARP",
        "LARP_INPUT_SCRIPT",
    ] {
        assert_eq!(
            overrides.variable(OsStr::new(taken)),
            Variable::Taken,
            "{taken}"
        );
        assert!(overrides.taken_by_sixstar(OsStr::new(taken)), "{taken}");
    }
    for bad in ["", "A=B", "A\0B"] {
        assert_eq!(
            overrides.variable(OsStr::new(bad)),
            Variable::Refused,
            "{bad:?}"
        );
    }
}

#[test]
fn the_let_through_line_names_each_kind() {
    assert_eq!(LetThrough::default().to_string(), "nothing");
    let used = LetThrough {
        variables: vec!["MANGOHUD".to_owned()],
        taken: vec!["HOME".to_owned()],
        settings: vec!["picture/foo".to_owned()],
        proton: Some(std::path::PathBuf::from("/tools/GE-Proton10")),
    };
    assert_eq!(
        used.to_string(),
        "variables MANGOHUD; taken by SixStar HOME; settings picture/foo; older Proton /tools/GE-Proton10"
    );
}

#[test]
fn with_the_switch_on_a_custom_line_is_accepted_only_when_it_reads_back() {
    let overrides = lists_off();
    for (section, key, value) in [
        (Destination::Picture, "foo", "1"),
        (Destination::Picture, "foo", "a;b"),
        (Destination::Picture, "foo", "a # b"),
        (Destination::Picture, "foo", "a\"b"),
        (Destination::Picture, "foo", "\"abc"),
        (Destination::Picture, "foo", " two "),
        (Destination::Picture, "foo", ""),
        (Destination::Untested, "bar", "two words"),
        (Destination::MenuStyle, "foo", "dark"),
        (Destination::MenuStyle, "foo", "a;b"),
        (Destination::Controls, "foo", "5"),
        (Destination::Controls, "foo", ""),
    ] {
        let setting = overrides
            .setting(key, value, Some(section))
            .unwrap_or_else(|why| panic!("{section:?} {key}={value:?} was refused: {why}"));
        assert_eq!(setting.value(), value);
        assert_eq!(setting.custom(), Some((section, key)));
    }
    for (section, key, value) in [
        (Destination::Picture, "foo", "a\" ; b"),
        (Destination::Picture, "foo", "a\";b"),
        (Destination::MenuStyle, "foo", " spaced "),
        (Destination::MenuStyle, "foo", ""),
        (Destination::Controls, "foo", "a;b"),
        (Destination::Controls, "foo", "a#b"),
        (Destination::Controls, "foo", " spaced "),
        (Destination::Controls, "foo", "5 "),
        (Destination::Controls, "Foo", "5"),
    ] {
        assert!(
            matches!(
                overrides.setting(key, value, Some(section)),
                Err(Fault::Shape(_))
            ),
            "{section:?} {key}={value:?} was accepted"
        );
    }
    for (section, key) in [
        (Destination::Controls, "foo;bar"),
        (Destination::MenuStyle, "foo#bar"),
        (Destination::Picture, "a=b"),
        (Destination::Picture, " foo"),
    ] {
        assert!(
            matches!(
                overrides.setting(key, "1", Some(section)),
                Err(Fault::Word { .. })
            ),
            "{section:?} key {key:?} was accepted"
        );
    }
    assert!(matches!(
        overrides.setting("foo\nbar", "1", Some(Destination::Picture)),
        Err(Fault::Hidden { .. })
    ));
    assert!(matches!(
        overrides.setting("foo", "a\tb", Some(Destination::Picture)),
        Err(Fault::Hidden { .. })
    ));
    let long_key = "k".repeat(257);
    assert_eq!(
        overrides.setting(&long_key, "1", Some(Destination::Picture)),
        Err(Fault::TooLong {
            field: "setting name",
            length: 257,
            limit: 256,
        })
    );
    assert_eq!(
        overrides
            .setting(&"k".repeat(256), "1", Some(Destination::Picture))
            .map(|setting| setting.value().to_owned()),
        Ok("1".to_owned())
    );
    let long_value = "v".repeat(4097);
    assert_eq!(
        overrides.setting("foo", &long_value, Some(Destination::Picture)),
        Err(Fault::TooLong {
            field: "setting value",
            length: 4097,
            limit: 4096,
        })
    );
    assert_eq!(
        overrides
            .setting("foo", &"v".repeat(4096), Some(Destination::Picture))
            .map(|setting| setting.value().chars().count()),
        Ok(4096)
    );
}

#[test]
fn with_the_switch_on_a_known_key_is_the_row_by_any_name() {
    let overrides = lists_off();
    let frame = overrides
        .setting("frame_rate", "120", Some(Destination::Picture))
        .expect("the row by larp's key");
    assert_eq!(
        (frame.name(), frame.place(), frame.custom()),
        ("LARP_FRAME_RATE", Place::Variable, None)
    );
    assert_eq!(
        overrides.setting("picture/frame_rate", "120", None),
        Ok(frame.clone())
    );
    assert_eq!(overrides.setting("frame_rate", "120", None), Ok(frame));
    let renamed = overrides
        .setting("lod_scale", "1.5", Some(Destination::Picture))
        .expect("the row by its earlier key");
    assert_eq!(
        (renamed.name(), renamed.place(), renamed.custom()),
        ("object_detail_distance", Place::File, None)
    );
    for key in ["Sensitivity", "sensitivity", "mouse_sensitivity"] {
        let setting = overrides
            .setting(key, "2", Some(Destination::Controls))
            .expect("the controls row in any case");
        assert_eq!(
            (setting.name(), setting.place(), setting.custom()),
            ("sensitivity", Place::File, None),
            "{key}"
        );
    }
    let argument = overrides
        .setting("card_budget", "4096", Some(Destination::MenuStyle))
        .expect("an argument row by its larp key");
    assert_eq!(
        (argument.name(), argument.place(), argument.custom()),
        ("--card-budget", Place::Argument, None)
    );
    overrides
        .setting("gamma", "999", None)
        .expect("an out-of-table value for a file row");
    assert!(matches!(
        overrides.setting("gamma", "a\" ; b", None),
        Err(Fault::Shape(_))
    ));
    assert!(matches!(
        overrides.setting("gamma", " 999 ", None),
        Err(Fault::Shape(_))
    ));
    // With the switch off only the row's own name is known, as before.
    assert_eq!(
        Overrides::strict().setting("frame_rate", "60", None),
        Err(Fault::UnknownSetting("frame_rate".to_owned()))
    );
    assert_eq!(
        Overrides::strict().setting("mouse_sensitivity", "1.0", None),
        Err(Fault::UnknownSetting("mouse_sensitivity".to_owned()))
    );
}

#[test]
fn with_the_switch_on_variable_names_and_values_are_bounded() {
    use std::ffi::OsStr;
    let overrides = lists_off();
    assert_eq!(
        Overrides::variable_name_fault(OsStr::new("A\nB")),
        Some(Fault::Hidden {
            field: "variable name",
        })
    );
    assert_eq!(
        Overrides::variable_name_fault(OsStr::new("A\u{7f}B")),
        Some(Fault::Hidden {
            field: "variable name",
        })
    );
    assert_eq!(
        Overrides::variable_name_fault(OsStr::new("")),
        Some(Fault::Empty {
            field: "variable name",
        })
    );
    assert_eq!(overrides.variable(OsStr::new("A\nB")), Variable::Refused);
    let long_name = "A".repeat(257);
    assert_eq!(
        Overrides::variable_name_fault(OsStr::new(&long_name)),
        Some(Fault::TooLong {
            field: "variable name",
            length: 257,
            limit: 256,
        })
    );
    assert_eq!(
        overrides.variable(OsStr::new(&"A".repeat(256))),
        Variable::Allowed
    );
    assert_eq!(
        Overrides::variable_value_fault("a\nb"),
        Some(Fault::Hidden {
            field: "variable value",
        })
    );
    assert_eq!(
        Overrides::variable_value_fault(&"v".repeat(4097)),
        Some(Fault::TooLong {
            field: "variable value",
            length: 4097,
            limit: 4096,
        })
    );
    assert_eq!(Overrides::variable_value_fault(&"v".repeat(4096)), None);
}

/// larp keeps two settings of its own under `[layer]`, at the end of its file, and takes a key's last
/// line: one of them under another section would be accepted and never count.
#[test]
fn larps_layer_settings_are_taken_for_their_own_section_alone() {
    let overrides = lists_off();
    for key in ["pipeline_cache_dir", "keep_graphics_pipelines"] {
        let setting = overrides
            .setting(key, "on", Some(Destination::Layer))
            .expect("larp's own section");
        assert_eq!(setting.custom(), Some((Destination::Layer, key)));
        assert_eq!(
            overrides.setting(&format!("layer/{key}"), "on", None),
            Ok(setting)
        );
        for section in [
            Destination::Picture,
            Destination::Untested,
            Destination::MenuStyle,
            Destination::Controls,
        ] {
            assert!(
                matches!(
                    overrides.setting(key, "on", Some(section)),
                    Err(Fault::Shape(_))
                ),
                "{key} under {section:?}"
            );
        }
    }
}

#[test]
fn a_variable_name_is_compared_without_letter_case() {
    use std::ffi::OsStr;
    let overrides = lists_off();
    let row = overrides
        .setting("larp_frame_rate", "120", None)
        .expect("the row in any letter case");
    assert_eq!(row.name(), "LARP_FRAME_RATE");
    for name in [
        "larp_data_dir",
        "Larp_Data_Dir",
        "larp_safe_mode",
        "WinePrefix",
        "home",
    ] {
        assert_eq!(
            overrides.variable(OsStr::new(name)),
            Variable::Taken,
            "{name}"
        );
        assert!(overrides.taken_by_sixstar(OsStr::new(name)), "{name}");
    }
}
