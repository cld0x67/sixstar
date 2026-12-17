//! The presets, files and known crashes the program is built with.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

use sixstar::engine::list::{Build, CardMaker, File, Kind, List, Lists, Remedy, Source, System};
use sixstar::engine::preset::{By, Card, Launch, Run, fix, pick};
use sixstar::engine::watch::{Ended, LAST_LINES, Watch};

use crate::fixes::{crashed, fixed};
use crate::{BUILT_IN, card, computer, nowhere};

pub(crate) fn built_in() -> List {
    let lists = Lists::open(&nowhere());
    assert!(lists.refused_at_start().is_none());
    let list = lists.current().clone();
    assert_eq!(list.left_out, []);
    list
}

/// Each of a launch's settings as `name=value` and its source.
pub(crate) fn labelled(launch: &Launch) -> Vec<String> {
    launch
        .settings
        .iter()
        .map(|set| {
            let source = match set.by {
                By::Preset(Source::Larp) => "larp",
                By::Preset(Source::Measured) => "measured",
                By::Person => "person",
            };
            format!("{}={} ({source})", set.setting.name(), set.setting.value())
        })
        .collect()
}

#[test]
fn five_presets_with_their_limits_and_lines() {
    let list = built_in();
    let presets: Vec<_> = list
        .presets
        .iter()
        .map(|preset| {
            (
                preset.id.as_str(),
                preset.name.as_str(),
                preset.line.as_str(),
                preset.memory_from,
                preset.memory_to,
                preset.ram_from,
                preset.cores_from,
                preset.measured.len(),
            )
        })
        .collect();
    assert_eq!(
        presets,
        [
            (
                "very-low",
                "Very Low",
                "720p, textures much softer. Made for cards under 6 GB.",
                0,
                Some(5500),
                16_384,
                4,
                0
            ),
            (
                "low",
                "Low",
                "1080p, textures much softer. Made for 6 GB cards.",
                5500,
                Some(7000),
                16_384,
                6,
                0
            ),
            (
                "balanced",
                "Balanced",
                "1080p, textures a bit softer. Made for 8 GB cards.",
                7000,
                Some(9000),
                16_384,
                6,
                0
            ),
            (
                "high",
                "High",
                "1440p on a 16:9 screen of 1440p or more, full textures. Made for 10 to 12 GB cards.",
                9000,
                Some(13500),
                16_384,
                8,
                0
            ),
            (
                "very-high",
                "Very High",
                "1440p on a 16:9 screen of 1440p or more, 4K on a 4K screen from 20 GB, full textures. Made for cards with 16 GB and more.",
                13500,
                None,
                32_768,
                8,
                0
            ),
        ]
    );
}

/// What larp is started with on this computer, each setting as `name=value` and its source.
fn started(card: Card, display: (u32, u32)) -> (String, Vec<String>) {
    let list = built_in();
    let computer = computer(Some(card), Some(display));
    let picked = pick(&list, &computer, None).unwrap();
    let launch = Launch::new(Some(picked.preset), &computer, &BTreeMap::new());
    assert_eq!(launch.unusable, []);
    let settings = labelled(&launch);
    (picked.preset.id.clone(), settings)
}

