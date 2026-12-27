//! What `sixstar check` prints, for a tester to send along. It names no folder, so that no name of
//! a person or computer gets into it. The systems whose start is not built yet print their
//! untested mark in `main` instead.

#![cfg(any(target_os = "linux", windows))]

use std::env;
use std::fmt::Write;
use std::path::PathBuf;

use sixstar::engine::hardware::{
    self, Card, Computer, Feature, Kind, Maker, NamespaceRule, Needs, OldDriver, Problem, Report,
    Sandbox,
};

pub(crate) fn report() -> String {
    let data_folder = env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let needs = Needs {
        // Windows has no sandbox.
        sandbox: if cfg!(windows) {
            Sandbox::Off
        } else {
            Sandbox::Untried
        },
        // The launcher's own folder lies in there unless the person moved it.
        #[cfg(target_os = "linux")]
        nvidia_shader_cache: sixstar::engine::setup::nvidia_shader_cache(&data_folder, None),
        data_folder,
        to_download: 0,
        for_shaders: hardware::SHADER_SPACE,
        // The official larp names no processor feature its Windows build needs.
        cpu_features: &[],
        // larp's own folder is the window's and `--play`'s to name.
        #[cfg(windows)]
        larp: None,
        // The person's switches are the window's and `--play`'s too.
        #[cfg(target_os = "linux")]
        hdr: false,
    };
    text(&hardware::check(&Computer::this(), &needs))
}

fn text(report: &Report) -> String {
    let mut lines = vec![format!("sixstar {}", env!("CARGO_PKG_VERSION"))];
    lines.push("graphics cards:".to_owned());
    if report.cards.is_empty() {
        lines.push("  none".to_owned());
    }
    for card in &report.cards {
        let unknown = report.problems.iter().any(
            |problem| matches!(problem, Problem::CapabilitiesUnknown { card: name } if *name == card.name),
        );
        lines.extend(about_card(
            card,
            report.card.as_ref() == Some(card),
            unknown,
        ));
    }
    let (blocking, advice): (Vec<_>, Vec<_>) =
        report.problems.iter().partition(|problem| problem.blocks());
    for (title, problems) in [("stops the game:", blocking), ("advice:", advice)] {
        lines.push(title.to_owned());
        if problems.is_empty() {
            lines.push("  nothing".to_owned());
        }
        lines.extend(
            problems
                .into_iter()
                .map(|problem| format!("  {}", sentence(problem))),
        );
    }
    #[cfg(target_os = "linux")]
    lines.push("not tried here: bubblewrap and its namespaces".to_owned());
    lines.push(String::new());
    lines.join("\n")
}

/// `unknown`: Windows could not answer what larp asks of the card.
fn about_card(card: &Card, picked: bool, unknown: bool) -> Vec<String> {
    let mark = if picked { " (the game runs here)" } else { "" };
    let kind = match card.kind {
        Kind::Own => "own card",
        Kind::BuiltIn => "built into the processor",
        Kind::Other => "other",
        Kind::Software => "software",
    };
    let rays = match (unknown, card.full_ray_tracing) {
        (true, _) => "unknown",
        (false, true) => "yes",
        (false, false) => "no",
    };
    let missing = match (unknown, card.missing.is_empty()) {
        (true, true) => "unknown".to_owned(),
        (false, true) => "nothing".to_owned(),
        (_, false) => features(&card.missing),
    };
    let mut lines = vec![
        format!("  {}{mark}", card.name),
        format!(
            "    {}, {kind}, {}",
            maker(card.maker),
            gigabytes(card.video_memory, Round::Down)
        ),
        format!("    driver: {} {}", card.driver.name, card.driver.version),
        format!("    missing for larp: {missing}"),
        format!("    full ray tracing: {rays}"),
    ];
    // What keeps the game on one card under Proton; Windows routes it by its own settings.
    if cfg!(target_os = "linux") {
        let pins: Vec<_> = card.pin().into_iter().map(|(name, _)| name).collect();
        lines.push(format!("    pinned by: {}", pins.join(", ")));
    }
    lines
}

