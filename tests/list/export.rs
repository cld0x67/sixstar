//! larp's settings export file, written and read through the table.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use sixstar::engine::list::export::{
    FILE_NAME, Import, ImportError, MAX_BYTES, parse, parse_with, render,
};
use sixstar::engine::list::{ALLOWED, DefaultValue, Destination, F10, Overrides, Setting};
use sixstar::engine::preset::{Computer, Launch};
use sixstar::engine::state::{Profile, Settings};

use crate::bench::{Bench, Folder, list};

/// The F10 option of larp's key.
fn option(key: &str) -> &'static F10 {
    ALLOWED
        .iter()
        .find_map(|allowed| allowed.f10.as_ref().filter(|option| option.key == key))
        .expect("an F10 option")
}

/// The export's sections with their keys and values, in order.
fn sections(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            out.push((name.to_owned(), Vec::new()));
        } else if line.is_empty() {
            continue;
        } else if let Some((key, value)) = line.split_once(" = ") {
            out.last_mut()
                .expect("a key after a section")
                .1
                .push((key.to_owned(), value.to_owned()));
        } else {
            panic!("unexpected export line {line:?}");
        }
    }
    out
}

#[test]
fn an_export_holds_the_effective_value_of_every_offered_option_in_larps_format() {
    let current = Bench::read(&list(11));
    let changes = BTreeMap::from([
        ("gamma".to_owned(), "7".to_owned()),
        ("LARP_RESOLUTION".to_owned(), "1920x1080".to_owned()),
        ("LARP_FRAME_RATE".to_owned(), "75".to_owned()),
        ("style".to_owned(), "new".to_owned()),
        ("sensitivity".to_owned(), "1.5".to_owned()),
        ("profile".to_owned(), "modern".to_owned()),
        ("LARP_HDR".to_owned(), "1".to_owned()),
        ("--stream-budget".to_owned(), "4000".to_owned()),
        ("--card-budget".to_owned(), "8192".to_owned()),
        ("radv_disable_dcc_stores".to_owned(), "true".to_owned()),
    ]);
    let launch = Launch::new(
        Overrides::strict(),
        current.presets.first(),
        &Computer::default(),
        &changes,
    );
    let effective: Vec<Setting> = launch
        .settings
        .into_iter()
        .map(|applied| applied.setting)
        .collect();
    let text = render(&effective);

    assert_eq!(FILE_NAME, "larp-settings-export.ini");
    assert!(
        text.starts_with("[larp-settings]\nformat = larp-settings\nversion = 1\n\n[settings]\n"),
        "{text}"
    );
    assert!(text.ends_with('\n') && !text.contains('\r'));

    let mut expected = vec![(
        "larp-settings".to_owned(),
        vec![
            ("format".to_owned(), "larp-settings".to_owned()),
            ("version".to_owned(), "1".to_owned()),
        ],
    )];
    for section in ["settings", "menu", "controls"] {
        let lines = ALLOWED
            .iter()
            .filter_map(|allowed| {
                let f10 = allowed.f10.as_ref()?;
                if allowed.switch_decided() || matches!(f10.key, "stream_budget" | "card_budget") {
                    return None;
                }
                let saved = match f10.saved {
                    Destination::Picture | Destination::Untested | Destination::Layer => "settings",
                    Destination::MenuStyle => "menu",
                    Destination::Controls => "controls",
                };
                if saved != section {
                    return None;
                }
                let written = match f10.key {
                    "console" => "series-s".to_owned(),
                    "resolution" => "1920x1080".to_owned(),
                    "gamma" => "7".to_owned(),
                    "style" => "new".to_owned(),
                    "sensitivity" => "1.50".to_owned(),
                    "profile" => "modern".to_owned(),
                    "keyboard_driving" => "0".to_owned(),
                    "frame_rate" => return None,
                    _ if saved == "settings" => "default".to_owned(),
                    _ => match f10.default {
                        DefaultValue::Choice(choice) => f10.write(choice)?,
                        DefaultValue::Own(_)
                        | DefaultValue::Dynamic
                        | DefaultValue::FollowsProfile => return None,
                    },
                };
                if written == "default" && saved != "settings" {
                    return None;
                }
                Some((f10.key.to_owned(), written))
            })
            .collect::<Vec<_>>();
        expected.push((section.to_owned(), lines));
    }
    let parsed = sections(&text);
    assert_eq!(parsed, expected);
    let keys: Vec<&str> = parsed
        .iter()
        .flat_map(|(_, lines)| lines.iter().map(|(key, _)| key.as_str()))
        .collect();
    for absent in [
        "stream_budget",
        "card_budget",
        "hdr",
        "radv_disable_dcc_stores",
        "frame_rate",
    ] {
        assert!(!keys.contains(&absent), "{absent} in the export");
    }

    let offered: usize = expected.iter().skip(1).map(|(_, lines)| lines.len()).sum();
    let imported = parse(text.as_bytes()).unwrap();
    assert_eq!(imported.skipped, 0);
    assert_eq!(imported.settings.len(), offered);
    // Importing carries the export's keys over the person's changes; the person's own 75, which
    // larp's file cannot hold and the export leaves out, stays. Exporting those effective
    // settings again gives the same text.
    let mut replayed = changes;
    imported.apply(&mut replayed);
    let replayed_effective: Vec<Setting> = Launch::new(
        Overrides::strict(),
        current.presets.first(),
        &Computer::default(),
        &replayed,
    )
    .settings
    .into_iter()
    .map(|applied| applied.setting)
    .collect();
    assert_eq!(render(&replayed_effective), text);
    let changed: Vec<(&str, &str)> = imported
        .settings
        .iter()
        .filter(|setting| setting.value() != "default")
        .map(|setting| (setting.name(), setting.value()))
        .collect();
    assert_eq!(
        changed,
        [
            ("--console", "series-s"),
            ("LARP_DISPLAY_MODE", "windowed"),
            ("tearing", "1"),
            ("LARP_RESOLUTION", "1920x1080"),
            ("stretch", "0"),
            ("gamma", "7"),
            ("heat_haze", "1"),
            ("depth_of_field", "1"),
            ("game_language", "auto"),
            ("style", "new"),
            ("see", "20"),
            ("text", "small"),
            ("sensitivity", "1.5"),
            ("invert_y", "0"),
            ("wheel_invert", "0"),
            ("native_kbm", "0"),
            ("vehicle_auto_center", "on"),
            ("keyboard_driving", "off"),
            ("controls", "auto"),
            ("prompts", "auto"),
            ("ds_triggers", "auto"),
            ("ds_trigger_strength", "strong"),
            ("ds_lightbar", "dynamic"),
            ("ds_haptics", "auto"),
            ("haptics_gain", "8"),
            ("profile", "modern"),
            ("enabled", "on"),
            ("advisor", "1"),
            ("perf_overlay", "0"),
            ("panel_corner", "top-left"),
            ("panel_scale", "100"),
            ("panel_opacity", "50"),
            ("panel_color", "black"),
            ("panel_small_detail", "1"),
            ("dlss_preset", "auto"),
            ("lamp_contact_shadows", "1"),
            ("fg_backend", "auto"),
            ("mfg_unlocker", "auto"),
            ("lamp_shadow_reach", "1"),
        ]
    );
}