/// A card, its display, its preset and what larp is started with.
type Started = (Card, (u32, u32), &'static str, &'static [&'static str]);

#[test]
fn presets_set_what_the_research_gives_for_each_card() {
    let cases: [Started; 10] = [
        (
            card(
                "NVIDIA GeForce RTX 3050 Laptop GPU",
                Some(CardMaker::Nvidia),
                Some(4096),
            ),
            (1920, 1080),
            "very-low",
            &[
                "--console=series-s (larp)",
                "--stream-budget=2400 (larp)",
                "LARP_RESOLUTION=1280x720 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=performance (larp)",
                "LARP_TEXTURE_DETAIL=2 levels down (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_RATE=30 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "NVIDIA GeForce RTX 2060",
                Some(CardMaker::Nvidia),
                Some(6144),
            ),
            (1920, 1080),
            "low",
            &[
                "--console=series-s (larp)",
                "--stream-budget=2400 (larp)",
                "LARP_RESOLUTION=1920x1080 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=performance (larp)",
                "LARP_TEXTURE_DETAIL=2 levels down (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_RATE=30 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "AMD Radeon RX 6600 XT (RADV NAVI23)",
                Some(CardMaker::Amd),
                Some(8176),
            ),
            (2560, 1440),
            "balanced",
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=1920x1080 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=balanced (larp)",
                "LARP_TEXTURE_DETAIL=1 level down (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_RATE=30 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "Intel(R) Arc(TM) B580 Graphics",
                Some(CardMaker::Intel),
                Some(12216),
            ),
            (2560, 1440),
            "high",
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "NVIDIA GeForce RTX 4070",
                Some(CardMaker::Nvidia),
                Some(12282),
            ),
            (3440, 1440),
            "high",
            &[
                "--console=series-s (larp)",
                "LARP_RESOLUTION=1920x1080 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=2x (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "NVIDIA GeForce RTX 4080",
                Some(CardMaker::Nvidia),
                Some(16376),
            ),
            (3840, 2160),
            "very-high",
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=2x (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "NVIDIA GeForce RTX 3090",
                Some(CardMaker::Nvidia),
                Some(24576),
            ),
            (2560, 1440),
            "very-high",
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=dlss (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=dlss (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_REFLEX=boost (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card(
                "AMD Radeon RX 7900 XTX (RADV NAVI31)",
                Some(CardMaker::Amd),
                Some(24560),
            ),
            (3840, 2160),
            "very-high",
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=3840x2160 (measured)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        // Just under the 4K step: 20000 MiB, which a 20 GB card still reaches.
        (
            card("AMD Radeon card", Some(CardMaker::Amd), Some(19999)),
            (3840, 2160),
            "very-high",
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=2560x1440 (larp)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
        (
            card("AMD Radeon card", Some(CardMaker::Amd), Some(20000)),
            (3840, 2160),
            "very-high",
            &[
                "--console=series-x (larp)",
                "LARP_RESOLUTION=3840x2160 (measured)",
                "LARP_UPSCALER=fsr (larp)",
                "LARP_UPSCALER_SCALE=quality (larp)",
                "LARP_TEXTURE_DETAIL=full (larp)",
                "LARP_FRAME_GENERATION=off (larp)",
                "LARP_FRAME_GENERATOR=fsr (larp)",
                "LARP_FRAME_RATE=60 (larp)",
                "LARP_DISPLAY_MODE=borderless (larp)",
            ],
        ),
    ];
    for (card, display, preset, settings) in cases {
        let name = card.name.clone();
        assert_eq!(
            started(card, display),
            (
                preset.to_owned(),
                settings.iter().map(|&set| set.to_owned()).collect()
            ),
            "{name}"
        );
    }
}

/// A file as `size sha256 kind address...`.
fn file(file: &File) -> String {
    let mut text = format!("{} ", file.size);
    for byte in file.sha256 {
        write!(text, "{byte:02x}").unwrap();
    }
    let kind = match file.kind {
        Kind::Plain => "plain",
        Kind::Zip => "zip",
        Kind::Tar => "tar",
        Kind::TarGz => "tar.gz",
        Kind::TarXz => "tar.xz",
        Kind::TarZst => "tar.zst",
    };
    write!(text, " {kind}").unwrap();
    for address in &file.addresses {
        write!(text, " {address}").unwrap();
    }
    text
}

#[test]
fn files_are_the_measured_ones() {
    let list = built_in();
    let linux = "134542175 f290cb841ea9287383e3ba559795ff3d44477ae27f0ca99d64f7c9e738be999e zip https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip";
    let nvidia = "133940605 646510d49837cad8b7efc6adb5b48a7e1abcad36da95a07bee05cde66e6dd7a8 zip https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-windows-FULL.zip https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-windows-FULL.zip";
    let amd = "134476888 cc0a6fc2a5e7551d432a38a36b60c4f24f2aca9f9630ce2b7064aab55f50fa50 zip https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-amd-windows-amd-FULL.zip https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-amd-windows-amd-FULL.zip";
    let arc = "135903790 165a771190c5693ceb1f7d63743f861cf1ee8e04ffa4935ebc94bc4f14e17e2b zip https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-arc-windows-arc-FULL.zip https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-arc-windows-arc-FULL.zip";
    let larp: Vec<String> = list
        .larp
        .iter()
        .map(|larp| {
            format!(
                "{:?} {:?} {} {:?} {} {}",
                larp.system,
                larp.maker,
                larp.version,
                larp.shaders_compile_again,
                larp.test_build,
                file(&larp.file)
            )
        })
        .collect();
    assert_eq!(
        larp,
        [
            format!("Linux Amd v1.3.1 Full false {linux}"),
            format!("Linux Nvidia v1.3.1 Full false {linux}"),
            format!("Linux Intel v1.3.1 Full false {linux}"),
            format!("Windows Nvidia v1.3.1 Full false {nvidia}"),
            format!("Windows Amd v1.3.1 Full false {amd}"),
            format!("Windows Intel v1.3.1 Full false {arc}"),
        ]
    );
    let components = [
        (
            &list.proton,
            "GE-Proton11-17",
            vec![
                "598770705 2ea856b78585da26858095001c2f41daae4b418c024d26aa752e7b260fe94c78 tar.gz https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton11-17/GE-Proton11-17-x86_64.tar.gz",
            ],
        ),
        (
            &list.umu,
            "1.4.4",
            vec![
                "430080 eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851 tar https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.4/umu-launcher-1.4.4-zipapp.tar",
                "175324116 137c4bbb3527de425518e404b9b188c88f07886fecc29504134f29e7f28ee0ef tar.xz https://repo.steampowered.com/steamrt4/images/4.0.20261209.273066/SteamLinuxRuntime_4.tar.xz",
            ],
        ),
        (
            &list.sdl3,
            "3.4.22",
            vec![
                "1168379 274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417 zip https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip",
            ],
        ),
        (
            &list.d3dcompiler,
            "47",
            vec![
                "9495635 d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486 plain https://download.microsoft.com/download/38ab8f6d-3676-4860-ae84-3361308b9d7f/KIT_BUNDLE_WINDOWSSDK_MEDIACREATION/Installers/61d57a7a82309cd161a854a6f4619e52.cab",
            ],
        ),
    ];
    for (component, version, files) in components {
        assert_eq!(component.version, version);
        assert_eq!(component.files.iter().map(file).collect::<Vec<_>>(), files);
    }
}

/// What larp writes when the title ends at `offset` of its image (`report` in larp's
/// `crates/larp-loader/src/crash.rs`), with the registers in the line after it.
fn title_end(offset: &str, rdx: &str, rdi: &str) -> [String; 3] {
    [
        format!("larp: unhandled exception 0x80000003 at larp-image-b99f876b74d4a77f.dll+{offset}"),
        format!(
            "  rax 0x1f rbx 0x0 rcx 0x80000000 rdx {rdx} rsi 0x7ffe0000 rdi {rdi} rsp 0x14fd30 rbp 0x0"
        ),
        "  r8 0x0 r9 0x0 r10 0x0 r11 0x246 r12 0x0 r13 0x0 r14 0x0 r15 0x0".to_owned(),
    ]
}

const BREAKPOINT: i32 = -2_147_483_645;
const REMOVED: i32 = -2_005_270_523;
const HUNG: i32 = -2_005_270_522;
/// What `pager.rs`, `stall.rs` and `host.rs` of larp write, with a `tracing` prefix of ours.
const POOL: &str = "INFO larp_gpu::pager: streamed memory: the title's pool budget lowered from 3214 MB to 1744 MB (auto for this card's memory), its category budgets from 1500.0, 600.0, 400.0, 250.0, 200.0, 120.0, 80.0, 40.0, 20.0, 4.0 MB to 812.0, 325.0, 216.0, 135.0, 108.0, 65.0, 43.0, 22.0, 11.0, 2.0 MB";
const FIRST_FRAME: &str = "WARN larp_gpu::stall: stall: no frame begun for 20 s (frame 1); nothing submitting; 3 threads of ours noted a wait (9 more idle); guards' lock free (last taken by thread 7 \"render\" 12 ms ago), journal's free (last taken by thread 9 \"journal\" 4 ms ago); waits follow";
const PRESENTING: &str = "INFO larp_gpu::host: swap chain: presenting to a window width=1920 height=1080 format=87 tearing=false";

struct Case {
    what: &'static str,
    code: i32,
    lines: Vec<String>,
    system: System,
    card: Card,
    larp: &'static str,
    set: &'static [(&'static str, &'static str)],
    fix: Option<&'static str>,
}

fn case(what: &'static str, code: i32, lines: &[&str], fix: Option<&'static str>) -> Case {
    Case {
        what,
        code,
        lines: lines.iter().map(|&line| line.to_owned()).collect(),
        system: System::Linux,
        card: card("AMD Radeon RX 6600", Some(CardMaker::Amd), Some(8176)),
        larp: "v1.3.1",
        set: &[],
        fix,
    }
}

fn with_end(mut case: Case, end: [String; 3]) -> Case {
    case.lines.splice(0..0, end);
    case
}

#[test]
fn known_crashes_match_larp_lines_and_near_misses_do_not() {
    let list = built_in();
    let nvidia = |mib| {
        card(
            "NVIDIA GeForce RTX 3070",
            Some(CardMaker::Nvidia),
            Some(mib),
        )
    };
    // A card the stream-budget fix is for: its 2400 MB lie above larp's automatic third.
    let six_gb = card(
        "AMD Radeon RX 5600 XT (RADV NAVI10)",
        Some(CardMaker::Amd),
        Some(6128),
    );
    let series_s = title_end("0x2219650", "0x882000", "0x882000");
    let cases = vec![
        with_end(
            case("series s native", BREAKPOINT, &[], Some("series-s-native")),
            series_s.clone(),
        ),
        with_end(
            case("register gate", BREAKPOINT, &[], None),
            title_end("0x2219650", "0x3fa", "0x3fa"),
        ),
        with_end(
            case("one register", BREAKPOINT, &[], None),
            title_end("0x2219650", "0x882000", "0x3fa"),
        ),
        with_end(
            Case {
                set: &[("LARP_UPSCALER_SCALE", "quality")],
                ..case("series s scale set", BREAKPOINT, &[], None)
            },
            series_s,
        ),
        with_end(
            Case {
                card: six_gb.clone(),
                ..case(
                    "stream deadlock",
                    BREAKPOINT,
                    &[POOL],
                    Some("stream-budget"),
                )
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            Case {
                larp: "v1.3.0",
                card: six_gb.clone(),
                ..case(
                    "stream deadlock 1.3.0",
                    BREAKPOINT,
                    &[POOL],
                    Some("stream-budget"),
                )
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            Case {
                card: six_gb.clone(),
                ..case(
                    "deadlock whose pool line is gone from the last lines",
                    BREAKPOINT,
                    &[],
                    Some("stream-budget"),
                )
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        // Up to 7200 MiB a third of the card stays at or under 2400 MB, so the fix only raises.
        with_end(
            Case {
                card: nvidia(7200),
                ..case(
                    "deadlock at 7200 MiB",
                    BREAKPOINT,
                    &[POOL],
                    Some("stream-budget"),
                )
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            Case {
                card: nvidia(7201),
                ..case("deadlock at 7201 MiB", BREAKPOINT, &[POOL], None)
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            Case {
                card: nvidia(8192),
                ..case("deadlock at 8 GB", BREAKPOINT, &[POOL], None)
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            Case {
                larp: "v1.3.2",
                card: six_gb.clone(),
                ..case("deadlock on a later larp", BREAKPOINT, &[POOL], None)
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            Case {
                set: &[("--stream-budget", "2400")],
                card: six_gb,
                ..case("budget set", BREAKPOINT, &[POOL], None)
            },
            title_end("0x2279daa", "0x0", "0x0"),
        ),
        with_end(
            case("alias pool on 1.3.1", BREAKPOINT, &[], None),
            title_end("0x2473e88", "0x0", "0x0"),
        ),
        with_end(
            Case {
                larp: "v1.3.0",
                ..case("alias pool", BREAKPOINT, &[], Some("render-target-pool"))
            },
            title_end("0x2473e88", "0x0", "0x0"),
        ),
        with_end(
            Case {
                larp: "v1.3.0",
                set: &[("LARP_UPSCALER_SCALE", "quality")],
                ..case("alias pool scale set", BREAKPOINT, &[], Some("update-larp"))
            },
            title_end("0x2473e88", "0x0", "0x0"),
        ),
        Case {
            system: System::Windows,
            card: nvidia(8192),
            ..case(
                "shader heap",
                REMOVED,
                &[
                    "nvidia         shader heap: 512 MiB, the driver's default",
                    "ERROR larp_gpu::host: host GPU device removed after 3 submissions; device removed: 0x887A0005",
                ],
                Some("nvidia-shader-heap"),
            )
        },
        Case {
            system: System::Windows,
            card: nvidia(8192),
            ..case(
                "shader heap hung",
                HUNG,
                &["nvidia         shader heap: 512 MiB, the driver's default"],
                Some("nvidia-shader-heap"),
            )
        },
        Case {
            system: System::Windows,
            card: nvidia(8192),
            ..case(
                "heap from the profile",
                REMOVED,
                &["nvidia         shader heap: 2048 MiB, from the driver profile"],
                None,
            )
        },
        Case {
            card: nvidia(8192),
            ..case(
                "heap on linux",
                REMOVED,
                &["nvidia         shader heap: 512 MiB, the driver's default"],
                None,
            )
        },
        // larp's Windows package carries the Visual C++ runtime beside larp.exe.
        Case {
            system: System::Windows,
            ..case("runtime missing", -1_073_741_515, &[], None)
        },
        case(
            "no replacement shaders",
            1,
            &[
                "Error: no replacement shaders: none of these folders exists: Z:\\larp\\bin\\shader-replace (LARP_SHADER_REPLACE=<folder> names another)",
            ],
            Some("replacement-shaders"),
        ),
        Case {
            system: System::Windows,
            ..case(
                "water target",
                -1_073_740_791,
                &[
                    "larp: copies back: no readback buffer for a texture the CPU reads by address (WaterTarget): no host copy of the texture; stopping",
                ],
                Some("integrated-card"),
            )
        },
        with_end(
            case(
                "graphics file",
                BREAKPOINT,
                &[],
                Some("missing-graphics-file"),
            ),
            title_end("0x3e42541", "0x0", "0x0"),
        ),
        with_end(
            case("archives 1", BREAKPOINT, &[], Some("files-not-beside-exe")),
            title_end("0x2237178", "0x0", "0x0"),
        ),
        with_end(
            case(
                "archives 2",
                BREAKPOINT,
                &[],
                Some("files-not-beside-exe-2"),
            ),
            title_end("0x2237320", "0x0", "0x0"),
        ),
        with_end(
            case("damaged 1", BREAKPOINT, &[], Some("damaged-files")),
            title_end("0x1ce6e13", "0x0", "0x0"),
        ),
        with_end(
            case("damaged 2", BREAKPOINT, &[], Some("damaged-files-2")),
            title_end("0x29defb1", "0x0", "0x0"),
        ),
        with_end(
            case("other image", BREAKPOINT, &[], None),
            [
                "larp: unhandled exception 0x80000003 at larp-image-0123456789abcdef.dll+0x3e42541"
                    .to_owned(),
                String::new(),
                String::new(),
            ],
        ),
        // larp's crash report names each stack frame the way it names the address.
        with_end(
            case(
                "offset in a stack frame",
                BREAKPOINT,
                &["  #3  larp-image-b99f876b74d4a77f.dll+0x2279daa"],
                None,
            ),
            title_end("0x1a2b3c4", "0x0", "0x0"),
        ),
        Case {
            system: System::Windows,
            ..case(
                "amd compiler",
                -1_073_741_819,
                &[
                    "larp: unhandled exception 0xc0000005 at amdxc64.dll+0x1a2b3c",
                    "  #0  amdxc64.dll+0x1a2b3c",
                ],
                Some("amd-shader-compiler"),
            )
        },
        Case {
            system: System::Windows,
            card: nvidia(8192),
            ..case(
                "compiler of another maker",
                -1_073_741_819,
                &["  #0  amdxc64.dll+0x1a2b3c"],
                None,
            )
        },
        Case {
            card: nvidia(8192),
            ..case(
                "nvidia compiler under proton",
                3,
                &[
                    "wine: Unhandled page fault on read access to 0000000000000000",
                    "  2 0x00007f12aa3c4d10 in libnvidia-glvkspirv.so.580.95.05 (+0x3c4d10)",
                ],
                Some("nvidia-proton-compiler"),
            )
        },
        with_end(
            Case {
                card: nvidia(8192),
                ..case(
                    "no first frame",
                    BREAKPOINT,
                    &[FIRST_FRAME],
                    Some("nvidia-proton-first-frame"),
                )
            },
            title_end("0x2215c35", "0x0", "0x0"),
        ),
        with_end(
            Case {
                card: nvidia(8192),
                ..case(
                    "first frame shown",
                    BREAKPOINT,
                    &[PRESENTING, FIRST_FRAME],
                    None,
                )
            },
            title_end("0x2215c35", "0x0", "0x0"),
        ),
        with_end(
            Case {
                card: nvidia(8192),
                ..case(
                    "tenth frame",
                    BREAKPOINT,
                    &[
                        "WARN larp_gpu::stall: stall: no frame begun for 20 s (frame 10); every thread's stack follows (said once)",
                    ],
                    None,
                )
            },
            title_end("0x2215c35", "0x0", "0x0"),
        ),
        Case {
            card: card(
                "AMD Radeon RX 9070 XT (RADV GFX1201)",
                Some(CardMaker::Amd),
                Some(16304),
            ),
            ..case(
                "rdna 4",
                REMOVED,
                &["ERROR larp_gpu::host: a command list failed; device removed: 0x887A0005"],
                Some("radeon-rx-9000-mesa"),
            )
        },
        Case {
            card: card(
                "AMD Radeon RX 7900 XTX (RADV NAVI31)",
                Some(CardMaker::Amd),
                Some(24560),
            ),
            ..case(
                "rdna 3",
                REMOVED,
                &["ERROR larp_gpu::host: a command list failed; device removed: 0x887A0005"],
                None,
            )
        },
    ];
    for case in cases {
        let ending = crashed(
            Some(case.code),
            &case.lines.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let got = fixed(
            &list,
            &ending,
            case.system,
            Some(&case.card),
            case.larp,
            case.set,
        );
        assert_eq!(got.as_deref(), case.fix, "{}", case.what);
    }
}

#[test]
fn fixes_for_the_game_files_say_the_game_files() {
    let list = built_in();
    let steps: Vec<(&str, &str)> = list
        .fixes
        .iter()
        .filter_map(|fix| match &fix.remedy {
            Remedy::Step(step) if fix.id.contains("files") => {
                Some((fix.id.as_str(), step.as_str()))
            }
            Remedy::Step(_) | Remedy::Setting(_) => None,
        })
        .collect();
    let beside = "Keep the game's executable in the same folder as the game's files, with no copies named like (1).";
    let damaged = "Compare the game's files with a complete copy, by size and then by SHA-256, and copy the ones that differ again.";
    assert_eq!(
        steps,
        [
            ("files-not-beside-exe", beside),
            ("files-not-beside-exe-2", beside),
            ("damaged-files", damaged),
            ("damaged-files-2", damaged),
        ]
    );
    let missing = list
        .fixes
        .iter()
        .find(|fix| fix.id == "missing-graphics-file")
        .unwrap();
    assert_eq!(
        missing.remedy,
        Remedy::Step(
            "Copy the game's files again from a complete copy, and pick that folder in Sixstar."
                .to_owned()
        )
    );
}

#[test]
fn proton_steps_name_the_tested_proton() {
    let list = built_in();
    let steps: Vec<(&str, &Remedy)> = list
        .fixes
        .iter()
        .filter(|fix| fix.id.contains("proton"))
        .map(|fix| (fix.id.as_str(), &fix.remedy))
        .collect();
    let tested =
        Remedy::Step("Use GE-Proton 11-17, the Proton Sixstar was tested with.".to_owned());
    assert_eq!(
        steps,
        [
            ("nvidia-proton-compiler", &tested),
            ("nvidia-proton-first-frame", &tested),
        ]
    );
}

#[test]
fn three_builds_from_the_repositories_the_research_read() {
    let list = built_in();
    let text = str::to_owned;
    assert_eq!(
        list.builds,
        [
            Build {
                id: text("vodka"),
                name: text("PLACEHOLDER(copy) Vodka"),
                line: text("PLACEHOLDER(copy) A larp fork made for speed."),
                repository: text("https://github.com/skuza-oss/vodka"),
                systems: vec![System::Linux],
                makers: vec![],
                not_makers: vec![CardMaker::Amd],
            },
            Build {
                id: text("vodka-rdna"),
                name: text("PLACEHOLDER(copy) Vodka-RDNA"),
                line: text("PLACEHOLDER(copy) Vodka, made for AMD Radeon cards."),
                repository: text("https://github.com/VGLALALA/vodka-rdna"),
                systems: vec![System::Linux],
                makers: vec![CardMaker::Amd],
                not_makers: vec![],
            },
            Build {
                id: text("gimzzy"),
                name: text("PLACEHOLDER(copy) Gimzzy"),
                line: text("PLACEHOLDER(copy) A larp build with many extra settings."),
                repository: text("https://git.gtahub.st/gimzzy/GimzzyLarp"),
                systems: vec![System::Linux],
                makers: vec![],
                not_makers: vec![],
            },
        ]
    );
    assert_eq!(list.mods, []);
    let offered = |system, maker| {
        let builds = list.builds.iter();
        let offered = builds.filter(|build| build.is_for(system, maker));
        offered.map(|build| build.id.as_str()).collect::<Vec<_>>()
    };
    let amd = offered(System::Linux, Some(CardMaker::Amd));
    assert_eq!(amd, ["vodka-rdna", "gimzzy"]);
    for maker in [
        Some(CardMaker::Nvidia),
        Some(CardMaker::Intel),
        Some(CardMaker::Apple),
        None,
    ] {
        let other = offered(System::Linux, maker);
        assert_eq!(other, ["vodka", "gimzzy"], "{maker:?}");
    }
    for maker in [
        Some(CardMaker::Amd),
        Some(CardMaker::Nvidia),
        Some(CardMaker::Intel),
        Some(CardMaker::Apple),
        None,
    ] {
        let windows = offered(System::Windows, maker);
        assert_eq!(windows, Vec::<&str>::new(), "{maker:?}");
        let mac = offered(System::MacOs, maker);
        assert_eq!(mac, Vec::<&str>::new(), "{maker:?}");
    }
}

/// The program names no maker's repository outside the built-in list, so that a newer list moves
/// a build by naming another one. An address put together from pieces is not seen here.
#[test]
fn maker_repositories_live_in_the_built_in_list_alone() {
    let pieces: Vec<String> = built_in()
        .builds
        .iter()
        .filter_map(|build| {
            let (_, path) = build.repository.strip_prefix("https://")?.split_once('/')?;
            Some(path.to_ascii_lowercase())
        })
        .collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut holding = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes = fs::read(&path).unwrap().to_ascii_lowercase();
            let parts = path.strip_prefix(&root).unwrap().components();
            let name: Vec<_> = parts
                .map(|part| part.as_os_str().to_string_lossy())
                .collect();
            for piece in &pieces {
                let found = bytes
                    .windows(piece.len())
                    .any(|window| window == piece.as_bytes());
                if found {
                    holding.push(format!("{} {piece}", name.join("/")));
                }
            }
        }
    }
    holding.sort();
    assert_eq!(
        holding,
        [
            "engine/list/built-in.json gimzzy/gimzzylarp",
            "engine/list/built-in.json skuza-oss/vodka",
            "engine/list/built-in.json vglalala/vodka-rdna",
        ]
    );
}

#[test]
fn no_sentence_but_a_builds_name_and_line_carries_the_mark() {
    let list = built_in();
    let ids: Vec<&str> = list.fixes.iter().map(|fix| fix.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "series-s-native",
            "render-target-pool",
            "stream-budget",
            "nvidia-shader-heap",
            "replacement-shaders",
            "integrated-card",
            "missing-graphics-file",
            "files-not-beside-exe",
            "files-not-beside-exe-2",
            "damaged-files",
            "damaged-files-2",
            "update-larp",
            "amd-shader-compiler",
            "nvidia-proton-compiler",
            "nvidia-proton-first-frame",
            "radeon-rx-9000-mesa",
        ]
    );
    let marked: Vec<&str> = BUILT_IN
        .lines()
        .filter(|line| line.contains("PLACEHOLDER(copy)"))
        .map(str::trim)
        .collect();
    assert_eq!(
        marked,
        [
            r#""name": "PLACEHOLDER(copy) Vodka","#,
            r#""line": "PLACEHOLDER(copy) A larp fork made for speed.","#,
            r#""name": "PLACEHOLDER(copy) Vodka-RDNA","#,
            r#""line": "PLACEHOLDER(copy) Vodka, made for AMD Radeon cards.","#,
            r#""name": "PLACEHOLDER(copy) Gimzzy","#,
            r#""line": "PLACEHOLDER(copy) A larp build with many extra settings.","#,
        ]
    );
}

#[test]
fn deadlock_far_into_a_run_gets_its_fix_through_the_watch() {
    let mut log = format!("{POOL}\n");
    for second in 0..2 * LAST_LINES {
        writeln!(log, "INFO larp_gpu::host: frame {second}").unwrap();
    }
    for line in title_end("0x2279daa", "0x0", "0x0") {
        writeln!(log, "{line}").unwrap();
    }
    log.push_str("[larp exited with code -2147483645]\n");
    let path = nowhere();
    fs::write(&path, log).unwrap();
    let ending = Watch::new(path.clone(), Instant::now()).end(Ended::ByItself { code: Some(0) });
    fs::remove_file(&path).unwrap();
    assert!(!ending.last_lines.iter().any(|line| line == POOL));
    let launch = Launch::new(None, &computer(None, None), &BTreeMap::new());
    let card = card(
        "NVIDIA GeForce RTX 2060",
        Some(CardMaker::Nvidia),
        Some(6144),
    );
    let run = Run {
        ending: &ending,
        system: System::Linux,
        card: Some(&card),
        larp: "v1.3.1",
        launch: &launch,
    };
    let list = built_in();
    assert_eq!(
        fix(&list, &run).map(|fix| fix.id.as_str()),
        Some("stream-budget")
    );
}
