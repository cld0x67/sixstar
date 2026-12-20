//! What a list can set, and what it cannot.

use serde_json::json;
use sixstar::engine::list::{ALLOWED, Fault, Place, Remedy, Setting, Values};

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
                choice.setting.allowed().place,
                choice
                    .setting
                    .allowed()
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
            (setting.name(), setting.value(), setting.allowed().place)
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
            assert_eq!(setting.allowed().place, Place::Variable, "{name}");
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
        (setting.name(), setting.value(), setting.allowed().place),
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