#[test]
fn an_import_takes_only_the_tables_offered_values_and_counts_the_rest() {
    let text = "\u{feff}; a note behind the mark
[larp-settings]
format = larp-settings
version = 1 ; ours

[controls]
Profile = modern
sensitivity = 1.5
sensitivity = 2
invert_y = maybe

[settings]
gamma = 12 ; behind a value
gamma = 15
# a note
frame_rate = 75
resolution = D:\\games\\screen
pipeline_cache_dir = default
foo_dll_path = C:\\x.dll
card_budget = 8192
exposure = 0.25
exposure = +0.25
style = new
hdr = on
this line has no equals

[menu]
console = series-s
style = new
see = 40
see = 33
stretch = 0
stream_budget = 6000
unknown_thing = 1
gamma = 5
PANEL_OPACITY = 75
panel_color = navy
panel_color = plum

[extras]
gamma = 5
";
    let expected: Vec<Setting> = [
        ("--console", "series-s"),
        ("stretch", "0"),
        ("gamma", "15"),
        ("exposure", "+0.25"),
        ("style", "new"),
        ("sensitivity", "2"),
        ("profile", "modern"),
        ("panel_opacity", "75"),
        ("panel_color", "plum"),
    ]
    .into_iter()
    .map(|(name, value)| Setting::new(name, value).unwrap())
    .collect();
    assert_eq!(
        parse(text.as_bytes()),
        Ok(Import {
            settings: expected,
            skipped: 14,
            switch_decided: BTreeSet::from(["LARP_HDR"]),
        })
    );
}

#[test]
fn a_wrong_header_key_is_skipped_and_the_file_still_applies() {
    let setting = Setting::new("gamma", "15").unwrap();
    for (text, skipped) in [
        (
            "[larp-settings]\nformat = something-else\nversion = 1\n[settings]\ngamma = 15\n",
            1,
        ),
        (
            "[larp-settings]\nformat = larp-settings\nversion = 2\n[settings]\ngamma = 15\n",
            1,
        ),
        (
            "[larp-settings]\nformat = something-else\nversion = 2\n[settings]\ngamma = 15\n",
            2,
        ),
        (
            "[larp-settings]\nformat = larp-settings\nversion = 1\nextra = 1\n[settings]\ngamma = 15\n",
            1,
        ),
        (
            "[larp-settings]\nformat = something-else\n[settings]\ngamma = 15\n",
            1,
        ),
        (
            "[larp-settings]\nversion = 2\nversion = 1\n[settings]\ngamma = 15\n",
            0,
        ),
        (
            "[larp-settings]\nversion = 1\nversion = 2\n[settings]\ngamma = 15\n",
            1,
        ),
        ("[settings]\ngamma = 15\n", 0),
        (
            "[LARP-SETTINGS]\nFormat = LARP-SETTINGS\nVersion = 01\n[settings]\nGAMMA = 15\n",
            0,
        ),
    ] {
        assert_eq!(
            parse(text.as_bytes()),
            Ok(Import {
                settings: vec![setting.clone()],
                skipped,
                switch_decided: BTreeSet::new(),
            }),
            "{text}"
        );
    }
}

