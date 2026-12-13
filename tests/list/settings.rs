//! What a list can set, and what it cannot.

use serde_json::json;
use sixstar::engine::list::{ALLOWED, Place, Remedy, Setting, Values};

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
    let names: Vec<_> = ALLOWED.iter().map(|allowed| allowed.name).collect();
    assert_eq!(
        names,
        [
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
        ]
    );
    for allowed in ALLOWED {
        let name = allowed.name;
        assert_ne!(allowed.harmless, "", "{name}");
        let argument = name.starts_with("--");
        assert_eq!(allowed.place == Place::Argument, argument, "{name}");
        let values = match allowed.values {
            Values::OneOf(values) => {
                for value in values {
                    assert!(!value.contains(['/', '\\', ':', ',']), "{name} {value}");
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
        };
        for value in values {
            let setting = Setting::new(name, &value).unwrap();
            assert_eq!((setting.name(), setting.value()), (name, value.as_str()));
        }
    }
}