pub(crate) fn sentence(problem: &Problem) -> String {
    match problem {
        Problem::NoGraphicsCard => "no graphics card".to_owned(),
        Problem::NoVulkanLoader { package } => {
            format!("the Vulkan loader is missing{}", brought_by(*package))
        }
        Problem::NoGraphicsDriver {
            maker: of,
            installed,
            package,
            headers,
        } => format!(
            "no driver shows the {} card: {}",
            maker(*of),
            driver_fix(*installed, *package, headers.as_deref())
        ),
        Problem::GraphicsDriverCrashed { status } => {
            format!("a graphics driver crashed when it was asked ({status})")
        }
        Problem::GraphicsDriverHung { after } => format!(
            "a graphics driver did not answer within {} s",
            after.as_secs()
        ),
        Problem::GraphicsDriverRefused { reason } => {
            format!("the graphics drivers listed no card: {reason}")
        }
        Problem::CardLacks {
            card,
            features: missing,
            old_driver,
        } => {
            let mut text = format!("{card} lacks {}", features(missing));
            if let Some(driver) = old_driver {
                write!(text, "; {}", old(driver)).expect("a string takes every text");
            }
            text
        }
        Problem::TooLittleVideoMemory {
            card,
            found,
            needed,
        } => format!(
            "{card} has {} of video memory, at least {} are needed",
            gigabytes(*found, Round::Down),
            gigabytes(*needed, Round::Up)
        ),
        Problem::TooLittleMemory { found, needed } => format!(
            "{} of memory, at least {} are needed",
            gigabytes(*found, Round::Down),
            gigabytes(*needed, Round::Up)
        ),
        Problem::NoWaylandSession => "no Wayland session".to_owned(),
        Problem::FlatpakSandbox { steam: true } => {
            "run sixstar outside Flatpak Steam’s sandbox".to_owned()
        }
        Problem::FlatpakSandbox { steam: false } => {
            "run sixstar outside the Flatpak sandbox".to_owned()
        }
        Problem::MissingProgram { program, package } => {
            format!("{program} is missing{}", brought_by(*package))
        }
        Problem::OldProgram {
            program,
            found,
            needed,
            package,
        } => format!(
            "{program} is {found}, {needed} or newer is needed{}",
            brought_by(*package)
        ),
        Problem::PlainPulseAudio { package } => format!(
            "PulseAudio is installed without pipewire-pulse, which the sandbox needs{}",
            brought_by(*package)
        ),
        Problem::NamespacesForbidden { rule, .. } => {
            let by = match rule {
                NamespaceRule::AppArmor => "AppArmor's rule",
                NamespaceRule::Kernel => "a kernel setting",
            };
            format!("{by} does not let bubblewrap make a sandbox")
        }
        Problem::TooLittleSpace { missing, .. } => {
            format!(
                "{} of free space are missing",
                gigabytes(*missing, Round::Up)
            )
        }
        Problem::NvidiaModesetOff => {
            "NVIDIA's kernel mode setting (nvidia-drm.modeset) is off, and the sandbox needs it"
                .to_owned()
        }
        Problem::NvidiaDeviceMissing { node } => {
            format!("{} is missing, also after nvidia-modprobe", node.display())
        }
        Problem::NvidiaDeviceLocked { node } => {
            format!("no permission to read and write {}", node.display())
        }
        Problem::CardsUnknown { reason } => {
            format!("the graphics drivers could not be asked: {reason}")
        }
        Problem::UnusedCard {
            maker: of,
            installed,
            package,
            headers,
        } => format!(
            "the {} card stays unused: {}",
            maker(*of),
            driver_fix(*installed, *package, headers.as_deref())
        ),
        Problem::OldGraphicsDriver(driver) => old(driver),
        Problem::PartialRayTracing { card } => {
            format!("{card} has no full ray tracing: some places stay dark")
        }
        Problem::LowVideoMemory {
            card,
            found,
            recommended,
        } => format!(
            "{card} has {} of video memory, {} are recommended",
            gigabytes(*found, Round::Down),
            gigabytes(*recommended, Round::Up)
        ),
        Problem::LowMemory { found, tight } => format!(
            "{} of memory, more than {} are recommended",
            gigabytes(*found, Round::Down),
            gigabytes(*tight, Round::Down)
        ),
        Problem::LowSpaceForShaders { left, needed } => format!(
            "{} of free space are left, shaders take up to {}",
            gigabytes(*left, Round::Down),
            gigabytes(*needed, Round::Up)
        ),
        Problem::NoNtsync { old_kernel: true } => {
            "no /dev/ntsync: it needs Linux 6.14 or newer".to_owned()
        }
        Problem::NoNtsync { old_kernel: false } => {
            "no /dev/ntsync: the kernel module ntsync is not loaded".to_owned()
        }
        Problem::NoDesktopPortal { package } => {
            format!(
                "no desktop portal for choosing files{}",
                brought_by(*package)
            )
        }
        Problem::FaultyNvidiaDriver { found, wanted } => format!(
            "the NVIDIA driver is {found}; the game crashes and hangs less from {wanted} on"
        ),
        // The folder names the person's home.
        Problem::FullNvidiaShaderCache { size, .. } => format!(
            "NVIDIA's shader cache holds {}, more than the 4 GB its index covers",
            gigabytes(*size, Round::Down)
        ),
        Problem::HdrOnNvidia => "HDR is on, which nobody has tried on NVIDIA cards".to_owned(),
        Problem::NoVisualCppRuntime { missing } => format!(
            "the Visual C++ 2015-2022 runtime is missing: {}",
            missing.join(", ")
        ),
        Problem::IncompleteLarp { missing } => format!("larp's folder has no {missing}"),
        Problem::CapabilitiesUnknown { card } => {
            format!("Windows could not say what {card} can do; larp checks when it starts")
        }
        Problem::ProcessorLacks { missing } => format!(
            "the processor lacks {}, which the chosen build needs; choose another build",
            cpu_features(missing)
        ),
        Problem::DriverBefore2025 { maker: of, found } => format!(
            "the {} driver is {found}, from before 2025; install the latest driver",
            maker(*of)
        ),
        Problem::ReBarOff => {
            "Resizable BAR / Smart Access Memory is off; turn on Above 4G decoding and Re-Size \
             BAR in the BIOS"
                .to_owned()
        }
        Problem::GameModeOff => {
            "Game Mode is off; turn it on in Settings > Gaming > Game Mode".to_owned()
        }
        Problem::LowCommitRoom { free, needed } => format!(
            "{} can still be committed, {} are recommended; close other programs or raise the \
             page file",
            gigabytes(*free, Round::Down),
            gigabytes(*needed, Round::Up)
        ),
        Problem::SmallShaderHeap {
            found,
            wanted,
            larp,
        } => {
            let fix = if larp.is_some() {
                format!("; larp's nv-profile --mb {wanted} raises it, as administrator")
            } else {
                "; another program's profile holds it".to_owned()
            };
            format!("NVIDIA's shader heap is {found} MiB, {wanted} MiB are recommended{fix}")
        }
        // The path names the person's folders.
        Problem::NotHighPerformance { .. } => {
            "larp.exe is not set to High performance in Windows' Graphics settings".to_owned()
        }
        Problem::PageFileOff => "Windows has no page file".to_owned(),
        Problem::SmallPageFile { maximum, wanted } => format!(
            "the page file grows to {}, {} are recommended",
            gigabytes(*maximum, Round::Down),
            gigabytes(*wanted, Round::Up)
        ),
        Problem::PageFileDriveFull { free, wanted } => format!(
            "the page file's drive has {} free, {} are recommended",
            gigabytes(*free, Round::Down),
            gigabytes(*wanted, Round::Up)
        ),
        Problem::GpuSchedulingOff => "hardware-accelerated GPU scheduling is off; turn it on in \
                                      Settings > System > Display > Graphics"
            .to_owned(),
        Problem::OldDriverForDlss { found, wanted } => format!(
            "the NVIDIA driver is {found}, {wanted} or newer brings DLSS 4 frame generation"
        ),
    }
}