#[test]
fn a_file_over_the_limit_or_not_text_is_refused() {
    let mut big = vec![b';'; MAX_BYTES + 1];
    assert_eq!(
        parse(&big),
        Err(ImportError::TooLarge),
        "a file of {} bytes is refused",
        big.len()
    );
    big.pop();
    assert_eq!(big.len(), MAX_BYTES);
    assert_eq!(
        parse(&big),
        Ok(Import {
            settings: Vec::new(),
            skipped: 0,
            switch_decided: BTreeSet::new(),
        }),
        "the limit itself is read"
    );
    for bytes in [
        vec![0xC3, 0x28],
        b"\x89PNG\r\n\x1a\n".to_vec(),
        vec![0xFF, 0xFE, 0x41],
        vec![0xFF, 0xFE, 0x00, 0xD8],
    ] {
        assert_eq!(parse(&bytes), Err(ImportError::NotText), "{bytes:?}");
    }
}

#[test]
fn a_megabyte_file_returns_a_bounded_result() {
    // One endless line with a value as long as the limit allows.
    let mut one_line = String::from("[settings]\nframe_rate = ");
    one_line.push_str(&"9".repeat(MAX_BYTES - one_line.len()));
    assert_eq!(one_line.len(), MAX_BYTES);
    assert_eq!(
        parse(one_line.as_bytes()),
        Ok(Import {
            settings: Vec::new(),
            skipped: 1,
            switch_decided: BTreeSet::new(),
        })
    );

    // Thousands of keys filling a megabyte, and one good line after them.
    let mut many =
        String::from("[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\n");
    let mut unknown = 0usize;
    loop {
        let line = format!("unknown_{unknown:05} = 1\n");
        if many.len() + line.len() + 12 > MAX_BYTES {
            break;
        }
        many.push_str(&line);
        unknown += 1;
    }
    many.push_str("gamma = 15\n");
    assert!(unknown > 10_000, "{unknown} keys");
    assert!(many.len() <= MAX_BYTES, "{} bytes", many.len());
    assert_eq!(
        parse(many.as_bytes()),
        Ok(Import {
            settings: vec![Setting::new("gamma", "15").unwrap()],
            skipped: unknown,
            switch_decided: BTreeSet::new(),
        })
    );
}

#[test]
fn an_import_reads_utf16_with_a_mark() {
    let text = "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 15\n[menu]\nstyle = new\n";
    let expected = Ok(Import {
        settings: vec![
            Setting::new("gamma", "15").unwrap(),
            Setting::new("style", "new").unwrap(),
        ],
        skipped: 0,
        switch_decided: BTreeSet::new(),
    });
    let mut little = vec![0xFF, 0xFE];
    let mut big = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        little.extend(unit.to_le_bytes());
        big.extend(unit.to_be_bytes());
    }
    assert_eq!(parse(&little), expected);
    assert_eq!(parse(&big), expected);
}

#[test]
fn an_import_changes_only_the_persons_single_changes_and_replaces_only_its_keys() {
    let folder = Folder::new();
    fs::write(folder.path().join("settings.ini"), "gamma = 12\n").unwrap();
    let mut settings = Settings::default();
    settings.sound = false;
    settings.hdr = true;
    settings.profile = Profile::named("balanced".to_owned());
    settings.profile_switches = BTreeMap::from([
        ("gamma".to_owned(), "7".to_owned()),
        ("style".to_owned(), "classic".to_owned()),
    ]);
    settings.extra_variables = BTreeMap::from([("RADV_DEBUG".to_owned(), "nocompute".to_owned())]);
    settings.data_folder = Some(folder.path().to_owned());
    let mut expected = settings.clone();

    let first = parse(
        b"[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 15\nframe_rate = 30\nhdr = on\n[menu]\nstyle = new\n",
    )
    .unwrap();
    assert_eq!(first.skipped, 1);
    assert_eq!(first.switch_decided, BTreeSet::from(["LARP_HDR"]));
    first.apply(&mut settings.profile_switches);

    expected.profile_switches = BTreeMap::from([
        ("LARP_FRAME_RATE".to_owned(), "30".to_owned()),
        ("gamma".to_owned(), "15".to_owned()),
        ("style".to_owned(), "new".to_owned()),
    ]);
    assert_eq!(settings, expected);

    let second =
        parse(b"[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\ngamma = 12\n")
            .unwrap();
    assert_eq!(second.skipped, 0);
    second.apply(&mut settings.profile_switches);
    expected
        .profile_switches
        .insert("gamma".to_owned(), "12".to_owned());
    assert_eq!(settings, expected);

    assert_eq!(
        fs::read(folder.path().join("settings.ini")).unwrap(),
        b"gamma = 12\n"
    );
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

/// larp's own F10 export, every section, with its comment lines on top and the controls values in
/// larp's own spellings (`enabled = 1`, `vehicle_auto_center = 1`, `keyboard_driving = 1`,
/// `sensitivity = 1.50`).
const LARP_EXPORT: &str = r#"; Settings export (F10 menu). Share this file and import it with
; F10 > Import settings (Picture tab; Display tab in the new look).
; Never in it: folders (pipeline cache), paths, DLLs, device names,
; memory budgets. Unknown keys are ignored and invalid values skipped.

[larp-settings]
format = larp-settings
version = 1

[settings]
resolution = 2560x1440
frame_rate = 60
sync_interval = 4
gamma = default
exposure = default
hdr = on
hdr_paper_white = 500
hdr_peak_nits = 4000
vignette = on
film_grain = on
lens_flares = on
fov_third_on_foot = default
fov_third_vehicle = 120
fov_first_on_foot = 120
fov_first_vehicle = 120
language = it
weather_fix = on
hud_placement = screen edges
hud_scale = 150%
first_person = on
nvapi_cvv = on
upscaler = fsr
upscaler_mode = ultra performance
scaling_mode = 29/30
upscaler_sharpening = 0.3
taa = 2
texture_detail = 2 levels down
frame_generation = 6x
frame_generator = mvfg
reflex = boost
motion_blur = on
motion_blur_limit = 32
motion_blur_scale = 2
desired_fps = 60
global_illumination_quality = ultra
graphics_quality_preset = 3
lighting_quality = ultra
mirror_quality = ultra
particle_quality = ultra
reflection_quality = ultra
subsurface_scatter_quality = ultra
tessellation = ultra
async_compute_enabled = on
alpha_transmission = ultra
bvh_quality = ultra
damage_models_enabled = on
decal_quality = ultra
deepsurface_quality = ultra
fur_display_quality = ultra
hair_gpu_memory_budget = ultra
hair_simulation_quality = ultra
lens_flares_screen_res_div_exponent = 4
pom_quality = default
sharpen_intensity = 2
ssro_sample_count = 8
transfer_queues_enabled = on
tree_quality = ultra
tree_tessellation_enabled = on
imposter_quality = ultra
vehicle_hd_count = 8
map_msaa = on
vrs_enabled = on
timecycle_quality = ultra
directional_shadow_quality = ultra
local_shadow_quality = ultra
directional_screen_space_shadow_quality = 3
rt_directional_shadows = ultra
rt_local_shadows = ultra
rt_lod_light_shadows = on
rt_dynamic_shadows = on
shadow_alpha_shadow_quality = ultra
shadow_alpha_tinted_shadows = on
shadow_grass_shadows = ultra
shadow_long_shadows = on
shadow_particle_shadows = on
shadow_soft_shadows = ultra
world_height_shadow_quality = 3
texture_quality = ultra
decoration_texture_shift = 3
grass_lod = 4
object_detail_distance = 4
texture_distance_all = 4
texture_distance_high_mat = 1
texture_distance_medium_mat = 2
texture_distance_low_mat = 4
texture_distance_buildings = 4
texture_distance_objects = 4
texture_distance_hd_models = 4
texture_distance_lone_hd = 4
texture_distance_distant = 8
texture_distance_far_1 = 16
texture_distance_far_2 = 32
texture_distance_far_3 = 64
texture_distance_far_4 = default
small_cull_threshold = 4
texture_upgrades_a_frame = 40
texture_streaming_quality = ultra
people_texture_limit = ultra
people_props_texture_limit = ultra
vehicle_lod_bias = 1
vehicle_texture_limit = ultra
weapon_texture_limit = ultra
texture_level_bias = 1
volumetrics_quality = ultra
water_quality = ultra
volumetrics_lighting_quality = ultra
volumetrics_raymarch_resolution_unclamped = on
water_lighting_quality = ultra
water_reflection_res_x = 2048
water_reflection_res_y = 1024
water_reflection_ssr = on
water_simulation_quality = ultra
water_surface_wave_sim_quality = ultra
water_tessellation_quality = ultra

[menu]
console = series-s
display_mode = borderless
stretch = 1
style = new
see = 80
text = xlarge
controls = pad
prompts = keys
ds_triggers = 0
ds_trigger_strength = off
ds_lightbar = white
ds_haptics = 0
haptics_gain = 14
advisor = 0
perf_overlay = 1
panel_corner = bottom-right
panel_scale = 150
panel_opacity = 100
panel_color = midnight
panel_small_detail = 0
fg_backend = streamline
mfg_unlocker = 1

[controls]
profile = classic
enabled = 1
sensitivity = 1.50
invert_y = 0
wheel_invert = 1
vehicle_auto_center = 1
keyboard_driving = 1
"#;

#[test]
fn a_larp_written_export_imports_every_section_skipping_only_the_proton_owned_names() {
    let mut expected: BTreeMap<&'static str, String> = BTreeMap::new();
    let mut section = String::new();
    for raw in LARP_EXPORT.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = name.to_owned();
            continue;
        }
        let (key, value) = line.split_once(" = ").expect("key = value");
        if section == "larp-settings" {
            assert!(
                matches!((key, value), ("format", "larp-settings") | ("version", "1")),
                "{line}"
            );
            continue;
        }
        // Keys larp retired in v1.4.1 are left out like any key the table lacks.
        if [
            "desired_fps",
            "graphics_quality_preset",
            "async_compute_enabled",
            "sharpen_intensity",
            "texture_quality",
        ]
        .contains(&key)
        {
            continue;
        }
        let allowed = ALLOWED
            .iter()
            .find(|allowed| allowed.f10.as_ref().is_some_and(|option| option.key == key))
            .unwrap_or_else(|| panic!("no table row for {key}"));
        if allowed.switch_decided() {
            assert_eq!(key, "hdr");
            continue;
        }
        let canonical = match (section.as_str(), key) {
            ("controls", "profile") => "classic",
            ("controls", "enabled" | "vehicle_auto_center" | "keyboard_driving") => "on",
            ("controls", "sensitivity") => "1.5",
            ("controls", "invert_y") => "0",
            ("controls", "wheel_invert") => "1",
            _ => value,
        };
        expected.insert(allowed.name, canonical.to_owned());
    }
    assert_eq!(expected.len(), 137);

    let imported = parse(LARP_EXPORT.as_bytes()).unwrap();
    assert_eq!(imported.skipped, 6);
    assert_eq!(imported.switch_decided, BTreeSet::from(["LARP_HDR"]));
    assert_eq!(imported.settings.len(), expected.len());
    let got: BTreeMap<&str, &str> = imported
        .settings
        .iter()
        .map(|setting| (setting.name(), setting.value()))
        .collect();
    assert_eq!(got.len(), expected.len());
    for (name, value) in &expected {
        assert_eq!(got.get(name).copied(), Some(value.as_str()), "{name}");
    }
}