fn maker(maker: Maker) -> &'static str {
    match maker {
        Maker::Amd => "AMD",
        Maker::Nvidia => "NVIDIA",
        Maker::Intel => "Intel",
        Maker::Other => "another maker's",
    }
}

fn features(features: &[Feature]) -> String {
    let names: Vec<_> = features
        .iter()
        .map(|feature| match feature {
            Feature::Vulkan13 => "Vulkan 1.3",
            Feature::Direct3D12 => "Direct3D 12",
            Feature::FeatureLevel12 => "Direct3D feature level 12_0",
            Feature::Barycentrics => "barycentrics",
            Feature::MeshShaders => "mesh shaders",
            Feature::ShaderModel66 => "shader model 6.6",
            Feature::RayTracing => "ray tracing",
        })
        .collect();
    names.join(", ")
}

fn cpu_features(features: &[hardware::CpuFeature]) -> String {
    let names: Vec<_> = features
        .iter()
        .map(|feature| match feature {
            hardware::CpuFeature::Avx2 => "AVX2",
            hardware::CpuFeature::Bmi1 => "BMI1",
            hardware::CpuFeature::Bmi2 => "BMI2",
            hardware::CpuFeature::Fma => "FMA",
            hardware::CpuFeature::Lzcnt => "LZCNT",
            hardware::CpuFeature::Movbe => "MOVBE",
            hardware::CpuFeature::F16c => "F16C",
            hardware::CpuFeature::Xsave => "XSAVE",
        })
        .collect();
    names.join(", ")
}