/// W7-h: an import says which skipped names the Proton page's switches own, all seven of
/// `SWITCH_DECIDED`, in any case and any section, alongside skips of other kinds.
#[test]
fn an_import_names_every_proton_page_switch_it_skipped_and_no_other_skip() {
    let text = "[larp-settings]\nformat = larp-settings\nversion = 1\n\
[settings]\nproton_enable_hdr = 1\nDXVK_HDR = 1\nLARP_HDR = 0\nhdr = on\n\
PROTON_NO_NTSYNC = 1\nproton_force_hdr = 1\nPROTON_NO_WM_DECORATION = 1\n\
WaylandDrv_RawInput = 1\ngamma = 15\nstream_budget = 4096\nunknown_key = 1\n\
frame_rate = 75\n[menu]\nhdr = on\nPROTON_NO_NTSYNC = 0\n";
    let imported = parse(text.as_bytes()).unwrap();
    assert_eq!(
        imported.settings,
        vec![Setting::new("gamma", "15").unwrap()]
    );
    assert_eq!(
        imported.switch_decided,
        BTreeSet::from([
            "DXVK_HDR",
            "LARP_HDR",
            "PROTON_ENABLE_HDR",
            "PROTON_FORCE_HDR",
            "PROTON_NO_NTSYNC",
            "PROTON_NO_WM_DECORATION",
            "WAYLANDDRV_RAWINPUT",
        ])
    );
    // Eight switch-owned lines in `[settings]` (two name LARP_HDR), then the three skips of
    // other kinds; in `[menu]` the switch-owned name is still switch-owned and `hdr` there is
    // simply the wrong section, not a name the switches own.
    assert_eq!(imported.skipped, 13);

    let other = "[larp-settings]\nformat = larp-settings\nversion = 1\n\
[settings]\ngamma = 15\nstream_budget = 4096\nunknown_key = 1\n";
    let imported = parse(other.as_bytes()).unwrap();
    assert_eq!(imported.skipped, 2);
    assert!(imported.switch_decided.is_empty());
}

#[test]
fn the_f10_table_reads_each_file_by_its_own_rules() {
    for (key, text, want) in [
        // settings.ini: any case, a choice's number, default, resolution words.
        ("gamma", "15", Some("15")),
        ("gamma", "DEFAULT", Some("default")),
        ("gamma", "07", Some("7")),
        ("gamma", "31", None),
        ("upscaler_sharpening", "0.30", Some("0.3")),
        ("exposure", "0.25", Some("+0.25")),
        ("exposure", "-0.750", Some("-0.75")),
        ("hud_scale", "100%", Some("100%")),
        ("hud_scale", "0.5", Some("50%")),
        ("resolution", "4k", Some("3840x2160")),
        ("resolution", "2160P", Some("3840x2160")),
        ("resolution", "1440p", Some("2560x1440")),
        ("resolution", "1080p", Some("1920x1080")),
        ("resolution", "936p", Some("1664x936")),
        ("resolution", "720p", Some("1280x720")),
        ("resolution", " 4K ", Some("3840x2160")),
        ("resolution", "3840X1200", Some("3840x1200")),
        ("resolution", "2880X1800", Some("2880x1800")),
        ("resolution", "800x600", None),
        ("frame_rate", "75", None),
        ("frame_rate", "15", Some("15")),
        ("language", "EN", Some("en")),
        ("language", "auto", None),
        // larp's own numbers for choices whose text is no number.
        ("vignette", "1", Some("on")),
        ("vignette", "0", Some("off")),
        ("vignette", "2", None),
        ("language", "3", Some("pl")),
        ("upscaler", "1", Some("dlss")),
        ("upscaler", "2", Some("fsr")),
        ("upscaler", "3", None),
        ("upscaler", "4", Some("xess")),
        ("upscaler_mode", "0.58", Some("balanced")),
        ("upscaler_mode", "1", Some("native")),
        ("upscaler_stabilise", "4", Some("strong")),
        ("upscaler_sharpening", "0", Some("off")),
        ("upscaler_sharpening", "0.05", Some("0.05")),
        ("hud_placement", "1", Some("screen edges")),
        ("texture_detail", "2", Some("2 levels down")),
        ("frame_generation", "2", Some("3x")),
        ("frame_generator", "3", Some("mvfg")),
        ("frame_generator", "4", None),
        ("frame_generator", "5", Some("xess")),
        ("reflex", "2", Some("boost")),
        ("hud_scale", "1.5", Some("150%")),
        ("resolution", "251660400", Some("3840x2160")),
        ("resolution", "125830200", Some("1920x1080")),
        ("resolution", "188745480", Some("2880x1800")),
        ("background_fps", "0", Some("off")),
        ("background_fps", "30", Some("30")),
        ("color_filter", "0", Some("off")),
        ("color_filter", "100", Some("100%")),
        ("draw_scale", "0.8", Some("80%")),
        ("shadow_sharpness", "50", Some("50%")),
        ("hdr_paper_white", "100", Some("100")),
        ("texture_level_bias", "-1.9", Some("-1.9")),
        ("gamma", "15.0", Some("15")),
        // menu_style.ini: the exact text.
        ("style", "new", Some("new")),
        ("style", "NEW", None),
        ("style", "classic", Some("classic")),
        ("style", "default", None),
        ("see", "20", Some("20")),
        ("see", "020", None),
        ("see", "20.0", None),
        ("console", "series-s", Some("series-s")),
        ("console", "SERIES-S", None),
        ("display_mode", "fullscreen", None),
        ("display_mode", "borderless", Some("borderless")),
        ("tearing", "0", Some("0")),
        ("game_language", "de-DE", Some("de-DE")),
        ("color_filter", "off", Some("off")),
        ("heat_haze", "0", Some("0")),
        ("depth_of_field", "1", Some("1")),
        ("native_kbm", "1", Some("1")),
        ("lamp_contact_shadows", "auto", Some("auto")),
        ("lamp_shadow_reach", "2.5", Some("2.5")),
        ("controls", "direct", Some("direct")),
        ("prompts", "nintendo", Some("nintendo")),
        ("perf_overlay", "full", Some("full")),
        ("fg_backend", "auto", Some("auto")),
        ("stream_budget", "default", Some("default")),
        // controls.ini: each key's own truth words as larp reads them.
        ("enabled", "1", Some("on")),
        ("enabled", "0", Some("off")),
        ("enabled", "YES", Some("on")),
        ("enabled", "false", Some("off")),
        ("enabled", "off", Some("off")),
        ("enabled", "no", Some("on")),
        ("enabled", "default", Some("on")),
        ("keyboard_driving", "true", Some("on")),
        ("keyboard_driving", "on", Some("on")),
        ("keyboard_driving", "off", Some("off")),
        ("keyboard_driving", "yes", Some("off")),
        ("keyboard_driving", "2", Some("off")),
        ("invert_y", "1", Some("1")),
        ("invert_y", "true", Some("1")),
        ("invert_y", "yes", Some("0")),
        ("invert_y", "on", Some("1")),
        ("invert_y", "0", Some("0")),
        ("invert_y", "false", Some("0")),
        ("invert_y", "no", Some("0")),
        ("invert_y", "off", Some("0")),
        ("wheel_invert", "ON", Some("1")),
        ("vehicle_auto_center", "1", Some("on")),
        ("vehicle_auto_center", "0", Some("off")),
        ("vehicle_auto_center", "auto", Some("auto")),
        ("vehicle_auto_center", "delay", Some("auto")),
        ("vehicle_auto_center", "PC", Some("auto")),
        ("vehicle_auto_center", "yes", Some("on")),
        ("vehicle_auto_center", "no", Some("off")),
        ("vehicle_auto_center", "2", Some("on")),
        ("sensitivity", "1.50", Some("1.5")),
        ("sensitivity", "1.5", Some("1.5")),
        ("sensitivity", "1", Some("1")),
        ("sensitivity", "1.00", Some("1")),
        ("sensitivity", "2.00", Some("2")),
        ("sensitivity", "3.0", Some("3")),
        ("sensitivity", "0.25", Some("0.25")),
        ("sensitivity", " 1.50 ", Some("1.5")),
        ("sensitivity", "1.10", None),
        ("sensitivity", "nan", Some("1")),
        ("sensitivity", "0.01", None),
        ("profile", "classic", Some("classic")),
        ("profile", "MODERN", Some("modern")),
        ("profile", "default", Some("modern")),
        ("profile", "custom", Some("custom")),
        ("profile", "other", None),
    ] {
        assert_eq!(option(key).read(text), want, "{key} = {text:?}");
    }
}