fn old(driver: &OldDriver) -> String {
    format!(
        "the graphics driver is {}, {} or newer is needed",
        driver.found, driver.needed
    )
}

fn driver_fix(installed: bool, package: Option<&str>, headers: Option<&str>) -> String {
    match (package, headers) {
        _ if installed => {
            "its driver is installed and does not find it; restart the computer".to_owned()
        }
        (Some(package), Some(headers)) => {
            format!("its driver is missing (packages {package} and {headers})")
        }
        _ => format!("its driver is missing{}", brought_by(package)),
    }
}

fn brought_by(package: Option<&str>) -> String {
    package.map_or_else(String::new, |package| format!(" (package {package})"))
}

/// Which way an amount rounds when it stands beside another, so that the amount found never
/// reads more than it is and the amount needed never less.
#[derive(Clone, Copy)]
enum Round {
    Down,
    Up,
}

/// "7.8 GB" with one decimal, counted in powers of two: `Down` floors a tenth and `Up` ceilings
/// it, so 7.99 GB against 8 GB never prints as two 8.0 GB.
fn gigabytes(bytes: u64, round: Round) -> String {
    const GIB: u128 = 1 << 30;
    let tenths = match round {
        Round::Down => u128::from(bytes) * 10 / GIB,
        Round::Up => (u128::from(bytes) * 10).div_ceil(GIB),
    };
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use sixstar::engine::hardware::SystemFacts;

    /// Inside a Flatpak sandbox the check names it under what stops the game, Flatpak Steam for
    /// Steam's app, and tells nobody to install bubblewrap.
    #[test]
    fn a_flatpak_sandbox_stops_the_game_with_no_bubblewrap_to_install() {
        for (steam, line) in [
            (true, "run sixstar outside Flatpak Steam’s sandbox"),
            (false, "run sixstar outside the Flatpak sandbox"),
        ] {
            let report = Report {
                cards: Vec::new(),
                card: None,
                wayland: None,
                memory: None,
                threads: None,
                display: None,
                system: SystemFacts::default(),
                problems: vec![Problem::FlatpakSandbox { steam }],
            };
            assert_eq!(
                text(&report),
                format!(
                    "sixstar {}\ngraphics cards:\n  none\nstops the game:\n  {line}\nadvice:\n  \
                     nothing\nnot tried here: bubblewrap and its namespaces\n",
                    env!("CARGO_PKG_VERSION")
                )
            );
        }
    }

    /// An amount and a bound that stand in one line never read the same: 8 GiB less one byte is
    /// "7.9 GB" against "8.0 GB".
    #[test]
    fn amounts_and_bounds_never_round_to_the_same_tenth() {
        const GIB: u64 = 1 << 30;
        let near = 8 * GIB - 1;
        let eight = 8 * GIB;
        let cases = [
            (
                Problem::LowCommitRoom {
                    free: near,
                    needed: eight,
                },
                "7.9 GB can still be committed, 8.0 GB are recommended; close other programs or \
                 raise the page file",
            ),
            (
                Problem::LowVideoMemory {
                    card: "Card".to_owned(),
                    found: near,
                    recommended: eight,
                },
                "Card has 7.9 GB of video memory, 8.0 GB are recommended",
            ),
            (
                Problem::LowMemory {
                    found: near,
                    tight: eight,
                },
                "7.9 GB of memory, more than 8.0 GB are recommended",
            ),
            (
                Problem::LowSpaceForShaders {
                    left: near,
                    needed: eight,
                },
                "7.9 GB of free space are left, shaders take up to 8.0 GB",
            ),
            (
                Problem::SmallPageFile {
                    maximum: near,
                    wanted: eight,
                },
                "the page file grows to 7.9 GB, 8.0 GB are recommended",
            ),
            (
                Problem::PageFileDriveFull {
                    free: near,
                    wanted: eight,
                },
                "the page file's drive has 7.9 GB free, 8.0 GB are recommended",
            ),
            (
                Problem::TooLittleMemory {
                    found: 4 * GIB - 1,
                    needed: 4 * GIB,
                },
                "3.9 GB of memory, at least 4.0 GB are needed",
            ),
            (
                Problem::TooLittleVideoMemory {
                    card: "Card".to_owned(),
                    found: 4 * GIB - 1,
                    needed: 4 * GIB,
                },
                "Card has 3.9 GB of video memory, at least 4.0 GB are needed",
            ),
        ];
        for (problem, expected) in cases {
            assert_eq!(sentence(&problem), expected, "{problem:?}");
        }
    }
}