#[test]
fn the_f10_table_writes_each_value_in_larps_own_spelling() {
    for allowed in ALLOWED {
        let Some(option) = allowed.f10.as_ref() else {
            continue;
        };
        match option.saved {
            Destination::Picture | Destination::Untested | Destination::Layer => {
                assert_eq!(option.write("default").as_deref(), Some("default"));
                for &choice in option.choices {
                    assert_eq!(
                        option.write(choice).as_deref(),
                        Some(choice),
                        "{}/{choice}",
                        option.key
                    );
                    assert_eq!(option.read(choice), Some(choice), "{}/{choice}", option.key);
                }
            }
            Destination::MenuStyle => {
                assert_eq!(option.write("default"), None);
                for &choice in option.choices {
                    if choice == "default" {
                        assert_eq!(option.write(choice), None, "{}", option.key);
                        continue;
                    }
                    assert_eq!(
                        option.write(choice).as_deref(),
                        Some(choice),
                        "{}/{choice}",
                        option.key
                    );
                    assert_eq!(option.read(choice), Some(choice), "{}/{choice}", option.key);
                }
            }
            Destination::Controls => {
                assert_eq!(option.write("default"), None);
                for &choice in option.choices {
                    let written = option
                        .write(choice)
                        .unwrap_or_else(|| panic!("{}/{choice} writes", option.key));
                    assert_eq!(
                        option.read(&written),
                        Some(choice),
                        "{}/{choice}",
                        option.key
                    );
                }
            }
        }
        assert_eq!(option.write("not-a-value"), None, "{}", option.key);
    }
    assert_eq!(option("enabled").write("on").as_deref(), Some("1"));
    assert_eq!(option("enabled").write("off").as_deref(), Some("0"));
    assert_eq!(option("keyboard_driving").write("on").as_deref(), Some("1"));
    assert_eq!(
        option("keyboard_driving").write("off").as_deref(),
        Some("0")
    );
    assert_eq!(
        option("vehicle_auto_center").write("on").as_deref(),
        Some("1")
    );
    assert_eq!(
        option("vehicle_auto_center").write("auto").as_deref(),
        Some("auto")
    );
    assert_eq!(
        option("vehicle_auto_center").write("off").as_deref(),
        Some("0")
    );
    for (choice, written) in [
        ("0.25", "0.25"),
        ("0.5", "0.50"),
        ("0.75", "0.75"),
        ("1", "1.00"),
        ("1.25", "1.25"),
        ("1.5", "1.50"),
        ("2", "2.00"),
        ("3", "3.00"),
    ] {
        assert_eq!(
            option("sensitivity").write(choice).as_deref(),
            Some(written)
        );
    }
    assert_eq!(option("profile").write("modern").as_deref(), Some("modern"));
    assert_eq!(option("invert_y").write("1").as_deref(), Some("1"));
    assert_eq!(option("wheel_invert").write("0").as_deref(), Some("0"));
    assert_eq!(option("frame_rate").write("75"), None);
    assert_eq!(option("hdr").write("0"), None);
    assert!(option("sensitivity").matches_key("mouse_sensitivity"));
    assert!(option("sensitivity").matches_key("SENSITIVITY"));
    assert!(!option("invert_y").matches_key("mouse_sensitivity"));
    assert!(!option("sensitivity").matches_key("invert_y"));
}

#[test]
fn a_comment_behind_a_value_and_a_quoted_value_are_read_as_larps_settings_file_reader_reads_them() {
    let text = "; a note on top\n\
[larp-settings]\n\
format = larp-settings\n\
version = 1 ; trailing\n\
[settings]\n\
gamma = \"15\" ; quoted\n\
resolution = \"1440p\" # quoted alias\n\
exposure = \"+0.25\" ; quoted number\n\
upscaler_sharpening = \"0.30\" # 0.30 is 0.3\n\
vignette = on ; plain with comment\n\
foo = \"15 ; kept\" ; invalid\n\
broken = \"15 ; cut\n\
[menu]\n\
style = \"new\" ; quoted exact\n\
see = \"20\"#note\n\
display_mode = borderless ; plain\n\
[controls]\n\
sensitivity = \"1.50\" ; quoted number\n\
enabled = \"true\" # spelling\n\
vehicle_auto_center = \"delay\" ; larp's auto\n\
keyboard_driving = \"YES\" ; spelling\n";
    let expected: Vec<Setting> = [
        ("LARP_DISPLAY_MODE", "borderless"),
        ("LARP_RESOLUTION", "2560x1440"),
        ("gamma", "15"),
        ("exposure", "+0.25"),
        ("vignette", "on"),
        ("style", "new"),
        ("see", "20"),
        ("sensitivity", "1.5"),
        ("vehicle_auto_center", "auto"),
        ("keyboard_driving", "on"),
        ("enabled", "on"),
        ("LARP_SHARPENING", "0.3"),
    ]
    .into_iter()
    .map(|(name, value)| Setting::new(name, value).unwrap())
    .collect();
    assert_eq!(
        parse(text.as_bytes()),
        Ok(Import {
            settings: expected,
            skipped: 2,
            switch_decided: BTreeSet::new(),
        })
    );
}

#[test]
fn a_value_larp_exports_with_no_table_choice_is_skipped_and_counted() {
    let text = "[larp-settings]\nformat = larp-settings\nversion = 1\n[controls]\nsensitivity = 1.10\nenabled = 1\n[settings]\nframe_rate = 75\ngamma = 15\n";
    assert_eq!(
        parse(text.as_bytes()),
        Ok(Import {
            settings: vec![
                Setting::new("gamma", "15").unwrap(),
                Setting::new("enabled", "on").unwrap(),
            ],
            skipped: 2,
            switch_decided: BTreeSet::new(),
        })
    );
    let later = "[larp-settings]\nformat = larp-settings\nversion = 1\n[controls]\nsensitivity = 1.10\nsensitivity = 1.50\n";
    assert_eq!(
        parse(later.as_bytes()),
        Ok(Import {
            settings: vec![Setting::new("sensitivity", "1.5").unwrap()],
            skipped: 0,
            switch_decided: BTreeSet::new(),
        })
    );
}

/// larp's import reads the switches of `[controls]` by their words and skips what is none, where
/// its reader of `controls.ini` falls back to a value: a shared file with `enabled = no` turns the
/// mouse and keyboard off, and a word nobody knows changes nothing.
#[test]
fn an_import_reads_the_controls_as_larps_import_not_as_controls_ini() {
    let text = "[larp-settings]\nformat = larp-settings\nversion = 1\n[menu]\nstyle = NEW\n[controls]\nenabled = no\ninvert_y = yes\nwheel_invert = 2\nkeyboard_driving = maybe\nvehicle_auto_center = 2\nsensitivity = nan\n";
    let expected: Vec<Setting> = [("style", "new"), ("invert_y", "1"), ("enabled", "off")]
        .into_iter()
        .map(|(name, value)| Setting::new(name, value).unwrap())
        .collect();
    assert_eq!(
        parse(text.as_bytes()),
        Ok(Import {
            settings: expected,
            skipped: 4,
            switch_decided: BTreeSet::new(),
        })
    );
}

/// R3 F1: an option standing on its default in `menu_style.ini` or `controls.ini` is exported
/// with larp's concrete default value, as larp's own export writes it, and imports back to the
/// same effective value.
#[test]
fn menu_and_controls_defaults_are_exported_with_larps_values() {
    let text = render(&[]);
    for line in [
        "style = classic",
        "see = 20",
        "text = small",
        "console = series-x",
        "display_mode = windowed",
        "enabled = 1",
        "sensitivity = 1.00",
        "invert_y = 0",
        "wheel_invert = 0",
        "vehicle_auto_center = 1",
        "keyboard_driving = 1",
        "profile = classic",
        "panel_opacity = 50",
    ] {
        assert!(text.lines().any(|own| own == line), "{line:?} in {text}");
    }

    let imported = parse(text.as_bytes()).unwrap();
    assert_eq!(imported.skipped, 0);
    let got: BTreeMap<&str, &str> = imported
        .settings
        .iter()
        .map(|setting| (setting.name(), setting.value()))
        .collect();
    for (name, value) in [
        ("style", "classic"),
        ("see", "20"),
        ("text", "small"),
        ("--console", "series-x"),
        ("enabled", "on"),
        ("sensitivity", "1"),
        ("invert_y", "0"),
        ("wheel_invert", "0"),
        ("vehicle_auto_center", "on"),
        ("keyboard_driving", "on"),
        ("profile", "classic"),
        ("panel_opacity", "50"),
    ] {
        assert_eq!(got.get(name).copied(), Some(value), "{name}");
    }
    assert_eq!(render(&imported.settings), text);
}

/// R1 F2, R1 F5, R3 F4/F5: an import reads larp's own numbers for named choices and the old keys
/// larp renames in `[settings]`.
#[test]
fn an_import_reads_larps_numbers_and_renamed_old_keys() {
    let text = "[larp-settings]\nformat = larp-settings\nversion = 1\n[settings]\nresolution = 125830200\nvignette = 1\nlanguage = 3\nupscaler = 2\ntex_lod_scale_buildings = 0.75\n";
    let imported = parse(text.as_bytes()).unwrap();
    assert_eq!(imported.skipped, 0);
    let got: Vec<(&str, &str)> = imported
        .settings
        .iter()
        .map(|setting| (setting.name(), setting.value()))
        .collect();
    assert_eq!(
        got,
        [
            ("LARP_RESOLUTION", "1920x1080"),
            ("vignette", "on"),
            ("language", "pl"),
            ("LARP_UPSCALER", "fsr"),
            ("texture_distance_buildings", "0.75"),
        ]
    );
}

#[test]
fn with_the_lists_off_an_import_keeps_keys_the_table_lacks_for_their_files_section() {
    let text = "\
[larp-settings]
format = larp-settings
version = 1
[settings]
gamma = 999
custom_pic = one
[menu]
style = new
custom_menu = dark
sensitivity = 2
[controls]
custom_controls = 5
[other]
custom_other = 1
[settings]
custom_bad = a\tb
";
    // With the lists on, the table keeps refusing everything it does not take.
    assert_eq!(
        parse(text.as_bytes()),
        Ok(Import {
            settings: vec![Setting::new("style", "new").unwrap()],
            skipped: 7,
            switch_decided: BTreeSet::new(),
        })
    );

    let mut settings = Settings::default();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    let expected: Vec<Setting> = [
        overrides.setting("gamma", "999", None).unwrap(),
        overrides.setting("style", "new", None).unwrap(),
        // A known key under another section keeps the table's place.
        overrides.setting("sensitivity", "2", None).unwrap(),
        overrides
            .setting("custom_controls", "5", Some(Destination::Controls))
            .unwrap(),
        overrides
            .setting("custom_menu", "dark", Some(Destination::MenuStyle))
            .unwrap(),
        overrides
            .setting("custom_pic", "one", Some(Destination::Picture))
            .unwrap(),
    ]
    .to_vec();
    assert_eq!(
        parse_with(text.as_bytes(), overrides),
        Ok(Import {
            settings: expected,
            // `[other]` is no file of larp's, and the tab in `custom_bad` is a control character.
            skipped: 2,
            switch_decided: BTreeSet::new(),
        })
    );

    // The import's changes hold the stored names, ready for the person's single changes.
    let import = parse_with(text.as_bytes(), overrides).expect("an import");
    let mut changes = BTreeMap::new();
    import.apply(&mut changes);
    assert_eq!(
        changes,
        BTreeMap::from([
            ("gamma".to_owned(), "999".to_owned()),
            ("style".to_owned(), "new".to_owned()),
            ("sensitivity".to_owned(), "2".to_owned()),
            ("controls/custom_controls".to_owned(), "5".to_owned()),
            ("menu/custom_menu".to_owned(), "dark".to_owned()),
            ("picture/custom_pic".to_owned(), "one".to_owned()),
        ])
    );
}
